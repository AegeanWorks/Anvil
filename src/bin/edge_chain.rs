//! Enforce cumulative edge chaining (G-009, ADR-160).
//!   edge_chain status
//!   edge_chain set --model <gguf> --experiment <SCI-NNN>
//!   edge_chain child --parent <gguf> --spec <file> --tensor <name> --out <gguf> --wave <id> --title <text> [--summary <text>]
use anvil::{baseline, chain, gguf, json, shell, spec_from_json};
use std::fs;
use std::path::Path;

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn digest(text: &str) -> String {
    let mut h = 0xcbf29ce484222325u64;
    for b in text.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("status") => {
            match chain::load() {
                Some(edge) => println!("{{\"model\":{},\"experiment\":{}}}",
                    json::Json::Str(edge.model).to_text(), json::Json::Str(edge.experiment).to_text()),
                None => println!("{{\"model\":\"\",\"experiment\":\"\"}}"),
            }
            Ok(())
        }
        Some("root") => {
            let model = flag(&args, "--model").unwrap_or("");
            let experiment = flag(&args, "--experiment").unwrap_or("");
            if model.is_empty() || experiment.is_empty() {
                Err("Why: root needs --model and --experiment. Fix: supply both.".into())
            } else {
                println!("baseline root set: {model} ({experiment})");
                chain::save(&chain::Edge { model: model.into(), experiment: experiment.into() })
            }
        }
        Some("set") => {
            let model = flag(&args, "--model").unwrap_or("");
            let experiment = flag(&args, "--experiment").unwrap_or("");
            let evidence_path = flag(&args, "--evidence").unwrap_or("");
            if model.is_empty() || experiment.is_empty() || evidence_path.is_empty() {
                Err("Why: set needs --model --experiment --evidence. Fix: supply all three.".into())
            } else {
                let text = fs::read_to_string(Path::new(evidence_path))
                    .map_err(|e| format!("Why: cannot read evidence: {e}"))?;
                let evidence = json::Json::parse(&text)?;
                let decision = chain::classify_edge(&evidence)?;
                if !decision.is_edge {
                    return Err(format!("Why: evidence is {} ({}) and G-010 forbids setting a non-edge parent. Fix: build another child.", decision.kind, decision.reason));
                }
                println!("edge accepted: {} ({})", decision.kind, decision.reason);
                chain::save(&chain::Edge { model: model.into(), experiment: experiment.into() })
            }
        }
        Some("significance") => {
            let before_path = flag(&args, "--before").unwrap_or("");
            let after_path = flag(&args, "--after").unwrap_or("");
            if before_path.is_empty() || after_path.is_empty() {
                Err("Why: significance needs --before and --after sample files. Fix: supply both.".into())
            } else {
                let read = |path: &str| -> Result<Vec<f64>, String> {
                    let text = fs::read_to_string(Path::new(path))
                        .map_err(|e| format!("Why: cannot read samples: {e}"))?;
                    let root = json::Json::parse(&text)?;
                    let rows = root.get("samples").and_then(json::Json::as_array)
                        .ok_or_else(|| "Why: sample file has no samples array.".to_string())?;
                    rows.iter().map(|v| v.as_f64().ok_or_else(|| "Why: non-numeric sample.".to_string())).collect()
                };
                let p = chain::paired_sign_p(&read(before_path)?, &read(after_path)?)?;
                println!("{{\"p\":{}}}", p);
                Ok(())
            }
        }
        Some("classify") => {
            let path = flag(&args, "--evidence").unwrap_or("");
            if path.is_empty() {
                Err("Why: classify needs --evidence <file>. Fix: supply an evidence JSON.".into())
            } else {
                let text = fs::read_to_string(Path::new(path))
                    .map_err(|e| format!("Why: cannot read evidence: {e}"))?;
                let evidence = json::Json::parse(&text)?;
                let decision = chain::classify_edge(&evidence)?;
                println!("{{\"is_edge\":{},\"kind\":{},\"reason\":{}}}",
                    decision.is_edge,
                    json::Json::Str(decision.kind).to_text(),
                    json::Json::Str(decision.reason).to_text());
                Ok(())
            }
        }
        Some("child") => {
            let parent = flag(&args, "--parent").unwrap_or("");
            let spec_path = flag(&args, "--spec").unwrap_or("");
            let tensor = flag(&args, "--tensor").unwrap_or("");
            let out = flag(&args, "--out").unwrap_or("");
            let wave = flag(&args, "--wave").unwrap_or("");
            let title = flag(&args, "--title").unwrap_or("");
            if [parent, spec_path, tensor, out, wave, title].iter().any(|v| v.is_empty()) {
                Err("Why: child needs --parent --spec --tensor --out --wave --title. Fix: supply all.".into())
            } else {
                chain::check_edit_parent(parent)?;
                let spec_text = fs::read_to_string(Path::new(spec_path))
                    .map_err(|e| format!("Why: cannot read spec: {e}"))?;
                let root = json::Json::parse(&spec_text)?;
                let spec = spec_from_json(&root)?;
                spec.validate(30)?;
                let bytes = fs::read(Path::new(parent))
                    .map_err(|e| format!("Why: cannot read parent model: {e}"))?;
                let (patch, precision) = gguf::edit_tensor_patch(&bytes, tensor, &spec)?;
                let edited = patch.apply_to(&bytes);
                fs::write(Path::new(out), &edited)
                    .map_err(|e| format!("Why: cannot write child model: {e}"))?;
                // Fingerprint the exact in-memory child: source[..offset] ++
                // patch.bytes ++ source[offset + len..]. This is byte-identical
                // to the written file, so shell.rs's on-disk hash agrees and
                // the first gate can reuse the sidecar instead of hashing 145 MB.
                let patched_end = patch.offset + patch.bytes.len();
                let fingerprint = baseline::fingerprint_segments(&[
                    &bytes[..patch.offset],
                    &patch.bytes,
                    &bytes[patched_end..],
                ]);
                // Best-effort: metadata is read after the final model write;
                // a sidecar failure warns but never fails the child build.
                if let Err(error) = shell::emit_model_fingerprint_sidecar(out, &fingerprint) {
                    eprintln!("Why: fingerprint sidecar could not be written for {out:?}: {error}");
                }
                let edge = chain::load().ok_or("Why: no declared edge is recorded. Fix: run edge_chain set first.")?;
                let summary = flag(&args, "--summary").unwrap_or("child built from declared edge");
                println!("{{\"wave\":{},\"track\":\"model\",\"title\":{},\"summary\":{},\"parent_model\":{},\"parent_experiment\":{},\"metrics\":{{\"spec_digest\":{},\"bytes\":{},\"precision_error\":{}}},\"artifacts\":[{}]}}",
                    json::Json::Str(wave.into()).to_text(),
                    json::Json::Str(title.into()).to_text(),
                    json::Json::Str(summary.into()).to_text(),
                    json::Json::Str(edge.model).to_text(),
                    json::Json::Str(edge.experiment).to_text(),
                    json::Json::Str(digest(&spec_text)).to_text(),
                    edited.len(),
                    precision.max_abs_error,
                    json::Json::Str(out.into()).to_text());
                Ok(())
            }
        }
        _ => Err("Why: unknown edge_chain command. Fix: use status, root, set, significance, classify or child.".into()),
    };
    result
}
