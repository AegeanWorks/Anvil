//! Std-only localhost chat-completion transport used by the imperative shell.
//! No TLS, proxies, external crates or credential-bearing headers.

use crate::json::{append_quoted, Json};
use std::borrow::Cow;
use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_PROPS_BYTES: usize = 256 * 1024;
const MAX_AUTO_JOBS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
struct ConnectionKey {
    host: String,
    port: u16,
}

thread_local! {
    /// One pooled keep-alive connection per probe worker (thread). Framed
    /// responses let a worker reuse its socket across items without reading to
    /// EOF and without leaking bytes from one probe into the next.
    static POOLED: RefCell<Option<(ConnectionKey, TcpStream)>> = const { RefCell::new(None) };
}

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
        let body = request_body(&self.model, prompt, self.max_tokens);
        let request = post_request(&self.path, &self.host_header(), &body);
        let max_bytes = self.max_response_bytes;
        IO_BUFFERS.with(|cell| {
            let mut io = cell.borrow_mut();
            self.with_pooled_connection(deadline, |stream| {
                stream.write_all(request.as_bytes()).map_err(|error| {
                    write_error(error, |error| format!("Why: local inference request failed: {error}. Fix: check the server."))
                })?;
                stream.flush().map_err(|error| {
                    write_error(error, |error| format!("Why: local inference flush failed: {error}."))
                })?;
                let keep_alive = read_framed_response(stream, deadline, max_bytes, &mut io)?;
                let body = parse_http_body(&io.raw).map_err(ConnError::Fatal)?;
                let text = std::str::from_utf8(&body)
                    .map_err(|_| ConnError::Fatal("Why: local inference response was not UTF-8. Fix: check the server.".into()))?;
                let answer = parse_completion(text).map_err(ConnError::Fatal)?;
                Ok((answer, keep_alive))
            })
        })
    }

    /// Discover llama.cpp's configured parallel slots with one bounded loopback GET.
    pub fn auto_jobs(&self) -> Result<usize, String> {
        let deadline = Instant::now() + self.timeout;
        let request = get_request(&self.host_header());
        IO_BUFFERS.with(|cell| {
            let mut io = cell.borrow_mut();
            self.with_pooled_connection(deadline, |stream| {
                stream.write_all(request.as_bytes()).map_err(|error| {
                    write_error(error, |error| format!("Why: could not request llama.cpp slot metadata: {error}. Fix: check the server."))
                })?;
                stream.flush().map_err(|error| {
                    write_error(error, |error| format!("Why: could not flush slot metadata request: {error}."))
                })?;
                let keep_alive = read_framed_response(stream, deadline, MAX_PROPS_BYTES, &mut io)?;
                let body = parse_http_body(&io.raw).map_err(ConnError::Fatal)?;
                let text = std::str::from_utf8(&body)
                    .map_err(|_| ConnError::Fatal("Why: llama.cpp slot metadata was not UTF-8. Fix: check the server.".into()))?;
                let root = Json::parse(text).map_err(|error| {
                    ConnError::Fatal(format!("Why: could not parse llama.cpp slot metadata: {error}. Fix: check the server."))
                })?;
                let jobs = parse_slot_count(&root).map_err(ConnError::Fatal)?;
                Ok((jobs, keep_alive))
            })
        })
    }

    fn connect(&self, deadline: Instant) -> Result<TcpStream, String> {
        let mut last_error = None;
        for address in loopback_addresses(&self.host, self.port)? {
            let timeout = remaining(deadline)?;
            match TcpStream::connect_timeout(&address, timeout) {
                Ok(stream) => {
                    set_timeouts(&stream, deadline)?;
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

    /// Reuse this worker's pooled socket. A peer-initiated close is detected
    /// while reading the framed response and retried once on a fresh socket,
    /// so an item still gets a result. The pool is thread-local, so workers
    /// never interleave bytes on a single connection.
    fn with_pooled_connection<T>(
        &self,
        deadline: Instant,
        mut action: impl FnMut(&mut TcpStream) -> Result<(T, bool), ConnError>,
    ) -> Result<T, String> {
        let key = ConnectionKey { host: self.host.clone(), port: self.port };
        POOLED.with(|cell| {
            let mut slot = cell.borrow_mut();
            let mut last_stale: Option<String> = None;
            for attempt in 0..2 {
                let mut stream = match slot.take() {
                    Some((stored, stream)) if stored == key => stream,
                    _ => self.connect(deadline)?,
                };
                set_timeouts(&stream, deadline)?;
                match action(&mut stream) {
                    Ok((value, keep_alive)) => {
                        if keep_alive { *slot = Some((key.clone(), stream)); }
                        return Ok(value);
                    }
                    Err(ConnError::Stale(error)) => {
                        last_stale = Some(error);
                        drop(stream);
                        if attempt == 1 { return Err(last_stale.unwrap()); }
                    }
                    Err(ConnError::Fatal(error)) => {
                        drop(stream);
                        return Err(error);
                    }
                }
            }
            Err(last_stale.unwrap_or_else(|| "Why: local inference transport failed. Fix: retry the probe.".into()))
        })
    }

    fn host_header(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

/// A closed/reset peer is retryable on a fresh socket; every other failure is
/// returned to the caller with the exact legacy error string.
enum ConnError {
    Stale(String),
    Fatal(String),
}

/// Framed-read outcome. Stale means the peer closed before the response was
/// complete, so the pooled socket must be replaced and the item retried.
enum ReadFailure {
    Stale(String),
    Fatal(String),
}

impl From<ReadFailure> for ConnError {
    fn from(value: ReadFailure) -> Self {
        match value {
            ReadFailure::Stale(text) => ConnError::Stale(text),
            ReadFailure::Fatal(text) => ConnError::Fatal(text),
        }
    }
}

fn write_error(error: std::io::Error, message: impl FnOnce(&std::io::Error) -> String) -> ConnError {
    let text = message(&error);
    if matches!(error.kind(), std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted) {
        ConnError::Stale(text)
    } else {
        ConnError::Fatal(text)
    }
}

fn set_timeouts(stream: &TcpStream, deadline: Instant) -> Result<(), String> {
    stream.set_read_timeout(Some(remaining(deadline)?))
        .map_err(|e| format!("Why: could not set HTTP read timeout: {e}."))?;
    stream.set_write_timeout(Some(remaining(deadline)?))
        .map_err(|e| format!("Why: could not set HTTP write timeout: {e}."))?;
    Ok(())
}

fn post_request(path: &str, host: &str, body: &str) -> String {
    format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

fn get_request(host: &str) -> String {
    format!("GET /props HTTP/1.1\r\nHost: {host}\r\nAccept: application/json\r\nContent-Length: 0\r\n\r\n")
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

enum Framing {
    Length(usize),
    Chunked,
    Close,
}

struct RequestFraming {
    header_end: usize,
    framing: Framing,
}

/// Shares header/status validation with parse_http_response so the framed read
/// and the legacy parser produce byte-for-byte identical error strings.
fn parse_request_framing(raw: &[u8]) -> Result<RequestFraming, String> {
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
    let mut transfer_encoding: Option<&str> = None;
    let mut content_length: Option<&str> = None;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim();
            let value = value.trim();
            if name.eq_ignore_ascii_case("transfer-encoding") {
                transfer_encoding = Some(value);
            }
            if name.eq_ignore_ascii_case("content-length") {
                content_length = Some(value);
            }
        }
    }
    let chunked = transfer_encoding
        .map(|value| value.split(',').any(|part| part.trim().eq_ignore_ascii_case("chunked")))
        .unwrap_or(false);
    let length = content_length.map(|value| value.parse::<usize>()).transpose()
        .map_err(|_| "Why: local inference returned an invalid Content-Length. Fix: check the server.")?;
    if chunked && length.is_some() {
        return Err("Why: local inference returned conflicting HTTP framing. Fix: check the server.".into());
    }
    let framing = if chunked {
        Framing::Chunked
    } else if let Some(length) = length {
        Framing::Length(length)
    } else {
        Framing::Close
    };
    Ok(RequestFraming { header_end, framing })
}

/// Buffered framing reader. Bytes already fetched from the socket stay here,
/// so header scanning can never swallow body bytes belonging to the next phase
/// (or to the next item on a reused connection).
/// Per-thread read buffers, reused across keep-alive requests so a probe
/// does not allocate and zero 8 KiB for every response.
struct IoBuffers {
    read: Box<[u8; 8192]>,
    raw: Vec<u8>,
}

thread_local! {
    static IO_BUFFERS: RefCell<IoBuffers> = RefCell::new(IoBuffers {
        read: Box::new([0u8; 8192]),
        raw: Vec::with_capacity(8192),
    });
}

struct FramedReader<'a> {
    stream: &'a mut TcpStream,
    buffer: &'a mut [u8],
    position: usize,
    filled: usize,
    deadline: Instant,
}

impl<'a> FramedReader<'a> {
    fn new(stream: &'a mut TcpStream, buffer: &'a mut [u8], deadline: Instant) -> Self {
        FramedReader { stream, buffer, position: 0, filled: 0, deadline }
    }

    /// Ensure at least one buffered byte is available; false means EOF.
    fn fill(&mut self) -> Result<bool, ReadFailure> {
        if self.position < self.filled { return Ok(true); }
        let read = read_some(self.stream, self.deadline, &mut self.buffer)?;
        self.position = 0;
        self.filled = read;
        Ok(read != 0)
    }

    fn byte(&mut self) -> Result<Option<u8>, ReadFailure> {
        if !self.fill()? { return Ok(None); }
        let value = self.buffer[self.position];
        self.position += 1;
        Ok(Some(value))
    }

    /// Consume exactly count bytes directly into an existing buffer. The old
    /// shape allocated a body Vec and then copied it into the response buffer,
    /// so every response paid two copies of its body.
    fn take_into(&mut self, out: &mut Vec<u8>, count: usize, eof_error: &str) -> Result<(), ReadFailure> {
        let target = out.len() + count;
        while out.len() < target {
            if !self.fill()? {
                // Headers already arrived: the peer truncated this response.
                // Retrying would duplicate the request, so surface the legacy
                // framing error instead of reconnecting.
                return Err(ReadFailure::Fatal(eof_error.to_string()));
            }
            let available = (self.filled - self.position).min(target - out.len());
            out.extend_from_slice(&self.buffer[self.position..self.position + available]);
            self.position += available;
        }
        Ok(())
    }

    /// Append up to count buffered bytes directly; returns how many were added.
    fn extend_up_to(&mut self, out: &mut Vec<u8>, count: usize) -> Result<usize, ReadFailure> {
        if !self.fill()? { return Ok(0); }
        let available = (self.filled - self.position).min(count);
        out.extend_from_slice(&self.buffer[self.position..self.position + available]);
        self.position += available;
        Ok(available)
    }

    /// Read a CRLF-terminated line, including its terminator; empty means EOF.
    fn line(&mut self) -> Result<Vec<u8>, ReadFailure> {
        let mut line = Vec::new();
        loop {
            match self.byte()? {
                None => return Ok(Vec::new()),
                Some(byte) => {
                    line.push(byte);
                    if line.len() >= 2 && &line[line.len() - 2..] == b"\r\n" { return Ok(line); }
                    if line.len() > MAX_HEADER_BYTES {
                        return Err(ReadFailure::Fatal("Why: local inference returned a truncated chunk header. Fix: check the server.".into()));
                    }
                }
            }
        }
    }
}

/// Read exactly one framed HTTP response (headers + body), never past its end.
fn read_framed_response(
    stream: &mut TcpStream,
    deadline: Instant,
    max_bytes: usize,
    io: &mut IoBuffers,
) -> Result<bool, ReadFailure> {
    let mut reader = FramedReader::new(stream, &mut io.read[..], deadline);
    let mut raw: &mut Vec<u8> = &mut io.raw;
    raw.clear();
    let framing = loop {
        if !reader.fill()? {
            return Err(ReadFailure::Stale("Why: local inference response has no complete HTTP headers. Fix: check the server.".into()));
        }
        let before = raw.len();
        raw.extend_from_slice(&reader.buffer[reader.position..reader.filled]);
        reader.position = reader.filled;
        // The terminator may straddle the previous chunk's last three bytes.
        let search_start = before.saturating_sub(3);
        if let Some(offset) = find_bytes(&raw[search_start..], b"\r\n\r\n") {
            let end = search_start + offset + 4;
            if end > MAX_HEADER_BYTES + 4 {
                return Err(ReadFailure::Fatal("Why: local inference response headers are too large. Fix: check the server.".into()));
            }
            let extra = raw.len() - end;
            raw.truncate(end);
            reader.position -= extra;
            if raw.len() > max_bytes {
                return Err(ReadFailure::Fatal(format!(
                    "Why: local inference response exceeded {max_bytes} bytes. Fix: lower --max-tokens or raise --max-response-bytes deliberately."
                )));
            }
            let info = parse_request_framing(raw).map_err(ReadFailure::Fatal)?;
            break info.framing;
        }
        if raw.len() > max_bytes {
            return Err(ReadFailure::Fatal(format!(
                "Why: local inference response exceeded {max_bytes} bytes. Fix: lower --max-tokens or raise --max-response-bytes deliberately."
            )));
        }
        if raw.len() > MAX_HEADER_BYTES + 4 {
            return Err(ReadFailure::Fatal("Why: local inference response headers are too large. Fix: check the server.".into()));
        }
    };
    let keep_alive = match framing {
        Framing::Length(length) => {
            if raw.len().saturating_add(length) > max_bytes {
                return Err(ReadFailure::Fatal(format!(
                    "Why: local inference response exceeded {max_bytes} bytes. Fix: lower --max-tokens or raise --max-response-bytes deliberately."
                )));
            }
            reader.take_into(&mut raw, length, "Why: local inference response length does not match Content-Length. Fix: check the server or retry.")?;
            true
        }
        Framing::Chunked => {
            read_chunked_body_into(&mut reader, raw, max_bytes)?;
            true
        }
        Framing::Close => {
            loop {
                let added = reader.extend_up_to(&mut raw, 8192)?;
                if added == 0 { break; }
                if raw.len() > max_bytes {
                    return Err(ReadFailure::Fatal(format!(
                        "Why: local inference response exceeded {max_bytes} bytes. Fix: lower --max-tokens or raise --max-response-bytes deliberately."
                    )));
                }
            }
            false
        }
    };
    Ok(keep_alive)
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() { return None; }
    haystack.windows(needle.len()).position(|window| window == needle)
}

fn read_some(stream: &mut TcpStream, deadline: Instant, buffer: &mut [u8]) -> Result<usize, ReadFailure> {
    stream.set_read_timeout(Some(remaining(deadline).map_err(ReadFailure::Fatal)?))
        .map_err(|e| ReadFailure::Fatal(format!("Why: could not set HTTP read timeout: {e}.")))?;
    match stream.read(buffer) {
        Ok(read) => Ok(read),
        Err(error) if matches!(error.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => {
            Err(ReadFailure::Fatal("Why: local inference exceeded its HTTP timeout. Fix: raise --timeout-ms or check the server.".into()))
        }
        Err(error) if matches!(error.kind(), std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted | std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::UnexpectedEof) => {
            Err(ReadFailure::Stale(format!("Why: local inference response failed: {error}. Fix: check the server.")))
        }
        Err(error) => Err(ReadFailure::Fatal(format!("Why: local inference response failed: {error}. Fix: check the server."))),
    }
}

fn read_chunked_body_into(
    reader: &mut FramedReader<'_>,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> Result<(), ReadFailure> {
    loop {
        let line = reader.line()?;
        if line.is_empty() {
            return Err(ReadFailure::Fatal("Why: local inference returned a truncated chunk header. Fix: check the server.".into()));
        }
        out.extend_from_slice(&line);
        let size = parse_chunk_size(&line[..line.len() - 2]).map_err(ReadFailure::Fatal)?;
        if size == 0 {
            loop {
                let trailer = reader.line()?;
                if trailer.is_empty() {
                    return Err(ReadFailure::Fatal("Why: local inference returned truncated trailers. Fix: check the server.".into()));
                }
                out.extend_from_slice(&trailer);
                if trailer == b"\r\n" { return Ok(()); }
            }
        }
        if out.len().saturating_add(size) > max_bytes {
            return Err(ReadFailure::Fatal(format!(
                "Why: local inference response exceeded {max_bytes} bytes. Fix: lower --max-tokens or raise --max-response-bytes deliberately."
            )));
        }
        let truncated = "Why: local inference returned a truncated chunk body. Fix: check the server.";
        reader.take_into(out, size, truncated)?;
        reader.take_into(out, 2, truncated)?;
    }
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

pub fn request_body(model: &str, prompt: &str, max_tokens: u32) -> String {
    use std::fmt::Write as _;

    // True upper bound: 82 bytes of fixed punctuation + two quote pairs +
    // 6 bytes per input byte (worst case \uXXXX from a 1-byte control char) +
    // 10 decimal digits (u32::MAX). One allocation for any model/prompt.
    let capacity = 96usize
        .saturating_add(model.len().saturating_mul(6))
        .saturating_add(prompt.len().saturating_mul(6));
    let mut out = String::with_capacity(capacity);
    out.push_str("{\"model\":");
    append_quoted(&mut out, model);
    out.push_str(",\"messages\":[{\"role\":\"user\",\"content\":");
    append_quoted(&mut out, prompt);
    out.push_str("}],\"max_tokens\":");
    let _ = write!(out, "{max_tokens}");
    out.push_str(",\"temperature\":0.0}");
    out
}

pub fn parse_http_response(raw: &[u8]) -> Result<Vec<u8>, String> {
    parse_http_body(raw).map(Cow::into_owned)
}

/// Borrowed form of the response body. Content-Length and close-framed
/// responses return a slice of the already-read buffer; only chunked framing
/// needs an owned decode. The transport uses this to avoid copying every
/// response and then allocating a second String for UTF-8 validation.
pub fn parse_http_body(raw: &[u8]) -> Result<Cow<'_, [u8]>, String> {
    let info = parse_request_framing(raw)?;
    let body = &raw[info.header_end + 4..];
    match info.framing {
        Framing::Chunked => decode_chunked(body).map(Cow::Owned),
        Framing::Length(length) => {
            if body.len() != length {
                return Err("Why: local inference response length does not match Content-Length. Fix: check the server or retry.".into());
            }
            Ok(Cow::Borrowed(body))
        }
        Framing::Close => Ok(Cow::Borrowed(body)),
    }
}

fn parse_chunk_size(line: &[u8]) -> Result<usize, String> {
    let line = std::str::from_utf8(line)
        .map_err(|_| "Why: local inference returned a non-UTF-8 chunk header. Fix: check the server.".to_string())?;
    let size_text = line.split(';').next().unwrap_or_default().trim();
    usize::from_str_radix(size_text, 16)
        .map_err(|_| "Why: local inference returned an invalid chunk size. Fix: check the server.".to_string())
}

fn decode_chunked(body: &[u8]) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    let mut position = 0usize;
    loop {
        let line_end = body[position..].windows(2).position(|window| window == b"\r\n")
            .map(|index| position + index)
            .ok_or_else(|| "Why: local inference returned a truncated chunk header. Fix: check the server.".to_string())?;
        let size = parse_chunk_size(&body[position..line_end])?;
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

/// Strict cursor used by the completion fast path. It validates every value
/// it skips and returns None for anything outside the small accepted grammar,
/// so the caller can fall back to the full Json parser unchanged.
struct JsonScan<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> JsonScan<'a> {
    fn new(text: &'a str) -> Self { Self { bytes: text.as_bytes(), at: 0 } }

    fn ws(&mut self) {
        while matches!(self.bytes.get(self.at), Some(b' ' | b'\t' | b'\r' | b'\n')) { self.at += 1; }
    }

    fn peek(&self) -> Option<u8> { self.bytes.get(self.at).copied() }

    fn expect(&mut self, byte: u8) -> Option<()> {
        if self.peek()? == byte { self.at += 1; Some(()) } else { None }
    }

    /// Span inside the quotes; escapes are skipped, control bytes refused.
    fn string_span(&mut self) -> Option<(usize, usize)> {
        self.expect(b'"')?;
        let start = self.at;
        while let Some(byte) = self.peek() {
            match byte {
                b'"' => { let end = self.at; self.at += 1; return Some((start, end)); }
                b'\\' => { self.at += 1; self.peek()?; self.at += 1; }
                0..=0x1f => return None,
                _ => self.at += 1,
            }
        }
        None
    }

    fn number(&mut self) -> Option<f64> {
        let start = self.at;
        if self.peek() == Some(b'-') { self.at += 1; }
        let int_start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) { self.at += 1; }
        if self.at == int_start { return None; }
        if self.at - int_start > 1 && self.bytes[int_start] == b'0' { return None; }
        if self.peek() == Some(b'.') {
            self.at += 1;
            let frac = self.at;
            while matches!(self.peek(), Some(b'0'..=b'9')) { self.at += 1; }
            if self.at == frac { return None; }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) { return None; }
        std::str::from_utf8(&self.bytes[start..self.at]).ok()?.parse::<f64>().ok()
    }

    fn skip_string(&mut self) -> Option<()> { self.string_span().map(|_| ()) }

    fn skip_value(&mut self, depth: u8) -> Option<()> {
        if depth > 64 { return None; }
        self.ws();
        match self.peek()? {
            b'"' => self.skip_string(),
            b'{' => {
                self.at += 1;
                self.ws();
                if self.peek() == Some(b'}') { self.at += 1; return Some(()); }
                loop {
                    self.ws();
                    self.skip_string()?;
                    self.ws();
                    self.expect(b':')?;
                    self.ws();
                    self.skip_value(depth + 1)?;
                    self.ws();
                    match self.peek()? {
                        b',' => { self.at += 1; }
                        b'}' => { self.at += 1; return Some(()); }
                        _ => return None,
                    }
                }
            }
            b'[' => {
                self.at += 1;
                self.ws();
                if self.peek() == Some(b']') { self.at += 1; return Some(()); }
                loop {
                    self.ws();
                    self.skip_value(depth + 1)?;
                    self.ws();
                    match self.peek()? {
                        b',' => { self.at += 1; }
                        b']' => { self.at += 1; return Some(()); }
                        _ => return None,
                    }
                }
            }
            b't' => { if self.bytes[self.at..].starts_with(b"true") { self.at += 4; Some(()) } else { None } }
            b'f' => { if self.bytes[self.at..].starts_with(b"false") { self.at += 5; Some(()) } else { None } }
            b'n' => { if self.bytes[self.at..].starts_with(b"null") { self.at += 4; Some(()) } else { None } }
            b'-' | b'0'..=b'9' => self.number().map(|_| ()),
            _ => None,
        }
    }

    /// Decode one raw string span in place. Escape-free spans are a single
    /// copy; escaped spans follow exactly the escapes the project parser
    /// accepts. Anything else returns None so the full parser emits its own
    /// error (notably \u is unsupported and must keep failing).
    fn decode_span(text: &str, start: usize, end: usize) -> Option<String> {
        let bytes = &text.as_bytes()[start..end];
        if !bytes.contains(&b'\\') {
            return Some(text[start..end].to_string());
        }
        let mut out = String::with_capacity(bytes.len());
        let mut at = 0usize;
        while at < bytes.len() {
            if bytes[at] != b'\\' {
                let run = at;
                while at < bytes.len() && bytes[at] != b'\\' { at += 1; }
                out.push_str(&text[start + run..start + at]);
                continue;
            }
            at += 1;
            let escape = *bytes.get(at)?;
            at += 1;
            match escape {
                b'"' | b'\\' | b'/' => out.push(escape as char),
                b'b' => out.push('\u{8}'),
                b'f' => out.push('\u{c}'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                _ => return None,
            }
        }
        Some(out)
    }

    fn scan_choices(&mut self, text: &str) -> Option<Option<String>> {
        if self.peek() != Some(b'[') {
            self.skip_value(0)?;
            return Some(None);
        }
        self.at += 1;
        self.ws();
        let mut content = None;
        if self.peek() == Some(b']') { self.at += 1; return Some(None); }
        let mut index = 0usize;
        loop {
            self.ws();
            if index == 0 && self.peek() == Some(b'{') {
                content = self.scan_choice(text)?;
            } else {
                self.skip_value(0)?;
            }
            index += 1;
            self.ws();
            match self.peek()? {
                b',' => { self.at += 1; }
                b']' => { self.at += 1; return Some(content); }
                _ => return None,
            }
        }
    }

    fn scan_choice(&mut self, text: &str) -> Option<Option<String>> {
        self.expect(b'{')?;
        self.ws();
        let mut content = None;
        let mut saw_message = false;
        if self.peek() == Some(b'}') { self.at += 1; return Some(None); }
        loop {
            self.ws();
            let (ks, ke) = self.string_span()?;
            let key = &text[ks..ke];
            self.ws();
            self.expect(b':')?;
            self.ws();
            if key == "message" && !saw_message {
                saw_message = true;
                if self.peek() == Some(b'{') {
                    content = self.scan_message(text)?;
                } else {
                    self.skip_value(0)?;
                }
            } else {
                self.skip_value(0)?;
            }
            self.ws();
            match self.peek()? {
                b',' => { self.at += 1; }
                b'}' => { self.at += 1; return Some(content); }
                _ => return None,
            }
        }
    }

    fn scan_message(&mut self, text: &str) -> Option<Option<String>> {
        self.expect(b'{')?;
        self.ws();
        let mut content = None;
        let mut saw_content = false;
        if self.peek() == Some(b'}') { self.at += 1; return Some(None); }
        loop {
            self.ws();
            let (ks, ke) = self.string_span()?;
            let key = &text[ks..ke];
            self.ws();
            self.expect(b':')?;
            self.ws();
            if key == "content" && !saw_content {
                saw_content = true;
                if self.peek() == Some(b'"') {
                    let (start, end) = self.string_span()?;
                    content = Self::decode_span(text, start, end);
                } else {
                    self.skip_value(0)?;
                }
            } else {
                self.skip_value(0)?;
            }
            self.ws();
            match self.peek()? {
                b',' => { self.at += 1; }
                b'}' => { self.at += 1; return Some(content); }
                _ => return None,
            }
        }
    }

    /// Read the first occurrence of each named numeric field. A numeric value
    /// in exponent form aborts the fast path so the full parser decides.
    fn scan_numbers(&mut self, names: &[&str]) -> Option<Vec<Option<f64>>> {
        self.expect(b'{')?;
        self.ws();
        let mut values = vec![None; names.len()];
        let mut seen = vec![false; names.len()];
        if self.peek() == Some(b'}') { self.at += 1; return Some(values); }
        loop {
            self.ws();
            let (ks, ke) = self.string_span()?;
            let key = &self.bytes[ks..ke];
            self.ws();
            self.expect(b':')?;
            self.ws();
            let slot = names.iter().position(|name| name.as_bytes() == key);
            if let Some(index) = slot.filter(|index| !seen[*index]) {
                seen[index] = true;
                if matches!(self.peek(), Some(b'-' | b'0'..=b'9')) {
                    values[index] = Some(self.number()?);
                } else {
                    self.skip_value(0)?;
                }
            } else {
                self.skip_value(0)?;
            }
            self.ws();
            match self.peek()? {
                b',' => { self.at += 1; }
                b'}' => { self.at += 1; return Some(values); }
                _ => return None,
            }
        }
    }
}

fn fast_completion(text: &str) -> Option<ProbeAnswer> {
    let mut scan = JsonScan::new(text);
    scan.ws();
    scan.expect(b'{')?;
    scan.ws();
    let mut content = None;
    let mut saw_choices = false;
    let mut predicted_per_second = None;
    let mut predicted_time = None;
    let mut predicted_n = None;
    let mut usage_n = None;
    let mut saw_timings = false;
    let mut saw_usage = false;
    if scan.peek() == Some(b'}') {
        scan.at += 1;
    } else {
        loop {
            scan.ws();
            let (ks, ke) = scan.string_span()?;
            let key = &text[ks..ke];
            scan.ws();
            scan.expect(b':')?;
            scan.ws();
            match key {
                "choices" if !saw_choices => {
                    saw_choices = true;
                    content = scan.scan_choices(text)?;
                }
                "timings" if !saw_timings => {
                    saw_timings = true;
                    if scan.peek() == Some(b'{') {
                        let values = scan.scan_numbers(&["predicted_per_second", "predicted_time", "predicted_n"])?;
                        predicted_per_second = values[0];
                        predicted_time = values[1];
                        predicted_n = values[2];
                    } else {
                        scan.skip_value(0)?;
                    }
                }
                "usage" if !saw_usage => {
                    saw_usage = true;
                    if scan.peek() == Some(b'{') {
                        let values = scan.scan_numbers(&["completion_tokens"])?;
                        usage_n = values[0];
                    } else {
                        scan.skip_value(0)?;
                    }
                }
                _ => scan.skip_value(0)?,
            }
            scan.ws();
            match scan.peek()? {
                b',' => { scan.at += 1; }
                b'}' => { scan.at += 1; break; }
                _ => return None,
            }
        }
    }
    scan.ws();
    if scan.at != scan.bytes.len() { return None; }
    let content = content?;
    let predicted_n = predicted_n.or(usage_n);
    let tok_s = if let Some(value) = predicted_per_second.filter(|value| value.is_finite() && *value > 0.0) {
        round3(value)
    } else if let (Some(count), Some(seconds)) = (predicted_n, predicted_time) {
        if count.is_finite() && count >= 0.0 && seconds.is_finite() && seconds > 0.0 {
            round3(count / seconds)
        } else { 0.0 }
    } else { 0.0 };
    Some(ProbeAnswer { text: content.trim().to_string(), tok_s })
}

pub fn parse_completion(text: &str) -> Result<ProbeAnswer, String> {
    if let Some(answer) = fast_completion(text) { return Ok(answer); }
    parse_completion_full(text)
}

/// The pre-wave-42 parser, kept as the fallback and as the parity oracle.
pub fn parse_completion_full(text: &str) -> Result<ProbeAnswer, String> {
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
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn request_body_is_utf8_json() {
        let body = request_body("local", "hello \"世界\"", 160);
        let root = Json::parse(&body).unwrap();
        assert_eq!(root.get("model").and_then(Json::as_str), Some("local"));
        assert_eq!(root.get("max_tokens").and_then(Json::as_u64), Some(160));
    }

    /// The former four-object Json construction, retained only as an equivalence oracle.
    /// It must stay byte-for-byte identical to request_body for every input.
    fn legacy_request_body(model: &str, prompt: &str, max_tokens: u32) -> String {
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

    #[test]
    fn request_body_pins_exact_bytes() {
        assert_eq!(
            request_body("", "", 0),
            r#"{"model":"","messages":[{"role":"user","content":""}],"max_tokens":0,"temperature":0.0}"#
        );
        assert_eq!(
            request_body("local", "hello \"世界\"", 160),
            r#"{"model":"local","messages":[{"role":"user","content":"hello \"世界\""}],"max_tokens":160,"temperature":0.0}"#
        );
        assert_eq!(
            request_body("a\"b\\c", "line\nbreak", u32::MAX),
            r#"{"model":"a\"b\\c","messages":[{"role":"user","content":"line\nbreak"}],"max_tokens":4294967295,"temperature":0.0}"#
        );
    }

    #[test]
    fn request_body_pins_every_control_byte() {
        const ESCAPES: [&str; 32] = [
            "\\u0000", "\\u0001", "\\u0002", "\\u0003",
            "\\u0004", "\\u0005", "\\u0006", "\\u0007",
            "\\u0008", "\\t", "\\n", "\\u000b",
            "\\u000c", "\\r", "\\u000e", "\\u000f",
            "\\u0010", "\\u0011", "\\u0012", "\\u0013",
            "\\u0014", "\\u0015", "\\u0016", "\\u0017",
            "\\u0018", "\\u0019", "\\u001a", "\\u001b",
            "\\u001c", "\\u001d", "\\u001e", "\\u001f",
        ];
        let mut input = String::new();
        let mut escaped = String::new();
        for (byte, text) in ESCAPES.iter().enumerate() {
            input.push(char::from_u32(byte as u32).unwrap());
            escaped.push_str(text);
        }
        let expected = format!(
            "{{\"model\":\"{}\",\"messages\":[{{\"role\":\"user\",\"content\":\"{}\"}}],\"max_tokens\":7,\"temperature\":0.0}}",
            escaped, escaped
        );
        assert_eq!(request_body(&input, &input, 7), expected);
    }

    #[test]
    fn request_body_matches_legacy_json_object_construction() {
        let mut every_scalar = String::new();
        for n in 0..=0x7fu32 {
            every_scalar.push(char::from_u32(n).unwrap());
        }
        for n in [0x80, 0x7ff, 0x800, 0xd7ff, 0xe000, 0xffff, 0x10000, 0x10ffff] {
            every_scalar.push(char::from_u32(n).unwrap());
        }
        let pairs: Vec<(String, String)> = vec![
            (String::new(), String::new()),
            ("m".into(), "p".into()),
            (every_scalar.clone(), every_scalar.clone()),
            ("emoji 🙂 é 漢".into(), "\"\\\\\n\r\t\u{0}\u{1f}".into()),
            (String::new(), every_scalar.clone()),
            (every_scalar.clone(), String::new()),
        ];
        for tokens in [0u32, 1, 42, 160, u32::MAX] {
            for (model, prompt) in &pairs {
                assert_eq!(
                    request_body(model, prompt, tokens),
                    legacy_request_body(model, prompt, tokens),
                    "model={model:?} prompt={prompt:?} tokens={tokens}"
                );
            }
        }

        // Deterministic pseudo-random combinations, including escape sequences
        // that straddle what used to be separate object boundaries.
        let alphabet = ['a', '"', '\\', '\n', '\r', '\t', '\u{0}', '\u{1f}', 'é', '漢', '🙂', ' ', '1'];
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        for i in 0..128usize {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let mut model = String::new();
            for _ in 0..(i % 17) {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                model.push(alphabet[(state as usize) % alphabet.len()]);
            }
            let mut prompt = String::new();
            for _ in 0..((i * 3) % 23) {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                prompt.push(alphabet[(state as usize) % alphabet.len()]);
            }
            let tokens = if i % 7 == 0 { u32::MAX } else { (state % 1000) as u32 };
            assert_eq!(
                request_body(&model, &prompt, tokens),
                legacy_request_body(&model, &prompt, tokens),
                "iteration {i}: model={model:?} prompt={prompt:?} tokens={tokens}"
            );
        }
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
    fn borrowed_body_matches_the_owned_path() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"HTTP/1.1 200 OK");
        raw.extend_from_slice(&[13, 10]);
        raw.extend_from_slice(b"Content-Length: 2");
        raw.extend_from_slice(&[13, 10, 13, 10]);
        raw.extend_from_slice(b"{}");
        let body = parse_http_body(&raw).unwrap();
        assert!(matches!(body, Cow::Borrowed(_)));
        assert_eq!(body.as_ref(), b"{}");
        assert_eq!(parse_http_response(&raw).unwrap(), b"{}");
        let mut chunked = Vec::new();
        chunked.extend_from_slice(b"HTTP/1.1 200 OK");
        chunked.extend_from_slice(&[13, 10]);
        chunked.extend_from_slice(b"Transfer-Encoding: chunked");
        chunked.extend_from_slice(&[13, 10, 13, 10]);
        chunked.extend_from_slice(b"2");
        chunked.extend_from_slice(&[13, 10]);
        chunked.extend_from_slice(b"{}");
        chunked.extend_from_slice(&[13, 10]);
        chunked.extend_from_slice(b"0");
        chunked.extend_from_slice(&[13, 10, 13, 10]);
        assert!(matches!(parse_http_body(&chunked).unwrap(), Cow::Owned(_)));
    }

    #[test]
    fn content_length_and_chunked_responses_parse() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(parse_http_response(raw).unwrap(), b"{}");
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n";
        assert_eq!(parse_http_response(raw).unwrap(), b"{}");
    }

    #[test]
    fn parse_errors_are_pinned_exactly() {
        assert_eq!(
            parse_http_response(b"HTTP/1.1 200 OK\r\nX: y\r\n"),
            Err("Why: local inference response has no complete HTTP headers. Fix: check the server.".to_string())
        );

        let mut oversized = b"HTTP/1.1 200 OK\r\nX: ".to_vec();
        oversized.extend(std::iter::repeat(b'a').take(MAX_HEADER_BYTES + 1));
        oversized.extend_from_slice(b"\r\n\r\n");
        assert_eq!(
            parse_http_response(&oversized),
            Err("Why: local inference response headers are too large. Fix: check the server.".to_string())
        );

        assert_eq!(
            parse_http_response(b"HTTP/1.1 200 OK\r\nX: \xff\r\n\r\nbody"),
            Err("Why: local inference response headers were not UTF-8. Fix: check the server.".to_string())
        );
        assert_eq!(
            parse_http_response(b"HTTP/1.1\r\n\r\nbody"),
            Err("Why: local inference returned a malformed HTTP status. Fix: check the server.".to_string())
        );
        assert_eq!(
            parse_http_response(b"HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\n\r\nbody"),
            Err("Why: local inference returned HTTP 404. Fix: check the llama.cpp server and model.".to_string())
        );
        assert_eq!(
            parse_http_response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 0\r\n\r\n0\r\n\r\n"),
            Err("Why: local inference returned conflicting HTTP framing. Fix: check the server.".to_string())
        );
        assert_eq!(
            parse_http_response(b"HTTP/1.1 200 OK\r\nContent-Length: abc\r\n\r\nbody"),
            Err("Why: local inference returned an invalid Content-Length. Fix: check the server.".to_string())
        );
        assert_eq!(
            parse_http_response(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n{}"),
            Err("Why: local inference response length does not match Content-Length. Fix: check the server or retry.".to_string())
        );
    }

    #[test]
    fn transfer_encoding_comma_values_are_scanned() {
        for encoding in ["gzip, chunked", "chunked, gzip", " chunked , gzip ", "gzip,CHUNKED"] {
            let raw = format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: {encoding}\r\n\r\n2\r\n{{}}\r\n0\r\n\r\n");
            assert_eq!(parse_http_response(raw.as_bytes()).unwrap(), b"{}", "{encoding}");
        }
        assert_eq!(
            parse_http_response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: identity, gzip\r\n\r\nhello").unwrap(),
            b"hello"
        );
    }

    #[test]
    fn duplicate_headers_last_wins() {
        assert_eq!(
            parse_http_response(b"HTTP/1.1 200 OK\r\nContent-Length: 99\r\nContent-Length: 2\r\n\r\n{}").unwrap(),
            b"{}"
        );
        assert_eq!(
            parse_http_response(b"HTTP/1.1 200 OK\r\nContent-Length: abc\r\nContent-Length: 2\r\n\r\n{}").unwrap(),
            b"{}"
        );
        assert_eq!(
            parse_http_response(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 99\r\n\r\n{}"),
            Err("Why: local inference response length does not match Content-Length. Fix: check the server or retry.".to_string())
        );
        assert_eq!(
            parse_http_response(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: abc\r\n\r\n{}"),
            Err("Why: local inference returned an invalid Content-Length. Fix: check the server.".to_string())
        );
        assert_eq!(
            parse_http_response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nTransfer-Encoding: identity\r\n\r\nhello").unwrap(),
            b"hello"
        );
        assert_eq!(
            parse_http_response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: identity\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n").unwrap(),
            b"{}"
        );
    }

    #[test]
    fn header_names_are_case_and_whitespace_insensitive() {
        assert_eq!(
            parse_http_response(b"HTTP/1.1 200 OK\r\n  TRANSFER-ENCODING  :   chunked  \r\n\r\n2\r\n{}\r\n0\r\n\r\n").unwrap(),
            b"{}"
        );
        assert_eq!(
            parse_http_response(b"HTTP/1.1 200 OK\r\n\tcontent-length\t:\t2\t\r\n\r\n{}").unwrap(),
            b"{}"
        );
        assert_eq!(
            parse_http_response(b"HTTP/1.1 200 OK\r\nCoNtEnT-LeNgTh: 2\r\n\r\n{}").unwrap(),
            b"{}"
        );
        assert_eq!(
            parse_http_response(b"HTTP/1.1 200 OK\r\nX: y\r\n\r\nhello").unwrap(),
            b"hello"
        );
    }

    #[test]
    fn completion_timing_matches_adapter() {
        let answer = parse_completion(r#"{"choices":[{"message":{"content":" hi "}}],"timings":{"predicted_per_second":12.3456}}"#).unwrap();
        assert_eq!(answer.text, "hi");
        assert_eq!(answer.tok_s, 12.346);
        let answer = parse_completion(r#"{"choices":[{"message":{"content":"x"}}],"timings":{"predicted_n":10,"predicted_time":2}}"#).unwrap();
        assert_eq!(answer.tok_s, 5.0);
    }

    #[test]
    fn fast_completion_matches_full_parser_over_corpus() {
        let bodies = [
            r#"{"choices":[{"message":{"content":"hi"}}],"timings":{"predicted_per_second":12.3456}}"#,
            r#"{"id":"x","object":"chat.completion","created":1,"model":"m","choices":[{"index":0,"message":{"role":"assistant","content":"the answer is 42\nand \"quoted\" text"},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":7,"total_tokens":10},"timings":{"prompt_n":3,"prompt_ms":1.5,"predicted_n":7,"predicted_ms":2.0,"predicted_per_second":3.5}}"#,
            r#"{"choices":[{"message":{"content":"unicode \u00e9 \ud83d\ude00"}}]}"#,
            r#"{"choices":[{"message":{"content":"x"}}],"timings":{"predicted_n":10,"predicted_time":2}}"#,
            r#"{"choices":[{"message":{"content":"x"}}],"usage":{"completion_tokens":8},"timings":{"predicted_time":2}}"#,
            r#"{"choices":[{"message":{"content":"x"}}],"timings":{"predicted_per_second":0},"usage":{"completion_tokens":9}}"#,
            r#"{"choices":[{"message":{"content":"x"}}],"timings":{"predicted_per_second":-1},"usage":{"completion_tokens":9}}"#,
            r#"{"choices":[{"message":{"content":"x"}}],"timings":[],"usage":[]}"#,
            r#"{"choices":[],"timings":{}}"#,
            r#"{"choices":[{"message":{"role":"assistant"}}]}"#,
            r#"{"choices":[{"message":{"content":42}}]}"#,
            r#"{"choices":[{"message":42}]}"#,
            r#"{"choices":42}"#,
            r#"{"timings":{"predicted_per_second":1}}"#,
            r#"{"choices":[{"message":{"content":"a"},"message":{"content":"b"}}]}"#,
            r#"{"choices":[{"message":{"content":"x","content":"y"}}]}"#,
            r#"{"timings":{"predicted_per_second":1,"predicted_per_second":2},"choices":[{"message":{"content":"x"}}]}"#,
            r#"{"choices":[{"message":{"content":"x"}}],"timings":{"predicted_per_second":1e3}}"#,
            r#"{"choices":[{"index":1},{"message":{"content":"second"}}]}"#,
            r#"{"choices":[{"message":{"content":"x"}}]} trailing"#,
            r#"{"choices":[{"message":{"content":"x"}}"#,
            r#"not json"#,
            r#"[]"#,
            r#""text""#,
            r#"{}"#,
            r#"{"choices":[{"message":{"content":"x"}}],"unknown":{"nested":[1,2,{"a":true}]}}"#,
        ];
        for body in bodies {
            assert_eq!(
                parse_completion(body),
                parse_completion_full(body),
                "body: {body}"
            );
        }
    }

    fn completion_json(text: &str, tok: &str) -> String {
        format!(r#"{{"choices":[{{"message":{{"content":"{text}"}}}}],"timings":{{"predicted_per_second":{tok}}}}}"#)
    }

    fn read_request(stream: &mut TcpStream, expected: &[u8]) {
        let mut got = vec![0u8; expected.len()];
        stream.read_exact(&mut got).unwrap();
        assert_eq!(got, expected);
    }

    fn framed_body(body: &str) -> Vec<u8> {
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    }

    fn multi_chunk_body(parts: &[&str]) -> Vec<u8> {
        let mut out = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        for part in parts {
            out.extend_from_slice(format!("{:x}\r\n{}\r\n", part.len(), part).as_bytes());
        }
        out.extend_from_slice(b"0\r\n\r\n");
        out
    }

    #[test]
    fn keep_alive_requests_pin_request_bytes() {
        let body = request_body("local", "x", 7);
        let request = post_request("/v1/chat/completions", "127.0.0.1:1", &body);
        assert_eq!(
            request,
            format!("POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        );
        assert!(!request.contains("Connection"), "Connection: close must be gone: {request}");
        assert_eq!(
            get_request("127.0.0.1:1"),
            "GET /props HTTP/1.1\r\nHost: 127.0.0.1:1\r\nAccept: application/json\r\nContent-Length: 0\r\n\r\n"
        );
    }

    #[test]
    fn keep_alive_reuses_one_connection_for_sequential_requests() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let host = format!("127.0.0.1:{port}");
        let first_expected = post_request("/v1/chat/completions", &host, &request_body("local", "first", 16));
        let second_expected = post_request("/v1/chat/completions", &host, &request_body("local", "second", 16));
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            read_request(&mut stream, first_expected.as_bytes());
            stream.write_all(&framed_body(&completion_json("one", "1.5"))).unwrap();
            read_request(&mut stream, second_expected.as_bytes());
            let json = completion_json("two", "2.25");
            let split = json.len() / 2;
            stream.write_all(&multi_chunk_body(&[&json[..split], &json[split..]])).unwrap();
        });

        let probe = HttpProbe::new(
            &format!("http://{host}/v1/chat/completions"), "local", 16, 2000, 1 << 20,
        ).unwrap();
        assert_eq!(probe.probe("first").unwrap(), ProbeAnswer { text: "one".into(), tok_s: 1.5 });
        assert_eq!(probe.probe("second").unwrap(), ProbeAnswer { text: "two".into(), tok_s: 2.25 });
        server.join().unwrap();
    }

    #[test]
    fn keep_alive_reconnects_after_peer_closes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let host = format!("127.0.0.1:{port}");
        let first_expected = post_request("/v1/chat/completions", &host, &request_body("local", "a", 16));
        let second_expected = post_request("/v1/chat/completions", &host, &request_body("local", "b", 16));
        let server = thread::spawn(move || {
            let (mut first, _) = listener.accept().unwrap();
            first.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            read_request(&mut first, first_expected.as_bytes());
            first.write_all(&framed_body(&completion_json("one", "1.0"))).unwrap();
            drop(first);

            let (mut second, _) = listener.accept().unwrap();
            second.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            read_request(&mut second, second_expected.as_bytes());
            second.write_all(&framed_body(&completion_json("two", "2.0"))).unwrap();
        });

        let probe = HttpProbe::new(
            &format!("http://{host}/v1/chat/completions"), "local", 16, 2000, 1 << 20,
        ).unwrap();
        assert_eq!(probe.probe("a").unwrap(), ProbeAnswer { text: "one".into(), tok_s: 1.0 });
        assert_eq!(probe.probe("b").unwrap(), ProbeAnswer { text: "two".into(), tok_s: 2.0 });
        server.join().unwrap();
    }
}
