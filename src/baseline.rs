//! Versioned baseline-arm cache validation. Pure: no files, clocks or processes.

use crate::bench::FrozenExam;
use crate::json::Json;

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BaselineContext {
    pub model_fingerprint: String,
    pub probe_identity: String,
    pub model_id: String,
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

    pub fn to_json(&self) -> Json {
        let payload = payload_json(&self.context, &self.exams, &self.outcomes, self.failed_probes);
        let Json::Obj(mut entries) = payload else { unreachable!() };
        entries.push(("integrity".into(), Json::Str(self.integrity.clone())));
        Json::Obj(entries)
    }

    pub fn from_json(root: &Json) -> Result<Self, String> {
        if root.get("format").and_then(Json::as_str) != Some(FORMAT) {
            return Err("Why: baseline cache format is invalid. Fix: use an anvil.baseline file.".into());
        }
        if root.get("schema_version").and_then(Json::as_u64) != Some(SCHEMA_VERSION as u64) {
            return Err("Why: baseline cache schema is unsupported. Fix: regenerate the cache.".into());
        }
        let integrity = root.get("integrity").and_then(Json::as_str)
            .ok_or_else(|| "Why: baseline cache has no integrity fingerprint. Fix: regenerate the cache.".to_string())?;
        let payload = match root {
            Json::Obj(entries) => Json::Obj(entries.iter().filter(|(key, _)| key != "integrity").cloned().collect()),
            _ => return Err("Why: baseline cache root must be an object.".into()),
        };
        if fingerprint_json(&payload) != integrity {
            return Err("Why: baseline cache integrity check failed. Fix: regenerate the cache.".into());
        }
        let context_value = root.get("context")
            .ok_or_else(|| "Why: baseline cache has no context. Fix: regenerate the cache.".to_string())?;
        let context = BaselineContext {
            model_fingerprint: required_string(context_value, "model_fingerprint")?,
            probe_identity: required_string(context_value, "probe_identity")?,
            model_id: required_string(context_value, "model_id")?,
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
        Ok(Self { context, exams, outcomes, failed_probes, integrity: integrity.to_string() })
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
        let expected: Vec<(&str, &str)> = exams.iter()
            .flat_map(|exam| exam.ids.iter().zip(&exam.categories))
            .map(|(id, category)| (id.as_str(), category.as_str()))
            .collect();
        if self.outcomes.len() != expected.len() {
            return Err(format!(
                "Why: baseline cache has {} outcomes for {} exam items. Fix: regenerate the cache.",
                self.outcomes.len(), expected.len()
            ));
        }
        for (index, (outcome, (id, category))) in self.outcomes.iter().zip(expected).enumerate() {
            if outcome.get("id").and_then(Json::as_str) != Some(id)
                || outcome.get("category").and_then(Json::as_str) != Some(category)
                || outcome.get("passed").and_then(Json::as_bool).is_none()
            {
                return Err(format!(
                    "Why: baseline cache outcome {index} does not match exam item {id}. Fix: regenerate the cache."
                ));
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

fn required_string(value: &Json, key: &str) -> Result<String, String> {
    value.get(key).and_then(Json::as_str).map(str::to_string)
        .ok_or_else(|| format!("Why: baseline cache field {key} is missing or not a string."))
}

fn required_u64(value: &Json, key: &str) -> Result<u64, String> {
    value.get(key).and_then(Json::as_u64)
        .ok_or_else(|| format!("Why: baseline cache field {key} is missing or not a non-negative integer."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> BaselineContext {
        BaselineContext {
            model_fingerprint: "a".repeat(32), probe_identity: "http://127.0.0.1:1/".into(),
            model_id: "local".into(), max_tokens: 160, timeout_ms: 1000, jobs: 4,
            grader: Some("node grader".into()), batch_grading: true, persistent_grading: false, overlap_grading: false, rust_grading: false,
        }
    }

    fn exam() -> BaselineExam {
        BaselineExam { name: "tiny".into(), hash: 7, ids: vec!["a".into()], categories: vec!["coding".into()] }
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
}
