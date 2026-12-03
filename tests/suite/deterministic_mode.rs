// `--deterministic` pins one probe at a time and says so in the report.
// Concurrent requests to a multi-slot server change the batch composition from
// run to run, which changes sampled tokens: on the incumbent, the same 10 items
// scored 0 in 15 of 15 sequential runs but flipped to 4 of 10 once in 5
// concurrent runs. Adoption evidence therefore needs the sequential mode.
use anvil::json::Json;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn unique_dir(label: &str) -> std::path::PathBuf {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("anvil-det-{label}-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_exam(dir: &std::path::Path, count: usize) -> std::path::PathBuf {
    let items = (0..count).map(|index| format!(
        "{{\"id\":\"q{index}\",\"family\":\"coding\",\"category\":\"bugfix\",\"prompt\":\"p{index}\",\"checks\":[{{\"exact\":\"ok\"}}]}}"
    )).collect::<Vec<_>>().join(",");
    let path = dir.join("exam.json");
    fs::write(&path, format!("{{\"name\":\"calibrated-bugfix\",\"items\":[{items}]}}")).unwrap();
    path
}

fn read_request(stream: &mut std::net::TcpStream) -> String {
    let mut request = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        let read = stream.read(&mut buffer).unwrap();
        assert!(read > 0, "mock client closed early");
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

fn serve(listener: TcpListener) -> (Arc<AtomicBool>, thread::JoinHandle<usize>) {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let handle = thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        // One thread per connection, so the counter can actually exceed 1 and
        // the deterministic-mode assertion is able to fail on a regression.
        let in_flight = Arc::new(Mutex::new(0usize));
        let peak = Arc::new(Mutex::new(0usize));
        let mut conns = Vec::new();
        while !flag.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let mut stream = stream;
                    stream.set_nonblocking(false).unwrap();
                    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                    let in_flight = Arc::clone(&in_flight);
                    let peak = Arc::clone(&peak);
                    conns.push(thread::spawn(move || {
                        {
                            let mut count = in_flight.lock().unwrap();
                            *count += 1;
                            let mut max = peak.lock().unwrap();
                            if *count > *max { *max = *count; }
                        }
                        let _ = read_request(&mut stream);
                        let body = "{\"choices\":[{\"message\":{\"content\":\"ok\"}}],\"timings\":{\"predicted_per_second\":1}}";
                        let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
                        let mut count = in_flight.lock().unwrap();
                        *count -= 1;
                    }));
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(2)),
                Err(error) => panic!("mock accept failed: {error}"),
            }
        }
        for conn in conns { let _ = conn.join(); }
        let max_seen = *peak.lock().unwrap();
        max_seen
    });
    (stop, handle)
}

fn run_probe(dir: &std::path::Path, exam: &std::path::Path, url: &str, extra: &[&str]) -> std::process::Output {
    let mut args = vec![
        "probe-exam".to_string(), "--exam".into(), exam.display().to_string(),
        "--probe-http".into(), url.into(), "--rust-grading".into(),
        "--grader".into(), "node probes/grade_checks.mjs".into(),
        "--out".into(), dir.join("out.json").display().to_string(),
        "--timeout-ms".into(), "5000".into(),
    ];
    args.extend(extra.iter().map(|s| s.to_string()));
    Command::new(env!("CARGO_BIN_EXE_anvil")).args(&args).output().unwrap()
}

#[test]
fn deterministic_records_jobs_one_and_the_mode() {
    let dir = unique_dir("record");
    let exam = write_exam(&dir, 3);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/v1/chat/completions", listener.local_addr().unwrap().port());
    let (stop, handle) = serve(listener);
    let output = run_probe(&dir, &exam, &url, &["--deterministic"]);
    stop.store(true, Ordering::SeqCst);
    let max_concurrent = handle.join().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report = Json::parse(&fs::read_to_string(dir.join("out.json")).unwrap()).unwrap();
    assert_eq!(report.get("deterministic").and_then(Json::as_bool), Some(true), "{report:?}");
    assert_eq!(report.get("jobs").and_then(Json::as_u64), Some(1));
    assert_eq!(report.get("checks_passed").and_then(Json::as_u64), Some(3));
    assert_eq!(max_concurrent, 1, "only one request may be in flight");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn concurrent_probing_is_recorded_as_not_deterministic() {
    let dir = unique_dir("concurrent");
    let exam = write_exam(&dir, 3);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/v1/chat/completions", listener.local_addr().unwrap().port());
    let (stop, handle) = serve(listener);
    let output = run_probe(&dir, &exam, &url, &["--jobs", "2"]);
    stop.store(true, Ordering::SeqCst);
    handle.join().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report = Json::parse(&fs::read_to_string(dir.join("out.json")).unwrap()).unwrap();
    assert_eq!(report.get("deterministic").and_then(Json::as_bool), Some(false), "{report:?}");
    assert_eq!(report.get("jobs").and_then(Json::as_u64), Some(2));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn deterministic_refuses_a_concurrent_job_count() {
    let dir = unique_dir("refuse");
    let exam = write_exam(&dir, 2);
    let output = run_probe(&dir, &exam, "http://127.0.0.1:1/v1/chat/completions", &["--deterministic", "--jobs", "4"]);
    assert!(!output.status.success(), "--deterministic with --jobs 4 must be refused");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--deterministic"), "{stderr}");
    assert!(stderr.contains("--jobs"), "{stderr}");
    fs::remove_dir_all(&dir).unwrap();
}
