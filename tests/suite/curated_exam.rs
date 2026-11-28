use anvil::bench::FrozenExam;

fn check_exam(text: &str, expected_min: usize) -> FrozenExam {
    let exam = FrozenExam::from_json(text).expect("curated exam must parse");
    assert!(exam.items.len() >= expected_min, "expected >= {expected_min} items, got {}", exam.items.len());
    assert_eq!(exam.families(), vec!["coding", "comprehension", "reasoning", "recall"]);
    let mut ids = std::collections::HashSet::new();
    for item in &exam.items {
        assert!(ids.insert(&item.id), "duplicate id {}", item.id);
        assert!(!item.prompt.is_empty(), "empty prompt {}", item.id);
        assert!(!item.checks.is_empty(), "no checks {}", item.id);
        assert!(matches!(item.family.as_str(),
            "coding" | "comprehension" | "reasoning" | "recall"), "bad family {}", item.id);
    }
    assert!(ids.len() >= expected_min);
    exam
}

#[test]
fn curated_exam_v1_is_well_formed() {
    let exam = check_exam(include_str!("../../exam/curated-v1.json"), 363);
    assert_eq!(exam.items.len(), 363);
    eprintln!("CURATED_V1_HASH {:016x}", exam.hash());
}

#[test]
fn curated_exam_v2_is_calibrated_and_well_formed() {
    let exam = check_exam(include_str!("../../exam/curated-v2.json"), 150);
    // Every family must be represented; v2 is pilot-selected toward 50% pass.
    for cat in ["reasoning", "recall", "context", "comprehension", "coding", "code-long",
                "bugfix", "bugfix-long", "bugfix-repo", "public-code", "code-repo"] {
        let n = exam.items.iter().filter(|i| i.category == cat).count();
        assert!(n >= 5, "family {cat} has only {n} items");
    }
    eprintln!("CURATED_V2_HASH {:016x}", exam.hash());
}
