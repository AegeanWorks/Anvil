//! Pure significance testing for paired exam runs. No I/O, no clock, no randomness.
//! The shell supplies outcomes as values; every number here is reproducible.

use std::collections::{BTreeMap, HashMap};

use crate::json::Json;

const Z_95: f64 = 1.959963984540054;
const ALPHA: f64 = 0.05;
const FLOOR_PP: f64 = 5.0;
const MIN_CATEGORY_SAMPLES: usize = 30;

/// Deterministic 64-bit FNV-1a hasher for the short, trusted item ids used by
/// the paired sweep. The standard library's default hasher is SipHash-1-3, a
/// keyed cryptographic hash randomized per process. That is useful against
/// attacker-controlled keys, but here the ids come from the exam the shell
/// just ran, and the sweep only ever does point lookups -- it never iterates
/// the hash table, so hash order is not observable. FNV-1a is a plain,
/// seed-free byte hash: same cost class, no per-process key setup, and it
/// removes the SipHash passes from the hot path. Collisions cannot change a
/// verdict: the table still compares keys for equality, so a collision costs
/// a few cycles and nothing else.
#[derive(Clone, Copy, Default)]
struct FnvBuildHasher;

struct FnvHasher(u64);

impl std::hash::Hasher for FnvHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= byte as u64;
            self.0 = self.0.wrapping_mul(0x1000_0000_01b3);
        }
    }
    fn finish(&self) -> u64 { self.0 }
}

