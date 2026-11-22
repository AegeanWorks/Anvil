use anvil::harness::{article_claims, Report};
use anvil::json::Json;
use anvil::state::Workflow;
use anvil::{Metrics, Verdict};

const LOG: &str = concat!(
    "{\"spec_digest\":\"aaaa\",\"passed\":13,\"total\":20,\"median_tok_s\":10.0,\"qualityPerSec\":6.5,\"verdict\":\"Adopt\"}\n",
    "{\"spec_digest\":\"bbbb\",\"passed\":10,\"total\":20,\"median_tok_s\":10.0,\"qualityPerSec\":5.0,\"verdict\":\"Reject\"}\n"
);

const SIGNALS: &str = r#"{
  "constraints": {"max_edits": 2, "allowed_layers": [0]},
  "signals": [
    {"layer":0,"matrix":"down_proj","axis":"row","unit":1,"score":0.9,"direction":"zero"}
  ]
}"#;

#[test]
fn measurement_log_feeds_back_into_signal_scores() {
    let factor = anvil::analyst::feedback_factor(LOG);
    assert!((factor - 0.55).abs() < 1e-9, "Adopt 1.1 x Reject 0.5 = 0.55, got {factor}");
    let adjusted = anvil::analyst::feedback_text(SIGNALS, LOG).expect("feedback");
    assert!(adjusted.contains("0.495"), "0.9 * 0.55 must be reflected: {adjusted}");
    let root = Json::parse(&adjusted).unwrap();
    assert_eq!(root.get("signals").and_then(|v| v.as_array()).unwrap().len(), 1);
}

#[test]
fn article_claims_are_citable_and_fail_on_empty_log() {
    let md = article_claims(LOG).expect("claims");
    assert!(md.contains("aaaa") && md.contains("bbbb"));
    assert!(md.contains("qualityPerSec") && md.contains("ADR-004"));
    assert!(article_claims("").is_err());
}

const SPEC: &str = r#"{"edits":[{"layer":0,"matrix":"down_proj","axis":"row","indices":[1],"value":"zero"}]}"#;

#[test]
fn article_publication_is_an_explicit_effect() {
    let report = Report { metrics: Metrics { passed: 1, total: 1, median_tok_s: 1.0 }, verdict: Verdict::Adopt, manifest_hash: 1 };
    let flow = Workflow::start(SPEC.to_string())
        .parse().unwrap().validate(30).unwrap().apply().unwrap().0
        .measure(Metrics { passed: 1, total: 1, median_tok_s: 1.0 }, vec![])
        .unwrap().judge(Metrics { passed: 0, total: 1, median_tok_s: 1.0 }, 0.0).unwrap().0
        .report(report).unwrap().0;
    assert_eq!(flow.state_name(), "Reported");
    let (flow, effect) = flow.articles("# Claims\n".into()).expect("article effect");
    assert_eq!(flow.state_name(), "Published");
    assert!(format!("{effect:?}").contains("WriteArticle"));
    assert!(flow.articles("again".into()).is_err(), "publish twice is illegal");
}
