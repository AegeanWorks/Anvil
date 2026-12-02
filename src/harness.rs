//! Pure frozen-item harness: pinned hashes, exact-coverage regrade, deterministic
//! random controls and a qualityPerSec report. No I/O, no clock, no process.

use std::borrow::Cow;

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

/// Incremental FNV-1a sink. Implements fmt::Write so write! streams bytes
/// straight into the accumulator, with no canonical String and no per-check
/// format! temporaries. Byte-for-byte identical to the old two-pass hash.
struct FnvHasher {
    h: u64,
}

impl FnvHasher {
    fn new() -> Self {
        Self { h: 0xcbf29ce484222325u64 }
    }

    fn push_byte(&mut self, b: u8) {
        self.h ^= b as u64;
        self.h = self.h.wrapping_mul(0x100000001b3);
    }
}

impl std::fmt::Write for FnvHasher {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        for &b in s.as_bytes() {
            self.push_byte(b);
        }
        Ok(())
    }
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
        use std::fmt::Write as _;
        let mut w = FnvHasher::new();
        // Same byte stream as the old canonical String, fed straight to FNV.
        for item in &self.items {
            w.write_str(&item.id).expect("FnvHasher::write_str is infallible");
            w.write_char('\u{1f}').expect("FnvHasher::write_str is infallible");
            w.write_str(&item.prompt).expect("FnvHasher::write_str is infallible");
            for check in &item.checks {
                match check {
                    Check::Exact(s) => write!(w, "\u{1e}e:{s}"),
                    Check::Contains(s) => write!(w, "\u{1e}c:{s}"),
                    Check::Numeric { expected, tol } => write!(w, "\u{1e}n:{expected}:{tol}"),
                }
                .expect("FnvHasher::write_str is infallible");
            }
            w.write_char('\u{1d}').expect("FnvHasher::write_str is infallible");
        }
        w.h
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
    // Strip commas without allocating when there is none, mirroring the
    // borrowed cleaned helper in grading.rs. The byte scanner below is
    // unchanged, so token and parse semantics stay identical.
    let cleaned: Cow<'_, str> = match text.find(',') {
        Some(_) => Cow::Owned(text.replace(',', "")),
        None => Cow::Borrowed(text),
    };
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

/// First value for each recognised key in one check object. Json::get
/// returns the first entry with a matching key, so a wrong-typed first value
/// must remain the one the chain sees (its as_str/as_f64 then fails and the
/// chain falls through). Capturing references preserves that exactly.
struct CheckFields<'a> {
    exact: Option<&'a Json>,
    contains: Option<&'a Json>,
    number: Option<&'a Json>,
    tol: Option<&'a Json>,
    choice: Option<&'a Json>,
}

impl<'a> CheckFields<'a> {
    fn first(entries: &'a [(String, Json)]) -> Self {
        let mut fields = Self { exact: None, contains: None, number: None, tol: None, choice: None };
        for (key, value) in entries {
            match key.as_str() {
                "exact" if fields.exact.is_none() => fields.exact = Some(value),
                "contains" if fields.contains.is_none() => fields.contains = Some(value),
                "number" if fields.number.is_none() => fields.number = Some(value),
                "tol" if fields.tol.is_none() => fields.tol = Some(value),
                "choice" if fields.choice.is_none() => fields.choice = Some(value),
                _ => {}
            }
        }
        fields
    }
}

