//! Reproducible core-speed harness. Prints median wall times (ms) as key/value pairs.
//! Run: cargo +stable-x86_64-pc-windows-gnu run --release --example speedbench
use anvil::{baseline, bench, gguf, grading, harness, itemgen, json, shell::{self, http_probe}, stats, Axis, Edit, EditSpec, Matrix, Value};
use std::time::Instant;

fn median(mut xs: Vec<f64>) -> f64 {
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = xs.len();
    if n % 2 == 1 { xs[n / 2] } else { (xs[n / 2 - 1] + xs[n / 2]) / 2.0 }
}

fn time<F: FnMut()>(iters: usize, mut f: F) -> Vec<f64> {
    let mut xs = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t = Instant::now();
        let _ = f();
        xs.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    xs
}

fn old_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}





fn legacy_validate(
    cache: &baseline::BaselineCache,
    context: &baseline::BaselineContext,
    exams: &[baseline::BaselineExam],
) -> Result<(), String> {
    if &cache.context != context {
        return Err("Why: baseline cache context does not match model, probe, grader, timeout or jobs. Fix: regenerate the cache or pass matching options.".into());
    }
    if &cache.exams != exams {
        return Err("Why: baseline cache exam identity does not match. Fix: use the same exam files and order.".into());
    }
    if cache.failed_probes != 0 {
        return Err("Why: baseline cache contains failed probes. Fix: regenerate from a clean run.".into());
    }
    let expected: Vec<(&str, &str)> = exams.iter()
        .flat_map(|exam| exam.ids.iter().zip(&exam.categories))
        .map(|(id, category)| (id.as_str(), category.as_str()))
        .collect();
    if cache.outcomes.len() != expected.len() {
        return Err(format!(
            "Why: baseline cache has {} outcomes for {} exam items. Fix: regenerate the cache.",
            cache.outcomes.len(), expected.len()
        ));
    }
    for (index, (outcome, (id, category))) in cache.outcomes.iter().zip(expected).enumerate() {
        if outcome.get("id").and_then(json::Json::as_str) != Some(id)
            || outcome.get("category").and_then(json::Json::as_str) != Some(category)
            || outcome.get("passed").and_then(json::Json::as_bool).is_none()
        {
            return Err(format!(
                "Why: baseline cache outcome {index} does not match exam item {id}. Fix: regenerate the cache."
            ));
        }
    }
    Ok(())
}

fn legacy_feedback_factor(log_text: &str) -> f64 {
    let mut factor = 1.0;
    for line in log_text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Ok(root) = json::Json::parse(line) {
            let verdict = root.get("verdict").and_then(|v| v.as_str()).unwrap_or("");
            factor *= match verdict {
                "Adopt" => 1.1, "Tradeoff" => 0.8, "Reject" => 0.5, _ => 1.0,
            };
        }
    }
    factor
}

fn legacy_retire_unconfirmed(log_text: &str, threshold: usize) -> Result<Vec<String>, String> {
    let mut counts: std::collections::HashMap<String, (usize, usize)> = std::collections::HashMap::new();
    for line in log_text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let root = json::Json::parse(line)?;
        let family = root.get("family").and_then(|v| v.as_str())
            .ok_or_else(|| "Why: a measurement line has no 'family' tag. Fix: tag every arm.".to_string())?;
        let entry = counts.entry(family.to_string()).or_insert((0, 0));
        match root.get("verdict").and_then(|v| v.as_str()).unwrap_or("") {
            "Adopt" => entry.0 += 1,
            "Reject" | "Tradeoff" => entry.1 += 1,
            _ => {}
        }
    }
    let mut retired: Vec<String> = counts.into_iter()
        .filter(|(_, (adopts, rejects))| *adopts == 0 && *rejects >= threshold)
        .map(|(family, _)| family)
        .collect();
    retired.sort();
    Ok(retired)
}

