//! Sequential newline protocol with a deadline and a disposable child process.
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Stdio};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
mod job;

const LIMIT: usize = 16 * 1024 * 1024;

pub struct PersistentGrader {
    child: Child,
    requests: Option<SyncSender<String>>,
    responses: Receiver<Result<String, String>>,
    poisoned: bool,
    terminated: bool,
    #[cfg(windows)]
    job: Option<job::Job>,
}

impl PersistentGrader {
    pub fn start(command: &str, _timeout_ms: u64) -> Result<Self, String> {
        #[cfg(windows)]
        let (mut child, job) = start_windows(command, _timeout_ms)?;
        #[cfg(not(windows))]
        let mut child = {
            let mut cmd = super::shell_command(&format!("{command} --persistent"));
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                cmd.process_group(0);
            }
            cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
                .spawn().map_err(|e| format!("Why: persistent grader could not start: {e}. Fix: check the grader command."))?
        };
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
        Ok(Self {
            child, requests: Some(request_tx), responses: response_rx, poisoned: false, terminated: false,
            #[cfg(windows)]
            job,
        })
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
            let terminated = self.job.as_ref().map(|job| job.terminate()).unwrap_or(false);
            if !terminated { if let Ok(mut killer) = std::process::Command::new("taskkill").args(["/PID", &self.child.id().to_string(), "/T", "/F"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                let until = Instant::now() + Duration::from_secs(3);
                loop {
                    // Only the rare fallback path polls, and it must not hang teardown forever.
                    // hygiene: allow a bounded 3s taskkill watchdog poll so teardown cannot block forever.
                    match killer.try_wait() {
                        Ok(Some(_)) | Err(_) => break,
                        Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(5)),
                        Ok(None) => { let _ = killer.kill(); let _ = killer.wait(); break; }
                    }
                }
            } }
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

#[cfg(windows)]
fn start_windows(command: &str, timeout_ms: u64) -> Result<(Child, Option<job::Job>), String> {
    let Some(job) = job::Job::new() else { return start_windows_fallback(command); };
    // cmd /D disables autorun; its first command blocks until job assignment.
    let bootstrap = format!("set /p ANVIL_INTERNAL_START= & echo ANVIL_GRADER_READY & {command} --persistent");
    use std::os::windows::process::CommandExt;
    let mut child = std::process::Command::new("cmd")
        .args(["/D", "/Q", "/C"]).raw_arg(&bootstrap)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|e| format!("Why: persistent grader could not start: {e}. Fix: check the grader command."))?;
    if !job.assign(&child) {
        let _ = child.kill();
        let _ = child.wait();
        return start_windows_fallback(command);
    }
    let started = child.stdin.as_mut().ok_or("Why: grader stdin unavailable.")?
        .write_all(b"go\r\n");
    if let Err(error) = started {
        job.terminate(); let _ = child.kill(); let _ = child.wait();
        return Err(format!("Why: grader bootstrap failed: {error}. Fix: check the grader command."));
    }
    let mut stdout = child.stdout.take().ok_or("Why: grader stdout unavailable.")?;
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut line = Vec::new();
        let result = loop {
            let mut byte = [0u8; 1];
            match stdout.read(&mut byte) {
                Ok(0) => break Err("Why: grader bootstrap closed stdout.".to_string()),
                Ok(_) => {
                    line.push(byte[0]);
                    if byte[0] == b'\n' { break Ok(()); }
                    if line.len() > 128 { break Err("Why: invalid grader bootstrap response.".to_string()); }
                }
                Err(error) => break Err(format!("Why: grader bootstrap failed: {error}.")),
            }
        };
        let _ = tx.send((result, line, stdout));
    });
    match rx.recv_timeout(Duration::from_millis(timeout_ms).min(Duration::from_secs(3))) {
        Ok((Ok(()), line, stdout)) if String::from_utf8_lossy(&line).trim() == "ANVIL_GRADER_READY" => {
            child.stdout = Some(stdout);
            Ok((child, Some(job)))
        }
        _ => {
            job.terminate(); let _ = child.kill(); let _ = child.wait();
            Err("Why: grader bootstrap failed or timed out. Fix: check the grader command.".into())
        }
    }
}

#[cfg(windows)]
fn start_windows_fallback(command: &str) -> Result<(Child, Option<job::Job>), String> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("cmd").args(["/D", "/Q", "/C"])
        .raw_arg(format!("{command} --persistent"))
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map(|child| (child, None))
        .map_err(|e| format!("Why: persistent grader could not start: {e}. Fix: check the grader command."))
}
