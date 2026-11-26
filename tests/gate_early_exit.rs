// Early screen stops for `anvil gate --stop-on-floor`: the after arm must stop
// after the first exam file whose observed family falls at or below the floor,
// never probe the tail, and say so in the report. A lower floor must run every
// file exactly like the ordinary gate.
use anvil::json::Json;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn unique_dir(label: &str) -> std::path::PathBuf {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("anvil-early-{label}-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_exam(dir: &std::path::Path, file: &str, category: &str, prefix: &str, count: usize) {
    let items = (0..count).map(|index| format!(
        "{{\"id\":\"{prefix}{index}\",\"family\":\"coding\",\"category\":\"{category}\",\"prompt\":\"{prefix}{index}\",\"checks\":[{{\"exact\":\"ok\"}}]}}"
    )).collect::<Vec<_>>().join(",");
    fs::write(dir.join(file), format!("{{\"name\":\"{category}\",\"items\":[{items}]}}")).unwrap();
}

fn write_mixed_exam(dir: &std::path::Path, file: &str, count: usize) {
    let mut items = Vec::new();
    for index in 0..count {
        items.push(format!("{{\"id\":\"a{index}\",\"family\":\"coding\",\"category\":\"alpha\",\"prompt\":\"a{index}\",\"checks\":[{{\"exact\":\"ok\"}}]}}"));
        items.push(format!("{{\"id\":\"b{index}\",\"family\":\"coding\",\"category\":\"beta\",\"prompt\":\"b{index}\",\"checks\":[{{\"exact\":\"ok\"}}]}}"));
    }
    fs::write(dir.join(file), format!("{{\"name\":\"mixed\",\"items\":[{}]}}", items.join(","))).unwrap();
}


fn read_request(stream: &mut std::net::TcpStream) -> String {
    let mut request = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        let read = stream.read(&mut buffer).unwrap();
        assert!(read > 0, "mock client closed before a complete request");
        request.extend_from_slice(&buffer[..read]);
        if let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&request[..end]);
            let length = headers.lines().find_map(|line| {
                line.to_ascii_lowercase().strip_prefix("content-length:")
                    .and_then(|value| value.trim().parse::<usize>().ok())
            }).unwrap_or(0);
            while request.len() < end + 4 + length {
                let read = stream.read(&mut buffer).unwrap();
                request.extend_from_slice(&buffer[..read]);
            }
            return String::from_utf8_lossy(&request).into_owned();
        }
    }
}

fn prompt_of(request: &str) -> String {
    let start = request.find("\"content\":\"").expect("request has message content") + "\"content\":\"".len();
    let rest = &request[start..];
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return out,
            '\\' => out.push(chars.next().expect("escape has a character")),
            other => out.push(other),
        }
    }
    panic!("unterminated content string in request");
}

fn serve(listener: TcpListener, decide: fn(&str) -> &'static str, stop: Arc<AtomicBool>) -> thread::JoinHandle<Vec<String>> {
    thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let mut prompts = Vec::new();
        while !stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).unwrap();
                    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                    let request = read_request(&mut stream);
                    let prompt = prompt_of(&request);
                    let body = format!(
                        "{{\"choices\":[{{\"message\":{{\"content\":\"{}\"}}}}],\"timings\":{{\"predicted_per_second\":1}}}}",
                        decide(&prompt)
                    );
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
                    prompts.push(prompt);
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(5)),
                Err(error) => panic!("mock accept failed: {error}"),
            }
        }
        prompts
    })
}

fn all_ok(_: &str) -> &'static str { "ok" }
fn alpha_ok(prompt: &str) -> &'static str { if prompt.starts_with('a') { "ok" } else { "bad" } }

struct Fixture {
    dir: std::path::PathBuf,
    report: std::path::PathBuf,
    before_url: String,
    after_url: String,
    before_stop: Arc<AtomicBool>,
    after_stop: Arc<AtomicBool>,
    before: thread::JoinHandle<Vec<String>>,
    after: thread::JoinHandle<Vec<String>>,
}

