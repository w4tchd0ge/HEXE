//! Running process steps inside a recipe run (playtest PT-L3.3 `shell`,
//! PT-L2.2 `python`; proposals `playtest-L3-shell-step.md` §4.1, §4.5 and
//! `playtest-L2-python-steps.md` §4.1–§4.6).
//!
//! The rules the engine enforces, whatever a front end does:
//!
//! - **Workbench only.** A build for `Sample` or `Payload` refuses the step
//!   (no config key lifts it); the executor checks the profile again.
//! - **Bake only.** A run without a [`ProcessPermit`]
//!   ([`RunLimits::process`](super::RunLimits::process)) never starts a
//!   program: previews, inline runs and every other consumer get
//!   [`ProcessError::NotPermitted`]. The engine hands a permit only to an
//!   explicit bake.
//! - **Master switch.** [`ProcessPermit::enabled`] (`[transmutations]
//!   process_steps`, `config.toml` only, default on).
//! - **First-run confirmation.** The hash ([`shell_hash`], [`python_hash`])
//!   of the exact command or code about to run (a script's bytes are read
//!   once, hashed, and those very bytes are what runs) must be in
//!   [`ProcessPermit::approved`]; otherwise
//!   [`ProcessError::NotApproved`] carries the hash to confirm. A changed
//!   byte, or a changed `network`, is a new hash.
//! - **Data stays data.** The step's input goes to stdin (shell) or into a
//!   framed call (python); the command and the code are never
//!   interpolated. The program runs in a new empty job folder with a
//!   scrubbed environment, its own process group, and without network
//!   where the machine can isolate it ([`crate::process_host`]).
//!
//! One python process serves every call of its step in one run (a step in
//! a fork of 5,000 branches is 5,000 calls to one process), with one time
//! budget for the step in all; it is killed when the run ends.

use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::ops::process::{ProcessError, ProcessKind, ProcessOp, PythonSource};
use crate::ops::{OpCx, OpError};
use crate::process_host::{self, Captured, HostError, JobDir, Launch, Session, Watch};
use crate::project::trust::sha256_tag;

/// Most bytes one call of a process step may return (proposal L2 §4.5).
pub const MAX_PROCESS_OUTPUT: usize = 8 * 1024 * 1024;
/// Most bytes of stderr kept per step (the log).
pub const MAX_PROCESS_LOG: usize = 64 * 1024;
/// Largest python script file read.
pub const MAX_SCRIPT_BYTES: u64 = 1024 * 1024;
/// The folder of the user's python scripts inside the config folder.
pub const PYTHON_SCRIPTS_DIR: &str = "scripts/python";
/// What a step row says when `network = false` cannot be kept here.
/// How long a python step's process gets to end on its own at the end of
/// a run (so its last log lines are read) before it is killed.
const CLOSE_GRACE: Duration = Duration::from_millis(500);

pub const NOT_ISOLATED: &str = "network: not isolated on this machine";
/// The longest an interpreter probe may take.
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest detail line shown, in characters.
const DETAIL_CHARS: usize = 200;

/// The approval hash of a `shell` step: its command line and its network
/// switch.
pub fn shell_hash(command: &str, network: bool) -> String {
    approval_hash("shell", network, command.as_bytes())
}

/// The approval hash of a `python` step: its code (inline, or the script
/// file's bytes) and its network switch.
pub fn python_hash(code: &[u8], network: bool) -> String {
    approval_hash("python", network, code)
}

fn approval_hash(kind: &str, network: bool, text: &[u8]) -> String {
    let mut bytes = Vec::with_capacity(text.len() + 32);
    bytes.extend_from_slice(b"hexe-process-step/v1\0");
    bytes.extend_from_slice(kind.as_bytes());
    bytes.push(0);
    bytes.push(if network { b'1' } else { b'0' });
    bytes.push(0);
    bytes.extend_from_slice(text);
    sha256_tag(&bytes)
}

