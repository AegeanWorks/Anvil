//! Pure, seed-based item generator for confirmation runs.
//! Items generated here are meant to be unseen during tuning; only the shell
//! passes a human-chosen seed and uses them for a final measurement.

use crate::bench::ExamItem;
use crate::json::Json;

fn next(state: &mut u64) -> u64 {
    // splitmix64: a finalizing mixer whose low bits are as usable as its high
    // bits. A plain LCG was used here first, and its low bits cycle with a
    // short period, so `next(state) % 32` produced only about thirty distinct
    // values: the syllogism family could not reach 120 distinct prompts and
    // panicked inside the generator (ADR-137). Every caller masks a small
    // power of two, so a well-mixed word is required, not merely a long period.
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Draw a task until its prompt is new to this family. Grid formulas indexed by
/// the item number were a pure cyclic shift, so a different seed asked the same
/// questions in another order and a 30-step cycle capped the family at 30
/// distinct items (ADR-132). Seeded draws change which combination each item
/// gets, and the rejection keeps a 60-item family internally distinct.
fn first_unseen(
    state: &mut u64,
    seen: &[String],
    mut make: impl FnMut(&mut u64) -> Option<(String, Vec<Json>)>,
) -> (String, Vec<Json>) {
    let mut last: Option<(String, Vec<Json>)> = None;
    for _ in 0..512 {
        if let Some(candidate) = make(state) {
            if !seen.iter().any(|other| other == &candidate.0) {
                return candidate;
            }
            last = Some(candidate);
        }
    }
    // Space is ample for every family at 60 items (the smallest is 225 combos);
    // returning the last draw would repeat a prompt, so fail loudly instead of
    // silently counting one sample twice.
    let (prompt, _) = last.unwrap_or((String::new(), Vec::new()));
    panic!("could not draw a distinct item; last prompt was {prompt:?}");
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
/// Precomputed as literals: the old formatting path allocated a String on
/// every call (about five per generated item), while the 32 names are fixed.
fn syllogism_name(index: u64) -> &'static str {
    const NAMES: [&str; 32] = [
        "Aln", "Alra", "Almo", "Alli", "Bon", "Bora", "Bomo", "Boli",
        "Cyn", "Cyra", "Cymo", "Cyli", "Dan", "Dara", "Damo", "Dali",
        "Edn", "Edra", "Edmo", "Edli", "Fin", "Fira", "Fimo", "Fili",
        "Gun", "Gura", "Gumo", "Guli", "Han", "Hara", "Hamo", "Hali",
    ];
    NAMES[(index % 32) as usize]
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

/// Version of the generated item set. Bump this whenever task construction
/// changes in a way that changes which prompts a seed produces: a cached
/// baseline recorded under an older version describes different items, and the
/// screen must refuse to compare against it (ADR-135). It is written into every
/// probe-exam report so the comparison is checked, not assumed.
pub const GENERATOR_VERSION: &str = "generated-v4";

/// Generate `count` deterministic items for a category. Unknown categories
/// produce no items so a typo cannot silently become an empty exam.
pub fn generate(category: &str, seed: u64, count: usize) -> Vec<ExamItem> {
    let family = match rollup(category) { Some(f) => f, None => return Vec::new() };
    let mut state = seed ^ 0x9e3779b97f4a7c15;
    let mut items = Vec::with_capacity(count);
    let mut seen_prompts: Vec<String> = Vec::new();
    let words = RECALL_WORDS.len() as u64;
    let tag = seed % 1000;
    let names = ["first", "head", "startOf", "front", "lead", "begin"];
    let args = ["items", "list", "rows", "queue", "tasks", "pages"];
    for i in 0..count {
        let id = format!("{category}-{seed}-{i}");
        let idx = i as u64;
        // Every family draws its task from the seeded stream and rejects a
        // prompt this family already used. Two earlier designs failed here: an
        // index-only grid made a new seed replay the same thirty tasks
        // (ADR-127/-128), and a seeded shift over a grid only reordered the
        // same task set, so a "fresh" seed still measured the same questions.
        // Draws plus rejection give a 60-item family sixty distinct tasks whose
        // set changes with the seed (ADR-132).
        let (prompt, checks) = match category {
            "reasoning" => match i % 3 {
                0 => first_unseen(&mut state, &seen_prompts, |state| {
                    // A `number` check reads the value out of a sentence; an
                    // `exact` check scored 1 of 30 because the model answers
                    // "3 * 4 = 12" rather than "12". Operands stay small: with
                    // operands up to 97 the family measured 1 of 30.
                    let a = 2 + next(state) % 15;
                    let b = 2 + next(state) % 15;
                    Some((format!("What is {a} * {b}? Reply with only the number."),
                        check_number("number", (a * b) as i64)))
                }),
                1 => first_unseen(&mut state, &seen_prompts, |state| {
                    let a = 2 + next(state) % 15;
                    let b = 2 + next(state) % 15;
                    // Keep the subtraction non-negative: the item asks how many
                    // balls remain, so the number removed must not exceed the
                    // starting total.
                    let c = 1 + next(state) % (a + b).min(20);
                    Some((format!("A box has {a} balls. {b} more are added, then {c} are removed. How many remain? Reply with only the number."),
                        check_number("number", (a + b - c) as i64)))
                }),
                _ => first_unseen(&mut state, &seen_prompts, |state| {
                    let tall = next(state) % 32;
                    let mid = next(state) % 32;
                    let short = next(state) % 32;
                    if tall == mid || mid == short || tall == short { return None; }
                    Some((format!("{} is taller than {}. {} is taller than {}. Who is shortest? Reply with only the name.",
                            syllogism_name(tall), syllogism_name(mid), syllogism_name(mid), syllogism_name(short)),
                        check("containsNormalized", syllogism_name(short))))
                }),
            },
            "recall" | "context" => {
                // Two words, ask for the second, and for `context` the same
                // task behind a short filler paragraph. The previous key/value
                // form ("Note: TK-0 = mint-45") measured 0 of 30: the model
                // invents a value for a fabricated key, so the family sat at a
                // floor and could not detect a regression.
                let filler = if category == "context" {
                    "The pond is calm. The duck census is recorded below.\n"
                } else {
                    ""
                };
                first_unseen(&mut state, &seen_prompts, |state| {
                    let a = (next(state) % words) as usize;
                    let b = (next(state) % words) as usize;
                    if a == b { return None; }
                    let first = RECALL_WORDS[a];
                    let second = RECALL_WORDS[b];
                    Some((format!("{filler}Remember these two words: {first} and {second}. Question: which word came second? Reply with only the word."),
                        check("containsNormalized", second)))
                })
            }
            "comprehension" | "code-comprehension" => {
                // Two counts, so echoing the passage cannot pass: the answer is
                // the ducks, which is not the last number in the prompt. The
                // previous single-value form measured 30 of 30 because the
                // model simply repeated the time. The item key keeps the prompt
                // distinct; the numbers are drawn so the task varies too.
                let geese = 2 + next(&mut state) % 40;
                let hour = 1 + next(&mut state) % 12;
                let ducks = 10 + next(&mut state) % 90;
                (format!("Item TK-{i}. Passage: At {hour} pm the census counted {ducks} ducks and {geese} geese on the pond.\nQuestion: How many ducks were counted? Reply with the number."),
                    check_number("number", ducks as i64))
            }
            "coding" | "code" => {
                // Functional check with a task this model does not always get
                // right: summing two arguments measured 30 of 30, a ceiling
                // that cannot detect a change. Choosing the larger of two
                // measured about two thirds. The name carries the item and the
                // graded pair carries item and seed, so a hardcoded answer
                // cannot pass and every item is its own task.
                let entry = format!("maxOf{i}_{tag}");
                let x = 2 + ((idx * 3 + seed) % 9) as i128;
                let y = 2 + ((idx * 5 + seed / 9) % 9) as i128;
                let (x, y) = if x == y { (x, y + 1) } else { (x, y) };
                (format!("Write a JavaScript function named {entry} that returns the larger of a and b. Reply with code only."),
                    js_test_check(&entry, vec![Json::Int(x), Json::Int(y)], Json::Int(x.max(y))))
            }
            "code-long" => {
                // The largest of three: more work than a sum, and still checked
                // by executing the function rather than matching its text.
                let entry = format!("max3_{i}_{tag}");
                let x = 1 + ((idx * 3 + seed) % 7) as i128;
                let y = 1 + ((idx * 5 + seed / 7) % 7) as i128;
                let z = 1 + ((idx * 2 + seed / 49) % 7) as i128;
                (format!("Write a JavaScript function named {entry} that returns the largest of a, b and c. Reply with code only."),
                    js_test_check(&entry, vec![Json::Int(x), Json::Int(y), Json::Int(z)],
                        Json::Int(x.max(y).max(z))))
            }
            "bugfix" => first_unseen(&mut state, &seen_prompts, |state| {
                // A distinct repair per item. The previous version repeated one
                // prompt 30 times and graded a spacing-sensitive string, so one
                // sample became 30 and a formatting choice decided the family.
                let function = names[(next(state) % 6) as usize];
                let argument = args[(next(state) % 6) as usize];
                let bug = 1 + (next(state) % 9) as usize;
                Some((format!("function {function}({argument}){{ return {argument}[{bug}]; }}\nFix it so it returns the first item. Reply with code only."),
                    check("containsNormalized", &format!("{argument}[0]"))))
            }),
            "bugfix-long" => first_unseen(&mut state, &seen_prompts, |state| {
                // Off-by-one loop bound, varied by the accumulator, limit and
                // starting value so each item is its own task.
                let accumulator = ["sum", "total", "acc", "out", "s", "q"][(next(state) % 6) as usize];
                let limit = ["n", "count", "max", "end", "len", "top"][(next(state) % 6) as usize];
                let start = 1 + next(state) % 9;
                Some((format!("This loop is wrong: let {accumulator}=0; for (let i={start}; i<{limit}; i++) {accumulator}+=i;\nFix it so it includes {limit}. Reply with code only."),
                    check("containsNormalized", &format!("i<={limit}"))))
            }),
            "bugfix-repo" | "code-repo" => first_unseen(&mut state, &seen_prompts, |state| {
                // The same index-from-zero repair as `bugfix`, but presented as
                // a repository snippet and graded by executing the fixed
                // function. The earlier form asked for a sum inside a
                // multi-line snippet with a comment and measured 2 of 30, a
                // floor; the functional check also credits any correct shape.
                let function = names[(next(state) % 6) as usize];
                let argument = args[(next(state) % 6) as usize];
                let bug = 1 + (next(state) % 9) as usize;
                let head = 1 + (next(state) % 97) as i128;
                let tail = head + 1 + (next(state) % 5) as i128;
                Some((format!("Repository snippet:\n// src/collections.js\nfunction {function}({argument}) {{\n  return {argument}[{bug}];\n}}\nexport {{ {function} }};\nFix {function} so it returns the first item. Reply with code only."),
                    js_test_check(&function, vec![Json::Arr(vec![Json::Int(head), Json::Int(tail)])], Json::Int(head))))
            }),
            "public-code" => {
                // Functional check: the generated function is executed. The
                // previous check was `contains "return"`, which almost any code
                // answer satisfies. The array carries item and seed so the
                // graded task differs per item and per run, and the expected
                // value is the actual sum of its even elements: a first attempt
                // added a constant to the even operands, which is wrong
                // whenever the constant is odd and made the family 0 of 30.
                let entry = format!("sumEvens{i}_{tag}");
                let low = ((idx * 3 + seed) % 9) as i128;
                let high = ((idx * 5 + seed / 9) % 9) as i128;
                let values: Vec<i128> = vec![1 + low, 2 + high, 3 + low, 4 + high];
                let expect: i128 = values.iter().filter(|v| *v % 2 == 0).sum();
                (format!("Write a JavaScript function named {entry} that returns the sum of the even numbers in an array. Reply with code only."),
                    js_test_check(&entry, vec![Json::Arr(values.iter().map(|v| Json::Int(*v)).collect())], Json::Int(expect)))
            }
            _ => unreachable!(),
        };
        seen_prompts.push(prompt.clone());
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
                let pool = RECALL_WORDS.len() as u64;
                let first_index = (i as u64 + seed) % pool;
                let mut second_index = (first_index * 7 + seed % pool + (i as u64 / pool) * 13) % pool;
                if second_index == first_index { second_index = (second_index + 1) % pool; }
                let first = RECALL_WORDS[first_index as usize];
                let second = RECALL_WORDS[second_index as usize];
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
                let function = ["first", "head", "startOf", "front", "lead", "begin"][((i as u64 + seed) % 6) as usize];
                let argument = ["items", "list", "rows", "queue", "tasks", "pages"][((i as u64 / 6 + seed / 6) % 6) as usize];
                // The wrong index carries the item index: pairing function and
                // argument by i gave only six distinct repairs (ADR-132).
                let bug = 1 + (i as u64 % 5) as usize;
                (
                    format!("Item {i}. function {function}({argument}){{ return {argument}[{bug}]; }}\nFix it so it returns the first item. Reply with code only."),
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
                let low = ((i as u64 + seed) % 9) as i128;
                let high = ((i as u64 / 9 + seed / 9) % 9) as i128;
                let values: Vec<i128> = vec![1 + low, 2 + high, 3 + low, 4 + high];
                let expect: i128 = values.iter().filter(|v| *v % 2 == 0).sum();
                (
                    format!("Write a JavaScript function named {entry} that returns the sum of the even numbers in an array. Reply with code only."),
                    js_test_check(&entry, vec![Json::Arr(values.iter().map(|v| Json::Int(*v)).collect())], Json::Int(expect)),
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

#[cfg(test)]
mod tests {
    use super::syllogism_name;

    /// Pins all 32 names byte-for-byte, including modulo wrap for indices
    /// beyond 31. The generated-output fingerprints pin the same names as
    /// they appear in reasoning prompts and checks.
    #[test]
    fn syllogism_names_are_exactly_pinned() {
        const EXPECTED: [&str; 32] = [
            "Aln", "Alra", "Almo", "Alli", "Bon", "Bora", "Bomo", "Boli",
            "Cyn", "Cyra", "Cymo", "Cyli", "Dan", "Dara", "Damo", "Dali",
            "Edn", "Edra", "Edmo", "Edli", "Fin", "Fira", "Fimo", "Fili",
            "Gun", "Gura", "Gumo", "Guli", "Han", "Hara", "Hamo", "Hali",
        ];
        for (index, expected) in EXPECTED.iter().enumerate() {
            assert_eq!(syllogism_name(index as u64), *expected, "name {index}");
            assert_eq!(syllogism_name(index as u64 + 32), *expected, "wrapped name {index}");
        }
    }
}
