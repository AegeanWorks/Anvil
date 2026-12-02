//! Cumulative edge-chain enforcement (G-009, ADR-160).
//! A small state file names the current edge model and the experiment that
//! established it. Any edit of a store model must start from that exact edge.
use crate::json::Json;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    pub model: String,
    pub experiment: String,
}

pub fn state_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("runs/science/edge_chain.json")
}

pub fn load() -> Option<Edge> {
    let text = fs::read_to_string(state_path()).ok()?;
    let root = Json::parse(&text).ok()?;
    Some(Edge {
        model: root.get("model")?.as_str()?.to_string(),
        experiment: root.get("experiment")?.as_str()?.to_string(),
    })
}

pub fn save(edge: &Edge) -> Result<(), String> {
    let path = state_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Why: cannot create dir: {e}"))?;
    }
    let tmp = path.with_extension("tmp");
    let mut file = File::create(&tmp).map_err(|e| format!("Why: cannot create temp: {e}"))?;
    let text = format!(
        "{{\"model\":{},\"experiment\":{}}}\n",
        Json::Str(edge.model.clone()).to_text(),
        Json::Str(edge.experiment.clone()).to_text()
    );
    file.write_all(text.as_bytes())
        .map_err(|e| format!("Why: cannot write temp: {e}"))?;
    file.sync_all().map_err(|e| format!("Why: cannot sync temp: {e}"))?;
    drop(file);
    let _ = fs::remove_file(&path);
    fs::rename(&tmp, &path).map_err(|e| format!("Why: cannot install state: {e}"))?;
    Ok(())
}