fn fixture(label: &str) -> Fixture {
    let dir = unique_dir(label);
    write_exam(&dir, "1-alpha.json", "alpha", "a", 4);
    write_exam(&dir, "2-beta.json", "beta", "b", 4);
    write_exam(&dir, "3-gamma.json", "gamma", "c", 4);
    let before_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let after_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let before_port = before_listener.local_addr().unwrap().port();
    let after_port = after_listener.local_addr().unwrap().port();
    let before_stop = Arc::new(AtomicBool::new(false));
    let after_stop = Arc::new(AtomicBool::new(false));
    Fixture {
        report: dir.join("gate.json"),
        before_url: format!("http://127.0.0.1:{before_port}/v1/chat/completions"),
        after_url: format!("http://127.0.0.1:{after_port}/v1/chat/completions"),
        before: serve(before_listener, all_ok, Arc::clone(&before_stop)),
        after: serve(after_listener, alpha_ok, Arc::clone(&after_stop)),
        before_stop,
        after_stop,
        dir,
    }
}

impl Fixture {
    fn run(self, floor: &str) -> (std::process::Output, Json, Vec<String>, Vec<String>) {
        let output = Command::new(env!("CARGO_BIN_EXE_anvil"))
            .args([
                "gate", "--exams", self.dir.to_str().unwrap(),
                "--before-http", &self.before_url, "--after-http", &self.after_url,
                "--jobs", "2", "--stop-on-floor", floor,
                "--out", self.report.to_str().unwrap(), "--timeout-ms", "5000",
            ])
            .output()
            .unwrap();
        self.before_stop.store(true, Ordering::SeqCst);
        self.after_stop.store(true, Ordering::SeqCst);
        let before = self.before.join().unwrap();
        let after = self.after.join().unwrap();
        assert!(output.status.success(), "gate failed: {}", String::from_utf8_lossy(&output.stderr));
        let report = Json::parse(&fs::read_to_string(&self.report).unwrap()).unwrap();
        fs::remove_dir_all(&self.dir).unwrap();
        (output, report, before, after)
    }
}

#[test]
fn floor_violation_stops_before_the_tail_is_probed() {
    let (output, report, before, after) = fixture("stop").run("-50");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(report.get("verdict").and_then(Json::as_str), Some("Incomplete"));
    assert_eq!(report.get("stopped_early").and_then(Json::as_bool), Some(true));
    assert_eq!(report.get("complete").and_then(Json::as_bool), Some(false));
    assert_eq!(report.get("pooled_p"), Some(&Json::Null), "no p-value from a partial run");
    assert_eq!(report.get("stop_exam").and_then(Json::as_str), Some("beta"));
    assert_eq!(report.get("stop_category").and_then(Json::as_str), Some("beta"));
    assert_eq!(report.get("stop_n").and_then(Json::as_u64), Some(4));
    assert_eq!(report.get("stop_before_pass").and_then(Json::as_u64), Some(4));
    assert_eq!(report.get("stop_after_pass").and_then(Json::as_u64), Some(0));
    assert_eq!(report.get("stop_delta_pp").and_then(Json::as_f64), Some(-100.0));
    assert_eq!(report.get("skipped_exams").and_then(Json::as_u64), Some(1));
    assert_eq!(report.get("items").and_then(Json::as_u64), Some(8), "the gamma tail never ran");
    let categories = report.get("categories").and_then(Json::as_array).unwrap();
    assert_eq!(categories.len(), 2, "alpha and the tripping beta are reported");
    assert_eq!(categories[0].get("category").and_then(Json::as_str), Some("alpha"));
    assert_eq!(categories[1].get("category").and_then(Json::as_str), Some("beta"));
    let mut after = after;
    after.sort();
    assert_eq!(after, vec!["a0", "a1", "a2", "a3", "b0", "b1", "b2", "b3"], "the gamma tail was never probed");
    assert_eq!(before.len(), 12, "the before arm always runs completely");
}

