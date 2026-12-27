//! Asynchronous process runner with line streaming, capture and cancellation.
//!
//! [`ToolRunner::spawn`] starts a [`CommandSpec`] on tokio (no shell, stdin
//! closed, `kill_on_drop`) and returns a [`RunHandle`]. Stdout and stderr are
//! split into lines and streamed as [`ToolEvent`]s; stdout is also captured
//! into a bounded buffer for [`Tool::parse`](super::Tool::parse). The last
//! event of every run is [`ToolEvent::Exited`] (or [`ToolEvent::Error`] if
//! waiting on the child failed).
//!
//! The event channel is bounded: while the child runs, a consumer that stops
//! reading applies back-pressure to the child (it blocks on a full pipe).
//! Once the child has exited, pumps that are still blocked after
//! [`ToolRunner::drain_grace`] switch to dropping lines (reported in one
//! [`ToolEvent::Error`]) so the capture always completes; only pipes held
//! open past a second grace period (background grandchildren) are abandoned,
//! and then [`Captured::truncated`] is set. UIs should drain the channel
//! promptly (e.g. a forwarding task into a bounded scrollback) rather than
//! only on render ticks. Call [`RunHandle::wait`] (which drops the receiver)
//! if you only want the final output.
//!
//! # Process groups (G4+, S4)
//!
//! [`ToolRunner::spawn_with`] can start the child in a process group of its
//! own ([`SpawnOptions::own_process_group`]). Cancelling such a run sends
//! `SIGTERM` to the whole group, waits [`SpawnOptions::kill_grace`] and then
//! sends `SIGKILL`, so a wrapper script's children die with it. Once the
//! leader has exited, anything left in its group is killed too (a job ends
//! with its process), and a run whose task is dropped (runtime shutdown)
//! kills the group from a guard. Without a group only the child itself is
//! killed (`kill_on_drop`).
//!
//! **Escaping the group.** A process group is not a container: a
//! descendant that calls `setsid(2)`/`setpgid(2)` (a daemonising tool,
//! `setsid cmd &` in a wrapper) leaves the group and `killpg` no longer
//! reaches it. On Linux every grouped run therefore carries a unique
//! [`JOB_TOKEN_VAR`] in its environment, inherited by all descendants;
//! when the run ends (exit, cancel, timeout or drop) `/proc` is swept for
//! processes whose *initial* environment holds the token, and each one is
//! pinned with a pidfd before it gets `SIGKILL` (no pid-reuse race).
//! Limits: a descendant that `exec`s with a cleared environment (`env -i`)
//! or runs as another user (`sudo`) is not found, and macOS/BSD have no
//! sweep (process group only). `PR_SET_CHILD_SUBREAPER` was rejected: it
//! makes hexe the parent of every orphan, and tokio only reaps children
//! it spawned, so escaped processes would linger as zombies. A cgroup
//! would be exact but needs a delegation hexe cannot assume.
//! [`RunCanceller::kill`] skips the grace (quitting under a time bound).
//!
//! **If hexe dies** (`kill -9`, a crash that skips the shutdown) nothing
//! above runs: running jobs survive it (QA-151 limit). Killing the leaders
//! with hexe (`PR_SET_PDEATHSIG`) needs an `unsafe` `pre_exec` and is a
//! pending decision (PROJECT_CHECKLIST.md follow-up S4+). An orderly exit
//! (Ctrl+Q, `SIGTERM`, `SIGINT`, `SIGHUP`) cancels every job first
//! (`JobManager::shutdown`), which reaches all of them.
//!
//! # Output order
//!
//! Stdout and stderr are separate pipes read by separate tasks: lines of
//! one stream always keep their order, and lines of the two streams are
//! interleaved in the order hexe reads them. When a tool writes both
//! within the same instant (or C stdio buffers its stdout on a pipe, as
//! it does by default), that is not necessarily the order it printed them
//! in; no reader of two pipes can recover that order (QA-156).
//!
//! Long lines are split at [`ToolRunner::max_line`] bytes, never inside a
//! UTF-8 sequence, so a split multi-byte character is not turned into two
//! replacement characters.

use std::io::Read as _;
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use super::command::{CommandSpec, OutputSource};
use super::error::ToolError;
use super::policy::{Decision, TargetPolicy};
use super::target::ToolTarget;
use super::term::LineBuf;
use super::{Tool, ToolOptions};

