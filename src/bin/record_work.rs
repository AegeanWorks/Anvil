//! Append work-wave entries and regenerate runs/WORK_LOG.md.
//! Usage: cargo +stable-x86_64-pc-windows-gnu run --release --bin record_work < entries.json
use anvil::json::Json;
use anvil::logging::{append_unique, display, field, field_str, object_or_parsed, pairs, project_root, read_jsonl, read_stdin_entries, write_text};
use std::path::Path;

fn required(entry: &Json) -> Result<(), String> {
    for key in ["wave", "track", "title", "summary"] {
        if entry.get(key).is_none() {
            return Err(format!("Why: entry has no {key}. Fix: add required fields."));
        }
    }
    let track = entry.get("track").and_then(anvil::json::Json::as_str).unwrap_or("");
    let has_parent = entry.get("parent_model").is_some() && entry.get("parent_experiment").is_some();
    let is_root = matches!(entry.get("edge_root"), Some(anvil::json::Json::Bool(true)));
    if track == "model" && !has_parent && !is_root {
        return Err("Why: model entry has no parent_model/parent_experiment. Fix: build with edge_chain child, or mark a new root with edge_root=true.".into());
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
    let log = root.join("runs/work_log.jsonl");
    let added = match append_unique(&log, &entries, |e| {
        format!("{}|{}", field_str(e, "wave"), field_str(e, "title"))
    }) {
        Ok(added) => added,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    let all = read_jsonl(&log);
    let mut out = String::from(
        "# Anvil work log (append-only evidence index)\n\n\
         Generated from runs/work_log.jsonl by the record_work Rust binary.\n\
         Do not edit by hand. Every wave, including rejected experiments, is recorded\n\
         with its metric, artifact paths and command so a later session can resume exactly\n\
         where this one stopped. Read this first when continuing Anvil work.\n\n",
    );
    out.push_str(&format!("Entries: {}\n\n", all.len()));
    for entry in &all {
        out.push_str(&format!(
            "## {} - {}\n\n",
            field_str(entry, "wave"),
            field_str(entry, "title")
        ));
        out.push_str(&format!(
            "- Track: {} | Date: {} | Status: {}\n",
            field_str(entry, "track"),
            if field_str(entry, "date").is_empty() { "unknown".into() } else { field_str(entry, "date") },
            if field_str(entry, "status").is_empty() { "completed".into() } else { field_str(entry, "status") }
        ));
        let parent_model = field_str(entry, "parent_model");
        let parent_experiment = field_str(entry, "parent_experiment");
        if !parent_model.is_empty() || !parent_experiment.is_empty() {
            out.push_str(&format!("- Parent: model={} experiment={}\n", parent_model, parent_experiment));
        }
        out.push_str(&format!("- {}\n", field_str(entry, "summary")));
        if let Some(metrics) = object_or_parsed(field(entry, "metrics")) {
            out.push_str(&format!("- Metrics: {}\n", pairs(&metrics).join(", ")));
        }
        if let Some(Json::Arr(items)) = field(entry, "artifacts") {
            for item in items {
                out.push_str(&format!("- Artifact: {}\n", display(item)));
            }
        }
        if let Some(Json::Arr(items)) = field(entry, "commands") {
            for item in items {
                out.push_str(&format!("- Command: {}\n", display(item)));
            }
        }
        out.push('\n');
    }
    let md = root.join("runs/WORK_LOG.md");
    if let Err(message) = write_text(&md, &out) {
        eprintln!("{message}");
        std::process::exit(2);
    }
    println!(
        "Recorded {} new, skipped {} duplicates; log now {} entries -> {}",
        added,
        entries.len() - added,
        all.len(),
        md.display()
    );
}
