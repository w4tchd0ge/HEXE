//! The process host (playtest PT-L2.1, proposal
//! `docs/design/proposals/playtest-L2-python-steps.md` §4.2–§4.5, §4.8): the
//! one place HEXE starts a program for a recipe step, and later for a
//! process plugin (PC8, `docs/arch/plugin-process-runtime.md`).
//!
//! Four parts, shared by every user:
//!
//! - **Launch** ([`Launch`]): the program and its argv as given (never a
//!   shell string built from data), a scrubbed environment
//!   ([`crate::childenv::scrub_own`]), a new empty job folder as the working
//!   directory ([`JobDir`]), its own process group, and only the three
//!   pipes (std opens every other descriptor close-on-exec).
//! - **Wrap** ([`Wrapper`]): without network ([`Launch::network`] false),
//!   or with a read-only file system ([`Launch::read_only_fs`]), the
//!   program runs under `bwrap` (`--unshare-net`, `--unshare-pid`,
//!   `--die-with-parent`, `--new-session`; read-only: `/` bound read-only,
//!   the job folder writable), else `unshare --net`. Whether a wrapper
//!   works here is probed once ([`wrapper`]); where none does the program
//!   runs as is and [`Started::isolated`] says so (decision 5: run and say
//!   `not isolated`).
//! - **Limits and framing**: [`run_once`] feeds stdin, collects stdout and
//!   stderr into capped buffers and fails a run whose stdout passes its
//!   cap; [`Session`] keeps one process for many calls with a header line
//!   of JSON (at most [`MAX_HEADER`]) followed by raw bytes, both ways.
//! - **Kill**: SIGKILL to the process group on a timeout, a cancel, a
//!   deadline, an output cap, a bad frame, and on drop (so a run that ends
//!   any way leaves nothing behind it in the group).
//!
//! Synchronous and blocking: a recipe run is already off the UI thread
//! (rule 5); helper threads feed and drain the pipes so a program that
//! does not read, or writes without end, cannot stall the caller past its
//! timeout. This is consent, not a sandbox: the program runs as the user.

use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

/// Longest header line of a framed message, either way.
pub const MAX_HEADER: usize = 64 * 1024;
/// How long output readers get to finish after the program is gone.
const DRAIN_GRACE: Duration = Duration::from_millis(500);
/// Longest a wrapper probe may take.
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// A namespace wrapper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wrapper {
    /// bubblewrap.
    Bwrap(PathBuf),
    /// util-linux `unshare`.
    Unshare(PathBuf),
}

impl Wrapper {
    /// The tool's name.
    pub fn name(&self) -> &'static str {
        match self {
            Wrapper::Bwrap(_) => "bwrap",
            Wrapper::Unshare(_) => "unshare",
        }
    }

    /// The wrapper program and its arguments up to and including `--`,
    /// for a program in `job` with or without network and a read-only file
    /// system. `None` when this wrapper cannot do what is asked (`unshare`
    /// cannot make the file system read-only).
    pub fn prefix(
        &self,
        job: &Path,
        network: bool,
        read_only_fs: bool,
    ) -> Option<(PathBuf, Vec<OsString>)> {
        let mut args: Vec<OsString> = Vec::new();
        match self {
            Wrapper::Bwrap(p) => {
                if read_only_fs {
                    for a in ["--ro-bind", "/", "/", "--dev", "/dev", "--bind"] {
                        args.push(a.into());
                    }
                    args.push(job.as_os_str().to_owned());
                    args.push(job.as_os_str().to_owned());
                } else {
                    for a in ["--dev-bind", "/", "/"] {
                        args.push(a.into());
                    }
                }
                for a in ["--proc", "/proc", "--unshare-user-try", "--unshare-pid"] {
                    args.push(a.into());
                }
                if !network {
                    args.push("--unshare-net".into());
                }
                for a in ["--die-with-parent", "--new-session", "--chdir"] {
                    args.push(a.into());
                }
                args.push(job.as_os_str().to_owned());
                args.push("--".into());
                Some((p.clone(), args))
            }
            Wrapper::Unshare(p) => {
                if read_only_fs {
                    return None;
                }
                for a in ["--user", "--map-current-user"] {
                    args.push(a.into());
                }
                if !network {
                    args.push("--net".into());
                }
                args.push("--".into());
                Some((p.clone(), args))
            }
        }
    }
}

