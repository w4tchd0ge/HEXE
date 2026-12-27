//! The browser as a tracked child (note §3 "Closing"): its own process
//! group, stdin and stdout closed, stderr drained into a bounded scrollback,
//! terminated as a group (`SIGTERM`, then `SIGKILL` after a grace) and
//! always reaped. HEXE never leaves the browser running: one that outlived
//! its listener would talk to a dead or reused port.
//!
//! The child inherits no HEXE descriptor beyond the three standard ones
//! (Rust opens everything `O_CLOEXEC`; the project lock's explicit unlock,
//! QA-431, covers the fork window). Its environment drops the proxy
//! variables, `SSLKEYLOGFILE` (would write TLS secrets) and the profile /
//! API-key overrides; `TMPDIR` is the profile's ([`super::profile`]).

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, BufReader};

/// Environment variables removed from the browser's environment.
pub const ENV_REMOVED: [&str; 11] = [
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "SSLKEYLOGFILE",
    "CHROME_USER_DATA_DIR",
    "GOOGLE_API_KEY",
];

/// Prefix of HEXE's own environment variables, all removed from the
/// browser's environment (`HEXE_APPRENTICE_API_KEY` is a secret; a
/// compromised renderer inherits its environment, QA-1760).
pub const ENV_REMOVED_PREFIX: &str = "HEXE_";

/// How long a closing browser gets after `SIGTERM` before `SIGKILL`.
pub const TERM_GRACE: Duration = Duration::from_secs(3);

/// Lines of stderr kept.
pub const SCROLLBACK_LINES: usize = 500;
/// Longest stderr line kept (longer ones are cut).
pub const MAX_LINE: usize = 1024;

/// What to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    /// The program (the browser, or `setpriv` in front of it).
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<OsString>,
    /// The browser's `TMPDIR`.
    pub tmpdir: PathBuf,
}

/// The browser's stderr, bounded (untrusted text: the UI escapes it).
#[derive(Debug, Default)]
pub struct Scrollback {
    lines: Mutex<VecDeque<String>>,
}

impl Scrollback {
    fn push(&self, line: &str) {
        let mut l = self.lines.lock().unwrap_or_else(PoisonError::into_inner);
        if l.len() >= SCROLLBACK_LINES {
            l.pop_front();
        }
        l.push_back(line.chars().take(MAX_LINE).collect());
    }

    /// The last `n` lines, oldest first.
    pub fn tail(&self, n: usize) -> Vec<String> {
        let l = self.lines.lock().unwrap_or_else(PoisonError::into_inner);
        l.iter().skip(l.len().saturating_sub(n)).cloned().collect()
    }
}

/// A running browser.
#[derive(Debug)]
pub struct Running {
    child: tokio::process::Child,
    pid: u32,
    stderr: Arc<Scrollback>,
    /// The leader was reaped and the group killed: [`Drop`] does nothing.
    finished: bool,
}

impl Drop for Running {
    /// A browser dropped without [`Running::terminate`] (a task aborted at
    /// runtime shutdown) still goes, its whole group with it.
    fn drop(&mut self) {
        if !self.finished {
            self.kill_group();
            let _ = self.child.start_kill();
        }
    }
}

/// Starts `spec` in a process group of its own.
pub fn spawn(spec: &LaunchSpec) -> std::io::Result<Running> {
    let mut cmd = command(spec);
    let mut child = cmd.spawn()?;
    let pid = child
        .id()
        .ok_or_else(|| std::io::Error::other("the browser exited at once"))?;
    let stderr = Arc::new(Scrollback::default());
    if let Some(err) = child.stderr.take() {
        let sink = Arc::clone(&stderr);
        tokio::spawn(drain(err, sink));
    }
    Ok(Running {
        child,
        pid,
        stderr,
        finished: false,
    })
}

/// The command [`spawn`] runs: scrubbed environment, own process group.
fn command(spec: &LaunchSpec) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(&spec.program);
    cmd.args(&spec.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("TMPDIR", &spec.tmpdir);
    for k in ENV_REMOVED {
        cmd.env_remove(k);
    }
    // QA-1760/1746: every HEXE_* variable, through the shared helper.
    crate::childenv::scrub_own(&mut cmd);
    #[cfg(unix)]
    cmd.process_group(0);
    cmd
}

