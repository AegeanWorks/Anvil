//! Pure analyst adapter: rank structured evidence into a bounded EditSpec.
//! It never calls a model or reads a file �?" an external analyst supplies the
//! structured signals, and this module is the auditable, testable boundary.

use crate::bench::{ArmDelta, Verdict as BenchVerdict};
use crate::harness::{fast_log_fields, log_fields_from_json};
use crate::json::Json;
use crate::{Axis, Edit, EditSpec, Matrix, Value, MAX_EDITS};

struct Constraints {
    max_edits: usize,
    allowed_layers: Option<Vec<usize>>,
}

struct Signal {
    layer: usize,
    matrix: Matrix,
    axis: Axis,
    unit: usize,
    score: f64,
    value: Value,
    holdout: bool,
}

fn matrix_of(name: &str) -> Result<Matrix, String> {
    match name {
        "down_proj" => Ok(Matrix::DownProj),
        "gate_proj" => Ok(Matrix::GateProj),
        "up_proj" => Ok(Matrix::UpProj),
        "o_proj" => Ok(Matrix::OProj),
        "q_proj" => Ok(Matrix::QProj),
        "k_proj" => Ok(Matrix::KProj),
        "v_proj" => Ok(Matrix::VProj),
        other => Err(format!("Why: unknown analyst matrix {other:?}. Fix: use a supported matrix name.")),
    }
}

fn axis_of(name: &str) -> Result<Axis, String> {
    match name {
        "row" => Ok(Axis::Row),
        "col" => Ok(Axis::Col),
        other => Err(format!("Why: unknown analyst axis {other:?}. Fix: use row or col.")),
    }
}

fn value_of(direction: &str) -> Result<Value, String> {
    match direction {
        "zero" => Ok(Value::Zero),
        "mean" => Ok(Value::Mean),
        other if other.starts_with("scale:") => {
            let f = other[6..].parse::<f32>().map_err(|_| "Why: scale value is not a number.".to_string())?;
            if !f.is_finite() || f <= 0.0 {
                return Err("Why: scale must be finite and positive. Fix: use scale:<f> with f > 0.".into());
            }
            Ok(Value::Scale(f))
        }
        other => Err(format!("Why: unknown direction {other:?}. Fix: use zero, mean or scale:<f>.")),
    }
}

fn parse(root: &Json) -> Result<(Constraints, Vec<Signal>), String> {
    let constraints = root.get("constraints").ok_or_else(|| "Why: analyst input needs constraints.".to_string())?;
    let max_edits = constraints.get("max_edits").and_then(|v| v.as_u64())
        .ok_or_else(|| "Why: constraints needs integer max_edits.".to_string())? as usize;
    let allowed_layers = constraints.get("allowed_layers").and_then(|v| v.as_array()).map(|arr| {
        arr.iter().map(|v| v.as_u64().map(|n| n as usize)
            .ok_or_else(|| "Why: allowed layer is not an integer.".to_string()))
            .collect::<Result<Vec<_>, _>>()
    }).transpose()?;
    let arr = root.get("signals").and_then(|v| v.as_array())
        .ok_or_else(|| "Why: analyst input needs a signals array.".to_string())?;
    let mut signals = Vec::new();
    for (i, entry) in arr.iter().enumerate() {
        let layer = entry.get("layer").and_then(|v| v.as_u64())
            .ok_or_else(|| format!("Why: signal {i} needs an integer layer."))? as usize;
        let matrix = matrix_of(entry.get("matrix").and_then(|v| v.as_str()).unwrap_or("down_proj"))?;
        let axis = axis_of(entry.get("axis").and_then(|v| v.as_str()).unwrap_or("row"))?;
        let unit = entry.get("unit").and_then(|v| v.as_u64())
            .ok_or_else(|| format!("Why: signal {i} needs an integer unit."))? as usize;
        let score = entry.get("score").and_then(|v| v.as_f64())
            .ok_or_else(|| format!("Why: signal {i} needs a numeric score."))?;
        if !score.is_finite() {
            return Err(format!("Why: signal {i} has a non-finite score."));
        }
        let direction = entry.get("direction").and_then(|v| v.as_str()).unwrap_or("zero");
        let value = value_of(direction)?;
        let holdout = entry.get("holdout").and_then(|v| v.as_bool()).unwrap_or(false);
        signals.push(Signal { layer, matrix, axis, unit, score, value, holdout });
    }
    Ok((Constraints { max_edits, allowed_layers }, signals))
}

