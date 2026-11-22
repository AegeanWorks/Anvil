use anvil::bench::{aggregate_probe, aggregate_timings};
use anvil::harness::{evaluate_checks, parse_probe_output};
use anvil::json::Json;

fn checks(text: &str) -> Vec<Json> {
    match Json::parse(text).unwrap() {
        Json::Arr(values) => values,
        _ => panic!("expected check array"),
    }
}

#[test]
fn item_checks_are_evaluated_from_actual_text() {
    let c = checks(r#"[{"exact":"yes"},{"contains":"42"},{"number":7,"tol":0.5},{"choice":"a"}]"#);
    let (passed, total) = evaluate_checks(&c, "yes value 42 -> 7.2 and a");
    assert_eq!((passed, total), (3, 4), "choice is case-sensitive");
    assert_eq!(evaluate_checks(&c, "no"), (0, 4));
}

#[test]
fn probe_output_can_be_json_or_raw_text() {
    let (text, speed) = parse_probe_output(r#"{"text":"paris","tok_s":12.5}"#).unwrap();
    assert_eq!(text, "paris");
    assert_eq!(speed, Some(12.5));
    let (text, speed) = parse_probe_output("plain answer").unwrap();
    assert_eq!(text, "plain answer");
    assert_eq!(speed, None);
    assert!(parse_probe_output(r#"{"tok_s":2}"#).is_err(), "text is required");
}

#[test]
fn aggregation_uses_real_counts_and_median_speed() {
    let (passed, total, tok_s) = aggregate_probe(&[(1, 1, Some(10.0)), (0, 1, Some(20.0)), (1, 1, None)]);
    assert_eq!((passed, total), (2, 3));
    assert_eq!(tok_s, 15.0, "median of measured speeds only");
    assert_eq!(aggregate_probe(&[]), (0, 0, 0.0));
}

#[test]
fn shell_timings_are_an_independent_speed_signal() {
    let (median_ms, items_per_sec) = aggregate_timings(&[10.0, 20.0, f64::NAN, -1.0]);
    assert_eq!(median_ms, 15.0, "NAN and negative durations must be discarded");
    assert_eq!(items_per_sec, 1000.0 / 15.0);
    assert_eq!(aggregate_timings(&[]), (0.0, 0.0), "no data must fail closed to zero");
}
