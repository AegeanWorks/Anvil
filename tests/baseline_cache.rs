use anvil::json::Json;
use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn unique_dir(label: &str) -> std::path::PathBuf {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("anvil-baseline-{label}-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_fixture(dir: &std::path::Path) -> (std::path::PathBuf, String, String, std::path::PathBuf) {
    let exams = dir.join("exams");
    fs::create_dir_all(&exams).unwrap();
    fs::write(exams.join("exam.json"), r#"{"name":"tiny","items":[
        {"id":"a","family":"coding","category":"coding","prompt":"x","checks":[{"exact":"x"}]},
        {"id":"b","family":"coding","category":"coding","prompt":"x","checks":[{"exact":"x"}]}
    ]}"#).unwrap();
    let marker = dir.join("before-calls.txt");
    #[cfg(windows)]
    let (before_name, before_body, after_name, after_body) = (
        "before.cmd",
        format!("@echo off\r\necho call>>{}\r\n@echo {{\"text\":\"x\",\"tok_s\":1}}\r\n", marker.display()),
        "after.cmd", "@echo {\"text\":\"x\",\"tok_s\":1}\r\n",
    );
    #[cfg(not(windows))]
    let (before_name, before_body, after_name, after_body) = (
        "before.sh",
        format!("#!/bin/sh\nprintf 'call\\n' >> {}\nprintf '%s\\n' '{{\"text\":\"x\",\"tok_s\":1}}'\n", marker.display()),
        "after.sh", "#!/bin/sh\nprintf '%s\\n' '{\"text\":\"x\",\"tok_s\":1}'\n",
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
    let model = dir.join("model.bin");
    fs::write(&model, b"model-v1").unwrap();
    (exams, before.display().to_string(), after.display().to_string(), model)
}

fn run_gate(
    exams: &std::path::Path,
    before: &str,
    after: &str,
    model: &std::path::Path,
    extra: &[&str],
    out: &std::path::Path,
) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "gate", "--exams", exams.to_str().unwrap(), "--before", before, "--after", after,
            "--baseline-model", model.to_str().unwrap(), "--out", out.to_str().unwrap(),
            "--timeout-ms", "30000",
        ])
        .args(extra)
        .output()
        .unwrap()
}

#[test]
fn saved_baseline_skips_all_before_probe_invocations() {
    let dir = unique_dir("reuse");
    let (exams, before, after, model) = write_fixture(&dir);
    let marker = dir.join("before-calls.txt");
    let cache = dir.join("baseline.json");
    let first = run_gate(&exams, &before, &after, &model, &["--save-baseline", cache.to_str().unwrap()], &dir.join("first.json"));
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    assert_eq!(fs::read_to_string(&marker).unwrap().lines().count(), 2);
    let first_json = Json::parse(&fs::read_to_string(dir.join("first.json")).unwrap()).unwrap();
    assert_eq!(first_json.get("baseline_source").and_then(Json::as_str), Some("probed"));

    fs::remove_file(&before).unwrap();
    let second = run_gate(&exams, &before, &after, &model, &["--reuse-before", cache.to_str().unwrap()], &dir.join("second.json"));
    assert!(second.status.success(), "{}", String::from_utf8_lossy(&second.stderr));
    assert_eq!(fs::read_to_string(&marker).unwrap().lines().count(), 2, "cache reuse must not execute the before probe");
    let second_json = Json::parse(&fs::read_to_string(dir.join("second.json")).unwrap()).unwrap();
    assert_eq!(second_json.get("baseline_source").and_then(Json::as_str), Some("cache"));
    assert_eq!(second_json.get("verdict").and_then(Json::as_str), Some("Tradeoff"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn changed_model_invalidates_baseline() {
    let dir = unique_dir("model");
    let (exams, before, after, model) = write_fixture(&dir);
    let cache = dir.join("baseline.json");
    let first = run_gate(&exams, &before, &after, &model, &["--save-baseline", cache.to_str().unwrap()], &dir.join("first.json"));
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    fs::write(&model, b"model-v2").unwrap();
    let second = run_gate(&exams, &before, &after, &model, &["--reuse-before", cache.to_str().unwrap()], &dir.join("second.json"));
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stderr).contains("context does not match"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn changed_exam_invalidates_baseline() {
    let dir = unique_dir("exam");
    let (exams, before, after, model) = write_fixture(&dir);
    let cache = dir.join("baseline.json");
    let first = run_gate(&exams, &before, &after, &model, &["--save-baseline", cache.to_str().unwrap()], &dir.join("first.json"));
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    let text = fs::read_to_string(exams.join("exam.json")).unwrap().replacen("\"prompt\":\"x\"", "\"prompt\":\"y\"", 1);
    fs::write(exams.join("exam.json"), text).unwrap();
    let second = run_gate(&exams, &before, &after, &model, &["--reuse-before", cache.to_str().unwrap()], &dir.join("second.json"));
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stderr).contains("exam identity does not match"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cache_flags_are_mutually_exclusive() {
    let dir = unique_dir("conflict");
    let (exams, before, after, model) = write_fixture(&dir);
    let cache = dir.join("baseline.json");
    let result = run_gate(
        &exams, &before, &after, &model,
        &["--save-baseline", cache.to_str().unwrap(), "--reuse-before", cache.to_str().unwrap()],
        &dir.join("gate.json"),
    );
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("mutually exclusive"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cache_requires_a_baseline_model() {
    let dir = unique_dir("requires-model");
    let (exams, before, after, _model) = write_fixture(&dir);
    let cache = dir.join("baseline.json");
    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "gate", "--exams", exams.to_str().unwrap(), "--before", &before, "--after", &after,
            "--save-baseline", cache.to_str().unwrap(), "--out", dir.join("gate.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("requires --baseline-model"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_baseline_is_not_saved() {
    let dir = unique_dir("failed");
    let (exams, _before, after, model) = write_fixture(&dir);
    let cache = dir.join("baseline.json");
    let result = run_gate(&exams, "anvil-no-such-probe", &after, &model, &["--save-baseline", cache.to_str().unwrap()], &dir.join("gate.json"));
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("cannot save a baseline with failed probes"));
    assert!(!cache.exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn baseline_cache_rejects_different_grader_overlap_mode() {
    let dir = unique_dir("overlap-identity");
    let (exams, before, after, model) = write_fixture(&dir);
    let cache = dir.join("baseline.json");
    let first = run_gate(&exams, &before, &after, &model,
        &["--grader", "node probes/grade_checks.mjs", "--persistent-grading", "--overlap-grading", "--save-baseline", cache.to_str().unwrap()],
        &dir.join("first.json"));
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    let second = run_gate(&exams, &before, &after, &model,
        &["--grader", "node probes/grade_checks.mjs", "--persistent-grading", "--reuse-before", cache.to_str().unwrap()],
        &dir.join("second.json"));
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stderr).contains("context does not match"));
    fs::remove_dir_all(dir).unwrap();
}
