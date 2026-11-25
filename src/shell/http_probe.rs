//! Std-only localhost chat-completion transport used by the imperative shell.
//! No TLS, proxies, external crates or credential-bearing headers.

use crate::json::Json;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_PROPS_BYTES: usize = 256 * 1024;
const MAX_AUTO_JOBS: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub struct ProbeAnswer {
    pub text: String,
    pub tok_s: f64,
}

#[derive(Clone, Debug)]
pub struct HttpProbe {
    host: String,
    port: u16,
    path: String,
    model: String,
    max_tokens: u32,
    timeout: Duration,
    max_response_bytes: usize,
}

impl HttpProbe {
    pub fn new(
        url: &str,
        model: &str,
        max_tokens: u32,
        timeout_ms: u64,
        max_response_bytes: usize,
    ) -> Result<Self, String> {
        let (host, port, path) = parse_loopback_url(url)?;
        if max_tokens == 0 {
            return Err("Why: --max-tokens must be a positive integer. Fix: use a value >= 1.".into());
        }
        if timeout_ms == 0 {
            return Err("Why: --timeout-ms must be a positive integer. Fix: use a value >= 1.".into());
        }
        if max_response_bytes == 0 {
            return Err("Why: --max-response-bytes must be a positive integer. Fix: use a value >= 1.".into());
        }
        Ok(Self {
            host,
            port,
            path,
            model: model.to_string(),
            max_tokens,
            timeout: Duration::from_millis(timeout_ms),
            max_response_bytes,
        })
    }

    pub fn identity(&self) -> String {
        if self.host.contains(':') {
            format!("http://[{}]:{}{}", self.host, self.port, self.path)
        } else {
            format!("http://{}:{}{}", self.host, self.port, self.path)
        }
    }

    pub fn probe(&self, prompt: &str) -> Result<ProbeAnswer, String> {
        let deadline = Instant::now() + self.timeout;
        let mut stream = self.connect(deadline)?;
        let body = request_body(&self.model, prompt, self.max_tokens);
        let request = format!(
            "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            self.path, self.host_header(), body.len(), body
        );
        stream.write_all(request.as_bytes())
            .map_err(|e| format!("Why: local inference request failed: {e}. Fix: check the server."))?;
        stream.flush().map_err(|e| format!("Why: local inference flush failed: {e}."))?;
        let raw = read_response(&mut stream, deadline, self.max_response_bytes)?;
        let body = parse_http_response(&raw)?;
        let text = String::from_utf8(body)
            .map_err(|_| "Why: local inference response was not UTF-8. Fix: check the server.")?;
        parse_completion(&text)
    }

    /// Discover llama.cpp's configured parallel slots with one bounded loopback GET.
    pub fn auto_jobs(&self) -> Result<usize, String> {
        let deadline = Instant::now() + self.timeout;
        let mut stream = self.connect(deadline)?;
        let request = format!(
            "GET /props HTTP/1.1\r\nHost: {}\r\nAccept: application/json\r\nConnection: close\r\n\r\n",
            self.host_header()
        );
        stream.write_all(request.as_bytes())
            .map_err(|e| format!("Why: could not request llama.cpp slot metadata: {e}. Fix: check the server."))?;
        stream.flush().map_err(|e| format!("Why: could not flush slot metadata request: {e}."))?;
        let raw = read_response(&mut stream, deadline, MAX_PROPS_BYTES)?;
        let body = parse_http_response(&raw)?;
        let text = String::from_utf8(body)
            .map_err(|_| "Why: llama.cpp slot metadata was not UTF-8. Fix: check the server.".to_string())?;
        let root = Json::parse(&text)
            .map_err(|e| format!("Why: could not parse llama.cpp slot metadata: {e}. Fix: check the server."))?;
        parse_slot_count(&root)
    }

