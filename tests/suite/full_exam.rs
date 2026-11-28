use anvil::bench::FrozenExam;

#[test]
fn full_exam_has_at_least_100_items_per_category() {
    let text = include_str!("../../exam/curated-v3.json");
    let exam = FrozenExam::from_json(text).expect("full exam must parse");
    assert_eq!(exam.families(), vec!["coding", "comprehension", "reasoning", "recall"]);

    let mut ids = std::collections::HashSet::new();
    for item in &exam.items {
        assert!(ids.insert(&item.id), "duplicate id {}", item.id);
        assert!(!item.prompt.is_empty(), "empty prompt {}", item.id);
        assert!(!item.checks.is_empty(), "no checks {}", item.id);
    }

    let categories = ["reasoning", "recall", "context", "comprehension", "coding",
        "code-long", "bugfix", "bugfix-long", "bugfix-repo", "public-code", "code-repo"];
    let mut total = 0;
    for cat in categories {
        let n = exam.items.iter().filter(|i| i.category == cat).count();
        assert!(n >= 100, "category {cat} has only {n} items; need >= 100");
        total += n;
    }
    assert_eq!(total, exam.items.len(), "uncategorized items present");
    eprintln!("FULL_EXAM_ITEMS {} HASH {:016x}", exam.items.len(), exam.hash());
}
