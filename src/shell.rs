//! Imperative shell. The ONLY module allowed to touch files, args, stdout and
//! stderr. It translates edge bytes into core values, runs pure transitions, and
//! performs the effects the core returns.

use crate::analyst::{
    feedback_from_delta, feedback_text, feedback_text_with_wall, retirement_text, spec_text,
};
use crate::baseline::{BaselineCache, BaselineContext, BaselineExam, Fingerprint};
use crate::bench::{
    aggregate_probe, aggregate_timings, arm_text, compare_arms, delta_json, delta_text, parse_delta,
    Arm, ExamItem, FrozenExam,
};
use crate::itemgen::{generate, generate_calibrated, GENERATOR_VERSION};
use crate::harness::{
    article_claims, confirm_wall, control_indices, evaluate_checks, freeze, gens_from_json,
    log_line_with_family, manifest_from_json, manifest_text, metrics_from_probe_stdout,
    parse_probe_output, regrade_with_speed, verify_claims, wall_text, ItemSet, Report,
};
use crate::json::{self, Json};
use crate::stats::{analyze, final_verdict, outcomes_from_json, sweep, Verdict as SweepVerdict};
use crate::gate::{evaluate, ProbeReport};
use crate::grading::{grade as rust_grade, requires_external};
use crate::state::{Effect, Workflow};
use crate::{metrics_from_json, judge, Metrics, Verdict};
use std::collections::VecDeque;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod persistent;
use persistent::PersistentGrader;
pub mod http_probe;
use http_probe::HttpProbe;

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

/// Draw a seed from OS entropy at the edge. The core stays deterministic and
/// pure; only the shell touches the OS. This closes the G-004 gap where a seed
/// previously had to be chosen (and therefore seen) by the analyst.
#[cfg(windows)]
fn os_random_u64() -> Result<u64, String> {
    #[link(name = "advapi32")]
    extern "system" {
        #[link_name = "SystemFunction036"]
        fn rtl_gen_random(buffer: *mut u8, length: u32) -> u8;
    }
    let mut bytes = [0u8; 8];
    let ok = unsafe { rtl_gen_random(bytes.as_mut_ptr(), bytes.len() as u32) };
    if ok == 0 {
        return Err("Why: OS entropy source failed. Fix: retry the command.".into());
    }
    Ok(u64::from_le_bytes(bytes))
}

#[cfg(not(windows))]
fn os_random_u64() -> Result<u64, String> {
    let mut bytes = [0u8; 8];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| format!("Why: cannot read OS entropy: {e}. Fix: retry the command."))?;
    Ok(u64::from_le_bytes(bytes))
}

pub fn read_text(path: &str) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| {
        format!("Why: cannot read {path:?}: {e}. Fix: check the path from the project root.")
    })
}

fn json_from_path(path: &str) -> Result<Json, String> {
    Json::parse(&read_text(path)?)
}

#[cfg(windows)]
fn file_identity(metadata: &fs::Metadata) -> String {
    use std::os::windows::fs::MetadataExt;
    format!("{}:{}", metadata.creation_time(), metadata.len())
}

#[cfg(unix)]
fn file_identity(metadata: &fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt;
    format!("{}:{}", metadata.dev(), metadata.ino())
}

#[cfg(not(any(windows, unix)))]
fn file_identity(_metadata: &fs::Metadata) -> String {
    String::new()
}

fn modified_ns(metadata: &fs::Metadata) -> Result<u128, String> {
    metadata.modified().map_err(|e| format!("Why: cannot read baseline model mtime: {e}."))?
        .duration_since(UNIX_EPOCH).map(|value| value.as_nanos())
        .map_err(|_| "Why: baseline model mtime predates the Unix epoch.".to_string())
}

fn valid_fingerprint(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Validate a fingerprint sidecar against the current metadata of its model.
/// The cached value is returned only when every field still matches, so a stale
/// size, mtime, identity or truncated fingerprint can never mask a changed file.
pub fn validate_fingerprint_sidecar(text: &str, metadata: &fs::Metadata) -> Option<String> {
    let root = Json::parse(text).ok()?;
    let cached = root.get("fingerprint").and_then(Json::as_str)?;
    let identity = file_identity(metadata);
    let modified = modified_ns(metadata).ok()?;
    if root.get("schema_version").and_then(Json::as_u64) != Some(1)
        || root.get("size").and_then(Json::as_u64) != Some(metadata.len())
        || root.get("identity").and_then(Json::as_str) != Some(identity.as_str())
        || root.get("modified_ns").and_then(Json::as_u64).map(|value| value as u128) != Some(modified)
        || !valid_fingerprint(cached)
    {
        return None;
    }
    Some(cached.to_string())
}

/// The exact one-line sidecar payload (with trailing newline) shared by the
/// reader's own writes and by candidates that emit it at build time.
fn fingerprint_sidecar_text(
    metadata: &fs::Metadata, identity: &str, modified: u128, fingerprint: &str,
) -> String {
    let root = Json::Obj(vec![
        ("schema_version".into(), Json::Int(1)),
        ("size".into(), Json::Int(metadata.len() as i128)),
        ("identity".into(), Json::Str(identity.to_string())),
        ("modified_ns".into(), Json::Int(modified as i128)),
        ("fingerprint".into(), Json::Str(fingerprint.to_string())),
    ]);
    format!("{}\n", root.to_text())
}

/// Emit the fingerprint sidecar for a model that was just written. Metadata is
/// read here, after the final model write, so the cached identity and mtime
/// describe the exact bytes on disk. Best-effort: the caller warns on failure
/// and keeps the build.
pub fn emit_model_fingerprint_sidecar(path: &str, fingerprint: &str) -> Result<(), String> {
    let metadata = fs::metadata(path)
        .map_err(|e| format!("Why: cannot stat model {path:?}: {e}. Fix: check the output path."))?;
    let identity = file_identity(&metadata);
    let modified = modified_ns(&metadata)?;
    let sidecar = format!("{path}.anvil-fingerprint.json");
    write_atomic(&sidecar, &fingerprint_sidecar_text(&metadata, &identity, modified, fingerprint))
}

fn model_fingerprint(path: &str) -> Result<String, String> {
    let metadata = fs::metadata(path)
        .map_err(|e| format!("Why: cannot stat baseline model {path:?}: {e}. Fix: check --baseline-model."))?;
    let identity = file_identity(&metadata);
    let modified = modified_ns(&metadata)?;
    let sidecar = format!("{path}.anvil-fingerprint.json");
    if let Ok(text) = fs::read_to_string(&sidecar) {
        if let Some(cached) = validate_fingerprint_sidecar(&text, &metadata) {
            return Ok(cached);
        }
    }

    let mut file = fs::File::open(path)
        .map_err(|e| format!("Why: cannot open baseline model {path:?}: {e}. Fix: check --baseline-model."))?;
    let mut fingerprint = Fingerprint::new();
    // Read ahead on a second thread so disk reads overlap the serial hash chain.
    let (sender, receiver) = std::sync::mpsc::sync_channel::<std::io::Result<Vec<u8>>>(4);
    let reader = thread::spawn(move || loop {
        let mut buffer = vec![0u8; 1 << 20];
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => { buffer.truncate(read); if sender.send(Ok(buffer)).is_err() { break; } }
            Err(error) => { let _ = sender.send(Err(error)); break; }
        }
    });
    let mut failure = None;
    for chunk in receiver {
        match chunk {
            Ok(bytes) => fingerprint.update(&bytes),
            Err(error) => { failure = Some(error); break; }
        }
    }
    let _ = reader.join();
    if let Some(error) = failure {
        return Err(format!("Why: cannot hash baseline model {path:?}: {error}."));
    }
    let value = fingerprint.finish();
    let sidecar_text = fingerprint_sidecar_text(&metadata, &identity, modified, &value);
    if let Err(error) = write_atomic(&sidecar, &sidecar_text) {
        eprintln!("Why: fingerprint sidecar could not be written for {path:?}: {error}");
    }
    Ok(value)
}

fn write_atomic(path: &str, text: &str) -> Result<(), String> {
    let target = Path::new(path);
    let parent = target.parent().filter(|value| !value.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| format!("Why: cannot create cache directory: {e}."))?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let temporary = parent.join(format!(".tmp_anvil_cache_{}_{}", std::process::id(), nonce));
    let mut file = fs::File::create(&temporary).map_err(|e| format!("Why: cannot create cache temp file: {e}."))?;
    file.write_all(text.as_bytes()).and_then(|_| file.sync_all())
        .map_err(|e| format!("Why: cannot write cache temp file: {e}."))?;
    drop(file);
    if target.exists() {
        let backup = parent.join(format!(".tmp_anvil_cache_{}.bak", std::process::id()));
        if backup.exists() { let _ = fs::remove_file(&backup); }
        fs::rename(target, &backup).map_err(|e| format!("Why: cannot back up old cache: {e}."))?;
    }
    for attempt in 0..5 {
        match fs::rename(&temporary, target) {
            Ok(()) => return Ok(()),
            Err(_error) if attempt < 4 => thread::sleep(Duration::from_millis(5 * (attempt + 1))),
            Err(error) => {
                let _ = fs::remove_file(&temporary);
                return Err(format!("Why: cannot replace baseline cache: {error}. Fix: check file permissions."));
            }
        }
    }
    unreachable!()
}

fn load_baseline(path: &str) -> Result<BaselineCache, String> {
    let metadata = fs::metadata(path).map_err(|e| format!("Why: cannot stat baseline cache {path:?}: {e}."))?;
    if metadata.len() > 16 * 1024 * 1024 {
        return Err("Why: baseline cache exceeds 16 MiB. Fix: regenerate a smaller cache.".into());
    }
    BaselineCache::from_json_owned(json_from_path(path)?)
}

fn json_str(text: &str) -> String {
    json::quote(text)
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

fn append_measurement(log_line: &str, family: Option<&str>) {
    let path = "runs/measurements.jsonl";
    if let Some(parent) = std::path::Path::new(path).parent() {
        let _ = fs::create_dir_all(parent);
    }
    let ts = SystemTime::now().duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs()).unwrap_or(0);
    let host = std::env::consts::OS;
    let tagged = match family {
        Some(f) => log_line_with_family(log_line, f).unwrap_or_else(|_| log_line.to_string()),
        None => log_line.to_string(),
    };
    let mut line = tagged;
    line.pop(); // remove closing '}'
    line.push_str(&format!(",\"ts\":{ts},\"host\":\"{host}\"}}\n"));
    use std::io::Write;
    match fs::OpenOptions::new().create(true).append(true).open(path) {
        Ok(mut file) => {
            if let Err(e) = file.write_all(line.as_bytes()) {
                eprintln!("Why: measurement log write failed: {e}.");
            } else {
                println!("Measurement appended: {path}");
            }
        }
        Err(e) => eprintln!("Why: cannot open {path}: {e}."),
    }
}

