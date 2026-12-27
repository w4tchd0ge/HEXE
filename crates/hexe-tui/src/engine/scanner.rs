//! Quick-scan wiring (M6): fire one [`Check`] at one insertion point through
//! the shared [`ScanRunner`], off the UI thread, with the project scope
//! **always** attached, streaming progress back as [`EngineNotice::Scan`].
//!
//! The runner is the M5 one-execution-path engine; this module is only the
//! bridge. The hard rule (QA caveat, roadmap M6): a `ScanRunner` built without
//! `with_scope` does **not** gate probe sends, so the producer here always
//! attaches [`Inner::scope`]. An out-of-scope target is refused by the runner
//! before anything is sent (`Rejected`), mirroring rule 9 (an explicit scan
//! fires traffic, but only after the scope check).
//!
//! There is no mid-run progress channel on the runner (unlike Ritual), so a
//! scan reports `Started` before it runs, an optional `Issue` when a check
//! fires, then exactly one `Ended` carrying the verdict and the request count.
//! Delivery waits for room in the UI channel (user-requested, never dropped).
//!
//! **Scan tasks (Q5).** Every scan is a [`ScanTask`] in the project's
//! [`TaskBook`]: it keeps what it ran (`hexe_core::scanner::task`), so Rerun
//! and Rerun with changes… start the same path again with a copy of the spec
//! (per-run overrides apply to a **clone** of the check; the check file is
//! never touched). The book is persisted to `<project>/scanner/tasks.jsonl`
//! (0600, atomic, off the UI thread, coalesced) and reloaded at start; a task
//! that was running when HEXE closed reloads as `interrupted`.
//!
//! **Issue book (SC1 review R3).** Every issue a scan raises is recorded in
//! the project's [`IssueBook`] (one entry per flaw, with an occurrence
//! count), persisted beside the tasks as `<project>/scanner/issues.jsonl`
//! by the same writer (0600, atomic rewrite, off the UI thread, coalesced)
//! and reloaded with them.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::Duration;

use hexe_core::actions::replay::CancellationToken;
use hexe_core::findings::Severity;
use hexe_core::http::HttpMessage;
use hexe_core::insertion::InsertionPoint;
use hexe_core::net::Target;
use hexe_core::scanner::task::{self, unix_ms, ScanTask, TaskBook, TaskState};
use hexe_core::scanner::{
    Check, InsertionTarget, IssueBook, IssueKeyBase, RunOverrides, ScanError, ScanId, ScanRunner,
    ScanSpec, Verdict,
};
use hexe_core::send::SendEngine;

use super::notice::{
    truncate, ScanEvidenceLoc, ScanFormOptions, ScanIssueView, ScanOastRow, ScanOastView,
    ScanUpdate, ScanVerdictView,
};
use super::{EngineHandle, EngineNotice, Inner, RequestId};

/// The task file under the project directory.
pub const TASKS_FILE: &str = "scanner/tasks.jsonl";
/// The issue book's file, beside [`TASKS_FILE`].
const ISSUES_FILE_NAME: &str = "issues.jsonl";
/// Most saved recipes the rerun form lists.
const MAX_FORM_RECIPES: usize = 200;

/// What a quick scan needs: one check placed at one point on one request,
/// fired at `target` — a [`ScanSpec`], plus the task it reruns, if any.
#[derive(Debug, Clone)]
pub struct ScanRequest {
    /// What to run (the base request is copied into the task).
    pub spec: ScanSpec,
    /// The task this run repeats (Rerun / Rerun with changes…).
    pub parent: Option<ScanId>,
    /// SCOPE-MAN: the target the operator accepted out of scope (`Send
    /// once`, or manual enforcement off). The runner stays scope-attached;
    /// for this run only its scope is widened by exactly this target, and
    /// only when it is the run's target.
    pub accepted: Option<Target>,
}

impl ScanRequest {
    /// A first run of `check` at `point` on `template`, sent to `target`.
    pub fn new(target: Target, template: HttpMessage, point: InsertionPoint, check: Check) -> Self {
        Self {
            spec: ScanSpec::new(target, template, point, check),
            parent: None,
            accepted: None,
        }
    }

    /// The history row the request came from (display and pivot only).
    #[must_use]
    pub fn with_base_row(mut self, row: Option<i64>) -> Self {
        self.spec.base_row = row;
        self
    }

    /// A rerun of task `parent` running `spec` (as it was, or edited).
    pub fn rerun(spec: ScanSpec, parent: ScanId) -> Self {
        Self {
            spec,
            parent: Some(parent),
            accepted: None,
        }
    }

    /// The run's target accepted out of scope by the operator (SCOPE-MAN,
    /// see [`Self::accepted`]).
    #[must_use]
    pub fn accepting(mut self, target: Option<Target>) -> Self {
        self.accepted = target;
        self
    }

    /// The per-run options (builder; tests and the form).
    #[must_use]
    #[allow(dead_code)] // tests (the form builds its spec directly)
    pub fn with_overrides(mut self, overrides: RunOverrides) -> Self {
        self.spec.overrides = overrides;
        self
    }
}

/// The running quick scans, by id, so a scan can be cancelled.
#[derive(Default)]
pub(super) struct Scans {
    tokens: StdMutex<HashMap<RequestId, CancellationToken>>,
    /// Set at shutdown: a scan stopped by it ends `interrupted`, not
    /// `cancelled`.
    closing: AtomicBool,
    /// Cancelled at shutdown: every late listener stops at once.
    shutdown: CancellationToken,
    /// The late listeners (SC3), oldest first, at most [`MAX_LISTENERS`].
    listeners: StdMutex<VecDeque<(ScanId, CancellationToken)>>,
}

/// Most finished out-of-band tasks listening for late hits at once. A new
/// listener past it stops the oldest one (its task reads `? inconclusive`,
/// `Listen window closed`): the newest scans are the ones being watched.
pub(super) const MAX_LISTENERS: usize = 32;

impl Scans {
    fn insert(&self, id: RequestId, token: CancellationToken) {
        self.lock().insert(id, token);
    }

    fn remove(&self, id: RequestId) {
        self.lock().remove(&id);
    }

    /// Cancels scan `id` if it is running.
    pub(super) fn cancel(&self, id: RequestId) {
        if let Some(t) = self.lock().get(&id) {
            t.cancel();
        }
    }

    /// Cancels every running scan and late listener (engine shutdown).
    pub(super) fn cancel_all(&self) {
        self.closing.store(true, Ordering::Release);
        self.shutdown.cancel();
        for t in self.lock().values() {
            t.cancel();
        }
    }

    /// Registers a late listener for task `scan`: its token, cancelled at
    /// shutdown, when the task is deleted or when [`MAX_LISTENERS`] newer
    /// listeners push it out (the oldest is stopped).
    fn add_listener(&self, scan: ScanId) -> CancellationToken {
        let token = self.shutdown.child_token();
        let mut l = self.listeners_lock();
        l.retain(|(_, t)| !t.is_cancelled());
        while l.len() >= MAX_LISTENERS {
            if let Some((_, oldest)) = l.pop_front() {
                oldest.cancel();
            }
        }
        l.push_back((scan, token.clone()));
        token
    }

    /// Forgets task `scan`'s listener (it ended on its own).
    fn remove_listener(&self, scan: &ScanId) {
        self.listeners_lock().retain(|(s, _)| s != scan);
    }

    /// Stops the listeners whose task `keep` no longer holds (deleted).
    fn drop_listeners(&self, keep: impl Fn(&ScanId) -> bool) {
        self.listeners_lock().retain(|(s, t)| {
            let kept = keep(s);
            if !kept {
                t.cancel();
            }
            kept
        });
    }

    /// Late listeners registered now (tests).
    #[allow(dead_code)]
    pub(super) fn listening(&self) -> usize {
        self.listeners_lock()
            .iter()
            .filter(|(_, t)| !t.is_cancelled())
            .count()
    }

