use anvil::gate::{evaluate, ProbeReport};
use anvil::json::Json;
use anvil::stats::Verdict;

fn report(items: &[(&str, bool)], failed: usize) -> ProbeReport {
    let outcomes = items.iter().map(|(id, passed)| {
        Json::Obj(vec![
            ("id".into(), Json::Str(id.to_string())),
            ("category".into(), Json::Str("reasoning".into())),
            ("passed".into(), Json::Bool(*passed)),
        ])
    }).collect();
    ProbeReport {
        name: "test".into(),
        items: items.len(),
        failed_probes: failed,
        outcomes: Json::Obj(vec![("outcomes".into(), Json::Arr(outcomes))]),
    }
}

#[test]
fn gate_refuses_a_report_with_failed_probes() {
    let before = report(&[("a", true), ("b", false)], 0);
    let after = report(&[("a", true), ("b", true)], 1);
    let err = evaluate(&before, &after).unwrap_err();
    assert!(err.contains("failed"), "{err}");
}

#[test]
fn gate_refuses_mismatched_item_counts() {
    let before = report(&[("a", true), ("b", false)], 0);
    let after = report(&[("a", true)], 0);
    let err = evaluate(&before, &after).unwrap_err();
    assert!(err.contains("coverage"), "{err}");
}

#[test]
fn gate_refuses_unpaired_ids() {
    let before = report(&[("a", true)], 0);
    let after = report(&[("b", true)], 0);
    assert!(evaluate(&before, &after).is_err());
}

#[test]
fn gate_emits_a_verdict_for_clean_reports() {
    // 10 discordant pairs favoring the after arm -> significant gain.
    let mut before = Vec::new();
    let mut after = Vec::new();
    for i in 0..40 {
        let id = format!("i{i}");
        before.push((id.clone(), false));
        after.push((id, i < 20));
    }
    let b = report(&before.iter().map(|(i,p)|(i.as_str(),*p)).collect::<Vec<_>>(), 0);
    let a = report(&after.iter().map(|(i,p)|(i.as_str(),*p)).collect::<Vec<_>>(), 0);
    let result = evaluate(&b, &a).unwrap();
    assert_eq!(result.verdict, Verdict::Adopt, "{result:?}");
    assert!(result.pooled_p < 0.05);
}