/// `name` on `path` (a `PATH`-style list): the first executable file in an
/// absolute folder.
pub fn search_path(name: &OsStr, path: Option<&OsStr>) -> Option<PathBuf> {
    let path = path?;
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|p| is_executable(p))
}

#[cfg(unix)]
fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(p: &Path) -> bool {
    p.is_file()
}

/// The wrappers on `path`, best first (Linux only).
pub fn find_wrappers(path: Option<&OsStr>) -> Vec<Wrapper> {
    if !cfg!(target_os = "linux") {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Some(p) = search_path(OsStr::new("bwrap"), path) {
        out.push(Wrapper::Bwrap(p));
    }
    if let Some(p) = search_path(OsStr::new("unshare"), path) {
        out.push(Wrapper::Unshare(p));
    }
    out
}

/// Whether `wrapper` works here for this mode: it runs `sh -c :` in a
/// throwaway job folder and exits 0 in time.
fn probe(wrapper: &Wrapper, read_only_fs: bool) -> bool {
    let Ok(job) = JobDir::new() else {
        return false;
    };
    let Some((program, mut args)) = wrapper.prefix(job.path(), false, read_only_fs) else {
        return false;
    };
    args.extend(["/bin/sh", "-c", ":"].map(OsString::from));
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .current_dir(job.path());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    crate::childenv::scrub_own(&mut cmd);
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if started.elapsed() < PROBE_TIMEOUT => {
                thread::sleep(Duration::from_millis(5))
            }
            _ => {
                kill_group(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// The wrapper that works on this machine for `read_only_fs` (probed once
/// per mode, from `PATH`), or `None`.
pub fn wrapper(read_only_fs: bool) -> Option<&'static Wrapper> {
    static RW: OnceLock<Option<Wrapper>> = OnceLock::new();
    static RO: OnceLock<Option<Wrapper>> = OnceLock::new();
    let cell = if read_only_fs { &RO } else { &RW };
    cell.get_or_init(|| {
        let path = std::env::var_os("PATH");
        find_wrappers(path.as_deref())
            .into_iter()
            .find(|w| probe(w, read_only_fs))
    })
    .as_ref()
}

/// Whether a program without network can be kept off the network here
/// (what a dialog says: `network: not isolated on this machine`).
pub fn network_isolation_available() -> bool {
    wrapper(false).is_some()
}

/// A new, empty, owner-only folder a job runs in; removed (with what the
/// program left in it) when dropped.
#[derive(Debug)]
pub struct JobDir {
    dir: tempfile::TempDir,
}

impl JobDir {
    /// A new job folder in the system's temporary folder.
    pub fn new() -> std::io::Result<Self> {
        let dir = tempfile::Builder::new().prefix("hexe-job-").tempdir()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self { dir })
    }

    /// Where it is.
    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// Writes `bytes` as `name` in the folder, owner-only, never through an
    /// existing path. `name` must be a plain file name.
    pub fn write(&self, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
        if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "not a file name",
            ));
        }
        let path = self.dir.path().join(name);
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(path)
    }
}

/// What to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    /// The program (a path, or a name looked up on `PATH`).
    pub program: OsString,
    /// Its arguments, passed as they are (never through a shell here).
    pub args: Vec<OsString>,
    /// The working directory (a [`JobDir`]); also `TMPDIR`.
    pub job: PathBuf,
    /// Whether the program may use the network.
    pub network: bool,
    /// Whether the file system is read-only but for the job folder (needs
    /// `bwrap`; elsewhere the program keeps the user's rights).
    pub read_only_fs: bool,
}

/// A started program and how it was wrapped.
#[derive(Debug)]
pub struct Started {
    /// The child.
    child: Child,
    /// Whether `network = false` holds (true when the network is allowed).
    /// False: the program can reach the network (`not isolated on this
    /// machine`). A read-only file system is best effort (needs bwrap).
    pub isolated: bool,
}

