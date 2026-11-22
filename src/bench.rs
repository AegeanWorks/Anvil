//! Pure before/after benchmark core. The shell times probe runs and owns all
//! I/O; this module only parses a frozen exam and compares measured arms.

use crate::json::Json;

#[derive(Clone, Debug, PartialEq)]
pub struct ExamItem {
    pub id: String,
    pub family: String,
    pub category: String,
    pub prompt: String,
    pub checks: Vec<Json>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FrozenExam {
    pub name: String,
    pub items: Vec<ExamItem>,
}

impl FrozenExam {
    pub fn from_json(text: &str) -> Result<Self, String> {
        let root = Json::parse(text)?;
        let name = root.get("name").and_then(|v| v.as_str()).unwrap_or("unnamed").to_string();
        let arr = root.get("items").and_then(|v| v.as_array())
            .ok_or_else(|| "Why: frozen exam needs an 'items' array.".to_string())?;
        let mut items = Vec::new();
        for (i, entry) in arr.iter().enumerate() {
            let id = entry.get("id").and_then(|v| v.as_str())
                .ok_or_else(|| format!("Why: exam item {i} has no id."))?.to_string();
            let family = entry.get("family").and_then(|v| v.as_str())
                .ok_or_else(|| format!("Why: exam item {id} has no family."))?.to_string();
            if !matches!(family.as_str(), "coding" | "comprehension" | "recall" | "reasoning") {
                return Err(format!("Why: item {id} has unknown family {family:?}. Fix: use coding, comprehension, recall or reasoning."));
            }
            let category = entry.get("category").and_then(|v| v.as_str()).unwrap_or(&family).to_string();
            let prompt = entry.get("prompt").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let checks = entry.get("checks").and_then(|v| v.as_array()).unwrap_or(&[]).to_vec();
            items.push(ExamItem { id, family, category, prompt, checks });
        }
        Ok(Self { name, items })
    }

    pub fn families(&self) -> Vec<String> {
        let mut families: Vec<String> = self.items.iter().map(|i| i.family.clone()).collect();
        families.sort();
        families.dedup();
        families
    }

    pub fn ids(&self) -> Vec<String> {
        self.items.iter().map(|i| i.id.clone()).collect()
    }