/// Rank analyst signals into a bounded, deduplicated edit spec. Holdout-tagged
/// signals and layers outside the allowed set are never proposed.
pub fn propose(root: &Json) -> Result<EditSpec, String> {
    let (constraints, mut signals) = parse(root)?;
    signals.retain(|s| !s.holdout);
    if let Some(allowed) = &constraints.allowed_layers {
        signals.retain(|s| allowed.contains(&s.layer));
    }
    signals.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal)
        .then(a.layer.cmp(&b.layer)).then(a.unit.cmp(&b.unit)));
    let mut seen = std::collections::HashSet::new();
    let cap = constraints.max_edits.min(MAX_EDITS);
    let mut edits = Vec::new();
    for s in signals {
        if edits.len() >= cap { break; }
        let key = (s.layer, s.matrix.clone(), s.axis.clone(), s.unit);
        if !seen.insert(key) { continue; }
        edits.push(Edit::new(s.layer, s.matrix, s.axis, &[s.unit], s.value));
    }
    if edits.is_empty() {
        return Err("Why: no eligible analyst signals after constraints and holdout filtering. Fix: supply non-holdout signals in allowed layers.".into());
    }
    Ok(EditSpec::new(edits))
}

fn value_json(value: Value) -> String {
    match value {
        Value::Zero => "\"zero\"".to_string(),
        Value::Mean => "\"mean\"".to_string(),
        Value::Scale(f) => format!("{{\"scale\":{f}}}"),
    }
}

/// Aggregate multiplier from a measurement log. Adopt reinforces a feature
/// family, Tradeoff discounts it, Reject demotes it. Pure: no file I/O.
pub fn feedback_factor(log_text: &str) -> f64 {
    let mut factor = 1.0;
    for line in log_text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        // Malformed lines are skipped, exactly like the old `if let Ok`.
        let parsed;
        let fields = match fast_log_fields(line) {
            Some(fields) => Some(fields),
            None => match Json::parse(line) {
                Ok(root) => { parsed = root; Some(log_fields_from_json(&parsed)) }
                Err(_) => None,
            },
        };
        if let Some(fields) = fields {
            factor *= match fields.verdict.unwrap_or("") {
                "Adopt" => 1.1,
                "Tradeoff" => 0.8,
                "Reject" => 0.5,
                _ => 1.0,
            };
        }
    }
    factor
}

/// Families with at least `threshold` rejects and no adopts across the logged
/// runs are retired from future signal pools. Pure; the shell owns the log file.
pub fn retire_unconfirmed(log_text: &str, threshold: usize) -> Result<Vec<String>, String> {
    let mut counts: std::collections::HashMap<String, (usize, usize)> = std::collections::HashMap::new();
    for line in log_text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let parsed;
        let fields = match fast_log_fields(line) {
            Some(fields) => fields,
            None => {
                parsed = Json::parse(line)?;
                log_fields_from_json(&parsed)
            }
        };
        let family = fields.family
            .ok_or_else(|| "Why: a measurement line has no 'family' tag. Fix: tag every arm.".to_string())?;
        let entry = counts.entry(family.to_string()).or_insert((0, 0));
        match fields.verdict.unwrap_or("") {
            "Adopt" => entry.0 += 1,
            "Reject" | "Tradeoff" => entry.1 += 1,
            _ => {}
        }
    }
    let mut retired: Vec<String> = counts.into_iter()
        .filter(|(_, (adopts, rejects))| *adopts == 0 && *rejects >= threshold)
        .map(|(family, _)| family)
        .collect();
    retired.sort();
    Ok(retired)
}

