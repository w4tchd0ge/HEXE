//! AP6 §14: project memory in the engine — the facade's four typed tools
//! (`memory_list`, `memory_read` for every role; `memory_write`,
//! `memory_delete` for the main thread only), the `on` / `review` modes,
//! the write limits, and the operator's own methods (view, versions,
//! revert, delete, wipe, accept or discard a proposal).
//!
//! Every file operation is [`hexe_core::apprentice::memory::MemoryDir`]
//! (slugged names, no symlink followed, caps before writing, versions kept)
//! on the blocking pool; nothing here runs on the UI thread. Memory files
//! hold what the agent wrote, **not scrubbed** (user decision).

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::{Duration, Instant};

use hexe_core::apprentice::driver::thread::MemoryLine;
use hexe_core::apprentice::handoff::{HandoffDraft, MemoryPayload, Payload};
use hexe_core::apprentice::memory::{
    self, FileInfo, MemoryDir, MemoryError, ReadOut, VersionInfo, WriteOut, Writer,
};
use hexe_core::apprentice::tools::{
    MemoryDeleteArgs, MemoryListing, MemoryReadArgs, MemoryReceipt, MemoryWriteArgs, ToolError,
};
use hexe_core::apprentice::{HandoffState, MemoryMode, Role};

use super::{notify_changed, record, ApprenticeApi, ApprenticeNotice, EngineApprenticeTools};
use crate::engine::notice::{EngineNotice, RequestId};

/// Most open `review` proposals (a looping model cannot pile them up).
pub const MAX_PROPOSALS: usize = 8;

/// Changed lines a proposal keeps for its card and the memory view (the
/// rest is counted: `… N more lines`).
pub const PROPOSAL_PREVIEW_LINES: usize = 200;

/// A `review` proposal waiting for the operator (session only: after a
/// restart its handoff reads `expired`).
struct Proposal {
    name: String,
    /// `None`: a delete. The same `Arc` the view shows, so what is shown is
    /// what Accept writes.
    content: Option<Arc<str>>,
    base: Option<String>,
    view: ProposalView,
    /// Who proposed it (`main` or `observer`): an accepted write keeps it.
    writer: Writer,
}

/// A `review` proposal as the operator sees it (the Memory card's diff and
/// the lens memory view's whole text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalView {
    /// The Memory handoff's id.
    pub id: u64,
    /// The file (`auth.md`).
    pub file: String,
    /// The whole proposed text (`None`: a delete): exactly the bytes Accept
    /// writes. Raw: the view escapes it.
    pub content: Option<Arc<str>>,
    /// The changed lines, bounded ([`PROPOSAL_PREVIEW_LINES`]).
    pub preview: Arc<memory::DiffPreview>,
    /// What the operator saw: [`proposal_digest`]. Accept must name it.
    pub digest: String,
}

/// The digest Accept must name: the proposed text's version id, or
/// `delete:<base>` for a delete.
pub fn proposal_digest(content: Option<&str>, base: Option<&str>) -> String {
    match content {
        Some(c) => memory::version_of(c.as_bytes()),
        None => format!("delete:{}", base.unwrap_or_default()),
    }
}

/// The slot's memory state.
pub(crate) struct MemoryShared {
    dir: Option<MemoryDir>,
    hour: StdMutex<VecDeque<Instant>>,
    /// The observer's own hourly writes (QA-2156).
    observer_hour: StdMutex<VecDeque<Instant>>,
    proposals: StdMutex<HashMap<u64, Proposal>>,
    files: StdMutex<Arc<[FileInfo]>>,
}

impl MemoryShared {
    /// No file is listed or hashed here (QA-1959): with memory `off` (the
    /// default) nothing under `memory/` is touched; turning it on lists the
    /// files off the UI thread ([`ApprenticeApi::memory_refresh`]).
    pub(crate) fn new(apprentice_dir: Option<&Path>) -> Self {
        Self {
            dir: apprentice_dir.map(MemoryDir::new),
            hour: StdMutex::default(),
            observer_hour: StdMutex::default(),
            proposals: StdMutex::default(),
            files: StdMutex::new(Arc::from(Vec::new())),
        }
    }

    /// The open proposals, oldest first.
    fn proposal_views(&self) -> Arc<[ProposalView]> {
        let p = self
            .proposals
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut v: Vec<ProposalView> = p.values().map(|p| p.view.clone()).collect();
        v.sort_by_key(|p| p.id);
        Arc::from(v)
    }

