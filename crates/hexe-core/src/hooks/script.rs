//! Script-backed hooks (P0.5): a `[[hook]]` that names a Rhai script
//! instead of a built-in action.
//!
//! ```toml
//! [[hook]]
//! id = "debug-page"
//! on = "post-receive"
//! script = "flag-debug.rhai"      # read from scripts/ next to this file
//! ```
//!
//! The script defines `fn post_receive(ex)` and returns zero or more
//! findings; each becomes a hook flag through the same path as a `match`
//! hook's (same report, row id, activity log). Scripts run on the plugin
//! bridge's sandboxed engine ([`crate::plugin::rhai_bridge`]): no file,
//! network, process, environment or module access, `print` silenced, an
//! operation, time and size [`Budget`] per call, panics contained.
//!
//! **Where scripts come from:** only a `scripts/` folder beside the
//! `hooks.toml` that names them ([`ScriptDir`]): a relative `.rhai` name,
//! no absolute path, no `..`, no symlink out of the folder (nor a
//! symlinked folder), a regular file of at most [`MAX_SCRIPT`] bytes.
//! A script is compiled once when its file loads; a missing, unreadable or
//! broken script is a load error of its hook, so (as for any bad hook) the
//! whole file loads none of its hooks.
//!
//! **Off the insert task:** the history store's observer only decides
//! whether a script hook applies and hands a copy of the exchange (at most
//! [`VIEW_LIMIT`] bytes per side) to one worker thread through a bounded
//! queue ([`QUEUE_JOBS`] exchanges and [`QUEUE_BYTES`] bytes at most); a
//! full queue drops the exchange and counts it. A slow script never
//! delays an insert or the UI.
//!
//! **Scope guard** (as the Apprentice's cage reads it, strictly): a script
//! hook sees an exchange only when its host is in the project scope, or
//! when the hook names that host with a `host` filter. An empty scope puts
//! nothing in scope.
//!
//! **Faults:** a script that errors, overruns its budget or panics is
//! reported (hook id, row, reason) and skipped for that exchange; after
//! [`MAX_FAULTS`] faults it is stopped for the session (a Reload compiles
//! it again with a clean slate).

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};
use std::time::Duration;

use rhai::{Array, CallFnOptions, Dynamic, Map, Scope, AST};

use crate::findings::Side;
use crate::history::{HistoryId, ToolSource};
use crate::http::HttpMessage;
use crate::net::Target;
use crate::plugin::rhai_bridge::{self, Budget, BudgetClock};

use super::{Hook, HookAction, HookFlag, HookReport, HookSink, MAX_TITLE};

/// The script API's version (`ex.api`). Bumped only when a key or helper
/// changes meaning or goes away; additions keep it.
pub const SCRIPT_API_VERSION: i64 = 1;
/// The folder scripts are read from, beside the `hooks.toml` naming them.
pub const SCRIPTS_DIR: &str = "scripts";
/// Largest script file, in bytes.
pub const MAX_SCRIPT: usize = 64 * 1024;
/// Longest script name, in bytes.
pub const MAX_NAME: usize = 128;
/// How much of each message a script sees (`raw`, `body`); `len` is the
/// whole length and `truncated` says when it was cut.
pub const VIEW_LIMIT: usize = 256 * 1024;
/// Most findings kept from one call (the rest are counted and reported).
pub const MAX_FINDINGS: usize = 32;
/// Faults after which a script hook is stopped for the session.
pub const MAX_FAULTS: u32 = 3;
/// Most exchanges waiting for the worker.
pub const QUEUE_JOBS: usize = 64;
/// Most exchange bytes waiting for the worker.
pub const QUEUE_BYTES: usize = 16 * 1024 * 1024;
/// Most bytes of variable values one call sees (names and values).
pub const MAX_VAR_BYTES: usize = 256 * 1024;
/// The entry function a post-receive script defines.
pub const POST_RECEIVE_FN: &str = "post_receive";

/// The budget one script call runs under: the plugin bridge's operation
/// and time limits, with room for two [`VIEW_LIMIT`] messages. The time is
/// the worker thread's processor time ([`run`]).
pub fn script_budget() -> Budget {
    Budget {
        max_operations: 500_000,
        max_time: Duration::from_millis(250),
        max_string_size: 2 * 1024 * 1024,
        max_array_size: 2 * VIEW_LIMIT + 16 * 1024,
        max_map_size: 10_000,
    }
}

