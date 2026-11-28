use anvil::harness::metrics_from_probe_stdout;
use anvil::state::Workflow;

const SPEC: &str = r#"{"edits":[{"layer":0,"matrix":"down_proj","axis":"row","indices":[1],"value":"zero"}]}"#;

fn gguf() -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(b"GGUF");
    v.extend_from_slice(&3u32.to_le_bytes());
    v.extend_from_slice(&1u64.to_le_bytes());
    v.extend_from_slice(&0u64.to_le_bytes());
    let name = b"w";
    v.extend_from_slice(&(name.len() as u64).to_le_bytes());
    v.extend_from_slice(name);
    v.extend_from_slice(&2u32.to_le_bytes());
    v.extend_from_slice(&2u64.to_le_bytes());
    v.extend_from_slice(&3u64.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    let header = v.len() + 8;
    let off = ((header + 31) / 32) * 32;
    v.extend_from_slice(&0u64.to_le_bytes()); // relative to data section
    v.resize(off, 0);
    for x in [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0] { v.extend_from_slice(&x.to_le_bytes()); }
    v
}

#[test]
fn probe_stdout_metrics_are_parsed_without_io() {
    let clean = r#"{"passed":13,"total":20,"median_tok_s":10.0}"#;
    let m = metrics_from_probe_stdout(clean).expect("clean JSON");
    assert_eq!((m.passed, m.total), (13, 20));
    assert!((m.quality_per_sec() - 6.5).abs() < 1e-9);

    let noisy = "[anvil] probe started\n{\"passed\": 13, \"total\": 20, \"median_tok_s\": 10.0}\n[anvil] done\n";
    let m2 = metrics_from_probe_stdout(noisy).expect("JSON inside stdout");
    assert_eq!(m2, m);

    assert!(metrics_from_probe_stdout("no json here").is_err());
    assert!(metrics_from_probe_stdout(r#"{"passed":1,"total":2}"#).is_err(), "speed is required");
}

#[test]
fn probe_timeout_travels_as_an_explicit_effect_value() {
    let bytes = gguf();
    let (flow, _) = Workflow::start(SPEC.to_string())
        .parse().unwrap().validate(30).unwrap()
        .edit(&bytes, "w", "out.gguf".into()).unwrap();
    let (flow, effect) = flow.probe_with_timeout("echo ok".into(), 250).unwrap();
    assert_eq!(flow.state_name(), "Probed");
    let text = format!("{effect:?}");
    assert!(text.contains("RunProbe"), "effect must be explicit: {text}");
    assert!(text.contains("250"), "timeout must be carried to the shell: {text}");
}
