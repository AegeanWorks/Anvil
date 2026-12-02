//! Versioned baseline-arm cache validation. Pure: no files, clocks or processes.

use crate::bench::FrozenExam;
use crate::json::{quote, Json};

const FORMAT: &str = "anvil.baseline";
const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug)]
pub struct Fingerprint {
    first: u64,
    second: u64,
}

impl Fingerprint {
    pub fn new() -> Self {
        Self { first: 0xcbf29ce484222325, second: 0x84222325cbf29ce4 }
    }

    pub fn update(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.first ^= *byte as u64;
            self.first = self.first.wrapping_mul(0x100000001b3);
            self.second ^= *byte as u64;
            self.second = self.second.wrapping_mul(0x100000001b3);
        }
    }

    pub fn finish(&self) -> String {
        format!("{:016x}{:016x}", self.first, self.second)
    }
}

impl Default for Fingerprint {
    fn default() -> Self { Self::new() }
}

/// Canonical 128-bit FNV-1a fingerprint over byte segments, byte-identical to
/// hashing their concatenation. Lets a writer fingerprint a patched file from
/// the source and patch bytes already in memory without materialising a second
/// full copy of the model.
pub fn fingerprint_segments(segments: &[&[u8]]) -> String {
    let mut fingerprint = Fingerprint::new();
    for segment in segments {
        fingerprint.update(segment);
    }
    fingerprint.finish()
}