// ---- where scripts come from ------------------------------------------------

/// Reads the script a hook names.
pub trait ScriptSource {
    /// The text of script `name`; `Ok(None)` when only the name is checked
    /// (a toggle re-validating its file compiles nothing).
    fn read(&self, name: &str) -> Result<Option<String>, String>;
}

/// No scripts: a hook that names one is refused (a hooks file read from
/// text alone has no `scripts/` folder).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoScripts;

impl ScriptSource for NoScripts {
    fn read(&self, _name: &str) -> Result<Option<String>, String> {
        Err("scripts load only from a hooks.toml file (its `scripts/` folder)".to_owned())
    }
}

/// The name is checked, nothing is read or compiled.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct NamesOnly;

impl ScriptSource for NamesOnly {
    fn read(&self, name: &str) -> Result<Option<String>, String> {
        check_name(name).map(|()| None)
    }
}

/// The `scripts/` folder beside a hooks file.
#[derive(Debug, Clone)]
pub struct ScriptDir {
    dir: PathBuf,
}

impl ScriptDir {
    /// The `scripts/` folder beside `hooks_file`.
    pub fn beside(hooks_file: &Path) -> Self {
        let parent = hooks_file.parent().unwrap_or_else(|| Path::new("."));
        Self {
            dir: parent.join(SCRIPTS_DIR),
        }
    }

    /// The folder itself.
    pub fn path(&self) -> &Path {
        &self.dir
    }
}

/// A script name: a relative path of plain components ending in `.rhai`,
/// at most [`MAX_NAME`] bytes, with no `..`, root, drive or backslash.
pub fn check_name(name: &str) -> Result<(), String> {
    let shown: String = name.chars().take(60).collect();
    if name.is_empty() || name.len() > MAX_NAME {
        return Err(format!("`script` must be 1 to {MAX_NAME} bytes"));
    }
    if name.contains(['\\', '\0']) || name.chars().any(char::is_control) {
        return Err(format!(
            "`script` `{shown}` holds a backslash or a control character"
        ));
    }
    let path = Path::new(name);
    if path.is_absolute() || name.starts_with('/') {
        return Err(format!(
            "`script` `{shown}` is an absolute path; name a file in {SCRIPTS_DIR}/"
        ));
    }
    if !path.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!(
            "`script` `{shown}` leaves {SCRIPTS_DIR}/ (`..` or `.` in the path)"
        ));
    }
    if path.extension().and_then(|e| e.to_str()) != Some("rhai") {
        return Err(format!("`script` `{shown}` is not a `.rhai` file"));
    }
    Ok(())
}

impl ScriptSource for ScriptDir {
    fn read(&self, name: &str) -> Result<Option<String>, String> {
        check_name(name)?;
        let shown = format!("{SCRIPTS_DIR}/{name}");
        let dir_meta = match std::fs::symlink_metadata(&self.dir) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!(
                    "{shown}: there is no {SCRIPTS_DIR}/ folder next to hooks.toml"
                ))
            }
            Err(e) => return Err(format!("{shown}: {e}")),
        };
        if dir_meta.file_type().is_symlink() {
            return Err(format!("{shown}: the {SCRIPTS_DIR}/ folder is a symlink"));
        }
        if !dir_meta.is_dir() {
            return Err(format!("{shown}: {SCRIPTS_DIR} is not a folder"));
        }
        let root = std::fs::canonicalize(&self.dir).map_err(|e| format!("{shown}: {e}"))?;
        let path = match std::fs::canonicalize(self.dir.join(name)) {
            Ok(p) => p,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!("{shown} not found"))
            }
            Err(e) => return Err(format!("{shown}: {e}")),
        };
        if !path.starts_with(&root) {
            return Err(format!(
                "{shown} leads out of the {SCRIPTS_DIR}/ folder (a symlink)"
            ));
        }
        let meta = std::fs::metadata(&path).map_err(|e| format!("{shown}: {e}"))?;
        if !meta.is_file() {
            return Err(format!("{shown} is not a regular file"));
        }
        let too_large = || format!("{shown} is larger than {} KiB", MAX_SCRIPT / 1024);
        if meta.len() > MAX_SCRIPT as u64 {
            return Err(too_large());
        }
        let file = std::fs::File::open(&path).map_err(|e| format!("{shown}: {e}"))?;
        let mut bytes = Vec::new();
        file.take(MAX_SCRIPT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("{shown}: {e}"))?;
        if bytes.len() > MAX_SCRIPT {
            return Err(too_large());
        }
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| format!("{shown} is not UTF-8 text"))
    }
}

