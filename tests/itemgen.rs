use anvil::itemgen::generate;

const FAMILIES: [&str; 11] = [
    "reasoning", "recall", "context", "comprehension", "coding", "code-long",
    "bugfix", "bugfix-long", "bugfix-repo", "public-code", "code-repo",
];

#[test]
fn every_category_generates_thirty_fresh_items() {
    for family in FAMILIES {
        let items = generate(family, 42, 30);
        assert_eq!(items.len(), 30, "family {family}");
        assert!(items.iter().all(|i| i.category == family), "category label {family}");
        assert!(items.iter().all(|i| matches!(i.family.as_str(),
            "coding" | "comprehension" | "recall" | "reasoning")), "valid rollup family");
        let mut ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 30, "unique ids {family}");
        assert!(items.iter().all(|i| !i.prompt.is_empty() && !i.checks.is_empty()));
    }
}

#[test]
fn every_seed_produces_items_without_arithmetic_overflow() {
    for seed in 0..200 {
        let items = generate("reasoning", seed, 30);
        assert_eq!(items.len(), 30, "seed {seed}");
    }
}

#[test]
fn fresh_items_are_seed_dependent_and_deterministic() {
    let a = generate("reasoning", 42, 10);
    let b = generate("reasoning", 42, 10);
    let c = generate("reasoning", 43, 10);
    assert_eq!(a, b, "same seed must reproduce exactly");
    assert_ne!(a, c, "different seeds must produce different items");
    assert!(generate("unknown", 42, 10).is_empty());
}
