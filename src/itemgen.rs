//! Pure, seed-based item generator for confirmation runs.
//! Items generated here are meant to be unseen during tuning; only the shell
//! passes a human-chosen seed and uses them for a final measurement.

use crate::bench::ExamItem;
use crate::json::Json;

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    *state
}

fn check(key: &str, value: &str) -> Vec<Json> {
    vec![Json::Obj(vec![(key.to_string(), Json::Str(value.to_string()))])]
}

fn check_number(key: &str, value: i64) -> Vec<Json> {
    vec![Json::Obj(vec![(key.to_string(), Json::Int(value as i128))])]
}

/// Words for the calibrated recall family. Two words are shown and the second
/// is asked for: measured at 3 of 6 distinct prompts, a genuine mix. A larger
/// pool keeps 30 items distinct without an inert item label.
const RECALL_WORDS: [&str; 30] = [
    "amber", "basil", "cedar", "delta", "ember", "frost", "garnet", "hazel", "indigo", "juniper",
    "kelp", "lilac", "maple", "nickel", "onyx", "pearl", "quartz", "rose", "slate", "topaz",
    "umber", "violet", "walnut", "xenon", "yarrow", "zephyr", "alder", "birch", "cobalt", "dune",
];

fn js_test_check(entry: &str, args: Vec<Json>, expect: Json) -> Vec<Json> {
    // A functional check: the generated function is executed, so any correct
    // implementation counts. Text matching would reject correct code written
    // in a different shape.
    vec![Json::Obj(vec![(
        "jsTests".into(),
        Json::Obj(vec![
            ("entry".into(), Json::Str(entry.to_string())),
            ("cases".into(), Json::Arr(vec![Json::Obj(vec![
                ("args".into(), Json::Arr(args)),
                ("expect".into(), expect),
            ])])),
        ]),
    )])]
}

/// One of 32 distinct names, so an item index maps to a unique syllogism.
fn syllogism_name(index: u64) -> String {
    const PREFIX: [&str; 8] = ["Al", "Bo", "Cy", "Da", "Ed", "Fi", "Gu", "Ha"];
    const SUFFIX: [&str; 4] = ["n", "ra", "mo", "li"];
    let index = (index % 32) as usize;
    format!("{}{}", PREFIX[index / 4], SUFFIX[index % 4])
}

fn rollup(category: &str) -> Option<&'static str> {
    match category {
        "reasoning" => Some("reasoning"),
        "recall" | "context" => Some("recall"),
        "comprehension" | "code-comprehension" => Some("comprehension"),
        "coding" | "code" | "code-long" | "code-repo" | "bugfix" | "bugfix-long"
        | "bugfix-repo" | "public-code" => Some("coding"),
        _ => None,
    }
}