    fn listeners_lock(&self) -> std::sync::MutexGuard<'_, VecDeque<(ScanId, CancellationToken)>> {
        self.listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Running scans (tests).
    #[allow(dead_code)]
    pub(super) fn len(&self) -> usize {
        self.lock().len()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<RequestId, CancellationToken>> {
        self.tokens.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The project's scan tasks (Q5): the book, whether it has loaded, and its
/// writer. Cheap to clone.
#[derive(Clone)]
pub(super) struct TaskSlot {
    book: Arc<StdMutex<TaskBook>>,
    /// The project's deduplicated issues (SC1 review R3).
    issues: Arc<StdMutex<IssueBook>>,
    /// The issue book changed since it was last written.
    issues_dirty: Arc<AtomicBool>,
    loaded: Arc<tokio::sync::watch::Sender<bool>>,
    writer: Option<TaskWriter>,
}

impl TaskSlot {
    /// A slot persisted at `path` (`None`: memory only, loaded at once).
    pub(super) fn new(path: Option<PathBuf>) -> Self {
        let (tx, _) = tokio::sync::watch::channel(path.is_none());
        Self {
            book: Arc::new(StdMutex::new(TaskBook::new())),
            issues: Arc::default(),
            issues_dirty: Arc::default(),
            loaded: Arc::new(tx),
            writer: path.map(TaskWriter::new),
        }
    }

    pub(super) fn lock(&self) -> std::sync::MutexGuard<'_, TaskBook> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn issues(&self) -> std::sync::MutexGuard<'_, IssueBook> {
        self.issues.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A copy of the issue book.
    pub(super) fn issue_book(&self) -> IssueBook {
        self.issues().clone()
    }

    /// The shared issue book itself (the passive runner books into it).
    pub(super) fn issues_shared(&self) -> Arc<StdMutex<IssueBook>> {
        Arc::clone(&self.issues)
    }

    /// The issue book changed outside [`Self::record_issues`] (a passive
    /// issue): queue a write.
    pub(super) fn issues_changed(&self) {
        self.issues_dirty.store(true, Ordering::Release);
        if let Some(w) = &self.writer {
            w.schedule(self);
        }
    }

    /// Records a late `issue` (SC3 out-of-band, SC8.c stored input) under
    /// `key` and queues a write.
    pub(super) fn record_late_issue(&self, key: &IssueKeyBase, issue: &hexe_core::scanner::Issue) {
        self.issues().record_keyed(key.key(issue), issue);
        self.issues_dirty.store(true, Ordering::Release);
        if let Some(w) = &self.writer {
            w.schedule(self);
        }
    }

    /// Records every issue of `report` (a run of `check` at `insertion`)
    /// in the issue book and queues a write.
    fn record_issues(
        &self,
        check: &Check,
        insertion: &InsertionTarget,
        report: &hexe_core::scanner::RunReport,
    ) {
        if report.issues().next().is_none() {
            return;
        }
        self.issues().record_report(check, insertion, report);
        self.issues_dirty.store(true, Ordering::Release);
        if let Some(w) = &self.writer {
            w.schedule(self);
        }
    }

    /// Waits until the stored tasks are in the book (so numbers never clash).
    pub(super) async fn wait_loaded(&self) {
        let mut rx = self.loaded.subscribe();
        let _ = rx.wait_for(|v| *v).await;
    }

    /// Puts the slot back to "still reading", or lets it go on (tests).
    #[cfg(test)]
    pub(super) fn set_loaded(&self, loaded: bool) {
        self.loaded.send_replace(loaded);
    }

    /// Changes the book and queues a write.
    pub(super) fn change<R>(&self, f: impl FnOnce(&mut TaskBook) -> R) -> R {
        let out = f(&mut self.lock());
        if let Some(w) = &self.writer {
            w.schedule(self);
        }
        out
    }

    /// Reads the stored tasks (blocking pool), fills the book and reports
    /// them to the UI.
    pub(super) async fn load(self, ui: super::NoticeTx) {
        let Some(path) = self.writer.as_ref().map(|w| w.path.clone()) else {
            self.loaded.send_replace(true);
            return;
        };
        let issues_path = issues_path(&path);
        let read =
            tokio::task::spawn_blocking(move || (read_book(&path), read_issue_book(&issues_path)))
                .await;
        let ((book, writable, file_len), (issues, issues_ok)) =
            read.unwrap_or_else(|_| ((TaskBook::new(), false, None), (IssueBook::new(), false)));
        if let Some(w) = &self.writer {
            w.issues_writable.store(issues_ok, Ordering::Release);
        }
        // Plan §19 V3: the passive runner books before the load finishes;
        // what it booked is merged into the stored book, never replaced.
        // QA-2623: the UI already heard of what was booked live before the
        // load; it is told the stored entries with their counts as read
        // (before the merge), so no occurrence is counted twice on screen.
        let stored: Vec<_> = issues
            .entries()
            .iter()
            .filter(|e| e.key.is_passive())
            .cloned()
            .collect();
        let merged_live = {
            let mut live = self.issues();
            let newer = std::mem::take(&mut *live);
            let had = !newer.is_empty();
            let mut book = issues;
            book.merge(newer);
            *live = book;
            had
        };
        if merged_live {
            self.issues_dirty.store(true, Ordering::Release);
        }
        if let Some(w) = &self.writer {
            w.file_state().adopt(file_len);
            w.writable.store(writable, Ordering::Release);
        }
        let tasks = book.tasks().to_vec();
        *self.lock() = book;
        self.loaded.send_replace(true);
        if !tasks.is_empty() {
            ui.deliver(EngineNotice::ScanTasks(tasks)).await;
        }
        // QA-2621: the stored passive issues are rows of the Issues list
        // too (`scanner-issues.md` §1: rows are kept); the UI hears of them
        // once, each standing for its stored count.
        for e in stored {
            let mut view = issue_view(&e.issue);
            view.context = super::passive::passive_context(&e.key);
            ui.deliver(EngineNotice::PassiveIssue {
                target: hexe_core::net::Target::new(e.key.scheme, e.key.host.clone(), e.key.port),
                issue: Box::new(view),
                new: false,
                count: e.occurrences.max(1),
            })
            .await;
        }
    }

    /// Marks running tasks interrupted and writes the book now (shutdown).
    pub(super) async fn close(&self) {
        self.lock().interrupt_running(unix_ms());
        if let Some(w) = &self.writer {
            let w = w.clone();
            let slot = self.clone();
            let _ = tokio::task::spawn_blocking(move || w.write(&slot)).await;
        }
    }
}

/// Reads `tasks.jsonl`: at most [`task::MAX_FILE`] (caps before
/// allocation); a missing file is an empty book; an oversized or unreadable
/// one is set aside as `….bad` and never written over. Also returns the
/// file's length when the writer may append to it (it ends with a newline).
/// Never panics.
fn read_book(path: &std::path::Path) -> (TaskBook, bool, Option<u64>) {
    use hexe_core::project::fsutil::{self, ReadError};
    match fsutil::read_bounded(path, task::MAX_FILE) {
        Ok(bytes) => {
            let (book, report) = TaskBook::from_jsonl_bytes(&bytes);
            if report.skipped > 0 || report.dropped > 0 {
                tracing::warn!(
                    skipped = report.skipped,
                    dropped = report.dropped,
                    "scan tasks: bad lines skipped"
                );
            }
            let len = (bytes.is_empty() || bytes.ends_with(b"\n"))
                .then(|| u64::try_from(bytes.len()).ok())
                .flatten();
            (book, true, len)
        }
        Err(ReadError::NotFound) => (TaskBook::new(), true, None),
        Err(e) => {
            let set_aside = fsutil::quarantine(path);
            tracing::warn!(error = ?e, set_aside = ?set_aside, "scan tasks: file refused and set aside");
            (TaskBook::new(), set_aside.is_ok(), None)
        }
    }
}

/// The issue book's path beside the task file.
fn issues_path(tasks: &std::path::Path) -> PathBuf {
    tasks.with_file_name(ISSUES_FILE_NAME)
}

/// Reads `issues.jsonl` (at most [`hexe_core::scanner::MAX_BOOK_FILE`]); a
/// missing file is an empty book; an oversized or unreadable one is set
/// aside and never written over (`false`). Never panics.
fn read_issue_book(path: &std::path::Path) -> (IssueBook, bool) {
    use hexe_core::project::fsutil::{self, ReadError};
    match fsutil::read_bounded(path, hexe_core::scanner::MAX_BOOK_FILE) {
        Ok(bytes) => {
            let (book, skipped) = IssueBook::from_jsonl_bytes(&bytes);
            if skipped > 0 {
                tracing::warn!(skipped, "scan issues: bad lines skipped");
            }
            (book, true)
        }
        Err(ReadError::NotFound) => (IssueBook::new(), true),
        Err(e) => {
            let set_aside = fsutil::quarantine(path);
            tracing::warn!(error = ?e, set_aside = ?set_aside, "scan issues: file refused and set aside");
            (IssueBook::new(), set_aside.is_ok())
        }
    }
}

/// How long a change waits for others before it is written (coalescing).
const WRITE_DELAY: std::time::Duration = std::time::Duration::from_millis(250);
/// Appends allowed since the last rewrite before the file is compacted:
/// the larger of this and the rewritten file's own size, so a rewrite of a
/// large book is paid for by at least as many appended bytes (QA-1745).
const COMPACT_MIN: u64 = 4 << 20;

/// What the writer knows of the file on disk.
#[derive(Debug, Default)]
struct FileState {
    /// Its length when known to end in a newline (`None`: rewrite it).
    len: Option<u64>,
    /// Its length after the last rewrite.
    rewritten: u64,
    /// Bytes appended since.
    appended: u64,
    /// Whole-file rewrites so far (tests: N changes are not N rewrites).
    rewrites: usize,
    /// Appends so far.
    appends: usize,
}

impl FileState {
    /// Starts from what the load read (`None`: the first write rewrites).
    fn adopt(&mut self, len: Option<u64>) {
        self.len = len;
        self.rewritten = len.unwrap_or(0);
        self.appended = 0;
    }

    /// Whether `add` more bytes should go by a rewrite instead: unknown
    /// length, past the file cap, or enough appended to compact.
    fn wants_rewrite(&self, add: u64) -> bool {
        let Some(len) = self.len else {
            return true;
        };
        len.saturating_add(add) > task::MAX_FILE
            || self.appended.saturating_add(add) > self.rewritten.max(COMPACT_MIN)
    }
}

/// Writes `tasks.jsonl` off the UI thread, in an owner-only folder:
/// coalesced (changes within [`WRITE_DELAY`] are one write), serialised,
/// and **appended** — one line per changed task — rather than rewriting the
/// whole book on every change (QA-1745); a rewrite (atomic, 0600, capped at
/// [`task::MAX_FILE`]) compacts the file when it has grown by its own size,
/// when tasks were cleared, or when the file is not as the writer left it.
#[derive(Clone)]
struct TaskWriter {
    path: PathBuf,
    scheduled: Arc<AtomicBool>,
    writable: Arc<AtomicBool>,
    /// The issue book's file may be written (it loaded or did not exist).
    issues_writable: Arc<AtomicBool>,
    write_lock: Arc<StdMutex<()>>,
    file: Arc<StdMutex<FileState>>,
}

impl TaskWriter {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            scheduled: Arc::default(),
            // Nothing is written until the load said the file may be.
            writable: Arc::default(),
            issues_writable: Arc::default(),
            write_lock: Arc::default(),
            file: Arc::default(),
        }
    }

    fn file_state(&self) -> std::sync::MutexGuard<'_, FileState> {
        self.file.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn schedule(&self, slot: &TaskSlot) {
        if self.scheduled.swap(true, Ordering::AcqRel) {
            return;
        }
        let me = self.clone();
        let slot = slot.clone();
        let job = move || me.write(&slot);
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => {
                rt.spawn(async move {
                    tokio::time::sleep(WRITE_DELAY).await;
                    let _ = tokio::task::spawn_blocking(job).await;
                });
            }
            Err(_) => {
                let _ = std::thread::Builder::new()
                    .name("hexe-scan-tasks".into())
                    .spawn(move || {
                        std::thread::sleep(WRITE_DELAY);
                        job();
                    });
            }
        }
    }

    /// Writes what changed: appended, or the whole book when it must be.
    fn write(&self, slot: &TaskSlot) {
        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.scheduled.store(false, Ordering::Release);
        self.write_issues(slot);
        if !self.writable.load(Ordering::Acquire) {
            return;
        }
        // Take the changes under the book's lock (cheap clones), serialise
        // outside it.
        let changes = slot.lock().take_changes();
        if changes.is_empty() {
            return;
        }
        let lines = changes.to_jsonl();
        let add = u64::try_from(lines.len()).unwrap_or(u64::MAX);
        let mut fs = self.file_state();
        if !changes.rewrite && !fs.wants_rewrite(add) && self.append(&lines, &mut fs) {
            return;
        }
        let book = slot.lock().clone();
        let text = book.to_jsonl();
        let res = (|| {
            if let Some(dir) = self.path.parent() {
                hexe_core::project::fsutil::create_private_dir_all(dir)?;
            }
            hexe_core::project::fsutil::write_atomic(&self.path, text.as_bytes())
        })();
        match res {
            Ok(()) => {
                let len = u64::try_from(text.len()).ok();
                fs.adopt(len);
                fs.rewrites += 1;
            }
            Err(e) => {
                fs.len = None;
                slot.lock().mark_rewrite();
                tracing::warn!(error = %e, "could not persist scan tasks");
            }
        }
    }

    /// Rewrites `issues.jsonl` (atomic, 0600) when the book changed.
    fn write_issues(&self, slot: &TaskSlot) {
        if !self.issues_writable.load(Ordering::Acquire)
            || !slot.issues_dirty.swap(false, Ordering::AcqRel)
        {
            return;
        }
        // Snapshot under the lock (cheap clones), serialise outside it so a
        // slow write never delays `record_issues`; the serialiser keeps the
        // newest entries within the read cap (plan §15).
        // (entries and the swept-check digests, plan §19 V2).
        let book = slot.issues().clone();
        let text = book.to_jsonl();
        let path = issues_path(&self.path);
        let res = (|| {
            if let Some(dir) = path.parent() {
                hexe_core::project::fsutil::create_private_dir_all(dir)?;
            }
            hexe_core::project::fsutil::write_atomic(&path, text.as_bytes())
        })();
        if let Err(e) = res {
            slot.issues_dirty.store(true, Ordering::Release);
            tracing::warn!(error = %e, "could not persist scan issues");
        }
    }

    /// Appends `lines` to the file if it is still as the writer left it
    /// (same length, so it ends in a newline); `false`: rewrite instead.
    fn append(&self, lines: &str, fs: &mut FileState) -> bool {
        use std::io::Write as _;
        let Some(len) = fs.len else {
            return false;
        };
        if std::fs::symlink_metadata(&self.path)
            .ok()
            .filter(|m| m.is_file())
            .map(|m| m.len())
            != Some(len)
        {
            return false;
        }
        let opened = std::fs::OpenOptions::new().append(true).open(&self.path);
        let ok = opened
            .and_then(|mut f| {
                f.write_all(lines.as_bytes())?;
                f.sync_data()
            })
            .is_ok();
        let add = u64::try_from(lines.len()).unwrap_or(u64::MAX);
        if ok {
            fs.len = Some(len.saturating_add(add));
            fs.appended = fs.appended.saturating_add(add);
            fs.appends += 1;
        } else {
            // A torn append: the length is unknown, the rewrite fixes it.
            fs.len = None;
        }
        ok
    }
}

/// Why a scan was not started while `[scanner] active_checks` is off: the
/// task row's reason, the menus' greyed row and the Apprentice's refusal
/// all say where the switch is.
pub const ACTIVE_OFF: &str =
    "Active checks are off · Your setup or Settings › Scanner turns them on";
/// Likewise for an intrusive check while `[scanner] intrusive_checks` is
/// off.
pub const INTRUSIVE_OFF: &str =
    "Intrusive checks are off · Your setup or Settings › Scanner turns them on";

/// A class of the first-start card's check list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CheckClass {
    /// Reads recorded traffic; sends nothing.
    Passive,
    /// Sends requests when started.
    Active,
    /// An active check that can change state on the target.
    Intrusive,
}