/// Evaluate arbitrary JSON checks against one probe answer. Used by the real
/// per-item probe path where exam checks are Json values from the frozen file.
pub fn evaluate_checks(checks: &[Json], text: &str) -> (usize, usize) {
    let mut passed = 0;
    for check in checks {
        let ok = match check {
            Json::Obj(entries) => {
                // One pass over the object replaces five separate get() scans.
                // The branch order below is the legacy priority order.
                let fields = CheckFields::first(entries);
                if let Some(expected) = fields.exact.and_then(Json::as_str) {
                    text.trim() == expected.trim()
                } else if let Some(needle) = fields.contains.and_then(Json::as_str) {
                    text.contains(needle)
                } else if let Some(expected) = fields.number.and_then(Json::as_f64) {
                    let tol = fields.tol.and_then(Json::as_f64).unwrap_or(0.0);
                    last_number(text).map(|n| (n - expected).abs() <= tol).unwrap_or(false)
                } else if let Some(expected) = fields.choice.and_then(Json::as_str) {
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

/// Fields read from one measurement-log line. Borrowed from either the raw
/// line (fast path) or the parsed Json tree (fallback), so neither branch
/// allocates.
#[derive(Default)]
pub(crate) struct LogFields<'a> {
    pub(crate) spec_digest: Option<&'a str>,
    pub(crate) passed: Option<u64>,
    pub(crate) total: Option<u64>,
    pub(crate) quality_per_sec: Option<f64>,
    pub(crate) verdict: Option<&'a str>,
    pub(crate) family: Option<&'a str>,
    /// The key was present at least once, whatever its type. Matches
    /// `Json::get("family").is_some()` in the line-tagging path.
    pub(crate) family_seen: bool,
}

#[derive(Clone, Copy)]
enum FlatValue<'a> {
    Str(&'a str),
    Int(i128),
    Float(f64),
    Other,
}

fn skip_json_ws(bytes: &[u8], at: &mut usize) {
    while matches!(bytes.get(*at), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        *at += 1;
    }
}

/// A JSON string with no escapes and no control bytes, returned borrowed.
fn flat_json_string<'a>(bytes: &'a [u8], at: &mut usize) -> Option<&'a str> {
    if bytes.get(*at) != Some(&b'"') {
        return None;
    }
    *at += 1;
    let start = *at;
    while *at < bytes.len() {
        match bytes[*at] {
            b'"' => {
                let text = std::str::from_utf8(&bytes[start..*at]).ok()?;
                *at += 1;
                return Some(text);
            }
            b'\\' | 0..=0x1f => return None,
            _ => *at += 1,
        }
    }
    None
}

/// A scalar JSON value. Arrays, objects and exponent-form numbers are refused
/// so the caller falls back to the full parser for anything non-trivial.
fn flat_json_value<'a>(bytes: &'a [u8], at: &mut usize) -> Option<FlatValue<'a>> {
    match bytes.get(*at)? {
        b'"' => Some(FlatValue::Str(flat_json_string(bytes, at)?)),
        b't' => {
            if bytes[*at..].starts_with(b"true") { *at += 4; Some(FlatValue::Other) } else { None }
        }
        b'f' => {
            if bytes[*at..].starts_with(b"false") { *at += 5; Some(FlatValue::Other) } else { None }
        }
        b'n' => {
            if bytes[*at..].starts_with(b"null") { *at += 4; Some(FlatValue::Other) } else { None }
        }
        b'-' | b'0'..=b'9' => {
            let start = *at;
            if bytes[*at] == b'-' { *at += 1; }
            let int_start = *at;
            while matches!(bytes.get(*at), Some(b'0'..=b'9')) { *at += 1; }
            if *at == int_start { return None; }
            if *at - int_start > 1 && bytes[int_start] == b'0' { return None; }
            let mut decimal = false;
            if bytes.get(*at) == Some(&b'.') {
                decimal = true;
                *at += 1;
                let frac_start = *at;
                while matches!(bytes.get(*at), Some(b'0'..=b'9')) { *at += 1; }
                if *at == frac_start { return None; }
            }
            if matches!(bytes.get(*at), Some(b'e' | b'E')) { return None; }
            let text = std::str::from_utf8(&bytes[start..*at]).ok()?;
            if decimal {
                text.parse::<f64>().ok().map(FlatValue::Float)
            } else {
                text.parse::<i128>().ok().map(FlatValue::Int)
            }
        }
        _ => None,
    }
}

