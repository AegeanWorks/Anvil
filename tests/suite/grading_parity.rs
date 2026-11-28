use anvil::grading::{grade, requires_external};
use anvil::json::Json;
use std::process::Command;

fn node_grade(answer: &str, checks: &[Json]) -> (usize, usize) {
    let payload = serde_like_json(answer, checks);
    let output = Command::new("node")
        .arg("probes/grade_checks.mjs")
        .env("ANVIL_GRADE_JSON", payload)
        .output()
        .expect("node must be installed");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let root = Json::parse(&String::from_utf8_lossy(&output.stdout)).unwrap();
    (
        root.get("passed").and_then(Json::as_u64).unwrap() as usize,
        root.get("total").and_then(Json::as_u64).unwrap() as usize,
    )
}

fn serde_like_json(answer: &str, checks: &[Json]) -> String {
    Json::Obj(vec![
        ("answer".into(), Json::Str(answer.into())),
        ("checks".into(), Json::Arr(checks.to_vec())),
    ]).to_text()
}

#[test]
fn rust_grader_matches_node_on_supported_check_forms() {
    let cases = [
        (r#"{"exact":"x"}"#, " X "),
        (r#"{"type":"exact","value":"Hello"}"#, "hello"),
        (r#"{"contains":"bc"}"#, "abcd"),
        (r#"{"type":"contains","value":"bc"}"#, "abcd"),
        (r#"{"number":42}"#, "the answer is 42"),
        (r#"{"number":-1234.5,"tol":0.01}"#, "value -1,234.50"),
        (r#"{"type":"number","value":7,"tol":0}"#, "final 7"),
        (r#"{"choice":"blue"}"#, "answer blue"),
        (r#"{"type":"choice","value":"blue"}"#, "blue"),
        (r#"{"oneOf":["red","blue"]}"#, "the answer is blue"),
        (r#"{"type":"oneOf","values":["red","blue"]}"#, "red"),
        (r#"{"unknown":"x"}"#, "x"),
    ];
    for (check_text, answer) in cases {
        let check = Json::parse(check_text).unwrap();
        assert!(!requires_external(&check), "{check_text}");
        let checks = [check];
        assert_eq!(grade(&checks, answer), node_grade(answer, &checks), "{check_text} => {answer}");
    }
}

#[test]
fn unsupported_javascript_and_regex_are_routed_to_node() {
    for check_text in [r#"{"regex":"\\d+"}"#, r#"{"jsSyntax":true}"#, r#"{"jsTests":{"entry":"f","cases":[]}}"#] {
        assert!(requires_external(&Json::parse(check_text).unwrap()), "{check_text}");
    }
}