/// Why the host could not run a program to its end.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HostError {
    /// The program (or its wrapper) could not be started.
    #[error("could not start {program}: {reason}")]
    Spawn {
        /// The program as given.
        program: String,
        /// The OS reason.
        reason: String,
    },
    /// The job folder could not be made.
    #[error("could not make a job folder: {0}")]
    JobDir(String),
    /// The step's time ran out; the program was killed.
    #[error("timed out after {}", fmt_duration(*.0))]
    TimedOut(Duration),
    /// The run's deadline passed; the program was killed.
    #[error("the run's deadline passed")]
    Deadline,
    /// The run was cancelled; the program was killed.
    #[error("cancelled")]
    Cancelled,
    /// The program wrote more than allowed; it was killed.
    #[error("output over {limit} bytes")]
    OutputTooLarge {
        /// The cap.
        limit: usize,
    },
    /// A framed reply could not be read; the program was killed.
    #[error("bad reply: {0}")]
    Frame(String),
    /// The program ended (or closed its output) while a reply was due.
    #[error("the program ended{}", .0.map(|s| format!(" ({s})")).unwrap_or_default())]
    Ended(Option<ExitCode>),
    /// The program ended, but something it started (outside its process
    /// group) still holds its output open: what was read is not all.
    #[error("the output is not complete (a process it started still holds it)")]
    Incomplete,
    /// Waiting for the program failed.
    #[error("could not wait for the program: {0}")]
    Wait(String),
}

fn fmt_duration(d: Duration) -> String {
    if d.subsec_millis() == 0 {
        format!("{} s", d.as_secs())
    } else {
        format!("{} ms", d.as_millis())
    }
}

/// How a program ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitCode {
    /// Exit status.
    Code(i32),
    /// Ended by a signal (Unix).
    Signal(i32),
}

impl std::fmt::Display for ExitCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExitCode::Code(c) => write!(f, "exit {c}"),
            ExitCode::Signal(s) => write!(f, "signal {s}"),
        }
    }
}

impl ExitCode {
    fn of(status: ExitStatus) -> Self {
        match status.code() {
            Some(c) => ExitCode::Code(c),
            None => {
                #[cfg(unix)]
                let signal = std::os::unix::process::ExitStatusExt::signal(&status);
                #[cfg(not(unix))]
                let signal: Option<i32> = None;
                ExitCode::Signal(signal.unwrap_or(0))
            }
        }
    }

    /// Exit 0.
    pub fn success(self) -> bool {
        self == ExitCode::Code(0)
    }
}

/// When a wait must stop: the step's own time, the run's deadline and its
/// cancel flag.
#[derive(Debug, Clone, Copy)]
pub struct Watch<'a> {
    /// Time the program may still take.
    pub timeout: Duration,
    /// The run's deadline, if any.
    pub deadline: Option<Instant>,
    /// The run's cancel flag.
    pub cancel: &'a AtomicBool,
}

impl Watch<'_> {
    /// Why waiting must stop now that `spent` has passed, if it must.
    fn expired(&self, spent: Duration) -> Option<HostError> {
        if self.cancel.load(Ordering::Relaxed) {
            Some(HostError::Cancelled)
        } else if self.deadline.is_some_and(|d| Instant::now() >= d) {
            Some(HostError::Deadline)
        } else if spent >= self.timeout {
            Some(HostError::TimedOut(self.timeout))
        } else {
            None
        }
    }
}

/// Kills process group `pid` (Unix), so what the program started dies too.
fn kill_group(pid: u32) {
    #[cfg(unix)]
    if let Some(pgid) = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(pgid, rustix::process::Signal::KILL);
    }
    #[cfg(not(unix))]
    let _ = pid;
}

/// Starts `launch` with piped stdin, stdout and stderr.
pub fn start(launch: &Launch) -> Result<Started, HostError> {
    let wants = !launch.network || launch.read_only_fs;
    // The full wrapper first; where a read-only file system cannot be had
    // (no working bwrap), the network one alone (`unshare --net`).
    let full = wants
        .then(|| {
            wrapper(launch.read_only_fs)
                .and_then(|w| w.prefix(&launch.job, launch.network, launch.read_only_fs))
        })
        .flatten();
    let wrapped = match full {
        Some(w) => Some(w),
        None if !launch.network => wrapper(false).and_then(|w| w.prefix(&launch.job, false, false)),
        None => None,
    };
    // What a row says: whether `network = false` holds. (A read-only file
    // system is best effort, stated in the dialog.)
    let isolated = launch.network || wrapped.is_some();
    let mut cmd = match wrapped {
        Some((wrapper, mut args)) => {
            args.push(launch.program.clone());
            args.extend(launch.args.iter().cloned());
            let mut c = Command::new(wrapper);
            c.args(args);
            c
        }
        None => {
            let mut c = Command::new(&launch.program);
            c.args(&launch.args);
            c
        }
    };
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir(&launch.job)
        .env("TMPDIR", &launch.job);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    crate::childenv::scrub_own(&mut cmd);
    let child = cmd.spawn().map_err(|e| HostError::Spawn {
        program: launch.program.to_string_lossy().into_owned(),
        reason: crate::project::fsutil::io_reason(&e),
    })?;
    Ok(Started { child, isolated })
}