/// Default cap on captured stdout / result-file size (64 MiB).
pub const DEFAULT_CAPTURE_LIMIT: usize = 64 * 1024 * 1024;
/// Default cap on one streamed line; longer lines are split.
pub const DEFAULT_MAX_LINE: usize = 64 * 1024;

const READ_CHUNK: usize = 8 * 1024;
/// Most bytes of a line being redrawn that one live event carries.
pub const MAX_LIVE: usize = 4 * 1024;

/// Environment variables that point a program at a proxy. Tools inherit
/// hexe's environment; a proxy meant for the tester's browser would
/// otherwise silently route (or break) a scan, so jobs drop these unless
/// they opt in. Unix names are case-sensitive: both spellings are listed.
pub const PROXY_ENV_VARS: [&str; 10] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "FTP_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "ftp_proxy",
];

/// Environment variable carrying a grouped run's unique token (see the
/// module docs, "Escaping the group").
pub const JOB_TOKEN_VAR: &str = "HEXE_JOB_TOKEN";

/// Default time between `SIGTERM` and `SIGKILL` when cancelling a run
/// with its own process group.
pub const DEFAULT_KILL_GRACE: Duration = Duration::from_secs(3);

/// How [`ToolRunner::spawn_with`] starts a process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnOptions {
    /// Working directory (the job's private directory); inherited if `None`.
    pub cwd: Option<PathBuf>,
    /// Start the child in a new process group (Unix; ignored elsewhere), so
    /// cancelling kills its children too.
    pub own_process_group: bool,
    /// Inherited environment variables to remove before the spec's own
    /// `env` is applied (see [`PROXY_ENV_VARS`]).
    pub env_remove: Vec<String>,
    /// Time between `SIGTERM` and `SIGKILL` on cancel (process groups only).
    pub kill_grace: Duration,
}

impl Default for SpawnOptions {
    fn default() -> Self {
        Self {
            cwd: None,
            own_process_group: false,
            env_remove: Vec::new(),
            kill_grace: DEFAULT_KILL_GRACE,
        }
    }
}

/// Something that happened in a running tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolEvent {
    /// One stdout line (lossy UTF-8, without the line terminator).
    Stdout(String),
    /// One stderr line (lossy UTF-8, without the line terminator).
    Stderr(String),
    /// The stdout line being redrawn in place after a `\r` (a progress
    /// line), not ended yet: the newest replaces the last. When it ends it
    /// arrives once more as [`ToolEvent::Stdout`].
    StdoutLive(String),
    /// As [`ToolEvent::StdoutLive`], for stderr.
    StderrLive(String),
    /// The process exited. Always the final event of a successful wait.
    Exited(ExitInfo),
    /// A runner-level problem (read error, streams left open, wait failure).
    Error(String),
}

/// How a process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitInfo {
    /// Exit code, if the process exited normally.
    pub code: Option<i32>,
    /// Terminating signal (Unix), if killed by one.
    pub signal: Option<i32>,
    /// Whether the exit status means success.
    pub success: bool,
    /// Whether the run was cancelled through the handle.
    pub cancelled: bool,
}

impl ExitInfo {
    fn from_status(status: ExitStatus, cancelled: bool) -> Self {
        #[cfg(unix)]
        let signal = std::os::unix::process::ExitStatusExt::signal(&status);
        #[cfg(not(unix))]
        let signal = None;
        Self {
            code: status.code(),
            signal,
            success: status.success(),
            cancelled,
        }
    }
}

/// A bounded byte capture.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Captured {
    /// The captured bytes (at most the runner's capture limit).
    pub bytes: Vec<u8>,
    /// Whether more bytes were produced than kept.
    pub truncated: bool,
}

impl Captured {
    fn push(&mut self, chunk: &[u8], limit: usize) {
        let room = limit.saturating_sub(self.bytes.len());
        let keep = chunk.len().min(room);
        self.bytes
            .extend_from_slice(chunk.get(..keep).unwrap_or_default());
        if keep < chunk.len() {
            self.truncated = true;
        }
    }
}

/// Final result of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutput {
    /// How the process ended.
    pub exit: ExitInfo,
    /// Captured stdout.
    pub stdout: Captured,
}

/// Whether the user confirmed a run whose decision was not `Allowed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirmation {
    /// No confirmation given: only `Allowed` runs may start.
    NotConfirmed,
    /// The user explicitly confirmed after seeing the command.
    Confirmed,
}

/// A command ready to run plus the scope verdict the UI must honor.
///
/// Fields are private so a verdict can only come from
/// [`ToolRunner::prepare`] and the command cannot be swapped after it was
/// checked: [`ToolRunner::launch`] runs exactly what was vetted and shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedRun {
    tool_id: String,
    spec: CommandSpec,
    decision: Decision,
    host_decisions: Vec<(String, Decision)>,
}