/// Pre-wave-33 log_line_with_family body, kept as the in-process oracle.
fn legacy_log_line_with_family(line: &str, family: &str) -> Result<String, String> {
    let root = json::Json::parse(line)?;
    if !matches!(root, json::Json::Obj(_)) {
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

/// Pre-wave-31 article_claims body, kept here as the in-process oracle.
fn legacy_article_claims(log_text: &str) -> Result<String, String> {
    let mut rows = Vec::new();
    for (index, line) in log_text.lines().map(str::trim).enumerate().filter(|(_, l)| !l.is_empty()) {
        let root = json::Json::parse(line)?;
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

/// Pre-wave-31 confirm_wall body, kept here as the in-process oracle.
fn legacy_confirm_wall(log_text: &str, min_families: usize) -> Result<harness::WallAudit, String> {
    let mut by_family: std::collections::HashMap<String, (usize, usize)> = std::collections::HashMap::new();
    for line in log_text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let root = json::Json::parse(line)?;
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
        harness::WallVerdict::Confirm
    } else {
        harness::WallVerdict::Unconfirmed
    };
    Ok(harness::WallAudit { families: by_family.len(), adopted, rejected, verdict })
}

fn main() {
    let model = std::env::var("ANVIL_BENCH_MODEL")
        .unwrap_or_else(|_| "E:/CodingWorkspace/AI-Models/Anvil-Models/adopt-current.gguf".into());
    let exam = std::env::var("ANVIL_BENCH_EXAM")
        .unwrap_or_else(|_| "exam/curated-v4.json".into());
    let bytes = std::fs::read(&model).expect("read model");
    let exam_text = std::fs::read_to_string(&exam).expect("read exam");
    let tensor = "blk.0.ffn_down.weight";

    let spec_zero = EditSpec::new(vec![Edit::new(0, Matrix::DownProj, Axis::Row, &(72..88).collect::<Vec<_>>(), Value::Zero)]);
    let spec_scale = EditSpec::new(vec![Edit::new(0, Matrix::DownProj, Axis::Row, &(72..88).collect::<Vec<_>>(), Value::Scale(0.5))]);
    let spec_mean = EditSpec::new(vec![Edit::new(0, Matrix::DownProj, Axis::Row, &(72..88).collect::<Vec<_>>(), Value::Mean)]);

    // A realistic small grading surface: repeated normalizations + number parses.
    let checks_text = r#"{"checks":[
      {"exact":"the quick brown fox"},{"exact":"jumps over"},{"exact":"lazy dog"},
      {"exact":"a longer phrase here"},{"exact":"another exact phrase"},{"exact":"final phrase"},
      {"containsNormalized":"the quick brown fox"},{"containsNormalized":"jumps over"},
      {"containsNormalized":"lazy dog"},{"containsNormalized":"another exact phrase"},
      {"number":42,"tol":0.001},{"number":1234,"tol":0.001},
      {"number":3.14159,"tol":0.001},{"number":98765,"tol":0.001}
    ]}"#;
    let checks_root = json::Json::parse(checks_text).unwrap();
    let checks = checks_root.get("checks").and_then(|v| v.as_array()).unwrap().to_vec();
    let answer = "The quick brown fox jumps over the lazy dog, and a longer phrase here with another exact phrase plus final phrase; values are 42, 1,234 and 3.14159 then 98,765 at the end.";
    assert_eq!(grading::grade(&checks, answer), (grading::grade(&checks, answer).0, 14));

    let prompt_text = "The duck census is recorded below. Count the ducks and report the number. ".repeat(24);
    let request_body_ms = median(time(500, || { let _ = http_probe::request_body("SmolLM2-135M-Instruct-Q8_0", &prompt_text, 128); }));
    let payload_rows: Vec<(String, String, Vec<json::Json>)> = (0..1000).map(|i| (
        format!("q-{i}"), answer.to_string(), checks.clone(),
    )).collect();
    let payload_borrowed: Vec<(&str, &str, &[json::Json])> = payload_rows.iter()
        .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_slice())).collect();
    let batch_payload_ms = median(time(50, || {
        let _ = shell::batch_payload_text(&payload_borrowed);
    }));
    let cache_ctx = baseline::BaselineContext {
        model_fingerprint: "abc123".into(), probe_identity: "probe".into(), model_id: "model".into(), backend: "test".into(),
        max_tokens: 128, timeout_ms: 30000, jobs: 4, grader: Some("node grader.mjs".into()),
        batch_grading: true, persistent_grading: false, overlap_grading: false, rust_grading: true,
    };
    let cache_exams: Vec<baseline::BaselineExam> = (0..11).map(|i| baseline::BaselineExam {
        name: format!("exam-{i}"), hash: 1234 + i as u64,
        ids: (0..if i == 0 { 114 } else { 113 }).map(|j| format!("q-{i}-{j}")).collect(),
        categories: vec!["reasoning".into(); if i == 0 { 114 } else { 113 }],
    }).collect();
    let cache_outcomes: Vec<json::Json> = cache_exams.iter()
        .flat_map(|exam| exam.ids.iter().zip(&exam.categories))
        .enumerate()
        .map(|(i, (id, category))| json::Json::Obj(vec![
            ("id".into(), json::Json::Str(id.clone())),
            ("category".into(), json::Json::Str(category.clone())),
            ("passed".into(), json::Json::Bool(i % 2 == 0)),
            ("median_tok_s".into(), json::Json::Num(12.5)),
        ])).collect();
    let cache_root = baseline::BaselineCache::new(cache_ctx.clone(), cache_exams.clone(), cache_outcomes.clone(), 0).to_json();
    assert!(baseline::BaselineCache::from_json(&cache_root).is_ok());
    let raw_response = b"HTTP/1.1 200 OK\r\nserver: llama.cpp\r\ncontent-type: application/json; charset=utf-8\r\ncache-control: no-cache\r\nconnection: keep-alive\r\nx-request-id: req-12345\r\ndate: Wed, 29 Nov 2026 12:00:00 GMT\r\nvary: Origin\r\ncontent-length: 14\r\n\r\n{\"choices\":[]}";
    assert!(http_probe::parse_http_response(raw_response).is_ok());
    let http_body_text = format!(
        "{{\"choices\":[{{\"message\":{{\"content\":\"{}\"}}}}],\"timings\":{{\"predicted_per_second\":12.345}},\"usage\":{{\"completion_tokens\":32}}}}",
        "x".repeat(4000)
    );
    let http_body_raw = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        http_body_text.len(), http_body_text
    ).into_bytes();
    let cats = ["coding","comprehension","recall","reasoning","bugfix","bugfix-repo","bugfix-long","code","code-long","code-repo","context"];
    let mut before_outcomes: Vec<stats::ItemOutcome> = Vec::with_capacity(1244);
    let mut after_outcomes: Vec<stats::ItemOutcome> = Vec::with_capacity(1244);
    for i in 0..1244 {
        let id = format!("i{i}");
        let cat = cats[i % 11].to_string();
        before_outcomes.push(stats::ItemOutcome { id: id.clone(), category: cat.clone(), passed: i % 7 < 3 });
        after_outcomes.push(stats::ItemOutcome { id, category: cat, passed: i % 7 < 5 });
    }
    let items = harness::ItemSet {
        items: (0..500).map(|i| harness::Item {
            id: format!("q-item-{i}"),
            prompt: format!("A prompt for item {i} with enough text to be realistic"),
            checks: vec![
                harness::Check::Exact(format!("expected {i}")),
                harness::Check::Contains(format!("phrase {i}")),
                harness::Check::Numeric { expected: i as f64, tol: 0.001 },
            ],
        }).collect(),
    };
    let strings: Vec<String> = (0..200).map(|i| format!("q-item-{i}: a plain run of text with a \"quote\", a backslash \\ and\na newline")).collect();
    for _ in 0..2 { let _ = gguf::edit_tensor_patch(&bytes, tensor, &spec_zero); }

    let report_rows: Vec<(String, String, bool)> = (0..1244).map(|i| (format!("q-{i}"), format!("cat-{}", i % 11), i % 2 == 0)).collect();
    let report_refs: Vec<(&str, &str, bool)> = report_rows.iter().map(|(a, b, c)| (a.as_str(), b.as_str(), *c)).collect();
    let claim_log: String = (0..2000).map(|i| format!("{{\"spec_digest\":\"d{i}\",\"passed\":1,\"total\":1,\"median_tok_s\":10.0,\"verdict\":\"Adopt\",\"family\":\"f\"}}\n")).collect();
    let claim_md: String = (0..2000).map(|i| format!("| d{i} | a | b | c | line {} ADR-001 |\n", i + 1)).collect();
    let adr_register = "ADR-001: test\n";
    let verify_claims_ms = median(time(20, || { let _ = harness::verify_claims(&claim_md, &claim_log, adr_register).unwrap(); }));
    let legacy_outcomes_ms = median(time(100, || {
        let rows: Vec<String> = report_rows.iter().map(|(id, cat, passed)| format!("{{\"id\":{},\"category\":{},\"passed\":{}}}", json::quote(id), json::quote(cat), passed)).collect();
        let _ = rows.join(",");
    }));
    let outcomes_text_ms = median(time(100, || { let _ = shell::outcomes_text(&report_refs); }));
    let fingerprint_ms = median(time(10, || { let _ = baseline::fingerprint_bytes(&bytes); }));
    let gguf_parse = median(time(30, || { let _ = gguf::parse(&bytes).unwrap(); }));
    let edit_zero = median(time(40, || { let _ = gguf::edit_tensor_patch(&bytes, tensor, &spec_zero); }));
    let edit_scale = median(time(40, || { let _ = gguf::edit_tensor_patch(&bytes, tensor, &spec_scale); }));
    let edit_mean = median(time(12, || { let _ = gguf::edit_tensor_patch(&bytes, tensor, &spec_mean); }));
    let json_parse = median(time(30, || { let _ = json::Json::parse(&exam_text).unwrap(); }));
    let parsed = json::Json::parse(&exam_text).unwrap();
    let json_text = median(time(30, || { let _ = parsed.to_text(); }));
    let exam_extract_ms = median(time(50, || { let _ = bench::FrozenExam::from_json(&exam_text).unwrap(); }));
    let frozen = bench::FrozenExam::from_json(&exam_text).unwrap();
    let exam_hash = median(time(30, || { let _ = frozen.hash(); }));
    let grade_ms = median(time(200, || { let _ = grading::grade(&checks, answer); }));
    let harness_check_ms = median(time(200, || { let _ = harness::evaluate_checks(&checks, answer); }));
    let plain_strings: Vec<String> = (0..1244).map(|i| format!("q-item-{i}")).collect();
    let plain_quote_ms = median(time(100, || {
        for s in &plain_strings { let _ = json::quote(s); }
    }));
    let quote_ms = median(time(100, || { for s in &strings { let _ = json::quote(s); } }));
    let quote_old_ms = median(time(100, || { for s in &strings { let _ = old_quote(s); } }));
    let itemset_hash_ms = median(time(200, || { let _ = items.hash(); }));
    let itemgen_120_ms = median(time(50, || { let _ = itemgen::generate("reasoning", 42, 120); }));
    let sweep_1244_ms = median(time(100, || { let _ = stats::sweep(&before_outcomes, &after_outcomes).unwrap(); }));
    let analyze_1244_ms = median(time(100, || { let _ = stats::analyze(&before_outcomes, &after_outcomes).unwrap(); }));
    let http_parse_ms = median(time(2000, || { let _ = http_probe::parse_http_response(raw_response).unwrap(); }));
    let header_text = format!("HTTP/1.1 200 OK\r\n{}X-End: y\r\n\r\n", "x-header: value\r\n".repeat(30));
    let chunk_body = vec![9u8; 4096];
    let chunk_old_ms = median(time(5000, || {
        let mut raw = Vec::with_capacity(8192);
        raw.extend_from_slice(header_text.as_bytes());
        let mut body = Vec::new();
        body.extend_from_slice(b"1000\r\n");
        let data = chunk_body.clone();
        body.extend_from_slice(&data);
        body.extend_from_slice(b"\r\n0\r\n\r\n");
        raw.extend_from_slice(&body);
        std::hint::black_box(&raw);
    }));
    let mut chunk_raw = Vec::with_capacity(8192);
    let chunk_new_ms = median(time(5000, || {
        chunk_raw.clear();
        chunk_raw.extend_from_slice(header_text.as_bytes());
        chunk_raw.extend_from_slice(b"1000\r\n");
        chunk_raw.extend_from_slice(&chunk_body);
        chunk_raw.extend_from_slice(b"\r\n0\r\n\r\n");
        std::hint::black_box(&chunk_raw);
    }));
    let reuse_body = vec![9u8; 4096];
    let reuse_old_ms = median(time(5000, || {
        let read = Box::new([0u8; 8192]);
        let mut raw = Vec::with_capacity(8192);
        raw.extend_from_slice(header_text.as_bytes());
        raw.extend_from_slice(&reuse_body);
        std::hint::black_box((&read, &raw));
    }));
    let mut reuse_read = Box::new([0u8; 8192]);
    let mut reuse_raw = Vec::with_capacity(8192);
    let reuse_new_ms = median(time(5000, || {
        reuse_raw.clear();
        reuse_raw.extend_from_slice(header_text.as_bytes());
        reuse_raw.extend_from_slice(&reuse_body);
        std::hint::black_box((&reuse_read, &reuse_raw));
    }));
    let header_scan_old_ms = median(time(5000, || {
        let mut raw = Vec::new();
        for &byte in header_text.as_bytes() {
            raw.push(byte);
            if raw.len() >= 4 && raw.ends_with(b"\r\n\r\n") { break; }
        }
        std::hint::black_box(&raw);
    }));
    let header_scan_new_ms = median(time(5000, || {
        let mut raw = Vec::with_capacity(8192);
        raw.extend_from_slice(header_text.as_bytes());
        let _ = raw.windows(4).position(|window| window == b"\r\n\r\n");
        std::hint::black_box(&raw);
    }));
    let framed_body = vec![7u8; 4096];
    let framed_old_ms = median(time(5000, || {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"HTTP/1.1 200 OK
Content-Length: 4096

");
        let body = framed_body.to_vec();
        raw.extend_from_slice(&body);
        std::hint::black_box(&raw);
    }));
    let framed_new_ms = median(time(5000, || {
        let mut raw = Vec::with_capacity(8192);
        raw.extend_from_slice(b"HTTP/1.1 200 OK
Content-Length: 4096

");
        raw.extend_from_slice(&framed_body);
        std::hint::black_box(&raw);
    }));
    assert_eq!(
        http_probe::parse_http_body(&http_body_raw).unwrap().as_ref(),
        http_probe::parse_http_response(&http_body_raw).unwrap().as_slice()
    );
    let completion_body = format!(
        "{{\"id\":\"chatcmpl-1\",\"object\":\"chat.completion\",\"created\":123,\"model\":\"local\",\"choices\":[{{\"index\":0,\"message\":{{\"role\":\"assistant\",\"content\":\"{}\"}},\"finish_reason\":\"stop\"}}],\"usage\":{{\"prompt_tokens\":32,\"completion_tokens\":64,\"total_tokens\":96}},\"timings\":{{\"prompt_n\":32,\"prompt_ms\":10.0,\"prompt_per_token_ms\":0.3125,\"prompt_per_second\":3200.0,\"predicted_n\":64,\"predicted_ms\":500.0,\"predicted_per_token_ms\":7.8,\"predicted_per_second\":128.0}}}}",
        "the answer is 42 and the code returns ok for this request. ".repeat(60)
    );
    assert_eq!(
        http_probe::parse_completion(&completion_body).unwrap(),
        http_probe::parse_completion_full(&completion_body).unwrap()
    );
    let completion_parse_ms = median(time(1000, || {
        let answer = http_probe::parse_completion_full(&completion_body).unwrap();
        std::hint::black_box(&answer);
    }));
    let completion_fast_ms = median(time(1000, || {
        let answer = http_probe::parse_completion(&completion_body).unwrap();
        std::hint::black_box(&answer);
    }));
    let http_body_old_ms = median(time(5000, || {
        let body = http_probe::parse_http_response(&http_body_raw).unwrap();
        std::hint::black_box(&body);
    }));
    let http_body_new_ms = median(time(5000, || {
        let body = http_probe::parse_http_body(&http_body_raw).unwrap();
        std::hint::black_box(&body);
    }));
    let before_index_1244_ms = median(time(100, || {
        let _ = stats::outcomes_from_json_value(&cache_root).unwrap();
    }));
    let loaded_cache = baseline::BaselineCache::from_json(&cache_root).unwrap();
    assert_eq!(
        loaded_cache.validate(&cache_ctx, &cache_exams),
        legacy_validate(&loaded_cache, &cache_ctx, &cache_exams)
    );
    let baseline_validate_new_ms = median(time(200, || {
        let _ = loaded_cache.validate(&cache_ctx, &cache_exams).unwrap();
    }));
    let baseline_validate_old_ms = median(time(200, || {
        let _ = legacy_validate(&loaded_cache, &cache_ctx, &cache_exams).unwrap();
    }));
    let baseline_from_json_ms = median(time(100, || { let _ = baseline::BaselineCache::from_json(&cache_root).unwrap(); }));
    let owned_roots: Vec<json::Json> = (0..100).map(|_| cache_root.clone()).collect();
    let mut owned_iter = owned_roots.into_iter();
    let baseline_owned_ms = median(time(100, || { let root = owned_iter.next().unwrap(); let _ = baseline::BaselineCache::from_json_owned(root).unwrap(); }));
    let _ = &payload_borrowed;
    let save_old = baseline::BaselineCache::new(cache_ctx.clone(), cache_exams.clone(), cache_outcomes.clone(), 0);
    let save_new = baseline::BaselineCache::new_text(cache_ctx.clone(), cache_exams.clone(), cache_outcomes.clone(), 0);
    assert_eq!(save_new.1, save_old.to_json().to_text());
    let baseline_save_old_ms = median(time(20, || {
        let cache = baseline::BaselineCache::new(cache_ctx.clone(), cache_exams.clone(), cache_outcomes.clone(), 0);
        let _ = cache.to_json().to_text();
    }));
    let baseline_save_new_ms = median(time(20, || {
        let _ = baseline::BaselineCache::new_text(cache_ctx.clone(), cache_exams.clone(), cache_outcomes.clone(), 0);
    }));

    let log5k: String = (0..5000).map(|i| format!(
        "{{\"spec_digest\":\"d{i}\",\"passed\":{},\"total\":30,\"qualityPerSec\":{}.250,\"verdict\":\"{}\",\"family\":\"{}\"}}",
        i % 30, i % 6, if i % 3 == 0 { "Adopt" } else { "Reject" }, cats[i % 11]
    )).collect::<Vec<_>>().join("\n");
    assert_eq!(harness::article_claims(&log5k).unwrap(), legacy_article_claims(&log5k).unwrap());
    assert_eq!(harness::confirm_wall(&log5k, 2).unwrap(), legacy_confirm_wall(&log5k, 2).unwrap());
    let log_lines5k: Vec<&str> = log5k.lines().collect();
    assert_eq!(
        harness::log_line_with_family(log_lines5k[0], "wave31"),
        legacy_log_line_with_family(log_lines5k[0], "wave31")
    );
    let log_tag_new_ms = median(time(20, || {
        for line in &log_lines5k { let _ = harness::log_line_with_family(line, "wave31").unwrap(); }
    }));
    let log_tag_old_ms = median(time(20, || {
        for line in &log_lines5k { let _ = legacy_log_line_with_family(line, "wave31").unwrap(); }
    }));
    assert_eq!(anvil::analyst::feedback_factor(&log5k), legacy_feedback_factor(&log5k));
    assert_eq!(anvil::analyst::retire_unconfirmed(&log5k, 2), legacy_retire_unconfirmed(&log5k, 2));
    let feedback_new_ms = median(time(20, || { let _ = anvil::analyst::feedback_factor(&log5k); }));
    let feedback_old_ms = median(time(20, || { let _ = legacy_feedback_factor(&log5k); }));
    let retire_new_ms = median(time(20, || { let _ = anvil::analyst::retire_unconfirmed(&log5k, 2).unwrap(); }));
    let retire_old_ms = median(time(20, || { let _ = legacy_retire_unconfirmed(&log5k, 2).unwrap(); }));
    let article_claims_new_ms = median(time(20, || { let _ = harness::article_claims(&log5k).unwrap(); }));
    let article_claims_old_ms = median(time(20, || { let _ = legacy_article_claims(&log5k).unwrap(); }));
    let confirm_wall_new_ms = median(time(20, || { let _ = harness::confirm_wall(&log5k, 2).unwrap(); }));
    let confirm_wall_old_ms = median(time(20, || { let _ = legacy_confirm_wall(&log5k, 2).unwrap(); }));

    let (patch, rep) = gguf::edit_tensor_patch(&bytes, tensor, &spec_zero).unwrap();
    assert!(patch.bytes.len() > 0 && rep.dtype == 8);

    println!("verify_claims_ms {:.4} legacy_outcomes_ms {:.4} outcomes_text_ms {:.4} fingerprint_ms {:.4} gguf_parse_ms {:.4} edit_zero_ms {:.4} edit_scale_ms {:.4} edit_mean_ms {:.4} json_parse_ms {:.4} json_text_ms {:.4} exam_extract_ms {:.4} exam_hash_ms {:.4} grade_ms {:.4} harness_check_ms {:.4} quote_ms {:.4} quote_old_ms {:.4} plain_quote_ms {:.4} itemset_hash_ms {:.4} itemgen_120_ms {:.4} sweep_1244_ms {:.4} analyze_1244_ms {:.4} http_parse_ms {:.4} header_scan_old_ms {:.4} header_scan_new_ms {:.4} reuse_old_ms {:.4} reuse_new_ms {:.4} chunk_old_ms {:.4} chunk_new_ms {:.4} framed_old_ms {:.4} framed_new_ms {:.4} http_body_old_ms {:.4} http_body_new_ms {:.4} completion_parse_ms {:.4} completion_fast_ms {:.4} baseline_from_json_ms {:.4} before_index_1244_ms {:.4} baseline_validate_new_ms {:.4} baseline_validate_old_ms {:.4} baseline_owned_ms {:.4} baseline_save_old_ms {:.4} baseline_save_new_ms {:.4} article_claims_new_ms {:.4} article_claims_old_ms {:.4} log_tag_new_ms {:.4} log_tag_old_ms {:.4} feedback_new_ms {:.4} feedback_old_ms {:.4} retire_new_ms {:.4} retire_old_ms {:.4} confirm_wall_new_ms {:.4} confirm_wall_old_ms {:.4} batch_payload_ms {:.4} request_body_ms {:.4} patch_len {}",
        verify_claims_ms, legacy_outcomes_ms, outcomes_text_ms, fingerprint_ms, gguf_parse, edit_zero, edit_scale, edit_mean, json_parse, json_text, exam_extract_ms, exam_hash, grade_ms, harness_check_ms, quote_ms, quote_old_ms, plain_quote_ms, itemset_hash_ms, itemgen_120_ms, sweep_1244_ms, analyze_1244_ms, http_parse_ms, header_scan_old_ms, header_scan_new_ms, reuse_old_ms, reuse_new_ms, chunk_old_ms, chunk_new_ms, framed_old_ms, framed_new_ms, http_body_old_ms, http_body_new_ms, completion_parse_ms, completion_fast_ms, baseline_from_json_ms, before_index_1244_ms, baseline_validate_new_ms, baseline_validate_old_ms, baseline_owned_ms, baseline_save_old_ms, baseline_save_new_ms, article_claims_new_ms, article_claims_old_ms, log_tag_new_ms, log_tag_old_ms, feedback_new_ms, feedback_old_ms, retire_new_ms, retire_old_ms, confirm_wall_new_ms, confirm_wall_old_ms, batch_payload_ms, request_body_ms, patch.bytes.len());
}
