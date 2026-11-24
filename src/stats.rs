//! Pure significance testing for paired exam runs. No I/O, no clock, no randomness.
//! The shell supplies outcomes as values; every number here is reproducible.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::json::Json;

const Z_95: f64 = 1.959963984540054;
const ALPHA: f64 = 0.05;
const FLOOR_PP: f64 = 5.0;
const MIN_CATEGORY_SAMPLES: usize = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict { Adopt, Tradeoff, Reject }

/// A speedup below this is measurement noise, not a defensible reason to
/// adopt a model with equal quality.
pub const MIN_SPEED_RATIO_TO_ADOPT: f64 = 1.05;

/// Apply G-003 in order: quality first, speed only when quality is equal.
/// A quality gain adopts even if slower; a quality loss rejects even if faster.
/// At equal quality, only a speedup above the noise floor justifies adoption.
pub fn final_verdict(quality: Verdict, speed_ratio: f64) -> Verdict {
    match quality {
        Verdict::Adopt => Verdict::Adopt,
        Verdict::Reject => Verdict::Reject,
        Verdict::Tradeoff if speed_ratio >= MIN_SPEED_RATIO_TO_ADOPT => Verdict::Adopt,
        Verdict::Tradeoff => Verdict::Tradeoff,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SweepResult {
    /// Powered categories used for the significance verdict.
    pub categories: Vec<CategoryResult>,
    /// Raw counts for every observed family, including underpowered ones.
    /// These rows explain the result but never influence the verdict.
    pub category_deltas: Vec<CategoryDelta>,
    pub skipped_categories: usize,
    /// False when any category was skipped. A verdict from an incomplete sweep
    /// must not be used as an adoption gate.
    pub complete: bool,
    pub pooled_p: f64,
    pub verdict: Verdict,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ItemOutcome {
    pub id: String,
    pub category: String,
    /// True only when every check for this item passed.
    pub passed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CategoryDelta {
    pub category: String,
    pub n: usize,
    pub before_pass: usize,
    pub after_pass: usize,
    pub delta_pp: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CategoryResult {
    pub category: String,
    pub n: usize,
    pub before_pass: usize,
    pub after_pass: usize,
    pub delta_pp: f64,
    pub before_ci: (f64, f64),
    pub after_ci: (f64, f64),
    pub mcnemar_p: f64,
    pub holm_p: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    pub categories: Vec<CategoryResult>,
    pub floor_ok: bool,
    pub significant_decline: bool,
    pub pass_gate: bool,
}

/// Wilson score interval at 95%. No data means total uncertainty, not a win.
pub fn wilson_interval(passed: usize, total: usize) -> (f64, f64) {
    if total == 0 { return (0.0, 1.0); }
    let n = total as f64;
    let p = passed as f64 / n;
    let z2 = Z_95 * Z_95;
    let denom = 1.0 + z2 / n;
    let center = (p + z2 / (2.0 * n)) / denom;
    let half = Z_95 * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt() / denom;
    (0.0_f64.max(center - half), 1.0_f64.min(center + half))
}

/// Two-sided exact McNemar test over the discordant pair counts. Refuse to
/// claim significance for absurd n where 0.5^n would underflow.
pub fn mcnemar_exact(before_only: usize, after_only: usize) -> f64 {
    let n = before_only + after_only;
    if n == 0 { return 1.0; }
    if n > 1000 { return 1.0; }
    let k = before_only.min(after_only);
    let mut term = 0.5_f64.powi(n as i32);
    let mut lower_tail = term;
    for i in 1..=k {
        term *= (n - i + 1) as f64 / i as f64;
        lower_tail += term;
    }
    (2.0 * lower_tail).min(1.0)
}

/// Holm step-down correction across families. Monotone by construction and
/// capped at one; preserves input order in the returned vector.
pub fn holm_adjust(p_values: &[f64]) -> Vec<f64> {
    let m = p_values.len();
    let mut order: Vec<usize> = (0..m).collect();
    order.sort_by(|&a, &b| {
        p_values[a].partial_cmp(&p_values[b]).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut adjusted = vec![0.0; m];
    let mut running: f64 = 0.0;
    for (rank, &index) in order.iter().enumerate() {
        let raw = (m - rank) as f64 * p_values[index];
        running = running.max(raw).min(1.0);
        adjusted[index] = running;
    }
    adjusted
}

/// Parse the per-item outcomes written by `probe-exam`. Missing or wrongly
/// typed fields are errors, never silently skipped items.
pub fn outcomes_from_json(text: &str) -> Result<Vec<ItemOutcome>, String> {
    let root = Json::parse(text)?;
    outcomes_from_json_value(&root)
}

/// Parse outcomes from an already-parsed JSON value. Used by the pure gate so
/// a report's outcome array need not be re-serialized just to be validated.
pub fn outcomes_from_json_value(root: &Json) -> Result<Vec<ItemOutcome>, String> {
    let entries = root.get("outcomes").and_then(|v| v.as_array())
        .ok_or_else(|| "Why: report has no 'outcomes' array. Fix: re-run probe-exam with this anvil version.".to_string())?;
    entries.iter().enumerate().map(|(i, entry)| {
        let id = entry.get("id").and_then(|v| v.as_str())
            .ok_or_else(|| format!("Why: outcomes[{i}] has no string 'id'."))?;
        let category = entry.get("category").and_then(|v| v.as_str())
            .ok_or_else(|| format!("Why: outcomes[{i}] has no string 'category'."))?;
        let passed = entry.get("passed").and_then(|v| v.as_bool())
            .ok_or_else(|| format!("Why: outcomes[{i}] has no boolean 'passed'."))?;
        Ok(ItemOutcome { id: id.to_string(), category: category.to_string(), passed })
    }).collect()
}

/// Validate exact paired coverage and group rows by category. Both the
/// significance sweep and the descriptive comparison use this one contract.
fn paired_categories<'a, 'b>(
    before: &'a [ItemOutcome],
    after: &'b [ItemOutcome],
) -> Result<BTreeMap<&'a str, Vec<(&'a ItemOutcome, &'b ItemOutcome)>>, String> {
    if before.is_empty() { return Err("Why: before run has no items. Fix: probe both arms.".into()); }
    let mut index: HashMap<&str, &ItemOutcome> = HashMap::new();
    for item in before {
        if index.insert(&item.id, item).is_some() {
            return Err(format!("Why: before run has duplicate item {}. Fix: re-run with unique ids.", item.id));
        }
    }
    let mut pairs: BTreeMap<&str, Vec<(&ItemOutcome, &ItemOutcome)>> = BTreeMap::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for item in after {
        if !seen.insert(item.id.as_str()) {
            return Err(format!("Why: after run has duplicate item {}. Fix: re-run with unique ids.", item.id));
        }
        let original = index.get(item.id.as_str())
            .ok_or_else(|| format!("Why: after run has item {} absent from before. Fix: use the same exam.", item.id))?;
        if original.category != item.category {
            return Err(format!("Why: item {} changed category from {} to {}. Fix: re-freeze the exam.", item.id, original.category, item.category));
        }
        pairs.entry(&original.category).or_default().push((original, item));
    }
    if seen.len() != before.len() {
        return Err(format!("Why: after run covers {} of {} before items. Fix: compare complete runs.", seen.len(), before.len()));
    }
    Ok(pairs)
}

fn category_delta(category: &str, rows: &[(&ItemOutcome, &ItemOutcome)]) -> CategoryDelta {
    let n = rows.len();
    let before_pass = rows.iter().filter(|(b, _)| b.passed).count();
    let after_pass = rows.iter().filter(|(_, a)| a.passed).count();
    CategoryDelta {
        category: category.to_string(),
        n,
        before_pass,
        after_pass,
        delta_pp: (after_pass as f64 - before_pass as f64) / n as f64 * 100.0,
    }
}

/// Pool paired items across categories to one quality-first verdict.
/// Categories with fewer than 30 paired items are skipped (reported, not
/// silently scored). The verdict applies G-003: a significant decline rejects;
/// a significant gain adopts; equal quality is a Tradeoff decided on speed.
/// Raw deltas remain available for every observed category.
pub fn sweep(before: &[ItemOutcome], after: &[ItemOutcome]) -> Result<SweepResult, String> {
    let pairs = paired_categories(before, after)?;
    let mut categories = Vec::new();
    let mut category_deltas = Vec::with_capacity(pairs.len());
    let mut skipped = 0;
    let mut pooled_before_only = 0;
    let mut pooled_after_only = 0;
    for (name, rows) in pairs {
        category_deltas.push(category_delta(name, &rows));
        if rows.len() < MIN_CATEGORY_SAMPLES { skipped += 1; continue; }
        let n = rows.len();
        let before_pass = rows.iter().filter(|(b, _)| b.passed).count();
        let after_pass = rows.iter().filter(|(_, a)| a.passed).count();
        let b_only = rows.iter().filter(|(x, y)| x.passed && !y.passed).count();
        let a_only = rows.iter().filter(|(x, y)| !x.passed && y.passed).count();
        pooled_before_only += b_only;
        pooled_after_only += a_only;
        categories.push(CategoryResult {
            category: name.to_string(), n, before_pass, after_pass,
            delta_pp: (after_pass as f64 - before_pass as f64) / n as f64 * 100.0,
            before_ci: wilson_interval(before_pass, n),
            after_ci: wilson_interval(after_pass, n),
            mcnemar_p: mcnemar_exact(b_only, a_only),
            holm_p: 0.0,
        });
    }
    let p_values: Vec<f64> = categories.iter().map(|r| r.mcnemar_p).collect();
    let adjusted = holm_adjust(&p_values);
    for (row, p) in categories.iter_mut().zip(adjusted) { row.holm_p = p; }

    let pooled_p = mcnemar_exact(pooled_before_only, pooled_after_only);
    let significant_decline = pooled_p < ALPHA && pooled_before_only > pooled_after_only;
    let significant_gain = pooled_p < ALPHA && pooled_after_only > pooled_before_only;
    let verdict = if significant_decline || categories.iter().any(|r| r.delta_pp < 0.0 && r.holm_p < ALPHA) {
        Verdict::Reject
    } else if significant_gain {
        Verdict::Adopt
    } else {
        Verdict::Tradeoff
    };
    Ok(SweepResult {
        category_deltas,
        categories,
        skipped_categories: skipped,
        complete: skipped == 0,
        pooled_p,
        verdict,
    })
}

/// Pair two runs item-by-item and compute per-category significance.
/// Exact coverage is mandatory: a subset or a duplicate must never be scored
/// as a full comparison (the crucible WSP8 failure mode).
pub fn analyze(before: &[ItemOutcome], after: &[ItemOutcome]) -> Result<Analysis, String> {
    let pairs = paired_categories(before, after)?;
    for (category, rows) in &pairs {
        if rows.len() < MIN_CATEGORY_SAMPLES {
            return Err(format!(
                "Why: category {category} has only {} paired items; need >= {MIN_CATEGORY_SAMPLES} for Wilson/McNemar. Fix: re-run both arms with --generate --count 30.",
                rows.len()
            ));
        }
    }

    let mut raw: Vec<CategoryResult> = Vec::new();
    for (category, rows) in pairs {
        let n = rows.len();
        let before_pass = rows.iter().filter(|(b, _)| b.passed).count();
        let after_pass = rows.iter().filter(|(_, a)| a.passed).count();
        let b = rows.iter().filter(|(x, y)| x.passed && !y.passed).count();
        let c = rows.iter().filter(|(x, y)| !x.passed && y.passed).count();
        raw.push(CategoryResult {
            category: category.to_string(),
            n,
            before_pass,
            after_pass,
            delta_pp: (after_pass as f64 - before_pass as f64) / n as f64 * 100.0,
            before_ci: wilson_interval(before_pass, n),
            after_ci: wilson_interval(after_pass, n),
            mcnemar_p: mcnemar_exact(b, c),
            holm_p: 0.0,
        });
    }
    let p_values: Vec<f64> = raw.iter().map(|r| r.mcnemar_p).collect();
    let adjusted = holm_adjust(&p_values);
    for (row, p) in raw.iter_mut().zip(adjusted) { row.holm_p = p; }

    let floor_ok = raw.iter().all(|r| r.delta_pp >= -FLOOR_PP - 1e-9);
    let significant_decline = raw.iter().any(|r| r.delta_pp < 0.0 && r.holm_p < ALPHA);
    let pass_gate = floor_ok && !significant_decline;
    Ok(Analysis { categories: raw, floor_ok, significant_decline, pass_gate })
}
