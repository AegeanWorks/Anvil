use anvil::json::Json;
use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn unique_dir(label: &str) -> std::path::PathBuf {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("anvil-switch-{label}-{}-{nonce}", std::process::id()));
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

fn exam_name(label: &str, tail: &[&str]) -> String {
    let dir = unique_dir(label);
    let probe = write_probe(&dir);
    let out = dir.join("out.json");
    let mut args = vec!["probe-exam", "--category", "bugfix", "--seed", "7", "--count", "2",
        "--probe", probe.as_str(), "--out", out.to_str().unwrap()];
    args.extend_from_slice(tail);
    let result = Command::new(env!("CARGO_BIN_EXE_anvil")).args(&args).output().unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let report = Json::parse(&fs::read_to_string(&out).unwrap()).unwrap();
    fs::remove_dir_all(dir).unwrap();
    report.get("exam").and_then(Json::as_str).unwrap().to_string()
}

#[test]
fn calibrated_switch_counts_as_the_last_argument() {
    assert!(exam_name("cal-last", &["--generate", "--calibrated"]).starts_with("calibrated-bugfix-"));
    assert!(exam_name("fresh", &["--generate"]).starts_with("fresh-bugfix-"));
}

#[test]
fn calibrated_switch_wins_even_when_generate_is_last() {
    assert!(exam_name("gen-last", &["--calibrated", "--generate"]).starts_with("calibrated-bugfix-"));
}
