// The calibrated generator must produce distinct items, and the grading of a
// code fix must ignore spacing. A repeated prompt is one sample counted many
// times: the calibrated bugfix set used to be 30 copies of one prompt, so one
// lucky sample turned into 30 passes and one flip moved a whole family.
use anvil::grading::{kind, requires_external, GradeKind};
use anvil::itemgen::{generate, generate_calibrated};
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
fn every_generated_category_has_distinct_prompts() {
    // The generated surface is confirmation evidence, and it used to repeat one
    // prompt 30 times (bugfix, bugfix-long) or vary only an inert label
    // (bugfix-repo), which reports one sample as thirty observations.
    for category in ["reasoning", "recall", "context", "comprehension", "coding", "code-long",
                     "bugfix", "bugfix-long", "bugfix-repo", "public-code", "code-repo"] {
        let items = generate(category, 7, 30);
        let unique: HashSet<&str> = items.iter().map(|item| item.prompt.as_str()).collect();
        assert_eq!(unique.len(), items.len(), "{category}: {} of {} prompts repeat", items.len() - unique.len(), items.len());
    }
}

#[test]
fn the_prompt_really_distinguishes_generated_bugfix_items() {
    // A distinct string is not enough if the task is the same: the function and
    // the argument it indexes must differ, so each item is its own problem.
    let items = generate("bugfix", 7, 30);
    let prompts: HashSet<&str> = items.iter().map(|item| item.prompt.as_str()).collect();
    assert_eq!(prompts.len(), 30);
    let arguments: HashSet<String> = items.iter().map(|item| {
        item.prompt.split('(').nth(1).and_then(|rest| rest.split(')').next()).unwrap_or("").to_string()
    }).collect();
    assert!(arguments.len() >= 3, "the graded argument must vary, saw {arguments:?}");
}

#[test]
fn generated_code_checks_are_functional_not_textual() {
    // `contains "return"` passed almost any code answer; public-code, coding and
    // code-long run the generated function instead.
    for category in ["public-code", "coding", "code-long"] {
        let item = generate(category, 7, 1).pop().expect("one item");
        assert_eq!(kind(&item.checks[0]), GradeKind::JavaScript, "{category} must be executed: {:?}", item.checks);
        assert!(requires_external(&item.checks[0]), "{category} needs the JS runner");
    }
}

#[test]
fn generated_bugfix_checks_ignore_spacing() {
    for category in ["bugfix", "bugfix-long"] {
        let item = generate(category, 7, 1).pop().expect("one item");
        assert_eq!(kind(&item.checks[0]), GradeKind::ContainsNormalized, "{category}: {:?}", item.checks);
    }
    // The repository repairs are graded by running the fixed function.
    for category in ["bugfix-repo", "code-repo"] {
        let item = generate(category, 7, 1).pop().expect("one item");
        assert_eq!(kind(&item.checks[0]), GradeKind::JavaScript, "{category}: {:?}", item.checks);
    }
}

#[test]
fn contains_normalized_accepts_space_variants() {
    let check = check("containsNormalized", "a+b");
    assert_eq!(kind(&check), GradeKind::ContainsNormalized);
    assert!(!requires_external(&check), "plain text normalization stays in Rust");
}

#[test]
fn the_graded_bugfix_check_targets_the_fix() {
    // The first bugfix item is `function first(items){ return items[1]; }`;
    // the fix indexes from zero, so the check must name items[0] and ignore
    // spacing, while the buggy items[1] in the prompt must not satisfy it.
    let item = generate_calibrated("bugfix", 3, 1).pop().expect("one bugfix item");
    assert_eq!(item.checks.len(), 1);
    assert!(!item.prompt.contains("items[0]"), "the prompt must not already contain the fix");
    let text = match &item.checks[0] {
        Json::Obj(fields) => fields.iter().find_map(|(key, value)| {
            if key == "containsNormalized" { value.as_str().map(str::to_string) } else { None }
        }),
        _ => None,
    };
    assert_eq!(text.as_deref(), Some("items[0]"), "the check must ignore spacing: {:?}", item.checks);
}
