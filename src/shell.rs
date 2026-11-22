//! Imperative shell. The ONLY module allowed to touch files, args, stdout and
//! stderr. It translates edge bytes into core values, runs pure transitions, and
//! performs the effects the core returns.

use crate::json::Json;
use crate::state::{Effect, Workflow};
use crate::{metrics_from_json, judge, Metrics, Verdict};
use std::fs;
use std::process::Command;

#[cfg(windows)]
mod mmap {
    #![allow(non_snake_case, dead_code)]
    use std::ffi::c_void;
    use std::fs::File;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;

    #[link(name = "kernel32")]
    extern "C" {
        fn CreateFileMappingA(hFile: *mut c_void, lpAttributes: *mut c_void, flProtect: u32,
            dwMaximumSizeHigh: u32, dwMaximumSizeLow: u32, lpName: *const i8) -> *mut c_void;
        fn MapViewOfFile(hMapping: *mut c_void, dwDesiredAccess: u32, dwFileOffsetHigh: u32,
            dwFileOffsetLow: u32, dwNumberOfBytesToMap: usize) -> *mut c_void;
        fn UnmapViewOfFile(lpBaseAddress: *mut c_void) -> i32;
        fn CloseHandle(hObject: *mut c_void) -> i32;
    }

    pub struct Mmap {
        ptr: *mut c_void,
        map: *mut c_void,
        len: usize,
    }

    impl Mmap {
        pub fn open(path: &str) -> Result<Self, String> {
            let file = File::open(Path::new(path))
                .map_err(|e| format!("Why: cannot open {path:?}: {e}. Fix: check the GGUF path."))?;
            let len = file.metadata().map_err(|e| e.to_string())?.len() as usize;
            unsafe {
                let map = CreateFileMappingA(file.as_raw_handle() as *mut c_void,
                    std::ptr::null_mut(), 0x02, 0, 0, std::ptr::null());
                if map.is_null() {
                    return Err(format!("Why: CreateFileMapping failed for {path:?}. Fix: check file permissions."));
                }
                let ptr = MapViewOfFile(map, 0x04, 0, 0, 0);
                if ptr.is_null() {
                    CloseHandle(map);
                    return Err(format!("Why: MapViewOfFile failed for {path:?}. Fix: retry with a smaller file."));
                }
                Ok(Self { ptr, map, len })
            }
        }

        pub fn as_slice(&self) -> &[u8] {
            unsafe { std::slice::from_raw_parts(self.ptr as *const u8, self.len) }
        }
    }

    impl Drop for Mmap {
        fn drop(&mut self) {
            unsafe { UnmapViewOfFile(self.ptr); CloseHandle(self.map); }
        }
    }
}

#[cfg(not(windows))]
mod mmap {
    pub struct Mmap { bytes: Vec<u8> }
    impl Mmap {
        pub fn open(path: &str) -> Result<Self, String> {
            let bytes = std::fs::read(path)
                .map_err(|e| format!("Why: cannot read {path:?}: {e}. Fix: check the GGUF path."))?;
            Ok(Self { bytes })
        }
        pub fn as_slice(&self) -> &[u8] { &self.bytes }
    }
}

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
        Effect::WriteGguf { path, bytes } => {
            if let Err(e) = fs::write(&path, bytes) {
                eprintln!("Why: cannot write {path:?}: {e}. Fix: check the output directory.");
            } else {
                println!("Wrote edited GGUF: {path}");
            }
        }
        Effect::RunProbe { command } => {
            let output = if cfg!(windows) {
                Command::new("cmd").args(["/C", &command]).output()
            } else {
                Command::new("sh").args(["-c", &command]).output()
            };
            match output {
                Ok(out) => {
                    print!("{}", String::from_utf8_lossy(&out.stdout));
                    if !out.status.success() {
                        eprint!("{}", String::from_utf8_lossy(&out.stderr));
                        eprintln!("Why: probe command exited {:?}. Fix: inspect the probe and rerun.", out.status.code());
                    }
                }
                Err(e) => eprintln!("Why: probe could not start: {e}. Fix: check the command."),
            }
        }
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
            println!("  plan  --spec <f>                                validate a spec without model IO");
            println!("  edit  --spec <f> --gguf <f> --tensor <n> --out <f>   apply edits to a real GGUF (mmap at edge)");
            println!("  full  ... --probe '<cmd>' --base <f> --candidate <f>  edit, probe, judge in one state walk");
            println!("  judge --base <f> --candidate <f> [--control <f>]  print a verdict from saved metrics");
            println!("  run   --spec <f> --base <f> --candidate <f>       walk the saved-metrics state machine");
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
        Some("edit") => {
            let usage = "anvil edit --spec examples/spec.json --gguf model.gguf --tensor w --out edited.gguf";
            let spec_text = read_text(require(args, "--spec", usage)?)?;
            let gguf = require(args, "--gguf", usage)?;
            let tensor = require(args, "--tensor", usage)?;
            let out = require(args, "--out", usage)?.to_string();
            let mapped = mmap::Mmap::open(gguf)?;
            let (flow, effect) = Workflow::start(spec_text)
                .parse()?.validate(30)?.edit(mapped.as_slice(), tensor, out)?;
            perform(effect);
            println!("state: {}", flow.state_name());
            Ok(())
        }
        Some("full") => {
            let usage = "anvil full --spec <f> --gguf <f> --tensor <n> --out <f> --probe '<cmd>' --base <f> --candidate <f>";
            let spec_text = read_text(require(args, "--spec", usage)?)?;
            let mapped = mmap::Mmap::open(require(args, "--gguf", usage)?)?;
            let tensor = require(args, "--tensor", usage)?;
            let out = require(args, "--out", usage)?.to_string();
            let probe = require(args, "--probe", usage)?.to_string();
            let base = metrics(require(args, "--base", usage)?)?;
            let candidate = metrics(require(args, "--candidate", usage)?)?;
            let controls: Vec<Metrics> = many(args, "--control")
                .into_iter().map(metrics).collect::<Result<_, _>>()?;
            let (flow, effect) = Workflow::start(spec_text)
                .parse()?.validate(30)?.edit(mapped.as_slice(), tensor, out)?;
            perform(effect);
            let (flow, effect) = flow.probe(probe)?;
            perform(effect);
            let (flow, effect) = flow.measure(candidate, controls)?.judge(base, 0.0)?;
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
