//! Sequential newline protocol with a deadline and a disposable child process.
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Stdio};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

const LIMIT: usize = 16 * 1024 * 1024;

pub struct PersistentGrader {
    child: Child,
    requests: Option<SyncSender<String>>,
    responses: Receiver<Result<String, String>>,
    poisoned: bool,
    terminated: bool,
}

impl PersistentGrader {
    pub fn start(command: &str) -> Result<Self, String> {
        let mut cmd = super::shell_command(&format!("{command} --persistent"));
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().map_err(|e| format!("Why: persistent grader could not start: {e}. Fix: check the grader command."))?;
        let mut stdin = child.stdin.take().ok_or("Why: grader stdin unavailable.")?;
        let stdout = child.stdout.take().ok_or("Why: grader stdout unavailable.")?;
        let mut stderr = child.stderr.take().ok_or("Why: grader stderr unavailable.")?;
        let (request_tx, request_rx) = mpsc::sync_channel::<String>(1);
        let (response_tx, response_rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            for input in request_rx {
                if stdin.write_all(input.as_bytes()).and_then(|_| stdin.write_all(b"\n")).and_then(|_| stdin.flush()).is_err() { break; }
            }
        });
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut bytes = Vec::new();
                let outcome = loop {
                    match reader.fill_buf() {
                        Ok([]) => break Err("Why: grader closed stdout before a complete response.".to_string()),
                        Ok(chunk) => {
                            let end = chunk.iter().position(|&b| b == b'\n');
                            let count = end.map_or(chunk.len(), |n| n + 1);
                            if bytes.len() + count > LIMIT { break Err("Why: grader response exceeded 16 MiB.".to_string()); }
                            bytes.extend_from_slice(&chunk[..count]);
                            reader.consume(count);
                            if end.is_some() { break String::from_utf8(bytes).map_err(|_| "Why: grader response is not UTF-8.".to_string()); }
                        }
                        Err(e) => break Err(format!("Why: grader stdout failed: {e}.")),
                    }
                };
                let bad = outcome.is_err();
                if response_tx.send(outcome).is_err() || bad { break; }
            }
        });
        thread::spawn(move || { let mut buf = [0u8; 4096]; while matches!(stderr.read(&mut buf), Ok(n) if n > 0) {} });
        Ok(Self { child, requests: Some(request_tx), responses: response_rx, poisoned: false, terminated: false })
    }

    pub fn request(&mut self, input: String, timeout_ms: u64) -> Result<String, String> {
        if self.poisoned { return Err("Why: persistent grader is poisoned after an earlier failure.".into()); }
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let result = self.requests.as_ref().ok_or("Why: grader input is closed.")?
            .try_send(input).map_err(|e| format!("Why: grader input is unavailable: {e}."))
            .and_then(|_| self.responses.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| format!("Why: persistent grader exceeded {timeout_ms}ms or exited."))
                .and_then(|x| x));
        if result.is_err() { self.poisoned = true; self.terminate(); }
        result
    }

    pub fn poison(&mut self) { self.poisoned = true; self.terminate(); }

    fn terminate(&mut self) {
        if self.terminated { return; }
        self.terminated = true;
        self.requests.take();
        #[cfg(windows)]
        {
            if let Ok(mut killer) = std::process::Command::new("taskkill").args(["/PID", &self.child.id().to_string(), "/T", "/F"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                let until = Instant::now() + Duration::from_secs(3);
                loop {
                    match killer.try_wait() {
                        Ok(Some(_)) | Err(_) => break,
                        Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(5)),
                        Ok(None) => { let _ = killer.kill(); let _ = killer.wait(); break; }
                    }
                }
            }
        }
        #[cfg(unix)]
        { unsafe { kill(-(self.child.id() as i32), 9); } }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(unix)]
extern "C" { fn kill(pid: i32, signal: i32) -> i32; }

impl Drop for PersistentGrader { fn drop(&mut self) { self.terminate(); } }
