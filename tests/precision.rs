use anvil::gguf::edit_tensor_report;
use anvil::quant::quantize_block;
use anvil::EditSpec;

const SPEC: &str = r#"{"edits":[{"layer":0,"matrix":"down_proj","axis":"row","indices":[1],"value":"zero"}]}"#;

fn spec() -> EditSpec {
    let root = anvil::json::Json::parse(SPEC).unwrap();
    anvil::spec_from_json(&root).unwrap()
}

fn fixture(dtype: u32) -> Vec<u8> {
    let source: Vec<f32> = (0..64).map(|i| i as f32).collect();
    let (b0, b1) = if dtype == 0 {
        let mut a = Vec::new();
        let mut b = Vec::new();
        for v in &source[..32] { a.extend_from_slice(&v.to_le_bytes()); }
        for v in &source[32..] { b.extend_from_slice(&v.to_le_bytes()); }
        (a, b)
    } else {
        (quantize_block(dtype, &source[..32]).unwrap(), quantize_block(dtype, &source[32..]).unwrap())
    };
    let mut v = Vec::new();
    v.extend_from_slice(b"GGUF");
    v.extend_from_slice(&3u32.to_le_bytes());
    v.extend_from_slice(&1u64.to_le_bytes());
    v.extend_from_slice(&0u64.to_le_bytes());
    v.extend_from_slice(&1u64.to_le_bytes());
    v.extend_from_slice(b"w");
    v.extend_from_slice(&2u32.to_le_bytes());
    v.extend_from_slice(&2u64.to_le_bytes());
    v.extend_from_slice(&32u64.to_le_bytes());
    v.extend_from_slice(&dtype.to_le_bytes());
    let off = ((v.len() + 8 + 31) / 32) * 32;
    v.extend_from_slice(&0u64.to_le_bytes()); // relative to data section
    v.resize(off, 0);
    v.extend_from_slice(&b0);
    v.extend_from_slice(&b1);
    v
}

#[test]
fn quantized_edit_reports_requantization_error() {
    let (edited, report) = edit_tensor_report(&fixture(8), "w", &spec()).expect("Q8 report");
    assert_eq!(report.dtype, 8);
    assert!(report.max_abs_error >= 0.0);
    assert!(report.max_abs_error < 0.25, "Q8 error should be small: {}", report.max_abs_error);
    assert_eq!(edited.len(), fixture(8).len());
}

#[test]
fn floating_edits_report_zero_error() {
    let (_, report) = edit_tensor_report(&fixture(0), "w", &spec()).expect("F32 report");
    assert_eq!(report.max_abs_error, 0.0);
}
