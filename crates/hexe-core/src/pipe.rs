//! Pipe-to-shell (P0.4): send bytes to an external command's stdin and
//! capture what it prints.
//!
//! [`run`] starts the user's command line through the system shell
//! (`sh -c` on Unix, `cmd /C` on Windows), writes [`PipeRequest::stdin`] to
//! it, and reads stdout and stderr concurrently into bounded buffers
//! ([`PipeRequest::capture_limit`] each; output past the limit is drained and
//! dropped, flagged as truncated, so a chatty command never blocks or grows
//! memory). The run ends when the command exits, when
//! [`PipeRequest::timeout`] passes, or when the caller cancels; on a timeout
//! or a cancel the command's whole process group is killed (Unix).
//!
//! The command line is the **user's own** (typed at a prompt): nothing here
//! builds one from traffic, and the bytes only ever reach the command's
//! stdin, never its argv. The child does not inherit HEXE's own environment
//! variables ([`crate::childenv::scrub_own`]).
//!
//! Async on tokio; never blocks the caller's thread (rule 5).

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::tools::Captured;

/// Default wall-clock limit of a piped command.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
/// Default bytes kept of each output stream.
pub const DEFAULT_CAPTURE_LIMIT: usize = 8 * 1024 * 1024;
/// How long the output readers get to finish after the command is gone (a
/// background process it left behind may still hold the pipes open).
const DRAIN_GRACE: Duration = Duration::from_millis(500);

/// One pipe-to-shell run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipeRequest {
    /// The command line, run by the system shell.
    pub command: String,
    /// The bytes written to the command's stdin.
    pub stdin: Vec<u8>,
    /// Wall-clock limit; the command is killed when it passes.
    pub timeout: Duration,
    /// Bytes kept of stdout and of stderr (each).
    pub capture_limit: usize,
    /// Working directory; inherited if `None`.
    pub cwd: Option<PathBuf>,
}

impl PipeRequest {
    /// `command` fed `stdin`, with the default timeout and capture limit.
    pub fn new(command: impl Into<String>, stdin: Vec<u8>) -> Self {
        Self {
            command: command.into(),
            stdin,
            timeout: DEFAULT_TIMEOUT,
            capture_limit: DEFAULT_CAPTURE_LIMIT,
            cwd: None,
        }
    }

    /// Sets the wall-clock limit (builder).
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Sets the bytes kept per stream (builder).
    #[must_use]
    pub fn with_capture_limit(mut self, limit: usize) -> Self {
        self.capture_limit = limit;
        self
    }
}

/// How a piped command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipeExit {
    /// It exited with this code.
    Code(i32),
    /// A signal ended it (Unix).
    Signal(i32),
    /// The timeout passed and it was killed.
    TimedOut,
    /// The caller cancelled and it was killed.
    Cancelled,
}

impl PipeExit {
    /// True for exit code 0.
    pub fn success(self) -> bool {
        self == PipeExit::Code(0)
    }
}

/// What a piped command printed and how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipeOutput {
    /// Standard output (bounded).
    pub stdout: Captured,
    /// Standard error (bounded).
    pub stderr: Captured,
    /// How it ended.
    pub exit: PipeExit,
    /// Wall-clock time from spawn to the end.
    pub elapsed: Duration,
}

/// Why a pipe-to-shell run could not happen.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PipeError {
    /// The command line is empty or blank.
    #[error("no command")]
    EmptyCommand,
    /// The shell could not be started.
    #[error("could not start the shell: {0}")]
    Spawn(String),
    /// Waiting for the command failed.
    #[error("could not wait for the command: {0}")]
    Wait(String),
}

/// The shell command that runs `line`.
fn shell(line: &str) -> Command {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("cmd");
        cmd.arg("/C").arg(line);
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(line);
        cmd
    }
}

/// A bounded capture a reader task fills; shared so a reader that never
/// finishes (a leftover process holds the pipe) still yields what it read.
#[derive(Debug, Default)]
struct Sink {
    bytes: Vec<u8>,
    truncated: bool,
}

