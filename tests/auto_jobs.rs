use anvil::json::Json;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn unique_dir(label: &str) -> std::path::PathBuf {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("anvil-auto-jobs-{label}-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_exam(dir: &std::path::Path, count: usize) -> std::path::PathBuf {
    let path = dir.join("exam.json");
    let items = (0..count).map(|index| format!(
        "{{\"id\":\"i{index}\",\"family\":\"coding\",\"category\":\"coding\",\"prompt\":\"x\",\"checks\":[{{\"exact\":\"x\"}}]}}"
    )).collect::<Vec<_>>().join(",");
    fs::write(&path, format!("{{\"name\":\"auto-jobs\",\"items\":[{items}]}}")).unwrap();
    path
}

fn read_request(stream: &mut std::net::TcpStream) -> String {
    let mut request = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        let read = stream.read(&mut buffer).unwrap();
        if read == 0 {
            panic!("mock client closed before sending a complete request");
        }
        request.extend_from_slice(&buffer[..read]);
        if let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&request[..end]);
            let length = headers.lines().find_map(|line| {
                line.to_ascii_lowercase().strip_prefix("content-length:").and_then(|value| value.trim().parse::<usize>().ok())
            }).unwrap_or(0);
            while request.len() < end + 4 + length {
                let read = stream.read(&mut buffer).unwrap();
                request.extend_from_slice(&buffer[..read]);
            }
            return String::from_utf8_lossy(&request).into_owned();
        }
    }
}

fn accept_with_deadline(listener: &TcpListener) -> std::net::TcpStream {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                return stream;
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                assert!(Instant::now() < deadline, "mock server timed out waiting for a request");
                thread::sleep(Duration::from_millis(2));
            }
            Err(error) => panic!("mock server accept failed: {error}"),
        }
    }
}

fn serve(listener: TcpListener, props: String, completions: usize) -> thread::JoinHandle<(usize, usize)> {
    thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let mut props_requests = 0;
        let mut completion_requests = 0;
        for _ in 0..=completions {
            let mut stream = accept_with_deadline(&listener);
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let request = read_request(&mut stream);
            let body = if request.starts_with("GET /props ") {
                props_requests += 1;
                props.as_str()
            } else {
                completion_requests += 1;
                r#"{"choices":[{"message":{"content":"x"}}],"timings":{"predicted_per_second":1}}"#
            };
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        }
        (props_requests, completion_requests)
    })
}

fn serve_raw(listener: TcpListener, response: String, delay_ms: u64) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let mut stream = accept_with_deadline(&listener);
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let _ = read_request(&mut stream);
        thread::sleep(Duration::from_millis(delay_ms));
        let _ = stream.write_all(response.as_bytes());
    })
}