/// One loaded check, as [`EngineHandle::scanner_catalog`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntry {
    /// The check id.
    pub id: String,
    /// Its name (a native passive check: its title).
    pub name: String,
    /// Its class.
    pub class: CheckClass,
    /// Its severity, when it declares one.
    pub severity: Option<hexe_core::findings::Severity>,
    /// A probe check's request cap for one run.
    pub max_requests: Option<usize>,
    /// Shipped with HEXE (false: a file of the user's or the project's,
    /// whose words are someone else's).
    pub builtin: bool,
}

/// The source digests of the checks shipped with HEXE (probe and passive
/// TOML files), compiled once: what tells a built-in from a file of the
/// user's with the same id.
fn builtin_digests() -> &'static std::collections::HashSet<[u8; 32]> {
    static DIGESTS: std::sync::OnceLock<std::collections::HashSet<[u8; 32]>> =
        std::sync::OnceLock::new();
    DIGESTS.get_or_init(|| {
        hexe_core::scanner::load_builtin_checks()
            .unwrap_or_default()
            .iter()
            .chain(
                hexe_core::scanner::passive::builtins::builtin_passive_checks()
                    .unwrap_or_default()
                    .iter(),
            )
            .map(Check::source_digest)
            .collect()
    })
}

/// The engine's check registry: empty until the background load at start
/// finishes, then swapped in whole. Cheap to clone; readers take a snapshot.
#[derive(Clone, Default)]
pub(super) struct CheckSlot {
    registry: Arc<StdMutex<Arc<hexe_core::scanner::CheckRegistry>>>,
    /// `[scanner] active_checks` / `intrusive_checks` as applied
    /// (FIRSTRUN): the one gate every runner of this engine carries. It
    /// travels with the registry, so whoever can look a check up also
    /// holds the switches that say whether it may run.
    policy: hexe_core::scanner::ClassPolicy,
}

impl CheckSlot {
    /// The current registry.
    pub(super) fn get(&self) -> Arc<hexe_core::scanner::CheckRegistry> {
        self.registry
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The class switches (shared: a reload applies to every holder).
    pub(super) fn policy(&self) -> &hexe_core::scanner::ClassPolicy {
        &self.policy
    }

    pub(super) fn set(&self, registry: hexe_core::scanner::CheckRegistry) {
        *self.registry.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(registry);
    }
}

/// Loads the registry (see [`load_registry`]) and puts it in `slot`.
pub(super) async fn fill_registry(
    slot: CheckSlot,
    user_dir: Option<PathBuf>,
    project_dir: Option<PathBuf>,
    recipes_dir: Option<PathBuf>,
    plugins: Option<hexe_core::plugin::PluginRegistry>,
    ui: super::NoticeTx,
) {
    slot.set(load_registry(user_dir, project_dir, recipes_dir, plugins, &ui).await);
}

/// The passive checks of the loaded registry that are not built-ins (the
/// user's and the project's `kind = "passive"` files).
pub(super) fn user_passive_checks(slot: &CheckSlot) -> Vec<Check> {
    let builtin: Vec<String> =
        hexe_core::scanner::passive::builtins::builtin_passive_ids().unwrap_or_default();
    let builtin_files: Vec<[u8; 32]> =
        hexe_core::scanner::passive::builtins::builtin_passive_checks()
            .unwrap_or_default()
            .iter()
            .map(Check::source_digest)
            .collect();
    slot.get()
        .all()
        .iter()
        .filter(|c| c.is_passive())
        .filter(|c| {
            !(builtin.iter().any(|b| b == c.id()) && builtin_files.contains(&c.source_digest()))
        })
        .cloned()
        .collect()
}

impl EngineHandle {
    /// The checks offered at `point` — the insertion dropdown join (spec §5):
    /// `contexts` ∩ the point's context, plus by-name addressing
    /// (`header.Origin`, `cookie.session`). Clones the matched checks so the
    /// UI owns them.
    pub fn scanner_checks(&self, point: &hexe_core::insertion::InsertionPoint) -> Vec<Check> {
        self.inner
            .checks
            .get()
            .checks_for_point(point)
            .into_iter()
            // A `disabled` check loads but is never offered (QA-2634).
            .filter(|c| !c.is_disabled())
            // No check that sends is offered while `[scanner] active_checks`
            // is off, and an intrusive one (it changes state or can lock an
            // account) only when `[scanner] intrusive_checks` turned it on.
            .filter(|c| self.inner.checks.policy().offers(c))
            // An out-of-band check (M8) is offered only while an Oracle
            // client is registered: without one it could only be
            // inconclusive.
            .filter(|c| !c.uses_oast() || self.oracle_ready())
            .cloned()
            .collect()
    }

    /// The out-of-band checks that match `point` but are held back because
    /// no Oracle client is registered (SC3 §3: the dropdown lists them
    /// disabled, `needs Oracle`, instead of hiding what exists). Intrusive
    /// gating applies as in [`Self::scanner_checks`].
    pub fn scanner_checks_need_oracle(
        &self,
        point: &hexe_core::insertion::InsertionPoint,
    ) -> Vec<Check> {
        if self.oracle_ready() {
            return Vec::new();
        }
        self.inner
            .checks
            .get()
            .checks_for_point(point)
            .into_iter()
            .filter(|c| self.inner.checks.policy().offers(c))
            .filter(|c| !c.is_disabled())
            .filter(|c| c.uses_oast())
            .cloned()
            .collect()
    }

    /// How many checks matching `point` are intrusive and hidden because
    /// `[scanner] intrusive_checks` is off (SC4 §5.3: the dropdown names
    /// them in one disabled row at a structural point). Zero while it is on.
    pub fn scanner_intrusive_hidden(&self, point: &hexe_core::insertion::InsertionPoint) -> usize {
        let policy = self.inner.checks.policy();
        // With active checks off the one greyed row says that instead
        // ([`Self::scanner_active_hidden`]).
        if policy.intrusive() || !policy.active() {
            return 0;
        }
        self.inner
            .checks
            .get()
            .checks_for_point(point)
            .into_iter()
            .filter(|c| c.is_intrusive() && !c.is_disabled())
            .count()
    }

    /// How many checks matching `point` are held back because `[scanner]
    /// active_checks` is off (FIRSTRUN: the dropdown names them in one
    /// greyed row that says where to turn them on). Zero while it is on.
    pub fn scanner_active_hidden(&self, point: &hexe_core::insertion::InsertionPoint) -> usize {
        if self.inner.checks.policy().active() {
            return 0;
        }
        self.inner
            .checks
            .get()
            .checks_for_point(point)
            .into_iter()
            .filter(|c| !c.is_passive() && !c.is_disabled())
            .count()
    }

    /// Whether the Oracle poller has a registered client (out-of-band checks
    /// can mint payloads).
    fn oracle_ready(&self) -> bool {
        self.inner.oast.handle().is_some_and(|h| h.has_client())
    }

    /// Every loaded check (for the palette / "scan with…" listings).
    pub fn scanner_registry(&self) -> Arc<hexe_core::scanner::CheckRegistry> {
        self.inner.checks.get()
    }

    /// Every loaded check Quick Cast may run on a span no check's contexts
    /// match (P0.1), in registry order; intrusive checks only when
    /// `[scanner] intrusive_checks` is on, as in [`Self::scanner_checks`].
    pub fn scanner_checks_any(&self) -> Vec<Check> {
        self.inner
            .checks
            .get()
            .all()
            .iter()
            .filter(|c| self.inner.checks.policy().offers(c))
            // A passive check reads traffic; it has nothing to cast.
            .filter(|c| !c.is_passive())
            .filter(|c| !c.is_disabled())
            .cloned()
            .collect()
    }

