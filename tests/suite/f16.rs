use anvil::gguf::{edit_tensor, f16_to_f32, f32_to_f16, parse};

const SPEC: &str = r#"{"edits":[{"layer":0,"matrix":"down_proj","axis":"row","indices":[1],"value":"zero"}]}"#;

fn gguf_f16() -> Vec<u8> {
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
    v.extend_from_slice(&1u32.to_le_bytes()); // F16
    let header = v.len() + 8;
    let off = ((header + 31) / 32) * 32;
    v.extend_from_slice(&0u64.to_le_bytes()); // relative to data section
    v.resize(off, 0);
    for x in [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0] {
        v.extend_from_slice(&f32_to_f16(x).to_le_bytes());
    }
    v
}

#[test]
fn half_conversion_roundtrips_representable_values() {
    for x in [0.0f32, 1.0, -2.0, 0.5, 65504.0] {
        assert_eq!(f16_to_f32(f32_to_f16(x)), x, "half roundtrip for {x}");
    }
    assert_eq!(f32_to_f16(1.0), 0x3c00);
}

#[test]
fn f16_gguf_row_edit_changes_only_the_selected_halfs() {
    let bytes = gguf_f16();
    assert_eq!(parse(&bytes).unwrap().tensor("w").unwrap().dtype, 1);
    let root = anvil::json::Json::parse(SPEC).unwrap();
    let spec = anvil::spec_from_json(&root).unwrap();
    let edited = edit_tensor(&bytes, "w", &spec).expect("F16 edit");
    assert_eq!(edited.len(), bytes.len());
    assert_eq!(&edited[..96], &bytes[..96], "header must be unchanged");
    let vals: Vec<f32> = (0..6).map(|i| {
        let s = 96 + i * 2;
        f16_to_f32(u16::from_le_bytes([edited[s], edited[s + 1]]))
    }).collect();
    assert_eq!(vals, vec![1.0, 2.0, 3.0, 0.0, 0.0, 0.0]);
}