// ---- one compiled script ----------------------------------------------------

/// A hook's compiled script and its fault state for the session (shared by
/// every copy of the hook set, so a toggle keeps it; a reload starts anew).
pub struct HookScript {
    name: String,
    /// `None` when only the name was checked ([`NamesOnly`]).
    ast: Option<AST>,
    faults: AtomicU32,
    stopped: AtomicBool,
    /// Set once a "first 32 kept" cut was reported, so a script that always
    /// returns too many findings reports it once per session, not per call.
    capped_reported: AtomicBool,
    last: Mutex<Option<String>>,
}

impl std::fmt::Debug for HookScript {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HookScript")
            .field("name", &self.name)
            .field("faults", &self.faults())
            .field("stopped", &self.stopped())
            .finish_non_exhaustive()
    }
}

impl HookScript {
    /// The name as written (`flag-debug.rhai`).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Faults so far this session.
    pub fn faults(&self) -> u32 {
        self.faults.load(Ordering::Relaxed)
    }

    /// True once it faulted [`MAX_FAULTS`] times: it no longer runs.
    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
    }

    /// Why it last faulted.
    pub fn last_fault(&self) -> Option<String> {
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// True the first time it is called this session: whether a cut of the
    /// findings should be reported (once per hook; a Reload starts anew).
    pub fn first_cap(&self) -> bool {
        !self.capped_reported.swap(true, Ordering::Relaxed)
    }

    /// Records a fault; true when it stops the script.
    pub fn record_fault(&self, reason: &str) -> bool {
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(reason.to_owned());
        let n = self
            .faults
            .fetch_add(1, Ordering::Relaxed)
            .saturating_add(1);
        if n >= MAX_FAULTS {
            self.stopped.store(true, Ordering::Relaxed);
        }
        n >= MAX_FAULTS
    }

    /// Reads and compiles script `name` from `source`. A compile error
    /// names the script and its line; a script without
    /// `fn post_receive(ex)` is refused.
    pub(super) fn load(name: &str, source: &dyn ScriptSource) -> Result<Arc<Self>, String> {
        let text = source.read(name)?;
        let ast = match text {
            None => None,
            Some(text) => {
                let engine = rhai_bridge::sandboxed_engine(script_budget());
                let ast = engine
                    .compile(&text)
                    .map_err(|e| format!("`script` {SCRIPTS_DIR}/{name} does not compile: {e}"))?;
                let has_entry = ast
                    .iter_functions()
                    .any(|f| f.name == POST_RECEIVE_FN && f.params.len() == 1);
                if !has_entry {
                    return Err(format!(
                        "`script` {SCRIPTS_DIR}/{name} defines no `fn {POST_RECEIVE_FN}(ex)`"
                    ));
                }
                Some(ast)
            }
        };
        Ok(Arc::new(Self {
            name: name.to_owned(),
            ast,
            faults: AtomicU32::new(0),
            stopped: AtomicBool::new(false),
            capped_reported: AtomicBool::new(false),
            last: Mutex::new(None),
        }))
    }
}

// ---- the exchange a script sees ---------------------------------------------

/// One recorded exchange, cut to what a script sees.
#[derive(Debug, Clone)]
pub struct ScriptExchange {
    /// The history row.
    pub row: HistoryId,
    /// Who sent it.
    pub tool: ToolSource,
    /// Where it went.
    pub target: Target,
    /// The first [`VIEW_LIMIT`] bytes of the request.
    pub request: Vec<u8>,
    /// The request's whole length.
    pub request_len: usize,
    /// The first [`VIEW_LIMIT`] bytes of the response, if any.
    pub response: Option<Vec<u8>>,
    /// The response's whole length.
    pub response_len: usize,
}

