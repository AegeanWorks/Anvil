use anvil::analyst::{feedback_text, feedback_text_with_wall};

const SIGNALS: &str = r#"{
  "constraints": {"max_edits": 2, "allowed_layers": [0]},
  "signals": [
    {"layer":0,"matrix":"down_proj","axis":"row","unit":1,"score":0.9,"direction":"zero"}
  ]
}"#;
const LOG: &str = r#"{"spec_digest":"aaaa","family":"skill","passed":13,"total":20,"median_tok_s":10.0,"qualityPerSec":6.5,"verdict":"Adopt","ts":1,"host":"windows"}"#;
const UNCONFIRMED: &str = r#"{"families":1,"adopted":1,"rejected":0,"min_families":2,"verdict":"Unconfirmed"}"#;
const CONFIRMED: &str = r#"{"families":2,"adopted":2,"rejected":0,"min_families":2,"verdict":"Confirm"}"#;

#[test]
fn wall_verdict_reweights_next_signals() {
    let plain = feedback_text(SIGNALS, LOG).unwrap();
    let demoted = feedback_text_with_wall(SIGNALS, LOG, UNCONFIRMED).unwrap();
    let reinforced = feedback_text_with_wall(SIGNALS, LOG, CONFIRMED).unwrap();

    assert!(demoted.contains("0.495000"), "1.1 log x 0.5 wall => 0.495: {demoted}");
    assert!(reinforced.contains("1.000000"), "1.1 x 1.1 clamps to 1: {reinforced}");
    assert!(demoted != plain && reinforced != plain);
}

#[test]
fn a_missing_or_bad_wall_is_refused() {
    assert!(feedback_text_with_wall(SIGNALS, LOG, "not json").is_err());
    assert!(feedback_text_with_wall(SIGNALS, LOG, "{}").is_err(), "wall verdict is required");
}
