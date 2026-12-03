//! Pure, independent answer-key validation for authored exams.
//! Re-derives expected values from the prompt text and compares them to the
//! authored checks. Catches the defect class where the model is measured as
//! failing because an item's key is wrong. No I/O: the shell owns the exam text.

use crate::bench::{FrozenExam, ExamItem};
use crate::json::Json;

#[derive(Clone, Debug, PartialEq)]
pub struct ValidationReport {
    pub checked: usize,
    pub invalid: usize,
}

fn nums(text: &str) -> Vec<i64> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in text.chars() {
        if c.is_ascii_digit() { cur.push(c); }
        // hygiene: allow zero fallback: oversized digit tokens are out of scope for exam prompts
        else if !cur.is_empty() { out.push(cur.parse().unwrap_or(0)); cur.clear(); }
    }
    if !cur.is_empty() { out.push(cur.parse().unwrap_or(0)); }
    out
}

fn after(text: &str, marker: &str) -> Vec<i64> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(pos) = rest.find(marker) {
        let tail = &rest[pos + marker.len()..];
        let digits: String = tail.chars().skip_while(|c| c.is_whitespace())
            .take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() { out.push(digits.parse().unwrap_or(0)); }
        rest = tail;
    }
    out
}

/// Independently derive the expected number for a deterministic reasoning prompt.
fn reasoning_answer(prompt: &str) -> Option<f64> {
    if prompt.contains(", plus ") {
        let n = after(prompt, "times ");
        let c = after(prompt, ", plus ");
        if n.len() >= 2 && !c.is_empty() { return Some((n[0] * n[1] + c[0]) as f64); }
    }
    if let Some(pos) = prompt.find("% of ") {
        let before = prompt[..pos].split_whitespace().last().unwrap_or("0")
            .trim_end_matches('%').parse::<f64>().ok()?;
        let n = after(prompt, "% of ");
        if !n.is_empty() { return Some(before * n[0] as f64 / 100.0); }
    }
    if prompt.contains(" times ") && !prompt.contains(", plus ") {
        let n = after(prompt, "times ");
        if n.len() >= 2 { return Some((n[0] * n[1]) as f64); }
    }
    if prompt.contains(" + ") {
        let n = nums(prompt);
        if n.len() >= 2 { return Some((n[0] + n[1]) as f64); }
    }
    None
}

/// Independently derive an expected value for a simple explicit code formula.
/// Returns Some((arg_index, expected)) for each case whose args are a single int.
fn code_answer(prompt: &str, args: &[Json]) -> Option<f64> {
    let x = args.first()?.as_f64()?;
    if prompt.contains("return x *") {
        let n = after(prompt, "return x *");
        if let Some(&k) = n.first() { return Some(x * k as f64); }
    }
    if prompt.contains("return a + b") || prompt.contains("takes a and b and returns their sum") {
        let y = args.get(1)?.as_f64()?;
        return Some(x + y);
    }
    if prompt.contains("return a * b") || prompt.contains("returns a times b") || prompt.contains("multiplies a and b") {
        let y = args.get(1)?.as_f64()?;
        return Some(x * y);
    }
    None
}

/// Check types anvil's grader actually implements. Anything else is a typo
/// or an unsupported check and must fail closed — otherwise it scores zero
/// and looks like a model failure.
const DECLARED_KEYS: [&str; 10] = [
    "exact", "contains", "containsNormalized", "number", "choice", "oneOf", "regex", "jsSyntax",
    "jsTests", "type",
];

fn check_item(item: &ExamItem, report: &mut ValidationReport) -> Result<(), String> {
    for check in &item.checks {
        let declared = DECLARED_KEYS.iter().any(|k| check.get(k).is_some());
        if !declared {
            return Err(format!(
                "Why: unrecognized check shape in {} ({:?}). Fix: use exact|contains|containsNormalized|number|choice|oneOf|regex|jsSyntax|jsTests|type.",
                item.id, check
            ));
        }
        // numeric reasoning key
        if let Some(key) = check.get("number").and_then(|v| v.as_f64()) {
            if let Some(correct) = reasoning_answer(&item.prompt) {
                report.checked += 1;
                if (correct - key).abs() > 0.001 {
                    report.invalid += 1;
                    return Err(format!(
                        "Why: answer key wrong for {} ({:?}): key {}, independent derivation {}. Fix: correct the exam.",
                        item.id, item.prompt, key, correct
                    ));
                }
            }
        }
        // jsTests structural + simple derived keys
        if let Some(spec) = check.get("jsTests") {
            let entry = spec.get("entry").and_then(|v| v.as_str())
                .ok_or_else(|| format!("Why: jsTests in {} has no entry. Fix: add one.", item.id))?;
            if !item.prompt.contains(entry) {
                return Err(format!(
                    "Why: jsTests entry {entry:?} does not appear in {}'s prompt. Fix: align them.", item.id
                ));
            }
            let cases = spec.get("cases").and_then(|v| v.as_array())
                .ok_or_else(|| format!("Why: jsTests in {} has no cases. Fix: add cases.", item.id))?;
            if cases.is_empty() {
                return Err(format!("Why: jsTests in {} has empty cases. Fix: add cases.", item.id));
            }
            for case in cases {
                let args = case.get("args").and_then(|v| v.as_array())
                    .ok_or_else(|| format!("Why: case in {} has no args.", item.id))?;
                let expected_value = case.get("expect");
                if expected_value.is_none() {
                    return Err(format!("Why: case in {} has no expect.", item.id));
                }
                let expected = expected_value.and_then(|v| v.as_f64());
                if let (Some(exp), Some(correct)) = (expected, code_answer(&item.prompt, args)) {
                    report.checked += 1;
                    if (correct - exp).abs() > 0.001 {
                        report.invalid += 1;
                        return Err(format!(
                            "Why: answer key wrong for {} ({:?}): expected {}, derivation {}. Fix: correct the exam.",
                            item.id, item.prompt, exp, correct
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Validate every item in an exam. Returns an error on the first invalid key,
/// so the gate can refuse the exam rather than quote a misleading verdict.
pub fn validate_exam(exam: &FrozenExam) -> Result<ValidationReport, String> {
    let mut report = ValidationReport { checked: 0, invalid: 0 };
    for item in &exam.items {
        check_item(item, &mut report)?;
    }
    Ok(report)
}