/// Kills the child's group and reaps it when dropped. Once the child is
/// reaped its pid may be reused, so its group is no longer signalled from
/// here (a group still holding the pipes is killed by the caller, which
/// knows the group is alive).
struct Reaper {
    child: Option<Child>,
    reaped: bool,
}

impl Reaper {
    fn new(child: Child) -> Self {
        Self {
            child: Some(child),
            reaped: false,
        }
    }

    /// `try_wait` on the child, remembering a reap.
    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        let Some(child) = self.child.as_mut() else {
            return Ok(None);
        };
        // Linux: see the exit without reaping, kill the group while its
        // leader (a zombie) still holds the pid, then reap. So a program's
        // background children die with it even after a clean exit, and the
        // pid is never signalled once it may be reused.
        #[cfg(target_os = "linux")]
        if let Some(pid) = i32::try_from(child.id())
            .ok()
            .and_then(rustix::process::Pid::from_raw)
        {
            use rustix::process::{waitid, WaitId, WaitIdOptions};
            let peek = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
            match waitid(WaitId::Pid(pid), peek) {
                Ok(None) => return Ok(None),
                Ok(Some(_)) => kill_group(child.id()),
                Err(_) => {}
            }
        }
        let status = child.try_wait()?;
        self.reaped |= status.is_some();
        Ok(status)
    }

    fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    fn kill(&mut self) {
        if let Some(mut c) = self.child.take() {
            if !self.reaped {
                kill_group(c.id());
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

impl Drop for Reaper {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Bytes a reader kept, and whether it had to drop some.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Captured {
    /// The bytes kept.
    pub bytes: Vec<u8>,
    /// Whether more was written than kept.
    pub truncated: bool,
}

/// Reads `from` to its end into a capped buffer (the rest is drained and
/// dropped); sets `over` once past `limit` when `strict`.
fn drain(
    mut from: impl Read + Send + 'static,
    limit: usize,
    over: Option<Arc<AtomicBool>>,
) -> Receiver<Captured> {
    let (tx, rx) = mpsc::channel();
    let spawned = thread::Builder::new()
        .name("hexe-proc-read".into())
        .spawn(move || {
            let mut out = Captured::default();
            let mut buf = vec![0u8; 16 * 1024];
            loop {
                let n = match from.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let room = limit.saturating_sub(out.bytes.len());
                let keep = n.min(room);
                out.bytes
                    .extend_from_slice(buf.get(..keep).unwrap_or_default());
                if keep < n {
                    out.truncated = true;
                    if let Some(over) = &over {
                        over.store(true, Ordering::Relaxed);
                    }
                }
            }
            let _ = tx.send(out);
        });
    if spawned.is_err() {
        tracing::warn!("process host: no reader thread");
    }
    rx
}

/// Writes `bytes` to `to` on its own thread, then closes it.
fn feed(mut to: impl Write + Send + 'static, bytes: Vec<u8>) {
    let spawned = thread::Builder::new()
        .name("hexe-proc-write".into())
        .spawn(move || {
            let _ = to.write_all(&bytes);
            let _ = to.flush();
        });
    if spawned.is_err() {
        tracing::warn!("process host: no writer thread");
    }
}

/// How long the next poll sleeps after `n` polls: 1 ms rising to 10 ms.
fn backoff(n: u32) -> Duration {
    Duration::from_millis(u64::from(n.min(9)) + 1)
}

/// What [`run_once`] got from a program that ran to its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    /// Standard output (at most the cap; more fails the run).
    pub stdout: Vec<u8>,
    /// Standard error (capped, the rest dropped).
    pub stderr: Captured,
    /// How it ended.
    pub exit: ExitCode,
    /// Whether the asked isolation held ([`Started::isolated`]).
    pub isolated: bool,
    /// Wall time from start to end.
    pub elapsed: Duration,
}

/// Runs `launch` once: `stdin` is written to it, stdout is kept up to
/// `stdout_cap` (more kills it: [`HostError::OutputTooLarge`]), stderr up
/// to `stderr_cap` (the rest dropped). Ends at the program's exit, or kills
/// its group when `watch` expires.
pub fn run_once(
    launch: &Launch,
    stdin: Vec<u8>,
    stdout_cap: usize,
    stderr_cap: usize,
    watch: &Watch<'_>,
) -> Result<Finished, HostError> {
    if let Some(e) = watch.expired(Duration::ZERO) {
        return Err(e);
    }
    let started = Instant::now();
    let Started {
        mut child,
        isolated,
    } = start(launch)?;
    let (stdin_pipe, stdout_pipe, stderr_pipe) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let mut reaper = Reaper::new(child);
    if let Some(pipe) = stdin_pipe {
        feed(pipe, stdin);
    }
    let over = Arc::new(AtomicBool::new(false));
    let out = stdout_pipe.map(|p| drain(p, stdout_cap, Some(over.clone())));
    let err = stderr_pipe.map(|p| drain(p, stderr_cap, None));
    let mut polls = 0u32;
    let status = loop {
        if over.load(Ordering::Relaxed) {
            reaper.kill();
            return Err(HostError::OutputTooLarge { limit: stdout_cap });
        }
        match reaper.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => {
                reaper.kill();
                return Err(HostError::Wait(e.to_string()));
            }
        }
        if let Some(e) = watch.expired(started.elapsed()) {
            reaper.kill();
            return Err(e);
        }
        thread::sleep(backoff(polls));
        polls = polls.saturating_add(1);
    };
    // The program is gone; what it left in its group still holds the
    // pipes open, so the readers get a grace and the group is then
    // killed.
    let pid = reaper.pid();
    let _ = pid;
    let collect = |rx: Option<Receiver<Captured>>| -> Result<Captured, HostError> {
        let Some(rx) = rx else {
            return Ok(Captured::default());
        };
        // The group was killed at the exit; a process that left it (a new
        // session) and still holds the pipe makes the output incomplete.
        rx.recv_timeout(DRAIN_GRACE * 2)
            .map_err(|_| HostError::Incomplete)
    };
    let stdout = collect(out)?;
    let stderr = collect(err)?;
    drop(reaper);
    if stdout.truncated || over.load(Ordering::Relaxed) {
        return Err(HostError::OutputTooLarge { limit: stdout_cap });
    }
    Ok(Finished {
        stdout: stdout.bytes,
        stderr,
        exit: ExitCode::of(status),
        isolated,
        elapsed: started.elapsed(),
    })
}

/// One framed message: a JSON object header and raw bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// The header (its `len` says how many bytes follow).
    pub header: Map<String, Value>,
    /// The bytes after it.
    pub data: Vec<u8>,
}

/// Reads one frame from `from`: a header line of at most [`MAX_HEADER`]
/// bytes holding a JSON object with a `len` of at most `max_data`, then
/// exactly that many bytes. `Ok(None)` at a clean end of input.
pub fn read_frame(from: &mut impl BufRead, max_data: usize) -> Result<Option<Frame>, String> {
    read_frame_with(from, || max_data)
}

/// [`read_frame`] with the data limit read once the header is in (a
/// session sets it per call, while its reader already waits).
fn read_frame_with(
    from: &mut impl BufRead,
    max_data: impl Fn() -> usize,
) -> Result<Option<Frame>, String> {
    let mut line = Vec::new();
    let n = from
        .take(MAX_HEADER as u64 + 1)
        .read_until(b'\n', &mut line)
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Ok(None);
    }
    if line.last() != Some(&b'\n') {
        return Err(if line.len() > MAX_HEADER {
            format!("header over {MAX_HEADER} bytes")
        } else {
            "the header line is cut off".into()
        });
    }
    let header: Value =
        serde_json::from_slice(&line).map_err(|_| "the header is not JSON".to_owned())?;
    let Value::Object(header) = header else {
        return Err("the header is not a JSON object".into());
    };
    let len = match header.get("len") {
        None => 0,
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| "len is not a size".to_owned())?,
    };
    let max_data = max_data();
    if len > max_data {
        return Err(format!("{len} bytes is over the limit of {max_data}"));
    }
    let mut data = Vec::with_capacity(len.min(1 << 20));
    let got = from
        .take(len as u64)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if got != len {
        return Err(format!("{got} of {len} bytes"));
    }
    Ok(Some(Frame { header, data }))
}