/// Reads `from` to its end, keeping at most `limit` bytes in `sink` and
/// dropping the rest (so the writer never blocks on a full pipe).
async fn capture(mut from: impl AsyncRead + Unpin, sink: Arc<Mutex<Sink>>, limit: usize) {
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = match from.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        // A poisoned lock means another holder panicked; keep what is there.
        let Ok(mut sink) = sink.lock() else { return };
        let room = limit.saturating_sub(sink.bytes.len());
        let keep = n.min(room);
        if let Some(chunk) = buf.get(..keep) {
            sink.bytes.extend_from_slice(chunk);
        }
        if keep < n {
            sink.truncated = true;
        }
    }
}

/// Takes what a reader captured.
fn take(sink: &Arc<Mutex<Sink>>) -> Captured {
    match sink.lock() {
        Ok(mut s) => Captured {
            bytes: std::mem::take(&mut s.bytes),
            truncated: s.truncated,
        },
        Err(_) => Captured::default(),
    }
}

/// Kills the command's process group (Unix), so what it started dies too.
fn kill_group(pid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pgid) = pid
        .and_then(|p| i32::try_from(p).ok())
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(pgid, rustix::process::Signal::KILL);
    }
    #[cfg(not(unix))]
    let _ = pid;
}

/// Kills the command's process group when dropped unless [`disarm`]ed, so a
/// run whose future is dropped part-way (an aborted task, a runtime
/// shutting down) leaves nothing of the command running: `kill_on_drop`
/// alone reaches only the shell, not what it started (QA-2428).
///
/// [`disarm`]: GroupGuard::disarm
struct GroupGuard(Option<u32>);