    /// Takes every open proposal (memory turned `off`: they expire).
    fn take_proposals(&self) -> Vec<u64> {
        let mut p = self
            .proposals
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        p.drain().map(|(id, _)| id).collect()
    }

    pub(crate) fn dir(&self) -> Option<MemoryDir> {
        self.dir.clone()
    }

    fn set_files(&self, files: Vec<FileInfo>) {
        *self.files.lock().unwrap_or_else(PoisonError::into_inner) = Arc::from(files);
    }

    fn files(&self) -> Arc<[FileInfo]> {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn pending(&self) -> usize {
        self.proposals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Takes one write from the hourly budget (and, for the observer, from
    /// its own smaller one, QA-2156), or refuses.
    fn take_hourly(&self, observer: bool) -> Result<(), ToolError> {
        let now = Instant::now();
        let prune = |h: &mut VecDeque<Instant>| {
            while h
                .front()
                .is_some_and(|t| now.duration_since(*t) > Duration::from_secs(3600))
            {
                h.pop_front();
            }
        };
        let mut h = self.hour.lock().unwrap_or_else(PoisonError::into_inner);
        prune(&mut h);
        if h.len() >= memory::MAX_WRITES_PER_HOUR {
            return Err(ToolError::Unavailable(format!(
                "at most {} memory writes an hour · try later",
                memory::MAX_WRITES_PER_HOUR
            )));
        }
        if observer {
            let mut o = self
                .observer_hour
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            prune(&mut o);
            if o.len() >= memory::MAX_OBSERVER_WRITES_PER_HOUR {
                return Err(ToolError::Unavailable(format!(
                    "the observer writes memory at most {} times an hour · try later",
                    memory::MAX_OBSERVER_WRITES_PER_HOUR
                )));
            }
            o.push_back(now);
        }
        h.push_back(now);
        Ok(())
    }
}

/// Memory in the snapshot (the lens `memory` view, the chip's `mem`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryView {
    /// `[apprentice] memory`.
    pub mode: MemoryMode,
    /// The files, `MEMORY.md` first (at most 64).
    pub files: Arc<[FileInfo]>,
    /// Bytes over all files.
    pub total_bytes: u64,
    /// Open `review` proposals.
    pub pending: usize,
    /// The open proposals, oldest first (at most [`MAX_PROPOSALS`]).
    pub proposals: Arc<[ProposalView]>,
    /// There is a project to keep memory in.
    pub available: bool,
}

impl Default for MemoryView {
    fn default() -> Self {
        Self {
            mode: MemoryMode::Off,
            files: Arc::from(Vec::new()),
            total_bytes: 0,
            pending: 0,
            proposals: Arc::from(Vec::new()),
            available: false,
        }
    }
}

/// One memory file as the operator opens it (the answer to
/// [`ApprenticeApi::memory_open`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryFileView {
    /// The request.
    pub request: RequestId,
    /// The file.
    pub file: String,
    /// The version shown (`None`: the current file).
    pub seq: Option<u32>,
    /// Its text (raw: the view escapes it) or why it could not be read.
    pub text: Result<ReadOut, String>,
    /// The kept versions, newest first.
    pub versions: Vec<VersionInfo>,
}

fn tool_err(e: MemoryError) -> ToolError {
    match e {
        MemoryError::NotFound(_) => ToolError::NotFound(e.to_string()),
        MemoryError::Io(_) => ToolError::Unavailable(e.to_string()),
        other => ToolError::BadArgs(other.to_string()),
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, MemoryError> + Send + 'static,
) -> Result<T, MemoryError> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|_| Err(MemoryError::Io("the memory task failed".into())))
}

fn payload(out: &WriteOut, writer: &str) -> MemoryPayload {
    MemoryPayload {
        file: out.file.clone(),
        bytes_before: out.bytes_before,
        bytes_after: out.bytes_after,
        version: out.version.clone(),
        added: out.added,
        removed: out.removed,
        deleted: out.deleted,
        writer: writer.to_owned(),
    }
}

/// `memory_write MEMORY.md · +412 B −80 B · main`.
fn activity_detail(out: &WriteOut, by: &str) -> String {
    let before = out.bytes_before.unwrap_or(0);
    let (plus, minus) = if out.bytes_after >= before {
        (out.bytes_after - before, 0)
    } else {
        (0, before - out.bytes_after)
    };
    format!(
        "{} · +{plus} B −{minus} B · {} · {by}",
        out.file,
        if out.deleted { "deleted" } else { "written" }
    )
}