pub fn retirement_text(log_text: &str, threshold: usize) -> Result<String, String> {
    let retired = retire_unconfirmed(log_text, threshold)?;
    let list = retired.iter().map(|f| format!("\"{f}\"")).collect::<Vec<_>>().join(",");
    Ok(format!("{{\"threshold\":{threshold},\"retired\":[{list}]}}\n"))
}

/// Reweight signals directly from a before/after bench verdict. This is the
/// pure bridge from measured results to the next proposal; no file I/O here.
pub fn feedback_from_delta(signals_text: &str, delta: &ArmDelta) -> Result<String, String> {
    let multiplier = match delta.verdict {
        BenchVerdict::Adopt => 1.1,
        BenchVerdict::Tradeoff => 0.9,
        BenchVerdict::Reject => 0.5,
    };
    feedback_impl(signals_text, "", multiplier)
}

/// Reweight analyst signals by the measurement-log feedback factor alone.
pub fn feedback_text(signals_text: &str, log_text: &str) -> Result<String, String> {
    feedback_impl(signals_text, log_text, 1.0)
}

/// Reweight signals by both the log verdicts and a confirmation-wall verdict.
/// An unconfirmed wall demotes the next proposal; a confirmed one reinforces it.
pub fn feedback_text_with_wall(
    signals_text: &str, log_text: &str, wall_text: &str,
) -> Result<String, String> {
    let wall = Json::parse(wall_text)?;
    let verdict = wall.get("verdict").and_then(|v| v.as_str())
        .ok_or_else(|| "Why: wall JSON has no verdict. Fix: run `anvil wall` first.".to_string())?;
    let multiplier = match verdict {
        "Confirm" => 1.1,
        "Unconfirmed" => 0.5,
        other => return Err(format!("Why: unknown wall verdict {other:?}. Fix: use Confirm or Unconfirmed.")),
    };
    feedback_impl(signals_text, log_text, multiplier)
}

fn feedback_impl(signals_text: &str, log_text: &str, wall_multiplier: f64) -> Result<String, String> {
    let root = Json::parse(signals_text)?;
    let factor = feedback_factor(log_text) * wall_multiplier;
    let signals = root.get("signals").and_then(|v| v.as_array())
        .ok_or_else(|| "Why: signals input needs a signals array.".to_string())?;
    let max_edits = root.get("constraints").and_then(|c| c.get("max_edits"))
        .and_then(|v| v.as_u64()).unwrap_or(MAX_EDITS as u64);
    let allowed = root.get("constraints").and_then(|c| c.get("allowed_layers"))
        .and_then(|v| v.as_array()).map(|arr| {
            arr.iter().map(|v| v.as_u64().map(|n| n.to_string())
                .ok_or_else(|| "Why: allowed layer is not an integer.".to_string()))
                .collect::<Result<Vec<_>, _>>()
        }).transpose()?;
    let allowed_json = match allowed {
        Some(v) => format!("[{}]", v.join(",")),
        None => "[]".to_string(),
    };
    let mut out = Vec::new();
    for entry in signals {
        let layer = entry.get("layer").and_then(|v| v.as_u64()).unwrap_or(0);
        let matrix = entry.get("matrix").and_then(|v| v.as_str()).unwrap_or("down_proj");
        let axis = entry.get("axis").and_then(|v| v.as_str()).unwrap_or("row");
        let unit = entry.get("unit").and_then(|v| v.as_u64()).unwrap_or(0);
        let direction = entry.get("direction").and_then(|v| v.as_str()).unwrap_or("zero");
        let score = entry.get("score").and_then(|v| v.as_f64()).unwrap_or(0.0) * factor;
        let score = score.clamp(0.0, 1.0);
        let holdout = entry.get("holdout").and_then(|v| v.as_bool()).unwrap_or(false);
        out.push(format!(
            "{{\"layer\":{layer},\"matrix\":\"{matrix}\",\"axis\":\"{axis}\",\"unit\":{unit},\"score\":{score:.6},\"direction\":\"{direction}\",\"holdout\":{holdout}}}"
        ));
    }
    Ok(format!(
        "{{\"constraints\":{{\"max_edits\":{max_edits},\"allowed_layers\":{allowed_json}}},\"signals\":[{}]}}\n",
        out.join(",")
    ))
}