    pub fn hash(&self) -> u64 {
        let mut canonical = self.name.clone();
        for i in &self.items {
            canonical.push_str(&format!("\u{1f}{}\u{1e}{}\u{1e}{}\u{1e}{}\u{1e}{:?}", i.id, i.family, i.category, i.prompt, i.checks));
        }
        let mut h = 0xcbf29ce484222325u64;
        for b in canonical.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    }
}

pub fn aggregate_probe(results: &[(usize, usize, Option<f64>)]) -> (usize, usize, f64) {
    let passed: usize = results.iter().map(|r| r.0).sum();
    let total: usize = results.iter().map(|r| r.1).sum();
    let speeds: Vec<f64> = results.iter()
        .filter_map(|r| r.2)
        .filter(|v| v.is_finite() && *v > 0.0)
        .collect();
    (passed, total, median(&speeds))
}

/// Turn shell-measured item durations into a speed signal the probe cannot
/// spoof. The core never reads a clock; the shell passes durations as values.
pub fn aggregate_timings(durations_ms: &[f64]) -> (f64, f64) {
    let valid: Vec<f64> = durations_ms.iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .collect();
    let median_ms = median(&valid);
    let items_per_sec = if median_ms > 0.0 { 1000.0 / median_ms } else { 0.0 };
    (median_ms, items_per_sec)
}

pub fn median(values: &[f64]) -> f64 {
    if values.is_empty() { return 0.0; }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 { sorted[mid] } else { (sorted[mid - 1] + sorted[mid]) / 2.0 }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arm {
    pub name: String,
    pub passed: usize,
    pub total: usize,
    pub median_ms: f64,
    pub median_tok_s: f64,
}

impl Arm {
    pub fn new(name: String, passed: usize, total: usize, median_ms: f64, median_tok_s: f64) -> Self {
        Self { name, passed, total, median_ms, median_tok_s }
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let root = Json::parse(text)?;
        let name = root.get("name").and_then(|v| v.as_str())
            .ok_or_else(|| "Why: arm has no name.".to_string())?.to_string();
        let passed = root.get("passed").and_then(|v| v.as_u64())
            .ok_or_else(|| "Why: arm has no integer 'passed'.".to_string())? as usize;
        let total = root.get("total").and_then(|v| v.as_u64())
            .ok_or_else(|| "Why: arm has no integer 'total'.".to_string())? as usize;
        let median_ms = root.get("median_ms").and_then(|v| v.as_f64())
            .ok_or_else(|| "Why: arm has no 'median_ms'.".to_string())?;
        let median_tok_s = root.get("median_tok_s").and_then(|v| v.as_f64())
            .ok_or_else(|| "Why: arm has no 'median_tok_s'.".to_string())?;
        Ok(Self::new(name, passed, total, median_ms, median_tok_s))
    }

    pub fn quality_per_sec(&self) -> f64 {
        if self.total == 0 { 0.0 } else { self.passed as f64 / self.total as f64 * self.median_tok_s }
    }
}

pub fn arm_text(arm: &Arm, exam_hash: u64) -> String {
    format!(
        "{{\"name\":\"{}\",\"passed\":{},\"total\":{},\"median_ms\":{:.3},\"median_tok_s\":{:.3},\"qualityPerSec\":{:.3},\"exam_hash\":{}}}\n",
        arm.name, arm.passed, arm.total, arm.median_ms, arm.median_tok_s, arm.quality_per_sec(), exam_hash
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict { Adopt, Tradeoff, Reject }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArmDelta {
    pub item_delta_pp: f64,
    pub speed_ratio: f64,
    pub before_ms: f64,
    pub after_ms: f64,
    pub before_tok_s: f64,
    pub after_tok_s: f64,
    pub quality_before: f64,
    pub quality_after: f64,
    pub verdict: Verdict,
}

pub fn compare_arms(before: &Arm, after: &Arm) -> ArmDelta {
    let before_rate = if before.total == 0 { 0.0 } else { before.passed as f64 / before.total as f64 };
    let after_rate = if after.total == 0 { 0.0 } else { after.passed as f64 / after.total as f64 };
    let item_delta_pp = (after_rate - before_rate) * 100.0;
    let speed_ratio = if after.median_ms > 0.0 { before.median_ms / after.median_ms } else { 0.0 };
    // Priority: quality first, speed second. A quality gain is adopted even if
    // slower (the speed regression is still measured and logged); a quality
    // regression is rejected even if faster; equal quality falls back to speed.
    let verdict = if item_delta_pp < 0.0 {
        Verdict::Reject
    } else if item_delta_pp > 0.0 {
        Verdict::Adopt
    } else if speed_ratio >= 1.0 {
        Verdict::Adopt
    } else {
        Verdict::Tradeoff
    };
    ArmDelta {
        item_delta_pp, speed_ratio,
        before_ms: before.median_ms, after_ms: after.median_ms,
        before_tok_s: before.median_tok_s, after_tok_s: after.median_tok_s,
        quality_before: before.quality_per_sec(), quality_after: after.quality_per_sec(),
        verdict,
    }
}

pub fn delta_json(delta: &ArmDelta) -> String {
    format!(
        "{{\"item_delta_pp\":{:.6},\"speed_ratio\":{:.6},\"before_ms\":{:.6},\"after_ms\":{:.6},\"before_tok_s\":{:.6},\"after_tok_s\":{:.6},\"quality_before\":{:.6},\"quality_after\":{:.6},\"verdict\":\"{:?}\"}}\n",
        delta.item_delta_pp, delta.speed_ratio, delta.before_ms, delta.after_ms,
        delta.before_tok_s, delta.after_tok_s, delta.quality_before, delta.quality_after,
        delta.verdict
    )
}

pub fn parse_delta(text: &str) -> Result<ArmDelta, String> {
    let root = Json::parse(text)?;
    let num = |key: &str| root.get(key).and_then(|v| v.as_f64())
        .ok_or_else(|| format!("Why: delta has no numeric '{key}'."));
    let verdict = match root.get("verdict").and_then(|v| v.as_str()) {
        Some("Adopt") => Verdict::Adopt,
        Some("Tradeoff") => Verdict::Tradeoff,
        Some("Reject") => Verdict::Reject,
        _ => return Err("Why: delta verdict must be Adopt, Tradeoff or Reject.".into()),
    };
    Ok(ArmDelta {
        item_delta_pp: num("item_delta_pp")?,
        speed_ratio: num("speed_ratio")?,
        before_ms: num("before_ms")?,
        after_ms: num("after_ms")?,
        before_tok_s: num("before_tok_s")?,
        after_tok_s: num("after_tok_s")?,
        quality_before: num("quality_before")?,
        quality_after: num("quality_after")?,
        verdict,
    })
}

pub fn delta_text(delta: &ArmDelta) -> String {
    format!(
        "item_delta_pp {:.2}; median_ms {:.3} -> {:.3}; tok/s {:.3} -> {:.3}; speed_ratio {:.3}; qualityPerSec {:.3} -> {:.3}; {:?}\n",
        delta.item_delta_pp, delta.before_ms, delta.after_ms, delta.before_tok_s,
        delta.after_tok_s, delta.speed_ratio, delta.quality_before, delta.quality_after,
        delta.verdict
    )
}