impl EngineApprenticeTools {
    fn memory_dir(&self) -> Result<MemoryDir, ToolError> {
        if !self.memory_mode.enabled() {
            return Err(ToolError::Unavailable("project memory is off".into()));
        }
        self.memory
            .dir()
            .ok_or_else(|| ToolError::Unavailable("no project is open".into()))
    }

    /// The main thread's gate for a write: role, the per-answer and hourly
    /// limits (checked before any I/O).
    fn may_write(&self) -> Result<MemoryDir, ToolError> {
        // Only the main thread and the observer write memory (user
        // decision 9/10); `call_tool` already refuses every other role.
        if !matches!(self.role, Role::Main | Role::Observer) {
            return Err(ToolError::Unavailable(
                "only the main thread and the observer write memory".into(),
            ));
        }
        let dir = self.memory_dir()?;
        let observer = self.role == Role::Observer;
        let per_answer = if observer {
            memory::MAX_OBSERVER_WRITES_PER_TURN
        } else {
            memory::MAX_WRITES_PER_ANSWER
        };
        if self.memory_writes.fetch_add(1, Ordering::SeqCst) >= per_answer {
            return Err(ToolError::Unavailable(format!(
                "at most {per_answer} memory write{} per {}",
                if per_answer == 1 { "" } else { "s" },
                if observer { "observer turn" } else { "answer" }
            )));
        }
        self.memory.take_hourly(observer)?;
        Ok(dir)
    }

    /// Who this facade writes memory as (`main` or `observer`).
    fn writer(&self) -> Writer {
        if self.role == Role::Observer {
            Writer::Observer
        } else {
            Writer::Main
        }
    }

    fn note_line(&self, file: &str, bytes: u64, what: &str) {
        if let Ok(mut l) = self.memory_lines.lock() {
            if l.len() < 16 {
                l.push(MemoryLine {
                    file: file.to_owned(),
                    bytes,
                    what: what.to_owned(),
                });
            }
        }
    }

    fn audit_memory(&self, kind: &str, detail: String, is_error: bool) {
        record(&self.audit.0, kind, detail, is_error);
        notify_changed(&self.audit.1);
    }

    pub(super) async fn mem_list(&self) -> Result<MemoryListing, ToolError> {
        let dir = self.memory_dir()?;
        let files = blocking(move || dir.list()).await.map_err(tool_err)?;
        Ok(MemoryListing { files })
    }

    pub(super) async fn mem_read(&self, a: MemoryReadArgs) -> Result<ReadOut, ToolError> {
        let dir = self.memory_dir()?;
        let cap = memory::MAX_FILE_BYTES;
        blocking(move || dir.read(&a.name, cap))
            .await
            .map_err(tool_err)
    }

    pub(super) async fn mem_write(&self, a: MemoryWriteArgs) -> Result<MemoryReceipt, ToolError> {
        // QA-2156: a write of the file's current bytes changes nothing: no
        // version kept, no card, no budget used (a model that rewrites
        // MEMORY.md each turn with the same text never rotates the kept
        // versions out).
        if matches!(self.role, Role::Main | Role::Observer) {
            if let Ok(dir) = self.memory_dir() {
                let (n, c) = (a.name.clone(), a.content.clone());
                let same = blocking(move || {
                    let cur = dir.read(&n, 0)?;
                    Ok((cur.version == memory::version_of(c.as_bytes())).then_some(cur))
                })
                .await;
                if let Ok(Some(cur)) = same {
                    return Ok(MemoryReceipt {
                        file: cur.file,
                        state: "unchanged".into(),
                        version: cur.version,
                        bytes_before: Some(cur.bytes),
                        bytes_after: cur.bytes,
                    });
                }
            }
        }
        let dir = self.may_write()?;
        let review = self.memory_mode == MemoryMode::Review;
        let (name, content, base) = (a.name, a.content, a.base_version);
        if review {
            let (n, c, b) = (name.clone(), content.clone(), base.clone());
            let (out, preview) = blocking(move || {
                let out = dir.check_write(&n, &c, b.as_deref())?;
                let old = dir.current_text(&n)?.unwrap_or_default();
                Ok((out, memory::diff_preview(&old, &c, PROPOSAL_PREVIEW_LINES)))
            })
            .await
            .map_err(|e| self.refused_write(&name, e))?;
            return self.propose(name, Some(Arc::from(content)), base, out, preview);
        }
        let (n, c, b) = (name.clone(), content, base);
        let writer = self.writer();
        let out = blocking(move || dir.write(&n, &c, b.as_deref(), writer))
            .await
            .map_err(|e| self.refused_write(&name, e))?;
        self.written(&out);
        Ok(MemoryReceipt {
            file: out.file,
            state: "written".into(),
            version: out.version,
            bytes_before: out.bytes_before,
            bytes_after: out.bytes_after,
        })
    }