impl ScriptExchange {
    /// A capped copy of an exchange as it is recorded.
    pub fn capture(
        row: HistoryId,
        tool: &ToolSource,
        target: &Target,
        request: &[u8],
        response: Option<&[u8]>,
    ) -> Self {
        let cut = |b: &[u8]| b.get(..VIEW_LIMIT).unwrap_or(b).to_vec();
        Self {
            row,
            tool: tool.clone(),
            target: target.clone(),
            request: cut(request),
            request_len: request.len(),
            response: response.map(cut),
            response_len: response.map_or(0, <[u8]>::len),
        }
    }

    /// Bytes it holds (what the queue counts).
    fn weight(&self) -> usize {
        self.request
            .len()
            .saturating_add(self.response.as_ref().map_or(0, Vec::len))
    }

    /// The length of `side`'s whole message.
    fn len_of(&self, side: Side) -> usize {
        match side {
            Side::Request => self.request_len,
            Side::Response => self.response_len,
        }
    }
}

/// A message as a script sees it: the plugin bridge's map (`method`,
/// `path`, `status`, `headers`, `body`) plus `target` (a request's
/// request-target as written), `raw` (a blob), `len` and `truncated`.
fn message(bytes: &[u8], len: usize, request: bool) -> Map {
    let msg = if request {
        HttpMessage::request(bytes.to_vec())
    } else {
        HttpMessage::response(bytes.to_vec())
    };
    let mut map = rhai_bridge::message_map(&msg, script_budget());
    // The request-target as written (`/admin?x=1`; `path` is without the
    // query).
    if let Some(t) = msg.request_line().and_then(|l| l.target) {
        map.insert(
            "target".into(),
            String::from_utf8_lossy(msg.span_bytes(t))
                .into_owned()
                .into(),
        );
    }
    map.insert("raw".into(), Dynamic::from_blob(bytes.to_vec()));
    map.insert("len".into(), rhai_bridge::as_int(len).into());
    map.insert("truncated".into(), (len > bytes.len()).into());
    map
}

/// The `ex` map, without `vars`.
fn exchange_map(ex: &ScriptExchange) -> Map {
    let mut map = Map::new();
    map.insert("api".into(), SCRIPT_API_VERSION.into());
    map.insert("row".into(), ex.row.0.into());
    map.insert("tool".into(), ex.tool.as_db().into());
    map.insert("scheme".into(), ex.target.scheme.as_str().into());
    map.insert("host".into(), ex.target.host.clone().into());
    map.insert("port".into(), i64::from(ex.target.port).into());
    let request = message(&ex.request, ex.request_len, true);
    let path = rhai_bridge::get_string(&request, "target").unwrap_or_else(|| "/".to_owned());
    let url = if path.starts_with('/') {
        format!("{}{path}", ex.target)
    } else {
        path
    };
    map.insert("url".into(), url.into());
    map.insert("request".into(), Dynamic::from(request));
    let response = match &ex.response {
        Some(r) => Dynamic::from(message(r, ex.response_len, false)),
        None => Dynamic::UNIT,
    };
    map.insert("response".into(), response);
    map
}

/// The user's variables for `target` a `host`-filtered hook sees: the
/// value each name resolves to (the narrowest scope), never an
/// engine-reserved name, at most [`MAX_VAR_BYTES`] in all.
fn vars_map(vars: &crate::vars::SharedVars, target: &Target) -> Map {
    let mut chosen: BTreeMap<String, String> = BTreeMap::new();
    for e in vars.get().entries(Some(target)) {
        if e.shadowed
            || crate::send::is_seeded(&e.name)
            || crate::vars::check_name(&e.name).is_err()
        {
            continue;
        }
        chosen.insert(e.name, e.value);
    }
    let mut used = 0usize;
    let mut map = Map::new();
    for (name, value) in chosen {
        used = used.saturating_add(name.len()).saturating_add(value.len());
        if used > MAX_VAR_BYTES {
            break;
        }
        map.insert(name.into(), value.into());
    }
    map
}

// ---- running one ------------------------------------------------------------

/// What one call produced.
#[derive(Debug, Default)]
pub struct ScriptOutcome {
    /// The flags kept (at most [`MAX_FINDINGS`]).
    pub flags: Vec<HookFlag>,
    /// How many findings the script returned.
    pub returned: usize,
}

