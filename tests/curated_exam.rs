use anvil::bench::FrozenExam;

#[test]
fn curated_exam_is_well_formed() {
    let text = include_str!("../exam/curated-v1.json");
    let exam = FrozenExam::from_json(text).expect("curated exam must parse");
    assert_eq!(exam.items.len(), 363, "11 families x 33 items");
    assert_eq!(exam.families(), vec!["coding", "comprehension", "reasoning", "recall"]);

    let mut ids = std::collections::HashSet::new();
    for item in &exam.items {
        assert!(ids.insert(&item.id), "duplicate id {}", item.id);
        assert!(!item.prompt.is_empty(), "empty prompt {}", item.id);
        assert!(!item.checks.is_empty(), "no checks {}", item.id);
        assert!(matches!(item.family.as_str(),
            "coding" | "comprehension" | "reasoning" | "recall"), "bad family {}", item.id);
    }

    for cat in ["reasoning", "recall", "context", "comprehension", "coding", "code-long",
                "bugfix", "bugfix-long", "bugfix-repo", "public-code", "code-repo"] {
        let n = exam.items.iter().filter(|i| i.category == cat).count();
        assert_eq!(n, 33, "category {cat} has {n} items");
    }
    eprintln!("CURATED_HASH {:016x}", exam.hash());
}
