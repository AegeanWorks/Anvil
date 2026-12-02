//! Pure gate evaluation. The shell owns probing; this module only validates
//! that two probe reports are admissible and returns a quality-first verdict.
//! No I/O, no clock, no randomness.

use crate::json::Json;
use crate::stats::{final_verdict, outcomes_from_json_value, sweep, CategoryDelta, Verdict};

#[derive(Clone, Debug)]
pub struct ProbeReport {
    pub name: String,
    pub items: usize,
    pub failed_probes: usize,
    pub outcomes: Json,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GateResult {
    pub verdict: Verdict,
    pub quality_verdict: Verdict,
    pub complete: bool,
    pub pooled_p: f64,
    pub skipped_categories: usize,
    /// Descriptive deltas for every observed family. Underpowered rows are
    /// included for explainability but never contribute to the verdict.
    pub categories: Vec<CategoryDelta>,
    /// Holm-adjusted per-family p-values from the powered sweep.
    pub category_p: Vec<(String, f64)>,
}

/// Validate both reports and produce one verdict. A report with failed probes
/// is inadmissible: connection errors must never be counted as model failures.
pub fn evaluate(before: &ProbeReport, after: &ProbeReport) -> Result<GateResult, String> {
    if before.failed_probes > 0 || after.failed_probes > 0 {
        return Err(format!(
            "Why: probe failures found (before {}, after {}). Fix: re-run the gate; failed probes are not quality evidence.",
            before.failed_probes, after.failed_probes
        ));
    }
    if before.items != after.items {
        return Err(format!(
            "Why: coverage mismatch (before {}, after {}). Fix: probe both arms with the same exam.",
            before.items, after.items
        ));
    }
    let b = outcomes_from_json_value(&before.outcomes)?;
    let a = outcomes_from_json_value(&after.outcomes)?;
    let result = sweep(&b, &a)?;
    Ok(GateResult {
        verdict: final_verdict(result.verdict, 1.0),
        quality_verdict: result.verdict,
        complete: result.complete,
        pooled_p: result.pooled_p,
        skipped_categories: result.skipped_categories,
        category_p: result.categories.iter()
            .map(|row| (row.category.clone(), row.holm_p))
            .collect(),
        categories: result.category_deltas,
    })
}