    fn connect(&self, deadline: Instant) -> Result<TcpStream, String> {
        let mut last_error = None;
        for address in loopback_addresses(&self.host, self.port)? {
            let timeout = remaining(deadline)?;
            match TcpStream::connect_timeout(&address, timeout) {
                Ok(stream) => {
                    stream.set_read_timeout(Some(remaining(deadline)?))
                        .map_err(|e| format!("Why: could not set HTTP read timeout: {e}."))?;
                    stream.set_write_timeout(Some(remaining(deadline)?))
                        .map_err(|e| format!("Why: could not set HTTP write timeout: {e}."))?;
                    return Ok(stream);
                }
                Err(error) => {
                    if matches!(error.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) {
                        return Err("Why: local inference exceeded its HTTP timeout. Fix: raise --timeout-ms or check the server.".into());
                    }
                    last_error = Some(error);
                }
            }
        }
        Err(format!(
            "Why: local inference connection failed: {}. Fix: check the llama.cpp server.",
            last_error.map(|error| error.to_string()).unwrap_or_else(|| "no loopback address".into())
        ))
    }

    fn host_header(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

fn parse_slot_count(root: &Json) -> Result<usize, String> {
    match root.get("total_slots") {
        Some(Json::Int(value)) if *value > 0 => Ok((*value).min(MAX_AUTO_JOBS as i128) as usize),
        _ => Err("Why: llama.cpp /props has no positive integer total_slots. Fix: use a llama.cpp server or pass --jobs N.".into()),
    }
}

fn loopback_addresses(host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
    if host == "localhost" {
        return Ok(vec![
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), port),
        ]);
    }
    let ip = host.parse::<IpAddr>()
        .map_err(|_| "Why: local inference host is not an IP address. Fix: use 127.0.0.1, localhost or [::1].".to_string())?;
    if !ip.is_loopback() {
        return Err("Why: local inference host is outside loopback. Fix: use 127.0.0.1, localhost or [::1].".into());
    }
    Ok(vec![SocketAddr::new(ip, port)])
}

fn remaining(deadline: Instant) -> Result<Duration, String> {
    let now = Instant::now();
    if now >= deadline {
        return Err("Why: local inference exceeded its HTTP timeout. Fix: raise --timeout-ms or check the server.".into());
    }
    Ok(deadline - now)
}

fn read_response(
    stream: &mut TcpStream,
    deadline: Instant,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        stream.set_read_timeout(Some(remaining(deadline)?))
            .map_err(|e| format!("Why: could not set HTTP read timeout: {e}."))?;
        let read = stream.read(&mut buffer).map_err(|e| {
            if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock {
                "Why: local inference exceeded its HTTP timeout. Fix: raise --timeout-ms or check the server.".into()
            } else {
                format!("Why: local inference response failed: {e}. Fix: check the server.")
            }
        })?;
        if read == 0 { break; }
        if bytes.len().saturating_add(read) > max_bytes {
            return Err(format!(
                "Why: local inference response exceeded {max_bytes} bytes. Fix: lower --max-tokens or raise --max-response-bytes deliberately."
            ));
        }
        bytes.extend_from_slice(&buffer[..read]);
    }
    Ok(bytes)
}

fn parse_loopback_url(url: &str) -> Result<(String, u16, String), String> {
    let rest = url.strip_prefix("http://")
        .ok_or_else(|| "Why: --probe-http must be an absolute HTTP loopback URL. Fix: use http://127.0.0.1:8089/v1/chat/completions.".to_string())?;
    if rest.contains('@') {
        return Err("Why: --probe-http must not contain user information. Fix: use a plain loopback URL.".into());
    }
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    let (host, port) = if authority.starts_with('[') {
        let end = authority.find(']')
            .ok_or_else(|| "Why: --probe-http has an invalid IPv6 authority. Fix: use [::1]:port.".to_string())?;
        let host = &authority[1..end];
        let suffix = &authority[end + 1..];
        let port = if suffix.is_empty() { 80 } else {
            suffix.strip_prefix(':')
                .ok_or_else(|| "Why: --probe-http has an invalid IPv6 port. Fix: use [::1]:port.".to_string())?
                .parse::<u16>()
                .map_err(|_| "Why: --probe-http has an invalid port. Fix: use an integer from 1 to 65535.")?
        };
        (host.to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (
                host.to_string(),
                port.parse::<u16>().map_err(|_| "Why: --probe-http has an invalid port. Fix: use an integer from 1 to 65535.")?,
            ),
            None => (authority.to_string(), 80),
        }
    };
    let normalized = host.trim_matches('[').trim_matches(']').to_ascii_lowercase();
    if !matches!(normalized.as_str(), "localhost" | "127.0.0.1" | "::1") {
        return Err("Why: --probe-http accepts only localhost, 127.0.0.1 or [::1]. Fix: use a loopback URL.".into());
    }
    if port == 0 {
        return Err("Why: --probe-http port must be positive. Fix: use a port from 1 to 65535.".into());
    }
    Ok((normalized, port, path.to_string()))
}

