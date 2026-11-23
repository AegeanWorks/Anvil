use anvil::stats::{final_verdict, sweep, ItemOutcome, Verdict as QualityVerdict};

fn outcome(id: &str, category: &str, passed: bool) -> ItemOutcome {
    ItemOutcome { id: id.to_string(), category: category.to_string(), passed }
}

fn paired(before_pass: usize, after_pass: usize) -> (Vec<ItemOutcome>, Vec<ItemOutcome>) {
    // 40 items all in one category; toggle the requested number of outcomes.
    let mut b = Vec::new();
    let mut a = Vec::new();
    for i in 0..40 {
        let id = format!("i{i}");
        b.push(outcome(&id, "coding", i < before_pass));
        a.push(outcome(&id, "coding", i < after_pass));
    }
    (b, a)
}

#[test]
fn sweep_adopts_a_significant_quality_gain() {
    let (b, a) = paired(10, 24);
    let result = sweep(&b, &a).unwrap();
    assert_eq!(result.verdict, QualityVerdict::Adopt, "{result:?}");
    assert!(result.pooled_p < 0.05, "{result:?}");
    assert_eq!(result.categories.len(), 1);
}

#[test]
fn sweep_rejects_a_significant_decline() {
    let (b, a) = paired(24, 10);
    let result = sweep(&b, &a).unwrap();
    assert_eq!(result.verdict, QualityVerdict::Reject, "{result:?}");
}

#[test]
fn sweep_is_tradeoff_when_quality_is_equal() {
    let (b, a) = paired(20, 20);
    let result = sweep(&b, &a).unwrap();
    assert_eq!(result.verdict, QualityVerdict::Tradeoff, "{result:?}");
}

#[test]
fn quality_decides_before_speed() {
    // A significant quality gain adopts even when the candidate is much slower.
    assert_eq!(final_verdict(QualityVerdict::Adopt, 0.5), QualityVerdict::Adopt);
    // A significant quality loss rejects even when the candidate is much faster.
    assert_eq!(final_verdict(QualityVerdict::Reject, 2.0), QualityVerdict::Reject);
    // Only at equal quality does speed decide, and only above a meaningful
    // threshold: a 0.4% speedup is measurement noise, not a reason to adopt.
    assert_eq!(final_verdict(QualityVerdict::Tradeoff, 1.2), QualityVerdict::Adopt);
    assert_eq!(final_verdict(QualityVerdict::Tradeoff, 0.8), QualityVerdict::Tradeoff);
    assert_eq!(final_verdict(QualityVerdict::Tradeoff, 1.004), QualityVerdict::Tradeoff,
        "a noise-level speedup must not trigger adoption");
    assert_eq!(final_verdict(QualityVerdict::Tradeoff, 1.06), QualityVerdict::Adopt);
}

#[test]
fn cli_require_complete_rejects_a_partial_sweep() {
    use std::fs;
    use std::process::Command;

    let dir = std::env::temp_dir().join(format!("anvil-sweep-gate-{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let before = dir.join("before.json");
    let after = dir.join("after.json");
    let outcomes = r#"{"outcomes":[{"id":"a","category":"reasoning","passed":true}]}"#;
    fs::write(&before, outcomes).unwrap();
    fs::write(&after, outcomes).unwrap();

    let run = |enforce: bool| {
        let mut args = vec![
            "stats".to_string(), "sweep".to_string(),
            "--before".to_string(), before.to_str().unwrap().to_string(),
            "--after".to_string(), after.to_str().unwrap().to_string(),
        ];
        if enforce { args.push("--require-complete".to_string()); }
        Command::new(env!("CARGO_BIN_EXE_anvil")).args(&args).output().unwrap()
    };

    let lax = run(false);
    assert!(lax.status.success());
    assert!(String::from_utf8_lossy(&lax.stdout).contains("\"complete\":false"));

    let strict = run(true);
    assert!(!strict.status.success(), "--require-complete must fail on a partial sweep");
    assert!(String::from_utf8_lossy(&strict.stderr).contains("underpowered"));
}

#[test]
fn sweep_marks_a_partial_sweep_as_incomplete() {
    let (b, a) = paired(10, 24);
    assert!(sweep(&b, &a).unwrap().complete, "a fully powered sweep is complete");

    let mut b = vec![outcome("small0", "reasoning", true)];
    let mut a = b.clone();
    let (big_b, big_a) = paired(10, 24);
    b.extend(big_b);
    a.extend(big_a);
    let result = sweep(&b, &a).unwrap();
    assert!(!result.complete, "a skipped family makes the verdict incomplete");
    assert_eq!(result.skipped_categories, 1);
}

#[test]
fn sweep_skips_underpowered_categories_but_keeps_powered_ones() {
    let mut b = vec![outcome("small0", "reasoning", true), outcome("small1", "reasoning", false)];
    let mut a = b.clone();
    let (big_b, big_a) = paired(10, 24);
    b.extend(big_b);
    a.extend(big_a);
    let result = sweep(&b, &a).unwrap();
    assert_eq!(result.categories.len(), 1, "only the 40-item category is scored");
    assert_eq!(result.skipped_categories, 1);
    assert_eq!(result.verdict, QualityVerdict::Adopt, "{result:?}");
}
