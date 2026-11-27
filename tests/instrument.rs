// The calibrated generator must produce distinct items, and the grading of a
// code fix must ignore spacing. A repeated prompt is one sample counted many
// times: the calibrated bugfix set used to be 30 copies of one prompt, so one
// lucky sample turned into 30 passes and one flip moved a whole family.
use anvil::grading::{kind, requires_external, GradeKind};
use anvil::itemgen::generate_calibrated;
use anvil::json::Json;
use std::collections::HashSet;

fn check(key: &str, value: &str) -> Json {
    Json::parse(&format!("{{\"{key}\":\"{value}\"}}")).unwrap()
}

#[test]
fn calibrated_bugfix_items_are_distinct_tasks() {
    let items = generate_calibrated("bugfix", 7, 30);
    assert_eq!(items.len(), 30);
    let unique: HashSet<&str> = items.iter().map(|item| item.prompt.as_str()).collect();
    assert_eq!(unique.len(), 30, "every item must be its own prompt");
}

#[test]
fn every_calibrated_category_has_distinct_prompts() {
    for category in ["reasoning", "recall", "context", "comprehension", "bugfix", "coding", "public-code"] {
        let items = generate_calibrated(category, 11, 30);
        let unique: HashSet<&str> = items.iter().map(|item| item.prompt.as_str()).collect();
        assert_eq!(unique.len(), items.len(), "{category}: {} of {} prompts repeat", items.len() - unique.len(), items.len());
    }
}

#[test]
fn contains_normalized_accepts_space_variants() {
    let check = check("containsNormalized", "a+b");
    assert_eq!(kind(&check), GradeKind::ContainsNormalized);
    assert!(!requires_external(&check), "plain text normalization stays in Rust");
}

#[test]
fn the_graded_bugfix_check_matches_a_spaced_fix() {
    // The item asks for the fixed function; `a+b`, `a + b` and a wrapped line
    // are the same fix and must all score as one.
    let item = generate_calibrated("bugfix", 3, 1).pop().expect("one bugfix item");
    assert_eq!(item.checks.len(), 1);
    let text = match &item.checks[0] {
        Json::Obj(fields) => fields.iter().find_map(|(key, value)| {
            if key == "containsNormalized" { value.as_str().map(str::to_string) } else { None }
        }),
        _ => None,
    };
    assert_eq!(text.as_deref(), Some("a+b"), "the check must ignore spacing: {:?}", item.checks);
}
