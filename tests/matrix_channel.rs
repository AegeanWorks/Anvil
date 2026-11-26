// The edit channel must address the matrix a tensor actually holds, not only
// down_proj: ffn_up (up_proj), ffn_gate (gate_proj) and attn_output (o_proj)
// rows are the same kind of neuron edit. A spec whose matrix does not match
// the tensor is refused with an explanatory error.
use anvil::gguf::{edit_tensor, f16_to_f32, f32_to_f16, matrix_for_tensor};
use anvil::Matrix;

fn gguf_f16(tensor_name: &str) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(b"GGUF");
    v.extend_from_slice(&3u32.to_le_bytes());
    v.extend_from_slice(&1u64.to_le_bytes());
    v.extend_from_slice(&0u64.to_le_bytes());
    let name = tensor_name.as_bytes();
    v.extend_from_slice(&(name.len() as u64).to_le_bytes());
    v.extend_from_slice(name);
    v.extend_from_slice(&2u32.to_le_bytes());
    v.extend_from_slice(&2u64.to_le_bytes());
    v.extend_from_slice(&3u64.to_le_bytes());
    v.extend_from_slice(&1u32.to_le_bytes()); // F16
    let header = v.len() + 8;
    let off = ((header + 31) / 32) * 32;
    v.extend_from_slice(&0u64.to_le_bytes());
    v.resize(off, 0);
    for x in [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0] {
        v.extend_from_slice(&f32_to_f16(x).to_le_bytes());
    }
    v
}

fn spec(json: &str) -> anvil::EditSpec {
    let root = anvil::json::Json::parse(json).unwrap();
    anvil::spec_from_json(&root).unwrap()
}

// The fixture writes the 2x3 F16 matrix at byte 96.
fn values(bytes: &[u8]) -> Vec<f32> {
    (0..6).map(|i| {
        let s = 96 + i * 2;
        f16_to_f32(u16::from_le_bytes([bytes[s], bytes[s + 1]]))
    }).collect()
}

#[test]
fn tensor_names_map_to_their_matrix_channel() {
    assert_eq!(matrix_for_tensor("blk.1.ffn_up.weight"), Matrix::UpProj);
    assert_eq!(matrix_for_tensor("blk.1.ffn_gate.weight"), Matrix::GateProj);
    assert_eq!(matrix_for_tensor("blk.1.attn_output.weight"), Matrix::OProj);
    assert_eq!(matrix_for_tensor("blk.1.ffn_down.weight"), Matrix::DownProj);
    assert_eq!(matrix_for_tensor("w"), Matrix::DownProj, "unrecognized names keep the historical channel");
}

#[test]
fn up_proj_row_edit_changes_only_the_selected_row() {
    let bytes = gguf_f16("blk.0.ffn_up.weight");
    let edited = edit_tensor(&bytes, "blk.0.ffn_up.weight",
        &spec(r#"{"edits":[{"layer":0,"matrix":"up_proj","axis":"row","indices":[1],"value":"zero"}]}"#))
        .expect("up_proj edit");
    assert_eq!(values(&edited), vec![1.0, 2.0, 3.0, 0.0, 0.0, 0.0], "row 1 zeroed, rows 0 and 2 intact");
}

#[test]
fn gate_and_o_proj_rows_are_editable_too() {
    for (tensor, matrix) in [("blk.0.ffn_gate.weight", "gate_proj"), ("blk.0.attn_output.weight", "o_proj")] {
        let bytes = gguf_f16(tensor);
        let json = format!(r#"{{"edits":[{{"layer":0,"matrix":"{matrix}","axis":"row","indices":[0],"value":{{"scale":0.5}}}}]}}"#);
        let edited = edit_tensor(&bytes, tensor, &spec(&json)).unwrap_or_else(|e| panic!("{matrix}: {e}"));
        assert_eq!(values(&edited), vec![0.5, 1.0, 1.5, 4.0, 5.0, 6.0], "{matrix} row 0 halved");
    }
}

#[test]
fn a_down_proj_spec_on_an_up_proj_tensor_is_refused() {
    let bytes = gguf_f16("blk.0.ffn_up.weight");    let err = edit_tensor(&bytes, "blk.0.ffn_up.weight",
        &spec(r#"{"edits":[{"layer":0,"matrix":"down_proj","axis":"row","indices":[1],"value":"zero"}]}"#))
        .unwrap_err();
    assert!(err.contains("up_proj"), "the error must name the tensor's matrix: {err}");
}