/// The bytes of one frame: `header` (with `len` set to `data`'s length) as
/// one JSON line, then `data`. `None` when the header is over
/// [`MAX_HEADER`].
pub fn encode_frame(mut header: Map<String, Value>, data: &[u8]) -> Option<Vec<u8>> {
    header.insert("len".into(), Value::from(data.len()));
    let mut out = serde_json::to_vec(&Value::Object(header)).ok()?;
    if out.len() >= MAX_HEADER {
        return None;
    }
    out.push(b'\n');
    out.extend_from_slice(data);
    Some(out)
}

/// A program kept running for many framed calls (one per recipe run): the
/// python step's runner, a process plugin later. Killed with its group when
/// dropped.
pub struct Session {
    reaper: Reaper,
    to_child: Option<Sender<Vec<u8>>>,
    frames: Receiver<Result<Frame, String>>,
    max_reply: Arc<AtomicUsize>,
    log: Arc<Mutex<Captured>>,
    log_ended: Receiver<()>,
    isolated: bool,
    broken: Option<HostError>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("isolated", &self.isolated)
            .field("broken", &self.broken)
            .finish_non_exhaustive()
    }
}

/// Fills `log` from `from`, keeping at most `cap` bytes.
/// Copies `from` into `log` (at most `cap` bytes kept) on a thread; the
/// receiver gets `()` (or is closed) when `from` has ended.
fn log_into(
    mut from: impl Read + Send + 'static,
    log: Arc<Mutex<Captured>>,
    cap: usize,
) -> Receiver<()> {
    let (done, ended) = mpsc::sync_channel(1);
    let spawned = thread::Builder::new()
        .name("hexe-proc-log".into())
        .spawn(move || {
            let mut buf = vec![0u8; 8 * 1024];
            loop {
                let n = match from.read(&mut buf) {
                    Ok(0) | Err(_) => {
                        let _ = done.try_send(());
                        return;
                    }
                    Ok(n) => n,
                };
                let mut l = log.lock().unwrap_or_else(PoisonError::into_inner);
                let room = cap.saturating_sub(l.bytes.len());
                let keep = n.min(room);
                l.bytes
                    .extend_from_slice(buf.get(..keep).unwrap_or_default());
                if keep < n {
                    l.truncated = true;
                }
            }
        });
    if spawned.is_err() {
        tracing::warn!("process host: no log thread");
    }
    ended
}

