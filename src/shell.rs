//! Imperative shell. The ONLY module allowed to touch files, args, stdout and
//! stderr. It translates edge bytes into core values, runs pure transitions, and
//! performs the effects the core returns.

use crate::json::Json;
use crate::state::{Effect, Workflow};
use crate::{metrics_from_json, judge, Metrics, Verdict};
use std::fs;

pub fn read_text(path: &str) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| {
        format!("Why: cannot read {path:?}: {e}. Fix: check the path from the project root.")
    })
}

fn json_from_path(path: &str) -> Result<Json, String> {
    Json::parse(&read_text(path)?)
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn many<'a>(args: &'a [String], name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    for (i, a) in args.iter().enumerate() {
        if a == name {
            if let Some(v) = args.get(i + 1) { out.push(v.as_str()); }
        }
    }
    out
}

fn perform(effect: Effect) {
    match effect {
        Effect::Print(text) => println!("{text}"),
    }
}

fn require<'a>(args: &'a [String], name: &'a str, usage: &str) -> Result<&'a str, String> {
    flag(args, name).ok_or_else(|| format!("Why: {name} is required. Fix: {usage}"))
}

fn metrics(path: &str) -> Result<Metrics, String> {
    metrics_from_json(&json_from_path(path)?)
}

pub fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        None | Some("help") | Some("--help") | Some("-h") => {
            println!("anvil — fast manual weight editing (functional core, imperative shell)");
            println!("commands:");
            println!("  plan  --spec <file.json>                         validate a spec without model IO");
            println!("  judge --base <f> --candidate <f> [--control <f>]  print a verdict from saved metrics");
            println!("  run   --spec <f> --base <f> --candidate <f>       walk the full state machine");
            Ok(())
        }
        Some("plan") => {
            let usage = "anvil plan --spec examples/spec.json";
            let path = require(args, "--spec", usage)?;
            let text = read_text(path)?;
            let (flow, effect) = Workflow::start(text)
                .parse()?
                .validate(30)?
                .apply()?;
            perform(effect);
            println!("state: {}", flow.state_name());
            Ok(())
        }
        Some("judge") => {
            let usage = "anvil judge --base examples/metrics_base.json --candidate examples/metrics_win.json";
            let base = metrics(require(args, "--base", usage)?)?;
            let candidate = metrics(require(args, "--candidate", usage)?)?;
            let controls: Vec<Metrics> = many(args, "--control")
                .into_iter().map(metrics).collect::<Result<_, _>>()?;
            let verdict = judge(base, candidate, &controls, 0.0);
            println!("{verdict:?} q/s {:.3}", candidate.quality_per_sec());
            Ok(())
        }
        Some("run") => {
            let usage = "anvil run --spec examples/spec.json --base <f> --candidate <f> [--control <f>]";
            let spec_text = read_text(require(args, "--spec", usage)?)?;
            let base = metrics(require(args, "--base", usage)?)?;
            let candidate = metrics(require(args, "--candidate", usage)?)?;
            let controls: Vec<Metrics> = many(args, "--control")
                .into_iter().map(metrics).collect::<Result<_, _>>()?;
            let (flow, effect) = Workflow::start(spec_text).parse()?.validate(30)?.apply()?;
            perform(effect);
            let (flow, effect) = flow.measure(candidate, controls)?.judge(base, 0.0)?;
            perform(effect);
            println!("state: {}", flow.state_name());
            Ok(())
        }
        Some(other) => Err(format!(
            "Why: unknown command {other:?}. Fix: run `anvil help` for the three commands."
        )),
    }
}

pub fn verdict_line(v: Verdict) -> String {
    format!("{v:?}")
}
