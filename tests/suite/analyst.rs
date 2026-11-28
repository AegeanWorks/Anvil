use anvil::state::Workflow;

const SIGNALS: &str = r#"{
  "constraints": {"max_edits": 3, "allowed_layers": [1, 2]},
  "signals": [
    {"layer": 1, "matrix": "down_proj", "axis": "row", "unit": 7, "score": 0.9, "direction": "zero"},
    {"layer": 1, "matrix": "down_proj", "axis": "row", "unit": 7, "score": 0.95, "direction": "zero"},
    {"layer": 1, "matrix": "down_proj", "axis": "row", "unit": 9, "score": 0.8, "direction": "zero"},
    {"layer": 2, "matrix": "down_proj", "axis": "row", "unit": 3, "score": 0.7, "direction": "scale:0.5"},
    {"layer": 3, "matrix": "down_proj", "axis": "row", "unit": 4, "score": 0.99, "direction": "zero", "holdout": true}
  ]
}"#;

#[test]
fn analyst_proposal_ranks_dedupes_and_caps() {
    let spec = anvil::analyst::propose(&anvil::json::Json::parse(SIGNALS).unwrap())
        .expect("bounded proposal");
    let edits: Vec<_> = spec.iter().collect();
    assert_eq!(edits.len(), 3, "cap of 3 must be honoured");
    assert_eq!(edits[0].indices(), &[7]);
    assert_eq!(edits[1].indices(), &[9]);
    assert_eq!(edits[2].indices(), &[3]);
    assert_eq!(edits[2].value(), anvil::Value::Scale(0.5));
    let text = anvil::analyst::spec_text(&spec);
    assert!(text.contains("edits"));
    assert!(text.contains("row"));
}

#[test]
fn analyst_rejects_bad_signals_and_holdout_only_input() {
    let bad = r#"{"constraints":{"max_edits":2},"signals":[{"layer":1,"matrix":"down_proj","axis":"diag","unit":1,"score":0.9,"direction":"zero"}]}"#;
    assert!(anvil::analyst::propose(&anvil::json::Json::parse(bad).unwrap()).is_err());
    let holdout_only = r#"{"constraints":{"max_edits":2},"signals":[{"layer":1,"matrix":"down_proj","axis":"row","unit":1,"score":0.9,"direction":"zero","holdout":true}]}"#;
    assert!(anvil::analyst::propose(&anvil::json::Json::parse(holdout_only).unwrap()).is_err());
}

#[test]
fn approval_is_an_explicit_gated_transition() {
    let flow = Workflow::from_analyst(SIGNALS.to_string()).expect("proposed");
    assert_eq!(flow.state_name(), "Proposed");
    assert!(flow.clone().validate(30).is_err(), "cannot validate before approval");
    assert!(flow.clone().approve("agent").is_err(), "agent cannot approve");
    let approved = flow.approve("human").expect("human approval");
    assert_eq!(approved.state_name(), "Approved");
    assert!(approved.validate(30).is_ok());
}