/// The names among `keys` that are HEXE's own ([`ENV_REMOVED_PREFIX`]).
#[cfg(test)]
fn own_vars(keys: impl Iterator<Item = OsString>) -> Vec<OsString> {
    crate::childenv::own_vars(keys)
}

/// Reads `src` line by line into `sink`, never holding more than
/// [`MAX_LINE`] bytes of one line (the rest of a longer line is skipped,
/// so a newline-free flood cannot grow memory, QA-1761).
async fn drain<R: tokio::io::AsyncRead + Unpin>(src: R, sink: Arc<Scrollback>) {
    let mut r = BufReader::new(src);
    let mut line: Vec<u8> = Vec::new();
    let mut skipping = false;
    loop {
        let buf = match r.fill_buf().await {
            Ok([]) | Err(_) => break,
            Ok(b) => b,
        };
        let (chunk, newline) = match buf.iter().position(|&b| b == b'\n') {
            Some(i) => (&buf[..i], Some(i + 1)),
            None => (buf, None),
        };
        if !skipping {
            let room = MAX_LINE.saturating_sub(line.len());
            line.extend_from_slice(&chunk[..chunk.len().min(room)]);
            skipping = line.len() >= MAX_LINE;
        }
        let used = newline.unwrap_or(buf.len());
        r.consume(used);
        if newline.is_some() {
            sink.push(String::from_utf8_lossy(&line).trim_end_matches('\r'));
            line.clear();
            skipping = false;
        }
    }
    if !line.is_empty() {
        sink.push(&String::from_utf8_lossy(&line));
    }
}

impl Running {
    /// The process id (also the process group id).
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// The stderr scrollback.
    pub fn stderr(&self) -> Arc<Scrollback> {
        Arc::clone(&self.stderr)
    }

    /// Waits for the browser to exit by itself (the user closed it), then
    /// kills what is left of its group.
    pub async fn wait(&mut self) -> std::io::Result<ExitStatus> {
        let status = self.child.wait().await;
        self.kill_group();
        self.finished = status.is_ok();
        status
    }

    /// Closes the browser: `SIGTERM` to its group, `SIGKILL` after `grace`,
    /// reaped either way.
    pub async fn terminate(mut self, grace: Duration) -> Option<ExitStatus> {
        self.signal_group(Signal::Term);
        let status = match tokio::time::timeout(grace, self.child.wait()).await {
            Ok(s) => s.ok(),
            Err(_) => {
                self.signal_group(Signal::Kill);
                let _ = self.child.start_kill();
                self.child.wait().await.ok()
            }
        };
        // Children that outlived the leader (renderers, zygote) go too.
        self.kill_group();
        self.finished = status.is_some();
        status
    }

    fn kill_group(&self) {
        self.signal_group(Signal::Kill);
    }

    #[cfg(unix)]
    fn signal_group(&self, sig: Signal) {
        let Some(pgid) = i32::try_from(self.pid)
            .ok()
            .filter(|p| *p > 1)
            .and_then(rustix::process::Pid::from_raw)
        else {
            return;
        };
        let sig = match sig {
            Signal::Term => rustix::process::Signal::TERM,
            Signal::Kill => rustix::process::Signal::KILL,
        };
        // ESRCH (the group is gone) is the normal end.
        let _ = rustix::process::kill_process_group(pgid, sig);
    }

    #[cfg(not(unix))]
    fn signal_group(&self, _sig: Signal) {}
}

#[derive(Debug, Clone, Copy)]
enum Signal {
    Term,
    Kill,
}