/// Scan a flat object of simple scalars without building a Json tree. Returns
/// None for anything the strict grammar does not cover, in which case the
/// caller uses the untouched Json::parse path and its exact errors.
pub(crate) fn fast_log_fields(line: &str) -> Option<LogFields<'_>> {
    let bytes = line.as_bytes();
    let mut at = 0usize;
    skip_json_ws(bytes, &mut at);
    if bytes.get(at) != Some(&b'{') { return None; }
    at += 1;
    let mut fields = LogFields::default();
    // First occurrence wins, exactly like Json::get, even when that first
    // value has the wrong type; later duplicates are ignored.
    let mut seen = [false; 6];
    skip_json_ws(bytes, &mut at);
    if bytes.get(at) == Some(&b'}') {
        at += 1;
    } else {
        loop {
            skip_json_ws(bytes, &mut at);
            let key = flat_json_string(bytes, &mut at)?;
            skip_json_ws(bytes, &mut at);
            if bytes.get(at) != Some(&b':') { return None; }
            at += 1;
            skip_json_ws(bytes, &mut at);
            let value = flat_json_value(bytes, &mut at)?;
            let slot = match key {
                "spec_digest" => Some(0),
                "passed" => Some(1),
                "total" => Some(2),
                "qualityPerSec" => Some(3),
                "verdict" => Some(4),
                "family" => Some(5),
                _ => None,
            };
            if key == "family" {
                fields.family_seen = true;
            }
            if let Some(index) = slot {
                if !seen[index] {
                    seen[index] = true;
                    match (index, value) {
                        (0, FlatValue::Str(text)) => fields.spec_digest = Some(text),
                        (4, FlatValue::Str(text)) => fields.verdict = Some(text),
                        (5, FlatValue::Str(text)) => fields.family = Some(text),
                        (1 | 2, FlatValue::Int(n)) if n >= 0 && n <= u64::MAX as i128 => {
                            let n = n as u64;
                            if index == 1 { fields.passed = Some(n); } else { fields.total = Some(n); }
                        }
                        (1 | 2, FlatValue::Float(n)) if n.is_finite() && n.fract() == 0.0 && n >= 0.0 => {
                            let n = n as u64;
                            if index == 1 { fields.passed = Some(n); } else { fields.total = Some(n); }
                        }
                        (3, FlatValue::Int(n)) => fields.quality_per_sec = Some(n as f64),
                        (3, FlatValue::Float(n)) => fields.quality_per_sec = Some(n),
                        _ => {}
                    }
                }
            }
            skip_json_ws(bytes, &mut at);
            match bytes.get(at) {
                Some(b',') => { at += 1; }
                Some(b'}') => { at += 1; break; }
                _ => return None,
            }
        }
    }
    skip_json_ws(bytes, &mut at);
    if at == bytes.len() { Some(fields) } else { None }
}

pub(crate) fn log_fields_from_json(root: &Json) -> LogFields<'_> {
    LogFields {
        spec_digest: root.get("spec_digest").and_then(Json::as_str),
        passed: root.get("passed").and_then(Json::as_u64),
        total: root.get("total").and_then(Json::as_u64),
        quality_per_sec: root.get("qualityPerSec").and_then(Json::as_f64),
        verdict: root.get("verdict").and_then(Json::as_str),
        family: root.get("family").and_then(Json::as_str),
        family_seen: root.get("family").is_some(),
    }
}

