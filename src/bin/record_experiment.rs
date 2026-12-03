//! Append scientific experiment records and regenerate runs/science/EXPERIMENTS.md.
//! Usage: cargo +stable-x86_64-pc-windows-gnu run --release --bin record_experiment < experiment.json
use anvil::json::Json;
use anvil::logging::{append_unique, display, field, field_str, object_or_parsed, pairs, project_root, read_jsonl, read_stdin_entries, token_speeds, write_text};
use std::path::Path;

fn required(entry: &Json) -> Result<(), String> {
    for key in [
        "id", "title", "date", "hypothesis", "prediction", "design", "protocol",
        "measurements", "analysis", "conclusion", "limitations", "artifacts",
    ] {
        if entry.get(key).is_none() {
            return Err(format!("Why: experiment has no {key}. Fix: add required fields."));
        }
    }
    let kind = entry.get("kind").and_then(anvil::json::Json::as_str).unwrap_or("");
    if kind == "model_candidate" {
        let has_parent = entry.get("parent_model").is_some() && entry.get("parent_experiment").is_some();
        if !has_parent {
            return Err("Why: model_candidate experiment has no parent_model/parent_experiment. Fix: add the declared edge parent (G-009).".into());
        }
    }
    Ok(())
}

fn main() {
    let entries = match read_stdin_entries() {
        Ok(value) => value,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    for entry in &entries {
        if let Err(message) = required(entry) {
            eprintln!("{message}");
            std::process::exit(2);
        }
    }
    let root = Path::new(project_root());
    let log = root.join("runs/science/experiments.jsonl");
    let added = match append_unique(&log, &entries, |e| field_str(e, "id")) {
        Ok(added) => added,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    let all = read_jsonl(&log);
    let mut out = String::from(
        "# Anvil scientific experiment log\n\n\
         Generated from runs/science/experiments.jsonl by the record_experiment Rust binary.\n\
         Do not edit by hand. Each record carries a hypothesis, prediction, design,\n\
         protocol with provenance hashes, raw measurements, statistical analysis,\n\
         conclusion and limitations. This is the source for any scientific article.\n\n",
    );
    out.push_str(&format!("Experiments: {}\n\n", all.len()));
    for entry in &all {
        out.push_str(&format!("## {} - {}\n\n", field_str(entry, "id"), field_str(entry, "title")));
        out.push_str(&format!(
            "- Date: {} | Status: {}\n",
            field_str(entry, "date"),
            if field_str(entry, "status").is_empty() { "completed".into() } else { field_str(entry, "status") }
        ));
        let parent_model = field_str(entry, "parent_model");
        let parent_experiment = field_str(entry, "parent_experiment");
        if !parent_model.is_empty() || !parent_experiment.is_empty() {
            out.push_str(&format!("- Parent: model={} experiment={}\n", parent_model, parent_experiment));
        }
        out.push_str(&format!("- Hypothesis: {}\n", field_str(entry, "hypothesis")));
        out.push_str(&format!("- Prediction: {}\n", field_str(entry, "prediction")));
        for key in ["design", "protocol", "measurements", "analysis"] {
            if let Some(value) = object_or_parsed(field(entry, key)) {
                if key == "measurements" {
                    let speeds = token_speeds(&value);
                    if !speeds.is_empty() {
                        out.push_str(&format!("- Token speed: {}\n", speeds.join("; ")));
                    }
                }
                out.push_str(&format!("- {}: {}\n", capitalize(key), pairs(&value).join("; ")));
            }
        }
        out.push_str(&format!("- Conclusion: {}\n", field_str(entry, "conclusion")));
        if let Some(Json::Arr(items)) = field(entry, "limitations") {
            for item in items {
                out.push_str(&format!("- Limitation: {}\n", display(item)));
            }
        }
        if let Some(Json::Arr(items)) = field(entry, "artifacts") {
            for item in items {
                let name = display(item);
                let exists = if root.join(&name).exists() { "OK" } else { "MISSING" };
                out.push_str(&format!("- Artifact [{}]: {}\n", exists, name));
            }
        }
        out.push('\n');
    }
    let md = root.join("runs/science/EXPERIMENTS.md");
    if let Err(message) = write_text(&md, &out) {
        eprintln!("{message}");
        std::process::exit(2);
    }
    println!(
        "Recorded {} new, skipped {} duplicates; total {} -> {}",
        added,
        entries.len() - added,
        all.len(),
        md.display()
    );
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}
