use anvil::gguf::parse;

fn gguf_with(metadata: &[u8], kv_count: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"GGUF");
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&1u64.to_le_bytes());
    bytes.extend_from_slice(&kv_count.to_le_bytes());
    bytes.extend_from_slice(metadata);
    bytes.extend_from_slice(&1u64.to_le_bytes());
    bytes.extend_from_slice(b"w");
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&2u64.to_le_bytes());
    bytes.extend_from_slice(&2u64.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0u64.to_le_bytes());
    bytes
}

fn key(out: &mut Vec<u8>, name: &str, kind: u32) {
    out.extend_from_slice(&(name.len() as u64).to_le_bytes());
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&kind.to_le_bytes());
}

fn string(out: &mut Vec<u8>, value: &[u8]) {
    out.extend_from_slice(&(value.len() as u64).to_le_bytes());
    out.extend_from_slice(value);
}

#[test]
fn metadata_arrays_and_strings_are_skipped_to_the_tensor_table() {
    let mut meta = Vec::new();
    key(&mut meta, "tokens", 9);
    meta.extend_from_slice(&8u32.to_le_bytes());
    meta.extend_from_slice(&3u64.to_le_bytes());
    for token in ["a", "bé", ""] { string(&mut meta, token.as_bytes()); }
    key(&mut meta, "scores", 9);
    meta.extend_from_slice(&6u32.to_le_bytes());
    meta.extend_from_slice(&4u64.to_le_bytes());
    for value in [1.0f32, 2.0, 3.0, 4.0] { meta.extend_from_slice(&value.to_le_bytes()); }
    key(&mut meta, "nested", 9);
    meta.extend_from_slice(&9u32.to_le_bytes());
    meta.extend_from_slice(&1u64.to_le_bytes());
    meta.extend_from_slice(&10u32.to_le_bytes());
    meta.extend_from_slice(&2u64.to_le_bytes());
    meta.extend_from_slice(&[7u8; 16]);
    key(&mut meta, "name", 8);
    string(&mut meta, b"model");
    let gguf = parse(&gguf_with(&meta, 4)).unwrap();
    assert_eq!(gguf.tensors.len(), 1);
    assert_eq!(gguf.tensors[0].name, "w");
    assert_eq!(gguf.tensors[0].dims, vec![2, 2]);
}

#[test]
fn invalid_metadata_utf8_and_truncation_keep_their_errors() {
    let mut meta = Vec::new();
    key(&mut meta, "name", 8);
    string(&mut meta, &[0xff, 0xfe]);
    assert_eq!(parse(&gguf_with(&meta, 1)).unwrap_err(), "Why: GGUF key/tensor name is not UTF-8.");

    let mut meta = Vec::new();
    meta.extend_from_slice(&2u64.to_le_bytes());
    meta.extend_from_slice(&[0xc3, 0x28]);
    meta.extend_from_slice(&4u32.to_le_bytes());
    meta.extend_from_slice(&0u32.to_le_bytes());
    assert_eq!(parse(&gguf_with(&meta, 1)).unwrap_err(), "Why: GGUF key/tensor name is not UTF-8.");

    let mut meta = Vec::new();
    key(&mut meta, "scores", 9);
    meta.extend_from_slice(&6u32.to_le_bytes());
    meta.extend_from_slice(&1000u64.to_le_bytes());
    meta.extend_from_slice(&[0u8; 10]);
    let mut bytes = gguf_with(&meta, 1);
    let cut = 24 + 8 + 6 + 4 + 4 + 8 + 10;
    bytes.truncate(cut);
    // Per-element skipping fails on the first float that does not fit: offset cut-2, need 4.
    assert_eq!(parse(&bytes).unwrap_err(), format!("Why: GGUF truncated at offset {} (need 4 bytes).", cut - 2));
}
