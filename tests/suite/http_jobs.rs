use anvil::json::Json;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Barrier};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

fn unique_dir() -> std::path::PathBuf {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("anvil-http-jobs-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_exam(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("exam.json");
    let items = (0..4).map(|index| format!(
        "{{\"id\":\"i{index}\",\"family\":\"coding\",\"category\":\"coding\",\"prompt\":\"x\",\"checks\":[{{\"exact\":\"x\"}}]}}"
    )).collect::<Vec<_>>().join(",");
    fs::write(&path, format!("{{\"name\":\"jobs\",\"items\":[{items}]}}")).unwrap();
    path
}

fn read_request(stream: &mut std::net::TcpStream) -> usize {
    let mut request = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        let read = stream.read(&mut buffer).unwrap();
        request.extend_from_slice(&buffer[..read]);
        if let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&request[..end]);
            let length = headers.lines().find_map(|line| {
                line.to_ascii_lowercase().strip_prefix("content-length:").and_then(|value| value.trim().parse::<usize>().ok())
            }).unwrap();
            while request.len() < end + 4 + length {
                let read = stream.read(&mut buffer).unwrap();
                request.extend_from_slice(&buffer[..read]);
            }
            return length;
        }
    }
}

#[test]
fn parallel_http_jobs_preserve_original_order() {
    let dir = unique_dir();
    let exam = write_exam(&dir);
    let out = dir.join("report.json");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let barrier = Arc::new(Barrier::new(5));
    let mut releases = Vec::new();
    let mut servers = Vec::new();
    for _ in 0..4 {
        let listener = listener.try_clone().unwrap();
        let barrier = Arc::clone(&barrier);
        let (sender, receiver) = mpsc::channel::<bool>();
        releases.push(sender);
        servers.push(thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            read_request(&mut stream);
            barrier.wait();
            assert!(receiver.recv().unwrap());
            let body = r#"{"choices":[{"message":{"content":"x"}}],"timings":{"predicted_per_second":1}}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        }));
    }

    let child = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "probe-exam", "--exam", exam.to_str().unwrap(),
            "--probe-http", &format!("http://127.0.0.1:{port}/"),
            "--jobs", "4", "--out", out.to_str().unwrap(), "--timeout-ms", "5000",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    barrier.wait();
    for release in releases.into_iter().rev() { release.send(true).unwrap(); }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report = Json::parse(&fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(report.get("jobs").and_then(Json::as_u64), Some(4));
    assert_eq!(report.get("items").and_then(Json::as_u64), Some(4));
    assert_eq!(report.get("checks_passed").and_then(Json::as_u64), Some(4));
    assert_eq!(report.get("failed_probes").and_then(Json::as_u64), Some(0));
    assert!(report.get("wall_elapsed_ms").and_then(Json::as_f64).unwrap() > 0.0);
    assert!(report.get("wall_items_per_sec").and_then(Json::as_f64).unwrap() > 0.0);
    let outcomes = report.get("outcomes").and_then(Json::as_array).unwrap();
    assert_eq!(outcomes.iter().map(|row| row.get("id").and_then(Json::as_str).unwrap()).collect::<Vec<_>>(), vec!["i0", "i1", "i2", "i3"]);
    for server in servers { server.join().unwrap(); }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn jobs_requires_rust_http_transport() {
    let dir = unique_dir();
    let exam = write_exam(&dir);
    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "probe-exam", "--exam", exam.to_str().unwrap(), "--probe", "unused",
            "--jobs", "2", "--out", dir.join("report.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("requires --probe-http"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn zero_jobs_is_refused() {
    let dir = unique_dir();
    let exam = write_exam(&dir);
    let result = Command::new(env!("CARGO_BIN_EXE_anvil"))
        .args([
            "probe-exam", "--exam", exam.to_str().unwrap(),
            "--probe-http", "http://127.0.0.1:1/", "--jobs", "0",
            "--out", dir.join("report.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("--jobs must be >= 1"));
    fs::remove_dir_all(dir).unwrap();
}
