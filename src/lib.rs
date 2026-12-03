//! Anvil functional core: validated direct weight edits and the fast verdict they must pass.
//! No external crates, no I/O: `cargo test` is the sub-second inner loop.
//! All I/O belongs to the imperative shell in `src/shell.rs`.

pub mod analyst;
pub mod answerkey;
pub mod baseline;
pub mod bench;
pub mod chain;
pub mod distill;
pub mod gate;
pub mod gguf;
pub mod grading;
pub mod itemgen;
pub mod quant;
pub mod harness;
pub mod json;
pub mod logging;
pub mod shell;
pub mod stats;
pub mod state;

pub const MAX_EDITS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Matrix {
    DownProj,
    GateProj,
    UpProj,
    OProj,
    QProj,
    KProj,
    VProj,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Axis {
    /// Output rows of the weight matrix. Residual-stream units from the analyst
    /// address down_proj rows, not columns (the crucible row/column defect).
    Row,
    Col,
    /// A true GGUF input coordinate: flat indices `i + k * dims[0]`. The
    /// historical `Col` steps by dims[1], which is only the same axis on square
    /// matrices, so FFN input coordinates were previously inexpressible.
    GgufCol,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Zero,
    Scale(f32),
    Mean,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    layer: usize,
    matrix: Matrix,
    axis: Axis,
    indices: Vec<usize>,
    value: Value,
}

impl Edit {
    pub fn new(layer: usize, matrix: Matrix, axis: Axis, indices: &[usize], value: Value) -> Self {
        let mut indices = indices.to_vec();
        indices.sort_unstable();
        indices.dedup();
        Self { layer, matrix, axis, indices, value }
    }

    pub fn layer(&self) -> usize { self.layer }
    pub fn matrix(&self) -> Matrix { self.matrix }
    pub fn axis(&self) -> Axis { self.axis }
    pub fn indices(&self) -> &[usize] { &self.indices }
    pub fn value(&self) -> Value { self.value }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditSpec {
    edits: Vec<Edit>,
}

impl EditSpec {
    pub fn new(edits: Vec<Edit>) -> Self { Self { edits } }

    pub fn iter(&self) -> impl Iterator<Item = &Edit> { self.edits.iter() }

    pub fn total_indices(&self) -> usize {
        self.edits.iter().map(|e| e.indices.len()).sum()
    }

    pub fn validate(&self, n_layers: usize) -> Result<(), String> {
        if self.edits.is_empty() {
            return Err("Why: empty edit spec. Fix: give at least one edit.".into());
        }
        if self.total_indices() > MAX_EDITS {
            return Err(format!("Why: {} indices exceed the {MAX_EDITS}-index cap. Fix: trim the spec.", self.total_indices()));
        }
        for e in &self.edits {
            if e.layer >= n_layers {
                return Err(format!("Why: layer {} is outside 0..{n_layers}. Fix: correct the spec.", e.layer));
            }
            if e.indices.is_empty() {
                return Err("Why: an edit has no indices. Fix: give at least one row or column.".into());
            }
            if let Value::Scale(f) = e.value {
                if !f.is_finite() || f <= 0.0 {
                    return Err("Why: --value scale must be a finite positive number. Fix: use scaled_<f> with f > 0.".into());
                }
            }
        }
        // Two edits that name the same unit of one tensor apply in order, and a
        // scale multiplies in place, so a repeated index silently compounds:
        // building row 72-103 on an incumbent that already halves 72-87 makes
        // 72-87 a quarter, not a half (ADR-151). Order-dependent intent is not
        // something a candidate may express by accident, so overlapping index
        // sets on one (layer, matrix, axis) are refused.
        for (i, a) in self.edits.iter().enumerate() {
            for b in &self.edits[i + 1..] {
                if a.layer == b.layer && a.matrix == b.matrix && a.axis == b.axis {
                    if let Some(shared) = a.indices.iter().find(|index| b.indices.contains(index)) {
                        return Err(format!(
                            "Why: edits overlap on layer {} {} {:?} index {shared}, and a repeated index compounds. Fix: use one edit per index.",
                            a.layer,
                            gguf::matrix_label(a.matrix),
                            a.axis
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

/// Minimal row-major f32 matrix, enough to pin edit semantics without model IO.
#[derive(Clone, Debug, PartialEq)]
pub struct Tensor {
    rows: usize,
    cols: usize,
    data: Vec<f32>,
}

impl Tensor {
    pub fn new(rows: usize, cols: usize, data: Vec<f32>) -> Result<Self, String> {
        if rows == 0 || cols == 0 {
            return Err("Why: tensor dimensions must be positive. Fix: use a real weight shape.".into());
        }
        if data.len() != rows * cols {
            return Err(format!("Why: data holds {} values, expected {}x{}.", data.len(), rows, cols));
        }
        Ok(Self { rows, cols, data })
    }

    pub fn shape(&self) -> (usize, usize) { (self.rows, self.cols) }
    pub fn data(&self) -> &[f32] { &self.data }
    pub fn data_mut(&mut self) -> &mut [f32] { &mut self.data }

    pub fn apply(&mut self, axis: Axis, indices: &[usize], value: Value) -> Result<(), String> {
        for &i in indices {
            match axis {
                Axis::Row if i >= self.rows => {
                    return Err(format!("Why: row {i} outside 0..{}. Fix: correct the edit.", self.rows));
                }
                Axis::Col if i >= self.cols => {
                    return Err(format!("Why: column {i} outside 0..{}. Fix: correct the edit.", self.cols));
                }
                Axis::GgufCol if i >= self.rows => {
                    return Err(format!("Why: input coordinate {i} outside 0..{}. Fix: correct the edit.", self.rows));
                }
                _ => {}
            }
        }
        for &i in indices {
            match value {
                Value::Zero => match axis {
                    Axis::Row => for c in 0..self.cols { self.data[i * self.cols + c] = 0.0; },
                    Axis::Col => for r in 0..self.rows { self.data[r * self.cols + i] = 0.0; },
                    Axis::GgufCol => for k in 0..self.cols { self.data[i + k * self.rows] = 0.0; },
                },
                Value::Scale(f) => match axis {
                    Axis::Row => for c in 0..self.cols { self.data[i * self.cols + c] *= f; },
                    Axis::Col => for r in 0..self.rows { self.data[r * self.cols + i] *= f; },
                    Axis::GgufCol => for k in 0..self.cols { self.data[i + k * self.rows] *= f; },
                },
                Value::Mean => {
                    let (sum, count) = match axis {
                        Axis::Row => ((0..self.cols).map(|c| self.data[i * self.cols + c]).sum::<f32>(), self.cols),
                        Axis::Col => ((0..self.rows).map(|r| self.data[r * self.cols + i]).sum::<f32>(), self.rows),
                        Axis::GgufCol => ((0..self.cols).map(|k| self.data[i + k * self.rows]).sum::<f32>(), self.cols),
                    };
                    let mean = sum / count as f32;
                    match axis {
                        Axis::Row => for c in 0..self.cols { self.data[i * self.cols + c] = mean; },
                        Axis::Col => for r in 0..self.rows { self.data[r * self.cols + i] = mean; },
                        Axis::GgufCol => for k in 0..self.cols { self.data[i + k * self.rows] = mean; },
                    }
                }
            }
        }
        Ok(())
    }

    pub fn apply_spec(&mut self, spec: &EditSpec, matrix: Matrix) -> Result<usize, String> {
        let mut applied = 0;
        for edit in spec.iter() {
            if edit.matrix() == matrix {
                self.apply(edit.axis(), edit.indices(), edit.value())?;
                applied += 1;
            }
        }
        Ok(applied)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub passed: usize,
    pub total: usize,
    /// Median decode throughput of the measured arm.
    pub median_tok_s: f64,
}

impl Metrics {
    pub fn pass_rate(&self) -> f64 {
        if self.total == 0 { 0.0 } else { self.passed as f64 / self.total as f64 }
    }

    /// ADR-068 correction: quality per second = pass rate x tok/s, never divided.
    pub fn quality_per_sec(&self) -> f64 {
        self.pass_rate() * self.median_tok_s
    }

    fn valid(&self) -> bool {
        self.total > 0 && self.median_tok_s.is_finite() && self.median_tok_s > 0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Adopt,
    Tradeoff,
    Reject,
    Invalid,
}

/// Crucible win rule: >=10pp over base, >5pp over the best matched random
/// control, sanity drop <=2pp, and no quality-per-second regression.
pub fn judge(base: Metrics, candidate: Metrics, controls: &[Metrics], sanity_drop_pp: f64) -> Verdict {
    if !base.valid() || !candidate.valid() {
        return Verdict::Invalid;
    }
    let gain = (candidate.pass_rate() - base.pass_rate()) * 100.0;
    if sanity_drop_pp > 2.0 {
        return Verdict::Reject;
    }
    if gain < 10.0 {
        return Verdict::Reject;
    }
    let best_control = controls
        .iter()
        .filter(|m| m.valid())
        .map(|m| (m.pass_rate() - base.pass_rate()) * 100.0)
        .fold(f64::NEG_INFINITY, f64::max);
    if controls.iter().any(|m| m.valid()) && gain - best_control <= 5.0 + 1e-9 {
        return Verdict::Reject;
    }
    if candidate.quality_per_sec() + 1e-9 < base.quality_per_sec() {
        return Verdict::Tradeoff;
    }
    Verdict::Adopt
}

/// Pure translation from a parsed JSON value into the validated edit contract.
pub fn spec_from_json(root: &json::Json) -> Result<EditSpec, String> {
    let entries = root
        .get("edits")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "Why: spec needs an 'edits' array. Fix: see docs/DESIGN.md.".to_string())?;
    let mut edits = Vec::new();
    for (i, item) in entries.iter().enumerate() {
        let layer = item.get("layer").and_then(|v| v.as_u64())
            .ok_or_else(|| format!("Why: edits[{i}] needs an integer layer. Fix: add \"layer\": 12."))? as usize;
        let matrix = match item.get("matrix").and_then(|v| v.as_str()).unwrap_or("down_proj") {
            "down_proj" => Matrix::DownProj,
            "gate_proj" => Matrix::GateProj,
            "up_proj" => Matrix::UpProj,
            "o_proj" => Matrix::OProj,
            "q_proj" => Matrix::QProj,
            "k_proj" => Matrix::KProj,
            "v_proj" => Matrix::VProj,
            other => return Err(format!("Why: edits[{i}] names unknown matrix {other:?}. Fix: use down_proj|gate_proj|up_proj|o_proj.")),
        };
        let axis = match item.get("axis").and_then(|v| v.as_str()).unwrap_or("col") {
            "row" => Axis::Row,
            "col" => Axis::Col,
            "col-gguf" | "input" => Axis::GgufCol,
            other => return Err(format!("Why: edits[{i}] names unknown axis {other:?}. Fix: use row or col.")),
        };
        let values = item.get("indices").and_then(|v| v.as_array())
            .ok_or_else(|| format!("Why: edits[{i}] needs an indices array. Fix: add \"indices\": [7, 9]."))?;
        let indices: Vec<usize> = values.iter().map(|v| v.as_u64().map(|n| n as usize)
            .ok_or_else(|| format!("Why: edits[{i}] has a non-integer index. Fix: use whole numbers.")))
            .collect::<Result<_, _>>()?;
        let value = match item.get("value") {
            None => Value::Zero,
            Some(json::Json::Str(s)) => match s.as_str() {
                "zero" => Value::Zero,
                "mean" => Value::Mean,
                other => return Err(format!("Why: edits[{i}] has unknown value {other:?}. Fix: use zero, mean, or {{\"scale\": f}}.")),
            },
            Some(obj) => {
                let f = obj.get("scale").and_then(|v| v.as_f64())
                    .ok_or_else(|| format!("Why: edits[{i}] value object needs 'scale'. Fix: use {{\"scale\": 2.0}}."))?;
                Value::Scale(f as f32)
            }
        };
        edits.push(Edit::new(layer, matrix, axis, &indices, value));
    }
    Ok(EditSpec::new(edits))
}

/// Pure metrics translation for shell-provided JSON at the edge.
pub fn metrics_from_json(root: &json::Json) -> Result<Metrics, String> {
    let passed = root.get("passed").and_then(|v| v.as_u64())
        .ok_or_else(|| "Why: metrics needs integer 'passed'.".to_string())? as usize;
    let total = root.get("total").and_then(|v| v.as_u64())
        .ok_or_else(|| "Why: metrics needs integer 'total'.".to_string())? as usize;
    let median_tok_s = root.get("median_tok_s").and_then(|v| v.as_f64())
        .ok_or_else(|| "Why: metrics needs numeric 'median_tok_s'.".to_string())?;
    Ok(Metrics { passed, total, median_tok_s })
}
