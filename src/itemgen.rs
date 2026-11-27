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
        let a = next(&mut state) % 97 + 2;
        let b = next(&mut state) % 97 + 2;
        // Keep the subtraction non-negative: the item asks how many balls
        // remain, so the number removed must not exceed the starting total.
        let c = (next(&mut state) % (a + b).min(20)) + 1;
        let (prompt, checks) = match category {
            "reasoning" => match i % 3 {
                0 => (
                    format!("What is {a} * {b}? Reply with only the number."),
                    check("exact", &(a * b).to_string()),
                ),
                1 => (
                    format!("A box has {a} balls. {b} more are added, then {c} are removed. How many remain? Reply with only the number."),
                    check("exact", &(a + b - c).to_string()),
                ),
                _ => (
                    format!("Ann is taller than Ben. Ben is taller than Cid. Who is shortest? Reply with only the name."),
                    check("exact", "cid"),
                ),
            },
            "recall" | "context" => {
                let key = format!("TK-{seed}-{i}");
                let value = format!("v{}", next(&mut state) % 9999);
                let filler = if category == "context" {
                    "The pond is calm. The duck census is recorded below.\n".repeat(3)
                } else {
                    String::new()
                };
                (
                    format!("{filler}Note: {key} = {value}.\nQuestion: What is the value of {key}? Reply with only the value."),
                    check("exact", &value),
                )
            }
            "comprehension" | "code-comprehension" => {
                let time = format!("hour-{}", c);
                (
                    format!("Passage: The duck returned to the pond at {time}, after a long day.\nQuestion: When did the duck return? Reply with only the time."),
                    check("contains", &time),
                )
            }
            "coding" | "code" => {
                let name = format!("f{}_{}", i, seed);
                (
                    format!("Write a JavaScript function named {name} that takes a and b and returns their sum. Reply with code only."),
                    vec![
                        Json::Obj(vec![("contains".into(), Json::Str(format!("function {name}")))]),
                        Json::Obj(vec![("contains".into(), Json::Str("a + b".into()))]),
                    ],
                )
            }
            "code-long" => (
                format!("Write a JavaScript function named sum3_{i} that returns a + b + c. Reply with code only."),
                check("contains", "a + b + c"),
            ),
            "bugfix" => (
                "This function is wrong: function add(a,b){ return a - b; }\nFix it to return the sum. Reply with code only.".into(),
                check("contains", "a + b"),
            ),
            "bugfix-long" => (
                "This loop is wrong: for (let i=1; i<n; i++) sum+=i;\nFix it so it includes n. Reply with code only.".into(),
                check("contains", "i <= n"),
            ),
            "bugfix-repo" | "code-repo" => (
                format!("Repository snippet:\nfunction total(a,b){{ return a - b; }}\nFix total to return the sum. Reply with code only. Seed {seed}, item {i}."),
                check("contains", "a + b"),
            ),
            "public-code" => (
                format!("Write a JavaScript function named gcd_{i} that returns the greatest common divisor of a and b. Reply with code only."),
                check("contains", "return"),
            ),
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
