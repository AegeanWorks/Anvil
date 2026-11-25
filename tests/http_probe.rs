use anvil::shell::http_probe::HttpProbe;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

#[test]
fn rust_http_probe_parses_chunked_loopback_response() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut buffer = [0u8; 1024];
        loop {
            let read = stream.read(&mut buffer).unwrap();
            request.extend_from_slice(&buffer[..read]);
            if request.windows(4).any(|window| window == b"\r\n\r\n") { break; }
        }
        let headers = String::from_utf8_lossy(&request);
        assert!(headers.starts_with("POST /v1/chat/completions HTTP/1.1"));
        let length = headers.lines().find_map(|line| {
            line.to_ascii_lowercase().strip_prefix("content-length:").and_then(|value| value.trim().parse::<usize>().ok())
        }).unwrap();
        let body_start = request.windows(4).position(|window| window == b"\r\n\r\n").unwrap() + 4;
        while request.len() < body_start + length {
            let read = stream.read(&mut buffer).unwrap();
            request.extend_from_slice(&buffer[..read]);
        }
        let body = String::from_utf8_lossy(&request[body_start..body_start + length]);
        assert!(body.contains("hello"));
        let response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n57\r\n{\"choices\":[{\"message\":{\"content\":\" hi \"}}],\"timings\":{\"predicted_per_second\":12.3456}}\r\n0\r\n\r\n";
        stream.write_all(response).unwrap();
    });

    let probe = HttpProbe::new(
        &format!("http://127.0.0.1:{port}/v1/chat/completions"),
        "local", 160, 5000, 1024 * 1024,
    ).unwrap();
    let answer = probe.probe("hello").unwrap();
    assert_eq!(answer.text, "hi");
    assert_eq!(answer.tok_s, 12.346);
    server.join().unwrap();
}

#[test]
fn rust_http_probe_enforces_deadline() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = [0u8; 1024];
        let _ = stream.read(&mut buffer);
        thread::sleep(Duration::from_millis(200));
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
    });
    let probe = HttpProbe::new(
        &format!("http://127.0.0.1:{port}/"), "local", 1, 20, 1024,
    ).unwrap();
    let error = probe.probe("x").unwrap_err();
    assert!(error.contains("timeout"), "{error}");
    server.join().unwrap();
}