impl GroupGuard {
    /// The run ended in order; nothing is killed on drop.
    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for GroupGuard {
    fn drop(&mut self) {
        kill_group(self.0.take());
    }
}

/// Runs `request` to its end, its timeout or `cancel`, whichever is first.
pub async fn run(request: PipeRequest, cancel: CancellationToken) -> Result<PipeOutput, PipeError> {
    if request.command.trim().is_empty() {
        return Err(PipeError::EmptyCommand);
    }
    let mut cmd = shell(&request.command);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(cwd) = &request.cwd {
        cmd.current_dir(cwd);
    }
    #[cfg(unix)]
    cmd.process_group(0);
    crate::childenv::scrub_own(&mut cmd);
    let started = Instant::now();
    let mut child = cmd.spawn().map_err(|e| PipeError::Spawn(e.to_string()))?;
    let pid = child.id();
    let mut guard = GroupGuard(pid);

    // Feed stdin on its own task: a command that does not read (or exits
    // early) must not stall the run; a broken pipe is its business.
    let stdin = child.stdin.take();
    let input = request.stdin;
    let feeder = tokio::spawn(async move {
        if let Some(mut stdin) = stdin {
            let _ = stdin.write_all(&input).await;
            let _ = stdin.shutdown().await;
        }
    });
    let out = Arc::new(Mutex::new(Sink::default()));
    let err = Arc::new(Mutex::new(Sink::default()));
    let limit = request.capture_limit;
    let out_task = child
        .stdout
        .take()
        .map(|s| tokio::spawn(capture(s, Arc::clone(&out), limit)));
    let err_task = child
        .stderr
        .take()
        .map(|s| tokio::spawn(capture(s, Arc::clone(&err), limit)));

    let ended = tokio::select! {
        status = child.wait() => Some(status),
        () = tokio::time::sleep(request.timeout) => None,
        () = cancel.cancelled() => None,
    };
    let exit = match ended {
        Some(Ok(status)) => match status.code() {
            Some(code) => PipeExit::Code(code),
            None => {
                #[cfg(unix)]
                let signal = std::os::unix::process::ExitStatusExt::signal(&status);
                #[cfg(not(unix))]
                let signal = None;
                PipeExit::Signal(signal.unwrap_or(0))
            }
        },
        Some(Err(e)) => {
            kill_group(pid);
            feeder.abort();
            return Err(PipeError::Wait(e.to_string()));
        }
        None => {
            kill_group(pid);
            let _ = child.kill().await;
            if cancel.is_cancelled() {
                PipeExit::Cancelled
            } else {
                PipeExit::TimedOut
            }
        }
    };
    feeder.abort();
    // The readers end when the pipes close; a process left behind may keep
    // them open, so they get a short grace and are then cut off. One still
    // holding a pipe after the grace is in the command's process group
    // (unless it left it), which therefore still exists: it is killed, so a
    // pipe run leaves nothing of itself running (QA-2428).
    let mut held = false;
    for task in [out_task, err_task].into_iter().flatten() {
        let abort = task.abort_handle();
        if tokio::time::timeout(DRAIN_GRACE, task).await.is_err() {
            abort.abort();
            held = true;
        }
    }
    if held {
        kill_group(pid);
    }
    guard.disarm();
    Ok(PipeOutput {
        stdout: take(&out),
        stderr: take(&err),
        exit,
        elapsed: started.elapsed(),
    })
}

#[cfg(all(test, unix))]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    async fn go(command: &str, stdin: &[u8]) -> PipeOutput {
        run(
            PipeRequest::new(command, stdin.to_vec()),
            CancellationToken::new(),
        )
        .await
        .expect("runs")
    }

    #[tokio::test]
    async fn stdin_round_trips_through_a_command() {
        let out = go("tr a-z A-Z", b"hello\n").await;
        assert_eq!(out.stdout.bytes, b"HELLO\n");
        assert!(out.stderr.bytes.is_empty());
        assert!(out.exit.success());
        assert!(!out.stdout.truncated);
    }

    #[tokio::test]
    async fn bytes_that_are_not_text_survive() {
        let input: Vec<u8> = (0u8..=255).collect();
        let out = go("cat", &input).await;
        assert_eq!(out.stdout.bytes, input);
    }

    #[tokio::test]
    async fn stderr_and_the_exit_code_are_kept_apart() {
        let out = go("echo out; echo err >&2; exit 3", b"").await;
        assert_eq!(out.stdout.bytes, b"out\n");
        assert_eq!(out.stderr.bytes, b"err\n");
        assert_eq!(out.exit, PipeExit::Code(3));
        assert!(!out.exit.success());
    }

    #[tokio::test]
    async fn a_shell_pipeline_runs_as_typed() {
        let out = go("grep b | wc -l", b"a\nb\nbb\n").await;
        assert_eq!(String::from_utf8_lossy(&out.stdout.bytes).trim(), "2");
    }

    #[tokio::test]
    async fn the_timeout_kills_the_command_and_keeps_its_output() {
        // On a busy machine the shell may not get to print in 300 ms: it
        // then gets longer.
        for ms in [300, 3_000, 30_000] {
            let started = Instant::now();
            let out = run(
                PipeRequest::new("echo first; sleep 120", Vec::new())
                    .with_timeout(Duration::from_millis(ms)),
                CancellationToken::new(),
            )
            .await
            .expect("runs");
            assert_eq!(out.exit, PipeExit::TimedOut);
            assert!(started.elapsed() < Duration::from_secs(60));
            if !out.stdout.bytes.is_empty() {
                assert_eq!(out.stdout.bytes, b"first\n");
                return;
            }
        }
        panic!("the output before the timeout is lost");
    }

    #[tokio::test]
    async fn a_cancel_kills_the_command() {
        let cancel = CancellationToken::new();
        let later = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            later.cancel();
        });
        let started = Instant::now();
        let out = run(PipeRequest::new("sleep 30", Vec::new()), cancel)
            .await
            .expect("runs");
        assert_eq!(out.exit, PipeExit::Cancelled);
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[tokio::test]
    async fn output_past_the_limit_is_dropped_and_flagged() {
        let out = run(
            PipeRequest::new("head -c 300000 /dev/zero", Vec::new()).with_capture_limit(1000),
            CancellationToken::new(),
        )
        .await
        .expect("runs");
        assert_eq!(out.stdout.bytes.len(), 1000);
        assert!(out.stdout.truncated);
        assert!(out.exit.success());
    }

    #[tokio::test]
    async fn a_command_that_ignores_a_large_stdin_does_not_hang() {
        let big = vec![b'x'; 4 * 1024 * 1024];
        let out = go("echo done", &big).await;
        assert_eq!(out.stdout.bytes, b"done\n");
        assert!(out.exit.success());
    }

    #[tokio::test]
    async fn a_background_process_holding_the_pipe_does_not_hang_the_run() {
        let started = Instant::now();
        let out = go("(sleep 30 &) ; echo now", b"").await;
        assert_eq!(out.stdout.bytes, b"now\n");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// True once `pid` is gone or a zombie (killed, not yet reaped by
    /// whoever adopted it), polled for up to a minute.
    #[cfg(target_os = "linux")]
    async fn dies(pid: &str) -> bool {
        for _ in 0..crate::test_clock::polls(50) {
            match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
                Err(_) => return true,
                // `pid (comm) S …`: the state follows the last `)`.
                Ok(stat) => {
                    if stat
                        .rsplit(')')
                        .next()
                        .is_some_and(|s| s.trim_start().starts_with('Z'))
                    {
                        return true;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    /// QA-2428: a background process still holding the output pipe after
    /// the command exits is killed with the rest of its process group.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_background_process_left_holding_the_pipe_is_killed() {
        // It sleeps longer than `dies` waits: only a kill ends it in time.
        let out = go("sleep 120 & echo $!", b"").await;
        let pid = String::from_utf8_lossy(&out.stdout.bytes).trim().to_owned();
        assert!(!pid.is_empty());
        assert!(dies(&pid).await, "background pid {pid} still runs");
    }

    /// QA-2428: a run whose future is dropped part-way (an aborted task,
    /// the runtime shutting down) kills the whole process group, not only
    /// the shell `kill_on_drop` reaches.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_dropped_run_kills_the_whole_group() {
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("pid");
        // It sleeps longer than `dies` waits: only a kill ends it in time.
        let command = format!("sleep 120 & echo $! > '{}'; wait", file.display());
        let run = run(
            PipeRequest::new(command, Vec::new()),
            CancellationToken::new(),
        );
        // Dropped as soon as the background process is there.
        let started = async {
            for _ in 0..crate::test_clock::polls(10) {
                match std::fs::read_to_string(&file) {
                    Ok(pid) if pid.ends_with('\n') => return pid,
                    _ => tokio::time::sleep(Duration::from_millis(10)).await,
                }
            }
            panic!("no pid written");
        };
        let pid = tokio::select! {
            out = run => panic!("ended before it was dropped: {out:?}"),
            pid = started => pid,
        };
        let pid = pid.trim();
        assert!(dies(pid).await, "background pid {pid} still runs");
    }

    #[tokio::test]
    async fn a_blank_command_is_refused() {
        let got = run(PipeRequest::new("  ", Vec::new()), CancellationToken::new()).await;
        assert_eq!(got, Err(PipeError::EmptyCommand));
    }

    #[tokio::test]
    async fn a_missing_program_is_the_shells_error_not_ours() {
        let out = go("hexe-no-such-program-xyz", b"").await;
        assert_eq!(out.exit, PipeExit::Code(127));
        assert!(!out.stderr.bytes.is_empty());
    }

    #[tokio::test]
    async fn hexe_variables_do_not_reach_the_command() {
        // Read back from the command itself: nothing is set in this process.
        let mut cmd = shell("true");
        cmd.env("HEXE_APPRENTICE_API_KEY", "secret");
        crate::childenv::scrub_secrets(&mut cmd);
        let kept = cmd
            .as_std()
            .get_envs()
            .any(|(k, v)| k == "HEXE_APPRENTICE_API_KEY" && v.is_some());
        assert!(!kept);
    }
}