/// A python 3 interpreter found on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonInterpreter {
    /// The program.
    pub program: PathBuf,
    /// Arguments before HEXE's own (`-3` for the Windows launcher `py`).
    pub prefix: Vec<OsString>,
    /// Its version (`3.12.1`).
    pub version: String,
}

/// The version `program` reports, if it is python 3.
fn probe_python(program: &Path, prefix: &[OsString]) -> Result<String, String> {
    let job = JobDir::new().map_err(|e| e.to_string())?;
    let mut args = prefix.to_vec();
    args.extend(
        [
            "-I",
            "-c",
            "import sys;sys.stdout.write('%d.%d.%d' % sys.version_info[:3])",
        ]
        .map(OsString::from),
    );
    let launch = Launch {
        program: program.as_os_str().to_owned(),
        args,
        job: job.path().to_owned(),
        network: true,
        read_only_fs: false,
    };
    let never = std::sync::atomic::AtomicBool::new(false);
    let watch = Watch {
        timeout: PROBE_TIMEOUT,
        deadline: None,
        cancel: &never,
    };
    let out =
        process_host::run_once(&launch, Vec::new(), 64, 1024, &watch).map_err(|e| e.to_string())?;
    let version = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if !out.exit.success() {
        return Err(format!("{} ({})", program.display(), out.exit));
    }
    if !version.starts_with("3.") {
        return Err(format!("{} is version {version}", program.display()));
    }
    Ok(version)
}

/// The interpreter to use: `configured` (`[transmutations.python]
/// interpreter`, a path or a name on `PATH`) when not empty; else the first
/// `python3` on `PATH`, then a `python` that reports version 3 (Windows:
/// `py -3`). Runs the candidates: call it off the UI thread. `Err` names
/// what was tried.
pub fn find_python(
    configured: &str,
    path: Option<&std::ffi::OsStr>,
) -> Result<PythonInterpreter, String> {
    let resolve = |name: &str| -> Option<PathBuf> {
        let p = Path::new(name);
        if p.is_absolute() {
            Some(p.to_owned())
        } else {
            process_host::search_path(std::ffi::OsStr::new(name), path)
        }
    };
    let configured = configured.trim();
    let mut tried = Vec::new();
    let candidates: Vec<(&str, Vec<OsString>)> = if !configured.is_empty() {
        vec![(configured, Vec::new())]
    } else if cfg!(windows) {
        vec![
            ("py", vec!["-3".into()]),
            ("python3", Vec::new()),
            ("python", Vec::new()),
        ]
    } else {
        vec![("python3", Vec::new()), ("python", Vec::new())]
    };
    for (name, prefix) in candidates {
        let Some(program) = resolve(name) else {
            tried.push(format!("{name}: not on PATH"));
            continue;
        };
        match probe_python(&program, &prefix) {
            Ok(version) => {
                return Ok(PythonInterpreter {
                    program,
                    prefix,
                    version,
                })
            }
            Err(why) => tried.push(why),
        }
    }
    Err(tried.join("; "))
}

/// What a bake may run: handed to [`RunLimits::process`](super::RunLimits)
/// by the engine for an explicit bake only.
#[derive(Debug, Clone)]
pub struct ProcessPermit {
    /// `[transmutations] process_steps` (default on).
    pub enabled: bool,
    /// The approved command and code hashes: global recipes, the project's
    /// when it is trusted with commands, and this session's `Run once`.
    pub approved: BTreeSet<String>,
    /// The python interpreter, or why there is none.
    pub python: Result<PythonInterpreter, String>,
    /// Where a python step's `script` name resolves
    /// (`<config>/scripts/python`); `None`: scripts are refused.
    pub scripts_dir: Option<PathBuf>,
}

impl Default for ProcessPermit {
    fn default() -> Self {
        Self {
            enabled: true,
            approved: BTreeSet::new(),
            python: Err("not looked for".into()),
            scripts_dir: None,
        }
    }
}

/// The runner python executes: loads the step's code once, then answers
/// framed calls (proposal L2 §4.3). Shipped in the binary.
pub const PYTHON_RUNNER: &str = r#"# HEXE python step runner (hexe-process-step/v1). Written by HEXE.
import json, os, sys, traceback