#[test]
fn a_floor_below_every_delta_runs_the_whole_gate() {
    let (output, report, _before, after) = fixture("full").run("-101");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(report.get("stopped_early").and_then(Json::as_bool), Some(false));
    assert_eq!(report.get("items").and_then(Json::as_u64), Some(12));
    let categories = report.get("categories").and_then(Json::as_array).unwrap();
    assert_eq!(categories.len(), 3);
    assert_eq!(after.len(), 12, "no file is skipped when the floor never trips");
    assert!(report.get("verdict").and_then(Json::as_str).is_some());
}

#[test]
fn a_non_negative_or_malformed_floor_is_refused() {
    let dir = unique_dir("floor");
    for floor in ["0", "5", "-nan", "abc"] {
        let output = Command::new(env!("CARGO_BIN_EXE_anvil"))
            .args([
                "gate", "--exams", dir.join("missing").to_str().unwrap(),
                "--before", "x", "--after", "y",
                "--stop-on-floor", floor, "--out", dir.join("unused.json").to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{floor} must be refused");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("--stop-on-floor"), "{floor}: {stderr}");
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_mixed_file_trips_on_its_failing_category() {
    // One exam file holds two families: alpha passes and beta fails. A blended
    // file delta would be -50pp and would not reach a -60pp floor, so the stop
    // must be evaluated per category like the complete gate's floor.
    let dir = unique_dir("mixed");
    write_mixed_exam(&dir, "1-mixed.json", 2);
    write_exam(&dir, "2-tail.json", "gamma", "c", 2);
    let before_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let after_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let before_port = before_listener.local_addr().unwrap().port();
    let after_port = after_listener.local_addr().unwrap().port();
    let before_stop = Arc::new(AtomicBool::new(false));
    let after_stop = Arc::new(AtomicBool::new(false));
    let before = serve(before_listener, all_ok, Arc::clone(&before_stop));
    let after = serve(after_listener, alpha_ok, Arc::clone(&after_stop));
    let report_path = dir.join("gate.json");
    let output = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "gate", "--exams", dir.to_str().unwrap(),
            "--before-http", &format!("http://127.0.0.1:{before_port}/v1/chat/completions"),
            "--after-http", &format!("http://127.0.0.1:{after_port}/v1/chat/completions"),
            "--jobs", "2", "--stop-on-floor", "-60",
            "--out", report_path.to_str().unwrap(), "--timeout-ms", "5000",
        ])
        .output()
        .unwrap();
    before_stop.store(true, Ordering::SeqCst);
    after_stop.store(true, Ordering::SeqCst);
    let before_prompts = before.join().unwrap();
    let after_prompts = after.join().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report = Json::parse(&fs::read_to_string(&report_path).unwrap()).unwrap();
    assert_eq!(report.get("stopped_early").and_then(Json::as_bool), Some(true), "{report:?}");
    assert_eq!(report.get("stop_exam").and_then(Json::as_str), Some("mixed"));
    assert_eq!(report.get("stop_category").and_then(Json::as_str), Some("beta"));
    assert_eq!(report.get("stop_n").and_then(Json::as_u64), Some(2));
    assert_eq!(report.get("stop_before_pass").and_then(Json::as_u64), Some(2));
    assert_eq!(report.get("stop_after_pass").and_then(Json::as_u64), Some(0));
    assert_eq!(report.get("stop_delta_pp").and_then(Json::as_f64), Some(-100.0));
    assert_eq!(report.get("skipped_exams").and_then(Json::as_u64), Some(1));
    assert_eq!(report.get("items").and_then(Json::as_u64), Some(4));
    assert_eq!(before_prompts.len(), 6);
    let mut after_prompts = after_prompts;
    after_prompts.sort();
    assert_eq!(after_prompts, vec!["a0", "a1", "b0", "b1"], "the tail file was never probed");
    fs::remove_dir_all(&dir).unwrap();
}