/// Reads frames from `from` until it ends or one is bad.
fn read_frames(from: ChildStdout, max: Arc<AtomicUsize>) -> Receiver<Result<Frame, String>> {
    let (tx, rx) = mpsc::sync_channel(1);
    let spawned = thread::Builder::new()
        .name("hexe-proc-frames".into())
        .spawn(move || {
            let mut from = BufReader::new(from);
            loop {
                match read_frame_with(&mut from, || max.load(Ordering::Relaxed)) {
                    Ok(Some(frame)) => {
                        if tx.send(Ok(frame)).is_err() {
                            return;
                        }
                    }
                    Ok(None) => return,
                    Err(why) => {
                        let _ = tx.send(Err(why));
                        return;
                    }
                }
            }
        });
    if spawned.is_err() {
        tracing::warn!("process host: no frame reader thread");
    }
    rx
}

/// Writes every buffer it receives to `to`, in order.
fn writer(mut to: impl Write + Send + 'static) -> Sender<Vec<u8>> {
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let spawned = thread::Builder::new()
        .name("hexe-proc-send".into())
        .spawn(move || {
            for bytes in rx {
                if to.write_all(&bytes).and_then(|()| to.flush()).is_err() {
                    return;
                }
            }
        });
    if spawned.is_err() {
        tracing::warn!("process host: no sender thread");
    }
    tx
}

