use anvil::gguf::{edit_tensor, parse};
use anvil::state::Workflow;

const SPEC: &str = r#"{
  "edits": [
    {"layer": 0, "matrix": "down_proj", "axis": "row", "indices": [1], "value": "zero"}
  ]
}"#;

fn gguf_f32() -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(b"GGUF");
    v.extend_from_slice(&3u32.to_le_bytes());
    v.extend_from_slice(&1u64.to_le_bytes()); // tensor count
    v.extend_from_slice(&0u64.to_le_bytes()); // metadata count
    let name = b"w";
    v.extend_from_slice(&(name.len() as u64).to_le_bytes());
    v.extend_from_slice(name);
    v.extend_from_slice(&2u32.to_le_bytes()); // 2 dimensions
    v.extend_from_slice(&2u64.to_le_bytes());
    v.extend_from_slice(&3u64.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes()); // F32
    let header_with_offset = v.len() + 8;
    let data_off = ((header_with_offset + 31) / 32) * 32;
    v.extend_from_slice(&0u64.to_le_bytes()); // real GGUF offsets are relative to the data section
    while v.len() < data_off { v.push(0); }
    for x in [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0] {
        v.extend_from_slice(&x.to_le_bytes());
    }
    v
}

#[test]
fn pure_gguf_reader_parses_tensor_and_rejects_bad_magic() {
    let bytes = gguf_f32();
    let gguf = parse(&bytes).expect("valid GGUF");
    assert_eq!(gguf.version, 3);
    let t = gguf.tensor("w").expect("tensor w");
    assert_eq!(t.dims, vec![2, 3]);
    assert_eq!(t.dtype, 0);
    let mut bad = bytes.clone();
    bad[0] = b'X';
    assert!(parse(&bad).is_err());
}

#[test]
fn row_edit_changes_only_the_selected_weight_row() {
    let bytes = gguf_f32();
    let root = anvil::json::Json::parse(SPEC).expect("spec json");
    let spec = anvil::spec_from_json(&root).expect("spec");
    let edited = edit_tensor(&bytes, "w", &spec).expect("edit");
    assert_eq!(edited.len(), bytes.len());
    let gguf = parse(&edited).unwrap();
    let t = gguf.tensor("w").unwrap();
    let start = gguf.data_offset + t.offset;
    let mut floats = Vec::new();
    for chunk in edited[start..start + 24].chunks_exact(4) {
        floats.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    assert_eq!(floats, vec![1.0, 2.0, 3.0, 0.0, 0.0, 0.0]);
    // Header bytes are untouched.
    assert_eq!(&edited[..start], &bytes[..start]);
}

#[test]
fn workflow_edit_and_probe_emit_explicit_effects() {
    let flow = Workflow::start(SPEC.to_string())
        .parse().unwrap()
        .validate(30).unwrap();
    let (flow, effect) = flow.edit(&gguf_f32(), "w", "out.gguf".into()).expect("edit");
    assert_eq!(flow.state_name(), "Edited");
    assert!(format!("{effect:?}").contains("WriteGguf"));
    let (flow, effect) = flow.probe("echo ok".into()).expect("probe");
    assert_eq!(flow.state_name(), "Probed");
    assert!(format!("{effect:?}").contains("RunProbe"));
    assert!(flow.clone().probe("echo again".into()).is_err(), "probe twice is illegal");
}