fn request_body(model: &str, prompt: &str, max_tokens: u32) -> String {
    Json::Obj(vec![
        ("model".into(), Json::Str(model.to_string())),
        ("messages".into(), Json::Arr(vec![Json::Obj(vec![
            ("role".into(), Json::Str("user".into())),
            ("content".into(), Json::Str(prompt.to_string())),
        ])])),
        ("max_tokens".into(), Json::Int(max_tokens as i128)),
        ("temperature".into(), Json::Num(0.0)),
    ]).to_text()
}

fn parse_http_response(raw: &[u8]) -> Result<Vec<u8>, String> {
    let header_end = raw.windows(4).position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| "Why: local inference response has no complete HTTP headers. Fix: check the server.".to_string())?;
    if header_end > MAX_HEADER_BYTES {
        return Err("Why: local inference response headers are too large. Fix: check the server.".into());
    }
    let header = std::str::from_utf8(&raw[..header_end])
        .map_err(|_| "Why: local inference response headers were not UTF-8. Fix: check the server.")?;
    let mut lines = header.split("\r\n");
    let status = lines.next().unwrap_or_default();
    let code = status.split_whitespace().nth(1).and_then(|value| value.parse::<u16>().ok())
        .ok_or_else(|| "Why: local inference returned a malformed HTTP status. Fix: check the server.".to_string())?;
    if !(200..300).contains(&code) {
        return Err(format!("Why: local inference returned HTTP {code}. Fix: check the llama.cpp server and model."));
    }
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let body = &raw[header_end + 4..];
    let chunked = headers.get("transfer-encoding")
        .map(|value| value.split(',').any(|part| part.trim().eq_ignore_ascii_case("chunked")))
        .unwrap_or(false);
    let length = headers.get("content-length").map(|value| value.parse::<usize>()).transpose()
        .map_err(|_| "Why: local inference returned an invalid Content-Length. Fix: check the server.")?;
    if chunked && length.is_some() {
        return Err("Why: local inference returned conflicting HTTP framing. Fix: check the server.".into());
    }
    if chunked { return decode_chunked(body); }
    if let Some(length) = length {
        if body.len() != length {
            return Err("Why: local inference response length does not match Content-Length. Fix: check the server or retry.".into());
        }
        return Ok(body.to_vec());
    }
    Ok(body.to_vec())
}

fn decode_chunked(body: &[u8]) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    let mut position = 0usize;
    loop {
        let line_end = body[position..].windows(2).position(|window| window == b"\r\n")
            .map(|index| position + index)
            .ok_or_else(|| "Why: local inference returned a truncated chunk header. Fix: check the server.".to_string())?;
        let line = std::str::from_utf8(&body[position..line_end])
            .map_err(|_| "Why: local inference returned a non-UTF-8 chunk header. Fix: check the server.")?;
        let size_text = line.split(';').next().unwrap_or_default().trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| "Why: local inference returned an invalid chunk size. Fix: check the server.")?;
        position = line_end + 2;
        if size == 0 {
            while position < body.len() {
                let trailer_end = body[position..].windows(2).position(|window| window == b"\r\n")
                    .map(|index| position + index)
                    .ok_or_else(|| "Why: local inference returned truncated trailers. Fix: check the server.".to_string())?;
                if trailer_end == position { return Ok(output); }
                position = trailer_end + 2;
            }
            return Ok(output);
        }
        let end = position.checked_add(size)
            .ok_or_else(|| "Why: local inference chunk size overflowed. Fix: check the server.")?;
        if end.checked_add(2).map_or(true, |value| value > body.len()) {
            return Err("Why: local inference returned a truncated chunk body. Fix: check the server.".into());
        }
        output.extend_from_slice(&body[position..end]);
        if &body[end..end + 2] != b"\r\n" {
            return Err("Why: local inference returned a malformed chunk terminator. Fix: check the server.".into());
        }
        position = end + 2;
    }
}