impl Session {
    /// Starts `launch` for framed calls; stderr goes to a log of at most
    /// `log_cap` bytes.
    pub fn start(launch: &Launch, log_cap: usize) -> Result<Session, HostError> {
        let Started {
            mut child,
            isolated,
        } = start(launch)?;
        let (stdin, stdout, stderr) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let reaper = Reaper::new(child);
        let (Some(stdin), Some(stdout), Some(stderr)) = (stdin, stdout, stderr) else {
            return Err(HostError::Spawn {
                program: launch.program.to_string_lossy().into_owned(),
                reason: "no pipes".into(),
            });
        };
        let log = Arc::new(Mutex::new(Captured::default()));
        let log_ended = log_into(stderr, log.clone(), log_cap);
        let max_reply = Arc::new(AtomicUsize::new(0));
        Ok(Session {
            reaper,
            to_child: Some(writer(stdin)),
            frames: read_frames(stdout, max_reply.clone()),
            max_reply,
            log,
            log_ended,
            isolated,
            broken: None,
        })
    }

    /// Whether the asked isolation holds ([`Started::isolated`]).
    pub fn isolated(&self) -> bool {
        self.isolated
    }

    /// What the program wrote to stderr so far (capped).
    pub fn log(&self) -> Captured {
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Sends one frame and waits for the reply, whose data may be at most
    /// `max_reply` bytes. A bad or missing reply, an expired `watch` or a
    /// dead program kills the session; every later call then fails the
    /// same way.
    pub fn call(
        &mut self,
        header: Map<String, Value>,
        data: &[u8],
        max_reply: usize,
        watch: &Watch<'_>,
    ) -> Result<Frame, HostError> {
        if let Some(e) = &self.broken {
            return Err(e.clone());
        }
        if let Some(e) = watch.expired(Duration::ZERO) {
            return Err(self.fail(e));
        }
        let Some(bytes) = encode_frame(header, data) else {
            return Err(HostError::Frame(format!(
                "request header over {MAX_HEADER} bytes"
            )));
        };
        self.max_reply.store(max_reply, Ordering::Relaxed);
        let sent = self
            .to_child
            .as_ref()
            .is_some_and(|tx| tx.send(bytes).is_ok());
        if !sent {
            let e = HostError::Ended(self.exit());
            return Err(self.fail(e));
        }
        self.receive(max_reply, watch)
    }

    /// Waits for the next frame without sending (a program's greeting),
    /// its data at most `max_reply` bytes. Fails like [`Self::call`].
    pub fn receive(&mut self, max_reply: usize, watch: &Watch<'_>) -> Result<Frame, HostError> {
        if let Some(e) = &self.broken {
            return Err(e.clone());
        }
        self.max_reply.store(max_reply, Ordering::Relaxed);
        let started = Instant::now();
        loop {
            match self.frames.recv_timeout(Duration::from_millis(10)) {
                Ok(Ok(frame)) => return Ok(frame),
                Ok(Err(why)) => return Err(self.fail(HostError::Frame(why))),
                Err(RecvTimeoutError::Disconnected) => {
                    let e = HostError::Ended(self.exit());
                    return Err(self.fail(e));
                }
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(e) = watch.expired(started.elapsed()) {
                        return Err(self.fail(e));
                    }
                }
            }
        }
    }

    /// How the program ended, if it has (waits a moment for it).
    fn exit(&mut self) -> Option<ExitCode> {
        for _ in 0..50 {
            if let Ok(Some(status)) = self.reaper.try_wait() {
                return Some(ExitCode::of(status));
            }
            thread::sleep(Duration::from_millis(2));
        }
        None
    }

    /// Kills the session for `e` and returns it.
    fn fail(&mut self, e: HostError) -> HostError {
        self.kill();
        self.broken = Some(e.clone());
        e
    }

    /// Ends the session and returns its whole log: closes the program's
    /// input (the runner ends at end of input), waits up to `grace` for
    /// its error output to end, then kills the group. Without the wait, a
    /// line written just before the last reply could be missing.
    pub fn close(mut self, grace: Duration) -> Captured {
        self.to_child = None;
        if self.log_ended.recv_timeout(grace).is_err() {
            self.reaper.kill();
            let _ = self.log_ended.recv_timeout(DRAIN_GRACE);
        }
        self.reaper.kill();
        self.log()
    }

    /// Kills the program (and its group) now.
    pub fn kill(&mut self) {
        self.to_child = None;
        self.reaper.kill();
    }
}

#[cfg(all(test, unix))]
#[path = "process_host_tests.rs"]
mod tests;
