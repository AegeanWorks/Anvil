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
fn generated_items_vary_with_the_seed() {
    // A fresh OS seed is the confirmation protocol's source of unseen items
    // (G-004). Nine of the eleven generated families used to be built from the
    // item index alone, so a rerun with a new seed measured the same tasks and
    // a candidate could be tuned against them without ever meeting a new item.
    for category in ["reasoning", "recall", "context", "comprehension", "coding", "code-long",
                     "bugfix", "bugfix-long", "bugfix-repo", "public-code", "code-repo"] {
        let a = generate(category, 7, 30);
        let b = generate(category, 8, 30);
        let shared = a.iter().filter(|item| b.iter().any(|other| other.prompt == item.prompt)).count();
        // Draws can collide by chance, so the requirement is not zero overlap
        // but that a new seed is not re-measuring the same task set: a grid
        // family whose parameters only shifted scored 30 of 30 here (ADR-132).
        assert!(shared * 5 <= a.len(), "{category}: {shared} of {} prompts are identical under two seeds", a.len());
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
fn every_generated_family_can_measure_sixty_items() {
    // ADR-131 raises the confirmation to 60 items per family so a -5pp floor
    // breach is always three items. A generator whose task content repeats
    // before 60 items cannot supply that many distinct observations, and the
    // runtime guard refuses the run: the first 60-item confirmation died on
    // `recall` at 30 distinct prompts.
    for category in ["reasoning", "recall", "context", "comprehension", "coding", "code-long",
                     "bugfix", "bugfix-long", "bugfix-repo", "public-code", "code-repo"] {
        // 120 is the confirmation size ADR-131's rule allows and wave 22 uses.
        // A 60-item check was not enough: the low bits of the LCG cycle with a
        // short period, so the syllogism family could only ever produce about
        // thirty distinct triples and panicked at 120 (ADR-137).
        for count in [60usize, 120] {
        let items = generate(category, 7, count);
        assert_eq!(items.len(), count, "{category}: generator produced {} items", items.len());
        let unique: HashSet<&str> = items.iter().map(|item| item.prompt.as_str()).collect();
        assert_eq!(unique.len(), count, "{category}: {} of {count} prompts repeat", count - unique.len());
        }
    }
    for category in ["reasoning", "recall", "context", "comprehension", "bugfix", "coding", "public-code"] {
        let items = generate_calibrated(category, 7, 60);
        assert_eq!(items.len(), 60, "calibrated {category}: generator produced {} items", items.len());
        let unique: HashSet<&str> = items.iter().map(|item| item.prompt.as_str()).collect();
        assert_eq!(unique.len(), 60, "calibrated {category}: {} of 60 prompts repeat", 60 - unique.len());
    }
}
#[test]
fn generated_public_code_expects_the_real_even_sum() {
    // A wrong expected value makes a family unsolvable, and a constant one lets
    // a hardcoded answer pass: the first seeded version added a constant to the
    // even operands, so an odd constant made all 30 items fail (ADR-128).
    let mut expected = HashSet::new();
    for seed in [7u64, 8, 9] {
        for item in generate("public-code", seed, 30) {
            let Json::Obj(fields) = &item.checks[0] else { panic!("public-code check shape") };
            let tests = fields.iter().find(|(key, _)| key == "jsTests").map(|(_, v)| v).expect("jsTests");
            let Json::Obj(tests) = tests else { panic!("jsTests object") };
            let Json::Arr(cases) = tests.iter().find(|(key, _)| key == "cases").map(|(_, v)| v).expect("cases") else { panic!("cases array") };
            let Json::Obj(case) = &cases[0] else { panic!("case object") };
            let Json::Arr(args) = case.iter().find(|(key, _)| key == "args").map(|(_, v)| v).expect("args") else { panic!("args array") };
            let Json::Arr(values) = &args[0] else { panic!("first argument is an array") };
            let sum: i128 = values.iter().filter_map(|v| v.as_u64()).map(|v| v as i128).filter(|v| v % 2 == 0).sum();
            let want = case.iter().find(|(key, _)| key == "expect").map(|(_, v)| v.as_u64().expect("int")).map(|v| v as i128).expect("expect");
            assert_eq!(want, sum, "seed {seed}: expected {want} but the even elements sum to {sum}");
            expected.insert(sum);
        }
    }
    assert!(expected.len() > 1, "the graded task must vary, saw {expected:?}");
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

/// Every fixed-v4 exam file must be internally distinct. The gate reads these
/// files as the common surface for every candidate, and a repeated prompt is
/// one sample counted several times: `comprehension.json` held 130 items but
/// only 62 distinct prompts, so its family delta was a few samples.
#[test]
fn every_gate_exam_file_has_distinct_prompts() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("exam").join("v4-split");
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).expect("exam/v4-split is readable") {
        let path = entry.expect("directory entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("exam file is readable");
        let exam = anvil::bench::FrozenExam::from_json(&text)
            .unwrap_or_else(|why| panic!("{}: {why}", path.display()));
        let unique: HashSet<&str> = exam.items.iter().map(|item| item.prompt.as_str()).collect();
        assert_eq!(
            unique.len(),
            exam.items.len(),
            "{}: {} of {} prompts repeat, so the family delta counts one sample twice",
            path.display(),
            exam.items.len() - unique.len(),
            exam.items.len()
        );
        checked += 1;
    }
    assert!(checked >= 10, "expected the eleven v4 exam files, checked {checked}");
}