impl PreparedRun {
    /// Id of the tool that built the command.
    pub fn tool_id(&self) -> &str {
        &self.tool_id
    }

    /// The exact command that [`ToolRunner::launch`] will run.
    pub fn spec(&self) -> &CommandSpec {
        &self.spec
    }

    /// Combined verdict over all target hosts (most restrictive wins).
    pub fn decision(&self) -> Decision {
        self.decision
    }

    /// Verdict per target host.
    pub fn host_decisions(&self) -> &[(String, Decision)] {
        &self.host_decisions
    }

    /// The exact, shell-quoted command line to show the user.
    pub fn command_line(&self) -> String {
        self.spec.to_string()
    }
}

/// Cancel levels carried by a [`RunCanceller`].
const RUN: u8 = 0;
const CANCEL: u8 = 1;
const KILL: u8 = 2;

/// Cancels a run from anywhere (cloneable).
#[derive(Debug, Clone)]
pub struct RunCanceller(Arc<watch::Sender<u8>>);

impl RunCanceller {
    /// Requests cancellation: the child is killed and the run winds down
    /// (a process group gets `SIGTERM`, then `SIGKILL` after the grace).
    pub fn cancel(&self) {
        self.0.send_if_modified(|l| {
            let up = *l < CANCEL;
            *l = (*l).max(CANCEL);
            up
        });
    }

    /// Like [`cancel`](Self::cancel) but without the grace: `SIGKILL` now
    /// (also cuts a grace already running short).
    pub fn kill(&self) {
        self.0.send_if_modified(|l| {
            let up = *l < KILL;
            *l = KILL;
            up
        });
    }
}

/// A running tool: event stream, cancellation and final output.
///
/// Dropping the handle (and every [`RunCanceller`]) kills the process.
#[derive(Debug)]
pub struct RunHandle {
    events: mpsc::Receiver<ToolEvent>,
    cancel: RunCanceller,
    task: JoinHandle<Result<RunOutput, ToolError>>,
    pid: Option<u32>,
}

impl RunHandle {
    /// Next streamed event; `None` once the run has fully finished.
    pub async fn next_event(&mut self) -> Option<ToolEvent> {
        self.events.recv().await
    }

    /// The event receiver, for use in `select!` loops.
    pub fn events_mut(&mut self) -> &mut mpsc::Receiver<ToolEvent> {
        &mut self.events
    }

    /// OS process id, if known.
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Requests cancellation (kills the child).
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// A cloneable canceller for this run.
    pub fn canceller(&self) -> RunCanceller {
        self.cancel.clone()
    }

    /// Stops streaming and waits for the process to end; returns the capture.
    pub async fn wait(self) -> Result<RunOutput, ToolError> {
        let Self {
            events,
            cancel,
            task,
            ..
        } = self;
        drop(events);
        let result = task
            .await
            .map_err(|e| ToolError::Io(std::io::Error::other(e.to_string())));
        drop(cancel);
        result?
    }
}

/// Spawns tool processes and enforces the scope-confirmation handshake.
#[derive(Debug, Clone)]
pub struct ToolRunner {
    /// Max bytes of stdout (or result file) kept for parsing.
    pub capture_limit: usize,
    /// Max bytes per streamed line before it is split.
    pub max_line: usize,
    /// How long to wait for output pipes to close after the process exits
    /// (grandchildren may hold them open).
    pub drain_grace: Duration,
    /// Event channel capacity.
    pub channel_capacity: usize,
}

impl Default for ToolRunner {
    fn default() -> Self {
        Self {
            capture_limit: DEFAULT_CAPTURE_LIMIT,
            max_line: DEFAULT_MAX_LINE,
            drain_grace: Duration::from_secs(2),
            channel_capacity: 1024,
        }
    }
}

