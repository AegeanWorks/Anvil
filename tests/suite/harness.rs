use anvil::harness::{
    control_indices, freeze, manifest_from_json, regrade, Report,
};
use anvil::json::Json;
use anvil::state::Workflow;
use anvil::{ Metrics, Verdict };

const ITEMS: &str = r#"{
  "items": [
    {"id": "a", "prompt": "p1", "checks": [{"exact": "yes"}]},
    {"id": "b", "prompt": "p2", "checks": [{"contains": "42"}, {"number": 42.0, "tol": 0.5}]}
  ]
}"#;

const GENS: &str = r#"{
  "gens": [
    {"id": "a", "text": "yes"},
    {"id": "b", "text": "value 42.0 here"}
  ]
}"#;

fn setup() -> (anvil::harness::ItemSet, anvil::harness::Manifest, Vec<anvil::harness::Generation>) {
    let items = anvil::harness::ItemSet::from_json(&Json::parse(ITEMS).unwrap()).unwrap();
    let manifest = freeze(&items, "anvil-test");
    let gens = anvil::harness::gens_from_json(&Json::parse(GENS).unwrap()).unwrap();
    (items, manifest, gens)
}

#[test]
fn frozen_hash_is_stable_and_detects_an_item_change() {
    let (items, manifest, _) = setup();
    assert_eq!(manifest.hash, freeze(&items, "anvil-test").hash);
    assert_eq!(manifest.ids, vec!["a", "b"]);
    let root = Json::parse(&format!(r#"{{"hash":{},"ids":["a","b"],"pin":"anvil-test"}}"#, manifest.hash)).unwrap();
    assert_eq!(manifest_from_json(&root).unwrap().hash, manifest.hash);

    let changed = r#"{"items":[{"id":"a","prompt":"CHANGED","checks":[{"exact":"yes"}]}]}"#;
    let other = anvil::harness::ItemSet::from_json(&Json::parse(changed).unwrap()).unwrap();
    assert_ne!(freeze(&other, "anvil-test").hash, manifest.hash);
}

#[test]
fn itemset_hash_pins_legacy_byte_stream_value() {
    // Pinned from the old two-pass canonical-String hash. The incremental
    // FNV-1a writer must stream identical bytes for every check kind and
    // separator, including f64 formatting edges (42.0 -> "42", 0.0 -> "0").
    let set = anvil::harness::ItemSet {
        items: vec![
            anvil::harness::Item {
                id: "alpha".into(),
                prompt: "what is 2+2?".into(),
                checks: vec![
                    anvil::harness::Check::Exact("4".into()),
                    anvil::harness::Check::Contains("answer".into()),
                    anvil::harness::Check::Numeric { expected: 3.5, tol: 0.25 },
                    anvil::harness::Check::Numeric { expected: 42.0, tol: 0.5 },
                    anvil::harness::Check::Numeric { expected: -1.5, tol: 0.0 },
                ],
            },
            anvil::harness::Item {
                id: "beta".into(),
                prompt: "say hi".into(),
                checks: vec![anvil::harness::Check::Exact("hi".into())],
            },
            anvil::harness::Item {
                id: "gamma".into(),
                prompt: String::new(),
                checks: vec![],
            },
        ],
    };
    assert_eq!(set.hash(), 15_980_293_065_609_821_991u64);
}

#[test]
fn regrade_requires_exact_coverage_and_computes_metrics() {
    let (items, manifest, gens) = setup();
    let m = regrade(&items, &manifest, &gens).expect("full coverage");
    assert_eq!((m.passed, m.total), (2, 2));
    assert!((m.quality_per_sec() - 0.0).abs() < 1e-9 || m.median_tok_s == 0.0);

    let subset = vec![gens[0].clone()];
    assert!(regrade(&items, &manifest, &subset).is_err(), "subset must fail");
    let duplicate = vec![gens[0].clone(), gens[0].clone(), gens[1].clone()];
    assert!(regrade(&items, &manifest, &duplicate).is_err(), "duplicate must fail");

    let mut changed = manifest.clone();
    changed.hash += 1;
    assert!(regrade(&items, &changed, &gens).is_err(), "pin drift must fail");
}

#[test]
fn random_controls_are_deterministic_and_distinct() {
    let a = control_indices(42, 10, 3);
    let b = control_indices(42, 10, 3);
    assert_eq!(a, b);
    assert_eq!(a.len(), 3);
    let mut sorted = a.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), 3);
    assert!(a.iter().all(|i| *i < 10));
    assert_ne!(a, control_indices(43, 10, 3));
}

const SPEC: &str = r#"{"edits":[{"layer":0,"matrix":"down_proj","axis":"row","indices":[0],"value":"zero"}]}"#;
const FOUR: &str = r#"{"passed":1,"total":2,"median_tok_s":5.0}"#;
const WIN: &str = r#"{"passed":2,"total":2,"median_tok_s":5.0}"#;

#[test]
fn report_is_an_explicit_state_machine_effect() {
    let (items, manifest, gens) = setup();
    let metrics = regrade(&items, &manifest, &gens).unwrap();
    let report = Report::new(metrics, Verdict::Adopt, manifest.hash);
    assert!(anvil::harness::report_text(&report).contains("qualityPerSec"));

    let (flow, _) = Workflow::start(SPEC.to_string())
        .parse().unwrap()
        .validate(30).unwrap()
        .apply().unwrap();
    let base = anvil::metrics_from_json(&Json::parse(FOUR).unwrap()).unwrap();
    let candidate = anvil::metrics_from_json(&Json::parse(WIN).unwrap()).unwrap();
    let (flow, _) = flow.measure(candidate, vec![]).unwrap().judge(base, 0.0).unwrap();
    let (flow, effect) = flow.report(report.clone()).expect("report transition");
    assert_eq!(flow.state_name(), "Reported");
    assert!(format!("{effect:?}").contains("WriteReport"));
    assert!(flow.clone().report(report).is_err(), "report twice is illegal");
    let _ = Metrics { passed: 0, total: 0, median_tok_s: 0.0 };
}