    /// The built-in scan profiles offered to the operator (SC6): the `oast`
    /// profile only with an Oracle client, the intrusive `state-changing`
    /// profile only while `[scanner] intrusive_checks` is on.
    // The seam a profile picker reads; no UI uses it yet (SC3 notes: there is
    // no operator profile picker), so only the tests call it today.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn scanner_profiles(
        &self,
    ) -> Result<Vec<hexe_core::scanner::Profile>, hexe_core::scanner::ProfileLoadError> {
        hexe_core::scanner::offered_profiles(hexe_core::scanner::ProfileOffer {
            oast_backend: self.oracle_ready(),
            intrusive_checks: self.inner.checks.policy().intrusive(),
        })
    }

    /// Whether intrusive checks may run: `[scanner] intrusive_checks` is on
    /// and active checks are (the rerun form re-asks).
    pub fn intrusive_checks(&self) -> bool {
        self.inner.checks.policy().intrusive()
    }

    /// Whether `[scanner] active_checks` is on: off, HEXE offers and starts
    /// no check that sends requests (FIRSTRUN).
    pub fn active_checks(&self) -> bool {
        self.inner.checks.policy().active()
    }

    /// Applies `[scanner] active_checks` and `[scanner] intrusive_checks`
    /// at once (a config reload, the first-start card). The example
    /// project keeps its own: active checks on (the tutorial's Scan
    /// chapter runs against the demo shop on loopback), intrusive off.
    pub fn configure_scan_classes(&self, active: bool, intrusive: bool) {
        let (active, intrusive) = if self.inner.example.is_some() {
            (true, false)
        } else {
            (active, intrusive)
        };
        self.inner.checks.policy().set(active, intrusive);
    }

    /// Every loaded check with what the first-start card's list shows of it
    /// (FIRSTRUN): the probe and TOML passive checks of the registry, then
    /// the native passive checks. A snapshot; cheap (no I/O).
    pub fn scanner_catalog(&self) -> Vec<CatalogEntry> {
        let registry = self.inner.checks.get();
        let builtin = builtin_digests();
        let mut out: Vec<CatalogEntry> = registry
            .all()
            .iter()
            .filter(|c| !c.is_disabled())
            .map(|c| CatalogEntry {
                id: c.id().to_owned(),
                name: c.name().to_owned(),
                class: if c.is_passive() {
                    CheckClass::Passive
                } else if c.is_intrusive() {
                    CheckClass::Intrusive
                } else {
                    CheckClass::Active
                },
                severity: Some(c.severity()),
                max_requests: (!c.is_passive()).then(|| c.run_config().max_requests),
                builtin: builtin.contains(&c.source_digest()),
            })
            .collect();
        for (id, name, severity) in self.inner.passive.all_checks() {
            if out.iter().any(|e| e.id == id) {
                continue;
            }
            out.push(CatalogEntry {
                id,
                name,
                class: CheckClass::Passive,
                severity,
                max_requests: None,
                builtin: true,
            });
        }
        out
    }

    /// Runs `request`'s check at its point on a spawned task, **with the
    /// project scope attached**, and streams [`EngineNotice::Scan`] tagged with
    /// the returned id: the task, `Started`, an optional `Issue`, the task
    /// again, then one `Ended` — or `Rejected` if the target is out of scope
    /// or there is no upstream client. Never blocks the caller.
    pub fn scan_quick(&self, request: ScanRequest) -> RequestId {
        let id = self.next_request();
        let inner = self.inner.clone();
        let cancel = CancellationToken::new();
        inner.scans.insert(id, cancel.clone());
        tokio::spawn(async move {
            run_scan(inner.clone(), id, request, cancel).await;
            inner.scans.remove(id);
        });
        id
    }

    /// Cancels the running quick scan `id`.
    pub fn scan_cancel(&self, id: RequestId) {
        self.inner.scans.cancel(id);
    }

    /// Running quick scans (tests, the quit cross-check).
    #[allow(dead_code)]
    pub fn scans_running(&self) -> usize {
        self.inner.scans.len()
    }

    /// The project's scan tasks as they are now, oldest first (Q5).
    #[allow(dead_code)] // tests; the UI learns of tasks from notices
    pub fn scan_tasks(&self) -> Vec<ScanTask> {
        self.inner.scan_tasks.lock().tasks().to_vec()
    }

    /// The project's deduplicated scan issues (SC1 review R3): one entry per
    /// flaw with its occurrence count, persisted with the scan tasks.
    #[cfg_attr(not(test), allow(dead_code))] // tests only: the Issues list reads notices
    pub fn scan_issue_book(&self) -> IssueBook {
        self.inner.scan_tasks.issue_book()
    }

    /// The issue book's size and how many entries were booked after
    /// `seen` this session (one short lock, no I/O; the stats bar).
    pub fn scan_issue_counts(&self, seen: u64) -> (hexe_core::scanner::IssueCounts, usize) {
        let book = self.inner.scan_tasks.issues();
        (book.counts(), book.unseen(seen))
    }

    /// The issue book's rows `query` asks for, ranked off the UI thread
    /// and answered with [`EngineNotice::ScanIssueList`] tagged with the
    /// returned id (the findings menu).
    pub fn scan_issue_list(&self, query: hexe_core::scanner::IssueQuery) -> RequestId {
        let id = self.next_request();
        let ui = self.inner.ui.clone();
        let book = self.inner.scan_tasks.issues_shared();
        tokio::spawn(async move {
            let job = move || {
                book.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .query(&query)
            };
            let rows = tokio::task::spawn_blocking(job).await.unwrap_or_default();
            ui.deliver(EngineNotice::ScanIssueList { request: id, rows })
                .await;
        });
        id
    }

    /// Books `issue` under `key` as the passive runner would (tests).
    #[cfg(test)]
    pub fn scan_issue_record_for_test(
        &self,
        key: hexe_core::scanner::IssueKey,
        issue: &hexe_core::scanner::Issue,
    ) {
        let slot = &self.inner.scan_tasks;
        slot.issues().record_keyed(key, issue);
    }

    /// Drops every finished scan task from the project's list (Clear
    /// finished); the write happens off the UI thread.
    pub fn scan_tasks_clear_finished(&self) {
        let slot = &self.inner.scan_tasks;
        slot.change(TaskBook::clear_finished);
        // A deleted task stops listening for late hits at once.
        self.inner
            .scans
            .drop_listeners(|s| slot.lock().get(s).is_some());
        // SC8.c: and its planted markers are no longer watched.
        self.inner.tracer.prune();
    }

    /// Clears the passive issues from the issue book (Scanner › Clear
    /// passive, SC2): they return when matching traffic is seen again.
    /// Active issues stay; the write is queued off the UI thread.
    pub fn scan_issues_clear_passive(&self) {
        let slot = &self.inner.scan_tasks;
        let removed = slot.issues().retain(|e| !e.key.is_passive());
        if removed > 0 {
            slot.issues_changed();
        }
    }

    /// The rerun form's choices for `spec` (the points on its base request,
    /// the saved recipes), computed on the blocking pool and answered with
    /// [`EngineNotice::ScanForm`] tagged with the returned id.
    pub fn scan_form_options(&self, spec: Arc<ScanSpec>) -> RequestId {
        let id = self.next_request();
        let ui = self.inner.ui.clone();
        let recipes_dir = self.inner.options.recipes_dir.clone();
        tokio::spawn(async move {
            let job = move || form_options(&spec, recipes_dir.as_deref());
            let options = tokio::task::spawn_blocking(job).await.unwrap_or_default();
            ui.deliver(EngineNotice::ScanForm {
                request: id,
                options: Box::new(options),
            })
            .await;
        });
        id
    }
}

/// The rerun form's choices (blocking): points on the base request, and the
/// saved recipes by file stem (a broken file is left out).
fn form_options(spec: &ScanSpec, recipes_dir: Option<&std::path::Path>) -> ScanFormOptions {
    let points = spec
        .base
        .as_ref()
        .map(|base| {
            hexe_core::insertion::discover_with(
                base,
                hexe_core::insertion::DiscoverOptions {
                    headers: true,
                    host: true,
                    structural: false,
                },
            )
            .points
        })
        .unwrap_or_default();
    let mut recipes = Vec::new();
    if let Some(dir) = recipes_dir {
        if let Ok(scan) = hexe_core::recipe::scan(dir) {
            for entry in scan.entries.iter().filter(|e| e.recipe.is_ok()) {
                if recipes.len() >= MAX_FORM_RECIPES {
                    break;
                }
                let Some(stem) = entry.file_name.strip_suffix(".toml") else {
                    continue;
                };
                if let Ok((recipe, _)) = hexe_core::recipe::load(&entry.path) {
                    recipes.push((stem.to_owned(), recipe));
                }
            }
        }
    }
    ScanFormOptions { points, recipes }
}

/// Builds the check registry off the UI thread: the built-ins, then the checks
/// in `user_dir`, then those in `project_dir`. A file that does not load is
/// logged and summarised in one warning; it never stops the others (or hexe).
pub(super) async fn load_registry(
    user_dir: Option<PathBuf>,
    project_dir: Option<PathBuf>,
    recipes_dir: Option<PathBuf>,
    plugins: Option<hexe_core::plugin::PluginRegistry>,
    ui: &super::NoticeTx,
) -> hexe_core::scanner::CheckRegistry {
    use hexe_core::scanner::{
        load_check_dir, load_check_dir_with_plugins, CheckRegistry, DirRecipeResolver,
        NoRecipeResolver, RecipeResolver,
    };
    let loaded = tokio::task::spawn_blocking(move || {
        // A malformed shipped file is a build-time invariant (the tests load
        // every built-in), so a failure falls back to an empty registry
        // rather than refusing to start.
        let mut registry = CheckRegistry::builtin().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "built-in scanner checks failed to load");
            CheckRegistry::new()
        });
        let recipes: Box<dyn RecipeResolver> = match recipes_dir {
            Some(dir) => Box::new(DirRecipeResolver::new(dir)),
            None => Box::new(NoRecipeResolver),
        };
        let mut failed = 0usize;
        let mut first: Option<String> = None;
        for dir in [user_dir, project_dir].into_iter().flatten() {
            // SC7 review M2: `type = "plugin:<id>"` members resolve
            // against the plugins' matchers.
            let report = match &plugins {
                Some(p) => load_check_dir_with_plugins(&dir, &mut registry, recipes.as_ref(), p),
                None => load_check_dir(&dir, &mut registry, recipes.as_ref()),
            };
            if !report.loaded.is_empty() {
                tracing::info!(dir = %dir.display(), checks = report.loaded.len(),
                    shadowed = report.shadowed.len(), "loaded scanner checks");
            }
            if report.truncated {
                tracing::warn!(dir = %dir.display(), "too many check files · the rest were skipped");
            }
            for e in &report.errors {
                tracing::warn!(file = %e.path.display(), error = %e.message,
                    "scanner check not loaded");
                first.get_or_insert_with(|| {
                    e.path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
            }
            failed += report.errors.len();
        }
        (registry, failed, first)
    })
    .await;
    match loaded {
        Ok((registry, failed, first)) => {
            if let Some(first) = first {
                let text = if failed == 1 {
                    format!("Scanner check {first} not loaded · see log")
                } else {
                    format!("{failed} scanner checks not loaded ({first}, …) · see log")
                };
                ui.deliver(EngineNotice::Warning(text)).await;
            }
            registry
        }
        Err(e) => {
            tracing::warn!(error = %e, "scanner check loading failed");
            hexe_core::scanner::CheckRegistry::builtin().unwrap_or_default()
        }
    }
}