/// Turn measurement-log lines into a citable claim table. Pure; the shell owns
/// the file at both ends.
pub fn article_claims(log_text: &str) -> Result<String, String> {
    let mut rows = Vec::new();
    for (index, line) in log_text.lines().map(str::trim).enumerate().filter(|(_, l)| !l.is_empty()) {
        let parsed;
        let fields = match fast_log_fields(line) {
            Some(fields) => fields,
            None => {
                parsed = Json::parse(line)?;
                log_fields_from_json(&parsed)
            }
        };
        // ADR-193: a line without a spec digest cannot be cited as evidence,
        // so it is not a claim row. Emitting it as digest "unknown" made the
        // generated table fail verify_claims by construction whenever the log
        // carried any digest-less line (bench and control rows predate the
        // digest field).
        let Some(digest) = fields.spec_digest else { continue };
        let digest = digest;
        let passed = fields.passed.unwrap_or(0);
        let total = fields.total.unwrap_or(0);
        let qps = fields.quality_per_sec.unwrap_or(0.0);
        let verdict = fields.verdict.unwrap_or("unknown");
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
    if let Some(fields) = fast_log_fields(line.trim()) {
        if fields.family_seen {
            return Ok(line.trim().to_string());
        }
    } else {
        // Anything outside the strict flat-object grammar still goes through
        // the full parser, so a non-object or malformed line keeps its exact
        // refusal and an escaped/nested line keeps its exact normalisation.
        let root = Json::parse(line)?;
        if !matches!(root, Json::Obj(_)) {
            return Err("Why: a measurement line must be a JSON object.".into());
        }
        if root.get("family").is_some() {
            return Ok(line.trim().to_string());
        }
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
        let parsed;
        let fields = match fast_log_fields(line) {
            Some(fields) => fields,
            None => {
                parsed = Json::parse(line)?;
                log_fields_from_json(&parsed)
            }
        };
        let family = fields.family
            .ok_or_else(|| "Why: a measurement line has no 'family' tag. Fix: tag every arm with its item family.".to_string())?;
        let entry = by_family.entry(family.to_string()).or_insert((0, 0));
        match fields.verdict.unwrap_or("") {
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
    // One slot per physical log line, so a 1-based citation is an O(1) lookup
    // instead of a linear scan over every logged digest. Blank and digest-less
    // lines keep a None slot; every non-blank line is still parsed in order, so
    // malformed JSON keeps failing at the same point with the same error.
    let mut line_digests: Vec<Option<String>> = Vec::new();
    for (index, line) in log_text.lines().enumerate() {
        if line_digests.len() <= index {
            line_digests.resize(index + 1, None);
        }
        if line.trim().is_empty() { continue; }
        let parsed;
        let fields = match fast_log_fields(line) {
            Some(fields) => fields,
            None => {
                parsed = Json::parse(line)?;
                log_fields_from_json(&parsed)
            }
        };
        if let Some(digest) = fields.spec_digest {
            line_digests[index] = Some(digest.to_string());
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
        let cited = line_no.checked_sub(1)
            .and_then(|i| line_digests.get(i))
            .and_then(|d| d.as_deref());
        if cited != Some(digest.as_str()) {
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

#[cfg(test)]
mod tests {
    use super::*;

    // Literal copies of the pre-wave-17 helpers (before the borrowed clean and
    // the single-pass key scan). Written before the optimisation and kept as a
    // permanent parity oracle: any outcome change fails these tests.
    fn legacy_last_number(text: &str) -> Option<f64> {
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

    fn legacy_evaluate_checks(checks: &[Json], text: &str) -> (usize, usize) {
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
                        legacy_last_number(text).map(|n| (n - expected).abs() <= tol).unwrap_or(false)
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

    fn texts() -> Vec<&'static str> {
        vec![
            "", " ", "  \t\n ", "yes", " YES ", " yes ", "yes\n", "answer yes", "yes answer",
            "42", " 42 ", "the answer is 42", "value 42.0 here", "1,234.50",
            "a total of 1,234.50", " 1,234.50 ", "1,000,000.25", "-1,234.50", "--5",
            "1.2.3", "1.", ".5", "-", ".", "1..2", "12abc34", "abc", "none",
            "3.14 and 2.72", "final 7", "é", "🙂", "a\u{00A0}b\u{2003}c",
            "answer\u{00A0}blue", "blue", "blue\u{2003}", "٣", "12,34,56", "0", "-0.0",
            "NaN", "inf", "abc-5", "(42)", "42,", ",42", "1, 2, 3", "yes 42 blue",
        ]
    }

    fn check_arrays() -> Vec<Vec<Json>> {
        let sources = [
            // single-key direct forms
            r#"{"exact":"yes"}"#, r#"{"exact":" YES "}"#, r#"{"exact":""}"#,
            r#"{"exact":"é"}"#, r#"{"exact":"🙂"}"#,
            r#"{"contains":"42"}"#, r#"{"contains":""}"#, r#"{"contains":"é"}"#,
            r#"{"contains":"🙂"}"#,
            // numeric forms
            r#"{"number":42}"#, r#"{"number":42.0,"tol":0.5}"#,
            r#"{"number":1234.5,"tol":0.001}"#, r#"{"number":-1.5,"tol":0}"#,
            r#"{"number":7,"tol":0}"#, r#"{"number":"42"}"#,
            r#"{"number":42,"tol":"bad"}"#, r#"{"number":42,"tol":null}"#,
            r#"{"number":42,"tol":-1}"#, r#"{"number":null}"#, r#"{"tol":0.5}"#,
            // choice forms
            r#"{"choice":"blue"}"#, r#"{"choice":"yes"}"#, r#"{"choice":"42"}"#,
            r#"{"choice":""}"#, r#"{"choice":"é"}"#,
            // indirect type/value forms: harness has no type dispatch, all false
            r#"{"type":"exact","value":"yes"}"#,
            r#"{"type":"number","value":42,"tol":0.5}"#,
            r#"{"type":"choice","value":"blue"}"#,
            // missing / unsupported / non-object
            r#"{"unknown":"x"}"#, r#"{}"#, r#"null"#, r#""yes""#, r#"42"#, r#"[1,2]"#, r#"true"#,
            // multiple keys present: exact > contains > number > choice
            r#"{"exact":"yes","contains":"42","number":42,"choice":"blue"}"#,
            r#"{"contains":"42","number":42,"choice":"blue"}"#,
            r#"{"number":42,"tol":0.5,"choice":"blue"}"#,
            r#"{"choice":"blue","number":42}"#,
            r#"{"tol":0.5,"choice":"blue","contains":"42"}"#,
            // duplicate keys: first wins, including a wrong-typed first value
            r#"{"exact":1,"exact":"yes"}"#, r#"{"exact":"yes","exact":"no"}"#,
            r#"{"contains":7,"contains":"42"}"#, r#"{"number":"7","number":42}"#,
            r#"{"choice":"blue","choice":"red"}"#,
        ];
        let mut arrays: Vec<Vec<Json>> = sources.iter().map(|s| vec![Json::parse(s).unwrap()]).collect();
        arrays.push(vec![Json::Obj(vec![(
            "contains".into(), Json::Str("a\u{00A0}b".into()),
        )])]);
        // One array with every check kind at once, to pin accumulation order.
        let mut mixed = Vec::new();
        for source in sources {
            mixed.push(Json::parse(source).unwrap());
        }
        arrays.push(mixed);
        arrays
    }

    #[test]
    fn last_number_matches_allocating_oracle_over_broad_corpus() {
        for text in texts() {
            assert_eq!(last_number(text), legacy_last_number(text), "last_number {text:?}");
        }
    }

    #[test]
    fn evaluate_checks_matches_get_chain_oracle_over_broad_corpus() {
        let arrays = check_arrays();
        for checks in &arrays {
            for text in texts() {
                assert_eq!(
                    evaluate_checks(checks, text),
                    legacy_evaluate_checks(checks, text),
                    "checks={} text={text:?}",
                    checks.iter().map(|c| c.to_text()).collect::<Vec<_>>().join(",")
                );
            }
        }
    }

    #[test]
    fn pinned_outcomes_independent_of_oracle() {
        assert_eq!(last_number("value -1,234.50 and 7"), Some(7.0));
        assert_eq!(last_number("a total of 1,234.50"), Some(1234.5));
        assert_eq!(last_number("1.2.3"), None); // harness scanner differs from grading.rs
        assert_eq!(last_number("--5"), None);
        assert_eq!(last_number("abc-5"), Some(-5.0));
        assert_eq!(last_number("12abc34"), Some(34.0));
        assert_eq!(last_number("٣"), None);
        assert_eq!(last_number(""), None);

        let checks: Vec<Json> = [
            r#"{"exact":"yes"}"#, r#"{"contains":"42"}"#,
            r#"{"number":42,"tol":0.5}"#, r#"{"choice":"blue"}"#,
            r#"{"type":"exact","value":"yes"}"#, r#"{}"#,
        ].iter().map(|s| Json::parse(s).unwrap()).collect();
        assert_eq!(evaluate_checks(&checks, "the answer is 42"), (2, 6));
        assert_eq!(evaluate_checks(&checks, " yes "), (1, 6));

        let priority: Vec<Json> = [
            r#"{"exact":"yes","contains":"42","number":42,"choice":"blue"}"#,
            r#"{"contains":"42","number":42,"choice":"blue"}"#,
            r#"{"number":42,"tol":0.5,"choice":"blue"}"#,
            r#"{"choice":"blue"}"#,
        ].iter().map(|s| Json::parse(s).unwrap()).collect();
        assert_eq!(evaluate_checks(&priority, "yes 42 blue"), (3, 4));

        let dupes: Vec<Json> = [
            r#"{"exact":1,"exact":"yes"}"#, r#"{"exact":"yes","exact":"no"}"#,
        ].iter().map(|s| Json::parse(s).unwrap()).collect();
        assert_eq!(evaluate_checks(&dupes, " yes "), (1, 2));

        let commas: Vec<Json> = [
            r#"{"number":1234.5,"tol":0.001}"#, r#"{"number":1234}"#,
            r#"{"number":1234.5,"tol":0}"#,
        ].iter().map(|s| Json::parse(s).unwrap()).collect();
        assert_eq!(evaluate_checks(&commas, "a total of 1,234.50"), (2, 3));

        let unicode: Vec<Json> = [r#"{"choice":"blue"}"#]
            .iter().map(|s| Json::parse(s).unwrap()).collect();
        assert_eq!(evaluate_checks(&unicode, "answer\u{00A0}blue"), (1, 1));
        assert_eq!(evaluate_checks(&unicode, "blue\u{2003}"), (1, 1));
    }

    // Literal copy of the pre-wave-27 verify_claims (linear Vec scan). Kept as
    // a permanent parity oracle: any membership or outcome change fails the
    // crafted corpus below.
    fn legacy_verify_claims(markdown: &str, log_text: &str, adr_text: &str) -> Result<ClaimAudit, String> {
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
                let rest = &evidence[at + 4..];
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

    fn claim_row(digest: &str, evidence: &str) -> String {
        format!("| {digest} | 1/1 | 1.000 | Adopt | {evidence} |")
    }

    fn md_table(rows: &[String]) -> String {
        format!(
            "# Anvil measurement claims\n\n| Spec digest | Passed | qualityPerSec | Verdict | Evidence |\n|---|---|---|---|---|\n{}\n",
            rows.join("\n")
        )
    }

    fn log_line(digest: &str) -> String {
        format!("{{\"spec_digest\":\"{digest}\",\"passed\":1,\"total\":1,\"qualityPerSec\":1.0,\"verdict\":\"Adopt\"}}")
    }

    #[test]
    fn verify_claims_matches_linear_scan_oracle_over_crafted_corpus() {
        const ADR: &str = "### ADR-004: claims cite measurements\n### ADR-007: other\n";
        let l1 = log_line("d1");
        let l2 = log_line("d2");
        let lu = log_line("é");
        let le = log_line("");
        let cases: Vec<(&str, String, String)> = vec![
            ("happy path", md_table(&[claim_row("d1", "line 1 (ADR-004)")]), l1.clone()),
            ("duplicate digest both lines", md_table(&[
                claim_row("d1", "line 1 (ADR-004)"), claim_row("d1", "line 2 (ADR-004)"),
            ]), format!("{l1}\n{l1}")),
            ("duplicate digest second line", md_table(&[claim_row("d1", "line 2 (ADR-004)")]), format!("{l1}\n{l1}")),
            ("two digests reversed claim order", md_table(&[
                claim_row("d2", "line 2 (ADR-004)"), claim_row("d1", "line 1 (ADR-004)"),
            ]), format!("{l1}\n{l2}")),
            ("digest on wrong line", md_table(&[claim_row("d2", "line 1 (ADR-004)")]), format!("{l1}\n{l2}")),
            ("third duplicate line", md_table(&[claim_row("d1", "line 3 (ADR-004)")]), format!("{l1}\n{l2}\n{l1}")),
            ("missing spec_digest field", md_table(&[claim_row("d1", "line 1 (ADR-004)")]), format!("{{\"passed\":1}}\n{l1}")),
            ("wrong-typed spec_digest", md_table(&[claim_row("42", "line 1 (ADR-004)")]), format!("{{\"spec_digest\":42}}\n{l1}")),
            ("duplicate json key wrong first", md_table(&[claim_row("d1", "line 1 (ADR-004)")]), "{\"spec_digest\":42,\"spec_digest\":\"d1\"}".to_string()),
            ("wrong line number", md_table(&[claim_row("d1", "line 2 (ADR-004)")]), l1.clone()),
            ("line zero", md_table(&[claim_row("d1", "line 0 (ADR-004)")]), l1.clone()),
            ("line digits with trailing junk", md_table(&[claim_row("d1", "line 1x (ADR-004)")]), l1.clone()),
            ("malformed evidence no line keyword", md_table(&[claim_row("d1", "no line here (ADR-004)")]), l1.clone()),
            ("malformed evidence non digit", md_table(&[claim_row("d1", "line x (ADR-004)")]), l1.clone()),
            ("malformed evidence empty digits", md_table(&[claim_row("d1", "line  (ADR-004)")]), l1.clone()),
            ("malformed evidence line at end", md_table(&[claim_row("d1", "line ")]), l1.clone()),
            ("no adr citation", md_table(&[claim_row("d1", "line 1")]), l1.clone()),
            ("empty adr digits", md_table(&[claim_row("d1", "line 1 (ADR-)")]), l1.clone()),
            ("absent adr", md_table(&[claim_row("d1", "line 1 (ADR-999)")]), l1.clone()),
            ("adr only in digest cell", md_table(&[claim_row("ADR-004", "line 1")]), log_line("ADR-004")),
            ("adr before line", md_table(&[claim_row("d1", "(ADR-004) line 1")]), l1.clone()),
            ("first line occurrence wins", md_table(&[claim_row("d1", "line 1 then line 2 (ADR-004)")]), format!("{l1}\n{l2}")),
            ("empty table", md_table(&[]), l1.clone()),
            ("no table at all", "# title\n\nplain text\n".to_string(), l1.clone()),
            ("short rows", "# title\n\n| a | b |\n".to_string(), l1.clone()),
            ("blank log lines shift numbering", md_table(&[
                claim_row("d1", "line 2 (ADR-004)"), claim_row("d2", "line 4 (ADR-004)"),
            ]), format!("\n{l1}\n\n{l2}\n")),
            ("claim on blank log line", md_table(&[claim_row("d1", "line 3 (ADR-004)")]), format!("\n{l1}\n\n{l2}\n")),
            ("leading blank line", md_table(&[claim_row("d1", "line 2 (ADR-004)")]), format!("\n{l1}")),
            ("leading blank line wrong cite", md_table(&[claim_row("d1", "line 1 (ADR-004)")]), format!("\n{l1}")),
            ("whitespace-only log line", md_table(&[claim_row("d1", "line 1 (ADR-004)")]), format!("   \n{l1}")),
            ("unicode digest", md_table(&[claim_row("é", "line 1 (ADR-004)")]), lu.clone()),
            ("unicode digest mismatch", md_table(&[claim_row("e", "line 1 (ADR-004)")]), lu.clone()),
            ("emoji digest", md_table(&[claim_row("🙂", "line 1 (ADR-004)")]), log_line("🙂")),
            ("empty digest", md_table(&[claim_row("", "line 1 (ADR-004)")]), le),
            ("padded digest mismatch", md_table(&[claim_row("d", "line 1 (ADR-004)")]), log_line(" d ")),
            ("duplicate claim rows", md_table(&[
                claim_row("d1", "line 1 (ADR-004)"), claim_row("d1", "line 1 (ADR-004)"),
            ]), l1.clone()),
            ("malformed json line", md_table(&[claim_row("d1", "line 1 (ADR-004)")]), "{not json".to_string()),
            ("malformed json after valid line", md_table(&[claim_row("d1", "line 1 (ADR-004)")]), format!("{l1}\n{{bad")),
            ("crlf log lines", md_table(&[
                claim_row("d1", "line 1 (ADR-004)"), claim_row("d2", "line 2 (ADR-004)"),
            ]), format!("{l1}\r\n{l2}\r\n")),
            ("later bad claim after good claim", md_table(&[
                claim_row("d1", "line 1 (ADR-004)"), claim_row("d2", "line 1 (ADR-004)"),
            ]), format!("{l1}\n{l2}")),
        ];
        for (name, md, log) in &cases {
            assert_eq!(
                verify_claims(md, log, ADR),
                legacy_verify_claims(md, log, ADR),
                "parity case: {name}"
            );
        }
    }


    // Literal copies of the pre-wave-31 article_claims/confirm_wall bodies.
    // The fast flat-object scanner must match these exactly on every line the
    // strict grammar accepts and fall back on every other line.
    fn legacy_article_claims(log_text: &str) -> Result<String, String> {
        let mut rows = Vec::new();
        for (index, line) in log_text.lines().map(str::trim).enumerate().filter(|(_, l)| !l.is_empty()) {
            let root = Json::parse(line)?;
            // ADR-193: keep in lockstep with article_claims — a line without a
            // spec digest is not a claim row.
            let Some(digest) = root.get("spec_digest").and_then(|v| v.as_str()) else { continue };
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

    fn legacy_confirm_wall(log_text: &str, min_families: usize) -> Result<WallAudit, String> {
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


    // Literal copy of the pre-wave-33 log_line_with_family body. The fast path
    // must return the same text or the same error for every case.
    fn legacy_log_line_with_family(line: &str, family: &str) -> Result<String, String> {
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

    #[test]
    fn fast_line_tagging_matches_the_parser_over_crafted_lines() {
        let lines = [
            r#"{"spec_digest":"d","passed":1}"#,
            r#"{"spec_digest":"d","family":"old","passed":1}"#,
            r#"{"family":42,"passed":1}"#,
            r#"{"family":7,"family":"old"}"#,
            r#"{"spec_digest":"esc\ape","passed":1}"#,
            r#"{"spec_digest":"d","nested":{"a":1}}"#,
            r#"{"spec_digest":"d","arr":[1,2]}"#,
            r#"{"spec_digest":"d","passed":1,}"#,
            r#"not json"#,
            r#"[]"#,
            r#""text""#,
            r#"  { "spec_digest" : "d" , "passed" : 1 }  "#,
            r#"{"spec_digest":"unicode-Ǹ","passed":0}"#,
        ];
        for line in lines {
            assert_eq!(
                log_line_with_family(line, "new"),
                legacy_log_line_with_family(line, "new"),
                "tagging line: {line}"
            );
        }
        for family in ["plain", "with space", "quote\"here", "back\\slash", "Ǹ"] {
            let line = r#"{"spec_digest":"d","passed":1}"#;
            assert_eq!(
                log_line_with_family(line, family),
                legacy_log_line_with_family(line, family),
                "tagging family: {family}"
            );
        }
    }

    #[test]
    fn fast_log_scan_matches_json_parser_over_crafted_lines() {
        let lines = [
            r#"{"spec_digest":"d1","passed":1,"total":2,"qualityPerSec":3.5,"verdict":"Adopt","family":"reasoning"}"#,
            r#"{"family":"coding","verdict":"Reject"}"#,
            r#"{"family":42,"verdict":"Adopt"}"#,
            r#"{"family":"x","family":"y","verdict":"Adopt"}"#,
            r#"{"family":"x","family":7,"verdict":"Adopt"}"#,
            r#"{"spec_digest":"esc\ape","passed":1}"#,
            r#"{"spec_digest":"d","qualityPerSec":1e3}"#,
            r#"{"spec_digest":"d","passed":-1}"#,
            r#"{"spec_digest":"d","passed":1.0,"total":2.0}"#,
            r#"{"spec_digest":"d","passed":1.5}"#,
            r#"{"spec_digest":"d","nested":{"a":1}}"#,
            r#"{"spec_digest":"d","arr":[1,2]}"#,
            r#"{"spec_digest":"d"} trailing"#,
            r#"not json"#,
            r#"{"spec_digest":"unicode-Ǹ","passed":0,"total":0,"qualityPerSec":0.0,"verdict":"Tradeoff","family":"x y"}"#,
            r#"  { "spec_digest" : " spaces " , "passed" : 2 }  "#,
            r#"{"spec_digest":"big","passed":9007199254740993}"#,
            r#"{"spec_digest":"neg","passed":-0}"#,
            r#"{"spec_digest":"nullv","passed":null,"total":true}"#,
            r#"{"spec_digest":"bool","passed":false}"#,
            r#"{"spec_digest":"empty"}"#,
            r#"{}"#,
            r#"[]"#,
            r#""text""#,
            r#"{"spec_digest":"trailing","passed":1,}"#,
            r#"{"spec_digest":"leadzero","passed":01}"#,
            r#"{"spec_digest":"dot","passed":.5}"#,
            r#"{"spec_digest":"exp","passed":1E2}"#,
            r#"{"spec_digest":"missingcolon" "passed":1}"#,
            r#"{"spec_digest":"missingcomma" "passed":1}"#,
        ];
        for line in lines {
            assert_eq!(
                article_claims(line),
                legacy_article_claims(line),
                "article_claims line: {line}"
            );
            assert_eq!(
                confirm_wall(line, 2),
                legacy_confirm_wall(line, 2),
                "confirm_wall line: {line}"
            );
        }
        let joined = lines.join("\n");
        assert_eq!(article_claims(&joined), legacy_article_claims(&joined));
        assert_eq!(confirm_wall(&joined, 2), legacy_confirm_wall(&joined, 2));
        assert_eq!(article_claims(""), legacy_article_claims(""));
        assert_eq!(confirm_wall("", 2), legacy_confirm_wall("", 2));
    }

    #[test]
    fn article_claims_skips_digestless_lines() {
        // ADR-193: a line without a spec digest is not a claim row; the table
        // must cite only digested lines so verify_claims can prove them.
        let log = format!("{}\n{}\n{}\n",
            log_line("d1"), r#"{"kind":"bench","passed":1,"total":2}"#, log_line("d2"));
        let md = article_claims(&log).unwrap();
        assert!(md.contains("| d1 |"), "digested lines stay claims");
        assert!(md.contains("| d2 |"), "digested lines stay claims");
        assert!(!md.contains("unknown"), "digest-less lines are not claims: {md}");
        // A log with no digested line has no claims at all.
        assert!(article_claims(r#"{"kind":"bench","passed":1}"#).is_err());
    }

    #[test]
    fn verify_claims_pinned_line_index_outcomes() {
        let log = format!("\n{}\n\n{}\n", log_line("d1"), log_line("é"));
        let ok = verify_claims(
            &md_table(&[claim_row("d1", "line 2 (ADR-004)"), claim_row("é", "line 4 (ADR-004)")]),
            &log,
            "### ADR-004\n",
        ).unwrap();
        assert_eq!(ok, ClaimAudit { rows: 2, digests: vec!["d1".into(), "é".into()] });
        let err = verify_claims(
            &md_table(&[claim_row("d1", "line 3 (ADR-004)")]),
            &log,
            "### ADR-004\n",
        ).unwrap_err();
        assert_eq!(err, "Why: claim digest d1 is missing from runs/measurements.jsonl line 3. Fix: regrade and cite a measured line.");
    }
}
