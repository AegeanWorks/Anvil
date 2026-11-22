use anvil::harness::{confirm_wall, report_text, Report, WallVerdict};
use anvil::state::Workflow;
use anvil::{Metrics, Verdict};

const LOG: &str = concat!(
    "{\"spec_digest\":\"a\",\"family\":\"skill\",\"passed\":13,\"total\":20,\"median_tok_s\":10.0,\"qualityPerSec\":6.5,\"verdict\":\"Adopt\"}\n",
    "{\"spec_digest\":\"b\",\"family\":\"retention\",\"passed\":12,\"total\":20,\"median_tok_s\":10.0,\"qualityPerSec\":6.0,\"verdict\":\"Adopt\"}\n"
);

#[test]
fn confirmation_requires_clean_independent_families() {
    let audit = confirm_wall(LOG, 2).expect("two clean families");
    assert_eq!(audit.families, 2);
    assert_eq!(audit.verdict, WallVerdict::Confirm);

    let polluted = format!("{LOG}{{\"spec_digest\":\"c\",\"family\":\"skill\",\"passed\":8,\"total\":20,\"median_tok_s\":10.0,\"qualityPerSec\":4.0,\"verdict\":\"Reject\"}}\n");
    let audit = confirm_wall(&polluted, 2).expect("audit still runs");
    assert_eq!(audit.verdict, WallVerdict::Unconfirmed, "a rejected family disqualifies confirmation");
    assert_eq!(audit.rejected, 1);

    assert_eq!(confirm_wall(LOG, 3).unwrap().verdict, WallVerdict::Unconfirmed);
    assert!(confirm_wall("{\"spec_digest\":\"a\",\"verdict\":\"Adopt\"}\n", 1).is_err(), "family tags are mandatory");
}

const SPEC: &str = r#"{"edits":[{"layer":0,"matrix":"down_proj","axis":"row","indices":[1],"value":"zero"}]}"#;

#[test]
fn wall_publication_is_an_explicit_effect() {
    let metrics = Metrics { passed: 1, total: 1, median_tok_s: 1.0 };
    let report = Report { metrics, verdict: Verdict::Adopt, manifest_hash: 1 };
    let flow = Workflow::start(SPEC.to_string())
        .parse().unwrap().validate(30).unwrap().apply().unwrap().0
        .measure(metrics, vec![]).unwrap()
        .judge(Metrics { passed: 0, total: 1, median_tok_s: 1.0 }, 0.0).unwrap().0
        .report(report).unwrap().0;
    assert_eq!(flow.state_name(), "Reported");
    let (flow, effect) = flow.wall(LOG, 2).expect("wall effect");
    assert_eq!(flow.state_name(), "Walled");
    assert!(format!("{effect:?}").contains("WriteWall"));
    let _ = report_text(&Report { metrics, verdict: Verdict::Adopt, manifest_hash: 1 });
    assert!(flow.wall(LOG, 2).is_err(), "wall twice is illegal");
}
