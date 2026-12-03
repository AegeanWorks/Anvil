//! Shared helpers for the Rust log generators in src/bin/.
//! Pure std plus the Anvil JSON reader; no external crates.
use crate::json::Json;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

pub fn project_root() -> &'static str {
    env!("CARGO_MANIFEST_DIR")
}

pub fn read_stdin_entries() -> Result<Vec<Json>, String> {
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .map_err(|e| format!("Why: cannot read stdin: {e}"))?;
    let root = Json::parse(text.trim())
        .map_err(|e| format!("Why: stdin is not valid JSON: {e}"))?;
    match root {
        Json::Arr(items) => Ok(items),
        one => Ok(vec![one]),
    }
}

pub fn read_jsonl(path: &Path) -> Vec<Json> {
    match fs::read_to_string(path) {
        Ok(text) => text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .filter_map(|line| Json::parse(line).ok())
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Appends the entries whose key is not yet in the jsonl log and returns how
/// many were new. Failures are reported, never swallowed: the append-only
/// record must not silently lose entries while callers print "Recorded N new".
pub fn append_unique(path: &Path, entries: &[Json], key: impl Fn(&Json) -> String) -> Result<usize, String> {
    let seen: HashSet<String> = read_jsonl(path).iter().map(&key).collect();
    let fresh: Vec<&Json> = entries.iter().filter(|e| !seen.contains(&key(e))).collect();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            format!("Why: cannot create log directory {}: {e}. Fix: check the runs/ path is writable.", parent.display())
        })?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path).map_err(|e| {
        format!("Why: cannot open log {}: {e}. Fix: check the log file is writable.", path.display())
    })?;
    for entry in &fresh {
        writeln!(file, "{}", entry.to_text()).map_err(|e| {
            format!("Why: cannot append to log {}: {e}. Fix: check the log file is writable and not full.", path.display())
        })?;
    }
    Ok(fresh.len())
}

pub fn field_str(value: &Json, key: &str) -> String {
    value
        .get(key)
        .and_then(Json::as_str)
        .unwrap_or("")
        .to_string()
}

pub fn field<'a>(value: &'a Json, key: &str) -> Option<&'a Json> {
    value.get(key)
}

pub fn object_or_parsed(value: Option<&Json>) -> Option<Json> {
    match value {
        Some(Json::Str(text)) => Json::parse(text).ok(),
        Some(other) => Some(other.clone()),
        None => None,
    }
}

pub fn pairs(value: &Json) -> Vec<String> {
    match value {
        Json::Obj(entries) => entries
            .iter()
            .map(|(k, v)| format!("{}={}", k, display(v)))
            .collect(),
        Json::Arr(items) => items.iter().map(display).collect(),
        other => vec![display(other)],
    }
}

pub fn display(value: &Json) -> String {
    match value {
        Json::Str(text) => text.clone(),
        other => other.to_text(),
    }
}

pub fn write_text(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Why: cannot create directory: {e}"))?;
    }
    fs::write(path, text).map_err(|e| format!("Why: cannot write {}: {e}", path.display()))
}

pub fn token_speeds(value: &Json) -> Vec<String> {
    match value {
        Json::Obj(entries) => entries
            .iter()
            .filter(|(key, _)| key.contains("tok_s"))
            .map(|(key, val)| format!("{}={} tok/s", key, display(val)))
            .collect(),
        _ => Vec::new(),
    }
}
