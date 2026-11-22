use anvil::stats::{
    analyze, holm_adjust, mcnemar_exact, outcomes_from_json, wilson_interval, ItemOutcome,
};

fn outcome(id: &str, category: &str, passed: bool) -> ItemOutcome {
    ItemOutcome { id: id.to_string(), category: category.to_string(), passed }
}

#[test]
fn wilson_intervals_are_bounded_and_narrow_with_more_data() {
    let (lo, hi) = wilson_interval(15, 30);
    assert!((lo - 0.3315).abs() < 0.01, "lower {lo}");
    assert!((hi - 0.6685).abs() < 0.01, "upper {hi}");
    let (lo0, hi0) = wilson_interval(0, 30);
    assert_eq!(lo0, 0.0);
    assert!(hi0 > 0.0 && hi0 < 0.2, "upper for 0/30 is {hi0}");
    assert_eq!(wilson_interval(0, 0), (0.0, 1.0), "no data means total uncertainty");
    let (lo1, hi1) = wilson_interval(150, 300);
    assert!(hi1 - lo1 < hi - lo, "larger n must narrow the interval");
}

#[test]
fn mcnemar_exact_is_symmetric_and_bounded() {
    assert!((mcnemar_exact(0, 10) - 0.001953125).abs() < 1e-9);
    assert_eq!(mcnemar_exact(0, 10), mcnemar_exact(10, 0));
    assert_eq!(mcnemar_exact(0, 0), 1.0, "no discordant pairs is no evidence");
    assert_eq!(mcnemar_exact(5, 5), 1.0);
    assert!(mcnemar_exact(0, 30) < 0.05);
}

#[test]
fn holm_adjust_is_monotone_and_caps_at_one() {
    let adjusted = holm_adjust(&[0.01, 0.04, 0.03]);
    assert!((adjusted[0] - 0.03).abs() < 1e-9, "{adjusted:?}");
    assert!((adjusted[1] - 0.06).abs() < 1e-9, "{adjusted:?}");
    assert!((adjusted[2] - 0.06).abs() < 1e-9, "{adjusted:?}");
    assert!(holm_adjust(&[0.9, 0.8]).iter().all(|p| *p <= 1.0));
}

#[test]
fn outcomes_parser_fails_closed() {
    let text = r#"{"outcomes":[{"id":"a","category":"reasoning","passed":true}]}"#;
    let parsed = outcomes_from_json(text).unwrap();
    assert_eq!(parsed, vec![outcome("a", "reasoning", true)]);
    assert!(outcomes_from_json(r#"{"outcomes":[]}"#).unwrap().is_empty());
    assert!(outcomes_from_json(r#"{"outcomes":[{"id":"a","category":"x"}]}"#).is_err());
    assert!(outcomes_from_json(r#"{}"#).is_err());
}

#[test]
fn analysis_rejects_mismatched_item_sets() {
    let before = vec![outcome("a", "reasoning", true), outcome("b", "reasoning", false)];
    let after = vec![outcome("a", "reasoning", true)];
    assert!(analyze(&before, &after).is_err(), "a subset must not score as full coverage");
    let dup = vec![outcome("a", "reasoning", true), outcome("a", "reasoning", true)];
    assert!(analyze(&before, &dup).is_err(), "duplicate ids must be refused");
    let moved = vec![outcome("a", "reasoning", true), outcome("b", "recall", false)];
    assert!(analyze(&before, &moved).is_err(), "category drift must be refused");
}

fn paired_exam() -> (Vec<ItemOutcome>, Vec<ItemOutcome>) {
    // 30 reasoning items: before 10 pass, after 22 pass; b=1, c=13.
    let mut before = Vec::new();
    let mut after = Vec::new();
    for i in 0..30 {
        let id = format!("r{i}");
        let pass_before = i < 10;
        let pass_after = (i >= 1 && i < 10) || (i >= 10 && i < 23);
        before.push(outcome(&id, "reasoning", pass_before));
        after.push(outcome(&id, "reasoning", pass_after));
    }
    (before, after)
}

#[test]
fn analysis_pairs_items_per_category() {
    let (before, after) = paired_exam();
    let analysis = analyze(&before, &after).unwrap();
    assert_eq!(analysis.categories.len(), 1);
    let row = &analysis.categories[0];
    assert_eq!(row.category, "reasoning");
    assert_eq!(row.n, 30);
    assert_eq!(row.before_pass, 10);
    assert_eq!(row.after_pass, 22);
    assert!((row.delta_pp - 40.0).abs() < 1e-9, "delta {0}", row.delta_pp);
    assert!(row.mcnemar_p < 0.05, "b=1,c=13 must be significant: {0}", row.mcnemar_p);
    assert!((row.holm_p - row.mcnemar_p).abs() < 1e-9, "single family Holm is identity");
    assert!(analysis.pass_gate && !analysis.significant_decline && analysis.floor_ok);
}

#[test]
fn analysis_refuses_underpowered_categories() {
    let before: Vec<ItemOutcome> = (0..10)
        .map(|i| outcome(&format!("r{i}"), "reasoning", i % 2 == 0))
        .collect();
    let err = analyze(&before, &before.clone()).unwrap_err();
    assert!(err.contains("30") && err.contains("reasoning"), "{err}");
}

#[test]
fn analysis_flags_significant_decline() {
    let (before, after) = paired_exam();
    // Reversing the arms gives b=13, c=1: a 40pp drop with the same evidence.
    let analysis = analyze(&after, &before).unwrap();
    let row = &analysis.categories[0];
    assert!((row.delta_pp + 40.0).abs() < 1e-9);
    assert!(row.mcnemar_p < 0.05);
    assert!(analysis.significant_decline, "a significant drop must be named");
    assert!(!analysis.floor_ok, "a 40pp drop breaks the 5pp floor");
    assert!(!analysis.pass_gate, "a decline must fail the gate");
}
