//! Rust-first grading for check types that do not require a JavaScript engine.
//! Semantics mirror probes/grade_checks.mjs; regex and JavaScript stay external.

use std::borrow::Cow;

use crate::json::Json;

const DIRECT_KEYS: [&str; 9] = [
    "exact", "contains", "containsNormalized", "number", "choice", "oneOf", "regex", "jsSyntax", "jsTests",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GradeKind {
    Exact,
    Contains,
    ContainsNormalized,
    Number,
    Choice,
    OneOf,
    Regex,
    JavaScript,
    Unknown,
}

fn direct_key(check: &Json) -> Option<&str> {
    DIRECT_KEYS.iter().copied().find(|key| check.get(key).is_some())
}

pub fn kind(check: &Json) -> GradeKind {
    let Some(key) = direct_key(check) else {
        return match check.get("type").and_then(Json::as_str) {
            Some("exact") => GradeKind::Exact,
            Some("contains") => GradeKind::Contains,
            Some("containsNormalized") => GradeKind::ContainsNormalized,
            Some("number") => GradeKind::Number,
            Some("choice") => GradeKind::Choice,
            Some("oneOf") => GradeKind::OneOf,
            Some("regex") => GradeKind::Regex,
            Some("jsSyntax" | "jsTests") => GradeKind::JavaScript,
            _ => GradeKind::Unknown,
        };
    };
    match key {
        "exact" => GradeKind::Exact,
        "contains" => GradeKind::Contains,
        "containsNormalized" => GradeKind::ContainsNormalized,
        "number" => GradeKind::Number,
        "choice" => GradeKind::Choice,
        "oneOf" => GradeKind::OneOf,
        "regex" => GradeKind::Regex,
        "jsSyntax" | "jsTests" => GradeKind::JavaScript,
        _ => GradeKind::Unknown,
    }
}

/// True when Node must evaluate this check to preserve JavaScript semantics.
pub fn requires_external(check: &Json) -> bool {
    match kind(check) {
        GradeKind::Regex | GradeKind::JavaScript => true,
        GradeKind::Exact | GradeKind::Contains | GradeKind::ContainsNormalized | GradeKind::Choice => {
            let key = direct_key(check).unwrap_or("value");
            !matches!(check.get(key), Some(Json::Str(_)))
        }
        GradeKind::Number => {
            let expected = if direct_key(check).is_some() {
                check.get("number").and_then(Json::as_f64)
            } else {
                check.get("value").and_then(Json::as_f64)
            };
            expected.is_none()
                || check.get("tol").map(|value| !matches!(value, Json::Null) && value.as_f64().is_none()).unwrap_or(false)
        }
        GradeKind::OneOf => {
            let values = if direct_key(check).is_some() {
                check.get("oneOf").and_then(Json::as_array)
            } else {
                check.get("values").and_then(Json::as_array)
            };
            values.map(|items| items.iter().any(|value| matches!(value, Json::Arr(_) | Json::Obj(_)))).unwrap_or(true)
        }
        GradeKind::Unknown => false,
    }
}

pub fn grade(checks: &[Json], answer: &str) -> (usize, usize) {
    // All three are pure functions of the answer, so compute them once per
    // call and share them across every check instead of once per check.
    let normalized_answer = normalized(answer);
    let squashed_answer = squash(answer);
    let cleaned_answer = cleaned(answer);
    let passed = checks.iter().filter(|check| {
        grade_one(check, answer, &normalized_answer, &squashed_answer, cleaned_answer.as_ref())
    }).count();
    (passed, checks.len())
}

fn grade_one(
    check: &Json,
    answer: &str,
    normalized_answer: &str,
    squashed_answer: &str,
    cleaned_answer: &str,
) -> bool {
    match kind(check) {
        GradeKind::Exact => {
            let key = direct_key(check).unwrap_or("value");
            // normalized() borrows when the expected text needs no case change.
            check.get(key).and_then(Json::as_str)
                .map(|expected| normalized_answer == normalized(expected).as_ref())
                .unwrap_or(false)
        }
        GradeKind::Contains => {
            let key = direct_key(check).unwrap_or("value");
            check.get(key).and_then(Json::as_str)
                .map(|needle| answer.contains(needle))
                .unwrap_or(false)
        }
        GradeKind::ContainsNormalized => {
            // Whitespace-insensitive, case-sensitive containment: `a + b`,
            // `a+b` and a line-wrapped form all match the same needle. Code
            // answers should not fail on spacing alone, and a repeated item
            // must not flip a whole family on one formatting choice.
            let key = direct_key(check).unwrap_or("value");
            check.get(key).and_then(Json::as_str)
                .map(|needle| contains_squashed(squashed_answer, needle))
                .unwrap_or(false)
        }
        GradeKind::Number => {
            let expected = if direct_key(check).is_some() {
                check.get("number").and_then(Json::as_f64)
            } else {
                check.get("value").and_then(Json::as_f64)
            };
            let tolerance = match check.get("tol") {
                None | Some(Json::Null) => 0.001,
                Some(value) => value.as_f64().unwrap_or(f64::NAN),
            };
            expected.zip(last_number_from_cleaned(cleaned_answer)).map(|(expected, actual)| {
                expected.is_finite() && tolerance.is_finite() && (actual - expected).abs() <= tolerance
            }).unwrap_or(false)
        }
        GradeKind::Choice => {
            let key = direct_key(check).unwrap_or("value");
            check.get(key).and_then(Json::as_str).map(|expected| {
                let trimmed = answer.trim();
                trimmed == expected || trimmed.split_whitespace().last() == Some(expected)
            }).unwrap_or(false)
        }
        GradeKind::OneOf => {
            let values = if direct_key(check).is_some() {
                check.get("oneOf").and_then(Json::as_array)
            } else {
                check.get("values").and_then(Json::as_array)
            };
            values.map(|items| items.iter().any(|value| {
                // js_string() borrows the Json::Str payload instead of cloning it.
                let text = js_string(value);
                answer.trim() == text.as_ref() || answer.contains(text.as_ref())
            })).unwrap_or(false)
        }
        GradeKind::Regex | GradeKind::JavaScript | GradeKind::Unknown => false,
    }
}

/// Trim and lowercase the answer/expected text. Borrow the original bytes when
/// every character is already its own lowercase form (the common case), and
/// allocate only when a real case change is needed. Rust lowercases per scalar,
/// so "no character changes" is exactly the condition that makes to_lowercase a
/// no-op; this keeps the Unicode mapping identical to the allocating version.
fn normalized(text: &str) -> Cow<'_, str> {
    let trimmed = text.trim();
    if trimmed.chars().all(|c| c.to_lowercase().eq(std::iter::once(c))) {
        Cow::Borrowed(trimmed)
    } else {
        Cow::Owned(trimmed.to_lowercase())
    }
}

