use anvil::json::Json;
use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn unique_dir(label: &str) -> std::path::PathBuf {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("anvil-rust-grade-{label}-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_probe(dir: &std::path::Path) -> String {
    #[cfg(windows)]
    let (name, body) = ("probe.cmd", "@echo {\"text\":\"x\",\"tok_s\":1}\r\n");
    #[cfg(not(windows))]
    let (name, body) = ("probe.sh", "#!/bin/sh\nprintf '%s\\n' '{\"text\":\"x\",\"tok_s\":1}'\n");
    let path = dir.join(name);
    fs::write(&path, body).unwrap();
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    path.display().to_string()
}

fn write_grader(dir: &std::path::Path) -> (String, std::path::PathBuf) {
    let path = dir.join("grader.py");
    let marker = dir.join("grader-calls.txt");
    let script = r#"import json, os, pathlib, sys
with pathlib.Path(os.environ["ANVIL_TEST_MARKER"]).open("a", encoding="utf-8") as handle:
    handle.write("call\n")
if "--batch" in sys.argv:
    payload = json.load(sys.stdin)
    print(json.dumps({"version": 1, "results": [{"id": item["id"], "passed": 1, "total": len(item["checks"])} for item in payload["items"]]}))
else:
    payload = json.loads(os.environ["ANVIL_GRADE_JSON"])
    print(json.dumps({"passed": 1, "total": len(payload["checks"])}))
"#;
    fs::write(&path, script).unwrap();
    (format!("python {}", path.display()), marker)
}

fn write_exam(dir: &std::path::Path, mixed: bool) -> std::path::PathBuf {
    let path = dir.join("exam.json");
    let second = if mixed { r#"{"regex":"x"}"# } else { r#"{"exact":"x"}"# };
    fs::write(&path, format!(r#"{{"name":"rust-grade","items":[
        {{"id":"a","family":"coding","category":"coding","prompt":"x","checks":[{{"exact":"x"}}]}},
        {{"id":"b","family":"coding","category":"coding","prompt":"x","checks":[{second}]}}
    ]}}"#)).unwrap();
    path
}

fn run(dir: &std::path::Path, exam: &std::path::Path, probe: &str, grader: &str, marker: &std::path::Path) -> Json {
    let out = dir.join("report.json");
    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "probe-exam", "--exam", exam.to_str().unwrap(), "--probe", probe,
            "--grader", grader, "--batch-grading", "--rust-grading",
            "--out", out.to_str().unwrap(), "--timeout-ms", "30000",
        ])
        .env("ANVIL_TEST_MARKER", marker)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    Json::parse(&fs::read_to_string(out).unwrap()).unwrap()
}

#[test]
fn rust_grading_skips_node_for_supported_checks() {
    let dir = unique_dir("exact");
    let probe = write_probe(&dir);
    let (grader, marker) = write_grader(&dir);
    let exam = write_exam(&dir, false);
    let report = run(&dir, &exam, &probe, &grader, &marker);
    assert_eq!(report.get("checks_passed").and_then(Json::as_u64), Some(2));
    assert_eq!(report.get("rust_grading").and_then(Json::as_bool), Some(true));
    assert!(!marker.exists(), "Node must not start when every check is Rust-supported");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rust_grading_batches_only_external_checks() {
    let dir = unique_dir("mixed");
    let probe = write_probe(&dir);
    let (grader, marker) = write_grader(&dir);
    let exam = write_exam(&dir, true);
    let report = run(&dir, &exam, &probe, &grader, &marker);
    assert_eq!(report.get("checks_passed").and_then(Json::as_u64), Some(2));
    assert_eq!(fs::read_to_string(marker).unwrap().lines().count(), 1);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rust_grading_requires_a_fallback_grader() {
    let dir = unique_dir("requires");
    let probe = write_probe(&dir);
    let exam = write_exam(&dir, false);
    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "probe-exam", "--exam", exam.to_str().unwrap(), "--probe", &probe,
            "--rust-grading", "--out", dir.join("report.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("requires --grader"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn persistent_rust_grading_does_not_start_external_grader_for_supported_checks() {
    let dir = unique_dir("persistent-rust-only");
    let probe = write_probe(&dir);
    let (grader, marker) = write_grader(&dir);
    let exam = write_exam(&dir, false);
    let out = dir.join("report.json");
    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args(["probe-exam", "--exam", exam.to_str().unwrap(), "--probe", &probe, "--grader", &grader,
            "--persistent-grading", "--overlap-grading", "--rust-grading", "--out", out.to_str().unwrap(), "--timeout-ms", "30000"])
        .env("ANVIL_TEST_MARKER", &marker).output().unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let report = Json::parse(&fs::read_to_string(out).unwrap()).unwrap();
    assert_eq!(report.get("checks_passed").and_then(Json::as_u64), Some(2));
    assert_eq!(report.get("failed_probes").and_then(Json::as_u64), Some(0));
    assert!(!marker.exists(), "a Rust-only exam must not start the external grader");
    fs::remove_dir_all(dir).unwrap();
}