pub fn spec_text(spec: &EditSpec) -> String {
    let entries = spec.iter().map(|e| {
        let matrix = match e.matrix() {
            Matrix::DownProj => "down_proj",
            Matrix::GateProj => "gate_proj",
            Matrix::UpProj => "up_proj",
            Matrix::OProj => "o_proj",
            Matrix::QProj => "q_proj",
            Matrix::KProj => "k_proj",
            Matrix::VProj => "v_proj",
        };
        let axis = if e.axis() == Axis::Row { "row" } else { "col" };
        let indices = e.indices().iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        format!("{{\"layer\":{},\"matrix\":\"{matrix}\",\"axis\":\"{axis}\",\"indices\":[{indices}],\"value\":{}}}",
            e.layer(), value_json(e.value()))
    }).collect::<Vec<_>>().join(",");
    format!("{{\"edits\":[{entries}]}}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy_feedback_factor(log_text: &str) -> f64 {
        let mut factor = 1.0;
        for line in log_text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if let Ok(root) = Json::parse(line) {
                let verdict = root.get("verdict").and_then(|v| v.as_str()).unwrap_or("");
                factor *= match verdict {
                    "Adopt" => 1.1,
                    "Tradeoff" => 0.8,
                    "Reject" => 0.5,
                    _ => 1.0,
                };
            }
        }
        factor
    }

    fn legacy_retire_unconfirmed(log_text: &str, threshold: usize) -> Result<Vec<String>, String> {
        let mut counts: std::collections::HashMap<String, (usize, usize)> = std::collections::HashMap::new();
        for line in log_text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let root = Json::parse(line)?;
            let family = root.get("family").and_then(|v| v.as_str())
                .ok_or_else(|| "Why: a measurement line has no 'family' tag. Fix: tag every arm.".to_string())?;
            let entry = counts.entry(family.to_string()).or_insert((0, 0));
            match root.get("verdict").and_then(|v| v.as_str()).unwrap_or("") {
                "Adopt" => entry.0 += 1,
                "Reject" | "Tradeoff" => entry.1 += 1,
                _ => {}
            }
        }
        let mut retired: Vec<String> = counts.into_iter()
            .filter(|(_, (adopts, rejects))| *adopts == 0 && *rejects >= threshold)
            .map(|(family, _)| family)
            .collect();
        retired.sort();
        Ok(retired)
    }

    #[test]
    fn fast_log_reader_matches_the_parser_in_analyst_paths() {
        let lines = [
            r#"{"family":"a","verdict":"Adopt"}"#,
            r#"{"family":"b","verdict":"Reject"}"#,
            r#"{"family":"c","verdict":"Tradeoff"}"#,
            r#"{"family":"a","verdict":"Reject"}"#,
            r#"{"family":42,"verdict":"Adopt"}"#,
            r#"{"family":"d","family":"e","verdict":"Adopt"}"#,
            r#"{"family":7,"family":"e","verdict":"Adopt"}"#,
            r#"{"verdict":"Adopt"}"#,
            r#"{"family":"Ǹ","verdict":"Reject"}"#,
            r#"{"family":"esc\ape","verdict":"Adopt"}"#,
            r#"{"family":"nested","verdict":{"a":1}}"#,
            r#"not json"#,
            r#"[]"#,
            r#"{}"#,
        ];
        for text in [lines.join("\n"), lines[..8].join("\n"), String::new()] {
            assert_eq!(feedback_factor(&text), legacy_feedback_factor(&text));
            assert_eq!(retire_unconfirmed(&text, 1), legacy_retire_unconfirmed(&text, 1));
            assert_eq!(retire_unconfirmed(&text, 2), legacy_retire_unconfirmed(&text, 2));
        }
        for line in lines {
            assert_eq!(feedback_factor(line), legacy_feedback_factor(line), "feedback {line}");
            assert_eq!(retire_unconfirmed(line, 1), legacy_retire_unconfirmed(line, 1), "retire {line}");
        }
    }
}