/// Remove every ASCII and Unicode whitespace character so containment ignores
/// spacing and line wrapping while keeping case significant.
fn squash(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Equivalent to squashed_haystack.contains(squash(needle)) but never builds a
/// squashed needle. A needle with no whitespace is a plain substring search;
/// otherwise its non-whitespace scalars are walked against each char-aligned
/// start of the already-squashed haystack. Matching per scalar (not per byte)
/// keeps UTF-8 boundaries and the case-sensitive semantics unchanged.
fn contains_squashed(squashed_haystack: &str, needle: &str) -> bool {
    if !needle.chars().any(char::is_whitespace) {
        return squashed_haystack.contains(needle);
    }
    // A needle made entirely of whitespace squashes to "", contained in any string.
    let Some(first) = needle.chars().find(|c| !c.is_whitespace()) else {
        return true;
    };
    for (start, _) in squashed_haystack.char_indices() {
        let mut hay = squashed_haystack[start..].chars();
        if hay.next() == Some(first) {
            let mut rest = needle.chars().filter(|c| !c.is_whitespace()).skip(1);
            if rest.all(|expected| hay.next() == Some(expected)) {
                return true;
            }
        }
    }
    false
}

/// Strip commas for number parsing without allocating when there is no comma.
fn cleaned(text: &str) -> Cow<'_, str> {
    match text.find(',') {
        Some(_) => Cow::Owned(text.replace(',', "")),
        None => Cow::Borrowed(text),
    }
}

