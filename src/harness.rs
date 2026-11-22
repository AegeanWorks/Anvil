//! Pure frozen-item harness: pinned hashes, exact-coverage regrade, deterministic
//! random controls and a qualityPerSec report. No I/O, no clock, no process.

use crate::json::Json;
use crate::{Metrics, Verdict};

#[derive(Clone, Debug, PartialEq)]
pub enum Check {
    Exact(String),
    Contains(String),
    Numeric { expected: f64, tol: f64 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub prompt: String,
    pub checks: Vec<Check>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ItemSet {
    pub items: Vec<Item>,
}

impl ItemSet {
    pub fn from_json(root: &Json) -> Result<Self, String> {
        let arr = root.get("items").and_then(|v| v.as_array())
            .ok_or_else(|| "Why: item file needs an 'items' array. Fix: see examples/items.json.".to_string())?;
        let mut items = Vec::new();
        for (i, entry) in arr.iter().enumerate() {
            let id = entry.get("id").and_then(|v| v.as_str())
                .ok_or_else(|| format!("Why: items[{i}] needs an id."))?.to_string();
            let prompt = entry.get("prompt").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let checks_json = entry.get("checks").and_then(|v| v.as_array()).unwrap_or(&[]);
            let mut checks = Vec::new();
            for check in checks_json {
                if let Some(s) = check.get("exact").and_then(|v| v.as_str()) {
                    checks.push(Check::Exact(s.to_string()));
                } else if let Some(s) = check.get("contains").and_then(|v| v.as_str()) {
                    checks.push(Check::Contains(s.to_string()));
                } else if let Some(n) = check.get("number").and_then(|v| v.as_f64()) {
                    let tol = check.get("tol").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    checks.push(Check::Numeric { expected: n, tol });
                } else {
                    return Err(format!("Why: items[{i}] has an unsupported check. Fix: use exact, contains or number+tol."));
                }
            }
            items.push(Item { id, prompt, checks });
        }
        Ok(Self { items })
    }

    pub fn hash(&self) -> u64 {
        let mut canonical = String::new();
        for item in &self.items {
            canonical.push_str(&item.id);
            canonical.push('\u{1f}');
            canonical.push_str(&item.prompt);
            for check in &item.checks {
                canonical.push('\u{1e}');
                match check {
                    Check::Exact(s) => canonical.push_str(&format!("e:{s}")),
                    Check::Contains(s) => canonical.push_str(&format!("c:{s}")),
                    Check::Numeric { expected, tol } => canonical.push_str(&format!("n:{expected}:{tol}")),
                }
            }
            canonical.push('\u{1d}');
        }
        let mut h = 0xcbf29ce484222325u64;
        for b in canonical.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub hash: u64,
    pub ids: Vec<String>,
    pub pin: String,
}

pub fn freeze(items: &ItemSet, pin: &str) -> Manifest {
    let mut ids: Vec<String> = items.items.iter().map(|i| i.id.clone()).collect();
    ids.sort();
    Manifest { hash: items.hash(), ids, pin: pin.to_string() }
}

pub fn manifest_from_json(root: &Json) -> Result<Manifest, String> {
    let hash = root.get("hash").and_then(|v| v.as_u64())
        .ok_or_else(|| "Why: manifest needs integer 'hash'.".to_string())?;
    let ids = root.get("ids").and_then(|v| v.as_array())
        .ok_or_else(|| "Why: manifest needs an 'ids' array.".to_string())?
        .iter().map(|v| v.as_str().map(str::to_string)
            .ok_or_else(|| "Why: manifest id is not a string.".to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let pin = root.get("pin").and_then(|v| v.as_str()).unwrap_or("").to_string();
    Ok(Manifest { hash, ids, pin })
}

pub fn manifest_text(manifest: &Manifest) -> String {
    let ids = manifest.ids.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(",");
    format!("{{\n  \"hash\": {},\n  \"ids\": [{ids}],\n  \"pin\": \"{}\"\n}}\n", manifest.hash, manifest.pin)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Generation {
    pub id: String,
    pub text: String,
}

pub fn gens_from_json(root: &Json) -> Result<Vec<Generation>, String> {
    let arr = root.get("gens").and_then(|v| v.as_array())
        .ok_or_else(|| "Why: gens file needs a 'gens' array.".to_string())?;
    arr.iter().map(|entry| {
        let id = entry.get("id").and_then(|v| v.as_str())
            .ok_or_else(|| "Why: a generation has no id.".to_string())?.to_string();
        let text = entry.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string();
        Ok(Generation { id, text })
    }).collect()
}

fn last_number(text: &str) -> Option<f64> {
    let cleaned = text.replace(',', "");
    let bytes = cleaned.as_bytes();
    let mut start = None;
    let mut last = None;
    for (i, b) in bytes.iter().enumerate() {
        if b.is_ascii_digit() || *b == b'-' || *b == b'.' {
            if start.is_none() { start = Some(i); }
        } else if let Some(s) = start.take() {
            if let Ok(n) = cleaned[s..i].parse::<f64>() { last = Some(n); }
        }
    }
    if let Some(s) = start {
        if let Ok(n) = cleaned[s..].parse::<f64>() { last = Some(n); }
    }
    last
}

/// Evaluate arbitrary JSON checks against one probe answer. Used by the real
/// per-item probe path where exam checks are Json values from the frozen file.
pub fn evaluate_checks(checks: &[Json], text: &str) -> (usize, usize) {
    let mut passed = 0;
    for check in checks {
        let ok = match check {
            Json::Obj(_) => {
                if let Some(expected) = check.get("exact").and_then(|v| v.as_str()) {
                    text.trim() == expected.trim()
                } else if let Some(needle) = check.get("contains").and_then(|v| v.as_str()) {
                    text.contains(needle)
                } else if let Some(expected) = check.get("number").and_then(|v| v.as_f64()) {
                    let tol = check.get("tol").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    last_number(text).map(|n| (n - expected).abs() <= tol).unwrap_or(false)
                } else if let Some(expected) = check.get("choice").and_then(|v| v.as_str()) {
                    text.trim() == expected || text.split_whitespace().last() == Some(expected)
                } else {
                    false
                }
            }
            _ => false,
        };
        if ok { passed += 1; }
    }
    (passed, checks.len())
}

/// A probe may print plain text or one JSON object with `text` and optional
/// `tok_s`. Pure: the shell owns the process and the bytes.
pub fn parse_probe_output(text: &str) -> Result<(String, Option<f64>), String> {
    let trimmed = text.trim();
    match Json::parse(trimmed) {
        Ok(root) => {
            let answer = root.get("text").and_then(|v| v.as_str())
                .ok_or_else(|| "Why: probe JSON has no 'text'. Fix: print {\"text\":\"...\"}.".to_string())?;
            let speed = root.get("tok_s").and_then(|v| v.as_f64())
                .or_else(|| root.get("median_tok_s").and_then(|v| v.as_f64()));
            Ok((answer.to_string(), speed))
        }
        Err(_) => Ok((trimmed.to_string(), None)),
    }
}

fn evaluate(item: &Item, text: &str) -> (usize, usize) {
    let mut passed = 0;
    for check in &item.checks {
        let ok = match check {
            Check::Exact(s) => text.trim() == s.trim(),
            Check::Contains(s) => text.contains(s),
            Check::Numeric { expected, tol } => last_number(text)
                .map(|n| (n - expected).abs() <= *tol).unwrap_or(false),
        };
        if ok { passed += 1; }
    }
    (passed, item.checks.len())
}

/// Regrade saved texts with a pinned item set. Exact one-each coverage is
/// mandatory — a subset must never report full agreement (crucible WSP8 bug).
pub fn regrade_with_speed(items: &ItemSet, manifest: &Manifest, gens: &[Generation], median_tok_s: f64) -> Result<Metrics, String> {
    if items.hash() != manifest.hash {
        return Err("Why: item set drifted from the frozen manifest hash. Fix: re-freeze with a recorded reason.".into());
    }
    let mut by_id: std::collections::HashMap<&str, &Item> = std::collections::HashMap::new();
    for item in &items.items {
        if by_id.insert(&item.id, item).is_some() {
            return Err(format!("Why: duplicate item id {:?}. Fix: use unique ids.", item.id));
        }
    }
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for gen in gens {
        if !by_id.contains_key(gen.id.as_str()) {
            return Err(format!("Why: unknown generation id {:?}. Fix: regrade only frozen items.", gen.id));
        }
        if !seen.insert(&gen.id) {
            return Err(format!("Why: duplicate generation for {:?}. Fix: one text per item.", gen.id));
        }
    }
    if seen.len() != items.items.len() {
        return Err(format!("Why: saved texts cover {}/{} frozen items. Fix: regenerate the missing items.", seen.len(), items.items.len()));
    }
    let mut passed_items = 0;
    for gen in gens {
        let item = by_id[gen.id.as_str()];
        let (p, total) = evaluate(item, &gen.text);
        if total > 0 && p == total { passed_items += 1; }
    }
    Ok(Metrics { passed: passed_items, total: items.items.len(), median_tok_s })
}

pub fn regrade(items: &ItemSet, manifest: &Manifest, gens: &[Generation]) -> Result<Metrics, String> {
    regrade_with_speed(items, manifest, gens, 0.0)
}

/// Deterministic, distinct control indices from a seed (no RNG crate).
pub fn control_indices(seed: u64, n: usize, count: usize) -> Vec<usize> {
    if n == 0 { return Vec::new(); }
    let mut x = seed ^ 0x9e3779b97f4a7c15;
    let mut out = Vec::new();
    while out.len() < count.min(n) {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let idx = ((x >> 33) as usize) % n;
        if !out.contains(&idx) { out.push(idx); }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub metrics: Metrics,
    pub verdict: Verdict,
    pub manifest_hash: u64,
    pub precision_max_abs_error: Option<f32>,
}

impl Report {
    pub fn new(metrics: Metrics, verdict: Verdict, manifest_hash: u64) -> Self {
        Self { metrics, verdict, manifest_hash, precision_max_abs_error: None }
    }

    pub fn with_precision(mut self, max_abs_error: f32) -> Self {
        self.precision_max_abs_error = Some(max_abs_error);
        self
    }
}

/// Extract metrics from a probe's stdout. The shell captures the bytes; this
/// function is pure and tolerates log lines around one JSON object.
pub fn metrics_from_probe_stdout(text: &str) -> Result<Metrics, String> {
    let trimmed = text.trim();
    if let Ok(root) = Json::parse(trimmed) {
        return crate::metrics_from_json(&root);
    }
    if let (Some(start), Some(end)) = (text.find('{'), text.rfind('}')) {
        if end > start {
            let root = Json::parse(&text[start..=end])?;
            return crate::metrics_from_json(&root);
        }
    }
    Err("Why: probe stdout holds no metrics JSON object. Fix: print {\"passed\":N,\"total\":N,\"median_tok_s\":F}.".into())
}

/// Turn measurement-log lines into a citable claim table. Pure; the shell owns
/// the file at both ends.
pub fn article_claims(log_text: &str) -> Result<String, String> {
    let mut rows = Vec::new();
    for (index, line) in log_text.lines().map(str::trim).enumerate().filter(|(_, l)| !l.is_empty()) {
        let root = Json::parse(line)?;
        let digest = root.get("spec_digest").and_then(|v| v.as_str()).unwrap_or("unknown");
        let passed = root.get("passed").and_then(|v| v.as_u64()).unwrap_or(0);
        let total = root.get("total").and_then(|v| v.as_u64()).unwrap_or(0);
        let qps = root.get("qualityPerSec").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let verdict = root.get("verdict").and_then(|v| v.as_str()).unwrap_or("unknown");
        rows.push(format!(
            "| {digest} | {passed}/{total} | {qps:.3} | {verdict} | `runs/measurements.jsonl` line {} (ADR-004) |",
            index + 1
        ));
    }
    if rows.is_empty() {
        return Err("Why: measurement log has no claims. Fix: run a judged cycle first.".into());
    }
    Ok(format!(
        "# Anvil measurement claims\n\n| Spec digest | Passed | qualityPerSec | Verdict | Evidence |\n|---|---|---|---|---|\n{}\n",
        rows.join("\n")
    ))
}

/// Add an item-family tag to a measurement log line. Pure: the caller owns the
/// file. Existing tags are preserved, and invalid JSON is rejected.
pub fn log_line_with_family(line: &str, family: &str) -> Result<String, String> {
    let root = Json::parse(line)?;
    if !matches!(root, Json::Obj(_)) {
        return Err("Why: a measurement line must be a JSON object.".into());
    }
    if root.get("family").is_some() {
        return Ok(line.trim().to_string());
    }
    let trimmed = line.trim();
    if !trimmed.ends_with('}') {
        return Err("Why: measurement line has no closing brace.".into());
    }
    let escaped = family.replace('\\', "\\\\").replace('"', "\\\"");
    Ok(format!("{},\"family\":\"{escaped}\"}}", &trimmed[..trimmed.len() - 1]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallVerdict {
    Confirm,
    Unconfirmed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WallAudit {
    pub families: usize,
    pub adopted: usize,
    pub rejected: usize,
    pub verdict: WallVerdict,
}

/// Multi-family confirmation wall. A result is confirmed only when at least
/// `min_families` independent, tagged families adopted it and no family
/// rejected it. Pure: the shell passes the measurement-log text.
pub fn confirm_wall(log_text: &str, min_families: usize) -> Result<WallAudit, String> {
    let mut by_family: std::collections::HashMap<String, (usize, usize)> = std::collections::HashMap::new();
    for line in log_text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let root = Json::parse(line)?;
        let family = root.get("family").and_then(|v| v.as_str())
            .ok_or_else(|| "Why: a measurement line has no 'family' tag. Fix: tag every arm with its item family.".to_string())?;
        let entry = by_family.entry(family.to_string()).or_insert((0, 0));
        match root.get("verdict").and_then(|v| v.as_str()).unwrap_or("") {
            "Adopt" => entry.0 += 1,
            "Reject" | "Tradeoff" => entry.1 += 1,
            _ => {}
        }
    }
    if by_family.is_empty() {
        return Err("Why: no tagged measurements. Fix: run judged cycles with a family tag first.".into());
    }
    let adopted: usize = by_family.values().map(|(a, _)| *a).sum();
    let rejected: usize = by_family.values().map(|(_, r)| *r).sum();
    let clean = by_family.values().filter(|(a, r)| *a > 0 && *r == 0).count();
    let verdict = if clean >= min_families && rejected == 0 {
        WallVerdict::Confirm
    } else {
        WallVerdict::Unconfirmed
    };
    Ok(WallAudit { families: by_family.len(), adopted, rejected, verdict })
}

pub fn wall_text(audit: &WallAudit, min_families: usize) -> String {
    format!(
        "{{\"families\":{},\"adopted\":{},\"rejected\":{},\"min_families\":{},\"verdict\":\"{:?}\"}}\n",
        audit.families, audit.adopted, audit.rejected, min_families, audit.verdict
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimAudit {
    pub rows: usize,
    pub digests: Vec<String>,
}

/// Pure evidence gate. Every claim row must name a digest that exists on the
/// cited line of the measurement log, and its ADR must exist in the register.
pub fn verify_claims(markdown: &str, log_text: &str, adr_text: &str) -> Result<ClaimAudit, String> {
    let mut log_entries: Vec<(usize, String)> = Vec::new();
    for (index, line) in log_text.lines().enumerate() {
        if line.trim().is_empty() { continue; }
        let root = Json::parse(line)?;
        if let Some(digest) = root.get("spec_digest").and_then(|v| v.as_str()) {
            log_entries.push((index + 1, digest.to_string()));
        }
    }
    let mut digests = Vec::new();
    for line in markdown.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('|') { continue; }
        let cells: Vec<&str> = trimmed.trim_matches('|').split('|').map(str::trim).collect();
        if cells.len() < 5 { continue; }
        if cells[0] == "Spec digest" || cells[0].starts_with("---") { continue; }
        let digest = cells[0].to_string();
        let evidence = cells[4];
        let line_no = evidence.find("line ").and_then(|at| {
            let rest = &evidence[at + 5..];
            let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
            rest[..end].parse::<usize>().ok()
        }).ok_or_else(|| format!("Why: claim for {digest} has no measurement line number."))?;
        let adr = evidence.find("ADR-").map(|at| {
            let rest = &evidence[at + 4..]; // skip the "ADR-" prefix itself
            let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
            format!("ADR-{}", &rest[..end])
        }).ok_or_else(|| format!("Why: claim for {digest} has no ADR citation."))?;
        if adr == "ADR-" {
            return Err(format!("Why: claim for {digest} has an empty ADR citation."));
        }
        if !adr_text.contains(&adr) {
            return Err(format!("Why: claim cites {adr}, which is absent from the ADR register. Fix: add the ADR or correct the citation."));
        }
        if !log_entries.iter().any(|(n, d)| *n == line_no && *d == digest) {
            return Err(format!("Why: claim digest {digest} is missing from runs/measurements.jsonl line {line_no}. Fix: regrade and cite a measured line."));
        }
        digests.push(digest);
    }
    if digests.is_empty() {
        return Err("Why: no claim rows were found. Fix: generate a table with `anvil article` first.".into());
    }
    Ok(ClaimAudit { rows: digests.len(), digests })
}

pub fn report_text(report: &Report) -> String {
    format!(
        "{{\n  \"manifest_hash\": {},\n  \"passed\": {},\n  \"total\": {},\n  \"median_tok_s\": {:.3},\n  \"qualityPerSec\": {:.3},\n  \"verdict\": \"{:?}\"\n}}\n",
        report.manifest_hash, report.metrics.passed, report.metrics.total,
        report.metrics.median_tok_s, report.metrics.quality_per_sec(), report.verdict
    )
}
