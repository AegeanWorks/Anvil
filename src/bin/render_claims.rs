//! Render runs/science/CLAIM_INDEX.md from the experiment log.
//! Usage: cargo +stable-x86_64-pc-windows-gnu run --release --bin render_claims
use anvil::json::Json;
use anvil::logging::{field_str, object_or_parsed, pairs, project_root, read_jsonl, token_speeds, write_text};
use std::path::Path;

fn main() {
    let root = Path::new(project_root());
    let entries = read_jsonl(&root.join("runs/science/experiments.jsonl"));
    let mut out = String::from(
        "# Claim-to-evidence index\n\n\
         Generated from runs/science/experiments.jsonl by the render_claims Rust binary.\n\
         Use this when writing the article: every claim must name an experiment id and\n\
         its raw artifact. Records marked NOT CITABLE must never support a claim.\n\n\
         | Claim id | Experiment | Evidence strength | Statement | Key statistic | Caveats |\n\
         |---|---|---|---|---|---|\n",
    );
    for entry in &entries {
        let id = field_str(entry, "id");
        let status = field_str(entry, "status");
        let conclusion = field_str(entry, "conclusion");
        let analysis = object_or_parsed(entry.get("analysis"));
        let mut stats = Vec::new();
        let mut inferential = false;
        if let Some(value) = &analysis {
            stats = pairs(value);
            if let Some(Json::Str(verdict)) = value.get("verdict") {
                if verdict == "Reject" || verdict == "Adopt" {
                    inferential = true;
                }
            }
            if let Some(p) = value.get("p_value") {
                if !matches!(p, Json::Null) {
                    inferential = true;
                }
            }
        }
        let blocked = status == "blocked"
            || status == "reverted"
            || conclusion.starts_with("BLOCKED");
        let strength = if blocked {
            "NOT CITABLE"
        } else if inferential {
            "inferential"
        } else {
            "descriptive"
        };
        let caveats: Vec<String> = match entry.get("limitations") {
            Some(Json::Arr(items)) => items
                .iter()
                .map(|v| anvil::logging::display(v))
                .collect(),
            _ => Vec::new(),
        };
        let cell = |text: &str| text.replace('|', "/").replace('\n', " ");
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            id,
            id,
            strength,
            cell(&conclusion),
            cell(&stats.join("; ")),
            cell(&caveats.join(" "))
        ));
    }
    out.push_str(
        "\n## Rules\n\n\
         1. Cite experiment ids, not chat history or unreproducible shell output.\n\
         2. Inferential claims require a p-value or an explicit verdict plus the raw report.\n\
         3. Descriptive claims must say the sample size and that no significance test was run.\n\
         4. If an experiment is later superseded, record the superseding id (e.g. SCI-006B).\n",
    );
    out.push_str("\n## Parent chain\n\n| Experiment | Parent model | Parent experiment |\n|---|---|---|\n");
    for entry in &entries {
        let parent_model = field_str(entry, "parent_model");
        let parent_experiment = field_str(entry, "parent_experiment");
        if parent_model.is_empty() && parent_experiment.is_empty() { continue; }
        out.push_str(&format!("| {} | {} | {} |\n", field_str(entry, "id"), parent_model, parent_experiment));
    }
    out.push_str("\n## Token speed by experiment\n\n| Experiment | Token speed | Engine / caveat |\n|---|---|---|\n");
    for entry in &entries {
        let measurements = object_or_parsed(entry.get("measurements"));
        let speeds: Vec<String> = match &measurements {
            Some(value) => token_speeds(value),
            None => Vec::new(),
        };
        if speeds.is_empty() { continue; }
        let protocol = object_or_parsed(entry.get("protocol"));
        let environment = protocol.as_ref().and_then(|v| v.get("environment"));
        let engine = environment
            .and_then(|v| v.get("engine"))
            .map(anvil::logging::display)
            .unwrap_or_else(|| "engine not recorded".into());
        out.push_str(&format!("| {} | {} | {} |\n", field_str(entry, "id"), speeds.join("; "), engine.replace('|', "/").replace('\n', " ")));
    }
    let path = root.join("runs/science/CLAIM_INDEX.md");
    if let Err(message) = write_text(&path, &out) {
        eprintln!("{message}");
        std::process::exit(2);
    }
    println!("Wrote {} with {} rows", path.display(), entries.len());
}