    pub(super) async fn mem_delete(&self, a: MemoryDeleteArgs) -> Result<MemoryReceipt, ToolError> {
        let dir = self.may_write()?;
        let (name, base) = (a.name, a.base_version);
        if self.memory_mode == MemoryMode::Review {
            let (n, b) = (name.clone(), base.clone());
            let d2 = dir.clone();
            let current = blocking(move || d2.read(&n, memory::MAX_FILE_BYTES))
                .await
                .map_err(|e| self.refused_write(&name, e))?;
            if b.as_deref().is_some_and(|b| b.trim() != current.version) {
                return Err(self.refused_write(&name, MemoryError::Changed(current.file)));
            }
            let out = WriteOut {
                file: current.file.clone(),
                version: String::new(),
                bytes_before: Some(current.bytes),
                bytes_after: 0,
                added: 0,
                removed: u32::try_from(current.text.lines().count()).unwrap_or(u32::MAX),
                kept_version: None,
                deleted: true,
            };
            let preview = memory::diff_preview(&current.text, "", PROPOSAL_PREVIEW_LINES);
            return self.propose(name, None, Some(current.version), out, preview);
        }
        let n = name.clone();
        let writer = self.writer();
        let out = blocking(move || dir.delete(&n, base.as_deref(), writer))
            .await
            .map_err(|e| self.refused_write(&name, e))?;
        self.written(&out);
        Ok(MemoryReceipt {
            file: out.file,
            state: "deleted".into(),
            version: String::new(),
            bytes_before: out.bytes_before,
            bytes_after: 0,
        })
    }

    /// A refused write: one activity line and the thread's tool line say
    /// so; no card (§6: the model gets HEXE's reason).
    fn refused_write(&self, name: &str, e: MemoryError) -> ToolError {
        let shown = memory::slug(name).map_or_else(|_| "memory".to_owned(), |s| s.file_name());
        self.note_line(&shown, 0, "refused");
        self.audit_memory("memory_write", format!("{shown} · refused · {e}"), true);
        tool_err(e)
    }

    /// An `on`-mode write happened: the Memory handoff (no button applies
    /// anything), the activity line, the thread line, the file list.
    fn written(&self, out: &WriteOut) {
        let by = self.writer().as_str();
        self.record(HandoffDraft::new(
            Payload::Memory(payload(out, by)),
            if out.deleted {
                "memory_delete"
            } else {
                "memory_write"
            },
            true,
            activity_detail(out, by),
        ));
        self.note_line(
            &out.file,
            out.bytes_after,
            if out.deleted { "deleted" } else { "written" },
        );
        // QA-2172: no activity line of its own: the tool call's line (`ok`,
        // or `observer · ok`) is the write's one row, and the activity view
        // fills its detail from this handoff's `did` line.
        let me = self.clone_for_refresh();
        tokio::spawn(async move { me.refresh_files().await });
    }

