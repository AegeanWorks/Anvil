// A probe exam made of repeated prompts is refused before any request is sent:
// it measures a few samples and reports them as many, and one flip moves the
// whole family at once. A varied exam is accepted unchanged.
use anvil::json::Json;
use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn unique_dir(label: &str) -> std::path::PathBuf {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("anvil-degenerate-{label}-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_exam(dir: &std::path::Path, file: &str, prompts: &[&str]) -> std::path::PathBuf {
    let items = prompts.iter().enumerate().map(|(index, prompt)| format!(
        "{{\"id\":\"q{index}\",\"family\":\"coding\",\"category\":\"bugfix\",\"prompt\":\"{prompt}\",\"checks\":[{{\"exact\":\"ok\"}}]}}"
    )).collect::<Vec<_>>().join(",");
    let path = dir.join(file);
    fs::write(&path, format!("{{\"name\":\"exam\",\"items\":[{items}]}}")).unwrap();
    path
}

#[test]
fn a_repeated_prompt_exam_is_refused_before_probing() {
    let dir = unique_dir("repeated");
    let exam = write_exam(&dir, "exam.json", &["same prompt"; 8]);
    let report = dir.join("out.json");
    let output = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "probe-exam", "--exam", exam.to_str().unwrap(),
            "--probe-http", "http://127.0.0.1:1/v1/chat/completions",
            "--out", report.to_str().unwrap(), "--timeout-ms", "200",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success(), "an all-identical exam must be refused");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("distinct prompt"), "{stderr}");
    assert!(stderr.contains("--limit"), "the fix must be named: {stderr}");
    assert!(!report.exists(), "no report may be written for a refused exam");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_varied_exam_is_not_refused() {
    let dir = unique_dir("varied");
    let exam = write_exam(&dir, "exam.json", &["p0", "p1", "p2", "p3", "p4", "p5", "p6", "p7"]);
    let report = dir.join("out.json");
    let output = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "probe-exam", "--exam", exam.to_str().unwrap(),
            "--probe-http", "http://127.0.0.1:1/v1/chat/completions",
            "--out", report.to_str().unwrap(), "--timeout-ms", "200",
        ])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("distinct prompt"), "a varied exam must pass the guard: {stderr}");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_small_repeated_exam_is_allowed() {
    // Below eight items the guard stays out of the way: small probes are used
    // deliberately and carry their own noise accounting.
    let dir = unique_dir("small");
    let exam = write_exam(&dir, "exam.json", &["same"; 4]);
    let report = dir.join("out.json");
    let output = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "probe-exam", "--exam", exam.to_str().unwrap(),
            "--probe-http", "http://127.0.0.1:1/v1/chat/completions",
            "--out", report.to_str().unwrap(), "--timeout-ms", "200",
        ])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("distinct prompt"), "{stderr}");
    let _ = Json::Null;
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_gate_refuses_a_directory_with_a_repeated_exam() {
    // Adoption evidence comes from gate, so a repeated exam must be refused
    // there too, not only in probe-exam.
    let dir = unique_dir("gate-repeated");
    let exams = dir.join("exams");
    fs::create_dir_all(&exams).unwrap();
    write_exam(&exams, "1-repeated.json", &["same prompt"; 8]);
    let report = dir.join("gate.json");
    let output = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "gate", "--exams", exams.to_str().unwrap(),
            "--before-http", "http://127.0.0.1:1/v1/chat/completions",
            "--after-http", "http://127.0.0.1:1/v1/chat/completions",
            "--out", report.to_str().unwrap(), "--timeout-ms", "200",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success(), "a degenerate gate exam must be refused");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("distinct prompt"), "{stderr}");
    assert!(!report.exists(), "no gate report may be written");
    fs::remove_dir_all(&dir).unwrap();
}
