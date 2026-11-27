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
        let value = format!("mint-{n}");
        let (prompt, checks) = match category {
            "reasoning" => (
                format!("Item {key}: what is {a} * {b}? Reply with the number."),
                vec![Json::Obj(vec![
                    ("number".into(), Json::Int((a * b) as i128)),
                    ("tol".into(), Json::Int(0)),
                ])],
            ),
            "recall" | "context" => {
                let filler = if category == "context" {
                    "The pond is calm and the duck census is recorded below.\n".repeat(2)
                } else {
                    String::new()
                };
                (
                    format!("{filler}Note: {key} = {value}.\nQuestion: What is {key}? Reply with the value."),
                    check("contains", &value),
                )
            }
            "comprehension" | "code-comprehension" => (
                format!("Item {key}. Passage: At {time} the census counted {n} ducks on the pond.\nQuestion: How many ducks were counted? Reply with the number."),
                check("number", &n.to_string()),
            ),
            "bugfix" | "bugfix-long" | "bugfix-repo" | "code-repo" => {
                // Every item must be its own task: a repeated prompt is one
                // sample measured many times, and it flips a whole family at
                // once (ADR-113). The function name and the wrong operator vary
                // per index, and the check ignores spacing so `a + b` and
                // `a+b` both count as the fix.
                let wrong = ["*", "/", "-"][i % 3];
                (
                    format!("This function is wrong: function add{i}(a,b){{ return a {wrong} b; }}\nFix it to return the sum. Reply with code only."),
                    check("containsNormalized", "a+b"),
                )
            }
            "coding" | "code" | "code-long" | "public-code" => (
                format!("Write a JavaScript function named add{i} that takes a and b and returns their sum. Reply with code only."),
                check("contains", "a + b"),
            ),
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