impl ToolRunner {
    /// Builds the command for `tool` and checks every target host with
    /// `policy` (most restrictive wins). A target with ffuf's `FUZZ` in its
    /// authority is `Denied` under any policy.
    pub fn prepare(
        &self,
        tool: &dyn Tool,
        target: &ToolTarget,
        opts: &ToolOptions,
        policy: &dyn TargetPolicy,
    ) -> Result<PreparedRun, ToolError> {
        let spec = tool.command(target, opts)?;
        let host_decisions: Vec<(String, Decision)> = target
            .hosts()
            .iter()
            .map(|h| (h.clone(), policy.check(h)))
            .collect();
        // ffuf's `FUZZ` in any authority (host, port or userinfo, which host
        // extraction strips) can retarget the run: refused whatever the
        // policy, as in `scope::check_tool_target`.
        let fuzz_in_authority = target
            .values()
            .iter()
            .any(|v| crate::scope::fuzz_in_authority(v));
        let decision = if fuzz_in_authority {
            Decision::Denied
        } else {
            let d = host_decisions
                .iter()
                .map(|(_, d)| *d)
                .reduce(Decision::combine)
                .unwrap_or(Decision::NeedsConfirmation);
            // Extra arguments that send the run elsewhere (a proxy, a
            // `Host:` header, a target list) are never plainly in scope.
            if super::retargeting_args(tool.id(), &spec.args).is_empty() {
                d
            } else {
                d.combine(Decision::NeedsConfirmation)
            }
        };
        Ok(PreparedRun {
            tool_id: tool.id().to_owned(),
            spec,
            decision,
            host_decisions,
        })
    }

    /// Spawns a prepared run if its decision permits it: `Allowed` always,
    /// `NeedsConfirmation` only when `Confirmed`, `Denied` never.
    pub fn launch(
        &self,
        prepared: &PreparedRun,
        confirmation: Confirmation,
    ) -> Result<RunHandle, ToolError> {
        match (prepared.decision, confirmation) {
            (Decision::Allowed, _) | (Decision::NeedsConfirmation, Confirmation::Confirmed) => {
                self.spawn(&prepared.spec)
            }
            (decision, _) => Err(ToolError::NotPermitted(decision)),
        }
    }

    /// Spawns `spec` directly, **without any policy check**: for presence
    /// probes and tests. Feature code that targets hosts must go through
    /// [`prepare`](Self::prepare) + [`launch`](Self::launch). Must be called
    /// inside a tokio runtime. Spawn failures (e.g. missing binary) are returned here.
    ///
    /// Refuses specs whose rendering would not match what runs (see
    /// [`CommandSpec::validate`]). If the spec's output is a file, any
    /// existing file there is removed first so a run that fails before
    /// writing can never be parsed as the previous run's results.
    pub fn spawn(&self, spec: &CommandSpec) -> Result<RunHandle, ToolError> {
        self.spawn_with(spec, &SpawnOptions::default())
    }

    /// [`spawn`](Self::spawn) with a working directory, a process group of
    /// its own and a filtered environment (see [`SpawnOptions`]). Like
    /// `spawn`, this performs **no policy check**: the jobs manager calls it
    /// only for runs the user confirmed.
    pub fn spawn_with(
        &self,
        spec: &CommandSpec,
        options: &SpawnOptions,
    ) -> Result<RunHandle, ToolError> {
        spec.validate()?;
        if let OutputSource::File(path) = &spec.output {
            // One unlink: the same order of cost as the fork/exec below.
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(ToolError::Io(e)),
            }
        }
        let mut cmd = tokio::process::Command::new(&spec.program);
        // QA-1746: no HEXE_* variable reaches a tool.
        crate::childenv::scrub_own(&mut cmd);
        for key in &options.env_remove {
            cmd.env_remove(key);
        }
        cmd.args(&spec.args)
            .envs(spec.env.iter().map(|(k, v)| (k, v)));
        // A secret never reaches a tool, even when a spec names it.
        crate::childenv::scrub_secrets(&mut cmd);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(dir) = &options.cwd {
            cmd.current_dir(dir);
        }
        let token = options.own_process_group.then(new_token);
        if let Some(t) = &token {
            cmd.env(JOB_TOKEN_VAR, t);
        }
        #[cfg(unix)]
        if options.own_process_group {
            // 0: the child's own pid becomes the group id.
            cmd.process_group(0);
        }
        let mut child = cmd.spawn().map_err(|source| ToolError::Spawn {
            program: spec.program.clone(),
            source,
        })?;
        let pid = child.id();
        let mut group = Group::new(pid.filter(|_| options.own_process_group), token);
        let kill_grace = options.kill_grace;

        let (tx, events) = mpsc::channel(self.channel_capacity.max(1));
        let (cancel_tx, mut cancel_rx) = watch::channel(RUN);
        // Flipped once the child has exited and the consumer is too slow to
        // keep up: pumps then stop blocking on the channel and drop lines
        // instead, so the capture (which is what gets parsed) still completes.
        let (lossy_tx, lossy_rx) = watch::channel(false);
        let dropped = Arc::new(AtomicU64::new(0));
        let capture = Arc::new(Mutex::new(Captured::default()));