    /// A `review` proposal: a needs-me Memory handoff; the file is unchanged
    /// until the operator accepts.
    fn propose(
        &self,
        name: String,
        content: Option<Arc<str>>,
        base: Option<String>,
        out: WriteOut,
        preview: memory::DiffPreview,
    ) -> Result<MemoryReceipt, ToolError> {
        if self.memory.pending() >= MAX_PROPOSALS {
            return Err(ToolError::Unavailable(format!(
                "{MAX_PROPOSALS} memory proposals already wait for the operator"
            )));
        }
        let by = self.writer().as_str();
        let id = self.record(
            HandoffDraft::new(
                Payload::Memory(payload(&out, by)),
                if out.deleted {
                    "memory_delete"
                } else {
                    "memory_write"
                },
                true,
                format!("{} · proposed · awaits your review · {by}", out.file),
            )
            .in_state(HandoffState::Proposed),
        );
        self.memory
            .proposals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                id,
                Proposal {
                    view: ProposalView {
                        id,
                        file: out.file.clone(),
                        content: content.clone(),
                        preview: Arc::new(preview),
                        digest: proposal_digest(content.as_deref(), base.as_deref()),
                    },
                    name,
                    content,
                    base,
                    writer: self.writer(),
                },
            );
        self.note_line(&out.file, out.bytes_after, "proposed");
        Ok(MemoryReceipt {
            file: out.file,
            state: "pending review".into(),
            version: String::new(),
            bytes_before: out.bytes_before,
            bytes_after: out.bytes_after,
        })
    }

    fn clone_for_refresh(&self) -> MemoryRefresh {
        MemoryRefresh {
            memory: self.memory.clone(),
            ui: self.audit.1.clone(),
        }
    }
}

/// What a background file-list refresh needs.
struct MemoryRefresh {
    memory: Arc<MemoryShared>,
    ui: crate::engine::notice::NoticeTx,
}

impl MemoryRefresh {
    async fn refresh_files(self) {
        if let Some(dir) = self.memory.dir() {
            if let Ok(files) = blocking(move || dir.list()).await {
                self.memory.set_files(files);
                notify_changed(&self.ui);
            }
        }
    }
}

