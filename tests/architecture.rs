use anvil::json::Json;
use anvil::state::Workflow;
use anvil::{spec_from_json, Metrics, Verdict};

const SPEC: &str = r#"{
  "edits": [
    {"layer": 12, "matrix": "down_proj", "axis": "row", "indices": [7, 9], "value": "zero"},
    {"layer": 14, "matrix": "down_proj", "axis": "col", "indices": [3], "value": {"scale": 2.0}}
  ]
}"#;

const BASE: Metrics = Metrics { passed: 10, total: 20, median_tok_s: 10.0 };
const WIN: Metrics = Metrics { passed: 13, total: 20, median_tok_s: 10.0 };

#[test]
fn pure_json_parser_reads_a_programmer_spec() {
    let root = Json::parse(SPEC).expect("valid spec JSON");
    let spec = spec_from_json(&root).expect("valid edit spec");
    assert_eq!(spec.total_indices(), 3);
    let edits: Vec<_> = spec.iter().collect();
    assert_eq!(edits[0].axis(), anvil::Axis::Row);
    assert_eq!(edits[1].value(), anvil::Value::Scale(2.0));
}

#[test]
fn pure_json_parser_rejects_malformed_and_trailing_bytes() {
    assert!(Json::parse("{").is_err());
    assert!(Json::parse(r#"{"a":1} trailing"#).is_err());
    assert!(Json::parse(r#"{"a":1,}"#).is_err());
}

#[test]
fn workflow_walks_the_explicit_state_machine() {
    let (flow, effect) = Workflow::start(SPEC.to_string())
        .parse().expect("parse")
        .validate(30).expect("validate")
        .apply().expect("apply");
    assert_eq!(flow.state_name(), "Applied");
    assert!(format!("{effect:?}").contains("Applied"));

    let (flow, effect) = flow.measure(WIN, vec![Metrics { passed: 11, total: 20, median_tok_s: 10.0 }])
        .expect("measure").judge(BASE, 0.0).expect("judge");
    assert_eq!(flow.state_name(), "Judged");
    assert!(format!("{effect:?}").contains("Adopt"));
}

#[test]
fn workflow_refuses_illegal_transitions() {
    let draft = Workflow::start(SPEC.to_string());
    assert!(draft.clone().validate(30).is_err(), "cannot validate before parse");
    let parsed = draft.parse().expect("parse");
    assert!(parsed.clone().judge(BASE, 0.0).is_err(), "cannot judge before measure");
    let applied = parsed.validate(30).expect("validate").apply().expect("apply").0;
    assert!(applied.clone().judge(BASE, 0.0).is_err(), "cannot judge before measure");
    let _ = BASE;
    let _ = Verdict::Adopt;
}

#[test]
fn core_modules_import_no_io() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for name in ["src/lib.rs", "src/json.rs", "src/state.rs", "src/gguf.rs", "src/quant.rs",
        "src/harness.rs", "src/analyst.rs", "src/bench.rs", "src/itemgen.rs", "src/stats.rs",
        "src/gate.rs"] {
        let src = std::fs::read_to_string(root.join(name)).expect("core source");
        for banned in ["std::fs", "std::env", "std::process", "std::time", "std::net"] {
            assert!(!src.contains(banned), "{name} must not import {banned} (I/O belongs in the shell)");
        }
    }
}