/// Shell-owned process supervision: spawn, poll, kill on timeout, return stdout.
/// The core only supplies the command string and the bound; it never spawns.
/// Run a shell-owned grader for check types the pure core cannot score.
/// The answer and checks cross the edge as one JSON value in the environment.
fn run_grader(command: &str, answer: &str, checks: &[Json]) -> Result<(usize, usize), String> {
    let payload = format!(
        "{{\"answer\":{},\"checks\":{}}}",
        json_str(answer),
        Json::Arr(checks.to_vec()).to_text()
    );
    let mut process = if cfg!(windows) {
        let mut p = Command::new("cmd");
        p.args(["/C", command]);
        p
    } else {
        let mut p = Command::new("sh");
        p.args(["-c", command]);
        p
    };
    let out = process
        .env("ANVIL_GRADE_JSON", payload)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Why: grader could not start: {e}. Fix: check the command."))?;
    if !out.status.success() {
        return Err(format!(
            "Why: grader failed: {}. Fix: check the grader command.",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let root = Json::parse(text.trim())?;
    let passed = root.get("passed").and_then(|v| v.as_u64())
        .ok_or_else(|| "Why: grader returned no integer 'passed'.".to_string())?;
    let total = root.get("total").and_then(|v| v.as_u64())
        .ok_or_else(|| "Why: grader returned no integer 'total'.".to_string())?;
    Ok((passed as usize, total as usize))
}

#[derive(Clone)]
struct PendingGrade {
    id: String,
    answer: String,
    checks: Vec<Json>,
    speed: Option<f64>,
    duration_ms: f64,
}

/// A full gate that abandoned its remaining exam files because one observed
/// family already fell below the screen floor.
struct EarlyStop {
    exam: String,
    category: String,
    n: usize,
    before_pass: usize,
    after_pass: usize,
    delta_pp: f64,
    skipped_exams: usize,
}

fn shell_command(command: &str) -> Command {
    if cfg!(windows) {
        let mut process = Command::new("cmd");
        process.args(["/C", command]);
        process
    } else {
        let mut process = Command::new("sh");
        process.args(["-c", command]);
        process
    }
}

#[derive(Clone)]
enum ProbeSource {
    Command(String),
    Http(HttpProbe),
}

impl ProbeSource {
    fn name(&self) -> String {
        match self {
            ProbeSource::Command(command) => command.clone(),
            ProbeSource::Http(_) => "rust-http".to_string(),
        }
    }

    fn identity(&self) -> String {
        match self {
            ProbeSource::Command(command) => format!("command:{command}"),
            ProbeSource::Http(probe) => format!("http:{}", probe.identity()),
        }
    }

    fn run(&self, prompt: &str, timeout_ms: u64) -> Result<(String, Option<f64>), String> {
        match self {
            ProbeSource::Command(command) => {
                let stdout = run_probe_with_prompt(command, timeout_ms, Some(prompt))?;
                parse_probe_output(&stdout)
            }
            ProbeSource::Http(probe) => {
                let answer = probe.probe(prompt)?;
                Ok((answer.text, Some(answer.tok_s)))
            }
        }
    }
}

type ProbeResult = Result<(String, Option<f64>, f64), String>;

/// A repeated prompt is one sample counted many times: it flips a whole family
/// at once and reports the flip as N observations. The calibrated bugfix set
/// did exactly this with 30 copies of one prompt, and a gate reads an exam
/// directory the same way, so both paths refuse a mostly-repeated set.
fn refuse_degenerate(label: &str, items: &[ExamItem]) -> Result<(), String> {
    if items.len() < 8 {
        return Ok(());
    }
    let unique: std::collections::HashSet<&str> = items.iter().map(|item| item.prompt.as_str()).collect();
    if unique.len() * 2 > items.len() {
        return Ok(());
    }
    Err(format!(
        "Why: {label} has {} items but only {} distinct prompt(s), so it measures a few samples, not {}. Fix: generate items that differ, or select fewer with --limit (probe-exam) or repair the exam file (gate).",
        items.len(), unique.len(), items.len()
    ))
}

fn probe_items(
    items: &[ExamItem],
    source: &ProbeSource,
    jobs: usize,
    timeout_ms: u64,
) -> (Vec<ProbeResult>, f64) {
    if jobs == 0 {
        return (vec![Err("Why: --jobs must be >= 1.".into()); items.len()], 0.0);
    }
    if jobs > 1 && !matches!(source, ProbeSource::Http(_)) {
        return (vec![Err("Why: --jobs > 1 requires a Rust HTTP probe. Fix: use --probe-http or --jobs 1.".into()); items.len()], 0.0);
    }
    let jobs = jobs.min(items.len()).max(1);
    if jobs == 1 {
        let wall_started = Instant::now();
        let results = items.iter().map(|item| {
            let started = Instant::now();
            let result = source.run(&item.prompt, timeout_ms);
            (result, started.elapsed().as_secs_f64() * 1000.0)
        }).map(|(result, duration)| result.map(|(answer, speed)| (answer, speed, duration))).collect();
        return (results, wall_started.elapsed().as_secs_f64() * 1000.0);
    }

    let queue = Arc::new(Mutex::new((0..items.len()).collect::<VecDeque<_>>()));
    let (sender, receiver) = mpsc::channel::<(usize, ProbeResult)>();
    let wall_started = Instant::now();
    let results = thread::scope(|scope| {
        for _ in 0..jobs {
            let queue = Arc::clone(&queue);
            let sender = sender.clone();
            scope.spawn(move || loop {
                let index = { queue.lock().ok().and_then(|mut queue| queue.pop_front()) };
                let Some(index) = index else { break };
                let started = Instant::now();
                let result = source.run(&items[index].prompt, timeout_ms)
                    .map(|(answer, speed)| (answer, speed, started.elapsed().as_secs_f64() * 1000.0));
                if sender.send((index, result)).is_err() { break; }
            });
        }
        drop(sender);
        let mut slots: Vec<Option<ProbeResult>> = (0..items.len()).map(|_| None).collect();
        for (index, result) in receiver {
            slots[index] = Some(result);
        }
        slots.into_iter().map(|slot| slot.unwrap_or_else(|| {
            Err("Why: HTTP probe worker ended without a result. Fix: rerun the exam.".into())
        })).collect::<Vec<_>>()
    });
    (results, wall_started.elapsed().as_secs_f64() * 1000.0)
}

/// Run a command with bounded stdin/stdout/stderr and one absolute timeout.
/// Pipes are drained concurrently so a verbose child cannot deadlock the parent.
fn run_command_with_input(command: &str, input: &str, timeout_ms: u64) -> Result<String, String> {
    let mut process = shell_command(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Why: command could not start: {e}. Fix: check the command."))?;
    let mut stdin = process.stdin.take()
        .ok_or_else(|| "Why: command stdin was unavailable.".to_string())?;
    let mut stdout = process.stdout.take()
        .ok_or_else(|| "Why: command stdout was unavailable.".to_string())?;
    let mut stderr = process.stderr.take()
        .ok_or_else(|| "Why: command stderr was unavailable.".to_string())?;
    let input = input.to_string();
    let writer = thread::spawn(move || { let _ = stdin.write_all(input.as_bytes()); });
    let out_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).map(|_| bytes).unwrap_or_default()
    });
    let err_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stderr.read_to_end(&mut bytes).map(|_| bytes).unwrap_or_default()
    });
    let started = Instant::now();
    let status = loop {
        // The reader threads drain the pipes, so a plain wait() is unbounded.
        // hygiene: allow a 5ms bounded poll is the only zero-dependency way to enforce one absolute timeout.
        match process.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < Duration::from_millis(timeout_ms) => {
                thread::sleep(Duration::from_millis(5));
            }
            Ok(None) => {
                let _ = process.kill();
                let _ = process.wait();
                let _ = writer.join();
                let _ = out_reader.join();
                let _ = err_reader.join();
                return Err(format!(
                    "Why: command exceeded the {timeout_ms}ms timeout. Fix: raise the timeout or check the command."
                ));
            }
            Err(error) => {
                let _ = process.kill();
                let _ = process.wait();
                let _ = writer.join();
                let _ = out_reader.join();
                let _ = err_reader.join();
                return Err(format!("Why: command status failed: {error}. Fix: inspect the command."));
            }
        }
    };
    let _ = writer.join();
    let out = out_reader.join().unwrap_or_default();
    let err = err_reader.join().unwrap_or_default();
    if !status.success() {
        return Err(format!(
            "Why: command failed: {}. Fix: check the command.",
            String::from_utf8_lossy(&err).trim()
        ));
    }
    String::from_utf8(out).map_err(|_| "Why: command stdout was not UTF-8. Fix: fix the command output.".to_string())
}

fn prestart_grader(
    grader: Option<&str>, persistent: bool, rust_grading: bool,
    items: &[ExamItem], timeout_ms: u64, worker: &mut Option<Result<PersistentGrader, String>>,
) {
    if !persistent || worker.is_some() || items.is_empty() { return; }
    if rust_grading && !items.iter().any(|item| item.checks.iter().any(requires_external)) { return; }
    if let Some(command) = grader { *worker = Some(PersistentGrader::start(command, timeout_ms)); }
}

/// Version-1 batch payload, built without cloning ids, answers or checks.
pub fn batch_payload_text(items: &[(&str, &str, &[Json])]) -> String {
    let mut out = String::with_capacity(96usize.saturating_add(items.len().saturating_mul(128)));
    out.push_str("{\"version\":1,\"items\":[");
    for (i, (id, answer, checks)) in items.iter().enumerate() {
        if i > 0 { out.push(','); }
        out.push_str("{\"id\":");
        json::append_quoted(&mut out, id);
        out.push_str(",\"answer\":");
        json::append_quoted(&mut out, answer);
        out.push_str(",\"checks\":[");
        for (j, check) in checks.iter().enumerate() {
            if j > 0 { out.push(','); }
            json::append_text(&mut out, check);
        }
        out.push_str("]}");
    }
    out.push_str("]}");
    out
}

/// Serialize probe-exam outcomes into a single preallocated buffer: one
/// `{"id":<quoted>,"category":<quoted>,"passed":true|false}` per item,
/// joined by commas. Byte-identical to formatting each item with `json_str`
/// and `join(",")`, but without the two quote allocations or the second copy
/// into a `Vec<String>`. `append_quoted` is byte-identical to `json::quote`.
pub fn outcomes_text(items: &[(&str, &str, bool)]) -> String {
    let capacity = items.iter().fold(0usize, |total, (id, category, _)| {
        total.saturating_add(id.len()).saturating_add(category.len()).saturating_add(40)
    });
    let mut out = String::with_capacity(capacity);
    for (i, (id, category, passed)) in items.iter().enumerate() {
        if i > 0 { out.push(','); }
        out.push_str("{\"id\":");
        json::append_quoted(&mut out, id);
        out.push_str(",\"category\":");
        json::append_quoted(&mut out, category);
        out.push_str(",\"passed\":");
        out.push_str(if *passed { "true" } else { "false" });
        out.push('}');
    }
    out
}

fn run_grader_batch(command: &str, pending: &[PendingGrade], timeout_ms: u64, persistent_mode: bool, worker: &mut Option<Result<PersistentGrader, String>>) -> Result<Vec<(usize, usize)>, String> {
    if pending.is_empty() { return Ok(Vec::new()); }
    let rows: Vec<(&str, &str, &[Json])> = pending.iter()
        .map(|item| (item.id.as_str(), item.answer.as_str(), item.checks.as_slice()))
        .collect();
    let payload = batch_payload_text(&rows);
    let text = if persistent_mode {
        if worker.is_none() { *worker = Some(PersistentGrader::start(command, timeout_ms)); }
        worker.as_mut().unwrap().as_mut().map_err(|e| e.clone())?.request(payload, timeout_ms)?
    } else {
        let batch_command = format!("{command} --batch");
        run_command_with_input(&batch_command, &payload, timeout_ms)?
    };
    let result = validate_batch(&text, pending);
    if result.is_err() { if let Some(Ok(child)) = worker.as_mut() { child.poison(); } }
    result
}

fn validate_batch(text: &str, pending: &[PendingGrade]) -> Result<Vec<(usize, usize)>, String> {
    let root = Json::parse(text.trim())?;
    if root.get("version").and_then(|v| v.as_u64()) != Some(1) {
        return Err("Why: grader batch returned unsupported version. Fix: use a version-1 batch grader.".into());
    }
    let rows = root.get("results").and_then(|v| v.as_array())
        .ok_or_else(|| "Why: grader batch returned no results array.".to_string())?;
    if rows.len() != pending.len() {
        return Err(format!(
            "Why: grader batch returned {} results for {} items. Fix: fix the batch grader.",
            rows.len(), pending.len()
        ));
    }
    let mut counts = Vec::with_capacity(rows.len());
    for (index, (row, item)) in rows.iter().zip(pending).enumerate() {
        if row.get("id").and_then(|v| v.as_str()) != Some(item.id.as_str()) {
            return Err(format!(
                "Why: grader batch result {index} id does not match item {}. Fix: preserve input order and ids.",
                item.id
            ));
        }
        let passed = row.get("passed").and_then(|v| v.as_u64())
            .ok_or_else(|| format!("Why: grader batch result {index} has no integer passed count."))? as usize;
        let total = row.get("total").and_then(|v| v.as_u64())
            .ok_or_else(|| format!("Why: grader batch result {index} has no integer total count."))? as usize;
        if total != item.checks.len() || passed > total {
            return Err(format!(
                "Why: grader batch result {index} has invalid counts {passed}/{total} for {} checks (item {}). Fix: fix the batch grader.",
                item.checks.len(), item.id
            ));
        }
        counts.push((passed, total));
    }
    Ok(counts)
}