/// The operator's memory methods (AP6 §14.5): view, versions, revert,
/// delete, wipe, accept or discard a proposal. **Only the TUI calls these,
/// from an `Action`; the facade has no path to them.**
impl ApprenticeApi<'_> {
    /// Memory in the snapshot.
    pub(super) fn memory_view(&self) -> MemoryView {
        let m = &self.slot().memory;
        let files = m.files();
        MemoryView {
            mode: self.memory_mode(),
            total_bytes: files.iter().map(|f| f.bytes).sum(),
            files,
            pending: m.pending(),
            proposals: m.proposal_views(),
            available: m.dir().is_some(),
        }
    }

    /// Memory turned `off` (QA-1957): every open proposal expires (Accept
    /// then refuses; nothing is written).
    pub(super) fn memory_expire_proposals(&self) {
        let ids = self.slot().memory.take_proposals();
        for id in &ids {
            self.slot()
                .handoffs
                .resolve_memory(*id, HandoffState::Expired);
        }
        if !ids.is_empty() {
            record(
                &self.slot().state,
                "memory_write",
                format!(
                    "memory turned off · {} proposal(s) expired · nothing was written",
                    ids.len()
                ),
                false,
            );
        }
    }

    /// `[apprentice] memory` as configured.
    pub fn memory_mode(&self) -> MemoryMode {
        self.driver_memory_mode()
    }

    fn refresher(&self) -> MemoryRefresh {
        MemoryRefresh {
            memory: self.slot().memory.clone(),
            ui: self.handle.inner.ui.clone(),
        }
    }

    /// Re-reads the file list off the UI thread.
    pub fn memory_refresh(&self) {
        let r = self.refresher();
        tokio::spawn(r.refresh_files());
    }

    /// Opens `file` (or its kept version `seq`) with its versions list;
    /// the answer arrives as [`ApprenticeNotice::MemoryFile`].
    pub fn memory_open(&self, file: String, seq: Option<u32>) -> RequestId {
        let request = self.handle.next_request();
        let dir = self.slot().memory.dir();
        let ui = self.handle.inner.ui.clone();
        tokio::spawn(async move {
            let Some(dir) = dir else {
                return;
            };
            let (f, d) = (file.clone(), dir.clone());
            let text = blocking(move || match seq {
                Some(s) => d.read_version(&f, s, memory::MAX_FILE_BYTES * 4),
                None => d.read(&f, memory::MAX_FILE_BYTES * 4),
            })
            .await
            .map_err(|e| e.to_string());
            let f = file.clone();
            let versions = blocking(move || dir.versions(&f)).await.unwrap_or_default();
            ui.deliver(EngineNotice::Apprentice(ApprenticeNotice::MemoryFile(
                Box::new(MemoryFileView {
                    request,
                    file,
                    seq,
                    text,
                    versions,
                }),
            )))
            .await;
        });
        request
    }

    fn operator_change(
        &self,
        what: &'static str,
        job: impl FnOnce(MemoryDir) -> Result<String, MemoryError> + Send + 'static,
    ) {
        let dir = self.slot().memory.dir();
        let state = self.slot().state.clone();
        let ui = self.handle.inner.ui.clone();
        let refresh = self.refresher();
        tokio::spawn(async move {
            let result = match dir {
                None => Err("no project is open".to_owned()),
                Some(d) => blocking(move || job(d)).await.map_err(|e| e.to_string()),
            };
            match &result {
                Ok(detail) => record(&state, "memory", format!("{detail} · operator"), false),
                Err(e) => record(&state, "memory", format!("{what} failed · {e}"), true),
            }
            refresh.refresh_files().await;
            ui.deliver(EngineNotice::Apprentice(ApprenticeNotice::MemoryDone {
                what,
                result,
            }))
            .await;
        });
    }

    /// Puts kept version `seq` of `file` back (byte-exact; the current text
    /// is kept as a version first).
    pub fn memory_revert(&self, file: String, seq: u32) {
        self.operator_change("revert", move |d| {
            d.revert(&file, seq)
                .map(|o| format!("{} reverted to version {seq}", o.file))
        });
    }

    /// Deletes `file` (its last version is kept).
    pub fn memory_delete(&self, file: String) {
        self.operator_change("delete", move |d| {
            d.delete(&file, None, Writer::Operator)
                .map(|o| format!("{} deleted", o.file))
        });
    }

    /// `Wipe Apprentice memory`: every file and version (the log stays).
    pub fn memory_wipe(&self) {
        self.operator_change("wipe", move |d| {
            d.wipe().map(|n| format!("memory wiped · {n} files"))
        });
    }

    /// Accepts a `review` proposal: the write happens now, with the version
    /// it was proposed against (a file changed since is not overwritten:
    /// the proposal reads `expired`). `shown` is the [`ProposalView::digest`]
    /// the operator saw: Accept writes exactly those bytes, and a proposal
    /// that is not the one shown (or no longer open, or memory is `off`) is
    /// refused with nothing written. Returns whether the write was started.
    pub fn accept_memory(&self, id: u64, shown: &str) -> bool {
        if !self.memory_mode().enabled() {
            return false;
        }
        let p = {
            let mut map = self
                .slot()
                .memory
                .proposals
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            match map.get(&id) {
                Some(p) if p.view.digest == shown => map.remove(&id),
                _ => None,
            }
        };
        let Some(p) = p else {
            return false;
        };
        let log = self.slot().handoffs.clone();
        let dir = self.slot().memory.dir();
        let state = self.slot().state.clone();
        let refresh = self.refresher();
        let ui = self.handle.inner.ui.clone();
        let w = p.writer;
        tokio::spawn(async move {
            let res = match dir {
                None => Err(MemoryError::Io("no project".into())),
                Some(d) => {
                    blocking(move || match p.content.as_deref() {
                        Some(c) => d.write(&p.name, c, p.base.as_deref(), w),
                        None => d.delete(&p.name, p.base.as_deref(), w),
                    })
                    .await
                }
            };
            match res {
                Ok(out) => {
                    log.resolve_memory(id, HandoffState::Accepted);
                    record(
                        &state,
                        "memory_write",
                        format!("{} · accepted by you", activity_detail(&out, w.as_str())),
                        false,
                    );
                }
                Err(e) => {
                    log.resolve_memory(id, HandoffState::Expired);
                    record(&state, "memory_write", format!("not applied · {e}"), true);
                }
            }
            refresh.refresh_files().await;
            notify_changed(&ui);
        });
        true
    }

    /// Discards a `review` proposal (nothing is written).
    pub(super) fn memory_discard(&self, id: u64) -> bool {
        let had = self
            .slot()
            .memory
            .proposals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id)
            .is_some();
        let ok = self
            .slot()
            .handoffs
            .resolve_memory(id, HandoffState::Discarded);
        notify_changed(&self.handle.inner.ui);
        had || ok
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// QA-1959: building the slot lists and hashes no memory file (memory
    /// is `off` until the config says otherwise).
    #[test]
    fn the_slot_lists_nothing_at_engine_start() {
        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path().join("apprentice");
        std::fs::create_dir_all(&app).unwrap();
        MemoryDir::new(&app)
            .write("memory", "kept", None, Writer::Operator)
            .unwrap();
        let m = MemoryShared::new(Some(&app));
        assert!(m.files().is_empty());
        assert!(m.proposal_views().is_empty());
    }
}
