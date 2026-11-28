use anvil::answerkey::validate_exam;
use anvil::bench::FrozenExam;

#[test]
fn validator_accepts_a_well_formed_exam() {
    let exam = FrozenExam::from_json(include_str!("../../exam/curated-v3.json")).unwrap();
    let report = validate_exam(&exam).unwrap();
    assert!(report.checked > 100, "expected broad validation, got {}", report.checked);
    assert_eq!(report.invalid, 0, "{report:?}");
}

#[test]
fn validator_rejects_a_wrong_numeric_key() {
    let text = r#"{"name":"bad","items":[
      {"id":"x","family":"reasoning","category":"reasoning",
       "prompt":"What is 20% of 20? Reply with only the number.",
       "checks":[{"number":40,"tol":0.001}]}
    ]}"#;
    let exam = FrozenExam::from_json(text).unwrap();
    let err = validate_exam(&exam).unwrap_err();
    assert!(err.contains("answer key"), "{err}");
}

#[test]
fn validator_rejects_a_wrong_code_key() {
    // Prompt says x * 2, args [5] -> expect 15 is wrong (should be 10).
    let text = r#"{"name":"bad","items":[
      {"id":"x","family":"coding","category":"coding",
       "prompt":"Return only JavaScript code. Define function m0(x) { return x * 2; } exactly:",
       "checks":[{"jsTests":{"entry":"m0","cases":[{"args":[5],"expect":15}]}}]}
    ]}"#;
    let exam = FrozenExam::from_json(text).unwrap();
    let err = validate_exam(&exam).unwrap_err();
    assert!(err.contains("answer key"), "{err}");
}

#[test]
fn validator_rejects_a_missing_entry() {
    let text = r#"{"name":"bad","items":[
      {"id":"x","family":"coding","category":"coding",
       "prompt":"Write a function.","checks":[{"jsTests":{"entry":"nope","cases":[{"args":[1],"expect":1}]}}]}
    ]}"#;
    let exam = FrozenExam::from_json(text).unwrap();
    let err = validate_exam(&exam).unwrap_err();
    assert!(err.contains("entry"), "{err}");
}