/// Ends task `scan`'s run: records `state` and the counts, then tells the UI
/// (the task, then `update`).
async fn finish(
    inner: &Inner,
    id: RequestId,
    scan: &ScanId,
    f: impl FnOnce(&mut ScanTask),
    update: ScanUpdate,
) {
    let now = unix_ms();
    // SC8.c: the markers this run planted ride the task (the watch is
    // rebuilt from them when the project reopens), also when it was
    // cancelled or failed after a plant went out.
    let plants = inner.tracer.plants_of(scan);
    let task = inner.scan_tasks.change(|book| {
        book.update(scan, |t| {
            f(t);
            t.ended_ms = Some(now);
            if !plants.is_empty() {
                t.plants = plants;
            }
        })
    });
    if let Some(task) = task {
        let update = ScanUpdate::Task(Box::new(task));
        inner
            .ui
            .deliver(EngineNotice::Scan { scan: id, update })
            .await;
    }
    inner
        .ui
        .deliver(EngineNotice::Scan { scan: id, update })
        .await;
}

/// Records the task, builds the scope-gated runner and drives one scan to
/// its verdict.
async fn run_scan(
    inner: Arc<Inner>,
    id: RequestId,
    request: ScanRequest,
    cancel: CancellationToken,
) {
    let ui = inner.ui.clone();
    // The stored tasks first, so the new task's number follows theirs.
    inner.scan_tasks.wait_loaded().await;
    let ScanRequest {
        spec,
        parent,
        accepted,
    } = request;
    // This run's request: the caller's copy. The task keeps it only within
    // the cap (QA-1745); without one, a rerun reads the history row.
    let given = spec.base.clone();
    let task = inner
        .scan_tasks
        .change(|book| book.create(spec, parent.as_ref(), unix_ms()));
    let scan = task.id.clone();
    let spec = task.spec.clone();
    if !ui
        .deliver(EngineNotice::Scan {
            scan: id,
            update: ScanUpdate::Task(Box::new(task)),
        })
        .await
    {
        return;
    }
    let reject = |reason: String| {
        let r = reason.clone();
        (
            move |t: &mut ScanTask| t.state = TaskState::Rejected { reason: r },
            ScanUpdate::Rejected(reason),
        )
    };

    let Some(client) = inner.client.clone() else {
        let (f, u) = reject("No upstream client · see log".to_owned());
        finish(&inner, id, &scan, f, u).await;
        return;
    };
    let template = match given {
        Some(t) => t,
        None => match base_from_row(&inner, &spec).await {
            Ok(t) => t,
            Err(reason) => {
                let (f, u) = reject(reason);
                finish(&inner, id, &scan, f, u).await;
                return;
            }
        },
    };
    // The check that runs: the kept check with the recipe choice and the
    // per-run options applied to a clone (the check file is never touched).
    let mut run_spec = (*spec).clone();
    run_spec.base = Some(template.clone());
    let check = match run_spec.effective_check() {
        Ok(c) => c,
        Err(e) => {
            let (f, u) = reject(truncate(&capitalise(&e.to_string())));
            finish(&inner, id, &scan, f, u).await;
            return;
        }
    };
    // SC4 review item 8: a `disabled` check is never offered, and no other
    // way in (the Apprentice's `run_check`, the `s` repeat of a last check,
    // a rerun of an older task) may run it either.
    if check.is_disabled() {
        let (f, u) = reject(format!("Check {} is disabled · not run", check.id()));
        finish(&inner, id, &scan, f, u).await;
        return;
    }

    // Rule-9 / QA caveat: the project scope is ALWAYS attached, so every probe
    // send is gated — the scope as it is now, on the (possibly edited)
    // target. A history store is attached too, so probes are recorded with
    // `ToolSource::Scanner` and `session_id = scan:<id>`.
    // P0.2: the user's variables fill the user's base request (never the
    // check's own steps or payloads, QA-2431; untargeted ones only in scope).
    // P0.3: and its pre-send hooks run on every probe, as `scanner`.
    let engine = SendEngine::new(client)
        .with_vars(hexe_core::vars::UserVars::new(
            inner.vars.clone(),
            inner.scope.clone(),
        ))
        .with_hooks(
            inner.user_hooks.clone(),
            hexe_core::history::ToolSource::Scanner,
        );
    // RT1: a run-level throttle paces every probe of the whole scan as one
    // (the gate is shared across checks, so the effective rate holds across
    // the run). An off or unset throttle leaves the engine unpaced.
    let engine = match spec.overrides.throttle.filter(|t| t.is_on()) {
        Some(t) => engine.with_throttle(std::sync::Arc::new(hexe_core::send::Pace::new(t))),
        None => engine,
    };
    // SCOPE-MAN: a target the operator accepted (sent once, or manual
    // enforcement off) widens this run's scope by exactly that target; the
    // runner keeps its gate, and excludes still win.
    let scope = match accepted.filter(|a| same_service(a, &spec.target)) {
        Some(a) => match inner.scope.get().widened_for(&a) {
            Ok(w) => hexe_core::scope::SharedScope::new(w),
            Err(_) => inner.scope.clone(),
        },
        None => inner.scope.clone(),
    };
    let mut runner = ScanRunner::new(engine)
        .with_scope(scope)
        .with_policy(inner.checks.policy().clone())
        .with_session_tag();
    if let Some(store) = &inner.history {
        runner = runner.with_history(store.clone());
    }
    // Out-of-band checks (M8) mint through the Oracle poller; without one
    // they end inconclusive before anything is sent.
    if let Some(handle) = inner.oast.handle() {
        runner = runner.with_oast(std::sync::Arc::new(handle));
    }
    // SC8.c: a check that plants `{{canary}}` leaves its watch in the
    // project's tracer book (this runner only, never the Apprentice's).
    runner = inner.tracer.attach(runner);
    debug_assert!(
        runner.has_scope() && runner.has_policy(),
        "the quick-scan runner must gate on scope and on the class switches"
    );

    // The dropdown never offers an intrusive check while they are off; this
    // also covers a remembered check id (`s` repeats the last check) and a
    // rerun of a task made while they were on.
    // FIRSTRUN: the same switches the runner carries, asked here first so
    // the task row says why in the UI's words. With active checks off no
    // way in (a menu, the palette, a remembered check, a rerun) starts one.
    let policy = inner.checks.policy();
    if !check.is_passive() && !policy.active() {
        let (f, u) = reject(ACTIVE_OFF.to_owned());
        finish(&inner, id, &scan, f, u).await;
        return;
    }
    if check.is_intrusive() && !policy.intrusive() {
        let (f, u) = reject(INTRUSIVE_OFF.to_owned());
        finish(&inner, id, &scan, f, u).await;
        return;
    }
    let started = ScanUpdate::Started {
        check_id: check.id().to_owned(),
        name: check.name().to_owned(),
        severity: check.severity(),
        context: spec.point.context.taxonomy(),
    };
    if !ui
        .deliver(EngineNotice::Scan {
            scan: id,
            update: started,
        })
        .await
    {
        return;
    }

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let runner = runner.with_login_pause(tx);
    tokio::spawn(tell_pauses(ui.clone(), id, rx));

    let insertion = InsertionTarget::at_point(spec.target.clone(), template, spec.point.clone());
    let params = spec.params.clone();
    let (_, watch) = run_and_finish_watched(
        &inner, id, &scan, &runner, &check, &insertion, &params, &cancel, true,
    )
    .await;
    // SC3: an out-of-band run that heard nothing keeps listening for a
    // while; a late hit reopens the task. The listener keeps the watch and
    // the issue key's parts only, not the check or the request.
    if let Some(watch) = watch {
        let key = IssueKeyBase::new(&check, &insertion);
        drop((check, insertion));
        let stop = inner.scans.add_listener(scan.clone());
        tokio::spawn(listen_late(inner.clone(), id, scan, watch, key, stop));
    }
}

/// Tells the UI when a refused proxy login holds scan `id` up, until its
/// runner is gone.
async fn tell_pauses(
    ui: super::NoticeTx,
    id: RequestId,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<hexe_core::scanner::LoginPause>,
) {
    use hexe_core::scanner::LoginPause;
    while let Some(pause) = rx.recv().await {
        let update = match pause {
            LoginPause::Paused(why) => ScanUpdate::Paused(truncate(&why)),
            LoginPause::Resumed => ScanUpdate::Resumed,
        };
        if !ui.deliver(EngineNotice::Scan { scan: id, update }).await {
            return;
        }
    }
}

/// How often a finished out-of-band task asks the Oracle again.
const LATE_POLL: Duration = Duration::from_secs(5);
/// Most distinct interactions one late watch keeps while listening.
const LATE_KEEP: usize = 256;

