use anvil::bench::{compare_arms, Arm, FrozenExam, Verdict};

const EXAM: &str = r#"{
  "name": "anvil-frozen-v1",
  "items": [
    {"id":"code-1","family":"coding","prompt":"write add","checks":[{"exact":"add"}]},
    {"id":"comp-1","family":"comprehension","prompt":"read this","checks":[{"contains":"42"}]},
    {"id":"recall-1","family":"recall","prompt":"remember this","checks":[{"number":7,"tol":0.5}]}
  ]
}"#;

#[test]
fn full_modelduck_exam_is_pinned() {
    let text = include_str!("../../exam/frozen-full-v1.json");
    let exam = FrozenExam::from_json(text).expect("full exam");
    assert_eq!(exam.items.len(), 282);
    assert_eq!(exam.families(), vec!["coding", "comprehension", "reasoning", "recall"]);
    for category in ["context", "code-long", "bugfix-long", "bugfix-repo", "public-code", "reasoning"] {
        assert!(exam.items.iter().any(|i| i.category == category), "missing category {category}");
    }
    assert_eq!(exam.hash(), 0x6304c69e67aa2727, "full exam identity changed; re-pin deliberately");
    assert!(FrozenExam::from_json(
        r#"{"items":[{"id":"u","family":"coding","prompt":"café","checks":[]}]}"#
    ).is_ok(), "UTF-8 prompts must parse");
}

#[test]
fn fresh_categories_have_enough_items_for_statistics() {
    // A fixed exam can be overfit; the statistical floor applies to freshly
    // generated confirmation items selected by a human-chosen seed (G-004).
    for category in ["reasoning", "recall", "context", "comprehension", "coding",
        "code-long", "bugfix", "bugfix-long", "bugfix-repo", "public-code", "code-repo"] {
        let items = anvil::itemgen::generate(category, 7, 30);
        assert_eq!(items.len(), 30, "category {category} has too few fresh items");
    }
}

#[test]
fn frozen_exam_has_the_three_families_and_a_stable_hash() {
    let exam = FrozenExam::from_json(EXAM).unwrap();
    assert_eq!(exam.items.len(), 3);
    assert_eq!(exam.families(), vec!["coding", "comprehension", "recall"]);
    assert_eq!(exam.hash(), FrozenExam::from_json(EXAM).unwrap().hash());
    assert!(FrozenExam::from_json(r#"{"items":[{"id":"x","family":"other"}]}"#).is_err());
}

#[test]
fn median_ignores_outliers() {
    assert_eq!(anvil::bench::median(&[100.0, 90.0, 5000.0]), 100.0);
    assert_eq!(anvil::bench::median(&[]), 0.0);
}

#[test]
fn before_after_comparison_uses_quality_and_speed() {
    let before = Arm::new("before".into(), 10, 20, 100.0, 10.0);
    let faster = Arm::new("after".into(), 13, 20, 90.0, 12.0);
    let d = compare_arms(&before, &faster);
    assert!((d.item_delta_pp - 15.0).abs() < 1e-9);
    assert!(d.speed_ratio > 1.0);
    assert_eq!(d.verdict, Verdict::Adopt);

    // Quality wins even when the candidate is slower; the speed loss is logged, not vetoed.
    let slower = Arm::new("after".into(), 13, 20, 200.0, 5.0);
    let d = compare_arms(&before, &slower);
    assert_eq!(d.verdict, Verdict::Adopt, "quality increase outranks speed");
    assert!(d.speed_ratio < 1.0, "speed regression must still be measured");
    assert_eq!(d.before_ms, 100.0);
    assert_eq!(d.after_ms, 200.0);

    // A faster candidate with worse quality is rejected: quality is first.
    let weaker = Arm::new("after".into(), 9, 20, 50.0, 20.0);
    assert_eq!(compare_arms(&before, &weaker).verdict, Verdict::Reject);

    // Equal quality: speed decides.
    let equal = Arm::new("after".into(), 10, 20, 200.0, 5.0);
    assert_eq!(compare_arms(&before, &equal).verdict, Verdict::Tradeoff);
    assert!(Arm::from_json("{}").is_err());
}