impl std::hash::BuildHasher for FnvBuildHasher {
    type Hasher = FnvHasher;
    fn build_hasher(&self) -> Self::Hasher { FnvHasher(0xcbf2_9ce4_8422_2325) }
}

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
    // One FNV table replaces the old three SipHash passes (before index,
    // after-dup HashSet, after lookup). A before entry carries its own 'matched'
    // flag: the first after item with that id marks it, a second one is a
    // duplicate, and unmarked entries at the end are the coverage shortfall.
    struct BeforeEntry<'a> {
        item: &'a ItemOutcome,
        matched: bool,
    }
    let mut index: HashMap<&str, BeforeEntry<'_>, FnvBuildHasher> = HashMap::default();
    for item in before {
        if index.insert(&item.id, BeforeEntry { item, matched: false }).is_some() {
            return Err(format!("Why: before run has duplicate item {}. Fix: re-run with unique ids.", item.id));
        }
    }
    let mut pairs: BTreeMap<&str, Vec<(&ItemOutcome, &ItemOutcome)>> = BTreeMap::new();
    let mut covered = 0usize;
    for item in after {
        let entry = index.get_mut(item.id.as_str())
            .ok_or_else(|| format!("Why: after run has item {} absent from before. Fix: use the same exam.", item.id))?;
        if entry.matched {
            return Err(format!("Why: after run has duplicate item {}. Fix: re-run with unique ids.", item.id));
        }
        entry.matched = true;
        covered += 1;
        let original = entry.item;
        if original.category != item.category {
            return Err(format!("Why: item {} changed category from {} to {}. Fix: re-freeze the exam.", item.id, original.category, item.category));
        }
        pairs.entry(&original.category).or_default().push((original, item));
    }
    if covered != before.len() {
        return Err(format!("Why: after run covers {} of {} before items. Fix: compare complete runs.", covered, before.len()));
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

#[cfg(test)]
mod parity_tests {
    //! Golden pins captured from the original SipHash implementation before
    //! the FNV rewrite. Every field (including floats), every category's
    //! position and every error byte is frozen here: a change to verdict,
    //! p-value, ordering or error text fails these tests.

    use super::*;

    fn o(id: &str, category: &str, passed: bool) -> ItemOutcome {
        ItemOutcome { id: id.into(), category: category.into(), passed }
    }

    /// Four categories inserted in non-alphabetical order. "tiny" is
    /// underpowered, "mid"/"zeta" have zero discordance, "alpha" has b=1,c=13.
    fn sweep_fixture() -> (Vec<ItemOutcome>, Vec<ItemOutcome>) {
        let mut b = Vec::new();
        let mut a = Vec::new();
        for i in 0..30 {
            let id = format!("z{i:02}");
            b.push(o(&id, "zeta", i % 2 == 0));
            a.push(o(&id, "zeta", i % 2 == 0));
        }
        for i in 0..40 {
            let id = format!("a{i:02}");
            let bp = i < 10;
            let ap = (i >= 1 && i < 10) || (i >= 10 && i < 23);
            b.push(o(&id, "alpha", bp));
            a.push(o(&id, "alpha", ap));
        }
        for i in 0..30 {
            let id = format!("m{i:02}");
            b.push(o(&id, "mid", true));
            a.push(o(&id, "mid", true));
        }
        for i in 0..2 {
            let id = format!("t{i}");
            b.push(o(&id, "tiny", i == 0));
            a.push(o(&id, "tiny", i == 1));
        }
        (b, a)
    }

    /// Two powered families with opposite-signed discordance so both Holm
    /// adjustment and the decline criterion are exercised.
    fn analysis_fixture() -> (Vec<ItemOutcome>, Vec<ItemOutcome>) {
        let mut b = Vec::new();
        let mut a = Vec::new();
        for i in 0..30 {
            let id = format!("b{i:02}");
            let bp = (i >= 1 && i < 10) || (i >= 10 && i < 23);
            let ap = i < 10;
            b.push(o(&id, "beta", bp));
            a.push(o(&id, "beta", ap));
        }
        for i in 0..40 {
            let id = format!("a{i:02}");
            let bp = i < 10;
            let ap = (i >= 1 && i < 10) || (i >= 10 && i < 23);
            b.push(o(&id, "alpha", bp));
            a.push(o(&id, "alpha", ap));
        }
        (b, a)
    }

    #[test]
    fn sweep_result_is_bit_for_bit_pinned() {
        let (b, a) = sweep_fixture();
        let r = sweep(&b, &a).unwrap();
        assert_eq!(
            format!("{r:?}"),
            r#"SweepResult { categories: [CategoryResult { category: "alpha", n: 40, before_pass: 10, after_pass: 22, delta_pp: 30.0, before_ci: (0.14187118639096302, 0.40193961420768026), after_ci: (0.39829091798932054, 0.6929469218909508), mcnemar_p: 0.0018310546875, holm_p: 0.0054931640625 }, CategoryResult { category: "mid", n: 30, before_pass: 30, after_pass: 30, delta_pp: 0.0, before_ci: (0.8864866068260312, 0.9999999999999999), after_ci: (0.8864866068260312, 0.9999999999999999), mcnemar_p: 1.0, holm_p: 1.0 }, CategoryResult { category: "zeta", n: 30, before_pass: 15, after_pass: 15, delta_pp: 0.0, before_ci: (0.33154125640533766, 0.6684587435946623), after_ci: (0.33154125640533766, 0.6684587435946623), mcnemar_p: 1.0, holm_p: 1.0 }], category_deltas: [CategoryDelta { category: "alpha", n: 40, before_pass: 10, after_pass: 22, delta_pp: 30.0 }, CategoryDelta { category: "mid", n: 30, before_pass: 30, after_pass: 30, delta_pp: 0.0 }, CategoryDelta { category: "tiny", n: 2, before_pass: 1, after_pass: 1, delta_pp: 0.0 }, CategoryDelta { category: "zeta", n: 30, before_pass: 15, after_pass: 15, delta_pp: 0.0 }], skipped_categories: 1, complete: false, pooled_p: 0.0018310546875, verdict: Adopt }"#
        );
        // Explicit ordering assertions in addition to the Debug pin.
        let cats: Vec<&str> = r.categories.iter().map(|c| c.category.as_str()).collect();
        assert_eq!(cats, vec!["alpha", "mid", "zeta"]);
        let deltas: Vec<&str> = r.category_deltas.iter().map(|c| c.category.as_str()).collect();
        assert_eq!(deltas, vec!["alpha", "mid", "tiny", "zeta"]);
        assert_eq!(r.verdict, Verdict::Adopt);
        assert!(!r.complete && r.skipped_categories == 1);
    }

    #[test]
    fn analysis_is_bit_for_bit_pinned() {
        let (b, a) = analysis_fixture();
        let an = analyze(&b, &a).unwrap();
        assert_eq!(
            format!("{an:?}"),
            r#"Analysis { categories: [CategoryResult { category: "alpha", n: 40, before_pass: 10, after_pass: 22, delta_pp: 30.0, before_ci: (0.14187118639096302, 0.40193961420768026), after_ci: (0.39829091798932054, 0.6929469218909508), mcnemar_p: 0.0018310546875, holm_p: 0.003662109375 }, CategoryResult { category: "beta", n: 30, before_pass: 22, after_pass: 10, delta_pp: -40.0, before_ci: (0.555520383048111, 0.8581733668040368), after_ci: (0.19230498083676134, 0.5121994835545616), mcnemar_p: 0.0018310546875, holm_p: 0.003662109375 }], floor_ok: false, significant_decline: true, pass_gate: false }"#
        );
        let cats: Vec<&str> = an.categories.iter().map(|c| c.category.as_str()).collect();
        assert_eq!(cats, vec!["alpha", "beta"]);
    }

    #[test]
    fn every_paired_error_string_is_pinned() {
        let empty: Vec<ItemOutcome> = Vec::new();
        assert_eq!(
            sweep(&empty, &empty).unwrap_err(),
            "Why: before run has no items. Fix: probe both arms."
        );

        let dupb = vec![o("a", "c", true), o("a", "c", true)];
        assert_eq!(
            sweep(&dupb, &dupb).unwrap_err(),
            "Why: before run has duplicate item a. Fix: re-run with unique ids."
        );

        let b1 = vec![o("a", "c", true), o("b", "c", false)];
        let dupa = vec![o("a", "c", true), o("a", "c", true)];
        assert_eq!(
            sweep(&b1, &dupa).unwrap_err(),
            "Why: after run has duplicate item a. Fix: re-run with unique ids."
        );

        let absent = vec![o("a", "c", true), o("x", "c", false)];
        assert_eq!(
            sweep(&b1, &absent).unwrap_err(),
            "Why: after run has item x absent from before. Fix: use the same exam."
        );

        let moved = vec![o("a", "c", true), o("b", "other", false)];
        assert_eq!(
            sweep(&b1, &moved).unwrap_err(),
            "Why: item b changed category from c to other. Fix: re-freeze the exam."
        );

        let short = vec![o("a", "c", true)];
        assert_eq!(
            sweep(&b1, &short).unwrap_err(),
            "Why: after run covers 1 of 2 before items. Fix: compare complete runs."
        );

        // An id duplicated in after but absent from before still reports the
        // missing id: the first occurrence fails the lookup before a duplicate
        // can be observed. This pins that precedence across the rewrite.
        let dup_absent = vec![o("x", "c", true), o("x", "c", false)];
        assert_eq!(
            analyze(&b1, &dup_absent).unwrap_err(),
            "Why: after run has item x absent from before. Fix: use the same exam."
        );
    }

    #[test]
    fn error_precedence_is_pinned() {
        // A before-run duplicate outranks any after-run problem.
        let dupb = vec![o("a", "c", true), o("a", "c", true)];
        let bad_after = vec![o("a", "other", true), o("z", "c", true), o("z", "c", false)];
        assert_eq!(
            analyze(&dupb, &bad_after).unwrap_err(),
            "Why: before run has duplicate item a. Fix: re-run with unique ids."
        );

        // The lookup failure is reported before a later duplicate, and an
        // earlier category mismatch is reported before a later missing id.
        let b2 = vec![o("a", "c", true), o("b", "c", false)];
        let mismatch_then_absent = vec![o("a", "other", true), o("z", "c", true)];
        assert_eq!(
            analyze(&b2, &mismatch_then_absent).unwrap_err(),
            "Why: item a changed category from c to other. Fix: re-freeze the exam."
        );

        // A duplicate in after outranks a category mismatch on that same id's
        // second occurrence (the first occurrence already matched or erred).
        let dup_then_moved = vec![o("a", "c", true), o("a", "other", true), o("b", "c", false)];
        assert_eq!(
            analyze(&b2, &dup_then_moved).unwrap_err(),
            "Why: after run has duplicate item a. Fix: re-run with unique ids."
        );
    }
}