fn grade_pending(
    grader: Option<&str>,
    batch: bool,
    rust_grading: bool,
    pending: &[PendingGrade],
    timeout_ms: u64,
    persistent_mode: bool,
    worker: &mut Option<Result<PersistentGrader, String>>,
) -> (Vec<(usize, usize)>, usize) {
    let Some(command) = grader else {
        let counts = if rust_grading {
            pending.iter().map(|item| rust_grade(&item.checks, &item.answer)).collect()
        } else {
            pending.iter().map(|item| evaluate_checks(&item.checks, &item.answer)).collect()
        };
        return (counts, 0);
    };
    if rust_grading {
        let mut counts = vec![(0, 0); pending.len()];
        let mut external_indices = Vec::new();
        for (index, item) in pending.iter().enumerate() {
            if item.checks.iter().all(|check| !requires_external(check)) {
                counts[index] = rust_grade(&item.checks, &item.answer);
            } else {
                external_indices.push(index);
            }
        }
        if external_indices.is_empty() { return (counts, 0); }
        let external: Vec<PendingGrade> = external_indices.iter().map(|&index| pending[index].clone()).collect();
        if batch {
            return match run_grader_batch(command, &external, timeout_ms, persistent_mode, worker) {
                Ok(external_counts) => {
                    for (&index, value) in external_indices.iter().zip(external_counts) {
                        counts[index] = value;
                    }
                    (counts, 0)
                }
                Err(why) => {
                    eprintln!("Why: batch grader failed: {why}");
                    for &index in &external_indices {
                        counts[index] = (0, pending[index].checks.len());
                    }
                    (counts, external_indices.len())
                }
            };
        }
        let mut failed = 0;
        for (&index, item) in external_indices.iter().zip(&external) {
            match run_grader(command, &item.answer, &item.checks) {
                Ok(value) => counts[index] = value,
                Err(why) => {
                    eprintln!("Why: grader failed for item {}: {why}", item.id);
                    failed += 1;
                    counts[index] = (0, item.checks.len());
                }
            }
        }
        return (counts, failed);
    }
    if batch {
        return match run_grader_batch(command, pending, timeout_ms, persistent_mode, worker) {
            Ok(counts) => (counts, 0),
            Err(why) => {
                eprintln!("Why: batch grader failed: {why}");
                (pending.iter().map(|item| (0, item.checks.len())).collect(), pending.len())
            }
        };
    }
    let mut counts = Vec::with_capacity(pending.len());
    let mut failed = 0;
    for item in pending {
        match run_grader(command, &item.answer, &item.checks) {
            Ok(value) => counts.push(value),
            Err(why) => {
                eprintln!("Why: grader failed for item {}: {why}", item.id);
                failed += 1;
                counts.push((0, item.checks.len()));
            }
        }
    }
    (counts, failed)
}

fn run_probe(command: &str, timeout_ms: u64) -> Result<String, String> {
    run_probe_with_prompt(command, timeout_ms, None)
}

fn run_probe_with_prompt(command: &str, timeout_ms: u64, prompt: Option<&str>) -> Result<String, String> {
    let mut process = if cfg!(windows) {
        let mut p = Command::new("cmd");
        p.args(["/C", command]);
        p
    } else {
        let mut p = Command::new("sh");
        p.args(["-c", command]);
        p
    };
    process.stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(text) = prompt { process.env("ANVIL_PROMPT", text); }
    let mut child = process.spawn()
        .map_err(|e| format!("Why: probe could not start: {e}. Fix: check the command."))?;
    let started = Instant::now();
    let budget = Duration::from_millis(timeout_ms);
    loop {
        // wait_with_output() runs after exit, so the poll adds no measurable latency.
        // hygiene: allow a bounded poll is the only zero-dependency way to enforce the probe timeout.
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if started.elapsed() >= budget {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("Why: probe exceeded the {timeout_ms}ms shell timeout. Fix: raise --timeout-ms or make the probe faster."));
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(format!("Why: probe status failed: {e}. Fix: inspect the command.")),
        }
    }
    let out = child.wait_with_output()
        .map_err(|e| format!("Why: probe output could not be read: {e}."))?;
    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
    if !out.status.success() {
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        return Err(format!("Why: probe exited unsuccessfully: {text}. Fix: fix the probe and rerun."));
    }
    Ok(text)
}

/// Write a large buffer in 1 MiB pieces. On Windows one multi-megabyte
/// WriteFile call measured 15-20x slower than the same bytes in 1 MiB writes.
fn write_large(path: &str, parts: &[&[u8]]) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = fs::File::create(path)?;
    for part in parts {
        for piece in part.chunks(1 << 20) {
            file.write_all(piece)?;
        }
    }
    Ok(())
}
fn perform(effect: Effect) {
    perform_with_family(effect, None);
}