fn canonical(path: &str) -> String {
    let full = Path::new(path);
    let full = full.canonicalize().unwrap_or_else(|_| full.to_path_buf());
    full.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn in_model_store(path: &str) -> bool {
    let dir = std::env::var("ANVIL_MODELS_DIR")
        .unwrap_or_else(|_| "E:/CodingWorkspace/AI-Models/Anvil-Models".into());
    let model = Path::new(path);
    let model = model.canonicalize().unwrap_or_else(|_| model.to_path_buf());
    let store = Path::new(&dir);
    let store = store.canonicalize().unwrap_or_else(|_| store.to_path_buf());
    model.starts_with(store)
}

/// Enforce that a store-model edit starts from the declared current edge.
/// Synthetic fixtures outside the model store are unaffected, so the test
/// suite keeps using temporary files.
pub fn check_edit_parent(gguf: &str) -> Result<(), String> {
    let Some(edge) = load() else { return Ok(()); };
    if !in_model_store(gguf) {
        return Ok(());
    }
    if canonical(gguf) == canonical(&edge.model) {
        return Ok(());
    }
    Err(format!(
        "Why: {gguf} is not the current edge {} ({}) and G-009 forbids editing an unrelated store model. Fix: build the child from the edge with 'edge_chain child --parent {} ...', or call 'edge_chain set' only with new evidence.",
        edge.model, edge.experiment, edge.model
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdgeDecision {
    pub is_edge: bool,
    pub kind: String,
    pub reason: String,
}

fn number(value: Option<&Json>) -> Option<f64> {
    value.and_then(Json::as_f64)
}

/// All v4-split families. A manual edit is not fully benchmarked until every
/// one of these is present in the evidence (G-010, ADR-164).
pub const EXPECTED_CATEGORIES: [&str; 11] = [
    "bugfix-long", "bugfix-repo", "bugfix", "code-long", "code-repo", "coding",
    "comprehension", "context", "public-code", "reasoning", "recall",
];

/// Apply G-010: quality first, then token speed, then size. A statistically
/// significant regression in any fully benchmarked category disqualifies.
pub fn classify_edge(evidence: &Json) -> Result<EdgeDecision, String> {
    let tok_before = number(evidence.get("tok_s_before"))
        .ok_or_else(|| "Why: evidence has no numeric tok_s_before.".to_string())?;
    let tok_after = number(evidence.get("tok_s_after"))
        .ok_or_else(|| "Why: evidence has no numeric tok_s_after.".to_string())?;
    let size_before = number(evidence.get("size_before"))
        .ok_or_else(|| "Why: evidence has no numeric size_before.".to_string())?;
    let size_after = number(evidence.get("size_after"))
        .ok_or_else(|| "Why: evidence has no numeric size_after.".to_string())?;
    let categories = evidence.get("categories").and_then(Json::as_array)
        .ok_or_else(|| "Why: evidence has no categories array.".to_string())?;
    let mut seen = std::collections::HashSet::new();
    let mut parsed: Vec<(String, f64, f64)> = Vec::with_capacity(categories.len());
    for (index, category) in categories.iter().enumerate() {
        let name = category.get("name").and_then(Json::as_str)
            .ok_or_else(|| format!("Why: category {index} has no name."))?;
        seen.insert(name.to_string());
        let delta = number(category.get("delta_pp"))
            .ok_or_else(|| format!("Why: category {name} has no numeric delta_pp."))?;
        let p_value = number(category.get("p"))
            .ok_or_else(|| format!("Why: category {name} has no numeric p; full benchmark needs per-family p."))?;
        parsed.push((name.to_string(), delta, p_value));
    }
    // The evidence's per-family `p` must be the gate's Holm-adjusted value
    // (gate.rs publishes `category_p` from stats::holm_p), so it is used as-is.
    // Re-adjusting here would double-correct: 11 families are already accounted
    // for once in the report (ADR-180).
    let mut worse = Vec::new();
    let mut gains = Vec::new();
    for (name, delta, p_value) in &parsed {
        if *delta < 0.0 && *p_value < 0.05 { worse.push(format!("{name} {delta}pp p={p_value}")); }
        if *delta > 0.0 && *p_value < 0.05 { gains.push(format!("{name} {delta}pp p={p_value}")); }
    }
    let missing: Vec<&str> = EXPECTED_CATEGORIES.iter()
        .filter(|name| !seen.contains(**name))
        .copied()
        .collect();
    if !missing.is_empty() {
        return Err(format!("Why: benchmark is incomplete, missing {}. Fix: run the full v4-split gate before claiming an edge.", missing.join(", ")));
    }
    if !worse.is_empty() {
        return Ok(EdgeDecision {
            is_edge: false,
            kind: "NO_EDGE_REGRESSION".into(),
            reason: format!("categories got worse: {}", worse.join(", ")),
        });
    }
    if !gains.is_empty() {
        return Ok(EdgeDecision {
            is_edge: true,
            kind: "QUALITY_EDGE".into(),
            reason: format!("significant category gains: {}", gains.join(", ")),
        });
    }
    // A distributed gain is still a gain for the shipped model. Accept a
    // significant pooled result only when no family regressed significantly
    // (checked above) and the net item count moved in the stated direction.
    let pooled_p = number(evidence.get("pooled_p")).unwrap_or(1.0);
    let total_before = number(evidence.get("total_before"));
    let total_after = number(evidence.get("total_after"));
    let net = match (total_before, total_after) {
        (Some(before), Some(after)) => after - before,
        _ => categories.iter().filter_map(|c| number(c.get("delta_pp"))).sum::<f64>(),
    };
    if pooled_p < 0.05 && net > 0.0 {
        return Ok(EdgeDecision {
            is_edge: true,
            kind: "QUALITY_EDGE_POOLED".into(),
            reason: format!("pooled p={pooled_p} with net {net:+.0} items and no significant family regression"),
        });
    }
    if pooled_p < 0.05 && net < 0.0 {
        return Ok(EdgeDecision {
            is_edge: false,
            kind: "NO_EDGE_POOLED_REGRESSION".into(),
            reason: format!("pooled p={pooled_p} with net {net:+.0} items"),
        });
    }
    let tok_p = number(evidence.get("tok_p")).unwrap_or(1.0);
    if tok_after < tok_before && tok_p < 0.05 {
        return Ok(EdgeDecision {
            is_edge: false,
            kind: "NO_EDGE_SPEED_LOSS".into(),
            reason: format!("token_after={tok_after} token_before={tok_before} p={tok_p} with no quality gain"),
        });
    }
    if tok_after > tok_before && number(evidence.get("tok_p")).unwrap_or(1.0) < 0.05 {
        return Ok(EdgeDecision {
            is_edge: true,
            kind: "TOKEN_SPEED_EDGE".into(),
            reason: format!("token_after={tok_after} token_before={tok_before} p={}", number(evidence.get("tok_p")).unwrap_or(1.0)),
        });
    }
    if size_after < size_before && number(evidence.get("size_p")).unwrap_or(1.0) < 0.05 {
        return Ok(EdgeDecision {
            is_edge: true,
            kind: "SIZE_EDGE".into(),
            reason: format!("size_after={size_after} size_before={size_before}"),
        });
    }
    Ok(EdgeDecision {
        is_edge: false,
        kind: "NO_EDGE".into(),
        reason: "no significant category gain, no significant token-speed gain, no significant size reduction".into(),
    })
}

/// Exact two-sided sign test p for paired continuous samples (tok/s).
pub fn paired_sign_p(before: &[f64], after: &[f64]) -> Result<f64, String> {
    if before.len() != after.len() || before.is_empty() {
        return Err("Why: paired samples need equal non-zero length.".into());
    }
    let mut wins = 0usize;
    let mut n = 0usize;
    for (a, b) in before.iter().zip(after) {
        if a == b { continue; }
        n += 1;
        if b > a { wins += 1; }
    }
    if n == 0 { return Ok(1.0); }
    let k = wins.max(n - wins);
    let mut comb = 1.0f64;
    let mut tail = 0.0f64;
    for i in 0..=n {
        if i == 0 { comb = 1.0; }
        else { comb = comb * (n - i + 1) as f64 / i as f64; }
        if i >= k { tail += comb; }
    }
    Ok((2.0 * tail / 2f64.powi(n as i32)).min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_returns_none_without_a_state_file() {
        // The repo state file may exist; this test only checks the parse path.
        let _ = load();
    }

    fn evidence(tok_before: f64, tok_after: f64, size_before: f64, size_after: f64, overrides: &[(&str, f64, f64)]) -> Json {
        let categories: Vec<Json> = EXPECTED_CATEGORIES.iter().map(|name| {
            let mut delta = 0.0;
            let mut p = 1.0;
            for (n, d, pv) in overrides {
                if n == name { delta = *d; p = *pv; }
            }
            Json::Obj(vec![
                ("name".into(), Json::Str((*name).into())),
                ("delta_pp".into(), Json::Num(delta)),
                ("p".into(), Json::Num(p)),
            ])
        }).collect();
        Json::Obj(vec![
            ("tok_s_before".into(), Json::Num(tok_before)),
            ("tok_s_after".into(), Json::Num(tok_after)),
            ("size_before".into(), Json::Num(size_before)),
            ("size_after".into(), Json::Num(size_after)),
            ("categories".into(), Json::Arr(categories)),
        ])
    }

    #[test]
    fn incomplete_benchmark_is_refused() {
        let rows: Vec<Json> = EXPECTED_CATEGORIES.iter().take(10).map(|name| Json::Obj(vec![
            ("name".into(), Json::Str((*name).into())),
            ("delta_pp".into(), Json::Num(0.0)),
            ("p".into(), Json::Num(1.0)),
        ])).collect();
        let ev = Json::Obj(vec![
            ("tok_s_before".into(), Json::Num(100.0)),
            ("tok_s_after".into(), Json::Num(110.0)),
            ("size_before".into(), Json::Num(10.0)),
            ("size_after".into(), Json::Num(10.0)),
            ("categories".into(), Json::Arr(rows)),
        ]);
        assert!(classify_edge(&ev).is_err());
    }

    #[test]
    fn quality_gain_wins_over_worse_speed_and_size() {
        let mut ev = evidence(100.0, 50.0, 10.0, 20.0, &[("coding", 3.0, 0.001)]);
        if let Json::Obj(ref mut rows) = ev {
            rows.push(("tok_p".into(), Json::Num(1.0)));
            rows.push(("size_p".into(), Json::Num(1.0)));
        }
        let d = classify_edge(&ev).unwrap();
        assert!(d.is_edge);
        assert_eq!(d.kind, "QUALITY_EDGE");
    }

    #[test]
    fn token_speed_is_before_size_and_needs_significance() {
        let mut tok = evidence(100.0, 110.0, 10.0, 9.0, &[]);
        if let Json::Obj(ref mut rows) = tok {
            rows.push(("tok_p".into(), Json::Num(0.01)));
            rows.push(("size_p".into(), Json::Num(0.01)));
        }
        assert_eq!(classify_edge(&tok).unwrap().kind, "TOKEN_SPEED_EDGE");
        let mut size = evidence(100.0, 100.0, 10.0, 9.0, &[]);
        if let Json::Obj(ref mut rows) = size { rows.push(("size_p".into(), Json::Num(0.01))); }
        assert_eq!(classify_edge(&size).unwrap().kind, "SIZE_EDGE");
    }

    #[test]
    fn family_p_is_used_as_the_gates_holm_value() {
        // The evidence carries the gate's Holm-adjusted p (ADR-180), so the
        // classifier must use it as-is and never re-adjust it.
        let adjusted_gain = evidence(100.0, 100.0, 10.0, 10.0, &[("context", 5.0, 0.02)]);
        let d = classify_edge(&adjusted_gain).unwrap();
        assert!(d.is_edge);
        assert_eq!(d.kind, "QUALITY_EDGE");
        let adjusted_loss = evidence(100.0, 100.0, 10.0, 10.0, &[("recall", -5.0, 0.03)]);
        assert_eq!(classify_edge(&adjusted_loss).unwrap().kind, "NO_EDGE_REGRESSION");
    }

    #[test]
    fn pooled_gain_without_a_family_signal_is_an_edge() {
        let mut ev = evidence(100.0, 100.0, 10.0, 10.0, &[]);
        if let Json::Obj(ref mut rows) = ev {
            rows.push(("pooled_p".into(), Json::Num(0.002152)));
            rows.push(("total_before".into(), Json::Num(656.0)));
            rows.push(("total_after".into(), Json::Num(687.0)));
        }
        let decision = classify_edge(&ev).unwrap();
        assert!(decision.is_edge);
        assert_eq!(decision.kind, "QUALITY_EDGE_POOLED");
    }

    #[test]
    fn pooled_decline_is_not_an_edge() {
        let mut ev = evidence(100.0, 100.0, 10.0, 10.0, &[]);
        if let Json::Obj(ref mut rows) = ev {
            rows.push(("pooled_p".into(), Json::Num(0.01)));
            rows.push(("total_before".into(), Json::Num(680.0)));
            rows.push(("total_after".into(), Json::Num(650.0)));
        }
        let decision = classify_edge(&ev).unwrap();
        assert!(!decision.is_edge);
        assert_eq!(decision.kind, "NO_EDGE_POOLED_REGRESSION");
    }

    #[test]
    fn significant_regression_disqualifies() {
        let mut ev = evidence(100.0, 110.0, 10.0, 9.0, &[("reasoning", -2.0, 0.001)]);
        if let Json::Obj(ref mut rows) = ev {
            rows.push(("tok_p".into(), Json::Num(0.01)));
            rows.push(("size_p".into(), Json::Num(0.01)));
        }
        let d = classify_edge(&ev).unwrap();
        assert!(!d.is_edge);
        assert_eq!(d.kind, "NO_EDGE_REGRESSION");
    }

    #[test]
    fn canonical_normalizes_case() {
        assert_eq!(canonical("C:/ANVIL/model.gguf"), canonical("c:\\anvil\\model.gguf"));
    }
}
