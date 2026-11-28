use std::process::Command;

#[test]
fn random_seed_is_os_drawn_and_varies() {
    let draw = || {
        let out = Command::new(env!("CARGO_BIN_EXE_anvil"))
            .arg("random-seed")
            .output()
            .expect("anvil binary");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().parse::<u64>().expect("a u64 seed")
    };

    let first = draw();
    let second = draw();
    assert_ne!(first, second, "two OS entropy draws must differ");
}

#[test]
fn probe_exam_accepts_an_os_drawn_seed() {
    let dir = std::env::temp_dir().join(format!("anvil-randseed-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let out = dir.join("report.json");
    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "probe-exam", "--generate", "--category", "reasoning",
            "--random-seed", "--count", "2",
            "--probe", "anvil-no-such-probe-xyz",
            "--out", out.to_str().unwrap(), "--timeout-ms", "1000",
        ])
        .output()
        .expect("anvil binary");
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let text = std::fs::read_to_string(&out).expect("report written");
    assert!(text.contains("\"items\":2"), "{text}");
    assert!(text.contains("\"seed\":"), "report must record the drawn seed: {text}");
}