/// Listens for the late hits of task `scan` (SC3, `docs/ux/scanner-oast.md`
/// §2): asks the Oracle every [`LATE_POLL`] until the watch's window ends,
/// HEXE closes or a hit is judged. A hit reopens the task (matched, `late`),
/// books the issue and tells the UI (the issue, its interactions, the task).
/// A task deleted meanwhile drops the hit. Never on the UI thread.
async fn listen_late(
    inner: Arc<Inner>,
    id: RequestId,
    scan: ScanId,
    watch: hexe_core::scanner::LateWatch,
    key: IssueKeyBase,
    stop: CancellationToken,
) {
    use hexe_core::scanner::OastProbe as _;
    // A monotonic deadline: a wall-clock jump never stretches the window.
    let until_ms = watch.listen_until_ms();
    let deadline =
        tokio::time::Instant::now() + Duration::from_millis(until_ms.saturating_sub(unix_ms()));
    let ids = watch.payload_ids().to_vec();
    let mut seen: Vec<hexe_core::oast::Interaction> = Vec::new();
    while tokio::time::Instant::now() < deadline {
        let next = (tokio::time::Instant::now() + LATE_POLL).min(deadline);
        tokio::select! {
            () = stop.cancelled() => break,
            () = tokio::time::sleep_until(next) => {}
        }
        // The task was deleted (Clear finished): nothing to reopen.
        if inner.scan_tasks.lock().get(&scan).is_none() {
            inner.scans.remove_listener(&scan);
            return;
        }
        let Some(probe) = inner.oast.handle() else {
            continue;
        };
        let got = tokio::select! {
            () = stop.cancelled() => break,
            got = probe.collect(&ids, Duration::ZERO, &stop) => got,
        };
        for i in got {
            if seen.len() < LATE_KEEP && !seen.iter().any(|s| s.id == i.id) {
                seen.push(i);
            }
        }
        let Some(issue) = watch.judge(&seen) else {
            continue;
        };
        inner.scans.remove_listener(&scan);
        let reopened = inner.scan_tasks.change(|book| {
            if book.record_late(&scan, &issue, unix_ms()) {
                book.update(&scan, |t| t.listen_until_ms = None)
            } else {
                None
            }
        });
        let Some(task) = reopened else {
            return;
        };
        inner.scan_tasks.record_late_issue(&key, &issue);
        let ui = &inner.ui;
        let view = ScanUpdate::Issue(Box::new(issue_view(&issue)));
        let _ = ui
            .deliver(EngineNotice::Scan {
                scan: id,
                update: view,
            })
            .await
            && ui
                .deliver(EngineNotice::Scan {
                    scan: id,
                    update: ScanUpdate::Interactions(Box::new(oast_view(&issue))),
                })
                .await
            && ui
                .deliver(EngineNotice::Scan {
                    scan: id,
                    update: ScanUpdate::Task(Box::new(task)),
                })
                .await;
        return;
    }
    inner.scans.remove_listener(&scan);
    // The window closed with nothing (or HEXE is closing): stop listening.
    let task = inner
        .scan_tasks
        .change(|book| book.update(&scan, |t| t.listen_until_ms = None));
    if let Some(task) = task {
        if !inner.scans.closing.load(Ordering::Acquire) {
            let _ = inner
                .ui
                .deliver(EngineNotice::Scan {
                    scan: id,
                    update: ScanUpdate::Task(Box::new(task)),
                })
                .await;
        }
    }
}

/// The Oracle evidence of `issue` for the UI (SC3).
pub(super) fn oast_view(issue: &hexe_core::scanner::Issue) -> ScanOastView {
    let ms = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
    ScanOastView {
        late_by_ms: issue.late_by().map(ms),
        rows: issue
            .oast
            .iter()
            .map(|e| ScanOastRow {
                channel: match e.kind {
                    hexe_core::oast::InteractionKind::Dns => "dns",
                    hexe_core::oast::InteractionKind::Http => "http",
                    hexe_core::oast::InteractionKind::Smtp => "smtp",
                },
                client: e.client_ip.to_string(),
                label: e.payload_id.as_str().to_owned(),
                interaction_id: e.interaction_id.chars().take(64).collect(),
                late_by_ms: e.late_by.map(ms),
            })
            .collect(),
    }
}

/// The same service: scheme, host (case-insensitive) and port.
pub(crate) fn same_service(a: &Target, b: &Target) -> bool {
    a.scheme == b.scheme && a.port == b.port && a.host.eq_ignore_ascii_case(&b.host)
}

/// What an agent check ran as (QA-2402): its scan task and the run.
pub(super) struct AgentScan {
    /// The task's id and number (`None`: the UI was gone before it began).
    pub task: Option<(ScanId, u32)>,
    /// The run's report, or why it did not run.
    pub result: Result<hexe_core::scanner::RunReport, ScanError>,
}

/// Runs an Apprentice `run_check` (Tier 2, after the cage and any confirm,
/// with the caller's scope-attached runner) as an **ordinary scan task**
/// (QA-2402): recorded in the project's task book as
/// [`TaskBy::Apprentice`](hexe_core::scanner::TaskBy), reported to the
/// Scanner like a quick scan (task, `Started`, issues, `Ended`), so its
/// issues land in the Issues list and can become findings, and it can be
/// cancelled from there. The runner is the caller's: this adds no send path.
pub(super) async fn run_agent_scan(
    inner: &Inner,
    spec: ScanSpec,
    runner: &ScanRunner,
    check: &Check,
    insertion: &InsertionTarget,
    cancel: CancellationToken,
) -> AgentScan {
    let id = inner.next_request.fetch_add(1, Ordering::Relaxed);
    inner.scans.insert(id, cancel.clone());
    inner.scan_tasks.wait_loaded().await;
    let task = inner.scan_tasks.change(|book| {
        book.create_by(
            spec,
            None,
            unix_ms(),
            hexe_core::scanner::TaskBy::Apprentice,
        )
    });
    let scan = task.id.clone();
    let number = task.number;
    let params = task.spec.params.clone();
    let started = ScanUpdate::Started {
        check_id: check.id().to_owned(),
        name: check.name().to_owned(),
        severity: check.severity(),
        context: task.spec.point.context.taxonomy(),
    };
    let ui = &inner.ui;
    let shown = ui
        .deliver(EngineNotice::Scan {
            scan: id,
            update: ScanUpdate::Task(Box::new(task)),
        })
        .await
        && ui
            .deliver(EngineNotice::Scan {
                scan: id,
                update: started,
            })
            .await;
    let result = run_and_finish(inner, id, &scan, runner, check, insertion, &params, &cancel).await;
    inner.scans.remove(id);
    AgentScan {
        task: shown.then_some((scan, number)),
        result,
    }
}

/// Runs `check` and reports it on task `scan` (`id`): the issues, then the
/// task's final state and `Ended` (or `Rejected`). Returns the run.
#[allow(clippy::too_many_arguments)]
async fn run_and_finish(
    inner: &Inner,
    id: RequestId,
    scan: &ScanId,
    runner: &ScanRunner,
    check: &Check,
    insertion: &InsertionTarget,
    params: &hexe_core::scanner::CheckParams,
    cancel: &CancellationToken,
) -> Result<hexe_core::scanner::RunReport, ScanError> {
    run_and_finish_watched(
        inner, id, scan, runner, check, insertion, params, cancel, false,
    )
    .await
    .0
}

/// [`run_and_finish`], plus the late watch of an out-of-band run that heard
/// nothing (SC3) when `listen` asks for one: the task is then marked as
/// listening until the watch's window ends.
#[allow(clippy::too_many_arguments)]
async fn run_and_finish_watched(
    inner: &Inner,
    id: RequestId,
    scan: &ScanId,
    runner: &ScanRunner,
    check: &Check,
    insertion: &InsertionTarget,
    params: &hexe_core::scanner::CheckParams,
    cancel: &CancellationToken,
    listen: bool,
) -> (
    Result<hexe_core::scanner::RunReport, ScanError>,
    Option<hexe_core::scanner::LateWatch>,
) {
    let ui = inner.ui.clone();
    let reject = |reason: String| {
        let r = reason.clone();
        (
            move |t: &mut ScanTask| t.state = TaskState::Rejected { reason: r },
            ScanUpdate::Rejected(reason),
        )
    };
    let (result, mut watch) = match runner
        .run_watched_with_params(check, insertion, params, scan.as_str(), cancel)
        .await
    {
        Ok((report, watch)) => (Ok(report), watch.filter(|_| listen)),
        Err(e) => (Err(e), None),
    };
    match &result {
        Ok(report) => {
            // SC1 review R3: every issue goes into the project's book.
            inner.scan_tasks.record_issues(check, insertion, report);
            let mut worst: Option<Severity> = None;
            let mut count = 0u32;
            let mut gone = false;
            for issue in report.issues() {
                count = count.saturating_add(1);
                worst = worst.max(Some(issue.severity));
                let view = issue_view(issue);
                let update = ScanUpdate::Issue(Box::new(view));
                if !ui.deliver(EngineNotice::Scan { scan: id, update }).await {
                    gone = true;
                    break;
                }
                // SC3: the Oracle interactions behind it, for the Ran card.
                if !issue.oast.is_empty() {
                    let update = ScanUpdate::Interactions(Box::new(oast_view(issue)));
                    if !ui.deliver(EngineNotice::Scan { scan: id, update }).await {
                        gone = true;
                        break;
                    }
                }
            }
            // The UI is gone (shutdown): nothing more to report.
            if gone {
                return (result, None);
            }
            let closing = inner.scans.closing.load(Ordering::Acquire);
            let state = if closing {
                TaskState::Interrupted
            } else if cancel.is_cancelled() {
                TaskState::Cancelled
            } else {
                match &report.verdict {
                    Verdict::Matched(_) => TaskState::Matched,
                    Verdict::NotMatched => TaskState::Clean,
                    Verdict::Inconclusive { reason } => TaskState::Inconclusive {
                        reason: truncate(reason),
                    },
                    Verdict::NotApplicable { reason } => TaskState::NotApplicable {
                        reason: truncate(reason),
                    },
                }
            };
            let sent = report.requests_sent;
            let txns: Vec<i64> = report
                .transactions
                .iter()
                .take(task::MAX_TXNS)
                .map(|t| t.0)
                .collect();
            let update = ScanUpdate::Ended {
                verdict: verdict_view(&report.verdict),
                requests_sent: sent,
            };
            if closing || cancel.is_cancelled() {
                watch = None;
            }
            let listen_until = watch
                .as_ref()
                .map(hexe_core::scanner::LateWatch::listen_until_ms);
            let f = move |t: &mut ScanTask| {
                t.state = state;
                t.requests_sent = sent;
                t.issues = count;
                t.worst = worst;
                t.txns = txns;
                t.listen_until_ms = listen_until;
            };
            finish(inner, id, scan, f, update).await;
        }
        Err(ScanError::Cancelled) => {
            let update = ScanUpdate::Rejected("scan cancelled".to_owned());
            finish(inner, id, scan, |t| t.state = TaskState::Cancelled, update).await;
        }
        Err(e) => {
            let (f, u) = reject(truncate(&e.to_string()));
            finish(inner, id, scan, f, u).await;
        }
    }
    (result, watch)
}

/// The request of a task that kept no copy (over [`task::MAX_STORED_BASE`],
/// or a stored copy its point no longer fit): its history row, if it still
/// exists and the point still fits it; else why the rerun is refused
/// (QA-1745).
async fn base_from_row(inner: &Inner, spec: &ScanSpec) -> Result<HttpMessage, String> {
    let Some(row) = spec.base_row else {
        return Err("The request was not kept (over 1 MiB) and has no history row".to_owned());
    };
    let gone = || format!("The request was not kept (over 1 MiB) and history row #{row} is gone");
    let Some(store) = &inner.history else {
        return Err(gone());
    };
    let record = match store.get(hexe_core::history::HistoryId(row)).await {
        Ok(Some(r)) => r,
        Ok(None) => return Err(gone()),
        Err(e) => {
            tracing::warn!(error = %e, row, "scan rerun: history row not read");
            return Err(gone());
        }
    };
    let base = record.request;
    if hexe_core::insertion::InsertionPoints::new(&base, vec![spec.point.clone()]).is_err() {
        return Err(format!(
            "History row #{row} no longer fits the insertion point"
        ));
    }
    Ok(base)
}