        let out_task = child.stdout.take().map(|s| {
            tokio::spawn(pump(
                s,
                Makers {
                    line: ToolEvent::Stdout,
                    live: ToolEvent::StdoutLive,
                },
                Sink::new(&tx, &lossy_rx, &dropped),
                Some((capture.clone(), self.capture_limit)),
                self.max_line,
            ))
        });
        let err_task = child.stderr.take().map(|s| {
            tokio::spawn(pump(
                s,
                Makers {
                    line: ToolEvent::Stderr,
                    live: ToolEvent::StderrLive,
                },
                Sink::new(&tx, &lossy_rx, &dropped),
                None,
                self.max_line,
            ))
        });
        let grace = self.drain_grace;

        let task = tokio::spawn(async move {
            // Cancellation also fires when every sender (handle + cancellers) is dropped.
            let waited = tokio::select! {
                status = child.wait() => Some(status),
                _ = cancel_rx.wait_for(|c| *c >= CANCEL) => None,
            };
            let (status, cancelled) = match waited {
                Some(status) => (status, false),
                None if group.active() => {
                    // The whole group: SIGTERM, a grace period (cut short
                    // by `kill`), then SIGKILL.
                    let now = *cancel_rx.borrow() >= KILL;
                    if !now {
                        group.signal(GroupSignal::Term);
                    }
                    let graceful = async {
                        if now {
                            return None;
                        }
                        tokio::select! {
                            r = tokio::time::timeout(kill_grace, child.wait()) => r.ok(),
                            // Escalated, or every canceller dropped.
                            _ = cancel_rx.wait_for(|c| *c >= KILL) => None,
                        }
                    }
                    .await;
                    let status = match graceful {
                        Some(status) => status,
                        None => {
                            group.signal(GroupSignal::Kill);
                            let _ = child.start_kill();
                            child.wait().await
                        }
                    };
                    (status, true)
                }
                None => {
                    // Already-exited children make start_kill fail; that is fine.
                    let _ = child.start_kill();
                    (child.wait().await, true)
                }
            };
            // The job ends with its process: whatever is left in its group
            // (background children holding the pipes) goes too, and so do
            // descendants that left the group (Linux sweep).
            group.finish().await;

            let mut tasks: Vec<JoinHandle<()>> = out_task.into_iter().chain(err_task).collect();
            // Phase 1: keep streaming with back-pressure for `grace`.
            let mut drained = tokio::time::timeout(grace, join_all(&mut tasks))
                .await
                .is_ok();
            if !drained {
                // Phase 2: the consumer is slow (or a grandchild holds the
                // pipes). Stop blocking on the channel so the capture can
                // finish, and give the pipes another `grace` to close.
                lossy_tx.send_replace(true);
                drained = tokio::time::timeout(grace, join_all(&mut tasks))
                    .await
                    .is_ok();
            }
            if !drained {
                tasks.iter().for_each(JoinHandle::abort);
                // Await the aborted pumps so none can emit after `Exited`.
                join_all(&mut tasks).await;
                if let Ok(mut c) = capture.lock() {
                    // Unread pipe data is lost: the capture is incomplete.
                    c.truncated = true;
                }
                let _ = tx
                    .send(ToolEvent::Error(
                        "output streams still open after exit (background child?); stopped reading"
                            .to_owned(),
                    ))
                    .await;
            }
            let dropped = dropped.load(Ordering::Relaxed);
            if dropped > 0 {
                let _ = tx
                    .send(ToolEvent::Error(format!(
                        "{dropped} output line(s) were not streamed because the consumer fell \
                         behind; captured output is unaffected"
                    )))
                    .await;
            }

            let stdout = capture
                .lock()
                .map(|mut c| std::mem::take(&mut *c))
                .unwrap_or_default();
            match status {
                Ok(status) => {
                    let exit = ExitInfo::from_status(status, cancelled);
                    let _ = tx.send(ToolEvent::Exited(exit)).await;
                    Ok(RunOutput { exit, stdout })
                }
                Err(e) => {
                    let _ = tx.send(ToolEvent::Error(format!("wait failed: {e}"))).await;
                    Err(ToolError::Io(e))
                }
            }
        });

