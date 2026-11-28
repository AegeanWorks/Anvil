use anvil::analyst::feedback_from_delta;
use anvil::bench::{compare_arms, delta_json, parse_delta, Arm};

const SIGNALS: &str = r#"{
  "constraints": {"max_edits": 2, "allowed_layers": [0]},
  "signals": [
    {"layer":0,"matrix":"down_proj","axis":"row","unit":1,"score":0.9,"direction":"zero"}
  ]
}"#;

#[test]
fn arm_delta_json_roundtrips() {
    let before = Arm::new("before".into(), 10, 20, 100.0, 10.0);
    let after = Arm::new("after".into(), 13, 20, 90.0, 12.0);
    let delta = compare_arms(&before, &after);
    let text = delta_json(&delta);
    let back = parse_delta(&text).unwrap();
    assert_eq!(back.verdict, delta.verdict);
    assert!((back.item_delta_pp - delta.item_delta_pp).abs() < 1e-5);
    assert!((back.speed_ratio - delta.speed_ratio).abs() < 1e-5);
    assert!((back.quality_after - delta.quality_after).abs() < 1e-5);
    assert!(parse_delta("{}").is_err());
}

#[test]
fn bench_verdict_reweights_analyst_signals() {
    let before = Arm::new("before".into(), 10, 20, 100.0, 10.0);
    let adopt = compare_arms(&before, &Arm::new("after".into(), 13, 20, 90.0, 12.0));
    let tradeoff = compare_arms(&before, &Arm::new("after".into(), 10, 20, 200.0, 5.0));
    let reject = compare_arms(&before, &Arm::new("after".into(), 9, 20, 50.0, 20.0));

    let a = feedback_from_delta(SIGNALS, &adopt).unwrap();
    let t = feedback_from_delta(SIGNALS, &tradeoff).unwrap();
    let r = feedback_from_delta(SIGNALS, &reject).unwrap();
    assert!(a.contains("0.990000"), "Adopt reinforces: {a}");
    assert!(t.contains("0.810000"), "Tradeoff demotes mildly: {t}");
    assert!(r.contains("0.450000"), "Reject demotes strongly: {r}");
    assert!(feedback_from_delta("not json", &adopt).is_err());
}