#[cfg(all(test, unix))]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn alive(pid: u32) -> bool {
        // QA-2427: a read error means the process was reaped between the
        // existence check and the read — not alive, never alive-by-default.
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => !stat.contains(") Z "),
            Err(_) => false,
        }
    }

    #[tokio::test]
    async fn the_whole_group_is_terminated_and_reaped() {
        let tmp = tempfile::tempdir().unwrap();
        // A parent that ignores SIGTERM and a child of it in the same group.
        let pidfile = tmp.path().join("child.pid");
        let script = format!(
            "trap '' TERM; sleep 300 & echo $! > {}; wait",
            pidfile.display()
        );
        let spec = LaunchSpec {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), script.into()],
            tmpdir: tmp.path().to_path_buf(),
        };
        let running = spawn(&spec).unwrap();
        let pid = running.pid();
        let mut child_pid = None;
        for _ in 0..crate::test_clock::polls(20) {
            if let Ok(s) = std::fs::read_to_string(&pidfile) {
                if let Ok(p) = s.trim().parse::<u32>() {
                    child_pid = Some(p);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let child_pid = child_pid.expect("child started");
        assert!(alive(pid) && alive(child_pid));
        let status = running.terminate(Duration::from_millis(300)).await;
        assert!(status.is_some(), "reaped");
        for _ in 0..crate::test_clock::polls(20) {
            if !alive(child_pid) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!alive(pid), "leader gone");
        assert!(!alive(child_pid), "no orphan left in the group");
    }

    /// QA-1746: the managed browser's command goes through the shared
    /// scrub (the API key is removed even when the parent no longer has it).
    #[test]
    fn the_browser_command_scrubs_hexe_secrets() {
        let spec = LaunchSpec {
            program: "/bin/true".into(),
            args: Vec::new(),
            tmpdir: std::env::temp_dir(),
        };
        assert!(crate::childenv::removes_secrets(command(&spec).as_std()));
    }

    #[test]
    fn hexe_variables_are_never_passed_on() {
        // QA-1760: `HEXE_APPRENTICE_API_KEY` and every other `HEXE_*`.
        let keys = [
            "PATH",
            "HEXE_APPRENTICE_API_KEY",
            "HEXE_KEYCHAIN",
            "DISPLAY",
            "XHEXE_",
        ]
        .map(OsString::from);
        assert_eq!(
            own_vars(keys.into_iter()),
            ["HEXE_APPRENTICE_API_KEY", "HEXE_KEYCHAIN"].map(OsString::from)
        );
    }

    #[tokio::test]
    async fn a_newline_free_flood_is_cut_not_buffered() {
        // QA-1761: an 8 MiB line with no newline, then two short ones.
        use tokio::io::AsyncWriteExt;
        let (mut w, r) = tokio::io::duplex(64 * 1024);
        let sink = Arc::new(Scrollback::default());
        let task = tokio::spawn(drain(r, Arc::clone(&sink)));
        let block = vec![b'x'; 64 * 1024];
        for _ in 0..128 {
            w.write_all(&block).await.unwrap();
        }
        w.write_all(b"\nshort\r\ntail").await.unwrap();
        drop(w);
        task.await.unwrap();
        let tail = sink.tail(10);
        assert_eq!(tail.len(), 3);
        assert_eq!(tail[0].len(), MAX_LINE);
        assert_eq!(tail[1], "short");
        assert_eq!(tail[2], "tail");
    }

    #[tokio::test]
    async fn env_is_scrubbed_and_stderr_bounded() {
        let tmp = tempfile::tempdir().unwrap();
        let spec = LaunchSpec {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "echo \"k=${SSLKEYLOGFILE:-none} t=$TMPDIR\" >&2; i=0; while [ $i -lt 600 ]; do echo l$i >&2; i=$((i+1)); done".into(),
            ],
            tmpdir: tmp.path().to_path_buf(),
        };
        let mut running = spawn(&spec).unwrap();
        running.wait().await.unwrap();
        // The reader task takes the last lines after the exit.
        let last = |r: &Running| r.stderr().tail(1).pop().unwrap_or_default();
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while last(&running) != "l599" && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let tail = running.stderr().tail(SCROLLBACK_LINES + 10);
        assert_eq!(tail.len(), SCROLLBACK_LINES);
        assert_eq!(tail.last().map(String::as_str), Some("l599"));
        let mut first = spawn(&LaunchSpec {
            args: vec![
                "-c".into(),
                "echo \"k=${SSLKEYLOGFILE:-none} t=$TMPDIR\" >&2".into(),
            ],
            ..spec
        })
        .unwrap();
        first.wait().await.unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while last(&first).is_empty() && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let line = last(&first);
        assert_eq!(line, format!("k=none t={}", tmp.path().display()));
    }
}
