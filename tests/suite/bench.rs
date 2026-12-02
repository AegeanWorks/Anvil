use anvil::bench::{compare_arms, Arm, ExamItem, FrozenExam, Verdict};
use anvil::json::Json;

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
fn small_exam_hash_byte_stream_is_pinned() {
    // Pins the exact FNV-1a byte stream (name + U+001F/U+001E-delimited
    // fields + Debug of checks) so an accidental separator or formatting
    // drift breaks the suite. Value captured from the original two-pass impl.
    let exam = FrozenExam::from_json(EXAM).unwrap();
    assert_eq!(exam.hash(), 0x2afa3189721b1da7, "small exam hash byte stream changed; re-pin deliberately");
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
// ---- Owned-extraction parity oracle ---------------------------------------
// A literal copy of the pre-change FrozenExam::from_json. Kept in the test so
// every crafted exam is checked against the exact legacy values AND the exact
// legacy error strings; any drift in the owned path is a test failure.
fn legacy_from_json(text: &str) -> Result<FrozenExam, String> {
    let root = Json::parse(text)?;
    let name = root.get("name").and_then(|v| v.as_str()).unwrap_or("unnamed").to_string();
    let arr = root.get("items").and_then(|v| v.as_array())
        .ok_or_else(|| "Why: frozen exam needs an 'items' array.".to_string())?;
    let mut items = Vec::new();
    for (i, entry) in arr.iter().enumerate() {
        let id = entry.get("id").and_then(|v| v.as_str())
            .ok_or_else(|| format!("Why: exam item {i} has no id."))?.to_string();
        let family = entry.get("family").and_then(|v| v.as_str())
            .ok_or_else(|| format!("Why: exam item {id} has no family."))?.to_string();
        if !matches!(family.as_str(), "coding" | "comprehension" | "recall" | "reasoning") {
            return Err(format!("Why: item {id} has unknown family {family:?}. Fix: use coding, comprehension, recall or reasoning."));
        }
        let category = entry.get("category").and_then(|v| v.as_str()).unwrap_or(&family).to_string();
        let prompt = entry.get("prompt").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let checks = entry.get("checks").and_then(|v| v.as_array()).unwrap_or(&[]).to_vec();
        items.push(ExamItem { id, family, category, prompt, checks });
    }
    Ok(FrozenExam { name, items })
}

fn assert_owned_parity(label: &str, text: &str) {
    let expected = legacy_from_json(text);
    // Public &str path and the additive owned path must both match the oracle.
    assert_eq!(FrozenExam::from_json(text), expected, "{label}: from_json drifted");
    let owned = Json::parse(text).and_then(FrozenExam::from_json_owned);
    assert_eq!(owned, expected, "{label}: from_json_owned drifted");
    if let (Some(new), Some(old)) = (owned.as_ref().ok(), expected.as_ref().ok()) {
        // Fields are already covered by PartialEq; pin hash/ids/families/te
        // xt explicitly so a future accessor change is also caught.
        assert_eq!(new.hash(), old.hash(), "{label}: hash drifted");
        assert_eq!(new.ids(), old.ids(), "{label}: ids drifted");
        assert_eq!(new.families(), old.families(), "{label}: families drifted");
        for (a, b) in new.items.iter().zip(old.items.iter()) {
            assert_eq!(a.category, b.category, "{label}: category drifted");
            assert_eq!(a.prompt, b.prompt, "{label}: prompt drifted");
            assert_eq!(a.checks, b.checks, "{label}: checks drifted");
        }
    }
}

#[test]
fn owned_extraction_matches_legacy_for_valid_exams_and_defaults() {
    let cases = [
        ("full", EXAM),
        ("defaults", r#"{"name":"n","items":[{"id":"a","family":"coding"},{"id":"b","family":"reasoning","category":"ctx","prompt":"p","checks":[{"exact":"x"},[1,2],null,true,3.5]}]}"#),
        ("empty-items", r#"{"items":[]}"#),
        ("no-name", r#"{"items":[{"id":"x","family":"recall"}]}"#),
        ("wrong-name-type", r#"{"name":5,"items":[]}"#),
        ("wrong-field-types-fall-back", r#"{"items":[{"id":"x","family":"coding","category":7,"prompt":9,"checks":"no"}]}"#),
    ];
    for (label, text) in cases { assert_owned_parity(label, text); }
}

#[test]
fn owned_extraction_matches_legacy_error_strings() {
    let cases = [
        ("missing-items", r#"{"name":"n"}"#),
        ("items-wrong-type", r#"{"items":{}}"#),
        ("non-object-item", r#"{"items":[42]}"#),
        ("missing-id", r#"{"items":[{"family":"coding"}]}"#),
        ("missing-family", r#"{"items":[{"id":"x"}]}"#),
        ("id-wrong-type", r#"{"items":[{"id":7,"family":"coding"}]}"#),
        ("family-wrong-type", r#"{"items":[{"id":"x","family":7}]}"#),
        ("unknown-family", r#"{"items":[{"id":"x","family":"other"}]}"#),
        ("unknown-family-escapes", r#"{"items":[{"id":"i\"d","family":"weird\n🙂"}]}"#),
        ("index-in-error", r#"{"items":[{"id":"ok","family":"coding"},{"family":"recall"}]}"#),
        ("parse-error", "{"),
        ("parse-error-2", "not json"),
    ];
    for (label, text) in cases { assert_owned_parity(label, text); }
}

#[test]
fn owned_extraction_matches_legacy_for_unicode() {
    let cases = [
        ("unicode-fields", r#"{"name":"é漢🙂","items":[{"id":"i-🙂","family":"recall","category":"café","prompt":"🙂 \" \\ \n 漢","checks":[{"s":"🙂"}]}]}"#),
        ("unicode-unknown-family", r#"{"items":[{"id":"🙂","family":"kód"}]}"#),
        ("unicode-defaults", r#"{"items":[{"id":"é","family":"coding","prompt":"🙂"}]}"#),
    ];
    for (label, text) in cases { assert_owned_parity(label, text); }
}

#[test]
fn owned_extraction_matches_legacy_first_key_wins_with_duplicates() {
    let cases = [
        ("dup-name-first-wins", r#"{"name":"first","name":"second","items":[]}"#),
        ("dup-name-first-wrong-type", r#"{"name":7,"name":"second","items":[]}"#),
        ("dup-items-first-wins", r#"{"items":[],"items":[{"id":"x","family":"coding"}]}"#),
        ("dup-item-fields-first-wins", r#"{"items":[{"id":"first","id":"second","family":"coding","family":"recall","category":"a","category":"b","prompt":"p1","prompt":"p2","checks":[{"k":1}],"checks":[{"k":2}]}]}"#),
        ("dup-id-first-wrong-type", r#"{"items":[{"id":7,"id":"second","family":"coding"}]}"#),
        ("dup-family-first-wrong-type", r#"{"items":[{"id":"x","family":7,"family":"coding"}]}"#),
        ("dup-defaults-first-wrong-type", r#"{"items":[{"id":"x","family":"coding","category":7,"category":"late","prompt":false,"prompt":"late","checks":{},"checks":[1]}]}"#),
    ];
    for (label, text) in cases { assert_owned_parity(label, text); }
}
