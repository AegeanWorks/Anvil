//! Independently re-derive answer keys for deterministic exam patterns.
//! This catches authoring bugs where a check encodes a wrong answer, which
//! would otherwise silently make the model look worse than it is.

use anvil::bench::FrozenExam;
use anvil::json::Json;

fn expected(checks: &[Json]) -> Option<f64> {
    for c in checks {
        if let Some(v) = c.get("number").and_then(|v| v.as_f64()) { return Some(v); }
    }
    None
}

fn all_numbers(text: &str) -> Vec<i64> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in text.chars() {
        if c.is_ascii_digit() { cur.push(c); }
        else if !cur.is_empty() { out.push(cur.parse().unwrap_or(0)); cur.clear(); }
    }
    if !cur.is_empty() { out.push(cur.parse().unwrap_or(0)); }
    out
}

fn digits_after(pattern: &str, text: &str) -> Vec<i64> {
    let bytes = text.as_bytes();
    let pb = pattern.as_bytes();
    let mut out = Vec::new();
    for i in 0..=bytes.len().saturating_sub(pb.len()) {
        if &bytes[i..i+pb.len()] == pb {
            let mut j = i + pb.len();
            while j < bytes.len() && bytes[j] == b' ' { j += 1; }
            let start = j;
            while j < bytes.len() && bytes[j].is_ascii_digit() { j += 1; }
            if j > start {
                out.push(text[start..j].parse().unwrap_or(0));
            }
        }
    }
    out
}

#[test]
fn authored_exam_answer_keys_are_correct() {
    let exam = FrozenExam::from_json(include_str!("../../exam/curated-v3.json")).unwrap();
    let mut checked = 0;
    for item in &exam.items {
        if item.category != "reasoning" { continue; }
        let value = match expected(&item.checks) { Some(v) => v, None => continue };
        let p = item.prompt.as_str();
        #[cfg(test)] if checked < 3 { eprintln!("KEY {:?} {:?}", item.id, p); }
        let correct = if p.contains(", plus ") {
            let head = &p[..p.find(", plus ").unwrap()];
            let n = all_numbers(head);
            if n.len() < 2 { continue; }
            let c2 = digits_after(", plus ", p);
            if c2.is_empty() { continue; }
            (n[0] * n[1] + c2[0]) as f64
        } else if let Some(pos) = p.find("% of ") {
            let before = p[..pos].split_whitespace().last().unwrap_or("0")
                .trim_end_matches('%').parse::<f64>().unwrap_or(0.0);
            let after = digits_after("% of ", p);
            if after.is_empty() { continue; }
            before * after[0] as f64 / 100.0
        } else if p.contains(" times ") {
            let head = &p[..p.find(" times ").unwrap()];
            let n = all_numbers(head);
            let tail = digits_after(" times ", p);
            if n.is_empty() || tail.is_empty() { continue; }
            (n[0] * tail[0]) as f64
        } else if p.contains(" + ") {
            let n = all_numbers(p);
            if n.len() < 2 { continue; }
            (n[0] + n[1]) as f64
        } else {
            continue;
        };
        assert!((correct - value).abs() < 0.001,
            "wrong answer key for {}: prompt {:?}, key {}, correct {}",
            item.id, p, value, correct);
        checked += 1;
    }
    assert!(checked >= 20, "expected to verify >=20 reasoning keys, verified {checked}");
}