/// Generate `count` deterministic items for a category. Unknown categories
/// produce no items so a typo cannot silently become an empty exam.
pub fn generate(category: &str, seed: u64, count: usize) -> Vec<ExamItem> {
    let family = match rollup(category) { Some(f) => f, None => return Vec::new() };
    let mut state = seed ^ 0x9e3779b97f4a7c15;
    let mut items = Vec::with_capacity(count);
    for i in 0..count {
        let id = format!("{category}-{seed}-{i}");
        // The operands are index-derived, not drawn: a random draw can repeat,
        // and a repeated arithmetic prompt is one sample counted twice in a
        // family that is supposed to hold `count` distinct tasks. Stepping by
        // 3 and 7 modulo 17 keeps every (a,b) pair distinct for 30 items and
        // keeps the products inside this model's range: with operands up to 97
        // the family measured 1 of 30, a floor that can never detect a change.
        let a = (i as u64 * 3 + seed % 17) % 17 + 2;
        let b = (i as u64 * 7 + (seed >> 8) % 19) % 17 + 2;
        // Keep the subtraction non-negative: the item asks how many balls
        // remain, so the number removed must not exceed the starting total.
        let c = (next(&mut state) % (a + b).min(20)) + 1;
        let (prompt, checks) = match category {
            "reasoning" => match i % 3 {
                0 => (
                    format!("What is {a} * {b}? Reply with only the number."),
                    // A `number` check reads the value out of a sentence; an
                    // `exact` check scored 1 of 30 because the model answers
                    // "3 * 4 = 12" rather than "12".
                    check_number("number", (a * b) as i64),
                ),
                1 => (
                    format!("A box has {a} balls. {b} more are added, then {c} are removed. How many remain? Reply with only the number."),
                    check_number("number", (a + b - c) as i64),
                ),
                _ => {
                    // A syllogism whose three names are derived from the item
                    // index: step 3 modulo 32 is coprime to 32, so the triple is
                    // unique for 30 items. An earlier version drew from an
                    // 8-name pool and repeated a prompt once per 24 items.
                    let tall = syllogism_name(i as u64 * 3);
                    let mid = syllogism_name(i as u64 * 3 + 1);
                    let short = syllogism_name(i as u64 * 3 + 2);
                    (
                        format!("{tall} is taller than {mid}. {mid} is taller than {short}. Who is shortest? Reply with only the name."),
                        check("containsNormalized", &short),
                    )
                }
            },
            "recall" | "context" => {
                // Two words, ask for the second, and for `context` the same
                // task behind a short filler paragraph. The previous key/value
                // form ("Note: TK-0 = mint-45") measured 0 of 30: the model
                // invents a value for a fabricated key, so the family sat at a
                // floor and could not detect a regression.
                let first = RECALL_WORDS[i % RECALL_WORDS.len()];
                let second = RECALL_WORDS[(i * 7 + 3) % RECALL_WORDS.len()];
                let filler = if category == "context" {
                    "The pond is calm. The duck census is recorded below.\n"
                } else {
                    ""
                };
                (
                    format!("{filler}Remember these two words: {first} and {second}. Question: which word came second? Reply with only the word."),
                    check("containsNormalized", second),
                )
            }
            "comprehension" | "code-comprehension" => {
                // Two counts, so echoing the passage cannot pass: the answer is
                // the ducks, which is not the last number in the prompt. The
                // previous single-value form measured 30 of 30 because the
                // model simply repeated the time. The item key is prefixed for
                // the same reason the calibrated family uses one: it keeps the
                // prompt distinct without changing the task.
                let geese = (i as u64 * 11 + seed % 23) % 40 + 2;
                let hour = 1 + (i as u64 * 7 + seed % 11) % 12;
                let ducks = (i as u64 * 5 + seed % 29) % 90 + 10;
                (
                    format!("Item TK-{i}. Passage: At {hour} pm the census counted {ducks} ducks and {geese} geese on the pond.\nQuestion: How many ducks were counted? Reply with the number."),
                    check_number("number", ducks as i64),
                )
            }
            "coding" | "code" => {
                // Functional check with a task this model does not always get
                // right: summing two arguments measured 30 of 30, a ceiling
                // that cannot detect a change. Choosing the larger of two
                // measured about two thirds.
                let entry = format!("maxOf{i}");
                (
                    format!("Write a JavaScript function named {entry} that returns the larger of a and b. Reply with code only."),
                    js_test_check(&entry, vec![Json::Int(2), Json::Int(3)], Json::Int(3)),
                )
            }
            "code-long" => {
                // The largest of three: more work than a sum, and still checked
                // by executing the function rather than matching its text.
                let entry = format!("max3_{i}");
                (
                    format!("Write a JavaScript function named {entry} that returns the largest of a, b and c. Reply with code only."),
                    js_test_check(&entry, vec![Json::Int(1), Json::Int(5), Json::Int(3)], Json::Int(5)),
                )
            }
            "bugfix" => {
                // A distinct repair per item. The previous version repeated one
                // prompt 30 times and graded a spacing-sensitive string, so one
                // sample became 30 and a formatting choice decided the family.
                let function = ["first", "head", "startOf", "front", "lead", "begin"][i % 6];
                let argument = ["items", "list", "rows", "queue", "tasks", "pages"][(i / 6) % 6];
                (
                    format!("function {function}({argument}){{ return {argument}[1]; }}\nFix it so it returns the first item. Reply with code only."),
                    check("containsNormalized", &format!("{argument}[0]")),
                )
            }
            "bugfix-long" => {
                // Off-by-one loop bound, varied by the accumulator and limit
                // names so each item is its own task.
                let accumulator = ["sum", "total", "acc", "out", "s", "q"][i % 6];
                let limit = ["n", "count", "max", "end", "len", "top"][(i / 6) % 6];
                (
                    format!("This loop is wrong: let {accumulator}=0; for (let i=1; i<{limit}; i++) {accumulator}+=i;\nFix it so it includes {limit}. Reply with code only."),
                    check("containsNormalized", &format!("i<={limit}")),
                )
            }
            "bugfix-repo" | "code-repo" => {
                // The same index-from-zero repair as `bugfix`, but presented as
                // a repository snippet and graded by executing the fixed
                // function. The earlier form asked for a sum inside a
                // multi-line snippet with a comment and measured 2 of 30, a
                // floor; the functional check also credits any correct shape.
                let function = ["first", "head", "startOf", "front", "lead", "begin"][i % 6];
                let argument = ["items", "list", "rows", "queue", "tasks", "pages"][(i / 6) % 6];
                (
                    format!("Repository snippet:\n// src/collections.js\nfunction {function}({argument}) {{\n  return {argument}[1];\n}}\nexport {{ {function} }};\nFix {function} so it returns the first item. Reply with code only."),
                    js_test_check(&function, vec![Json::Arr(vec![Json::Int(7), Json::Int(8)])], Json::Int(7)),
                )
            }
            "public-code" => {
                // Functional check: the generated function is executed. The
                // previous check was `contains "return"`, which almost any code
                // answer satisfies.
                let entry = format!("sumEvens{i}");
                (
                    format!("Write a JavaScript function named {entry} that returns the sum of the even numbers in an array. Reply with code only."),
                    js_test_check(&entry, vec![Json::Arr(vec![Json::Int(1), Json::Int(2), Json::Int(3), Json::Int(4)])], Json::Int(6)),
                )
            }
            _ => unreachable!(),
        };
        items.push(ExamItem {
            id, family: family.to_string(), category: category.to_string(), prompt, checks,
        });
    }
    items
}

