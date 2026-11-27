// The Rust grader must score a real code answer the way the calibrated
// generation intends: spacing-insensitive containment, so `return a + b;` and
// `return a+b;` both count as the fix while `return a * b;` does not.
use anvil::grading::{grade, kind, requires_external, GradeKind};
use anvil::itemgen::generate_calibrated;
use anvil::json::Json;

fn check_of(item: &anvil::bench::ExamItem) -> Json {
    item.checks[0].clone()
}

#[test]
fn a_real_fix_scores_and_a_copied_bug_does_not() {
    let item = generate_calibrated("bugfix", 5, 1).pop().unwrap();
    let check = check_of(&item);
    assert_eq!(kind(&check), GradeKind::ContainsNormalized);
    assert!(!requires_external(&check), "this check stays in Rust");
    for answer in ["return items[0];", "items[0]", "function first(items){\n  return items[0];\n}"] {
        assert_eq!(grade(&[check.clone()], answer), (1, 1), "{answer:?} must score");
    }
    for answer in ["return items[1];", "return a - b;", "I cannot fix this."] {
        assert_eq!(grade(&[check.clone()], answer), (0, 1), "{answer:?} must not score");
    }
}