/// Runs `hook`'s script over `ex` (with `vars`, a `host`-filtered hook's
/// variables): its findings as flags, or why it faulted.
pub fn run(
    hook: &Hook,
    ex: &ScriptExchange,
    vars: Option<&crate::vars::SharedVars>,
) -> Result<ScriptOutcome, String> {
    let HookAction::Script { script } = &hook.action else {
        return Ok(ScriptOutcome::default());
    };
    let Some(ast) = script.ast.as_ref() else {
        return Ok(ScriptOutcome::default());
    };
    let mut map = exchange_map(ex);
    let vars = match (vars, &hook.host) {
        (Some(v), Some(_)) => vars_map(v, &ex.target),
        _ => Map::new(),
    };
    map.insert("vars".into(), Dynamic::from(vars));
    let value = crate::contain::contained(|| {
        // Processor time, not wall time (QA-2625): nothing waits for this
        // worker, and three faults stop a script for the session, so a busy
        // machine must not cost a good script its findings.
        let engine = rhai_bridge::sandboxed_engine_on(script_budget(), BudgetClock::ThreadCpu);
        let mut scope = Scope::new();
        engine.call_fn_with_options::<Dynamic>(
            CallFnOptions::new().eval_ast(false),
            &mut scope,
            ast,
            POST_RECEIVE_FN,
            (Dynamic::from(map),),
        )
    })
    .map_err(|p| format!("panicked: {p}"))?
    .map_err(|e| short(&rhai_bridge::short_err(&e)))?;
    parse_findings(&hook.id, value, ex)
}

/// A reason cut to 160 characters, control characters dropped.
fn short(reason: &str) -> String {
    reason
        .chars()
        .filter(|c| !c.is_control())
        .take(160)
        .collect()
}

/// The findings a script returned: `()`, one finding map, or an array of
/// them. A finding without a title is a fault; a span that does not fit
/// its message is dropped (the finding kept).
fn parse_findings(
    hook: &str,
    value: Dynamic,
    ex: &ScriptExchange,
) -> Result<ScriptOutcome, String> {
    let items: Array = if value.is_unit() {
        Vec::new()
    } else if value.is_map() {
        vec![value]
    } else if value.is_array() {
        value.cast::<Array>()
    } else {
        return Err(format!(
            "{POST_RECEIVE_FN} returned a {}; return findings (an array), one finding or ()",
            value.type_name()
        ));
    };
    let returned = items.len();
    let mut flags = Vec::new();
    for item in items.into_iter().take(MAX_FINDINGS) {
        let Some(map) = item.try_cast::<Map>() else {
            return Err("a finding is not a map; use finding(title, severity)".to_owned());
        };
        let title: String = rhai_bridge::get_string(&map, "title")
            .unwrap_or_default()
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(MAX_TITLE)
            .collect();
        let title = title.trim().to_owned();
        if title.is_empty() {
            return Err("a finding has no title".to_owned());
        }
        let severity = rhai_bridge::get_string(&map, "severity")
            .map(|s| rhai_bridge::parse_severity(&s))
            .unwrap_or(crate::findings::Severity::Info);
        let side = match rhai_bridge::get_string(&map, "side").as_deref() {
            Some("request") => Side::Request,
            Some("response") => Side::Response,
            Some(other) => {
                return Err(format!(
                    "a finding's side is `{}`; use \"request\" or \"response\"",
                    short(other)
                ))
            }
            None if ex.response.is_some() => Side::Response,
            None => Side::Request,
        };
        let span = match (
            rhai_bridge::get_int(&map, "start").and_then(|s| usize::try_from(s).ok()),
            rhai_bridge::get_int(&map, "end").and_then(|e| usize::try_from(e).ok()),
        ) {
            (Some(s), Some(e)) if s <= e && e <= ex.len_of(side) => s..e,
            _ => 0..0,
        };
        flags.push(HookFlag {
            hook: hook.to_owned(),
            title,
            severity,
            side,
            span,
        });
    }
    Ok(ScriptOutcome { flags, returned })
}

// ---- the worker -------------------------------------------------------------

/// One exchange for the worker: the script hooks that apply to it.
struct ScriptJob {
    ex: ScriptExchange,
    hooks: Vec<Hook>,
    vars: Option<crate::vars::SharedVars>,
}

/// The queue to the one script worker thread, started on the first job.
#[derive(Default)]
pub(super) struct ScriptRuntime {
    queue: OnceLock<Option<SyncSender<ScriptJob>>>,
    queued_bytes: Arc<AtomicUsize>,
    dropped: AtomicU64,
}