/// Calibrated generator for small local models. It keeps the same pure, seeded
/// contract as `generate`, but asks for short answers and grades them with
/// `number`/`contains` checks instead of whole-string `exact`. A 135M model
/// often states the right value inside a sentence; strict exact checks scored
/// those items zero for every candidate, which made comparison impossible.
/// These items are fixed by seed and are used identically for every arm.
pub fn generate_calibrated(category: &str, seed: u64, count: usize) -> Vec<ExamItem> {
    let family = match rollup(category) { Some(f) => f, None => return Vec::new() };
    let mut state = seed ^ 0x51ed270b3a6c9f13;
    let mut items = Vec::with_capacity(count);
    for i in 0..count {
        let a = next(&mut state) % 19 + 2;
        let b = next(&mut state) % 19 + 2;
        let n = next(&mut state) % 90 + 10;
        let hour = next(&mut state) % 12 + 1;
        let time = format!("{hour} pm");
        let key = format!("TK-{i}");
        let (prompt, checks) = match category {
            "reasoning" => (
                format!("Item {key}: what is {a} * {b}? Reply with the number."),
                vec![Json::Obj(vec![
                    ("number".into(), Json::Int((a * b) as i128)),
                    ("tol".into(), Json::Int(0)),
                ])],
            ),
            "recall" => {
                // Two distinct words per item from a 30-word pool, so all 30
                // items are different without an inert label.
                let first = RECALL_WORDS[i % RECALL_WORDS.len()];
                let second = RECALL_WORDS[(i * 7 + 3) % RECALL_WORDS.len()];
                (
                    format!("Remember these two words: {first} and {second}. Question: which word came second? Reply with only the word."),
                    check("containsNormalized", second),
                )
            }
            "context" => {
                // Two steps with small numbers, scored by the last number in the
                // reply: measured at 3 of 10 distinct prompts. Three steps made
                // the model ramble extra steps and end on a wrong number, and a
                // three-digit starting value was failed nearly always.
                let start = next(&mut state) % 8 + 5;
                let added = next(&mut state) % 3 + 4;
                let removed = next(&mut state) % 5 + 2;
                let answer = start + added - removed;
                let name = ["Sam", "Mia", "Lee", "Ana", "Tom", "Ivy"][i % 6];
                let thing = ["apples", "pens", "cards", "pears", "coins", "stamps"][(i / 6) % 6];
                (
                    format!("{name} has {start} {thing}. {name} buys {added} more, then gives {removed} away. How many {thing} does {name} have now? Reply with only the number."),
                    check_number("number", answer as i64),
                )
            }
            "comprehension" | "code-comprehension" => {
                // Two counts so a copied passage fails: the last number in the
                // answer would be the geese, not the ducks that were asked for.
                let geese = next(&mut state) % 40 + 2;
                (
                    format!("Item {key}. At {time} the census counted {n} ducks and {geese} geese on the pond.\nQuestion: How many ducks were counted? Reply with the number."),
                    check_number("number", n as i64),
                )
            }
            "bugfix" | "bugfix-long" | "bugfix-repo" | "code-repo" => {
                // Off-by-one indexing with varying names: measured at 4 of 6
                // distinct prompts, unlike `return a - b` which the model
                // copies back unchanged.
                let function = ["first", "head", "startOf", "front", "lead", "begin"][i % 6];
                let argument = ["items", "list", "rows", "queue", "tasks", "pages"][i % 6];
                (
                    format!("Item {i}. function {function}({argument}){{ return {argument}[1]; }}\nFix it so it returns the first item. Reply with code only."),
                    check("containsNormalized", &format!("{argument}[0]")),
                )
            }
            "coding" | "code" | "code-long" | "public-code" => {
                // Functional scoring: the generated function is executed. The
                // even-index / odd-index mix measured 28 of 30, so this family
                // is a single task with a real ceiling in reach: the model
                // produced correct loop code far more often than the two-prompt
                // sample suggested, and the functional check credits any shape.
                let entry = format!("sumEvens{i}");
                (
                    format!("Write a JavaScript function named {entry} that returns the sum of the even numbers in an array. Reply with code only."),
                    js_test_check(&entry, vec![Json::Arr(vec![Json::Int(1), Json::Int(2), Json::Int(3), Json::Int(4)])], Json::Int(6)),
                )
            }
            _ => unreachable!(),
        };
        items.push(ExamItem {
            id: format!("cal-{category}-{seed}-{i}"),
            family: family.to_string(),
            category: category.to_string(),
            prompt,
            checks,
        });
    }
    items
}
