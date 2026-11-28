use anvil::harness::{confirm_wall, log_line_with_family, WallVerdict};

const LINE: &str = r#"{"spec_digest":"aaaa","passed":13,"total":20,"median_tok_s":10.0,"qualityPerSec":6.5,"verdict":"Adopt"}"#;

#[test]
fn measurement_lines_can_carry_a_family_tag() {
    let tagged = log_line_with_family(LINE, "skill").expect("family tag");
    assert!(tagged.contains("\"family\":\"skill\""));
    let root = anvil::json::Json::parse(&tagged).unwrap();
    assert_eq!(root.get("spec_digest").and_then(|v| v.as_str()), Some("aaaa"));
    assert_eq!(root.get("verdict").and_then(|v| v.as_str()), Some("Adopt"));
    assert!(log_line_with_family("not json", "skill").is_err());
}

#[test]
fn tagged_logs_drive_the_confirmation_wall() {
    let log = format!(
        "{}\n{}\n",
        log_line_with_family(LINE, "skill").unwrap(),
        log_line_with_family(
            r#"{"spec_digest":"bbbb","passed":12,"total":20,"median_tok_s":10.0,"qualityPerSec":6.0,"verdict":"Adopt"}"#,
            "retention"
        ).unwrap()
    );
    let audit = confirm_wall(&log, 2).unwrap();
    assert_eq!(audit.verdict, WallVerdict::Confirm);
    assert_eq!(audit.families, 2);
}