/// The first letter upper case (an error read as a sentence).
fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(first) => first.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Turns a matched [`Issue`](hexe_core::scanner::Issue) into the UI view.
pub(crate) fn issue_view(issue: &hexe_core::scanner::Issue) -> ScanIssueView {
    ScanIssueView {
        check_id: issue.check_id.clone(),
        name: issue.name.clone(),
        severity: issue.severity,
        confidence: issue.confidence,
        context: issue.insertion.taxonomy(),
        matcher: issue.hit.matcher_id.as_str().to_owned(),
        origin_ref: issue.origin_ref.clone(),
        txns: issue.transactions().iter().map(|t| t.0).collect(),
        evidence_spans: issue.hit.spans.len(),
        primary: issue.hit.spans.first().map(|s| ScanEvidenceLoc {
            txn: s.txn.0,
            side: s.which,
            range: s.byte_range.clone(),
        }),
        payload: payload_preview(&issue.payload.raw),
        verify: issue.info.verify.as_deref().map(truncate),
        finding: Box::new(issue.to_finding_draft()),
    }
}

/// A short, terminal-safe preview of a payload: control characters become
/// escapes (no raw bytes reach the screen) and long payloads are cut.
fn payload_preview(raw: &[u8]) -> String {
    const MAX: usize = 48;
    let text = String::from_utf8_lossy(raw);
    let mut out = String::new();
    for (i, c) in text.chars().enumerate() {
        if i == MAX {
            out.push('…');
            break;
        }
        if c.is_control()
            || c == '\u{feff}'
            || ('\u{200b}'..='\u{200f}').contains(&c)
            || ('\u{202a}'..='\u{202e}').contains(&c)
            || ('\u{2066}'..='\u{2069}').contains(&c)
        {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

/// Maps a scanner [`Verdict`] to the UI's three-state view.
fn verdict_view(verdict: &Verdict) -> ScanVerdictView {
    match verdict {
        Verdict::Matched(_) => ScanVerdictView::Matched,
        Verdict::NotMatched => ScanVerdictView::NotMatched,
        Verdict::Inconclusive { reason } => ScanVerdictView::Inconclusive(truncate(reason)),
        Verdict::NotApplicable { reason } => ScanVerdictView::NotApplicable(truncate(reason)),
    }
}

#[cfg(test)]
#[path = "scanner_listen_tests.rs"]
mod listen_tests;

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    use hexe_core::http::{HttpMessage, Span};
    use hexe_core::insertion::{InsertionPoint, InsertionPoints};
    use hexe_core::net::{Scheme, Target};
    use hexe_core::scope::{Scope, ScopeRule};
    use hexe_core::send::SendEngine;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::testkit::engine::{RealEngine, WAIT};

    #[test]
    fn a_runner_built_without_scope_does_not_gate() {
        // The engine producer must always attach scope: a bare runner does not.
        let client = hexe_core::net::Client::new(Default::default()).expect("client");
        let bare = ScanRunner::new(SendEngine::new(client.clone()));
        assert!(!bare.has_scope(), "a bare runner has no scope gate");
        let scope = hexe_core::scope::SharedScope::new(Scope::new());
        let gated = ScanRunner::new(SendEngine::new(client)).with_scope(scope);
        assert!(gated.has_scope());
    }

    /// A loopback origin answering `200`; counts the requests it receives.
    async fn counting_origin() -> (u16, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let h = h.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 1024];
                    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match s.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
                        }
                    }
                    h.fetch_add(1, Ordering::SeqCst);
                    let _ = s
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        )
                        .await;
                });
            }
        });
        (port, hits)
    }

    fn scan_request(port: u16) -> ScanRequest {
        let msg = HttpMessage::request(b"GET /x?q=abc HTTP/1.1\r\nHost: t.test\r\n\r\n".to_vec());
        let point = InsertionPoint::from_selection(&msg, Span::new(9, 12)).expect("point");
        // Validate the point against the template (rule 7) before use.
        InsertionPoints::new(&msg, vec![point.clone()]).expect("valid point");
        let checks = hexe_core::scanner::CheckRegistry::builtin().expect("checks");
        let check = checks.get("reflected-input").cloned().expect("check");
        ScanRequest::new(
            Target::new(Scheme::Http, "127.0.0.1", port),
            msg,
            point,
            check,
        )
    }

    async fn drain_until_ended(rig: &mut RealEngine, id: RequestId) -> Vec<ScanUpdate> {
        let mut updates = Vec::new();
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let n = match tokio::time::timeout_at(deadline, rig.rx.recv()).await {
                Ok(Some(n)) => n,
                Ok(None) => panic!("channel closed"),
                Err(_) => panic!("scan {id} never ended"),
            };
            if let EngineNotice::Scan { scan, update } = n {
                assert_eq!(scan, id);
                if matches!(update, ScanUpdate::Task(_)) {
                    continue; // the task snapshots (Q5) are tested in scan_tasks_tests
                }
                let done = matches!(update, ScanUpdate::Ended { .. } | ScanUpdate::Rejected(_));
                updates.push(update);
                if done {
                    return updates;
                }
            }
        }
    }

    /// E1: the registry layers built-ins → user `checks/` → project `checks/`,
    /// and a broken file is reported in one warning without stopping the rest.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn check_files_load_from_the_user_and_project_directories() {
        fn check(id: &str, name: &str) -> String {
            format!(
                "[check]\nid = \"{id}\"\nname = \"{name}\"\nkind = \"single\"\n\
                 contexts = [\"header.Origin\"]\npayloads = [\"x\"]\n\
                 [check.detect]\nmode = \"any\"\n[[check.detect.of]]\ntype = \"reflect\"\n"
            )
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let user = dir.path().join("config-checks");
        let project = dir.path().join("project-checks");
        std::fs::create_dir_all(&user).expect("mkdir");
        std::fs::create_dir_all(&project).expect("mkdir");
        std::fs::write(user.join("origin.toml"), check("origin-probe", "user")).expect("write");
        std::fs::write(user.join("mine.toml"), check("user-only", "user")).expect("write");
        std::fs::write(user.join("broken.toml"), "[check]\nid = 1\n").expect("write");
        std::fs::write(
            project.join("origin.toml"),
            check("origin-probe", "project"),
        )
        .expect("write");

        let (tx, mut rx) = super::super::notice::channel(8);
        let registry = load_registry(Some(user), Some(project), None, None, &tx).await;

        // Built-ins are still there; the project file shadows the user's.
        assert!(registry.get("reflected-input").is_some());
        assert!(registry.get("user-only").is_some());
        assert_eq!(
            registry.get("origin-probe").expect("loaded").name(),
            "project"
        );
        match rx.try_recv() {
            Ok(EngineNotice::Warning(text)) => {
                assert_eq!(text, "Scanner check broken.toml not loaded · see log");
            }
            other => panic!("expected one warning, got {other:?}"),
        }

        // E2: the by-name context reaches the dropdown join.
        let msg = HttpMessage::request(
            b"GET / HTTP/1.1\r\nHost: h\r\nOrigin: https://a.test\r\n\r\n".to_vec(),
        );
        let points = hexe_core::insertion::discover_with(
            &msg,
            hexe_core::insertion::DiscoverOptions {
                headers: true,
                host: true,
                structural: false,
            },
        )
        .points;
        let origin = points.iter().find(|p| p.name == "Origin").expect("point");
        let ids: Vec<&str> = registry
            .checks_for_point(origin)
            .iter()
            .map(|c| c.id())
            .collect();
        assert!(
            ids.contains(&"origin-probe") && ids.contains(&"user-only"),
            "{ids:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_out_of_scope_scan_is_refused_before_any_probe_is_sent() {
        let (port, hits) = counting_origin().await;
        let mut rig = RealEngine::start().await;
        // Scope includes only another host: the probe target is out of scope.
        let rule = ScopeRule::host("in-scope.test").expect("rule");
        rig.engine.handle().scope().set(Scope::new().include(rule));
        let id = rig.engine.handle().scan_quick(scan_request(port));
        let updates = drain_until_ended(&mut rig, id).await;
        // The scope gate (always attached) refused it: Started then Rejected,
        // and the origin saw nothing — proving the runner gates on scope.
        assert!(matches!(updates.first(), Some(ScanUpdate::Started { .. })));
        assert!(matches!(updates.last(), Some(ScanUpdate::Rejected(_))));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "no probe left the gate");
        rig.shutdown(Duration::from_secs(3)).await;
    }

    /// SCOPE-MAN: a scan the operator accepted out of scope runs through the
    /// same scope-attached runner, its scope widened by exactly the accepted
    /// target for that run; an acceptance of another target (a second host,
    /// another port) widens nothing, and the project scope is unchanged.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_accepted_target_widens_the_scope_for_that_run_only() {
        let (port, hits) = counting_origin().await;
        let mut rig = RealEngine::start().await;
        let rule = ScopeRule::host("in-scope.test").expect("rule");
        let scope = Scope::new().include(rule);
        rig.engine.handle().scope().set(scope.clone());

        // A second host accepted: still refused, nothing sent.
        let other = Target::new(Scheme::Http, "127.0.0.2", port);
        let id = rig
            .engine
            .handle()
            .scan_quick(scan_request(port).accepting(Some(other)));
        let updates = drain_until_ended(&mut rig, id).await;
        assert!(matches!(updates.last(), Some(ScanUpdate::Rejected(_))));
        // Another port of the same host: refused too.
        let next_port = Target::new(Scheme::Http, "127.0.0.1", port.wrapping_add(1));
        let id = rig
            .engine
            .handle()
            .scan_quick(scan_request(port).accepting(Some(next_port)));
        let updates = drain_until_ended(&mut rig, id).await;
        assert!(matches!(updates.last(), Some(ScanUpdate::Rejected(_))));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "no probe left the gate");

        // The run's own target accepted: it runs.
        let own = Target::new(Scheme::Http, "127.0.0.1", port);
        let id = rig
            .engine
            .handle()
            .scan_quick(scan_request(port).accepting(Some(own)));
        let updates = drain_until_ended(&mut rig, id).await;
        assert!(
            matches!(updates.last(), Some(ScanUpdate::Ended { .. })),
            "{updates:?}"
        );
        assert!(hits.load(Ordering::SeqCst) > 0, "probes reached the origin");
        // For that run only: the project scope is as it was, and the next
        // scan without an acceptance is refused again.
        assert_eq!(*rig.engine.handle().scope().get(), scope);
        let before = hits.load(Ordering::SeqCst);
        let id = rig.engine.handle().scan_quick(scan_request(port));
        let updates = drain_until_ended(&mut rig, id).await;
        assert!(matches!(updates.last(), Some(ScanUpdate::Rejected(_))));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(hits.load(Ordering::SeqCst), before);
        rig.shutdown(Duration::from_secs(3)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_in_scope_scan_sends_probes_and_reports_a_verdict() {
        let (port, hits) = counting_origin().await;
        let mut rig = RealEngine::start().await;
        let rule = ScopeRule::host("127.0.0.1").expect("rule");
        rig.engine.handle().scope().set(Scope::new().include(rule));
        let id = rig.engine.handle().scan_quick(scan_request(port));
        let updates = drain_until_ended(&mut rig, id).await;
        assert!(matches!(updates.first(), Some(ScanUpdate::Started { .. })));
        assert!(
            matches!(updates.last(), Some(ScanUpdate::Ended { .. })),
            "{updates:?}"
        );
        assert!(hits.load(Ordering::SeqCst) > 0, "probes reached the origin");
        rig.shutdown(Duration::from_secs(3)).await;
    }

    /// A task spec whose base request carries a `body` bytes long body.
    fn sized_spec(body: usize) -> super::ScanSpec {
        let mut raw =
            format!("POST /x?q=abc HTTP/1.1\r\nHost: t.test\r\nContent-Length: {body}\r\n\r\n")
                .into_bytes();
        raw.resize(raw.len() + body, b'a');
        let msg = HttpMessage::request(raw);
        let point = InsertionPoint::from_selection(&msg, Span::new(10, 13)).expect("point");
        let check = hexe_core::scanner::CheckRegistry::builtin()
            .expect("builtins")
            .get("reflected-input")
            .cloned()
            .expect("check");
        super::ScanSpec::new(Target::new(Scheme::Http, "127.0.0.1", 9), msg, point, check)
    }

    /// QA-1745: N state changes of a task in a large book append N lines;
    /// they do not rewrite the whole book N times. The log reads back as
    /// the book, and a file changed behind the writer's back is rewritten.
    #[test]
    fn state_changes_append_rather_than_rewrite_a_large_book() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join(super::TASKS_FILE);
        let slot = super::TaskSlot::new(Some(path.clone()));
        let w = slot.writer.clone().expect("writer");
        w.writable.store(true, Ordering::Release);
        // ~3 MiB: 24 tasks with 128 KiB requests (mutated without the
        // scheduler so only these direct writes run).
        let ids: Vec<_> = (0..24)
            .map(|i| slot.lock().create(sized_spec(128 << 10), None, i).id)
            .collect();
        w.write(&slot);
        let full = std::fs::metadata(&path).expect("file").len();
        // Ids, order and counts (a running task reads back interrupted).
        let digest = |b: &super::TaskBook| {
            b.tasks()
                .iter()
                .map(|t| (t.id.clone(), t.requests_sent))
                .collect::<Vec<_>>()
        };
        let counts = |w: &super::TaskWriter| {
            let fs = w.file_state();
            (fs.rewrites, fs.appends)
        };
        assert_eq!(counts(&w), (1, 0));
        assert!(full > 3 << 20, "{full}");

        let small = slot.lock().create(sized_spec(16), None, 99).id;
        w.write(&slot);
        let before = std::fs::metadata(&path).expect("file").len();
        for n in 0..50 {
            slot.lock().update(&small, |t| t.requests_sent = n);
            w.write(&slot);
        }
        let after = std::fs::metadata(&path).expect("file").len();
        assert_eq!(counts(&w), (1, 51), "no rewrite of the book");
        assert!(
            after - before < full / 10,
            "{} bytes appended",
            after - before
        );
        let bytes = std::fs::read(&path).expect("read");
        let (back, report) = super::TaskBook::from_jsonl_bytes(&bytes);
        assert_eq!(report.skipped, 0);
        assert_eq!(
            digest(&back),
            digest(&slot.lock()),
            "same tasks, same counts"
        );
        assert_eq!(back.get(&small).map(|t| t.requests_sent), Some(49));
        assert!(back.get(&ids[0]).is_some());

        // Changed behind the writer's back: rewritten, not appended to.
        std::fs::write(&path, b"junk").expect("write");
        slot.lock().update(&small, |t| t.requests_sent = 7);
        w.write(&slot);
        assert_eq!(counts(&w).0, 2);
        let bytes = std::fs::read(&path).expect("read");
        let (back, report) = super::TaskBook::from_jsonl_bytes(&bytes);
        assert_eq!((report.skipped, report.superseded), (0, 0), "compacted");
        assert_eq!(digest(&back), digest(&slot.lock()));

        // Clear finished compacts too.
        slot.lock()
            .update(&small, |t| t.state = hexe_core::scanner::TaskState::Clean);
        slot.lock().clear_finished();
        w.write(&slot);
        assert_eq!(counts(&w).0, 3);
    }

    /// The compaction rule: a rewrite once the appended bytes outgrow the
    /// rewritten file (or [`super::COMPACT_MIN`]), or past the file cap.
    #[test]
    fn appends_compact_once_they_outgrow_the_file() {
        let mut fs = super::FileState::default();
        assert!(fs.wants_rewrite(1), "unknown length");
        fs.adopt(Some(10 << 20));
        assert!(!fs.wants_rewrite(1 << 20));
        fs.appended = 10 << 20;
        assert!(fs.wants_rewrite(1), "appended as much as the file");
        fs.adopt(Some(1 << 10));
        fs.appended = super::COMPACT_MIN - 10;
        assert!(!fs.wants_rewrite(5), "small files compact at COMPACT_MIN");
        assert!(fs.wants_rewrite(20));
        fs.adopt(Some(hexe_core::scanner::task::MAX_FILE - 5));
        assert!(fs.wants_rewrite(10), "never past the file cap");
    }

    // --- SC2 (plan §15): the issue book's write cap and lock ---------------

    /// A slot (persisted under `dir`) whose issue book holds `n` distinct
    /// flaws with 4 KiB payloads: its uncapped JSON Lines exceed
    /// [`hexe_core::scanner::MAX_BOOK_FILE`].
    fn big_slot(dir: &std::path::Path, n: usize) -> (TaskSlot, Check) {
        let slot = TaskSlot::new(Some(dir.join("tasks.jsonl")));
        if let Some(w) = &slot.writer {
            w.issues_writable.store(true, Ordering::Release);
        }
        let check = hexe_core::scanner::CheckRegistry::builtin()
            .expect("registry")
            .get("reflected-input")
            .cloned()
            .expect("reflected-input");
        {
            let mut book = slot.issues();
            for i in 0..n {
                book.record(&check, &book_target(i), &book_issue(i));
            }
        }
        (slot, check)
    }

    fn book_target(i: usize) -> InsertionTarget {
        InsertionTarget::template(
            Target::new(Scheme::Https, "shop.test", 443),
            HttpMessage::request(
                format!("GET /p/a{i} HTTP/1.1\r\nHost: shop.test\r\n\r\n").into_bytes(),
            ),
        )
    }

    fn book_issue(i: usize) -> hexe_core::scanner::Issue {
        let payload = vec![b'p'; 4096];
        hexe_core::scanner::Issue {
            check_id: "reflected-input".into(),
            name: "Reflected input".into(),
            severity: hexe_core::findings::Severity::Low,
            tags: Vec::new(),
            confidence: 0.7,
            insertion: hexe_core::insertion::Context::PathSegment,
            payload: hexe_core::matcher::PayloadView::transformed(payload.clone(), payload),
            hit: hexe_core::matcher::HitRecord::empty(
                hexe_core::matcher::MatcherId::new("reflect"),
                0.7,
            ),
            origin_ref: format!("scan/{i}"),
            info: Arc::new(hexe_core::scanner::CheckInfo::default()),
            oast: Vec::new(),
        }
    }

    /// SC2 / plan §15: a book that would exceed the read cap is capped (or
    /// rotated) when it is written, so the next load reads it instead of
    /// setting it aside.
    #[test]
    fn an_oversized_issue_book_is_written_within_the_read_cap() {
        let dir = tempfile::tempdir().expect("dir");
        let (slot, _) = big_slot(dir.path(), 2_600);
        slot.issues_dirty.store(true, Ordering::Release);
        let writer = slot.writer.clone().expect("writer");
        writer.write_issues(&slot);
        let path = issues_path(&writer.path);
        let len = std::fs::metadata(&path)
            .expect("issues.jsonl written")
            .len();
        assert!(
            len <= hexe_core::scanner::MAX_BOOK_FILE,
            "write cap: issues.jsonl is {len} bytes, the reader refuses more than {}",
            hexe_core::scanner::MAX_BOOK_FILE
        );
        let (back, ok) = read_issue_book(&path);
        assert!(ok, "write cap: the written book was quarantined on reload");
        assert!(!back.is_empty(), "write cap: the reloaded book is empty");
        assert!(path.exists(), "write cap: the book was set aside");
    }

    /// SC2 / plan §15: `write_issues` snapshots the book and serialises it
    /// outside the lock `record_issues` takes, so a slow write never
    /// delays recording an issue (which runs on an async task).
    #[test]
    fn a_slow_issue_write_does_not_block_record_issues() {
        let dir = tempfile::tempdir().expect("dir");
        let (slot, check) = big_slot(dir.path(), 2_000);
        // How long serialising the book takes on this machine.
        let copy = slot.issue_book();
        let t = std::time::Instant::now();
        let text = copy.to_jsonl();
        let serialise = t.elapsed();
        drop((copy, text));
        assert!(
            serialise >= Duration::from_millis(20),
            "HARNESS ERROR: serialising took only {serialise:?}; the book is too small"
        );

        slot.issues_dirty.store(true, Ordering::Release);
        let writer = slot.writer.clone().expect("writer");
        let (w, s) = (writer.clone(), slot.clone());
        let handle = std::thread::spawn(move || w.write_issues(&s));
        // The writer is now well inside its serialisation.
        std::thread::sleep(serialise / 5);
        let issue = book_issue(99_999);
        let report = hexe_core::scanner::RunReport {
            check_id: "reflected-input".into(),
            verdict: hexe_core::scanner::Verdict::Matched(Box::new(issue)),
            requests_sent: 1,
            transactions: Vec::new(),
            calibrated: false,
            more_issues: Vec::new(),
        };
        let t = std::time::Instant::now();
        slot.record_issues(&check, &book_target(99_999), &report);
        let waited = t.elapsed();
        let _ = handle.join();
        assert!(
            waited < serialise / 2,
            "lock: record_issues waited {waited:?} behind a {serialise:?} serialisation of the \
             issue book (serialise outside the lock)"
        );
    }
}