#[test]
fn auto_jobs_reads_slots_and_preserves_order() {
    let dir = unique_dir("slots");
    let exam = write_exam(&dir, 4);
    let out = dir.join("report.json");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = serve(listener, r#"{"total_slots":4}"#.to_string(), 4);

    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "probe-exam", "--exam", exam.to_str().unwrap(),
            "--probe-http", &format!("http://localhost:{port}/v1/chat/completions"),
            "--jobs", "auto", "--out", out.to_str().unwrap(), "--timeout-ms", "5000",
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let report = Json::parse(&fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(report.get("jobs").and_then(Json::as_u64), Some(4));
    assert_eq!(report.get("items").and_then(Json::as_u64), Some(4));
    assert_eq!(report.get("checks_passed").and_then(Json::as_u64), Some(4));
    assert_eq!(report.get("failed_probes").and_then(Json::as_u64), Some(0));
    let outcomes = report.get("outcomes").and_then(Json::as_array).unwrap();
    assert_eq!(outcomes.iter().map(|row| row.get("id").and_then(Json::as_str).unwrap()).collect::<Vec<_>>(), vec!["i0", "i1", "i2", "i3"]);
    assert_eq!(server.join().unwrap(), (1, 4));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn auto_jobs_refuses_invalid_slot_metadata() {
    for props in [
        "{}",
        r#"{"total_slots":0}"#,
        r#"{"total_slots":-1}"#,
        r#"{"total_slots":1.5}"#,
        r#"{"total_slots":4.0}"#,
        r#"{"total_slots":"4"}"#,
    ] {
        let dir = unique_dir("invalid");
        let exam = write_exam(&dir, 1);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = serve(listener, props.to_string(), 0);
        let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
            .args([
                "probe-exam", "--exam", exam.to_str().unwrap(),
                "--probe-http", &format!("http://127.0.0.1:{port}/"),
                "--jobs", "auto", "--out", dir.join("report.json").to_str().unwrap(),
                "--timeout-ms", "5000",
            ])
            .output()
            .unwrap();
        assert!(!result.status.success(), "{props}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("total_slots"), "{props}");
        assert_eq!(server.join().unwrap(), (1, 0));
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn auto_jobs_requires_http_transport() {
    let dir = unique_dir("command");
    let exam = write_exam(&dir, 1);
    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "probe-exam", "--exam", exam.to_str().unwrap(), "--probe", "unused",
            "--jobs", "auto", "--out", dir.join("report.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("--jobs auto requires --probe-http"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn auto_jobs_caps_workers_to_item_count() {
    let dir = unique_dir("cap");
    let exam = write_exam(&dir, 2);
    let out = dir.join("report.json");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = serve(listener, r#"{"total_slots":8}"#.to_string(), 2);
    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "probe-exam", "--exam", exam.to_str().unwrap(),
            "--probe-http", &format!("http://127.0.0.1:{port}/"),
            "--jobs", "auto", "--out", out.to_str().unwrap(), "--timeout-ms", "5000",
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let report = Json::parse(&fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(report.get("jobs").and_then(Json::as_u64), Some(2));
    assert_eq!(server.join().unwrap(), (1, 2));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn gate_auto_jobs_queries_identical_endpoints_once() {
    let dir = unique_dir("same-endpoint");
    let exam = write_exam(&dir, 1);
    let exams = dir.join("exams");
    fs::create_dir_all(&exams).unwrap();
    fs::copy(&exam, exams.join("exam.json")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = serve(listener, r#"{"total_slots":4}"#.to_string(), 2);
    let out = dir.join("report.json");
    let endpoint = format!("http://127.0.0.1:{port}/");
    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "gate", "--exams", exams.to_str().unwrap(),
            "--before-http", &endpoint, "--after-http", &endpoint,
            "--jobs", "auto", "--out", out.to_str().unwrap(), "--timeout-ms", "5000",
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let report = Json::parse(&fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(report.get("jobs").and_then(Json::as_u64), Some(1));
    assert_eq!(server.join().unwrap(), (1, 2));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn auto_jobs_refuses_empty_selections() {
    let dir = unique_dir("empty-probe");
    let exam = write_exam(&dir, 0);
    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "probe-exam", "--exam", exam.to_str().unwrap(),
            "--probe-http", "http://127.0.0.1:1/", "--jobs", "auto",
            "--out", dir.join("report.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("at least one selected exam item"));
    fs::remove_dir_all(dir).unwrap();

    let dir = unique_dir("empty-gate");
    let exams = dir.join("exams");
    fs::create_dir_all(&exams).unwrap();
    fs::write(exams.join("exam.json"), r#"{"name":"empty","items":[]}"#).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "gate", "--exams", exams.to_str().unwrap(),
            "--before-http", "http://127.0.0.1:1/", "--after-http", "http://127.0.0.1:1/",
            "--jobs", "auto", "--out", dir.join("report.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("at least one exam item"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn auto_jobs_refuses_metadata_transport_failures() {
    let cases = [
        ("HTTP/1.1 500 Internal Server Error\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}", "HTTP 500"),
        ("HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nnot-json", "parse llama.cpp"),
        ("HTTP/1.1 200 OK\r\nContent-Length: 99\r\nConnection: close\r\n\r\n{}", "length does not match"),
    ];
    for (response, expected) in cases {
        let dir = unique_dir("bad-transport");
        let exam = write_exam(&dir, 1);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = serve_raw(listener, response.to_string(), 0);
        let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
            .args([
                "probe-exam", "--exam", exam.to_str().unwrap(),
                "--probe-http", &format!("http://127.0.0.1:{port}/"), "--jobs", "auto",
                "--out", dir.join("report.json").to_str().unwrap(), "--timeout-ms", "1000",
            ])
            .output()
            .unwrap();
        assert!(!result.status.success(), "{response}");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(expected),
            "expected {expected:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        server.join().unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn auto_jobs_bounds_metadata_and_enforces_deadline() {
    let dir = unique_dir("oversize");
    let exam = write_exam(&dir, 1);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let body = "x".repeat(256 * 1024 + 1);
    let response = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
    let server = serve_raw(listener, response, 0);
    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "probe-exam", "--exam", exam.to_str().unwrap(),
            "--probe-http", &format!("http://127.0.0.1:{port}/"), "--jobs", "auto",
            "--out", dir.join("report.json").to_str().unwrap(), "--timeout-ms", "1000",
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("exceeded 262144 bytes"));
    server.join().unwrap();
    fs::remove_dir_all(dir).unwrap();

    let dir = unique_dir("deadline");
    let exam = write_exam(&dir, 1);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = serve_raw(listener, String::new(), 200);
    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "probe-exam", "--exam", exam.to_str().unwrap(),
            "--probe-http", &format!("http://127.0.0.1:{port}/"), "--jobs", "auto",
            "--out", dir.join("report.json").to_str().unwrap(), "--timeout-ms", "20",
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("timeout"));
    server.join().unwrap();
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn auto_jobs_reuses_baseline_without_contacting_before_server() {
    let dir = unique_dir("offline-cache");
    let exam = write_exam(&dir, 2);
    let exams = dir.join("exams");
    fs::create_dir_all(&exams).unwrap();
    fs::copy(&exam, exams.join("exam.json")).unwrap();
    let model = dir.join("model.bin");
    fs::write(&model, b"baseline-model").unwrap();
    let cache = dir.join("baseline.json");
    let before_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let before_port = before_listener.local_addr().unwrap().port();
    let before = serve(before_listener, r#"{"total_slots":2}"#.to_string(), 2);
    let save_after_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let save_after_port = save_after_listener.local_addr().unwrap().port();
    let save_after = serve(save_after_listener, r#"{"total_slots":4}"#.to_string(), 2);
    let save_out = dir.join("save.json");
    let save = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "gate", "--exams", exams.to_str().unwrap(),
            "--before-http", &format!("http://127.0.0.1:{before_port}/"),
            "--after-http", &format!("http://127.0.0.1:{save_after_port}/"),
            "--jobs", "auto", "--baseline-model", model.to_str().unwrap(),
            "--save-baseline", cache.to_str().unwrap(), "--out", save_out.to_str().unwrap(),
            "--timeout-ms", "5000",
        ])
        .output()
        .unwrap();
    assert!(save.status.success(), "{}", String::from_utf8_lossy(&save.stderr));
    assert_eq!(before.join().unwrap(), (1, 2));
    assert_eq!(save_after.join().unwrap(), (1, 2));

    let reuse_after_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let reuse_after_port = reuse_after_listener.local_addr().unwrap().port();
    let reuse_after = serve(reuse_after_listener, r#"{"total_slots":4}"#.to_string(), 2);
    let reuse_out = dir.join("reuse.json");
    let reuse = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "gate", "--exams", exams.to_str().unwrap(),
            "--before-http", &format!("http://127.0.0.1:{before_port}/"),
            "--after-http", &format!("http://127.0.0.1:{reuse_after_port}/"),
            "--jobs", "auto", "--baseline-model", model.to_str().unwrap(),
            "--reuse-before", cache.to_str().unwrap(), "--out", reuse_out.to_str().unwrap(),
            "--timeout-ms", "5000",
        ])
        .output()
        .unwrap();
    assert!(reuse.status.success(), "{}", String::from_utf8_lossy(&reuse.stderr));
    let report = Json::parse(&fs::read_to_string(&reuse_out).unwrap()).unwrap();
    assert_eq!(report.get("baseline_source").and_then(Json::as_str), Some("cache"));
    assert_eq!(report.get("jobs").and_then(Json::as_u64), Some(2));
    assert_eq!(reuse_after.join().unwrap(), (1, 2));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn gate_auto_jobs_uses_the_smaller_arm_slot_count() {
    let dir = unique_dir("gate");
    let exam = write_exam(&dir, 2);
    let exams = dir.join("exams");
    fs::create_dir_all(&exams).unwrap();
    fs::copy(&exam, exams.join("exam.json")).unwrap();
    let before_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let after_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let before_port = before_listener.local_addr().unwrap().port();
    let after_port = after_listener.local_addr().unwrap().port();
    let before = serve(before_listener, r#"{"total_slots":2}"#.to_string(), 2);
    let after = serve(after_listener, r#"{"total_slots":4}"#.to_string(), 2);
    let out = dir.join("report.json");

    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "gate", "--exams", exams.to_str().unwrap(),
            "--before-http", &format!("http://127.0.0.1:{before_port}/"),
            "--after-http", &format!("http://127.0.0.1:{after_port}/"),
            "--jobs", "auto", "--out", out.to_str().unwrap(), "--timeout-ms", "5000",
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let report = Json::parse(&fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(report.get("jobs").and_then(Json::as_u64), Some(2));
    assert_eq!(report.get("items").and_then(Json::as_u64), Some(2));
    assert_eq!(before.join().unwrap(), (1, 2));
    assert_eq!(after.join().unwrap(), (1, 2));
    fs::remove_dir_all(dir).unwrap();
}
