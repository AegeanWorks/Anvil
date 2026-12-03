//! Tests for the `anvil distill` config validation (wave47: distillation
//! workflow integrated into anvil). PRINCIPLE-014 failing-first: written
//! before src/distill.rs existed.
use anvil::distill::{stage_of, validate_config};

const GOOD: &str = r#"{
  "student": {"gguf": "m.gguf", "port": 8300, "hf_name": "HuggingFaceTB/SmolLM2-135M-Instruct"},
  "donor": {"port": 8302},
  "synth": {"per_family": 60, "families": ["recall"], "replay_families": ["coding"]},
  "train": {"r": 16, "alpha": 32, "epochs": 2, "lr": 5e-5, "batch_rows": 100},
  "paths": {"state_dir": "runs/distill/x", "convert_script": "c.py", "out_gguf": "o.gguf"},
  "gate": {"exams": "exam/x", "grader": "node probes/grade_checks.mjs", "baseline_cache": "runs/distill/x/base.json"},
  "chain": {"experiment": "SCI-061"}
}"#;

#[test]
fn good_config_passes() {
    let root = anvil::json::Json::parse(GOOD).expect("parse");
    assert!(validate_config(&root).is_ok());
}

#[test]
fn missing_top_level_key_rejects() {
    let bad = r#"{ "student": {"gguf": "m.gguf", "port": 8300} }"#;
    let root = anvil::json::Json::parse(bad).expect("parse");
    let err = validate_config(&root).expect_err("must reject");
    assert!(err.contains("Why:"), "error must carry Why: {err}");
    assert!(err.contains("Fix:"), "error must carry Fix: {err}");
}

#[test]
fn unknown_stage_rejects() {
    assert!(stage_of("synth").is_ok());
    assert!(stage_of("train").is_ok());
    assert!(stage_of("merge").is_ok());
    assert!(stage_of("gate").is_ok());
    assert!(stage_of("adopt").is_ok());
    assert!(stage_of("sweep").is_err());
}

#[test]
fn port_out_of_range_rejects() {
    let bad = GOOD.replace("\"port\": 8300", "\"port\": 99999");
    let root = anvil::json::Json::parse(&bad).expect("parse");
    let err = validate_config(&root).expect_err("must reject");
    assert!(err.contains("port"), "error must name port: {err}");
}

#[test]
fn batch_rows_must_be_positive() {
    let bad = GOOD.replace("\"batch_rows\": 100", "\"batch_rows\": 0");
    let root = anvil::json::Json::parse(&bad).expect("parse");
    let err = validate_config(&root).expect_err("must reject");
    assert!(err.contains("batch_rows"), "error must name batch_rows: {err}");
}