def _main():
    # Frames go to a private copy of stdout; fd 1 and sys.stdout point at
    # stderr, so a stray print (or a write to fd 1) lands in the log and
    # can never corrupt a frame. stdin is the same: user code reads nothing.
    out = os.fdopen(os.dup(1), "wb")
    inp = os.fdopen(os.dup(0), "rb")
    os.dup2(2, 1)
    null = os.open(os.devnull, os.O_RDONLY)
    os.dup2(null, 0)
    sys.stdout = sys.stderr
    sys.stdin = open(os.devnull, "r")
    try:
        import resource
        mem = 512 * 1024 * 1024
        resource.setrlimit(resource.RLIMIT_AS, (mem, mem))
        resource.setrlimit(resource.RLIMIT_NOFILE, (64, 64))
    except Exception:
        pass

    def send(header, data=b""):
        header["len"] = len(data)
        out.write(json.dumps(header).encode("utf-8") + b"\n")
        out.write(data)
        out.flush()

    def failure(e):
        last = traceback.format_exception_only(type(e), e)[-1].strip()
        tb = "".join(traceback.format_exception(type(e), e, e.__traceback__))
        return {"ok": False, "error": last, "traceback": tb[-16384:]}

    try:
        with open(sys.argv[1], "rb") as f:
            source = f.read()
        ns = {"__name__": "hexe_step", "__builtins__": __builtins__}
        exec(compile(source, "<step>", "exec"), ns)
        transform = ns.get("transform")
        if not callable(transform):
            raise TypeError("the code defines no transform(data, ctx)")
    except BaseException as e:
        send(failure(e))
        return
    send({"ok": True, "ready": True})

    class Ctx(object):
        __slots__ = ("registers",)

    while True:
        line = inp.readline(65537)
        if not line or not line.endswith(b"\n"):
            return
        header = json.loads(line)
        n = int(header.get("len", 0))
        body = inp.read(n) if n else b""
        if len(body) != n:
            return
        at = int(header.get("data_len", n))
        data = body[:at]
        registers = []
        for size in header.get("registers", []):
            if size is None:
                registers.append(None)
            else:
                registers.append(body[at:at + int(size)])
                at += int(size)
        ctx = Ctx()
        ctx.registers = tuple(registers)
        try:
            result = transform(data, ctx)
            if isinstance(result, str):
                result = result.encode("utf-8")
            elif isinstance(result, (bytes, bytearray, memoryview)):
                result = bytes(result)
            else:
                raise TypeError(
                    "transform returned %s, not bytes or str" % type(result).__name__
                )
        except BaseException as e:
            send(failure(e))
            continue
        send({"ok": True}, result)

_main()
"#;

/// One python step's process for the length of a run.
struct PySession {
    session: Session,
    /// Holds the runner and the code; removed with the session.
    _job: JobDir,
}

/// The process steps' state over one run: the permit, the python
/// sessions, the time each step spent, and the logs.
pub(super) struct ProcessRuntime {
    permit: Option<Arc<ProcessPermit>>,
    /// The profile allows process steps (the workbench).
    allowed: bool,
    sessions: HashMap<usize, Result<PySession, ProcessError>>,
    spent: HashMap<usize, Duration>,
    logs: HashMap<usize, Captured>,
}

impl ProcessRuntime {
    pub(super) fn new(permit: Option<Arc<ProcessPermit>>, allowed: bool) -> Self {
        Self {
            permit,
            allowed,
            sessions: HashMap::new(),
            spent: HashMap::new(),
            logs: HashMap::new(),
        }
    }

    /// The logs, by step index, once the run is over (kills the sessions).
    pub(super) fn finish(mut self) -> HashMap<usize, Captured> {
        for (index, s) in self.sessions.drain() {
            if let Ok(s) = s {
                let log = s.session.close(CLOSE_GRACE);
                if !log.bytes.is_empty() {
                    self.logs.insert(index, log);
                }
            }
        }
        std::mem::take(&mut self.logs)
    }

