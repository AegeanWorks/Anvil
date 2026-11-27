//! Rust-first grading for check types that do not require a JavaScript engine.
//! Semantics mirror probes/grade_checks.mjs; regex and JavaScript stay external.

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
    let passed = checks.iter().filter(|check| grade_one(check, answer)).count();
    (passed, checks.len())
}

fn grade_one(check: &Json, answer: &str) -> bool {
    match kind(check) {
        GradeKind::Exact => {
            let key = direct_key(check).unwrap_or("value");
            check.get(key).and_then(Json::as_str)
                .map(|expected| normalized(answer) == normalized(expected))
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
            check.get(key).and_then(Json::as_str).map(|needle| {
                squash(answer).contains(&squash(needle))
            }).unwrap_or(false)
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
            expected.zip(last_number(answer)).map(|(expected, actual)| {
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
                let text = js_string(value);
                answer.trim() == text || answer.contains(&text)
            })).unwrap_or(false)
        }
        GradeKind::Regex | GradeKind::JavaScript | GradeKind::Unknown => false,
    }
}

fn normalized(text: &str) -> String {
    text.trim().to_lowercase()
}

/// Remove every ASCII and Unicode whitespace character so containment ignores
/// spacing and line wrapping while keeping case significant.
fn squash(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

fn js_string(value: &Json) -> String {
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

fn last_number(text: &str) -> Option<f64> {
    let cleaned = text.replace(',', "");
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
    }
}