impl std::fmt::Debug for ScriptRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptRuntime")
            .field("dropped", &self.dropped())
            .finish_non_exhaustive()
    }
}

/// Where the worker reports: the hooks' sink slot.
type SinkSlot = Arc<RwLock<Option<HookSink>>>;

fn report_to(sink: &SinkSlot, report: HookReport) {
    let sink = sink.read().unwrap_or_else(PoisonError::into_inner).clone();
    if let Some(sink) = sink {
        sink(report);
    }
}

impl ScriptRuntime {
    /// Exchanges dropped because the queue was full, so far.
    pub(super) fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Hands `hooks` over `ex` to the worker; never waits. A full queue
    /// (or a worker that could not start) drops the exchange, counts it
    /// and reports the running total now and then.
    pub(super) fn enqueue(
        &self,
        sink: &SinkSlot,
        ex: ScriptExchange,
        hooks: Vec<Hook>,
        vars: Option<crate::vars::SharedVars>,
    ) {
        let weight = ex.weight();
        let queue = self.queue.get_or_init(|| self.start(sink));
        // Reserve the bytes first (a compare-exchange loop: `fetch_update`
        // is deprecated on new toolchains, `try_update` is past the MSRV).
        let mut cur = self.queued_bytes.load(Ordering::Acquire);
        let room = loop {
            let next = cur.saturating_add(weight);
            if next > QUEUE_BYTES {
                break false;
            }
            match self.queued_bytes.compare_exchange_weak(
                cur,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break true,
                Err(now) => cur = now,
            }
        };
        let sent = room
            && match queue {
                Some(tx) => match tx.try_send(ScriptJob { ex, hooks, vars }) {
                    Ok(()) => true,
                    Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
                },
                None => false,
            };
        if sent {
            return;
        }
        if room {
            self.queued_bytes.fetch_sub(weight, Ordering::AcqRel);
        }
        let total = self
            .dropped
            .fetch_add(1, Ordering::Relaxed)
            .saturating_add(1);
        tracing::debug!(total, "hook script queue full: exchange not scripted");
        if total == 1 || total.is_multiple_of(100) {
            report_to(sink, HookReport::ScriptsDropped { total });
        }
    }

    /// Starts the worker thread (`None` if the system refused one).
    fn start(&self, sink: &SinkSlot) -> Option<SyncSender<ScriptJob>> {
        let (tx, rx) = sync_channel::<ScriptJob>(QUEUE_JOBS);
        let sink = Arc::clone(sink);
        let bytes = Arc::clone(&self.queued_bytes);
        match std::thread::Builder::new()
            .name("hexe-hook-scripts".to_owned())
            .spawn(move || work(&rx, &sink, &bytes))
        {
            Ok(_) => Some(tx),
            Err(e) => {
                tracing::warn!(error = %e, "hook script worker did not start");
                None
            }
        }
    }
}

/// The worker: runs each job's hooks in order until every sender is gone.
fn work(rx: &Receiver<ScriptJob>, sink: &SinkSlot, bytes: &AtomicUsize) {
    while let Ok(job) = rx.recv() {
        bytes.fetch_sub(job.ex.weight(), Ordering::AcqRel);
        run_job(&job, sink);
    }
}

fn run_job(job: &ScriptJob, sink: &SinkSlot) {
    for hook in &job.hooks {
        let HookAction::Script { script } = &hook.action else {
            continue;
        };
        if script.stopped() {
            continue;
        }
        match run(hook, &job.ex, job.vars.as_ref()) {
            Ok(out) => {
                let kept = out.flags.len();
                for flag in out.flags {
                    report_to(
                        sink,
                        HookReport::Flagged {
                            row: job.ex.row,
                            flag,
                        },
                    );
                }
                if out.returned > kept && script.first_cap() {
                    report_to(
                        sink,
                        HookReport::ScriptCapped {
                            hook: hook.id.clone(),
                            row: job.ex.row,
                            returned: out.returned,
                            kept,
                        },
                    );
                }
            }
            Err(reason) => {
                let stopped = script.record_fault(&reason);
                tracing::warn!(hook = %hook.id, %reason, stopped, "hook script fault");
                report_to(
                    sink,
                    HookReport::ScriptFault {
                        hook: hook.id.clone(),
                        row: job.ex.row,
                        reason,
                        stopped,
                    },
                );
            }
        }
    }
}