        Ok(RunHandle {
            events,
            cancel: RunCanceller(Arc::new(cancel_tx)),
            task,
            pid,
        })
    }

    /// The bytes [`Tool::parse`](super::Tool::parse) expects for `spec`:
    /// captured stdout, or the result file read (bounded) off the UI thread.
    pub async fn results(&self, spec: &CommandSpec, run: RunOutput) -> Result<Captured, ToolError> {
        match &spec.output {
            OutputSource::Stdout => Ok(run.stdout),
            OutputSource::None => Ok(Captured::default()),
            OutputSource::File(path) => {
                let path = path.clone();
                let limit = self.capture_limit;
                tokio::task::spawn_blocking(move || read_bounded(&path, limit))
                    .await
                    .map_err(|e| ToolError::Io(std::io::Error::other(e.to_string())))?
            }
        }
    }
}

fn read_bounded(path: &std::path::Path, limit: usize) -> Result<Captured, ToolError> {
    let file = std::fs::File::open(path)?;
    let mut bytes = Vec::new();
    let take = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
    file.take(take).read_to_end(&mut bytes)?;
    let truncated = bytes.len() > limit;
    bytes.truncate(limit);
    Ok(Captured { bytes, truncated })
}

/// Where to split `bytes` so the head is at most `max` bytes and does not
/// end inside a UTF-8 sequence: `max`, moved back to the start of the
/// character that straddles it (at most 3 bytes). Invalid input, or a
/// `max` smaller than one character, splits at `max` (never 0, so a split
/// always makes progress).
fn utf8_cut(bytes: &[u8], max: usize) -> usize {
    let max = max.max(1).min(bytes.len());
    let continuation = |i: usize| bytes.get(i).is_some_and(|b| b & 0xC0 == 0x80);
    let mut cut = max;
    for _ in 0..3 {
        if cut > 0 && continuation(cut) {
            cut -= 1;
        }
    }
    if cut == 0 || continuation(cut) {
        max
    } else {
        cut
    }
}

/// Which signal [`Group::signal`] sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GroupSignal {
    Term,
    Kill,
}

/// A child's own process group: signalled as a whole on cancel, killed
/// once the leader has exited, and from `Drop` if the run is torn down
/// before that (the runtime shut down mid-run).
#[derive(Debug)]
struct Group {
    #[cfg(unix)]
    pgid: Option<rustix::process::Pid>,
    /// The run's [`JOB_TOKEN_VAR`] value (grouped runs only).
    token: Option<String>,
}

impl Group {
    fn new(pid: Option<u32>, token: Option<String>) -> Self {
        #[cfg(unix)]
        {
            let pgid = pid
                .and_then(|p| i32::try_from(p).ok())
                .and_then(rustix::process::Pid::from_raw);
            Self { pgid, token }
        }
        #[cfg(not(unix))]
        {
            let _ = pid;
            Self { token }
        }
    }