/// Fingerprint of a single byte slice, via the shared segment implementation.
pub fn fingerprint_bytes(bytes: &[u8]) -> String {
    fingerprint_segments(&[bytes])
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BaselineContext {
    pub model_fingerprint: String,
    pub probe_identity: String,
    pub model_id: String,
    /// Inference backend the cache was recorded on ("cpu", "vulkan",
    /// "unknown"). Ports alone used to separate backends; this makes the
    /// identity explicit even when ANVIL_PORT_* is overridden.
    pub backend: String,
    pub max_tokens: u32,
    pub timeout_ms: u64,
    pub jobs: usize,
    pub grader: Option<String>,
    pub batch_grading: bool,
    pub persistent_grading: bool,
    pub overlap_grading: bool,
    pub rust_grading: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BaselineExam {
    pub name: String,
    pub hash: u64,
    pub ids: Vec<String>,
    pub categories: Vec<String>,
}

impl BaselineExam {
    pub fn from_exams(exams: &[FrozenExam]) -> Vec<Self> {
        exams.iter().map(|exam| Self {
            name: exam.name.clone(),
            hash: exam.hash(),
            ids: exam.items.iter().map(|item| item.id.clone()).collect(),
            categories: exam.items.iter().map(|item| item.category.clone()).collect(),
        }).collect()
    }
}

#[derive(Clone, Debug)]
pub struct BaselineCache {
    pub context: BaselineContext,
    pub exams: Vec<BaselineExam>,
    pub outcomes: Vec<Json>,
    pub failed_probes: usize,
    integrity: String,
}

impl BaselineCache {
    pub fn new(
        context: BaselineContext,
        exams: Vec<BaselineExam>,
        outcomes: Vec<Json>,
        failed_probes: usize,
    ) -> Self {
        let payload = payload_json(&context, &exams, &outcomes, failed_probes);
        let integrity = fingerprint_json(&payload);
        Self { context, exams, outcomes, failed_probes, integrity }
    }

    /// Build a cache and its exact file text in one pass. `new` plus
    /// `to_json().to_text()` clones and serializes the outcomes twice; this
    /// serializes the payload once, fingerprints those bytes, and appends the
    /// integrity field to the same string. The result is byte-identical to
    /// `format!("{}", cache.to_json().to_text())`.
    pub fn new_text(
        context: BaselineContext,
        exams: Vec<BaselineExam>,
        outcomes: Vec<Json>,
        failed_probes: usize,
    ) -> (Self, String) {
        let payload = payload_json(&context, &exams, &outcomes, failed_probes);
        let mut text = payload.to_text();
        let integrity = fingerprint_bytes(text.as_bytes());
        // payload.to_text() always ends in '}', and to_json appends integrity
        // last, so replacing the closing brace reproduces that object exactly.
        text.pop();
        text.push_str(",\"integrity\":\"");
        text.push_str(&integrity);
        text.push_str("\"}");
        (
            Self { context, exams, outcomes, failed_probes, integrity },
            text,
        )
    }

    pub fn to_json(&self) -> Json {
        let payload = payload_json(&self.context, &self.exams, &self.outcomes, self.failed_probes);
        let Json::Obj(mut entries) = payload else { unreachable!() };
        entries.push(("integrity".into(), Json::Str(self.integrity.clone())));
        Json::Obj(entries)
    }

    /// Compatibility wrapper for callers that only hold a borrow. Real cache
    /// loads use from_json_owned, which moves the parsed value instead.
    pub fn from_json(root: &Json) -> Result<Self, String> {
        Self::from_json_owned(root.clone())
    }

    /// Build a cache from an already-parsed Json, moving the outcomes vector
    /// and every context/exam String out of root instead of copying them.
    /// Validation order, error strings, fingerprint and identity bytes match
    /// the borrowed implementation exactly.
    pub fn from_json_owned(root: Json) -> Result<Self, String> {
        // Validation still reads through the same immutable borrow, so format,
        // schema, integrity precedence and the fingerprint are unchanged.
        if root.get("format").and_then(Json::as_str) != Some(FORMAT) {
            return Err("Why: baseline cache format is invalid. Fix: use an anvil.baseline file.".into());
        }
        if root.get("schema_version").and_then(Json::as_u64) != Some(SCHEMA_VERSION as u64) {
            return Err("Why: baseline cache schema is unsupported. Fix: regenerate the cache.".into());
        }
        let integrity_ref = root.get("integrity").and_then(Json::as_str)
            .ok_or_else(|| "Why: baseline cache has no integrity fingerprint. Fix: regenerate the cache.".to_string())?;
        let root_entries = match &root {
            Json::Obj(entries) => entries,
            _ => return Err("Why: baseline cache root must be an object.".into()),
        };
        if fingerprint_root(root_entries) != integrity_ref {
            return Err("Why: baseline cache integrity check failed. Fix: regenerate the cache.".into());
        }
        // One pass per object: the first occurrence of a key wins even when its
        // type is wrong, exactly like Json::get followed by the old accessors.
        let [integrity_value, context_value, exams_value, outcomes_value, failed_value] =
            object_fields(root, ["integrity", "context", "exams", "outcomes", "failed_probes"]);
        let integrity = take_str(integrity_value)
            .ok_or_else(|| "Why: baseline cache has no integrity fingerprint. Fix: regenerate the cache.".to_string())?;

        let context_value = context_value.ok_or_else(|| "Why: baseline cache has no context. Fix: regenerate the cache.".to_string())?;
        let [model_fp, probe, model_id, backend, max_tokens, timeout_ms, jobs, grader, batch, persistent, overlap, rust] =
            object_fields(context_value, [
                "model_fingerprint", "probe_identity", "model_id", "backend", "max_tokens", "timeout_ms",
                "jobs", "grader", "batch_grading", "persistent_grading", "overlap_grading", "rust_grading",
            ]);
        let context = BaselineContext {
            model_fingerprint: take_str(model_fp)
                .ok_or_else(|| string_field_error("model_fingerprint"))?,
            probe_identity: take_str(probe)
                .ok_or_else(|| string_field_error("probe_identity"))?,
            model_id: take_str(model_id)
                .ok_or_else(|| string_field_error("model_id"))?,
            backend: take_str(backend).unwrap_or_else(|| "unknown".into()),
            max_tokens: take_u64(max_tokens)
                .ok_or_else(|| uint_field_error("max_tokens"))? as u32,
            timeout_ms: take_u64(timeout_ms)
                .ok_or_else(|| uint_field_error("timeout_ms"))?,
            jobs: take_u64(jobs)
                .ok_or_else(|| uint_field_error("jobs"))? as usize,
            grader: take_str(grader),
            batch_grading: take_bool(batch)
                .ok_or_else(|| "Why: baseline context has no boolean batch_grading.".to_string())?,
            persistent_grading: if persistent.is_none() { false } else {
                take_bool(persistent).ok_or_else(|| {
                    "Why: baseline persistent_grading must be boolean. Fix: regenerate the cache.".to_string()
                })?
            },
            overlap_grading: if overlap.is_none() { false } else {
                take_bool(overlap).ok_or_else(|| {
                    "Why: baseline overlap_grading must be boolean. Fix: regenerate the cache.".to_string()
                })?
            },
            rust_grading: take_bool(rust).unwrap_or(false),
        };

        let exam_values = take_arr(exams_value)
            .ok_or_else(|| "Why: baseline cache has no exams array.".to_string())?;
        let mut exams = Vec::with_capacity(exam_values.len());
        for exam_value in exam_values {
            let [name, hash, ids_value, categories_value] =
                object_fields(exam_value, ["name", "hash", "ids", "categories"]);
            let ids = take_string_array(
                ids_value, "Why: baseline exam has no ids array.", "Why: baseline exam id is not a string."
            )?;
            let categories = take_string_array(
                categories_value, "Why: baseline exam has no categories array.",
                "Why: baseline exam category is not a string."
            )?;
            exams.push(BaselineExam {
                name: take_str(name).ok_or_else(|| string_field_error("name"))?,
                hash: take_u64(hash).ok_or_else(|| uint_field_error("hash"))?,
                ids,
                categories,
            });
        }

        let outcomes = take_arr(outcomes_value)
            .ok_or_else(|| "Why: baseline cache has no outcomes array.".to_string())?;
        let failed_probes = take_u64(failed_value)
            .ok_or_else(|| uint_field_error("failed_probes"))? as usize;
        Ok(Self { context, exams, outcomes, failed_probes, integrity })
    }

    pub fn validate(&self, context: &BaselineContext, exams: &[BaselineExam]) -> Result<(), String> {
        if &self.context != context {
            return Err("Why: baseline cache context does not match model, probe, grader, timeout or jobs. Fix: regenerate the cache or pass matching options.".into());
        }
        if &self.exams != exams {
            return Err("Why: baseline cache exam identity does not match. Fix: use the same exam files and order.".into());
        }
        if self.failed_probes != 0 {
            return Err("Why: baseline cache contains failed probes. Fix: regenerate from a clean run.".into());
        }
        // Count first, then walk the same zip order without materialising one
        // tuple per item (1,244 entries on the real cache). The truncation of
        // unequal id/category vectors and the error wording are unchanged.
        let expected_len: usize = exams.iter()
            .map(|exam| exam.ids.len().min(exam.categories.len()))
            .sum();
        if self.outcomes.len() != expected_len {
            return Err(format!(
                "Why: baseline cache has {} outcomes for {} exam items. Fix: regenerate the cache.",
                self.outcomes.len(), expected_len
            ));
        }
        let mut index = 0usize;
        for exam in exams {
            for (id, category) in exam.ids.iter().zip(&exam.categories) {
                let outcome = &self.outcomes[index];
                if outcome.get("id").and_then(Json::as_str) != Some(id.as_str())
                    || outcome.get("category").and_then(Json::as_str) != Some(category.as_str())
                    || outcome.get("passed").and_then(Json::as_bool).is_none()
                {
                    return Err(format!(
                        "Why: baseline cache outcome {index} does not match exam item {id}. Fix: regenerate the cache."
                    ));
                }
                index += 1;
            }
        }
        Ok(())
    }
}

fn payload_json(
    context: &BaselineContext,
    exams: &[BaselineExam],
    outcomes: &[Json],
    failed_probes: usize,
) -> Json {
    Json::Obj(vec![
        ("format".into(), Json::Str(FORMAT.into())),
        ("schema_version".into(), Json::Int(SCHEMA_VERSION as i128)),
        ("context".into(), Json::Obj(vec![
            ("model_fingerprint".into(), Json::Str(context.model_fingerprint.clone())),
            ("probe_identity".into(), Json::Str(context.probe_identity.clone())),
            ("model_id".into(), Json::Str(context.model_id.clone())),
            ("backend".into(), Json::Str(context.backend.clone())),
            ("max_tokens".into(), Json::Int(context.max_tokens as i128)),
            ("timeout_ms".into(), Json::Int(context.timeout_ms as i128)),
            ("jobs".into(), Json::Int(context.jobs as i128)),
            ("grader".into(), context.grader.as_ref().map(|value| Json::Str(value.clone())).unwrap_or(Json::Null)),
            ("batch_grading".into(), Json::Bool(context.batch_grading)),
            ("persistent_grading".into(), Json::Bool(context.persistent_grading)),
            ("overlap_grading".into(), Json::Bool(context.overlap_grading)),
            ("rust_grading".into(), Json::Bool(context.rust_grading)),
        ])),
        ("exams".into(), Json::Arr(exams.iter().map(|exam| Json::Obj(vec![
            ("name".into(), Json::Str(exam.name.clone())),
            ("hash".into(), Json::Int(exam.hash as i128)),
            ("ids".into(), Json::Arr(exam.ids.iter().cloned().map(Json::Str).collect())),
            ("categories".into(), Json::Arr(exam.categories.iter().cloned().map(Json::Str).collect())),
        ])).collect())),
        ("outcomes".into(), Json::Arr(outcomes.to_vec())),
        ("failed_probes".into(), Json::Int(failed_probes as i128)),
    ])
}

fn fingerprint_json(value: &Json) -> String {
    let mut fingerprint = Fingerprint::new();
    fingerprint.update(value.to_text().as_bytes());
    fingerprint.finish()
}

fn fingerprint_root(entries: &[(String, Json)]) -> String {
    let mut fingerprint = Fingerprint::new();
    fingerprint.update(b"{");
    let mut first = true;
    for (key, value) in entries {
        if key == "integrity" { continue; }
        if !first { fingerprint.update(b","); }
        first = false;
        fingerprint.update(quote(key).as_bytes());
        fingerprint.update(b":");
        fingerprint.update(value.to_text().as_bytes());
    }
    fingerprint.update(b"}");
    fingerprint.finish()
}

#[cfg(test)]
fn required_string(value: &Json, key: &str) -> Result<String, String> {
    value.get(key).and_then(Json::as_str).map(str::to_string)
        .ok_or_else(|| format!("Why: baseline cache field {key} is missing or not a string."))
}

#[cfg(test)]
fn required_u64(value: &Json, key: &str) -> Result<u64, String> {
    value.get(key).and_then(Json::as_u64)
        .ok_or_else(|| format!("Why: baseline cache field {key} is missing or not a non-negative integer."))
}

/// Move the first occurrence of each requested key out of a parsed object in
/// one pass. Later duplicates are skipped even when the first value has the
/// wrong type, exactly like Json::get followed by the old accessors. A
/// non-object yields empty slots, matching get returning None for every key.
fn object_fields<const N: usize>(value: Json, keys: [&str; N]) -> [Option<Json>; N] {
    let mut slots: [Option<Json>; N] = std::array::from_fn(|_| None);
    if let Json::Obj(entries) = value {
        for (key, val) in entries {
            let mut target = None;
            for (i, wanted) in keys.iter().enumerate() {
                if slots[i].is_none() && key == *wanted {
                    target = Some(i);
                    break;
                }
            }
            if let Some(i) = target {
                slots[i] = Some(val);
            }
        }
    }
    slots
}

/// Consume a value and move its owned String out, mirroring Json::as_str.
fn take_str(value: Option<Json>) -> Option<String> {
    match value { Some(Json::Str(s)) => Some(s), _ => None }
}

/// Consume a value and move its owned Vec out, mirroring Json::as_array.
fn take_arr(value: Option<Json>) -> Option<Vec<Json>> {
    match value { Some(Json::Arr(a)) => Some(a), _ => None }
}

/// Consume a value and read its u64, mirroring Json::as_u64 exactly.
fn take_u64(value: Option<Json>) -> Option<u64> {
    match value {
        Some(Json::Int(n)) if n >= 0 && n <= u64::MAX as i128 => Some(n as u64),
        Some(Json::Num(n)) if n.is_finite() && n.fract() == 0.0 && n >= 0.0 => Some(n as u64),
        _ => None,
    }
}

/// Consume a value and move its bool out, mirroring Json::as_bool.
fn take_bool(value: Option<Json>) -> Option<bool> {
    match value { Some(Json::Bool(b)) => Some(b), _ => None }
}

/// Move a string array out, with the same errors and item order as the old
/// get("ids"/"categories").and_then(as_array) chain.
fn take_string_array(value: Option<Json>, missing: &str, wrong_item: &str) -> Result<Vec<String>, String> {
    let values = take_arr(value).ok_or_else(|| missing.to_string())?;
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        out.push(take_str(Some(value)).ok_or_else(|| wrong_item.to_string())?);
    }
    Ok(out)
}

fn string_field_error(key: &str) -> String {
    format!("Why: baseline cache field {key} is missing or not a string.")
}

fn uint_field_error(key: &str) -> String {
    format!("Why: baseline cache field {key} is missing or not a non-negative integer.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> BaselineContext {
        BaselineContext {
            model_fingerprint: "a".repeat(32), probe_identity: "http://127.0.0.1:1/".into(),
            model_id: "local".into(), backend: "test".into(), max_tokens: 160, timeout_ms: 1000, jobs: 4,
            grader: Some("node grader".into()), batch_grading: true, persistent_grading: false, overlap_grading: false, rust_grading: false,
        }
    }

    fn exam() -> BaselineExam {
        BaselineExam { name: "tiny".into(), hash: 7, ids: vec!["a".into()], categories: vec!["coding".into()] }
    }


    #[test]
    fn backend_is_part_of_the_cache_identity() {
        let ctx = context();
        let cache = BaselineCache::new(ctx.clone(), vec![exam()], outcomes(), 0);
        cache.validate(&ctx, &[exam()]).unwrap();
        let mut other = ctx.clone();
        other.backend = "vulkan".into();
        assert!(cache.validate(&other, &[exam()]).is_err());
    }

    #[test]
    fn validate_keeps_zip_truncation_and_exact_refusals() {
        let ctx = context();
        let cache = BaselineCache::new(ctx.clone(), vec![exam()], outcomes(), 0);
        cache.validate(&ctx, &[exam()]).unwrap();

        let mut bad_id = cache.clone();
        if let Json::Obj(entries) = &mut bad_id.outcomes[0] {
            for (key, value) in entries.iter_mut() {
                if key == "id" { *value = Json::Str("b".into()); }
            }
        }
        assert_eq!(
            bad_id.validate(&ctx, &[exam()]).unwrap_err(),
            "Why: baseline cache outcome 0 does not match exam item a. Fix: regenerate the cache."
        );

        let mut short = cache.clone();
        short.outcomes.pop();
        assert_eq!(
            short.validate(&ctx, &[exam()]).unwrap_err(),
            "Why: baseline cache has 0 outcomes for 1 exam items. Fix: regenerate the cache."
        );

        let mut uneven = exam();
        uneven.ids = vec!["a".into(), "b".into(), "c".into()];
        uneven.categories = vec!["coding".into()];
        let uneven_cache = BaselineCache::new(ctx.clone(), vec![uneven.clone()], outcomes(), 0);
        uneven_cache.validate(&ctx, &[uneven]).unwrap();
    }

    #[test]
    fn cache_roundtrip_and_tamper_refusal() {
        let cache = BaselineCache::new(context(), vec![exam()], vec![Json::Obj(vec![
            ("id".into(), Json::Str("a".into())),
            ("category".into(), Json::Str("coding".into())),
            ("passed".into(), Json::Bool(true)),
        ])], 0);
        let root = cache.to_json();
        let loaded = BaselineCache::from_json(&root).unwrap();
        loaded.validate(&context(), &[exam()]).unwrap();
        let Json::Obj(mut entries) = root else { unreachable!() };
        for (key, value) in &mut entries {
            if key == "outcomes" {
                *value = Json::Arr(vec![Json::Obj(vec![
                    ("id".into(), Json::Str("b".into())),
                    ("category".into(), Json::Str("coding".into())),
                    ("passed".into(), Json::Bool(true)),
                ])]);
            }
        }
        assert!(BaselineCache::from_json(&Json::Obj(entries)).is_err());
    }

    #[test]
    fn context_and_exam_mismatches_are_refused() {
        let cache = BaselineCache::new(context(), vec![exam()], vec![Json::Obj(vec![
            ("id".into(), Json::Str("a".into())),
            ("category".into(), Json::Str("coding".into())),
            ("passed".into(), Json::Bool(true)),
        ])], 0);
        let mut changed = context();
        changed.jobs = 1;
        assert!(cache.validate(&changed, &[exam()]).is_err());
        let mut changed = context();
        changed.rust_grading = true;
        assert!(cache.validate(&changed, &[exam()]).is_err());
        let mut changed = context();
        changed.persistent_grading = true;
        assert!(cache.validate(&changed, &[exam()]).is_err());
        let mut changed = context();
        changed.overlap_grading = true;
        assert!(cache.validate(&changed, &[exam()]).is_err());
        let mut changed_exam = exam();
        changed_exam.ids[0] = "b".into();
        assert!(cache.validate(&context(), &[changed_exam]).is_err());
    }

    const FORMAT_ERROR: &str = "Why: baseline cache format is invalid. Fix: use an anvil.baseline file.";
    const INTEGRITY_ERROR: &str = "Why: baseline cache integrity check failed. Fix: regenerate the cache.";
    const NO_INTEGRITY_ERROR: &str = "Why: baseline cache has no integrity fingerprint. Fix: regenerate the cache.";

    fn outcomes() -> Vec<Json> {
        vec![Json::Obj(vec![
            ("id".into(), Json::Str("a".into())),
            ("category".into(), Json::Str("coding".into())),
            ("passed".into(), Json::Bool(true)),
        ])]
    }

    fn valid_root() -> Json {
        BaselineCache::new(context(), vec![exam()], outcomes(), 0).to_json()
    }

    /// Replace the value at a dotted path; numeric segments index arrays.
    fn replace(root: &Json, path: &str, value: Json) -> Json {
        fn walk(node: &Json, parts: &[&str], value: &Json) -> Json {
            if parts.is_empty() { return value.clone(); }
            match node {
                Json::Obj(entries) => Json::Obj(entries.iter().map(|(key, old)| {
                    if key == parts[0] { (key.clone(), walk(old, &parts[1..], value)) }
                    else { (key.clone(), old.clone()) }
                }).collect()),
                Json::Arr(items) => {
                    let index: usize = parts[0].parse().expect("array index");
                    Json::Arr(items.iter().enumerate().map(|(i, old)| {
                        if i == index { walk(old, &parts[1..], value) } else { old.clone() }
                    }).collect())
                }
                _ => panic!("cannot walk into {:?}", parts[0]),
            }
        }
        let parts: Vec<&str> = path.split('.').collect();
        walk(root, &parts, &value)
    }

    /// Rebuild the old payload: every root entry except 'integrity', in order.
    fn filtered_payload(root: &Json) -> Json {
        let Json::Obj(entries) = root else { unreachable!() };
        Json::Obj(entries.iter().filter(|(key, _)| key != "integrity").cloned().collect())
    }

    #[test]
    fn from_json_accepts_a_valid_cache() {
        let root = valid_root();
        let loaded = BaselineCache::from_json(&root).expect("valid cache must load");
        loaded.validate(&context(), &[exam()]).unwrap();
    }

    #[test]
    fn tampering_any_context_exam_or_outcome_field_fails_integrity_exactly() {
        let root = valid_root();
        assert!(BaselineCache::from_json(&root).is_ok());
        let changes: &[(&str, Json)] = &[
            ("context.model_fingerprint", Json::Str("b".repeat(32))),
            ("context.probe_identity", Json::Str("http://127.0.0.1:2/".into())),
            ("context.model_id", Json::Str("remote".into())),
            ("context.max_tokens", Json::Int(161)),
            ("context.timeout_ms", Json::Int(1001)),
            ("context.jobs", Json::Int(5)),
            ("context.grader", Json::Str("python grader".into())),
            ("context.batch_grading", Json::Bool(false)),
            ("context.persistent_grading", Json::Bool(true)),
            ("context.overlap_grading", Json::Bool(true)),
            ("context.rust_grading", Json::Bool(true)),
            ("exams.0.name", Json::Str("tiny-2".into())),
            ("exams.0.hash", Json::Int(8)),
            ("exams.0.ids.0", Json::Str("b".into())),
            ("exams.0.categories.0", Json::Str("other".into())),
            ("exams.0.ids", Json::Arr(vec![Json::Str("b".into())])),
            ("exams.0.categories", Json::Arr(vec![Json::Str("other".into())])),
            ("outcomes.0.id", Json::Str("b".into())),
            ("outcomes.0.category", Json::Str("other".into())),
            ("outcomes.0.passed", Json::Bool(false)),
            ("failed_probes", Json::Int(1)),
        ];
        for (path, value) in changes {
            let tampered = replace(&root, path, value.clone());
            assert_eq!(BaselineCache::from_json(&tampered).unwrap_err(), INTEGRITY_ERROR, "tampered {path}");
        }
    }

    #[test]
    fn missing_integrity_field_reports_exact_error() {
        let Json::Obj(entries) = valid_root() else { unreachable!() };
        let root = Json::Obj(entries.into_iter().filter(|(key, _)| key != "integrity").collect());
        assert_eq!(BaselineCache::from_json(&root).unwrap_err(), NO_INTEGRITY_ERROR);
    }

    #[test]
    fn non_object_root_reports_exact_error() {
        // The format check runs before the root-shape check, so a non-object
        // root yields this exact error; the order is kept unchanged.
        for root in [Json::Null, Json::Bool(true), Json::Int(1), Json::Str("x".into()), Json::Arr(vec![])] {
            assert_eq!(BaselineCache::from_json(&root).unwrap_err(), FORMAT_ERROR);
        }
    }

    #[test]
    fn unknown_root_key_changes_fingerprint_exactly() {
        let root = valid_root();
        let Json::Obj(entries) = root.clone() else { unreachable!() };
        let mut with_key = entries.clone();
        with_key.insert(0, ("future_key".into(), Json::Int(42)));
        let changed = Json::Obj(with_key);
        assert_eq!(BaselineCache::from_json(&changed).unwrap_err(), INTEGRITY_ERROR);
        // Byte-for-byte equivalence with the former filtered-clone path, pinned by hex.
        let expected = fingerprint_json(&filtered_payload(&changed));
        // Updated when the context gained its explicit backend field.
        assert_eq!(expected, "11c86d98cbdba6451be3e0b197c70bc6");
        let Json::Obj(changed_entries) = &changed else { unreachable!() };
        assert_eq!(fingerprint_root(changed_entries), expected);
        let fixed = replace(&changed, "integrity", Json::Str(expected));
        let loaded = BaselineCache::from_json(&fixed).expect("recomputed integrity must load");
        loaded.validate(&context(), &[exam()]).unwrap();

        // Escaped unknown keys must use the same writer as Json::Obj.
        let mut escaped = entries.clone();
        escaped.insert(2, ("extra
\"key".into(), Json::Str("v\\z".into())));
        let escaped = Json::Obj(escaped);
        let expected = fingerprint_json(&filtered_payload(&escaped));
        let Json::Obj(escaped_entries) = &escaped else { unreachable!() };
        assert_eq!(fingerprint_root(escaped_entries), expected);
        let fixed = replace(&escaped, "integrity", Json::Str(expected));
        assert!(BaselineCache::from_json(&fixed).is_ok());

        // Only the 'integrity' entry is excluded; a key after it in entry
        // order still changes the fingerprint, exactly as the old path did.
        let mut trailing = entries;
        trailing.push(("after_integrity".into(), Json::Bool(true)));
        let trailing = Json::Obj(trailing);
        assert_eq!(BaselineCache::from_json(&trailing).unwrap_err(), INTEGRITY_ERROR);
        let expected = fingerprint_json(&filtered_payload(&trailing));
        let fixed = replace(&trailing, "integrity", Json::Str(expected));
        assert!(BaselineCache::from_json(&fixed).is_ok());
    }

    #[test]
    fn new_text_matches_the_two_pass_path_byte_for_byte() {
        let (_, text) = BaselineCache::new_text(context(), vec![exam()], outcomes(), 3);
        let legacy = format!(
            "{}",
            BaselineCache::new(context(), vec![exam()], outcomes(), 3).to_json().to_text()
        );
        assert_eq!(text, legacy);
        let loaded = BaselineCache::from_json(&Json::parse(&text).expect("cache text parses"))
            .expect("one-pass cache loads");
        assert_eq!(loaded.context, context());
        assert_eq!(loaded.exams, vec![exam()]);
        assert_eq!(loaded.outcomes, outcomes());
        assert_eq!(loaded.failed_probes, 3);
        assert_eq!(loaded.to_json().to_text(), text);
    }

    #[test]
    fn to_json_from_json_round_trip_preserves_all_fields() {
        let cache = BaselineCache::new(context(), vec![exam()], outcomes(), 0);
        let root = cache.to_json();
        let loaded = BaselineCache::from_json(&root).expect("round trip must load");
        assert_eq!(loaded.context, context());
        assert_eq!(loaded.exams, vec![exam()]);
        assert_eq!(loaded.outcomes, outcomes());
        assert_eq!(loaded.failed_probes, 0);
        assert_eq!(loaded.to_json(), root);
    }
}

// ---- Speed wave 23: owned extraction parity -------------------------------
// A literal copy of the pre-change BaselineCache::from_json(&Json). Kept as
// the oracle so every crafted cache is checked against the exact legacy
// values, integrity string, error strings and error precedence.
#[cfg(test)]
mod owned_parity_tests {
    use super::*;

    fn legacy_from_json(root: &Json) -> Result<BaselineCache, String> {
        if root.get("format").and_then(Json::as_str) != Some(FORMAT) {
            return Err("Why: baseline cache format is invalid. Fix: use an anvil.baseline file.".into());
        }
        if root.get("schema_version").and_then(Json::as_u64) != Some(SCHEMA_VERSION as u64) {
            return Err("Why: baseline cache schema is unsupported. Fix: regenerate the cache.".into());
        }
        let integrity = root.get("integrity").and_then(Json::as_str)
            .ok_or_else(|| "Why: baseline cache has no integrity fingerprint. Fix: regenerate the cache.".to_string())?;
        let root_entries = match root {
            Json::Obj(entries) => entries,
            _ => return Err("Why: baseline cache root must be an object.".into()),
        };
        if fingerprint_root(root_entries) != integrity {
            return Err("Why: baseline cache integrity check failed. Fix: regenerate the cache.".into());
        }
        let context_value = root.get("context")
            .ok_or_else(|| "Why: baseline cache has no context. Fix: regenerate the cache.".to_string())?;
        let context = BaselineContext {
            model_fingerprint: required_string(context_value, "model_fingerprint")?,
            probe_identity: required_string(context_value, "probe_identity")?,
            model_id: required_string(context_value, "model_id")?,
            backend: context_value.get("backend").and_then(Json::as_str).unwrap_or("unknown").to_string(),
            max_tokens: required_u64(context_value, "max_tokens")? as u32,
            timeout_ms: required_u64(context_value, "timeout_ms")?,
            jobs: required_u64(context_value, "jobs")? as usize,
            grader: context_value.get("grader").and_then(Json::as_str).map(str::to_string),
            batch_grading: context_value.get("batch_grading").and_then(Json::as_bool)
                .ok_or_else(|| "Why: baseline context has no boolean batch_grading.".to_string())?,
            persistent_grading: match context_value.get("persistent_grading") {
                None => false,
                Some(value) => value.as_bool().ok_or_else(|| "Why: baseline persistent_grading must be boolean. Fix: regenerate the cache.".to_string())?,
            },
            overlap_grading: match context_value.get("overlap_grading") {
                None => false,
                Some(value) => value.as_bool().ok_or_else(|| "Why: baseline overlap_grading must be boolean. Fix: regenerate the cache.".to_string())?,
            },
            rust_grading: context_value.get("rust_grading").and_then(Json::as_bool).unwrap_or(false),
        };
        let exams = root.get("exams").and_then(Json::as_array)
            .ok_or_else(|| "Why: baseline cache has no exams array.".to_string())?
            .iter().map(|exam| {
                let ids = exam.get("ids").and_then(Json::as_array)
                    .ok_or_else(|| "Why: baseline exam has no ids array.".to_string())?
                    .iter().map(|value| value.as_str().map(str::to_string)
                        .ok_or_else(|| "Why: baseline exam id is not a string.".to_string()))
                    .collect::<Result<Vec<_>, _>>()?;
                let categories = exam.get("categories").and_then(Json::as_array)
                    .ok_or_else(|| "Why: baseline exam has no categories array.".to_string())?
                    .iter().map(|value| value.as_str().map(str::to_string)
                        .ok_or_else(|| "Why: baseline exam category is not a string.".to_string()))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(BaselineExam {
                    name: required_string(exam, "name")?,
                    hash: required_u64(exam, "hash")?,
                    ids,
                    categories,
                })
            }).collect::<Result<Vec<_>, String>>()?;
        let outcomes = root.get("outcomes").and_then(Json::as_array)
            .ok_or_else(|| "Why: baseline cache has no outcomes array.".to_string())?
            .to_vec();
        let failed_probes = required_u64(root, "failed_probes")? as usize;
        Ok(BaselineCache { context, exams, outcomes, failed_probes, integrity: integrity.to_string() })
    }

    fn ctx() -> BaselineContext {
        BaselineContext {
            model_fingerprint: "a".repeat(32), probe_identity: "http://127.0.0.1:1/".into(),
            model_id: "local".into(), backend: "test".into(), max_tokens: 160, timeout_ms: 1000, jobs: 4,
            grader: Some("node grader".into()), batch_grading: true, persistent_grading: false,
            overlap_grading: false, rust_grading: false,
        }
    }

    fn ex() -> BaselineExam {
        BaselineExam { name: "tiny".into(), hash: 7, ids: vec!["a".into()], categories: vec!["coding".into()] }
    }

    fn outs() -> Vec<Json> {
        vec![Json::Obj(vec![
            ("id".into(), Json::Str("a".into())),
            ("category".into(), Json::Str("coding".into())),
            ("passed".into(), Json::Bool(true)),
        ])]
    }

    fn canonical() -> Json {
        BaselineCache::new(ctx(), vec![ex()], outs(), 0).to_json()
    }

    fn integrity_of(root: &Json) -> String {
        let Json::Obj(entries) = root else { unreachable!() };
        fingerprint_root(entries)
    }

    /// Replace the first integrity value with a fingerprint recomputed from a
    /// borrow of the entries, exactly as fingerprint_root does (it skips every
    /// key named integrity, including duplicates).
    fn reintegrate(root: Json) -> Json {
        let hash = integrity_of(&root);
        let Json::Obj(mut entries) = root else { unreachable!() };
        let mut done = false;
        for (key, value) in &mut entries {
            if key == "integrity" && !done {
                *value = Json::Str(hash.clone());
                done = true;
            }
        }
        Json::Obj(entries)
    }

    fn map_at(root: &Json, path: &str, f: &dyn Fn(&Json) -> Json) -> Json {
        fn walk(node: &Json, parts: &[&str], f: &dyn Fn(&Json) -> Json) -> Json {
            if parts.is_empty() { return f(node); }
            match node {
                Json::Obj(entries) => Json::Obj(entries.iter().map(|(k, v)| {
                    if k == parts[0] { (k.clone(), walk(v, &parts[1..], f)) }
                    else { (k.clone(), v.clone()) }
                }).collect()),
                Json::Arr(items) => {
                    let index: usize = parts[0].parse().expect("array index");
                    Json::Arr(items.iter().enumerate().map(|(i, v)| {
                        if i == index { walk(v, &parts[1..], f) } else { v.clone() }
                    }).collect())
                }
                _ => node.clone(),
            }
        }
        let parts: Vec<&str> = path.split('.').filter(|part| !part.is_empty()).collect();
        walk(root, &parts, f)
    }

    fn replace_at(root: &Json, path: &str, value: Json) -> Json {
        map_at(root, path, &|_| value.clone())
    }

    fn remove_at(root: &Json, path: &str) -> Json {
        let parts: Vec<&str> = path.split('.').filter(|part| !part.is_empty()).collect();
        let (parents, leaves) = parts.split_at(parts.len() - 1);
        let leaf = leaves[0];
        if parents.is_empty() {
            return match root {
                Json::Obj(entries) => Json::Obj(
                    entries.iter().filter(|(key, _)| key != &leaf).cloned().collect()
                ),
                _ => root.clone(),
            };
        }
        let parent_path = parents.join(".");
        map_at(root, &parent_path, &|node| match node {
            Json::Obj(entries) => Json::Obj(
                entries.iter().filter(|(key, _)| key != &leaf).cloned().collect()
            ),
            _ => node.clone(),
        })
    }

    /// Append a duplicate key to the object at the given path (empty = root),
    /// then restore a valid integrity so validation reaches the field checks.
    fn append_duplicate_at(root: &Json, path: &str, key: &str, value: Json) -> Json {
        let changed = map_at(root, path, &|node| match node {
            Json::Obj(entries) => {
                let mut entries = entries.clone();
                entries.push((key.to_string(), value.clone()));
                Json::Obj(entries)
            }
            _ => panic!("expected an object at {path} to duplicate {key}"),
        });
        reintegrate(changed)
    }

    fn assert_parity(label: &str, root: &Json) {
        let old = legacy_from_json(root);
        let owned = BaselineCache::from_json_owned(root.clone());
        let compat = BaselineCache::from_json(root);
        match (&old, &owned, &compat) {
            (Ok(old), Ok(owned), Ok(compat)) => {
                assert_eq!(owned.context, old.context, "{label}: context drift");
                assert_eq!(owned.exams, old.exams, "{label}: exams drift");
                assert_eq!(owned.outcomes, old.outcomes, "{label}: outcomes drift");
                assert_eq!(owned.failed_probes, old.failed_probes, "{label}: failed_probes drift");
                assert_eq!(owned.integrity, old.integrity, "{label}: integrity drift");
                assert_eq!(owned.to_json(), old.to_json(), "{label}: cache identity drift");
                assert_eq!(compat.integrity, old.integrity, "{label}: wrapper integrity drift");
                assert_eq!(compat.to_json(), old.to_json(), "{label}: wrapper identity drift");
            }
            (Err(old), Err(owned), Err(compat)) => {
                assert_eq!(owned, old, "{label}: owned error drift");
                assert_eq!(compat, old, "{label}: wrapper error drift");
            }
            _ => panic!("{label}: result-kind drift\nold={old:?}\nowned={owned:?}\ncompat={compat:?}"),
        }
    }

    #[test]
    fn owned_extraction_matches_legacy_identity_bytes_for_canonical_caches() {
        let unicode_context = BaselineContext {
            model_fingerprint: String::new(),
            probe_identity: "http://127.0.0.1:1/é漢🙂?q=%22".into(),
            model_id: "mødel-🙂".into(),
            grader: Some(String::new()),
            ..ctx()
        };
        let unicode_exam = BaselineExam {
            name: "é漢🙂".into(), hash: 9,
            ids: vec![String::new(), " 🙂 id\"\\\n".into()],
            categories: vec!["café".into(), String::new()],
        };
        let unicode_outcomes = vec![
            Json::Obj(vec![
                ("id".into(), Json::Str(String::new())),
                ("category".into(), Json::Str("café".into())),
                ("passed".into(), Json::Bool(true)),
                ("note".into(), Json::Str("🙂\"\\\n".into())),
            ]),
            Json::Obj(vec![
                ("id".into(), Json::Str("🙂".into())),
                ("category".into(), Json::Str(String::new())),
                ("passed".into(), Json::Bool(false)),
            ]),
        ];
        let cases: Vec<(&str, Json)> = vec![
            ("canonical", canonical()),
            ("unicode-empty", BaselineCache::new(
                unicode_context, vec![unicode_exam], unicode_outcomes, 0).to_json()),
            ("failed-probes", BaselineCache::new(ctx(), vec![ex()], outs(), 3).to_json()),
            ("empty-exam-list", BaselineCache::new(ctx(), vec![], vec![], 0).to_json()),
        ];
        for (label, root) in cases {
            assert_parity(label, &root);
            let loaded = BaselineCache::from_json_owned(root.clone()).expect("canonical cache must load");
            assert_eq!(loaded.to_json().to_text(), root.to_text(), "{label}: round-trip text drift");
        }
    }

    #[test]
    fn owned_extraction_matches_legacy_for_tampered_integrity() {
        let root = canonical();
        let tampered = replace_at(&root, "outcomes.0.passed", Json::Bool(false));
        assert_parity("tampered-outcome", &tampered);
        assert_eq!(
            BaselineCache::from_json_owned(tampered.clone()).unwrap_err(),
            "Why: baseline cache integrity check failed. Fix: regenerate the cache."
        );
        let bad_hash = replace_at(&root, "integrity", Json::Str("00000000000000000000000000000000".into()));
        assert_parity("tampered-integrity-string", &bad_hash);
        let fixed = reintegrate(tampered);
        assert_parity("tampered-then-recomputed", &fixed);
        let reloaded = BaselineCache::from_json_owned(fixed).expect("recomputed integrity must load");
        reloaded.validate(&ctx(), &[ex()]).unwrap();
    }

    #[test]
    fn owned_extraction_matches_legacy_for_missing_fields() {
        let root = canonical();
        for path in [
            "format", "schema_version", "integrity", "context", "exams", "outcomes", "failed_probes",
            "context.model_fingerprint", "context.probe_identity", "context.model_id",
            "context.max_tokens", "context.timeout_ms", "context.jobs", "context.grader",
            "context.batch_grading", "context.persistent_grading", "context.overlap_grading",
            "context.rust_grading", "exams.0.name", "exams.0.hash", "exams.0.ids", "exams.0.categories",
        ] {
            let removed = remove_at(&root, path);
            let candidate = if path == "integrity" { removed } else { reintegrate(removed) };
            assert_parity(&format!("missing-{path}"), &candidate);
        }
        assert_eq!(
            BaselineCache::from_json_owned(reintegrate(remove_at(&root, "context"))).unwrap_err(),
            "Why: baseline cache has no context. Fix: regenerate the cache."
        );
        assert_eq!(
            BaselineCache::from_json_owned(reintegrate(remove_at(&root, "exams"))).unwrap_err(),
            "Why: baseline cache has no exams array."
        );
        assert_eq!(
            BaselineCache::from_json_owned(reintegrate(remove_at(&root, "outcomes"))).unwrap_err(),
            "Why: baseline cache has no outcomes array."
        );
        assert_eq!(
            BaselineCache::from_json_owned(remove_at(&root, "integrity")).unwrap_err(),
            "Why: baseline cache has no integrity fingerprint. Fix: regenerate the cache."
        );
    }

    #[test]
    fn owned_extraction_matches_legacy_for_wrong_types_and_numeric_edges() {
        let root = canonical();
        let changes: &[(&str, Json)] = &[
            ("format", Json::Int(1)),
            ("schema_version", Json::Str("1".into())),
            ("integrity", Json::Int(42)),
            ("context", Json::Arr(vec![])),
            ("exams", Json::Obj(vec![])),
            ("outcomes", Json::Str("no".into())),
            ("failed_probes", Json::Str("0".into())),
            ("failed_probes", Json::Int(-1)),
            ("context.model_fingerprint", Json::Int(1)),
            ("context.probe_identity", Json::Null),
            ("context.model_id", Json::Bool(true)),
            ("context.max_tokens", Json::Str("160".into())),
            ("context.timeout_ms", Json::Num(-1.0)),
            ("context.jobs", Json::Int(-2)),
            ("context.grader", Json::Int(3)),
            ("context.batch_grading", Json::Int(1)),
            ("context.persistent_grading", Json::Str("true".into())),
            ("context.overlap_grading", Json::Null),
            ("context.rust_grading", Json::Str("false".into())),
            ("exams.0.name", Json::Arr(vec![])),
            ("exams.0.hash", Json::Str("7".into())),
            ("exams.0.ids", Json::Obj(vec![])),
            ("exams.0.ids.0", Json::Int(1)),
            ("exams.0.categories", Json::Null),
            ("exams.0.categories.0", Json::Bool(false)),
        ];
        for (path, value) in changes {
            let tampered = replace_at(&root, path, value.clone());
            let candidate = if *path == "integrity" { tampered } else { reintegrate(tampered) };
            assert_parity(&format!("wrong-{path}"), &candidate);
        }
        // as_u64 accepts integral floats; the owned u64 move must too.
        let floats = reintegrate(replace_at(
            &replace_at(&root, "schema_version", Json::Num(1.0)),
            "context.max_tokens", Json::Num(160.0),
        ));
        assert_parity("integral-float-numbers", &floats);
        assert!(BaselineCache::from_json_owned(floats).is_ok());
    }

    #[test]
    fn owned_extraction_matches_legacy_first_key_wins_with_duplicates() {
        let root = canonical();
        for (key, value) in [
            ("format", Json::Str("bad".into())),
            ("schema_version", Json::Int(99)),
            ("integrity", Json::Str("00000000000000000000000000000000".into())),
            ("context", Json::Arr(vec![])),
            ("exams", Json::Obj(vec![])),
            ("outcomes", Json::Arr(vec![])),
            ("failed_probes", Json::Int(9)),
        ] {
            let dup = append_duplicate_at(&root, "", key, value);
            assert_parity(&format!("dup-root-{key}"), &dup);
        }
        for (key, value) in [
            ("model_fingerprint", Json::Int(1)),
            ("probe_identity", Json::Null),
            ("model_id", Json::Str("second".into())),
            ("max_tokens", Json::Int(1)),
            ("timeout_ms", Json::Str("2".into())),
            ("jobs", Json::Int(2)),
            ("grader", Json::Str("other".into())),
            ("batch_grading", Json::Bool(false)),
            ("persistent_grading", Json::Bool(true)),
            ("overlap_grading", Json::Bool(true)),
            ("rust_grading", Json::Bool(true)),
        ] {
            let dup = append_duplicate_at(&root, "context", key, value);
            assert_parity(&format!("dup-context-{key}"), &dup);
        }
        for (key, value) in [
            ("name", Json::Str("second".into())),
            ("hash", Json::Int(99)),
            ("ids", Json::Arr(vec![Json::Str("z".into())])),
            ("categories", Json::Arr(vec![Json::Str("z".into())])),
        ] {
            let dup = append_duplicate_at(&root, "exams.0", key, value);
            assert_parity(&format!("dup-exam-{key}"), &dup);
        }
        // A wrong-typed first occurrence still wins over a valid duplicate.
        let cases: Vec<(&str, &str, &str, Json)> = vec![
            ("context.model_fingerprint", "context", "model_fingerprint", Json::Str("a".repeat(32))),
            ("outcomes", "", "outcomes", Json::Arr(outs())),
            ("context.persistent_grading", "context", "persistent_grading", Json::Bool(true)),
            ("exams.0.hash", "exams.0", "hash", Json::Int(7)),
            ("exams.0.ids", "exams.0", "ids", Json::Arr(vec![Json::Str("a".into())])),
        ];
        for (path, parent, key, good) in cases {
            let bad = replace_at(&root, path, Json::Str("wrong".into()));
            let dup = append_duplicate_at(&bad, parent, key, good);
            assert_parity(&format!("dup-first-wrong-{path}"), &dup);
        }
    }
}
