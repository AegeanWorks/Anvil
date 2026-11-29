use anvil::harness::parse_probe_output;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const ADAPTER: &str = include_str!("../../probes/llama_cpp_probe.py");
const PROBE_DOC: &str = include_str!("../../probes/README.md");

#[test]
fn shipped_probe_is_local_only_and_reads_anvil_prompt() {
    assert!(ADAPTER.contains("ANVIL_PROMPT"), "probe must read the item from ANVIL_PROMPT");
    assert!(ADAPTER.contains("127.0.0.1"), "probe must target a localhost inference server");
    assert!(ADAPTER.contains("tok_s"), "probe must report measured throughput");
    for banned in ["api.openai.com", "api.anthropic.com", "https://api.", "requests.post"] {
        assert!(!ADAPTER.contains(banned), "external API call {banned:?} is forbidden (no API calls)");
    }
}

#[test]
fn documented_startup_and_baseline_commands_exist() {
    assert!(PROBE_DOC.contains("start_llama_server.cmd"), "startup command must be documented");
    assert!(PROBE_DOC.contains("probe-exam"), "baseline command must be documented");
    assert!(PROBE_DOC.contains("stats compare"), "confirmation command must be documented");
}

#[test]
fn local_grader_scores_js_and_regex_checks() {
    let payload = r#"{"answer":"```js\nfunction isEven(n){ return n % 2 === 0; }\n```","checks":[{"type":"jsTests","entry":"isEven","cases":[{"args":[2],"expect":true},{"args":[3],"expect":false}]},{"type":"regex","pattern":"function isEven"},{"type":"exact","value":"nope"}]}"#;
    let result = Command::new("node")
        .arg("probes/grade_checks.mjs")
        .env("ANVIL_GRADE_JSON", payload)
        .output()
        .expect("node must be installed");
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let text = String::from_utf8_lossy(&result.stdout);
    assert!(text.contains("\"passed\":2"), "{text}");
    assert!(text.contains("\"total\":3"), "{text}");
}

#[test]
fn grader_scores_direct_key_jstests_checks() {
    let payload = r#"{"answer":"function f(x){ return x*3; }","checks":[{"jsTests":{"entry":"f","cases":[{"args":[2],"expect":6},{"args":[5],"expect":15}]}}]}"#;
    let result = Command::new("node")
        .arg("probes/grade_checks.mjs")
        .env("ANVIL_GRADE_JSON", payload)
        .output()
        .expect("node must be installed");
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(String::from_utf8_lossy(&result.stdout).contains("\"passed\":1"));
}

#[test]
fn a_hanging_js_test_fails_that_case_and_does_not_hang_the_grader() {
    // Wave 22b: an answer whose function body never returns hung the grader
    // forever, because only the script's evaluation was bounded and the case
    // was invoked from the host. One item then turned all 120 grades of an arm
    // into failed probes. Each case now runs in its own bounded script, so an
    // infinite loop scores 0/1 within about a second.
    let payload = r#"{"answer":"function f(n){ while (true) {} }","checks":[{"jsTests":{"entry":"f","cases":[{"args":[1],"expect":2}]}}]}"#;
    let mut child = Command::new("node")
        .arg("probes/grade_checks.mjs")
        .env("ANVIL_GRADE_JSON", payload)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("node must be installed");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        // hygiene: allow a test watchdog needs a bounded poll; std has no wait-with-timeout.
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("grader hung on an infinite loop; the per-case timeout is missing");
            }
            Err(error) => panic!("grader status failed: {error}"),
        }
    }
    let output = child.wait_with_output().expect("grader output");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("\"passed\":0"), "{text}");
    assert!(text.contains("\"total\":1"), "{text}");
}

#[test]
fn grader_scores_generated_items_without_a_type_field() {
    let payload = r#"{"answer":"return x;","checks":[{"contains":"return"}]}"#;
    let result = Command::new("node")
        .arg("probes/grade_checks.mjs")
        .env("ANVIL_GRADE_JSON", payload)
        .output()
        .expect("node must be installed");
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(String::from_utf8_lossy(&result.stdout).contains("\"passed\":1"));
}

#[test]
fn grader_normalizes_exact_answers_like_modelduck() {
    let payload = r#"{"answer":"  DUCK-427  ","checks":[{"type":"exact","value":"duck-427"}]}"#;
    let result = Command::new("node")
        .arg("probes/grade_checks.mjs")
        .env("ANVIL_GRADE_JSON", payload)
        .output()
        .expect("node must be installed");
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(String::from_utf8_lossy(&result.stdout).contains("\"passed\":1"));
}

#[test]
fn probe_http_timeout_is_configurable_and_fail_closed() {
    let run = |value: Option<&str>| {
        let mut command = Command::new("python");
        command.args([
            "-c",
            "import runpy; m=runpy.run_path('probes/llama_cpp_probe.py'); print(m['http_timeout_seconds']())",
        ]);
        if let Some(value) = value {
            command.env("ANVIL_HTTP_TIMEOUT_S", value);
        } else {
            command.env_remove("ANVIL_HTTP_TIMEOUT_S");
        }
        command.output().expect("python must be installed")
    };

    let default = run(None);
    assert!(default.status.success(), "{}", String::from_utf8_lossy(&default.stderr));
    assert_eq!(String::from_utf8_lossy(&default.stdout).trim(), "120.0");

    let configured = run(Some("300"));
    assert!(configured.status.success(), "{}", String::from_utf8_lossy(&configured.stderr));
    assert_eq!(String::from_utf8_lossy(&configured.stdout).trim(), "300.0");

    for bad in ["0", "-1", "nan", "inf", "oops"] {
        let result = run(Some(bad));
        assert!(!result.status.success(), "{bad} must be refused");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("ANVIL_HTTP_TIMEOUT_S must be a positive finite number"),
            "{bad}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    let cli = Command::new("python")
        .arg("probes/llama_cpp_probe.py")
        .env("ANVIL_PROMPT", "x")
        .env("ANVIL_HTTP_TIMEOUT_S", "oops")
        .output()
        .expect("python must be installed");
    assert_eq!(cli.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&cli.stdout).contains("ANVIL_HTTP_TIMEOUT_S must be a positive finite number"));
}

#[test]
fn adapter_success_shape_is_accepted_by_anvil() {
    let (text, speed) = parse_probe_output(r#"{"text":"The capital of France is Paris.","tok_s":173.452}"#).unwrap();
    assert_eq!(text, "The capital of France is Paris.");
    assert_eq!(speed, Some(173.452));
    assert!(parse_probe_output(r#"{"error":"ANVIL_PROMPT is not set"}"#).is_err());
}
