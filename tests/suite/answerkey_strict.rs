use anvil::answerkey::validate_exam;
use anvil::bench::FrozenExam;

fn exam(checks: &str) -> FrozenExam {
    let text = format!(
        r#"{{"name":"t","items":[{{"id":"x","family":"reasoning","category":"reasoning",
        "prompt":"What is 2 + 2? Reply with only the number.","checks":{checks}}}]}}"#
    );
    FrozenExam::from_json(&text).unwrap()
}

#[test]
fn validator_refuses_an_unrecognized_check_shape() {
    // A check with no known key must not pass silently.
    let err = validate_exam(&exam(r#"[{"bogus":"anything"}]"#)).unwrap_err();
    assert!(err.contains("unrecognized"), "{err}");
}

#[test]
fn validator_refuses_an_empty_check() {
    let err = validate_exam(&exam(r#"[{}]"#)).unwrap_err();
    assert!(err.contains("unrecognized"), "{err}");
}

#[test]
fn validator_accepts_all_declared_check_types() {
    // Each declared check type must be accepted structurally.
    let text = r#"{"name":"t","items":[
      {"id":"a","family":"reasoning","category":"reasoning","prompt":"p",
       "checks":[{"exact":"a"},{"contains":"b"},{"choice":"c"},{"oneOf":["d"]},
                 {"regex":"e"},{"jsSyntax":"f"},{"number":4},{"type":"exact"},
                 {"jsTests":{"entry":"p","cases":[{"args":[],"expect":0}]}}]}
    ]}"#;
    let e = FrozenExam::from_json(text).unwrap();
    assert!(validate_exam(&e).is_ok(), "{:?}", validate_exam(&e));
}
