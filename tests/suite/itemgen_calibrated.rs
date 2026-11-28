use anvil::itemgen::generate_calibrated;

#[test]
fn calibrated_items_cover_the_previously_unmeasurable_families() {
    for category in ["reasoning", "recall", "context", "comprehension", "bugfix"] {
        let items = generate_calibrated(category, 42, 30);
        assert_eq!(items.len(), 30, "category {category}");
        assert!(items.iter().all(|i| i.category == category), "category label {category}");
        assert!(items.iter().all(|i| i.family.len() >= 4), "rollup family {category}");
        assert!(items.iter().all(|i| !i.prompt.is_empty() && !i.checks.is_empty()));
    }
}

#[test]
fn calibrated_items_are_seed_deterministic_and_distinct() {
    let a = generate_calibrated("reasoning", 42, 10);
    let b = generate_calibrated("reasoning", 42, 10);
    let c = generate_calibrated("reasoning", 43, 10);
    assert_eq!(a, b, "same seed reproduces exactly");
    assert_ne!(a, c, "different seeds differ");
    let mut ids: Vec<&str> = a.iter().map(|i| i.id.as_str()).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 10, "unique ids");
}

#[test]
fn calibrated_generator_refuses_unknown_categories() {
    assert!(generate_calibrated("unknown", 42, 10).is_empty());
}
