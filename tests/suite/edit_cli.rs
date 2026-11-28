use anvil::gguf::edit_tensor;
use anvil::quant::{quantize_block, BLOCK};
use anvil::spec_from_json;
use anvil::json::Json;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

const SPEC: &str = r#"{"edits":[{"layer":0,"matrix":"down_proj","axis":"row","indices":[1],"value":{"scale":0.5}}]}"#;

fn fixture() -> Vec<u8> {
    let (rows, cols) = (4usize, 64usize);
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"GGUF");
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&2u64.to_le_bytes());
    bytes.extend_from_slice(&0u64.to_le_bytes());
    for (name, offset) in [("a", 0u64), ("w", (rows * cols / BLOCK * 34) as u64)] {
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&(rows as u64).to_le_bytes());
        bytes.extend_from_slice(&(cols as u64).to_le_bytes());
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&offset.to_le_bytes());
    }
    bytes.resize((bytes.len() + 31) & !31, 0);
    let values: Vec<f32> = (0..2 * rows * cols).map(|i| ((i * 13 % 61) as f32 - 30.0) / 9.0).collect();
    for block in values.chunks_exact(BLOCK) { bytes.extend_from_slice(&quantize_block(8, block).unwrap()); }
    bytes.extend_from_slice(b"tail");
    bytes
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("anvil-edit-cli-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn expected() -> Vec<u8> {
    let spec = spec_from_json(&Json::parse(SPEC).unwrap()).unwrap();
    edit_tensor(&fixture(), "w", &spec).unwrap()
}

fn run(dir: &PathBuf, args: &[&str]) {
    let output = Command::new(env!("CARGO_BIN_EXE_anvil")).args(args).current_dir(dir).output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(stdout.contains("Wrote edited GGUF"), "{stdout}{}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn edit_command_writes_the_library_result_to_a_new_file_and_in_place() {
    let dir = temp_dir("edit");
    fs::write(dir.join("spec.json"), SPEC).unwrap();
    fs::write(dir.join("model.gguf"), fixture()).unwrap();
    run(&dir, &["edit", "--spec", "spec.json", "--gguf", "model.gguf", "--tensor", "w", "--out", "edited.gguf"]);
    assert!(fs::read(dir.join("edited.gguf")).unwrap() == expected());
    assert!(fs::read(dir.join("model.gguf")).unwrap() == fixture(), "source must be untouched");
    run(&dir, &["edit", "--spec", "spec.json", "--gguf", "model.gguf", "--tensor", "w", "--out", "model.gguf"]);
    assert!(fs::read(dir.join("model.gguf")).unwrap() == expected());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn full_command_still_replaces_its_input_in_place() {
    let dir = temp_dir("full");
    fs::write(dir.join("spec.json"), SPEC).unwrap();
    fs::write(dir.join("model.gguf"), fixture()).unwrap();
    let examples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples");
    let base = examples.join("metrics_base.json");
    let candidate = examples.join("metrics_win.json");
    let probe = if cfg!(windows) { "echo {\"passed\":1,\"total\":1,\"median_tok_s\":1.0}" } else { "echo '{\"passed\":1,\"total\":1,\"median_tok_s\":1.0}'" };
    run(&dir, &["full", "--spec", "spec.json", "--gguf", "model.gguf", "--tensor", "w", "--out", "model.gguf",
        "--probe", probe, "--base", base.to_str().unwrap(), "--candidate", candidate.to_str().unwrap()]);
    assert!(fs::read(dir.join("model.gguf")).unwrap() == expected());
    fs::remove_dir_all(dir).unwrap();
}
