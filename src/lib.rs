//! Anvil core: validated direct weight edits and the fast verdict they must pass.
//! No external crates: `cargo test` is the sub-second inner loop.

pub const MAX_EDITS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Matrix {
    DownProj,
    GateProj,
    UpProj,
    OProj,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Output rows of the weight matrix. Residual-stream units from the analyst
    /// address down_proj rows, not columns (the crucible row/column defect).
    Row,
    Col,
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
                _ => {}
            }
        }
        for &i in indices {
            let positions: Vec<usize> = match axis {
                Axis::Row => (0..self.cols).map(|c| i * self.cols + c).collect(),
                Axis::Col => (0..self.rows).map(|r| r * self.cols + i).collect(),
            };
            match value {
                Value::Zero => {
                    for p in positions { self.data[p] = 0.0; }
                }
                Value::Scale(f) => {
                    for p in positions { self.data[p] *= f; }
                }
                Value::Mean => {
                    let mean = positions.iter().map(|&p| self.data[p]).sum::<f32>() / positions.len() as f32;
                    for p in positions { self.data[p] = mean; }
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
