use anvil::gguf::edit_tensor;
use anvil::quant::{
    block_bytes, dequantize_block, dequantize_block_into, quantize_block, quantize_block_into,
};

const SPEC: &str = r#"{"edits":[{"layer":0,"matrix":"down_proj","axis":"row","indices":[1],"value":"zero"}]}"#;
// Real GGUF/GGML type numbers, as written in the model file header.
const Q4_0: u32 = 2;
const Q5_0: u32 = 6;
const Q5_1: u32 = 7;
const Q8_0: u32 = 8;

#[test]
fn real_gguf_dtype_numbers_are_supported() {
    assert_eq!(block_bytes(Q4_0), Some(18));
    assert_eq!(block_bytes(Q5_0), Some(22), "Q5_0 has no minimum: d + qs16 + qh4");
    assert_eq!(block_bytes(Q5_1), Some(24), "Q5_1 adds a minimum: d + m + qs16 + qh4");
    assert_eq!(block_bytes(Q8_0), Some(34));
    // These numbers are other GGML types, not the quantizers anvil implements.
    assert!(block_bytes(4).is_none(), "4 is GGUF Q4_2, not Q5_0");
    assert!(block_bytes(5).is_none(), "5 is GGUF Q4_3, not Q5_1");
    assert!(block_bytes(6).is_some() && block_bytes(8).is_some());
}

#[test]
fn hand_built_q8_block_dequantizes_exactly() {
    let mut block = Vec::new();
    block.extend_from_slice(&0x3c00u16.to_le_bytes()); // scale = 1.0
    for i in 1..=32i8 { block.push(i as u8); }
    assert_eq!(block_bytes(Q8_0), Some(34));
    let values = dequantize_block(Q8_0, &block).unwrap();
    assert_eq!(values.len(), 32);
    assert_eq!(values[0], 1.0);
    assert_eq!(values[31], 32.0);
}

#[test]
fn q4_nibble_bias_is_zero() {
    let mut block = vec![0u8; 18];
    block[0..2].copy_from_slice(&0x3c00u16.to_le_bytes());
    for i in 0..16 {
        block[2 + i] = 0x88; // low nibble 8 -> 0, high nibble 8 -> 0
    }
    let values = dequantize_block(Q4_0, &block).unwrap();
    assert!(values.iter().all(|v| *v == 0.0));
}

#[test]
fn quant_blocks_roundtrip_within_precision() {
    for dtype in [Q4_0, Q5_0, Q5_1, Q8_0] {
        let source: Vec<f32> = (0..32).map(|i| (i as f32 - 16.0) * 0.25).collect();
        let bytes = quantize_block(dtype, &source).unwrap();
        assert_eq!(bytes.len(), block_bytes(dtype).unwrap());
        let back = dequantize_block(dtype, &bytes).unwrap();
        let tolerance = if dtype == Q4_0 { 0.6 } else { 0.25 };
        for (a, b) in source.iter().zip(back.iter()) {
            assert!((a - b).abs() < tolerance, "dtype {dtype}: {a} vs {b}");
        }
    }
}

#[test]
fn scratch_codecs_match_vec_apis_bit_for_bit() {
    let regular: Vec<f32> = (0..32).map(|i| (i as f32 - 16.0) * 0.25).collect();
    let special = [
        0.0, -0.0, 1.0, -1.0, f32::INFINITY, f32::NEG_INFINITY, f32::NAN,
        0.1, -0.1, 127.0, -127.0, 1e-30, -1e-30, 1e30, -1e30, 42.0,
        -42.0, 0.5, -0.5, 2.0, -2.0, 3.0, -3.0, 4.0, -4.0, 5.0, -5.0,
        6.0, -6.0, 7.0, -7.0, 8.0,
    ];
    for dtype in [Q4_0, Q5_0, Q5_1, Q8_0] {
        for source in [&regular[..], &special[..]] {
            let expected = quantize_block(dtype, source).unwrap();
            let mut scratch = [0u8; 34];
            let written = quantize_block_into(dtype, source, &mut scratch).unwrap();
            assert_eq!(&scratch[..written], expected.as_slice(), "dtype {dtype}");
            let expected_values = dequantize_block(dtype, &expected).unwrap();
            let mut scratch_values = [0.0f32; 32];
            dequantize_block_into(dtype, &expected, &mut scratch_values).unwrap();
            for (expected, actual) in expected_values.iter().zip(scratch_values.iter()) {
                assert_eq!(expected.to_bits(), actual.to_bits(), "dtype {dtype}");
            }
        }
    }
}

fn gguf_quantized(dtype: u32) -> Vec<u8> {
    let source: Vec<f32> = (0..64).map(|i| i as f32).collect();
    let blocks = [quantize_block(dtype, &source[..32]).unwrap(), quantize_block(dtype, &source[32..]).unwrap()];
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
    for block in blocks { v.extend_from_slice(&block); }
    v
}

#[test]
fn quantized_edit_zeroes_only_the_selected_row() {
    let dtype = Q8_0;
    let bytes = gguf_quantized(dtype);
    let root = anvil::json::Json::parse(SPEC).unwrap();
    let spec = anvil::spec_from_json(&root).unwrap();
    let edited = edit_tensor(&bytes, "w", &spec).expect("quantized edit");
    assert_eq!(edited.len(), bytes.len());
    assert_eq!(&edited[..96], &bytes[..96]);
    let width = block_bytes(dtype).unwrap();
    let first = dequantize_block(dtype, &edited[96..96 + width]).unwrap();
    let original = dequantize_block(dtype, &bytes[96..96 + width]).unwrap();
    let second = dequantize_block(dtype, &edited[96 + width..96 + 2 * width]).unwrap();
    assert!(first.iter().zip(original.iter()).all(|(a, b)| (a - b).abs() < 0.25), "first row preserved");
    assert!(second.iter().all(|v| *v == 0.0), "second row zeroed");
}