    /// Runs step `index` (`op`) over `data`: the output and a row note.
    pub(super) fn call(
        &mut self,
        index: usize,
        op: &ProcessOp,
        data: &[u8],
        registers: &[Option<Arc<[u8]>>],
        cx: &OpCx<'_>,
    ) -> Result<(Vec<u8>, Option<&'static str>), OpError> {
        let fail = |e: ProcessError| OpError::Process(e);
        if !self.allowed {
            return Err(OpError::Refused(
                "a process step is not allowed in this context".into(),
            ));
        }
        let Some(permit) = self.permit.clone() else {
            return Err(fail(ProcessError::NotPermitted));
        };
        if !permit.enabled {
            return Err(fail(ProcessError::Off));
        }
        // A python step's time is for the step in all (one process serves
        // every branch); a shell command's is per run of the command.
        let whole_step = matches!(op.kind, ProcessKind::Python { .. });
        let spent = if whole_step {
            self.spent.get(&index).copied().unwrap_or_default()
        } else {
            Duration::ZERO
        };
        let left = op.timeout.saturating_sub(spent);
        if left.is_zero() {
            return Err(fail(ProcessError::Host(
                HostError::TimedOut(op.timeout).to_string(),
            )));
        }
        let watch = Watch {
            timeout: left,
            deadline: cx.deadline,
            cancel: cx.cancel,
        };
        let cap = cx.limit.min(MAX_PROCESS_OUTPUT);
        let started = Instant::now();
        let result = match &op.kind {
            ProcessKind::Shell { command } => {
                self.shell(index, &permit, op, command, data, cap, &watch)
            }
            ProcessKind::Python { source } => {
                self.python(index, &permit, op, source, data, registers, cap, &watch)
            }
        };
        if whole_step {
            *self.spent.entry(index).or_default() += started.elapsed();
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn shell(
        &mut self,
        index: usize,
        permit: &ProcessPermit,
        op: &ProcessOp,
        command: &str,
        data: &[u8],
        cap: usize,
        watch: &Watch<'_>,
    ) -> Result<(Vec<u8>, Option<&'static str>), OpError> {
        let hash = shell_hash(command, op.network);
        if !permit.approved.contains(&hash) {
            return Err(OpError::Process(ProcessError::NotApproved {
                what: "command",
                hash,
            }));
        }
        let job = JobDir::new().map_err(|e| host(HostError::JobDir(e.to_string())))?;
        let (program, args): (&str, Vec<OsString>) = if cfg!(windows) {
            ("cmd", vec!["/C".into(), command.into()])
        } else {
            ("sh", vec!["-c".into(), command.into()])
        };
        let launch = Launch {
            program: program.into(),
            args,
            job: job.path().to_owned(),
            network: op.network,
            read_only_fs: false,
        };
        let out = process_host::run_once(&launch, data.to_vec(), cap, MAX_PROCESS_LOG, watch)
            .map_err(map_host)?;
        if !out.stderr.bytes.is_empty() {
            self.logs.insert(index, out.stderr.clone());
        }
        if !out.exit.success() {
            let first = out
                .stderr
                .bytes
                .split(|b| *b == b'\n')
                .next()
                .unwrap_or_default();
            return Err(OpError::Process(ProcessError::Failed {
                exit: out.exit.to_string(),
                detail: escape(first),
            }));
        }
        Ok((out.stdout, (!out.isolated).then_some(NOT_ISOLATED)))
    }

    /// Starts step `index`'s python session: interpreter, approval of the
    /// exact code, runner and code in a job folder, the ready frame.
    fn start_python(
        permit: &ProcessPermit,
        op: &ProcessOp,
        source: &PythonSource,
        watch: &Watch<'_>,
    ) -> Result<PySession, ProcessError> {
        let python = permit
            .python
            .as_ref()
            .map_err(|why| ProcessError::Interpreter(why.clone()))?;
        let code = match source {
            PythonSource::Inline(code) => code.as_bytes().to_vec(),
            PythonSource::Script(name) => read_script(permit.scripts_dir.as_deref(), name)?,
        };
        let hash = python_hash(&code, op.network);
        if !permit.approved.contains(&hash) {
            return Err(ProcessError::NotApproved { what: "code", hash });
        }
        let job = JobDir::new().map_err(|e| ProcessError::Host(e.to_string()))?;
        let runner = job
            .write("hexe_runner.py", PYTHON_RUNNER.as_bytes())
            .map_err(|e| ProcessError::Host(e.to_string()))?;
        // The very bytes that were hashed are what runs.
        let step = job
            .write("step_code.py", &code)
            .map_err(|e| ProcessError::Host(e.to_string()))?;
        let mut args = python.prefix.clone();
        args.extend(["-I".into(), "-B".into()]);
        args.push(runner.into_os_string());
        args.push(step.into_os_string());
        let launch = Launch {
            program: python.program.as_os_str().to_owned(),
            args,
            job: job.path().to_owned(),
            network: op.network,
            read_only_fs: true,
        };
        let mut session = Session::start(&launch, MAX_PROCESS_LOG)
            .map_err(|e| ProcessError::Host(e.to_string()))?;
        let ready = session
            .receive(0, watch)
            .map_err(|e| ProcessError::Host(e.to_string()))?;
        if ready.header.get("ok") != Some(&Value::Bool(true)) {
            return Err(python_failure(&ready.header));
        }
        Ok(PySession { session, _job: job })
    }

    #[allow(clippy::too_many_arguments)]
    fn python(
        &mut self,
        index: usize,
        permit: &ProcessPermit,
        op: &ProcessOp,
        source: &PythonSource,
        data: &[u8],
        registers: &[Option<Arc<[u8]>>],
        cap: usize,
        watch: &Watch<'_>,
    ) -> Result<(Vec<u8>, Option<&'static str>), OpError> {
        let entry = self
            .sessions
            .entry(index)
            .or_insert_with(|| Self::start_python(permit, op, source, watch));
        let s = match entry {
            Ok(s) => s,
            Err(e) => return Err(OpError::Process(e.clone())),
        };
        let mut header = Map::new();
        header.insert("v".into(), Value::from(1));
        // The registers follow the data as raw bytes (a register may be
        // 64 KiB: too large for the header); the header holds their sizes.
        let mut body = data.to_vec();
        let mut sizes = Vec::with_capacity(registers.len());
        for r in registers {
            match r {
                Some(b) => {
                    sizes.push(Value::from(b.len()));
                    body.extend_from_slice(b);
                }
                None => sizes.push(Value::Null),
            }
        }
        header.insert("data_len".into(), Value::from(data.len()));
        header.insert("registers".into(), Value::Array(sizes));
        let reply = s
            .session
            .call(header, &body, cap, watch)
            .map_err(map_host)?;
        if reply.header.get("ok") != Some(&Value::Bool(true)) {
            return Err(OpError::Process(python_failure(&reply.header)));
        }
        let note = (!s.session.isolated()).then_some(NOT_ISOLATED);
        Ok((reply.data, note))
    }
}

/// One process step of a recipe, as a confirmation dialog or a refusal
/// names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessStepInfo {
    /// 1-based position.
    pub position: usize,
    /// `shell` or `python`.
    pub op: &'static str,
    /// Whether the step is on.
    pub enabled: bool,
    /// The step's arguments as built; `None` when they do not build.
    pub built: Option<ProcessOp>,
    /// The approval hash, when it can be known without reading a file
    /// (a `shell` command, inline `code`).
    pub hash: Option<String>,
}

impl super::Recipe {
    /// The recipe's process steps, on and off.
    pub fn process_steps(&self) -> Vec<ProcessStepInfo> {
        self.operations
            .iter()
            .enumerate()
            .filter_map(|(i, op)| {
                let spec = crate::ops::resolve_builtin(&op.op)?;
                if !crate::ops::process::is_process_op(spec.id) {
                    return None;
                }
                let built = (spec.build)(&Value::Object(op.args.clone()))
                    .ok()
                    .and_then(|b| b.process().cloned());
                let hash = built.as_ref().and_then(|p| match &p.kind {
                    ProcessKind::Shell { command } => Some(shell_hash(command, p.network)),
                    ProcessKind::Python {
                        source: PythonSource::Inline(code),
                    } => Some(python_hash(code.as_bytes(), p.network)),
                    ProcessKind::Python { .. } => None,
                });
                Some(ProcessStepInfo {
                    position: i + 1,
                    op: spec.id,
                    enabled: op.enabled,
                    built,
                    hash,
                })
            })
            .collect()
    }