fn parse_completion(text: &str) -> Result<ProbeAnswer, String> {
    let root = Json::parse(text)?;
    let choices = root.get("choices").and_then(Json::as_array)
        .ok_or_else(|| "Why: local server returned no choices array. Fix: verify the endpoint.".to_string())?;
    let content = choices.first().and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("content")).and_then(Json::as_str)
        .ok_or_else(|| "Why: local server returned no message content. Fix: verify the endpoint.".to_string())?;
    let timings = root.get("timings");
    let predicted_per_second = timings.and_then(|value| value.get("predicted_per_second")).and_then(Json::as_f64);
    let predicted_time = timings.and_then(|value| value.get("predicted_time")).and_then(Json::as_f64);
    let predicted_n = timings.and_then(|value| value.get("predicted_n")).and_then(Json::as_f64)
        .or_else(|| root.get("usage").and_then(|usage| usage.get("completion_tokens")).and_then(Json::as_f64));
    let tok_s = if let Some(value) = predicted_per_second.filter(|value| value.is_finite() && *value > 0.0) {
        round3(value)
    } else if let (Some(count), Some(seconds)) = (predicted_n, predicted_time) {
        if count.is_finite() && count >= 0.0 && seconds.is_finite() && seconds > 0.0 {
            round3(count / seconds)
        } else { 0.0 }
    } else { 0.0 };
    Ok(ProbeAnswer { text: content.trim().to_string(), tok_s })
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_body_is_utf8_json() {
        let body = request_body("local", "hello \"世界\"", 160);
        let root = Json::parse(&body).unwrap();
        assert_eq!(root.get("model").and_then(Json::as_str), Some("local"));
        assert_eq!(root.get("max_tokens").and_then(Json::as_u64), Some(160));
    }

    #[test]
    fn loopback_urls_are_strict() {
        assert_eq!(parse_loopback_url("http://127.0.0.1:8089/v1/chat").unwrap(), ("127.0.0.1".into(), 8089, "/v1/chat".into()));
        assert_eq!(parse_loopback_url("http://[::1]:8080/").unwrap(), ("::1".into(), 8080, "/".into()));
        for bad in ["https://127.0.0.1", "http://example.com", "http://user@127.0.0.1", "http://127.0.0.1:0"] {
            assert!(parse_loopback_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn slot_count_caps_large_servers_and_requires_integer_literals() {
        assert_eq!(parse_slot_count(&Json::parse(r#"{"total_slots":65}"#).unwrap()).unwrap(), 64);
        assert_eq!(parse_slot_count(&Json::parse(r#"{"total_slots":4}"#).unwrap()).unwrap(), 4);
        for text in [r#"{"total_slots":0}"#, r#"{"total_slots":4.0}"#, r#"{"total_slots":-1}"#] {
            assert!(parse_slot_count(&Json::parse(text).unwrap()).is_err(), "{text}");
        }
    }

    #[test]
    fn localhost_uses_only_bounded_loopback_addresses() {
        let addresses = loopback_addresses("localhost", 8080).unwrap();
        assert_eq!(addresses.len(), 2);
        assert!(addresses.iter().all(|address| address.ip().is_loopback()));
        assert_eq!(loopback_addresses("127.0.0.1", 8080).unwrap()[0].port(), 8080);
        assert_eq!(loopback_addresses("::1", 8080).unwrap()[0].port(), 8080);
        assert!(loopback_addresses("example.com", 8080).is_err());
    }

    #[test]
    fn content_length_and_chunked_responses_parse() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(parse_http_response(raw).unwrap(), b"{}");
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n";
        assert_eq!(parse_http_response(raw).unwrap(), b"{}");
    }

    #[test]
    fn completion_timing_matches_adapter() {
        let answer = parse_completion(r#"{"choices":[{"message":{"content":" hi "}}],"timings":{"predicted_per_second":12.3456}}"#).unwrap();
        assert_eq!(answer.text, "hi");
        assert_eq!(answer.tok_s, 12.346);
        let answer = parse_completion(r#"{"choices":[{"message":{"content":"x"}}],"timings":{"predicted_n":10,"predicted_time":2}}"#).unwrap();
        assert_eq!(answer.tok_s, 5.0);
    }
}