    /// Whether the child leads a group of its own.
    fn active(&self) -> bool {
        #[cfg(unix)]
        {
            self.pgid.is_some()
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    /// Signals every process in the group; a group that is already gone
    /// (`ESRCH`) is fine.
    fn signal(&self, sig: GroupSignal) {
        #[cfg(unix)]
        if let Some(pgid) = self.pgid {
            use rustix::process::{kill_process_group, Signal};
            let sig = match sig {
                GroupSignal::Term => Signal::TERM,
                GroupSignal::Kill => Signal::KILL,
            };
            let _ = kill_process_group(pgid, sig);
        }
        #[cfg(not(unix))]
        let _ = sig;
    }

    /// Kills what is left of the group, sweeps for descendants that left
    /// it (off the async threads) and disarms the guard.
    async fn finish(&mut self) {
        self.signal(GroupSignal::Kill);
        #[cfg(unix)]
        {
            self.pgid = None;
        }
        if let Some(token) = self.token.take() {
            let _ = tokio::task::spawn_blocking(move || sweep::kill_marked(&token)).await;
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.signal(GroupSignal::Kill);
        if let Some(token) = self.token.take() {
            // Teardown only (the run was dropped mid-flight): one short,
            // synchronous /proc scan.
            sweep::kill_marked(&token);
        }
    }
}

/// A token no other run of this or any other hexe process shares.
fn new_token() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{}-{nanos:x}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Finds and kills processes carrying a run's token (module docs).
mod sweep {
    /// Most bytes read of one `/proc/<pid>/environ`.
    #[cfg(target_os = "linux")]
    const MAX_ENVIRON: u64 = 1024 * 1024;

    /// `SIGKILL`s every other process whose initial environment holds
    /// `JOB_TOKEN_VAR=token`; returns how many. Linux only (0 elsewhere).
    pub(super) fn kill_marked(token: &str) -> usize {
        #[cfg(target_os = "linux")]
        {
            linux(token)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = token;
            0
        }
    }

    #[cfg(target_os = "linux")]
    fn linux(token: &str) -> usize {
        use std::io::Read as _;

        use rustix::io::Errno;
        use rustix::process::{
            kill_process, pidfd_open, pidfd_send_signal, Pid, PidfdFlags, Signal,
        };

        let needle = format!("{}={token}", super::JOB_TOKEN_VAR);
        let me = std::process::id();
        let Ok(dir) = std::fs::read_dir("/proc") else {
            return 0;
        };
        let mut killed = 0;
        for entry in dir.flatten() {
            let Some(raw) = entry
                .file_name()
                .to_str()
                .and_then(|s| s.parse::<i32>().ok())
            else {
                continue;
            };
            if u32::try_from(raw).ok() == Some(me) {
                continue;
            }
            let Some(pid) = Pid::from_raw(raw) else {
                continue;
            };
            // Pin the process before reading it: if the pid is reused
            // afterwards, the pidfd still names the process we read.
            let pidfd = match pidfd_open(pid, PidfdFlags::empty()) {
                Ok(fd) => Some(fd),
                Err(Errno::NOSYS) => None, // kernel < 5.3: plain kill
                Err(_) => continue,        // gone
            };
            let mut env = Vec::new();
            let read = std::fs::File::open(format!("/proc/{raw}/environ"))
                .and_then(|f| f.take(MAX_ENVIRON).read_to_end(&mut env));
            // Another user's process is unreadable: never ours to kill.
            if read.is_err() || !env.split(|b| *b == 0).any(|v| v == needle.as_bytes()) {
                continue;
            }
            let sent = match &pidfd {
                Some(fd) => pidfd_send_signal(fd, Signal::KILL),
                None => kill_process(pid, Signal::KILL),
            };
            if sent.is_ok() {
                killed += 1;
            }
        }
        if killed > 0 {
            tracing::info!(killed, "killed processes that had left a job's group");
        }
        killed
    }
}

/// Awaits every pump; resumable after a timeout because handles are polled by reference.
async fn join_all(tasks: &mut [JoinHandle<()>]) {
    for t in tasks.iter_mut() {
        let _ = t.await;
    }
}

/// Where a pump delivers events: blocking sends normally, lossy once told to.
struct Sink {
    tx: mpsc::Sender<ToolEvent>,
    lossy: watch::Receiver<bool>,
    dropped: Arc<AtomicU64>,
}

impl Sink {
    fn new(
        tx: &mpsc::Sender<ToolEvent>,
        lossy: &watch::Receiver<bool>,
        dropped: &Arc<AtomicU64>,
    ) -> Self {
        Self {
            tx: tx.clone(),
            lossy: lossy.clone(),
            dropped: dropped.clone(),
        }
    }

    /// Sends `event`; a closed receiver is ignored (capture continues).
    async fn send(&mut self, event: ToolEvent) {
        if *self.lossy.borrow() {
            if let Err(mpsc::error::TrySendError::Full(_)) = self.tx.try_send(event) {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            return;
        }
        let lossy = &mut self.lossy;
        tokio::select! {
            biased;
            _ = self.tx.send(event) => {}
            // Switched to lossy while blocked: this event is dropped.
            _ = lossy.wait_for(|l| *l) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// How a pump wraps what it reads: a whole line, or the line being
/// overwritten in place.
#[derive(Clone, Copy)]
struct Makers {
    line: fn(String) -> ToolEvent,
    live: fn(String) -> ToolEvent,
}

/// Reads `reader` to EOF, emitting lines via `make` and optionally capturing.
///
/// A `\r` starts the line over ([`LineBuf`]): only what a terminal would
/// show is kept, and while such a line is unfinished each read announces
/// it as `make.live` (a progress line that never ends in `\n`).
async fn pump<R: AsyncRead + Unpin>(
    mut reader: R,
    make: Makers,
    mut sink: Sink,
    capture: Option<(Arc<Mutex<Captured>>, usize)>,
    max_line: usize,
) {
    let max_line = max_line.max(1);
    let mut buf = vec![0u8; READ_CHUNK];
    let mut line = LineBuf::default();
    let emit =
        |f: fn(String) -> ToolEvent, bytes: &[u8]| f(String::from_utf8_lossy(bytes).into_owned());
    loop {
        let n = match reader.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                sink.send(ToolEvent::Error(format!("read failed: {e}")))
                    .await;
                break;
            }
        };
        let chunk = buf.get(..n).unwrap_or_default();
        if let Some((cap, limit)) = &capture {
            if let Ok(mut c) = cap.lock() {
                c.push(chunk, *limit);
            }
        }
        let mut rest = chunk;
        loop {
            let stop = rest.iter().position(|&b| b == b'\n' || b == b'\r');
            let piece = match stop {
                Some(pos) => rest.get(..pos).unwrap_or_default(),
                None => rest,
            };
            line.extend(piece);
            // Never emit more than `max_line` bytes per event, and never
            // split a UTF-8 sequence.
            while line.cur_len() > max_line {
                let head = line.split_head(utf8_cut(line.cur(), max_line));
                sink.send(emit(make.line, &head)).await;
            }
            match stop.and_then(|pos| rest.get(pos).map(|b| (pos, *b))) {
                Some((pos, b'\n')) => {
                    let done = line.finish();
                    sink.send(emit(make.line, &done)).await;
                    rest = rest.get(pos + 1..).unwrap_or_default();
                }
                Some((pos, _)) => {
                    line.carriage_return();
                    rest = rest.get(pos + 1..).unwrap_or_default();
                }
                None => break,
            }
        }
        if line.is_overwritten() && !line.is_empty() {
            // A preview, not the line: a few KiB on a character boundary,
            // so a tool dribbling bytes into a long line is not copied
            // whole on every read (the job manager masks a cut secret).
            let visible = line.visible();
            let head = visible
                .get(..utf8_cut(visible, MAX_LIVE))
                .unwrap_or(visible);
            sink.send(emit(make.live, head)).await;
        }
    }
    if !line.is_empty() {
        let done = line.finish();
        sink.send(emit(make.line, &done)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_is_bounded() {
        let mut c = Captured::default();
        c.push(b"hello", 8);
        assert!(!c.truncated);
        c.push(b"world", 8);
        assert_eq!(c.bytes, b"hellowor");
        assert!(c.truncated);
        c.push(b"", 8);
        assert_eq!(c.bytes.len(), 8);
    }

    #[test]
    fn utf8_cut_never_splits_a_character() {
        // "aé€😀": 1 + 2 + 3 + 4 bytes.
        let s = "aé€😀".as_bytes();
        assert_eq!(utf8_cut(s, 1), 1);
        assert_eq!(utf8_cut(s, 2), 1, "inside é");
        assert_eq!(utf8_cut(s, 3), 3);
        assert_eq!(utf8_cut(s, 4), 3, "inside €");
        assert_eq!(utf8_cut(s, 5), 3, "inside €");
        assert_eq!(utf8_cut(s, 6), 6);
        assert_eq!(utf8_cut(s, 8), 6, "inside 😀");
        assert_eq!(utf8_cut(s, 9), 6, "inside 😀");
        assert_eq!(utf8_cut(s, 10), 10);
        assert_eq!(utf8_cut(s, 99), 10);
        // A max smaller than the first character still makes progress.
        assert_eq!(utf8_cut("😀".as_bytes(), 2), 2);
        // Not UTF-8 (a run of continuation bytes): split at max.
        assert_eq!(utf8_cut(&[0x80; 8], 4), 4);
        assert_eq!(utf8_cut(&[], 4), 0);
    }

    #[test]
    fn read_bounded_reports_truncation() {
        let dir = std::env::temp_dir().join(format!("hexe-rb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("out.json");
        std::fs::write(&p, b"0123456789").unwrap();
        let c = read_bounded(&p, 4).unwrap();
        assert_eq!((c.bytes.as_slice(), c.truncated), (&b"0123"[..], true));
        let c = read_bounded(&p, 10).unwrap();
        assert!(!c.truncated);
        assert!(matches!(
            read_bounded(&dir.join("missing"), 4),
            Err(ToolError::Io(_))
        ));
        let _ = std::fs::remove_dir_all(dir);
    }

    proptest::proptest! {
        #[test]
        fn a_line_split_always_advances(
            bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 1..64),
            max in 0usize..80,
        ) {
            let cut = utf8_cut(&bytes, max);
            proptest::prop_assert!(cut >= 1 && cut <= max.max(1).min(bytes.len()));
        }

        #[test]
        fn a_line_split_keeps_characters_whole(s in "\\PC{1,40}", max in 4usize..80) {
            proptest::prop_assert!(s.is_char_boundary(utf8_cut(s.as_bytes(), max)));
        }
    }
}
