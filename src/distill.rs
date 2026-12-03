//! `anvil distill`: config validation and stage dispatch for the integrated
//! distillation workflow (wave47). Dispatch-only: it owns no edit/gate/chain
//! semantics of its own - each stage is a python probe under probes/distill/
//! driven by one config file, and adoption goes through `edge_chain set`
//! which enforces G-010 (Adopt-grade evidence) itself.
//!
//! Stages: synth -> train -> merge -> gate -> adopt. Every stage is resumable
//! via state files under the config's state_dir.
//!
//! Contract (PRINCIPLE-009): this module validates and dispatches only. It
//! never mutates edit/gate/chain semantics.

use crate::json::Json;

pub const STAGES: [&str; 5] = ["synth", "train", "merge", "gate", "adopt"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Synth,
    Train,
    Merge,
    Gate,
    Adopt,
}

pub fn stage_of(name: &str) -> Result<Stage, String> {
    match name {
        "synth" => Ok(Stage::Synth),
        "train" => Ok(Stage::Train),
        "merge" => Ok(Stage::Merge),
        "gate" => Ok(Stage::Gate),
        "adopt" => Ok(Stage::Adopt),
        other => Err(format!(
            "Why: unknown distill stage {other:?}. Fix: one of {}.",
            STAGES.join("|")
        )),
    }
}

fn need_str(root: &Json, path: &str) -> Result<(), String> {
    let mut node = root;
    for part in path.split('.') {
        node = node.get(part).ok_or_else(|| {
            format!("Why: distill config missing {path}. Fix: add {path} to the config.")
        })?;
    }
    if node.as_str().map_or(true, |s| s.is_empty()) {
        return Err(format!(
            "Why: distill config {path} must be a non-empty string. Fix: set it."
        ));
    }
    Ok(())
}

fn need_port(root: &Json, path: &str) -> Result<(), String> {
    let mut node = root;
    for part in path.split('.') {
        node = node.get(part).ok_or_else(|| {
            format!("Why: distill config missing {path}. Fix: add {path} to the config.")
        })?;
    }
    let port = node.as_u64().ok_or_else(|| {
        format!("Why: distill config {path} must be an integer port. Fix: set 1-65535.")
    })?;
    if port == 0 || port > 65535 {
        return Err(format!(
            "Why: distill config {path} port {port} out of range. Fix: use 1-65535."
        ));
    }
    Ok(())
}

fn need_u64(root: &Json, path: &str, name: &str) -> Result<(), String> {
    let mut node = root;
    for part in path.split('.') {
        node = node.get(part).ok_or_else(|| {
            format!("Why: distill config missing {path}. Fix: add {path} to the config.")
        })?;
    }
    let v = node.as_u64().ok_or_else(|| {
        format!("Why: distill config {path} must be a positive integer. Fix: set {name} >= 1.")
    })?;
    if v == 0 {
        return Err(format!(
            "Why: distill config {path} must be >= 1. Fix: set {name} >= 1."
        ));
    }
    Ok(())
}

fn need_str_list(root: &Json, path: &str) -> Result<(), String> {
    let mut node = root;
    for part in path.split('.') {
        node = node.get(part).ok_or_else(|| {
            format!("Why: distill config missing {path}. Fix: add {path} to the config.")
        })?;
    }
    let arr = node.as_array().ok_or_else(|| {
        format!("Why: distill config {path} must be a JSON array of family names. Fix: set it.")
    })?;
    if arr.is_empty() || arr.iter().any(|v| v.as_str().map_or(true, |s| s.is_empty())) {
        return Err(format!(
            "Why: distill config {path} must hold non-empty family names. Fix: set it."
        ));
    }
    Ok(())
}

/// Validate the full distill config: every stage's required fields present,
/// ports in range, positive counts. Errors always carry Why:/Fix:.
pub fn validate_config(root: &Json) -> Result<(), String> {
    need_str(root, "student.gguf")?;
    need_port(root, "student.port")?;
    need_str(root, "student.hf_name")?;
    need_port(root, "donor.port")?;
    need_str_list(root, "synth.families")?;
    need_u64(root, "synth.per_family", "per_family")?;
    need_u64(root, "train.r", "r")?;
    need_u64(root, "train.alpha", "alpha")?;
    need_u64(root, "train.epochs", "epochs")?;
    need_u64(root, "train.batch_rows", "batch_rows")?;
    need_str(root, "paths.state_dir")?;
    need_str(root, "paths.convert_script")?;
    need_str(root, "paths.out_gguf")?;
    need_str(root, "gate.exams")?;
    need_str(root, "gate.grader")?;
    need_str(root, "gate.baseline_cache")?;
    need_str(root, "chain.experiment")?;
    Ok(())
}
