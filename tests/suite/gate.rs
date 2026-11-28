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
fn gate_reports_per_category_deltas() {
    // Two categories, one improving, one unchanged. Both must appear with
    // their n and delta so the verdict is explainable without re-running.
    let before = anvil::json::Json::parse(r#"{"outcomes":[
      {"id":"a","category":"reasoning","passed":false},
      {"id":"b","category":"reasoning","passed":false},
      {"id":"c","category":"coding","passed":true},
      {"id":"d","category":"coding","passed":true}
    ]}"#).unwrap();
    let after = anvil::json::Json::parse(r#"{"outcomes":[
      {"id":"a","category":"reasoning","passed":true},
      {"id":"b","category":"reasoning","passed":true},
      {"id":"c","category":"coding","passed":true},
      {"id":"d","category":"coding","passed":true}
    ]}"#).unwrap();
    let b = ProbeReport { name: "b".into(), items: 4, failed_probes: 0, outcomes: before };
    let a = ProbeReport { name: "a".into(), items: 4, failed_probes: 0, outcomes: after };
    let result = evaluate(&b, &a).unwrap();
    assert_eq!(result.categories.len(), 2, "{result:?}");
    let reasoning = result.categories.iter().find(|c| c.category == "reasoning").unwrap();
    assert_eq!(reasoning.n, 2);
    assert_eq!(reasoning.before_pass, 0);
    assert_eq!(reasoning.after_pass, 2);
    assert!((reasoning.delta_pp - 100.0).abs() < 0.001, "{reasoning:?}");
    let coding = result.categories.iter().find(|c| c.category == "coding").unwrap();
    assert_eq!(coding.before_pass, 2);
    assert_eq!(coding.after_pass, 2);
    assert!((coding.delta_pp).abs() < 0.001, "{coding:?}");
    assert_eq!(result.skipped_categories, 2, "underpowered rows remain descriptive only");
}

#[test]
fn gate_cli_json_includes_underpowered_category_deltas() {
    use std::fs;
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    let unique = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("anvil-gate-deltas-{}-{unique}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let exam = dir.join("exam.json");
    fs::write(&exam, r#"{"name":"tiny","items":[
        {"id":"r1","family":"reasoning","category":"reasoning","prompt":"x","checks":[{"exact":"x"}]},
        {"id":"c1","family":"coding","category":"coding","prompt":"x","checks":[{"exact":"x"}]}
    ]}"#).unwrap();

    #[cfg(windows)]
    let (before_name, before_body, after_name, after_body) = (
        "before.cmd", "@echo {\"text\":\"x\"}\r\n", "after.cmd", "@echo {\"text\":\"y\"}\r\n",
    );
    #[cfg(not(windows))]
    let (before_name, before_body, after_name, after_body) = (
        "before.sh", "#!/bin/sh\nprintf '%s\\n' '{\"text\":\"x\"}'\n",
        "after.sh", "#!/bin/sh\nprintf '%s\\n' '{\"text\":\"y\"}'\n",
    );
    let before = dir.join(before_name);
    let after = dir.join(after_name);
    fs::write(&before, before_body).unwrap();
    fs::write(&after, after_body).unwrap();
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&before, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&after, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(windows)]
    let before_cmd = before.display().to_string();
    #[cfg(windows)]
    let after_cmd = after.display().to_string();
    #[cfg(not(windows))]
    let before_cmd = format!("sh \"{}\"", before.display());
    #[cfg(not(windows))]
    let after_cmd = format!("sh \"{}\"", after.display());
    let report = dir.join("gate.json");
    let output = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "gate", "--exams", dir.to_str().unwrap(),
            "--before", &before_cmd, "--after", &after_cmd,
            "--out", report.to_str().unwrap(), "--timeout-ms", "5000",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let root = Json::parse(&fs::read_to_string(&report).unwrap()).unwrap();
    let categories = root.get("categories").and_then(Json::as_array).unwrap();
    assert_eq!(categories.len(), 2, "{root:?}");
    let coding = categories.iter().find(|row| {
        row.get("category").and_then(Json::as_str) == Some("coding")
    }).unwrap();
    assert_eq!(coding.get("n").and_then(Json::as_f64), Some(1.0));
    assert_eq!(coding.get("before_pass").and_then(Json::as_f64), Some(1.0));
    assert_eq!(coding.get("after_pass").and_then(Json::as_f64), Some(0.0));
    assert_eq!(coding.get("delta_pp").and_then(Json::as_f64), Some(-100.0));
    fs::remove_dir_all(&dir).unwrap();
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
