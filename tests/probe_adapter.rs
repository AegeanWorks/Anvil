use anvil::harness::parse_probe_output;

const ADAPTER: &str = include_str!("../probes/llama_cpp_probe.py");
const PROBE_DOC: &str = include_str!("../probes/README.md");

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
fn adapter_success_shape_is_accepted_by_anvil() {
    let (text, speed) = parse_probe_output(r#"{"text":"The capital of France is Paris.","tok_s":173.452}"#).unwrap();
    assert_eq!(text, "The capital of France is Paris.");
    assert_eq!(speed, Some(173.452));
    assert!(parse_probe_output(r#"{"error":"ANVIL_PROMPT is not set"}"#).is_err());
}