/// Render a oneOf value the way the JS grader does. Strings, null and nested
/// values borrow static or caller-owned bytes; only Bool/Int/Num need a fresh
/// String, so the common string case no longer clones on every check.
fn js_string(value: &Json) -> Cow<'_, str> {
    match value {
        Json::Str(text) => Cow::Borrowed(text.as_str()),
        Json::Bool(value) => Cow::Owned(value.to_string()),
        Json::Null => Cow::Borrowed("null"),
        Json::Int(value) => Cow::Owned(value.to_string()),
        Json::Num(value) => Cow::Owned(if value.is_finite() && value.fract() == 0.0 {
            format!("{value:.0}")
        } else {
            value.to_string()
        }),
        Json::Arr(_) | Json::Obj(_) => Cow::Borrowed(""),
    }
}

#[cfg(test)]
fn last_number(text: &str) -> Option<f64> {
    last_number_from_cleaned(cleaned(text).as_ref())
}

fn last_number_from_cleaned(cleaned: &str) -> Option<f64> {
    let bytes = cleaned.as_bytes();
    let mut index = 0usize;
    let mut last = None;
    while index < bytes.len() {
        let negative = bytes[index] == b'-';
        let digit_start = if negative { index + 1 } else { index };
        if digit_start >= bytes.len() || !bytes[digit_start].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        index = digit_start;
        while index < bytes.len() && bytes[index].is_ascii_digit() { index += 1; }
        if index < bytes.len() && bytes[index] == b'.' {
            let decimal_start = index + 1;
            let mut end = decimal_start;
            while end < bytes.len() && bytes[end].is_ascii_digit() { end += 1; }
            if end > decimal_start { index = end; }
        }
        if let Ok(value) = cleaned[start..index].parse::<f64>() { last = Some(value); }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checks(sources: &[&str]) -> Vec<Json> {
        sources.iter().map(|source| Json::parse(source).unwrap()).collect()
    }

    #[test]
    fn javascript_and_regex_require_external_fallback() {
        assert!(requires_external(&Json::parse(r#"{"regex":"x"}"#).unwrap()));
        assert!(requires_external(&Json::parse(r#"{"jsSyntax":true}"#).unwrap()));
        assert!(!requires_external(&Json::parse(r#"{"exact":"x"}"#).unwrap()));
    }

    #[test]
    fn numeric_parser_matches_javascript_regex_rules() {
        assert_eq!(last_number("value -1,234.50 and 7"), Some(7.0));
        assert_eq!(last_number("1.2.3"), Some(3.0));
        assert_eq!(last_number("1."), Some(1.0));
        assert_eq!(last_number("none"), None);
        assert_eq!(last_number("a 1,000,000.25 b"), Some(1000000.25));
    }

    #[test]
    fn mixed_checks_without_commas_pin_all_outcomes() {
        let checks = checks(&[
            r#"{"exact":"hello world a+b equals 42"}"#,
            r#"{"exact":"HELLO WORLD A+B EQUALS 42"}"#,
            r#"{"containsNormalized":"a+b"}"#,
            r#"{"containsNormalized":"A+B"}"#,
            r#"{"number":42}"#,
            r#"{"number":42,"tol":0.5}"#,
            r#"{"number":43,"tol":0.5}"#,
            r#"{"number":42,"tol":0}"#,
            r#"{"contains":"world"}"#,
            r#"{"choice":"42"}"#,
        ]);
        assert_eq!(grade(&checks, "Hello world A+B equals 42"), (8, 10));
    }

    #[test]
    fn mixed_checks_with_commas_pin_all_outcomes() {
        let checks = checks(&[
            r#"{"exact":"final 1,234.50 then 9,876"}"#,
            r#"{"containsNormalized":"then 9,876"}"#,
            r#"{"containsNormalized":"then 9,87 6"}"#,
            r#"{"number":9876}"#,
            r#"{"number":1234.5,"tol":0.001}"#,
            r#"{"contains":"1,234.50"}"#,
        ]);
        assert_eq!(grade(&checks, "Final 1,234.50 then 9,876"), (5, 6));
    }

    #[test]
    fn last_number_with_comma_uses_cleaned_answer() {
        let checks = checks(&[
            r#"{"number":1234.5,"tol":0.001}"#,
            r#"{"number":1234}"#,
            r#"{"number":1234.5,"tol":0}"#,
        ]);
        assert_eq!(grade(&checks, "a total of 1,234.50"), (2, 3));
    }

    #[test]
    fn unicode_whitespace_is_squashed_for_contains_normalized_not_exact() {
        let mut checks = checks(&[
            r#"{"containsNormalized":"A B C"}"#,
            r#"{"containsNormalized":"abc"}"#,
            r#"{"containsNormalized":"ABC"}"#,
            r#"{"exact":"A B C"}"#,
        ]);
        checks.push(Json::Obj(vec![(
            "exact".into(),
            Json::Str("A\u{00A0}B\u{2003}C".into()),
        )]));
        assert_eq!(grade(&checks, "A\u{00A0}B\u{2003}C"), (3, 5));
    }

    #[test]
    fn number_tolerance_edges_are_pinned() {
        let checks = checks(&[
            r#"{"number":10}"#,
            r#"{"number":10,"tol":0}"#,
            r#"{"number":10.0005,"tol":0.001}"#,
            r#"{"number":10.002,"tol":0.001}"#,
            r#"{"number":10,"tol":"bad"}"#,
            r#"{"number":"bad"}"#,
        ]);
        assert_eq!(grade(&checks, "10"), (3, 6));
    }

    // ---- Wave-4 failing-first parity oracle --------------------------------
    // These helpers reproduce the pre-wave-4, always-allocating semantics.
    // The parity tests below pin every outcome and every rendered string
    // against them, so a fast path that changes any result fails here. They
    // were written before the Cow/borrow rewrites and kept as a permanent gate.

    fn legacy_normalized(text: &str) -> String {
        text.trim().to_lowercase()
    }

    fn legacy_squash(text: &str) -> String {
        text.chars().filter(|c| !c.is_whitespace()).collect()
    }

    fn legacy_js_string(value: &Json) -> String {
        match value {
            Json::Str(text) => text.clone(),
            Json::Bool(value) => value.to_string(),
            Json::Null => "null".into(),
            Json::Int(value) => value.to_string(),
            Json::Num(value) => {
                if value.is_finite() && value.fract() == 0.0 {
                    format!("{value:.0}")
                } else {
                    value.to_string()
                }
            }
            Json::Arr(_) | Json::Obj(_) => String::new(),
        }
    }

    fn legacy_last_number(text: &str) -> Option<f64> {
        last_number_from_cleaned(&text.replace(',', ""))
    }

    fn legacy_grade_one(check: &Json, answer: &str) -> bool {
        match kind(check) {
            GradeKind::Exact => {
                let key = direct_key(check).unwrap_or("value");
                check.get(key).and_then(Json::as_str)
                    .map(|expected| legacy_normalized(answer) == legacy_normalized(expected))
                    .unwrap_or(false)
            }
            GradeKind::Contains => {
                let key = direct_key(check).unwrap_or("value");
                check.get(key).and_then(Json::as_str)
                    .map(|needle| answer.contains(needle))
                    .unwrap_or(false)
            }
            GradeKind::ContainsNormalized => {
                let key = direct_key(check).unwrap_or("value");
                check.get(key).and_then(Json::as_str)
                    .map(|needle| legacy_squash(answer).contains(&legacy_squash(needle)))
                    .unwrap_or(false)
            }
            GradeKind::Number => {
                let expected = if direct_key(check).is_some() {
                    check.get("number").and_then(Json::as_f64)
                } else {
                    check.get("value").and_then(Json::as_f64)
                };
                let tolerance = match check.get("tol") {
                    None | Some(Json::Null) => 0.001,
                    Some(value) => value.as_f64().unwrap_or(f64::NAN),
                };
                expected.zip(legacy_last_number(answer)).map(|(expected, actual)| {
                    expected.is_finite() && tolerance.is_finite() && (actual - expected).abs() <= tolerance
                }).unwrap_or(false)
            }
            GradeKind::Choice => {
                let key = direct_key(check).unwrap_or("value");
                check.get(key).and_then(Json::as_str).map(|expected| {
                    let trimmed = answer.trim();
                    trimmed == expected || trimmed.split_whitespace().last() == Some(expected)
                }).unwrap_or(false)
            }
            GradeKind::OneOf => {
                let values = if direct_key(check).is_some() {
                    check.get("oneOf").and_then(Json::as_array)
                } else {
                    check.get("values").and_then(Json::as_array)
                };
                values.map(|items| items.iter().any(|value| {
                    let text = legacy_js_string(value);
                    answer.trim() == text || answer.contains(&text)
                })).unwrap_or(false)
            }
            GradeKind::Regex | GradeKind::JavaScript | GradeKind::Unknown => false,
        }
    }

    fn legacy_grade(checks: &[Json], answer: &str) -> (usize, usize) {
        let passed = checks.iter().filter(|check| legacy_grade_one(check, answer)).count();
        (passed, checks.len())
    }

    fn exact(expected: &str) -> Json {
        Json::Obj(vec![("exact".into(), Json::Str(expected.into()))])
    }

    fn normalization_case() -> Vec<&'static str> {
        vec![
            "", " ", "  \t\n ", "abc", "ABC", " AbC ", "aB c",
            "Hello world A+B equals 42", "HELLO WORLD A+B EQUALS 42",
            "1,234.50", "42", "-7", "null", "true",
            "é", "É", "ÉCOLE", "école", "İ", "i", "I", "Σ", "ς", "σ", "ΣΣ",
            "straße", "STRASSE", "中文", "🙂", "a\u{00A0}b", "a\u{2003}b",
        ]
    }

    #[test]
    fn exact_borrowed_normalization_matches_allocating_oracle() {
        let texts = normalization_case();
        for text in &texts {
            assert_eq!(normalized(text).as_ref(), legacy_normalized(text), "normalize {text:?}");
        }
        for expected in &texts {
            for answer in &texts {
                let check = exact(expected);
                assert_eq!(
                    grade(&[check.clone()], answer),
                    legacy_grade(&[check], answer),
                    "exact expected={expected:?} answer={answer:?}"
                );
            }
        }
        // Indirect form: the borrowed fast path must keep case-insensitive equality.
        let indirect = Json::Obj(vec![
            ("type".into(), Json::Str("exact".into())),
            ("value".into(), Json::Str("Hello".into())),
        ]);
        assert_eq!(grade(&[indirect.clone()], " hello "), (1, 1));
        assert_eq!(grade(&[indirect.clone()], " hello "), legacy_grade(&[indirect], " hello "));
    }

    fn containment_case() -> Vec<&'static str> {
        vec![
            "", " ", "   ", "\t", "\n", "abc", "ABC", "a+b", "a + b", "A+B",
            "A B C", "A\u{00A0}B\u{2003}C", "return a + b;", "return a+b;",
            "return a * b;", "a\nb\tc", "é", "É", "é é", "İ", "i", "Σ", "ς",
            "🙂", "1,234.50", "1234.50", "then 9,876", "then 9,87 6",
        ]
    }

    #[test]
    fn contains_normalized_fast_path_matches_allocating_oracle() {
        let texts = containment_case();
        for answer in &texts {
            let squashed = squash(answer);
            for needle in &texts {
                let check = Json::Obj(vec![("containsNormalized".into(), Json::Str((*needle).into()))]);
                assert_eq!(
                    contains_squashed(&squashed, *needle),
                    legacy_squash(answer).contains(&legacy_squash(*needle)),
                    "containment answer={answer:?} needle={needle:?}"
                );
                assert_eq!(
                    grade(&[check.clone()], answer),
                    legacy_grade(&[check], answer),
                    "containsNormalized answer={answer:?} needle={needle:?}"
                );
            }
        }
        // Indirect form: spacing variants score, a different operator does not.
        let indirect = Json::Obj(vec![
            ("type".into(), Json::Str("containsNormalized".into())),
            ("value".into(), Json::Str("a+b".into())),
        ]);
        assert_eq!(grade(&[indirect.clone()], "return a + b;"), (1, 1));
        assert_eq!(grade(&[indirect.clone()], "return a+b;"), (1, 1));
        assert_eq!(grade(&[indirect.clone()], "return a * b;"), (0, 1));
        assert_eq!(grade(&[indirect.clone()], "return a + b;"), legacy_grade(&[indirect], "return a + b;"));
    }

    fn one_of_values() -> Vec<Json> {
        vec![
            Json::Str(String::new()),
            Json::Str("red".into()),
            Json::Str("BLUE".into()),
            Json::Str("é".into()),
            Json::Str("42".into()),
            Json::Str("null".into()),
            Json::Str("true".into()),
            Json::Str(" return a + b; ".into()),
            Json::Bool(true),
            Json::Bool(false),
            Json::Int(0),
            Json::Int(-1),
            Json::Int(42),
            Json::Int(i128::MAX),
            Json::Int(i128::MIN),
            Json::Num(0.0),
            Json::Num(-0.25),
            Json::Num(1.5),
            Json::Num(42.0),
            Json::Num(1e20),
            Json::Num(1e-7),
            Json::Num(f64::NAN),
            Json::Num(f64::INFINITY),
            Json::Num(f64::NEG_INFINITY),
            Json::Null,
            Json::Arr(vec![]),
            Json::Arr(vec![Json::Int(1)]),
            Json::Obj(vec![]),
            Json::Obj(vec![("k".into(), Json::Bool(false))]),
        ]
    }

    #[test]
    fn one_of_borrowed_strings_match_allocating_oracle() {
        let values = one_of_values();
        for value in &values {
            assert_eq!(js_string(value).as_ref(), legacy_js_string(value), "js_string {value:?}");
        }
        let answers = [
            "", " ", "red", "RED", "blue", "BLUE", " the answer is blue ", "é", "É",
            "42", "answer 42", "0", "-1", "true", "false", "null", "1.5", "-0.25",
            "1e20", "100000000000000000000", "NaN", "inf", "-inf", "k", "[]", "{}",
            "return a + b;", "return a+b;",
        ];
        for value in &values {
            for answer in answers {
                let check = Json::Obj(vec![("oneOf".into(), Json::Arr(vec![value.clone()]))]);
                assert_eq!(
                    grade(&[check.clone()], answer),
                    legacy_grade(&[check], answer),
                    "oneOf value={value:?} answer={answer:?}"
                );
            }
        }
        // The indirect type/values form must render every variant identically.
        let indirect = Json::Obj(vec![
            ("type".into(), Json::Str("oneOf".into())),
            ("values".into(), Json::Arr(vec![
                Json::Bool(true), Json::Int(42), Json::Num(1.5), Json::Null,
                Json::Str("blue".into()), Json::Arr(vec![]),
            ])),
        ]);
        for answer in ["blue", "true", "42", "1.5", "null", ""] {
            assert_eq!(grade(&[indirect.clone()], answer), legacy_grade(&[indirect.clone()], answer), "answer={answer:?}");
        }
        assert_eq!(grade(&[indirect.clone()], "the answer is blue"), (1, 1));
    }

    #[test]
    fn mixed_checklist_parity_pins_every_kind_together() {
        let mut checks = checks(&[
            r#"{"exact":"hello world a+b equals 42"}"#,
            r#"{"exact":"HELLO WORLD A+B EQUALS 42"}"#,
            r#"{"contains":"a+b"}"#,
            r#"{"containsNormalized":"a + b"}"#,
            r#"{"containsNormalized":"A+B"}"#,
            r#"{"number":42,"tol":0.5}"#,
            r#"{"number":43,"tol":0.5}"#,
            r#"{"choice":"42"}"#,
            r#"{"oneOf":["red",42,true,null,1.5]}"#,
            r#"{"oneOf":["ÉCOLE",-7,false]}"#,
            r#"{"regex":"x"}"#,
            r#"{"jsSyntax":true}"#,
            r#"{"unknown":"x"}"#,
        ]);
        checks.push(Json::Obj(vec![
            ("type".into(), Json::Str("oneOf".into())),
            ("values".into(), Json::Arr(vec![Json::Str("🙂".into()), Json::Null])),
        ]));
        for answer in [
            "Hello world A+B equals 42", "HELLO WORLD A+B EQUALS 42",
            "hello   world   a+b equals 42", "", "é",
            "the answer is blue, red and 42", "a total of 1,234.50 then 9,876",
            "🙂", " x ",
        ] {
            assert_eq!(grade(&checks, answer), legacy_grade(&checks, answer), "answer={answer:?}");
        }
        assert_eq!(grade(&checks, "Hello world A+B equals 42"), (6, 14));
    }

    #[test]
    fn oracle_pins_behavior_a_naive_borrow_would_break() {
        // The oracle is failing-first: these non-trivial outcomes differ from
        // what a fast path that simply borrowed raw input would produce.
        let answer = " X \t";
        assert_eq!(legacy_normalized(answer), "x");
        assert_ne!(answer, legacy_normalized(answer).as_str());
        assert_eq!(grade(&[exact("x")], answer), (1, 1));
        assert_eq!(legacy_squash("a \u{00A0} b"), "ab");
        assert_ne!("a \u{00A0} b", legacy_squash("a \u{00A0} b").as_str());
        assert_eq!(legacy_js_string(&Json::Str(" x ".into())), " x ");
    }
}