/// Perform an edit effect against the mapped source model, then release it.
/// Unchanged bytes are written straight from the source. When the output is
/// the source file itself, the edited file is built first and the map is
/// released before writing, so the input can be replaced in place.
fn perform_edit(effect: Effect, source: mmap::Mmap, source_path: &str) {
    let Effect::WriteGguf { path, patch, precision } = effect else {
        drop(source);
        return perform(effect);
    };
    let same_file = match (fs::canonicalize(source_path), fs::canonicalize(&path)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    let written = if same_file {
        let full = patch.apply_to(source.as_slice());
        drop(source);
        write_large(&path, &[&full])
    } else {
        let bytes = source.as_slice();
        let end = patch.offset + patch.bytes.len();
        let result = write_large(&path, &[&bytes[..patch.offset], &patch.bytes, &bytes[end..]]);
        drop(source);
        result
    };
    match written {
        Err(e) => eprintln!("Why: cannot write {path:?}: {e}. Fix: check the output directory."),
        Ok(()) => {
            println!("Wrote edited GGUF: {path}");
            println!("precision loss: dtype {} max_abs_error {:.6}", precision.dtype, precision.max_abs_error);
        }
    }
}

fn perform_with_family(effect: Effect, family: Option<&str>) {
    match effect {
        Effect::Print(text) => println!("{text}"),
        Effect::WriteGguf { path, .. } => {
            eprintln!("Why: the GGUF edit for {path:?} reached the generic writer without its source model. Fix: report this as an anvil bug.");
        }
        Effect::WriteWall { path, text } => {
            if let Some(parent) = std::path::Path::new(&path).parent() {
                let _ = fs::create_dir_all(parent);
            }
            match fs::write(&path, text) {
                Ok(()) => println!("Wrote wall verdict: {path}"),
                Err(e) => eprintln!("Why: cannot write {path:?}: {e}. Fix: check the output path."),
            }
        }
        Effect::WriteArticle { path, text } => {
            if let Some(parent) = std::path::Path::new(&path).parent() {
                let _ = fs::create_dir_all(parent);
            }
            match fs::write(&path, text) {
                Ok(()) => println!("Wrote article claims: {path}"),
                Err(e) => eprintln!("Why: cannot write {path:?}: {e}. Fix: check the output path."),
            }
        }
        Effect::WriteSpec { path, text } => {
            if let Some(parent) = std::path::Path::new(&path).parent() {
                let _ = fs::create_dir_all(parent);
            }
            match fs::write(&path, text) {
                Ok(()) => println!("Wrote: {path}"),
                Err(e) => eprintln!("Why: cannot write {path:?}: {e}. Fix: check the output path."),
            }
        }
        Effect::WriteReport { path, text, log_line } => {
            if let Some(parent) = std::path::Path::new(&path).parent() {
                let _ = fs::create_dir_all(parent);
            }
            if let Err(e) = fs::write(&path, text) {
                eprintln!("Why: cannot write {path:?}: {e}. Fix: check the output directory.");
            } else {
                println!("Wrote report: {path}");
            }
            append_measurement(&log_line, family);
        }
        Effect::RunProbe { command, timeout_ms } => {
            match run_probe(&command, timeout_ms) {
                Ok(text) => print!("{text}"),
                Err(e) => eprintln!("{e}"),
            }
        }
    }
}

fn require<'a>(args: &'a [String], name: &'a str, usage: &str) -> Result<&'a str, String> {
    flag(args, name).ok_or_else(|| format!("Why: {name} is required. Fix: {usage}"))
}

/// `--deterministic` pins one probe at a time. Concurrent requests to a
/// multi-slot server change the batch composition from run to run, and that
/// changes the sampled tokens: measured on the incumbent, the same 10 items
/// scored 0 in 15 of 15 sequential runs but flipped to 4 of 10 once in 5
/// concurrent runs. Sequential probing is reproducible; concurrent probing is
/// a screen filter, not evidence.
fn deterministic_mode(args: &[String]) -> Result<bool, String> {
    if !args.iter().any(|a| a == "--deterministic") { return Ok(false); }
    match flag(args, "--jobs") {
        None | Some("1") => Ok(true),
        Some(_) => Err("Why: --deterministic runs one probe at a time, so it cannot combine with --jobs above 1. Fix: drop --jobs or pass --jobs 1.".into()),
    }
}

fn jobs_from_args(args: &[String]) -> Result<(usize, bool), String> {
    if deterministic_mode(args)? { return Ok((1, false)); }
    let Some(value) = flag(args, "--jobs") else { return Ok((1, false)) };
    if value == "auto" { return Ok((1, true)); }
    let jobs = value.parse::<usize>().unwrap_or(1);
    if jobs == 0 {
        return Err("Why: --jobs must be >= 1. Fix: use 1 for serial probing or auto for llama.cpp slots.".into());
    }
    Ok((jobs, false))
}

fn metrics(path: &str) -> Result<Metrics, String> {
    metrics_from_json(&json_from_path(path)?)
}

fn item_set(path: &str) -> Result<ItemSet, String> {
    ItemSet::from_json(&json_from_path(path)?)
}

fn generations(path: &str) -> Result<Vec<crate::harness::Generation>, String> {
    gens_from_json(&json_from_path(path)?)
}

fn manifest(path: &str) -> Result<crate::harness::Manifest, String> {
    manifest_from_json(&json_from_path(path)?)
}

pub fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("random-seed") => {
            println!("{}", os_random_u64()?);
            Ok(())
        }
        Some("gate") => {
            // One command owns both arms and the verdict: no manual merge step,
            // no port mix-ups, and failed probes are refused rather than scored.
            let usage = "anvil gate --exams <dir> (--before <cmd> | --before-http <url>) (--after <cmd> | --after-http <url>) [--grader <cmd>] [--batch-grading] [--persistent-grading] [--overlap-grading] [--rust-grading] [--jobs N|auto] [--model <id>] [--max-tokens N] [--max-response-bytes N] [--baseline-model <gguf>] [--save-baseline <f> | --reuse-before <f>] [--stop-on-floor <pp>] [--out <f>] [--timeout-ms N]";
            let dir = require(args, "--exams", usage)?;
            let deterministic = deterministic_mode(args)?;
            let timeout_ms = flag(args, "--timeout-ms").and_then(|v| v.parse::<u64>().ok()).unwrap_or(60_000);
            let (mut jobs, auto_jobs) = jobs_from_args(args)?;
            let stop_on_floor = match flag(args, "--stop-on-floor") {
                Some(value) => {
                    let floor = value.parse::<f64>()
                        .map_err(|_| "Why: --stop-on-floor must be a number. Fix: pass a negative percentage like -5.".to_string())?;
                    if !floor.is_finite() || floor >= 0.0 {
                        return Err("Why: --stop-on-floor must be a finite negative percentage. Fix: pass a value like -5.".into());
                    }
                    Some(floor)
                }
                None => None,
            };
            let model = flag(args, "--model").unwrap_or("local");
            let max_tokens = flag(args, "--max-tokens").and_then(|v| v.parse::<u32>().ok()).unwrap_or(160);
            let max_response_bytes = flag(args, "--max-response-bytes").and_then(|v| v.parse::<usize>().ok()).unwrap_or(8 * 1024 * 1024);
            let before_source = if flag(args, "--before").is_some() && flag(args, "--before-http").is_some() {
                return Err("Why: --before and --before-http are mutually exclusive. Fix: choose one probe transport.".into());
            } else if let Some(url) = flag(args, "--before-http") {
                ProbeSource::Http(HttpProbe::new(url, model, max_tokens, timeout_ms, max_response_bytes)?)
            } else {
                ProbeSource::Command(require(args, "--before", usage)?.to_string())
            };
            let after_source = if flag(args, "--after").is_some() && flag(args, "--after-http").is_some() {
                return Err("Why: --after and --after-http are mutually exclusive. Fix: choose one probe transport.".into());
            } else if let Some(url) = flag(args, "--after-http") {
                ProbeSource::Http(HttpProbe::new(url, model, max_tokens, timeout_ms, max_response_bytes)?)
            } else {
                ProbeSource::Command(require(args, "--after", usage)?.to_string())
            };
            let grader = flag(args, "--grader").map(str::to_string);
            let persistent_grading = args.iter().any(|a| a == "--persistent-grading");
            let overlap_grading = args.iter().any(|a| a == "--overlap-grading");
            if overlap_grading && !persistent_grading {
                return Err("Why: --overlap-grading requires --persistent-grading. Fix: add --persistent-grading and --grader, or omit --overlap-grading.".into());
            }
            let batch_grading = persistent_grading || args.iter().any(|a| a == "--batch-grading");
            if batch_grading && grader.is_none() {
                return Err("Why: --batch-grading requires --grader. Fix: supply a batch-capable grader or omit --batch-grading.".into());
            }
            let rust_grading = args.iter().any(|a| a == "--rust-grading");
            if rust_grading && grader.is_none() {
                return Err("Why: --rust-grading requires --grader for JavaScript/regex fallback. Fix: supply --grader or omit --rust-grading.".into());
            }
            let save_baseline = flag(args, "--save-baseline");
            let reuse_before = flag(args, "--reuse-before");
            if save_baseline.is_some() && reuse_before.is_some() {
                return Err("Why: --save-baseline and --reuse-before are mutually exclusive. Fix: choose one.".into());
            }
            let baseline_model = flag(args, "--baseline-model");
            if (save_baseline.is_some() || reuse_before.is_some()) && baseline_model.is_none() {
                return Err("Why: baseline save/reuse requires --baseline-model. Fix: pass the immutable baseline GGUF path.".into());
            }
            let reused_cache = reuse_before.map(load_baseline).transpose()?;
            let out = flag(args, "--out").unwrap_or("runs/gate.json").to_string();

            let mut paths: Vec<std::path::PathBuf> = fs::read_dir(dir)
                .map_err(|e| format!("Why: cannot read exam dir {dir:?}: {e}. Fix: check the path."))?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
                .collect();
            paths.sort();
            if paths.is_empty() {
                return Err("Why: no exam files found. Fix: pass a directory of per-category exam JSON files.".into());
            }
            let exams = paths.iter().map(|path| {
                let exam_text = fs::read_to_string(path)
                    .map_err(|e| format!("Why: cannot read {path:?}: {e}."))?;
                let exam = FrozenExam::from_json(&exam_text)?;
                crate::answerkey::validate_exam(&exam)?;
                refuse_degenerate(exam.name.as_str(), &exam.items)?;
                Ok(exam)
            }).collect::<Result<Vec<_>, String>>()?;
            let baseline_exams = BaselineExam::from_exams(&exams);
            let total_items = exams.iter().map(|exam| exam.items.len()).sum::<usize>();
            let mut baseline_context = if let Some(model_path) = baseline_model {
                Some(BaselineContext {
                    model_fingerprint: model_fingerprint(model_path)?,
                    probe_identity: before_source.identity(),
                    model_id: model.to_string(),
                    backend: std::env::var("ANVIL_BACKEND_NAME")
                        .or_else(|_| std::env::var("ANVIL_BACKEND"))
                        .unwrap_or_else(|_| "unknown".into()),
                    max_tokens,
                    timeout_ms,
                    jobs,
                    grader: grader.clone(),
                    batch_grading,
                    persistent_grading,
                    overlap_grading,
                    rust_grading,
                })
            } else { None };
            if let (Some(context), Some(cache)) = (baseline_context.as_mut(), &reused_cache) {
                if auto_jobs { context.jobs = cache.context.jobs; }
                cache.validate(context, &baseline_exams)?;
            }
            if auto_jobs {
                if !matches!(before_source, ProbeSource::Http(_)) || !matches!(after_source, ProbeSource::Http(_)) {
                    return Err("Why: --jobs auto requires --before-http and --after-http. Fix: use Rust HTTP probes or pass --jobs 1.".into());
                }
                if total_items == 0 {
                    return Err("Why: --jobs auto requires at least one exam item. Fix: use a non-empty exam or pass --jobs 1.".into());
                }
                let before_slots = if let Some(cache) = &reused_cache {
                    cache.context.jobs
                } else {
                    match &before_source {
                        ProbeSource::Http(probe) => probe.auto_jobs()?,
                        ProbeSource::Command(_) => unreachable!(),
                    }
                };
                let after_slots = if reused_cache.is_none() && before_source.identity() == after_source.identity() {
                    before_slots
                } else {
                    match &after_source {
                        ProbeSource::Http(probe) => probe.auto_jobs()?,
                        ProbeSource::Command(_) => unreachable!(),
                    }
                };
                jobs = before_slots.min(after_slots).min(total_items);
                if let Some(context) = baseline_context.as_mut() {
                    context.jobs = jobs;
                    if let Some(cache) = &reused_cache {
                        cache.validate(context, &baseline_exams)?;
                    }
                }
            }
            if jobs > 1 && (!matches!(before_source, ProbeSource::Http(_)) || !matches!(after_source, ProbeSource::Http(_))) {
                return Err("Why: --jobs > 1 requires --before-http and --after-http. Fix: use Rust HTTP probes or --jobs 1.".into());
            }

            let run_arm = |source: &ProbeSource,
                           stop: Option<(&std::collections::HashMap<String, bool>, f64)>|
             -> Result<(ProbeReport, Option<EarlyStop>), String> {
                let mut outcomes = Vec::new();
                let mut worker = None;
                let mut items = 0usize;
                let mut failed = 0usize;
                let mut early = None;
                let timing = std::env::var_os("ANVIL_GATE_TIMING").is_some();

                let mut process_exam = |exam_index: usize,
                                        exam: &crate::bench::FrozenExam,
                                        probed: Vec<ProbeResult>,
                                        worker: &mut Option<Result<PersistentGrader, String>>,
                                        outcomes: &mut Vec<Json>,
                                        items: &mut usize,
                                        failed: &mut usize,
                                        early: &mut Option<EarlyStop>| -> bool {
                    let mut pending = Vec::with_capacity(probed.len());
                    for (item, result) in exam.items.iter().zip(probed) {
                        let (answer, speed, duration_ms) = match result {
                            Ok(value) => value,
                            Err(why) => {
                                *failed += 1;
                                eprintln!("Why: gate probe failed for {} on arm {}: {}", item.id, source.name(), why);
                                (String::new(), None, 0.0)
                            }
                        };
                        let _ = (speed, duration_ms);
                        pending.push(PendingGrade {
                            id: item.id.clone(),
                            answer,
                            checks: item.checks.clone(),
                            speed: None,
                            duration_ms: 0.0,
                        });
                    }
                    let grade_started = std::time::Instant::now();
                    let (grades, grader_failures) = grade_pending(
                        grader.as_deref(), batch_grading, rust_grading, &pending, timeout_ms, persistent_grading, worker,
                    );
                    if timing {
                        eprintln!("gate-grade arm={} exam={} ms={:.0}", source.name(), exam.name, grade_started.elapsed().as_secs_f64() * 1000.0);
                    }
                    *failed += grader_failures;
                    let mut exam_counts: std::collections::BTreeMap<String, (usize, usize, usize)> = std::collections::BTreeMap::new();
                    for (item, checks) in exam.items.iter().zip(grades) {
                        let passed = checks.1 > 0 && checks.0 == checks.1;
                        let entry = exam_counts.entry(item.category.clone()).or_insert((0, 0, 0));
                        entry.0 += 1;
                        if let Some((index, _)) = stop {
                            if index.get(&item.id).copied().unwrap_or(false) { entry.1 += 1; }
                        }
                        if passed { entry.2 += 1; }
                        outcomes.push(Json::Obj(vec![
                            ("id".into(), Json::Str(item.id.clone())),
                            ("category".into(), Json::Str(item.category.clone())),
                            ("passed".into(), Json::Bool(passed)),
                        ]));
                        *items += 1;
                    }
                    if let Some((_, floor)) = stop {
                        let tripped = exam_counts.iter()
                            .filter(|(_, (n, _, _))| *n > 0)
                            .map(|(category, (n, before, after))| {
                                (category, *n, *before, *after,
                                 100.0 * (*after as f64 - *before as f64) / *n as f64)
                            })
                            .filter(|(_, _, _, _, delta)| *delta <= floor)
                            .min_by(|a, b| a.4.partial_cmp(&b.4).unwrap_or(std::cmp::Ordering::Equal));
                        if let Some((category, n, before_pass, after_pass, delta_pp)) = tripped {
                            *early = Some(EarlyStop {
                                exam: exam.name.clone(),
                                category: category.clone(),
                                n,
                                before_pass,
                                after_pass,
                                delta_pp,
                                skipped_exams: exams.len() - exam_index - 1,
                            });
                            return true;
                        }
                    }
                    false
                };

                if stop.is_none() && exams.len() > 1 {
                    if overlap_grading {
                        if let Some(first) = exams.first() {
                            prestart_grader(grader.as_deref(), overlap_grading, rust_grading, &first.items, timeout_ms, &mut worker);
                        }
                    }
                    let (tx, rx) = std::sync::mpsc::sync_channel::<(usize, Vec<ProbeResult>)>(2);
                    std::thread::scope(|scope| {
                        let exams_ref = &exams;
                        let producer = scope.spawn(move || {
                            for (exam_index, exam) in exams_ref.iter().enumerate() {
                                let probe_started = std::time::Instant::now();
                                let (probed, _wall_ms) = probe_items(&exam.items, source, jobs, timeout_ms);
                                if timing {
                                    eprintln!("gate-probe arm={} exam={} ms={:.0}", source.name(), exam.name, probe_started.elapsed().as_secs_f64() * 1000.0);
                                }
                                if tx.send((exam_index, probed)).is_err() { break; }
                            }
                        });
                        while let Ok((exam_index, probed)) = rx.recv() {
                            let exam = &exams[exam_index];
                            prestart_grader(grader.as_deref(), overlap_grading, rust_grading, &exam.items, timeout_ms, &mut worker);
                            process_exam(exam_index, exam, probed, &mut worker, &mut outcomes, &mut items, &mut failed, &mut early);
                        }
                        producer.join().expect("probe producer panicked");
                    });
                } else {
                    for (exam_index, exam) in exams.iter().enumerate() {
                        prestart_grader(grader.as_deref(), overlap_grading, rust_grading, &exam.items, timeout_ms, &mut worker);
                        let probe_started = std::time::Instant::now();
                        let (probed, _wall_ms) = probe_items(&exam.items, source, jobs, timeout_ms);
                        if timing {
                            eprintln!("gate-probe arm={} exam={} ms={:.0}", source.name(), exam.name, probe_started.elapsed().as_secs_f64() * 1000.0);
                        }
                        if process_exam(exam_index, exam, probed, &mut worker, &mut outcomes, &mut items, &mut failed, &mut early) {
                            break;
                        }
                    }
                }
                Ok((ProbeReport {
                    name: source.name(),
                    items,
                    failed_probes: failed,
                    outcomes: Json::Obj(vec![("outcomes".into(), Json::Arr(outcomes))]),
                }, early))
            };

            let (before, baseline_source) = if let Some(cache) = reused_cache {
                let items = cache.outcomes.len();
                (ProbeReport {
                    name: before_source.name(),
                    items,
                    failed_probes: 0,
                    outcomes: Json::Obj(vec![("outcomes".into(), Json::Arr(cache.outcomes))]),
                }, "cache")
            } else {
                let (report, _) = run_arm(&before_source, None)?;
                if let Some(cache_path) = save_baseline {
                    if report.failed_probes != 0 {
                        return Err("Why: cannot save a baseline with failed probes. Fix: rerun the before arm cleanly.".into());
                    }
                    let context = baseline_context.as_ref()
                        .ok_or_else(|| "Why: baseline save requires context. Fix: pass --baseline-model.".to_string())?;
                    let outcomes = match &report.outcomes {
                        Json::Obj(entries) => entries.iter().find(|(key, _)| key == "outcomes")
                            .and_then(|(_, value)| value.as_array())
                            .ok_or_else(|| "Why: baseline report has no outcomes array.".to_string())?
                            .to_vec(),
                        _ => return Err("Why: baseline report outcomes are invalid.".into()),
                    };
                    let (_cache, text) = BaselineCache::new_text(context.clone(), baseline_exams.clone(), outcomes, 0);
                    write_atomic(cache_path, &format!("{text}\n"))?;
                }
                (report, "probed")
            };
            // The index exists only for the early-stop check. A complete gate
            // used to build it and never read it, duplicating the parse that
            // gate::evaluate performs; keep the work only when a floor is set.
            let before_index: Option<std::collections::HashMap<String, bool>> = if stop_on_floor.is_some() {
                Some(crate::stats::outcomes_from_json_value(&before.outcomes)?
                    .into_iter().map(|outcome| (outcome.id, outcome.passed)).collect())
            } else {
                None
            };
            let stop = match (&before_index, stop_on_floor) {
                (Some(index), Some(floor)) => Some((index, floor)),
                _ => None,
            };
            let (after, early) = run_arm(&after_source, stop)?;
            if let Some(stop) = early {
                // A screen stop is evidence that the observed family fell below
                // the floor, not a verdict from a complete run: report which
                // family stopped it, what was observed, and how much was skipped.
                let observed = crate::stats::outcomes_from_json_value(&after.outcomes)?;
                let mut groups: std::collections::BTreeMap<String, (usize, usize, usize)> = std::collections::BTreeMap::new();
                for outcome in &observed {
                    let entry = groups.entry(outcome.category.clone()).or_insert((0, 0, 0));
                    entry.0 += 1;
                    if before_index.as_ref().and_then(|i| i.get(&outcome.id)).copied().unwrap_or(false) { entry.1 += 1; }
                    if outcome.passed { entry.2 += 1; }
                }
                let rows = groups.iter().map(|(category, (n, before_pass, after_pass))| {
                    let delta = 100.0 * (*after_pass as f64 - *before_pass as f64) / *n as f64;
                    format!(
                        "{{\"category\":{},\"n\":{n},\"before_pass\":{before_pass},\"after_pass\":{after_pass},\"delta_pp\":{delta:.3}}}",
                        json_str(category)
                    )
                }).collect::<Vec<_>>().join(",");
                let text = format!(
                    "{{\"verdict\":\"Incomplete\",\"baseline_source\":\"{baseline_source}\",\"deterministic\":{deterministic},\"stopped_early\":true,\"stop_exam\":{},\"stop_category\":{},\"stop_delta_pp\":{:.3},\"stop_before_pass\":{},\"stop_after_pass\":{},\"stop_n\":{},\"rust_grading\":{},\"persistent_grading\":{},\"overlap_grading\":{},\"complete\":false,\"pooled_p\":null,\"skipped_exams\":{},\"jobs\":{},\"items\":{},\"categories\":[{}]}}\n",
                    json_str(&stop.exam), json_str(&stop.category), stop.delta_pp, stop.before_pass,
                    stop.after_pass, stop.n, rust_grading, persistent_grading, overlap_grading,
                    stop.skipped_exams, jobs, after.items, rows
                );
                perform(Effect::WriteSpec { path: out, text: text.clone() });
                println!("{text}");
                return Ok(());
            }
            let result = evaluate(&before, &after)?;
            let verdict = match result.verdict {
                crate::stats::Verdict::Adopt => "Adopt",
                crate::stats::Verdict::Tradeoff => "Tradeoff",
                crate::stats::Verdict::Reject => "Reject",
            };
            let mut rows = Vec::new();
            for row in &result.categories {
                rows.push(format!(
                    "{{\"category\":{},\"n\":{},\"before_pass\":{},\"after_pass\":{},\"delta_pp\":{:.3}}}",
                    json_str(&row.category), row.n, row.before_pass, row.after_pass, row.delta_pp
                ));
            }
            let p_rows: Vec<String> = result.category_p.iter()
                .map(|(name, p)| format!("{{\"category\":{},\"p\":{:.6}}}", json_str(name), p))
                .collect();
            let text = format!(
                "{{\"verdict\":\"{verdict}\",\"baseline_source\":\"{baseline_source}\",\"deterministic\":{deterministic},\"stopped_early\":false,\"rust_grading\":{},\"persistent_grading\":{},\"overlap_grading\":{},\"complete\":{},\"pooled_p\":{:.6},\"skipped_categories\":{},\"jobs\":{},\"items\":{},\"categories\":[{}],\"category_p\":[{}]}}\n",
                rust_grading, persistent_grading, overlap_grading, result.complete, result.pooled_p, result.skipped_categories, jobs, before.items, rows.join(","), p_rows.join(",")
            );
            perform(Effect::WriteSpec { path: out, text: text.clone() });
            println!("{text}");
            Ok(())
        }
        Some("distill") => {
            let usage = "anvil distill --config <f> --stage synth|train|merge|gate|adopt [--batch N]";
            let config_path = require(args, "--config", usage)?;
            let stage_name = require(args, "--stage", usage)?;
            crate::distill::stage_of(stage_name)?;
            let text = read_text(config_path)?;
            let root = json::Json::parse(&text)?;
            crate::distill::validate_config(&root)?;
            let mut cmd = std::process::Command::new("python");
            cmd.arg(format!("probes/distill/{}.py", stage_name))
                .arg("--config").arg(config_path);
            if let Some(b) = flag(args, "--batch") {
                cmd.arg("--batch").arg(b);
            }
            let status = cmd.status()
                .map_err(|e| format!("Why: cannot launch python probe: {e}. Fix: check python is on PATH."))?;
            if !status.success() {
                return Err(format!(
                    "Why: distill stage {stage_name} failed. Fix: see the probe output above."
                ));
            }
            Ok(())
        }
        None | Some("help") | Some("--help") | Some("-h") => {
            println!("anvil - fast manual weight editing (functional core, imperative shell)");
            println!("commands:");
            println!("  propose --signals <f> [--out <f>]               map analyst signals to a bounded spec (dry print)");
            println!("  apply-proposal --signals <f> --gguf <f> ...     apply an approved proposal (ANVIL_APPROVER=human)");
            println!("  plan  --spec <f>                                validate a spec without model IO");
            println!("  edit  --spec <f> --gguf <f> --tensor <n> --out <f>   apply edits to a real GGUF (mmap at edge)");
            println!("  full  ... --probe '<cmd>' --base <f> --candidate <f>  edit, probe, judge in one state walk");
            println!("  judge --base <f> --candidate <f> [--control <f>]  print a verdict from saved metrics");
            println!("  run   --spec <f> --base <f> --candidate <f>       walk the saved-metrics state machine");
            println!("  probe-exam --exam <f> (--probe '<cmd>' | --probe-http <url>) [--jobs N|auto] [--batch-grading] [--persistent-grading] [--overlap-grading] [--rust-grading] --out <f>");
            println!("  gate --exams <dir> (--before <cmd> | --before-http <url>) (--after <cmd> | --after-http <url>) [--jobs N|auto] [--batch-grading] [--persistent-grading] [--overlap-grading] [--rust-grading] [--save-baseline <f> | --reuse-before <f>]");
            println!("  stats compare|sweep --before <f> --after <f>    per-category gates or one pooled quality-first verdict");
            println!("  bench run|compare                                before/after quality-per-second deltas");
            println!("  feedback --signals <f> --bench <f>               reweight signals from a bench verdict");
            println!("  distill --config <f> --stage synth|train|merge|gate|adopt [--batch N]   donor-distillation workflow stages");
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
            crate::chain::check_edit_parent(gguf)?;
            let tensor = require(args, "--tensor", usage)?;
            let out = require(args, "--out", usage)?.to_string();
            let mapped = mmap::Mmap::open(gguf)?;
            let (flow, effect) = Workflow::start(spec_text)
                .parse()?.validate(30)?.edit(mapped.as_slice(), tensor, out)?;
            perform_edit(effect, mapped, gguf);
            println!("state: {}", flow.state_name());
            Ok(())
        }
        Some("full") => {
            let usage = "anvil full --spec <f> --gguf <f> --tensor <n> --out <f> --probe '<cmd>' --base <f> --candidate <f>";
            let spec_text = read_text(require(args, "--spec", usage)?)?;
            let gguf = require(args, "--gguf", usage)?;
            crate::chain::check_edit_parent(gguf)?;
            let mapped = mmap::Mmap::open(gguf)?;
            let tensor = require(args, "--tensor", usage)?;
            let out = require(args, "--out", usage)?.to_string();
            let probe = require(args, "--probe", usage)?.to_string();
            let base = metrics(require(args, "--base", usage)?)?;
            let timeout_ms = flag(args, "--timeout-ms")
                .and_then(|v| v.parse::<u64>().ok()).unwrap_or(30_000);
            let controls: Vec<Metrics> = many(args, "--control")
                .into_iter().map(metrics).collect::<Result<_, _>>()?;
            let (flow, effect) = Workflow::start(spec_text)
                .parse()?.validate(30)?.edit(mapped.as_slice(), tensor, out)?;
            let precision = match &effect {
                Effect::WriteGguf { precision, .. } => Some(*precision),
                _ => None,
            };
            perform_edit(effect, mapped, gguf);
            let (flow, effect) = flow.probe_with_timeout(probe, timeout_ms)?;
            let probe_stdout = match effect {
                Effect::RunProbe { command, timeout_ms } => {
                    let text = run_probe(&command, timeout_ms)?;
                    println!("{text}");
                    text
                }
                other => { perform(other); String::new() }
            };
            let candidate = match metrics_from_probe_stdout(&probe_stdout) {
                Ok(m) => m,
                Err(_) => metrics(require(args, "--candidate", usage)?)?,
            };
            let report_controls = controls.clone();
            let (flow, effect) = flow.measure(candidate, controls)?.judge(base, 0.0)?;
            perform(effect);
            let verdict = judge(base, candidate, &report_controls, 0.0);
            let mut report = Report::new(candidate, verdict, 0);
            if let Some(p) = precision { report = report.with_precision(p.max_abs_error); }
            let (flow, effect) = flow.report(report)?;
            perform_with_family(effect, flag(args, "--family"));
            println!("state: {}", flow.state_name());
            Ok(())
        }
        Some("gen-exam") => {
            // Write generator output as a gate-ready exam directory. A fresh
            // surface is the only way to confirm a wave-selected candidate
            // independently of exam/v4-split (ADR-184).
            let usage = "anvil gen-exam --out <dir> (--seed <n> | --random-seed) [--count N] [--calibrated] [--categories a,b,...]";
            let out = require(args, "--out", usage)?.to_string();
            let seed = if args.iter().any(|a| a == "--random-seed") {
                os_random_u64()?
            } else {
                require(args, "--seed", usage)?.parse::<u64>()
                    .map_err(|_| "Why: --seed must be an integer.".to_string())?
            };
            let count = flag(args, "--count").and_then(|v| v.parse::<usize>().ok()).unwrap_or(60);
            let calibrated = args.iter().any(|a| a == "--calibrated");
            let categories: Vec<String> = match flag(args, "--categories") {
                Some(list) => list.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
                None => crate::chain::EXPECTED_CATEGORIES.iter().map(|s| s.to_string()).collect(),
            };
            fs::create_dir_all(&out).map_err(|e| format!("Why: cannot create {out}: {e}."))?;
            let mut written = 0usize;
            let mut total = 0usize;
            for category in &categories {
                let items = if calibrated { generate_calibrated(category, seed, count) } else { generate(category, seed, count) };
                if items.is_empty() {
                    return Err(format!("Why: no generator for category {category:?}. Fix: use a listed category."));
                }
                let rows: Vec<Json> = items.iter().map(|item| Json::Obj(vec![
                    ("id".into(), Json::Str(item.id.clone())),
                    ("family".into(), Json::Str(item.family.clone())),
                    ("category".into(), Json::Str(item.category.clone())),
                    ("prompt".into(), Json::Str(item.prompt.clone())),
                    ("checks".into(), Json::Arr(item.checks.clone())),
                ])).collect();
                let doc = Json::Obj(vec![
                    ("name".into(), Json::Str(format!("fresh-{category}-{seed}"))),
                    ("items".into(), Json::Arr(rows)),
                ]);
                let path = std::path::Path::new(&out).join(format!("{category}.json"));
                fs::write(&path, format!("{}\n", doc.to_text()))
                    .map_err(|e| format!("Why: cannot write {}: {e}.", path.display()))?;
                written += 1;
                total += items.len();
            }
            println!("{{\"files\":{written},\"items\":{total},\"seed\":{seed},\"dir\":\"{}\"}}", out.replace('\\', "/"));
            Ok(())
        }
        Some("probe-exam") => {
            let usage = "anvil probe-exam --exam <f> (--probe '<cmd>' | --probe-http <url>) --out <f> [--generate --category <c> (--seed <n> | --random-seed) [--calibrated]] [--grader 'node probes/grade_checks.mjs'] [--batch-grading] [--persistent-grading] [--overlap-grading] [--rust-grading] [--jobs N|auto] [--model <id>] [--max-tokens N] [--max-response-bytes N] [--limit N] [--timeout-ms N]";
            let mut seed_used = 0u64;
            let exam = if args.iter().any(|a| a == "--generate") {
                let category = require(args, "--category", usage)?;
                let seed = if args.iter().any(|a| a == "--random-seed") {
                    os_random_u64()?
                } else {
                    require(args, "--seed", usage)?.parse::<u64>()
                        .map_err(|_| "Why: --seed must be an integer.".to_string())?
                };
                seed_used = seed;
                let count = flag(args, "--count").and_then(|v| v.parse::<usize>().ok()).unwrap_or(30);
                let items = if args.iter().any(|a| a == "--calibrated") {
                    generate_calibrated(category, seed, count)
                } else {
                    generate(category, seed, count)
                };
                if items.is_empty() {
                    return Err(format!("Why: no generator for category {category:?}. Fix: use a listed category."));
                }
                let profile = if args.iter().any(|a| a == "--calibrated") { "calibrated" } else { "fresh" };
                FrozenExam { name: format!("{profile}-{category}-{seed}"), items }
            } else {
                let path = require(args, "--exam", usage)?;
                FrozenExam::from_json(&read_text(path)?)?
            };
            // A generated exam's item set depends on the generator version, so
            // the report names it: a cached baseline from another version
            // describes different items and the screen refuses to compare
            // against it (ADR-135).
            let generator = if exam.name.starts_with("fresh-") || exam.name.starts_with("calibrated-") {
                GENERATOR_VERSION
            } else {
                ""
            };
            let deterministic = deterministic_mode(args)?;
            let timeout_ms = flag(args, "--timeout-ms").and_then(|v| v.parse::<u64>().ok()).unwrap_or(10_000);
            let (mut jobs, auto_jobs) = jobs_from_args(args)?;
            let model = flag(args, "--model").unwrap_or("local");
            let max_tokens = flag(args, "--max-tokens").and_then(|v| v.parse::<u32>().ok()).unwrap_or(160);
            let max_response_bytes = flag(args, "--max-response-bytes").and_then(|v| v.parse::<usize>().ok()).unwrap_or(8 * 1024 * 1024);
            let source = if flag(args, "--probe").is_some() && flag(args, "--probe-http").is_some() {
                return Err("Why: --probe and --probe-http are mutually exclusive. Fix: choose one probe transport.".into());
            } else if let Some(url) = flag(args, "--probe-http") {
                ProbeSource::Http(HttpProbe::new(url, model, max_tokens, timeout_ms, max_response_bytes)?)
            } else {
                ProbeSource::Command(require(args, "--probe", usage)?.to_string())
            };
            if jobs > 1 && !matches!(source, ProbeSource::Http(_)) {
                return Err("Why: --jobs > 1 requires --probe-http. Fix: use the Rust HTTP transport or --jobs 1.".into());
            }
            let grader = flag(args, "--grader").map(str::to_string);
            let persistent_grading = args.iter().any(|a| a == "--persistent-grading");
            let overlap_grading = args.iter().any(|a| a == "--overlap-grading");
            if overlap_grading && !persistent_grading {
                return Err("Why: --overlap-grading requires --persistent-grading. Fix: add --persistent-grading and --grader, or omit --overlap-grading.".into());
            }
            let batch_grading = persistent_grading || args.iter().any(|a| a == "--batch-grading");
            if batch_grading && grader.is_none() {
                return Err("Why: --batch-grading requires --grader. Fix: supply a batch-capable grader or omit --batch-grading.".into());
            }
            let rust_grading = args.iter().any(|a| a == "--rust-grading");
            if rust_grading && grader.is_none() {
                return Err("Why: --rust-grading requires --grader for JavaScript/regex fallback. Fix: supply --grader or omit --rust-grading.".into());
            }
            let out = flag(args, "--out").unwrap_or("runs/real-probe.json").to_string();
            let limit = flag(args, "--limit").and_then(|v| v.parse::<usize>().ok()).unwrap_or(exam.items.len());
            let selected: Vec<ExamItem> = exam.items.iter().take(limit).cloned().collect();
            refuse_degenerate(&exam.name, &selected)?;
            if auto_jobs {
                if selected.is_empty() {
                    return Err("Why: --jobs auto requires at least one selected exam item. Fix: use a non-empty exam or a positive --limit.".into());
                }
                let ProbeSource::Http(probe) = &source else {
                    return Err("Why: --jobs auto requires --probe-http. Fix: use the Rust HTTP transport or pass --jobs 1.".into());
                };
                jobs = probe.auto_jobs()?.min(selected.len());
            }
            let mut worker = None;
            prestart_grader(grader.as_deref(), overlap_grading, rust_grading, &selected, timeout_ms, &mut worker);
            let (probed, wall_ms) = probe_items(&selected, &source, jobs, timeout_ms);
            let mut pending = Vec::with_capacity(selected.len());
            let mut failed_probes = 0usize;
            for (item, result) in selected.iter().zip(probed) {
                let (answer, speed, duration_ms) = match result {
                    Ok(value) => value,
                    Err(why) => {
                        // One unanswerable item (timeout, context overflow, dead
                        // probe) must not discard the rest of the exam. It scores
                        // zero and is counted in the report so it cannot be hidden.
                        eprintln!("Why: probe failed for item {}: {why}", item.id);
                        failed_probes += 1;
                        (String::new(), None, 0.0)
                    }
                };
                pending.push(PendingGrade {
                    id: item.id.clone(),
                    answer,
                    checks: item.checks.clone(),
                    speed,
                    duration_ms,
                });
            }
            let (grades, grader_failures) = grade_pending(
                grader.as_deref(), batch_grading, rust_grading, &pending, timeout_ms, persistent_grading, &mut worker,
            );
            failed_probes += grader_failures;
            let mut results = Vec::new();
            let mut outcomes: Vec<(&str, &str, bool)> = Vec::with_capacity(selected.len());
            let mut per_category: std::collections::HashMap<&str, (usize, usize)> = std::collections::HashMap::new();
            for ((item, probed), checks) in selected.iter().zip(&pending).zip(grades) {
                let entry = per_category.entry(&item.category).or_insert((0, 0));
                entry.0 += checks.0;
                entry.1 += checks.1;
                let passed = checks.1 > 0 && checks.0 == checks.1;
                outcomes.push((&item.id, &item.category, passed));
                results.push((checks.0, checks.1, probed.speed));
            }
            let durations_ms: Vec<f64> = pending.iter().map(|item| item.duration_ms).collect();
            let (passed, total, median_tok_s) = aggregate_probe(&results);
            let (median_item_ms, items_per_sec) = aggregate_timings(&durations_ms);
            let rate = if total == 0 { 0.0 } else { passed as f64 / total as f64 };
            let wall_items_per_sec = if wall_ms > 0.0 { results.len() as f64 * 1000.0 / wall_ms } else { 0.0 };
            let mut categories: Vec<String> = per_category.iter()
                .map(|(name, (p, t))| format!("{{\"category\":\"{name}\",\"passed\":{p},\"total\":{t}}}"))
                .collect();
            categories.sort();
            let text = format!(
                "{{\"exam\":\"{}\",\"exam_hash\":{},\"generator\":\"{}\",\"seed\":{},\"jobs\":{},\"deterministic\":{},\"rust_grading\":{},\"persistent_grading\":{},\"overlap_grading\":{},\"wall_elapsed_ms\":{:.3},\"wall_items_per_sec\":{:.3},\"items\":{},\"failed_probes\":{},\"checks_passed\":{},\"checks_total\":{},\"median_tok_s\":{:.3},\"median_item_ms\":{:.3},\"items_per_sec\":{:.3},\"qualityPerSec\":{:.3},\"outcomes\":[{}],\"categories\":[{}]}}\n",
                exam.name, exam.hash(), generator, seed_used, jobs, deterministic, rust_grading, persistent_grading, overlap_grading, wall_ms, wall_items_per_sec, results.len(), failed_probes, passed, total, median_tok_s,
                median_item_ms, items_per_sec, rate * median_tok_s, outcomes_text(&outcomes), categories.join(",")
            );
            perform(Effect::WriteSpec { path: out, text: text.clone() });
            println!("{text}");
            Ok(())
        }
        Some("stats") => {
            let usage = "anvil stats compare|sweep --before runs/before.json --after runs/after.json [--out <f>]";
            match args.get(1).map(String::as_str) {
                Some("sweep") => {
                    let before = outcomes_from_json(&read_text(require(args, "--before", usage)?)?)?;
                    let after = outcomes_from_json(&read_text(require(args, "--after", usage)?)?)?;
                    let result = sweep(&before, &after)?;
                    if args.iter().any(|a| a == "--require-complete") && !result.complete {
                        return Err(format!(
                            "Why: sweep skipped {} underpowered categor(ies), so its verdict is not a valid adoption gate. Fix: probe at least 30 items per family, then rerun.",
                            result.skipped_categories
                        ));
                    }
                    let quality_verdict = result.verdict;
                    let speed_ratio = flag(args, "--speed-ratio")
                        .and_then(|v| v.parse::<f64>().ok())
                        .unwrap_or(1.0);
                    let verdict = match final_verdict(quality_verdict, speed_ratio) {
                        SweepVerdict::Adopt => "Adopt",
                        SweepVerdict::Tradeoff => "Tradeoff",
                        SweepVerdict::Reject => "Reject",
                    };
                    let quality_name = match quality_verdict {
                        SweepVerdict::Adopt => "Adopt",
                        SweepVerdict::Tradeoff => "Tradeoff",
                        SweepVerdict::Reject => "Reject",
                    };
                    let mut rows = Vec::new();
                    for row in &result.categories {
                        rows.push(format!(
                            "{{\"category\":{},\"n\":{},\"delta_pp\":{:.3},\"holm_p\":{:.6}}}",
                            json_str(&row.category), row.n, row.delta_pp, row.holm_p
                        ));
                    }
                    let text = format!(
                        "{{\"verdict\":\"{verdict}\",\"quality_verdict\":\"{quality_name}\",\"speed_ratio\":{:.3},\"complete\":{},\"pooled_p\":{:.6},\"skipped_categories\":{},\"categories\":[{}]}}\n",
                        speed_ratio, result.complete, result.pooled_p, result.skipped_categories, rows.join(",")
                    );
                    if let Some(out) = flag(args, "--out") {
                        perform(Effect::WriteSpec { path: out.to_string(), text: text.clone() });
                    }
                    println!("{text}");
                    Ok(())
                }
                Some("compare") => {
                    let before = outcomes_from_json(&read_text(require(args, "--before", usage)?)?)?;
                    let after = outcomes_from_json(&read_text(require(args, "--after", usage)?)?)?;
                    let analysis = analyze(&before, &after)?;
                    let mut rows = Vec::new();
                    for row in &analysis.categories {
                        rows.push(format!(
                            "{{\"category\":{},\"n\":{},\"before_pass\":{},\"after_pass\":{},\"delta_pp\":{:.3},\"before_ci\":[{:.4},{:.4}],\"after_ci\":[{:.4},{:.4}],\"mcnemar_p\":{:.6},\"holm_p\":{:.6}}}",
                            json_str(&row.category), row.n, row.before_pass, row.after_pass,
                            row.delta_pp, row.before_ci.0, row.before_ci.1,
                            row.after_ci.0, row.after_ci.1, row.mcnemar_p, row.holm_p
                        ));
                    }
                    let text = format!(
                        "{{\"pass_gate\":{},\"floor_ok\":{},\"significant_decline\":{},\"categories\":[{}]}}\n",
                        analysis.pass_gate, analysis.floor_ok, analysis.significant_decline, rows.join(",")
                    );
                    if let Some(out) = flag(args, "--out") {
                        perform(Effect::WriteSpec { path: out.to_string(), text: text.clone() });
                    }
                    println!("{text}");
                    Ok(())
                }
                _ => Err(format!("Why: unknown stats action. Fix: {usage}")),
            }
        }
        Some("bench") => {
            let usage = "anvil bench run --exam exam/frozen-v1.json --probe '<cmd>' --tag before | compare --before <f> --after <f>";
            match args.get(1).map(String::as_str) {
                Some("run") => {
                    let exam = if args.iter().any(|a| a == "--generate") {
                        let category = require(args, "--category", usage)?;
                        let seed = require(args, "--seed", usage)?.parse::<u64>()
                            .map_err(|_| "Why: --seed must be a non-negative integer.".to_string())?;
                        let count = flag(args, "--count").and_then(|v| v.parse::<usize>().ok()).unwrap_or(30);
                        let items = generate(category, seed, count);
                        if items.is_empty() {
                            return Err(format!("Why: no generator for category {category:?}. Fix: use a listed category."));
                        }
                        FrozenExam { name: format!("fresh-{category}-{seed}"), items }
                    } else {
                        let exam_path = require(args, "--exam", usage)?;
                        FrozenExam::from_json(&read_text(exam_path)?)?
                    };
                    let probe = require(args, "--probe", usage)?.to_string();
                    let tag = require(args, "--tag", usage)?.to_string();
                    let repeats = flag(args, "--repeats").and_then(|v| v.parse::<usize>().ok()).unwrap_or(3);
                    if repeats == 0 { return Err("Why: --repeats must be >= 1. Fix: use 3.".into()); }
                    let timeout_ms = flag(args, "--timeout-ms")
                        .and_then(|v| v.parse::<u64>().ok()).unwrap_or(30_000);
                    let mut durations = Vec::new();
                    let mut last_stdout = String::new();
                    for _ in 0..repeats {
                        let started = Instant::now();
                        last_stdout = run_probe(&probe, timeout_ms)?;
                        durations.push(started.elapsed().as_secs_f64() * 1000.0);
                    }
                    let metrics = crate::harness::metrics_from_probe_stdout(&last_stdout)?;
                    let arm = Arm::new(tag.clone(), metrics.passed, metrics.total,
                        crate::bench::median(&durations), metrics.median_tok_s);
                    let out = flag(args, "--out").unwrap_or_else(|| {
                        // Safe: the path is used only after this call; caller owns the string.
                        "runs/bench-arm.json"
                    }).to_string();
                    let text = arm_text(&arm, exam.hash());
                    perform(Effect::WriteSpec { path: out, text: text.clone() });
                    println!("exam {} families {:?} hash {:016x}", exam.name, exam.families(), exam.hash());
                    println!("{text}");
                    Ok(())
                }
                Some("compare") => {
                    let before = Arm::from_json(&read_text(require(args, "--before", usage)?)?)?;
                    let after = Arm::from_json(&read_text(require(args, "--after", usage)?)?)?;
                    let delta = compare_arms(&before, &after);
                    let log_line = format!(
                        "{{\"kind\":\"bench\",\"before\":\"{}\",\"after\":\"{}\",\"item_delta_pp\":{:.3},\"before_ms\":{:.3},\"after_ms\":{:.3},\"before_tok_s\":{:.3},\"after_tok_s\":{:.3},\"speed_ratio\":{:.3},\"quality_before\":{:.3},\"quality_after\":{:.3},\"verdict\":\"{:?}\"}}",
                        before.name, after.name, delta.item_delta_pp, delta.before_ms,
                        delta.after_ms, delta.before_tok_s, delta.after_tok_s,
                        delta.speed_ratio, delta.quality_before, delta.quality_after, delta.verdict
                    );
                    append_measurement(&log_line, flag(args, "--family"));
                    let delta_out = flag(args, "--delta-out").unwrap_or("runs/bench-delta.json");
                    perform(Effect::WriteSpec { path: delta_out.to_string(), text: delta_json(&delta) });
                    println!("{}", delta_text(&delta));
                    Ok(())
                }
                _ => Err(format!("Why: unknown bench action. Fix: {usage}")),
            }
        }
        Some("retire") => {
            let usage = "anvil retire --log runs/measurements.jsonl --threshold 3 [--out runs/retired.json]";
            let log = read_text(require(args, "--log", usage)?)?;
            let threshold = require(args, "--threshold", usage)?.parse::<usize>()
                .map_err(|_| "Why: --threshold must be a non-negative integer.".to_string())?;
            let text = retirement_text(&log, threshold)?;
            if let Some(out) = flag(args, "--out") {
                let approval = std::env::var("ANVIL_APPROVER").unwrap_or_default();
                if approval != "human" {
                    return Err("Why: writing a retirement list needs ANVIL_APPROVER=human. Fix: export it for this one run; the dry print above is always allowed.".into());
                }
                perform(Effect::WriteSpec { path: out.to_string(), text: text.clone() });
            }
            println!("{text}");
            Ok(())
        }
        Some("feedback") => {
            let usage = "anvil feedback --signals <f> (--log <f> | --bench runs/bench-delta.json) [--wall <f>] [--out <f>]";
            let signals = read_text(require(args, "--signals", usage)?)?;
            let adjusted = if let Some(delta_path) = flag(args, "--bench") {
                let delta = parse_delta(&read_text(delta_path)?)?;
                feedback_from_delta(&signals, &delta)?
            } else {
                let log = read_text(require(args, "--log", usage)?)?;
                match flag(args, "--wall") {
                    Some(path) => feedback_text_with_wall(&signals, &log, &read_text(path)?)?,
                    None => feedback_text(&signals, &log)?,
                }
            };
            if let Some(out) = flag(args, "--out") {
                let approval = std::env::var("ANVIL_APPROVER").unwrap_or_default();
                if approval != "human" {
                    return Err("Why: writing feedback signals needs ANVIL_APPROVER=human. Fix: export it for this one run; the dry print above is always allowed.".into());
                }
                perform(Effect::WriteSpec { path: out.to_string(), text: adjusted.clone() });
            }
            println!("{adjusted}");
            Ok(())
        }
        Some("wall") => {
            let usage = "anvil wall --log runs/measurements.jsonl --min-families 2";
            let log = read_text(require(args, "--log", usage)?)?;
            let min_families = require(args, "--min-families", usage)?.parse::<usize>()
                .map_err(|_| "Why: --min-families must be a non-negative integer.".to_string())?;
            let audit = confirm_wall(&log, min_families)?;
            perform(Effect::WriteWall {
                path: "runs/wall.json".into(),
                text: wall_text(&audit, min_families),
            });
            println!("{:?}", audit.verdict);
            Ok(())
        }
        Some("delivery-check") => {
            let usage = "anvil delivery-check --log runs/measurements.jsonl --adr .aikit/decisions.md [--min-families 2]";
            let log = read_text(require(args, "--log", usage)?)?;
            let adr = read_text(require(args, "--adr", usage)?)?;
            let claims = article_claims(&log)?;
            let audit = verify_claims(&claims, &log, &adr)?;
            println!("evidence gate: {} claim row(s) verified", audit.rows);
            if let Some(value) = flag(args, "--min-families") {
                let min = value.parse::<usize>()
                    .map_err(|_| "Why: --min-families must be an integer.".to_string())?;
                let wall = confirm_wall(&log, min)?;
                println!("confirmation wall: {:?} ({} families)", wall.verdict, wall.families);
                if wall.verdict != crate::harness::WallVerdict::Confirm {
                    return Err("Why: delivery needs confirmation across independent families. Fix: add confirmed families or lower --min-families deliberately.".into());
                }
            }
            Ok(())
        }
        Some("article") => {
            let usage = "anvil article --log <f> [--out <f> | --claims <f> --adr <f>]";
            let log = read_text(require(args, "--log", usage)?)?;
            if let Some(claims_path) = flag(args, "--claims") {
                let claims = read_text(claims_path)?;
                let adr_path = flag(args, "--adr").unwrap_or(".aikit/decisions.md");
                let adr = read_text(adr_path)?;
                let audit = verify_claims(&claims, &log, &adr)?;
                println!("claim audit: {} row(s) verified against {adr_path}", audit.rows);
                for digest in &audit.digests { println!("  ok {digest}"); }
                return Ok(());
            }
            let claims = article_claims(&log)?;
            let out = flag(args, "--out").unwrap_or("runs/claims.md");
            perform(Effect::WriteArticle { path: out.to_string(), text: claims });
            Ok(())
        }
        Some("propose") => {
            let usage = "anvil propose --signals signals.json [--out proposal.json]";
            let text = read_text(require(args, "--signals", usage)?)?;
            let flow = Workflow::from_analyst(text)?;
            let proposal = spec_text(flow.spec().ok_or_else(|| "Why: no proposal was produced.".to_string())?);
            if let Some(out) = flag(args, "--out") {
                let approval = std::env::var("ANVIL_APPROVER").unwrap_or_default();
                if approval != "human" {
                    return Err("Why: writing an analyst proposal needs ANVIL_APPROVER=human. Fix: export it for this one run; the dry print above is always allowed.".into());
                }
                perform(Effect::WriteSpec { path: out.to_string(), text: proposal.clone() });
            }
            println!("state: {}", flow.state_name());
            println!("{proposal}");
            Ok(())
        }
        Some("apply-proposal") => {
            let usage = "ANVIL_APPROVER=human anvil apply-proposal --signals <f> --gguf <f> --tensor <n> --out <f>";
            let approval = std::env::var("ANVIL_APPROVER").unwrap_or_default();
            if approval != "human" {
                return Err("Why: an analyst proposal cannot be applied without human approval. Fix: set ANVIL_APPROVER=human for this one run.".into());
            }
            let text = read_text(require(args, "--signals", usage)?)?;
            let gguf = require(args, "--gguf", usage)?;
            crate::chain::check_edit_parent(gguf)?;
            let mapped = mmap::Mmap::open(gguf)?;
            let tensor = require(args, "--tensor", usage)?;
            let out = require(args, "--out", usage)?.to_string();
            let (flow, effect) = Workflow::from_analyst(text)?
                .approve(&approval)?.validate(30)?
                .edit(mapped.as_slice(), tensor, out)?;
            perform_edit(effect, mapped, gguf);
            println!("state: {}", flow.state_name());
            Ok(())
        }
        Some("harness") => {
            let usage = "anvil harness freeze|regrade|control|report ...";
            match args.get(1).map(String::as_str) {
                Some("freeze") => {
                    let items = item_set(require(args, "--items", usage)?)?;
                    let pin = flag(args, "--pin").unwrap_or("anvil-frozen");
                    let m = freeze(&items, pin);
                    let out = flag(args, "--out").unwrap_or("runs/manifest.json");
                    if let Some(parent) = std::path::Path::new(out).parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    fs::write(out, manifest_text(&m))
                        .map_err(|e| format!("Why: cannot write {out}: {e}"))?;
                    println!("Frozen {} items: hash {:016x} -> {out}", m.ids.len(), m.hash);
                    Ok(())
                }
                Some("regrade") => {
                    let items = item_set(require(args, "--items", usage)?)?;
                    let man = manifest(require(args, "--manifest", usage)?)?;
                    let gens = generations(require(args, "--gens", usage)?)?;
                    let speed = flag(args, "--speed").and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
                    let m = regrade_with_speed(&items, &man, &gens, speed)?;
                    println!("Regrade {}/{} qualityPerSec {:.3}", m.passed, m.total, m.quality_per_sec());
                    Ok(())
                }
                Some("score-probe") => {
                    let usage = "anvil harness score-probe --probe-out <f> --base <f>";
                    let text = read_text(require(args, "--probe-out", usage)?)?;
                    let candidate = metrics_from_probe_stdout(&text)?;
                    let base = metrics(require(args, "--base", usage)?)?;
                    let controls: Vec<Metrics> = many(args, "--control")
                        .into_iter().map(metrics).collect::<Result<_, _>>()?;
                    let verdict = judge(base, candidate, &controls, 0.0);
                    let report = Report::new(candidate, verdict, 0);
                    perform_with_family(Effect::WriteReport {
                        path: "runs/report.json".into(),
                        text: crate::harness::report_text(&report),
                        log_line: format!(
                            "{{\"spec_digest\":\"{:016x}\",\"manifest_hash\":0,\"passed\":{},\"total\":{},\"median_tok_s\":{:.3},\"qualityPerSec\":{:.3},\"verdict\":\"{:?}\"}}",
                            0, candidate.passed, candidate.total, candidate.median_tok_s,
                            candidate.quality_per_sec(), verdict
                        ),
                    }, flag(args, "--family"));
                    Ok(())
                }
                Some("control") => {
                    let usage = "anvil harness control --seed 42 --n 10 --count 3";
                    let seed = require(args, "--seed", usage)?.parse::<u64>()
                        .map_err(|_| "Why: --seed must be an integer.".to_string())?;
                    let n = require(args, "--n", usage)?.parse::<usize>()
                        .map_err(|_| "Why: --n must be an integer.".to_string())?;
                    let count = require(args, "--count", usage)?.parse::<usize>()
                        .map_err(|_| "Why: --count must be an integer.".to_string())?;
                    println!("{:?}", control_indices(seed, n, count));
                    Ok(())
                }
                Some("report") => {
                    let usage = "anvil harness report --items <f> --manifest <f> --gens <f> --base <f> --candidate <f>";
                    let items = item_set(require(args, "--items", usage)?)?;
                    let man = manifest(require(args, "--manifest", usage)?)?;
                    let gens = generations(require(args, "--gens", usage)?)?;
                    let speed = flag(args, "--speed").and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
                    let mut candidate = regrade_with_speed(&items, &man, &gens, speed)?;
                    let base = metrics(require(args, "--base", usage)?)?;
                    for control_path in many(args, "--control") {
                        let _ = metrics(control_path)?;
                    }
                    if let Some(path) = flag(args, "--candidate") {
                        candidate = metrics(path)?;
                    }
                    let verdict = judge(base, candidate, &[], 0.0);
                    let report = Report::new(candidate, verdict, man.hash);
                    perform_with_family(Effect::WriteReport {
                        path: "runs/report.json".into(),
                        text: crate::harness::report_text(&report),
                        log_line: format!(
                            "{{\"spec_digest\":\"{:016x}\",\"manifest_hash\":{},\"passed\":{},\"total\":{},\"median_tok_s\":{:.3},\"qualityPerSec\":{:.3},\"verdict\":\"{:?}\"}}",
                            0, man.hash, candidate.passed, candidate.total,
                            candidate.median_tok_s, candidate.quality_per_sec(), verdict
                        ),
                    }, flag(args, "--family"));
                    Ok(())
                }
                _ => Err(format!("Why: unknown harness action. Fix: {usage}")),
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_model(label: &str) -> (std::path::PathBuf, String) {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("anvil-fingerprint-{label}-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("model.bin");
        fs::write(&path, b"model-v1").unwrap();
        let text_path = path.to_str().unwrap().to_string();
        (dir, text_path)
    }

    #[test]
    fn outcomes_text_empty_is_empty() {
        let items: &[(&str, &str, bool)] = &[];
        assert_eq!(outcomes_text(items), "");
    }

    #[test]
    fn outcomes_text_single_item() {
        let items: &[(&str, &str, bool)] = &[("q1", "reasoning", true)];
        assert_eq!(outcomes_text(items), r#"{"id":"q1","category":"reasoning","passed":true}"#);
    }

    #[test]
    fn outcomes_text_multiple_items_preserve_order_and_bools() {
        let items: &[(&str, &str, bool)] = &[
            ("a", "x", true),
            ("b", "y", false),
            ("c", "z", true),
        ];
        assert_eq!(
            outcomes_text(items),
            concat!(
                r#"{"id":"a","category":"x","passed":true},"#,
                r#"{"id":"b","category":"y","passed":false},"#,
                r#"{"id":"c","category":"z","passed":true}"#,
            )
        );
    }

    #[test]
    fn outcomes_text_pins_unicode_and_escaped_strings() {
        let items: &[(&str, &str, bool)] = &[
            ("a\"b\\c", "x\ny\tz\rw", true),
            ("é中😀", "\u{0001}\u{001f}", false),
        ];
        assert_eq!(
            outcomes_text(items),
            concat!(
                r#"{"id":"a\"b\\c","category":"x\ny\tz\rw","passed":true},"#,
                r#"{"id":"é中😀","category":"\u0001\u001f","passed":false}"#,
            )
        );
    }

    #[test]
    fn outcomes_text_matches_legacy_per_item_format() {
        let items: &[(&str, &str, bool)] = &[
            ("plain", "family", true),
            ("a\"b\\c", "x\ny\tz\rw", false),
            ("é中😀", "\u{0001}\u{001f}", true),
            ("", "", false),
        ];
        let legacy = items.iter().map(|(id, category, passed)| {
            format!(
                "{{\"id\":{},\"category\":{},\"passed\":{}}}",
                json_str(id), json_str(category), passed
            )
        }).collect::<Vec<_>>().join(",");
        assert_eq!(outcomes_text(items), legacy);
    }

    #[test]
    fn jobs_parser_preserves_legacy_fallback_and_adds_auto() {
        assert_eq!(jobs_from_args(&[]).unwrap(), (1, false));
        assert_eq!(jobs_from_args(&["--jobs".into(), "4".into()]).unwrap(), (4, false));
        assert_eq!(jobs_from_args(&["--jobs".into(), "auto".into()]).unwrap(), (1, true));
        assert_eq!(jobs_from_args(&["--jobs".into(), "invalid".into()]).unwrap(), (1, false));
        assert!(jobs_from_args(&["--jobs".into(), "0".into()]).is_err());
    }

    #[test]
    fn fingerprint_sidecar_is_reused_and_invalidated_on_change() {
        let (dir, path) = temp_model("reuse");
        let first = model_fingerprint(&path).unwrap();
        let sidecar = format!("{path}.anvil-fingerprint.json");
        assert!(Path::new(&sidecar).exists());
        let root = Json::parse(&fs::read_to_string(&sidecar).unwrap()).unwrap();
        assert_eq!(root.get("fingerprint").and_then(Json::as_str), Some(first.as_str()));
        assert_eq!(model_fingerprint(&path).unwrap(), first);
        fs::write(&path, b"model-v2").unwrap();
        let second = model_fingerprint(&path).unwrap();
        assert_ne!(first, second);
        let root = Json::parse(&fs::read_to_string(&sidecar).unwrap()).unwrap();
        assert_eq!(root.get("fingerprint").and_then(Json::as_str), Some(second.as_str()));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn corrupt_fingerprint_sidecar_falls_back_to_hashing() {
        let (dir, path) = temp_model("corrupt");
        let expected = model_fingerprint(&path).unwrap();
        fs::write(format!("{path}.anvil-fingerprint.json"), "not json").unwrap();
        assert_eq!(model_fingerprint(&path).unwrap(), expected);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn synthetic_child_fingerprint_matches_disk_hash_and_sidecar() {
        let (dir, _) = temp_model("synthetic");
        let source = b"0123456789abcdef0123456789abcdef".to_vec();
        let patch = crate::gguf::TensorPatch { offset: 4, bytes: b"ZZZZZ".to_vec() };
        let edited = patch.apply_to(&source);
        let child = dir.join("child.bin");
        fs::write(&child, &edited).unwrap();
        let child_path = child.to_str().unwrap().to_string();
        let patched_end = patch.offset + patch.bytes.len();
        let fp = crate::baseline::fingerprint_segments(&[
            &source[..patch.offset], &patch.bytes, &source[patched_end..],
        ]);
        // Direct hash of exactly the bytes written to disk must agree.
        let mut direct = Fingerprint::new();
        direct.update(&fs::read(&child).unwrap());
        assert_eq!(fp, direct.finish());
        // The emitted sidecar carries that value and passes shell validation.
        emit_model_fingerprint_sidecar(&child_path, &fp).unwrap();
        let sidecar = format!("{child_path}.anvil-fingerprint.json");
        let text = fs::read_to_string(&sidecar).unwrap();
        let metadata = fs::metadata(&child).unwrap();
        assert_eq!(validate_fingerprint_sidecar(&text, &metadata), Some(fp.clone()));
        // Forcing shell.rs to hash from disk yields the very same value.
        fs::remove_file(&sidecar).unwrap();
        assert_eq!(model_fingerprint(&child_path).unwrap(), fp);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sidecar_with_wrong_size_or_mtime_is_rejected() {
        let (dir, path) = temp_model("validate");
        let fp = model_fingerprint(&path).unwrap();
        let metadata = fs::metadata(&path).unwrap();
        let identity = file_identity(&metadata);
        let modified = modified_ns(&metadata).unwrap();
        let valid = fingerprint_sidecar_text(&metadata, &identity, modified, &fp);
        assert_eq!(validate_fingerprint_sidecar(&valid, &metadata), Some(fp.clone()));
        let wrong_size = valid.replace(
            &format!("\"size\":{}", metadata.len()),
            &format!("\"size\":{}", metadata.len() + 1),
        );
        assert_ne!(wrong_size, valid);
        assert_eq!(validate_fingerprint_sidecar(&wrong_size, &metadata), None);
        let wrong_mtime = valid.replace(&format!("\"modified_ns\":{modified}"), "\"modified_ns\":0");
        assert_ne!(wrong_mtime, valid);
        assert_eq!(validate_fingerprint_sidecar(&wrong_mtime, &metadata), None);
        fs::remove_dir_all(dir).unwrap();
    }
}
