use anvil::stats::{sweep, ItemOutcome, Verdict as QualityVerdict};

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
