use std::fs;
use std::process::Command;

#[test]
fn a_failing_item_does_not_abort_the_exam() {
    let dir = std::env::temp_dir().join(format!("anvil-probe-resilience-{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let exam = dir.join("exam.json");
    let out = dir.join("report.json");
    fs::write(
        &exam,
        r#"{"name":"tiny","items":[
            {"id":"a","family":"reasoning","category":"reasoning","prompt":"x","checks":[{"exact":"x"}]},
            {"id":"b","family":"reasoning","category":"reasoning","prompt":"y","checks":[{"exact":"y"}]}
        ]}"#,
    )
    .unwrap();

    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "probe-exam",
            "--exam", exam.to_str().unwrap(),
            "--probe", "anvil-no-such-probe-command-xyz",
            "--out", out.to_str().unwrap(),
            "--timeout-ms", "5000",
        ])
        .output()
        .unwrap();

    assert!(
        result.status.success(),
        "probe-exam must survive a per-item failure: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report = fs::read_to_string(&out).expect("a report must still be written");
    assert!(report.contains("\"items\":2"), "both items must be recorded: {report}");
    assert!(report.contains("\"passed\":0"), "failed probes score zero: {report}");
}