    /// Whether the recipe has a process step, on or off (the Apprentice
    /// never cooks, imports or hands over such a recipe).
    pub fn has_process_step(&self) -> bool {
        self.operations.iter().any(|op| {
            crate::ops::resolve_builtin(&op.op)
                .is_some_and(|s| crate::ops::process::is_process_op(s.id))
        })
    }

    /// The same recipe with every process step switched off: what a share
    /// string or an export writes, and what an import loads (PT-L3.3: a
    /// shared command arrives off and unapproved; turning it on is the
    /// first-run confirmation).
    pub fn with_process_steps_off(&self) -> super::Recipe {
        let mut r = self.clone();
        for op in &mut r.operations {
            if crate::ops::resolve_builtin(&op.op)
                .is_some_and(|s| crate::ops::process::is_process_op(s.id))
            {
                op.enabled = false;
            }
        }
        r
    }
}

/// Reads the script `name` from `dir`: a plain `.py` file name, a regular
/// file (not a symlink), at most [`MAX_SCRIPT_BYTES`].
fn read_script(dir: Option<&Path>, name: &str) -> Result<Vec<u8>, ProcessError> {
    let err = |reason: &str| ProcessError::Script {
        name: escape(name.as_bytes()),
        reason: reason.to_owned(),
    };
    if let Some(why) = crate::ops::process::script_name_problem(name) {
        return Err(err(why));
    }
    let Some(dir) = dir else {
        return Err(err("no scripts folder (no config folder)"));
    };
    let path = dir.join(name);
    match std::fs::symlink_metadata(&path) {
        Ok(m) if m.file_type().is_symlink() => return Err(err("a symlink, not a file")),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(err(&format!("not found in {}", dir.display())))
        }
        Err(e) => return Err(err(&crate::project::fsutil::io_reason(&e))),
    }
    crate::project::fsutil::read_bounded(&path, MAX_SCRIPT_BYTES).map_err(|e| match e {
        crate::project::fsutil::ReadError::TooLarge(_) => err("over 1 MiB"),
        crate::project::fsutil::ReadError::NotAFile => err("not a regular file"),
        crate::project::fsutil::ReadError::NotFound => err("not found"),
        crate::project::fsutil::ReadError::Io(e) => err(&crate::project::fsutil::io_reason(&e)),
    })
}

/// A python failure frame as an error: the last traceback line.
fn python_failure(header: &Map<String, Value>) -> ProcessError {
    let line = header
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("the runner failed");
    ProcessError::Failed {
        exit: "exception".into(),
        detail: escape(line.as_bytes()),
    }
}

/// A detail line from a program, made safe to show.
fn escape(bytes: &[u8]) -> String {
    crate::transmuter::selection::escape_display(bytes, DETAIL_CHARS)
}

fn host(e: HostError) -> OpError {
    OpError::Process(ProcessError::Host(e.to_string()))
}

/// The run's own stops stay the run's (cancelled, timed out); the rest is
/// the step's failure.
fn map_host(e: HostError) -> OpError {
    match e {
        HostError::Cancelled => OpError::Cancelled,
        HostError::Deadline => OpError::TimedOut,
        other => host(other),
    }
}

#[cfg(all(test, unix))]
#[path = "process_tests.rs"]
mod tests;
