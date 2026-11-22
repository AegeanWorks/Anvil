use anvil::analyst::{retire_unconfirmed, retirement_text};

fn line(family: &str, verdict: &str) -> String {
    format!("{{\"spec_digest\":\"d-{family}\",\"family\":\"{family}\",\"passed\":8,\"total\":20,\"median_tok_s\":10.0,\"qualityPerSec\":4.0,\"verdict\":\"{verdict}\"}}")
}

#[test]
fn repeated_rejects_retire_a_family_but_not_one_with_adopts() {
    let log = [
        line("skill", "Reject"), line("skill", "Reject"), line("skill", "Reject"),
        line("retention", "Reject"), line("retention", "Adopt"), line("retention", "Reject"),
    ].join("\n");
    let retired = retire_unconfirmed(&log, 2).unwrap();
    assert_eq!(retired, vec!["skill".to_string()]);
    assert!(!retired.contains(&"retention".to_string()), "any adopt rescues a family");
    assert!(retire_unconfirmed(&log, 4).unwrap().is_empty(), "threshold is enforced");
}

#[test]
fn retirement_json_is_parseable_and_missing_tags_fail() {
    let log = [line("skill", "Reject"), line("skill", "Reject")].join("\n");
    let text = retirement_text(&log, 2).unwrap();
    let root = anvil::json::Json::parse(&text).unwrap();
    assert_eq!(root.get("threshold").and_then(|v| v.as_u64()), Some(2));
    assert_eq!(root.get("retired").and_then(|v| v.as_array()).unwrap().len(), 1);

    assert!(retire_unconfirmed("{\"verdict\":\"Reject\"}\n", 2).is_err(), "family tag is mandatory");
}
