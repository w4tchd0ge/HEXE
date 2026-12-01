//! Thread files (design note §16.5): one **main** thread and bounded **task**
//! threads, persisted as JSON lines under `<project>/apprentice/threads/`.
//!
//! ```text
//! threads/                      0700
//!   main.jsonl                  0600  the main thread
//!   task-3.jsonl                0600  one task thread
//!   main-20261119-140501.jsonl  0600  an archived main thread (never loaded)
//! ```
//!
//! **What these files hold, plainly:** the operator's prompts, the `about`
//! references and the model's final prose, which may quote target data
//! (hosts, paths, parameter values, tokens a tool result showed it). They are
//! **not scrubbed** (user decision, revision 2): they hold what was written.
//! They are protected like the traffic store: owner-only files in an
//! owner-only folder in the project directory. Tool results, selection
//! bytes, the system prompt and the memory block are **never** stored.
//!
//! One line per [`Record`]: a [`Header`] (the last one wins, so closing a
//! task is an append), an [`ExchangeRecord`] (written when an exchange
//! starts, as `answering`, and again when it ends: the last record per id
//! wins) or a [`TaskResultRecord`] (main only). Appends happen when an
//! exchange starts or ends; past the file's byte cap the file is compacted to
//! its newest half (the model only ever sees the last few exchanges; memory
//! is the long-term record).
//!
//! Loading is **hostile-safe**: names are only ever ones HEXE makes
//! ([`ThreadId`]: `main`, `task-<n>`), so a planted `../x.jsonl` or
//! `evil.jsonl` is never read; files are opened without following symlinks
//! and non-blocking (a FIFO cannot hang the load); a file over its cap is set
//! aside as `.bad`, a line over [`MAX_LINE`] or that does not parse is
//! skipped and counted, a header naming another thread refuses the file,
//! every field is clamped again, and an exchange that was still `answering`
//! loads as closed and incomplete. Nothing here panics on any input.
//!
//! Everything here blocks: callers run it on the blocking pool or a worker
//! thread, never the UI thread.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::apprentice::handoff::{clamp, MAX_ABOUT, MAX_NAME, MAX_PROMPT};
use crate::apprentice::memory::{sys::Dir, MemoryError};
use crate::project::fsutil;

/// The folder under `<project>/apprentice/`.
pub const THREADS_DIR: &str = "threads";
/// The record format version.
pub const FORMAT_VERSION: u32 = 1;
/// Longest line read (an exchange carries at most [`MAX_STORED_PROSE`] of
/// prose plus its prompt; the note's 64 KiB would refuse the configurable
/// 256 KiB answer).
pub const MAX_LINE: usize = 320 * 1024;
/// Most exchanges a main file keeps.
pub const MAIN_MAX_EXCHANGES: usize = 2000;
/// Largest main file.
pub const MAIN_MAX_BYTES: u64 = 8 * 1024 * 1024;
/// Most exchanges a task file keeps.
pub const TASK_MAX_EXCHANGES: usize = 200;
/// Largest task file.
pub const TASK_MAX_BYTES: u64 = 2 * 1024 * 1024;
/// Most task files kept (the oldest closed one goes first).
pub const MAX_TASK_FILES: usize = 32;
/// Most prose stored per exchange (the largest `answer_bytes`).
pub const MAX_STORED_PROSE: usize = 256 * 1024;
/// Most tool lines stored per exchange.
pub const MAX_TOOL_LINES: usize = 16;
/// Most handoff ids stored per exchange.
pub const MAX_HANDOFF_IDS: usize = 64;
/// Most memory-write lines stored per exchange.
pub const MAX_MEMORY_LINES: usize = 16;
/// Most `about` references stored per exchange.
pub const MAX_ABOUT_REFS: usize = 32;
/// Most characters of a task result main gets (§16.3).
pub const MAX_TASK_RESULT: usize = 2 * 1024;
/// Largest task number.
pub const MAX_TASK_NUMBER: u32 = 999_999;
/// Largest exchange id loaded (a session counts up from the largest one it
/// finds, so a forged `u64::MAX` would make every new exchange share one id;
/// QA-1954). Records naming a larger id are skipped.
pub const MAX_EXCHANGE_ID: u64 = 1 << 40;
/// The line an exchange that was still running when HEXE stopped loads with.
pub const CLOSED_MID_ANSWER: &str = "HEXE closed before the answer ended";

// ---------------------------------------------------------------------------
// Ids
// ---------------------------------------------------------------------------

/// A thread id HEXE makes: `main` or `task-<n>` (`1 ≤ n ≤`
/// [`MAX_TASK_NUMBER`]). It is the file stem, so a file name can never come
/// from model or file text.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ThreadId(String);

impl ThreadId {
    /// The main thread.
    pub fn main() -> Self {
        Self("main".into())
    }

    /// Task `n` (none for 0 or past [`MAX_TASK_NUMBER`]).
    pub fn task(n: u32) -> Option<Self> {
        (1..=MAX_TASK_NUMBER)
            .contains(&n)
            .then(|| Self(format!("task-{n}")))
    }

    /// Parses an id HEXE could have made (canonical spelling only: no
    /// leading zeros, no sign, nothing else).
    pub fn parse(s: &str) -> Option<Self> {
        if s == "main" {
            return Some(Self::main());
        }
        let digits = s.strip_prefix("task-")?;
        if digits.is_empty()
            || digits.len() > 6
            || digits.starts_with('0')
            || !digits.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        Self::task(digits.parse().ok()?)
    }

    /// The id text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this is the main thread.
    pub fn is_main(&self) -> bool {
        self.0 == "main"
    }

    /// The task number, for a task.
    pub fn task_number(&self) -> Option<u32> {
        self.0.strip_prefix("task-").and_then(|n| n.parse().ok())
    }

    /// The kind of thread this id names.
    pub fn kind(&self) -> ThreadKind {
        if self.is_main() {
            ThreadKind::Main
        } else {
            ThreadKind::Task
        }
    }

    /// The file name (`main.jsonl`, `task-3.jsonl`).
    pub fn file_name(&self) -> String {
        format!("{}.jsonl", self.0)
    }

    /// The id of a file name HEXE could have written, if it is one.
    pub fn from_file_name(name: &str) -> Option<Self> {
        Self::parse(name.strip_suffix(".jsonl")?)
    }

    /// The byte cap of this thread's file.
    pub fn max_bytes(&self) -> u64 {
        match self.kind() {
            ThreadKind::Main => MAIN_MAX_BYTES,
            ThreadKind::Task => TASK_MAX_BYTES,
        }
    }

    /// The exchange cap of this thread's file.
    pub fn max_exchanges(&self) -> usize {
        match self.kind() {
            ThreadKind::Main => MAIN_MAX_EXCHANGES,
            ThreadKind::Task => TASK_MAX_EXCHANGES,
        }
    }
}

impl TryFrom<String> for ThreadId {
    type Error = String;

    fn try_from(s: String) -> Result<Self, String> {
        Self::parse(&s).ok_or_else(|| "not a thread id".to_owned())
    }
}

impl From<ThreadId> for String {
    fn from(id: ThreadId) -> Self {
        id.0
    }
}

impl std::fmt::Display for ThreadId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Main or task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadKind {
    /// The one main thread.
    Main,
    /// A task thread.
    Task,
}

/// Who started a thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartedBy {
    /// The operator (main always; a task from the window or the lens).
    #[default]
    Operator,
    /// The main agent, through `task_start`.
    Agent,
}

// ---------------------------------------------------------------------------
// Records
// ---------------------------------------------------------------------------

/// A thread's header line (the last one in the file wins).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    /// [`FORMAT_VERSION`].
    pub v: u32,
    /// The thread's kind (must match the id).
    pub kind: ThreadKind,
    /// The thread's id (must match the file name).
    pub id: ThreadId,
    /// Its title (`main`, or the task's title).
    pub title: String,
    /// The references the thread is about.
    #[serde(default)]
    pub about: Vec<String>,
    /// When it was made (Unix milliseconds).
    pub created_unix_ms: u64,
    /// When it was closed (a task).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_unix_ms: Option<u64>,
    /// Who started it.
    #[serde(default)]
    pub started_by: StartedBy,
    /// The observer's cursor (main only, §15.2): the highest history row id
    /// its last *finished* turn read, so a restart does not read everything
    /// again. A cancelled or failed turn does not move it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observer_cursor: Option<i64>,
}

impl Header {
    /// A new header.
    pub fn new(id: ThreadId, title: &str, about: Vec<String>, started_by: StartedBy) -> Self {
        Self {
            v: FORMAT_VERSION,
            kind: id.kind(),
            id,
            title: clamp(title, MAX_NAME),
            about,
            created_unix_ms: now_ms(),
            closed_unix_ms: None,
            started_by,
            observer_cursor: None,
        }
    }

    fn clamp_fields(&mut self) {
        self.title = clamp(&self.title, MAX_NAME);
        clamp_about(&mut self.about);
    }
}

/// How an exchange ended, as stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordEnding {
    /// Still running when written (it loads as [`Self::Closed`]).
    Answering,
    /// The model answered.
    Done,
    /// Stopped by the operator: the line shown.
    Stopped(String),
    /// A model or transport failure: the line shown.
    Failed(String),
    /// The Apprentice was halted.
    Halted,
    /// HEXE quit or the project closed.
    Closed,
}

/// One tool call's line, as stored (never its result).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolRecord {
    /// The tool name as shown.
    pub name: String,
    /// False when refused or failed.
    pub ok: bool,
    /// The model got the result's summary.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub capped: bool,
    /// The replayable arguments (QA-2400, `convo::replay_args`): recipe
    /// steps and read filters only, re-checked when the thread is read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
}

/// One memory write an exchange made (name and size only, never content).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryLine {
    /// The file (`MEMORY.md`).
    pub file: String,
    /// Bytes after the write (0: deleted).
    pub bytes: u64,
    /// `written`, `proposed`, `deleted` or `refused`.
    pub what: String,
}

/// One exchange: what was asked, the final prose, one line per tool call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExchangeRecord {
    /// The exchange id (unique across threads; `Asked::exchange`).
    pub id: u64,
    /// When it was asked (Unix milliseconds).
    pub at_unix_ms: u64,
    /// The prompt (at most [`MAX_PROMPT`]).
    pub prompt: String,
    /// The `about` references.
    #[serde(default)]
    pub about: Vec<String>,
    /// The final prose (at most [`MAX_STORED_PROSE`]; partial when
    /// `incomplete`).
    #[serde(default)]
    pub prose: String,
    /// How it ended.
    pub ending: RecordEnding,
    /// It stopped while prose was streaming.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub incomplete: bool,
    /// One line per tool call (at most [`MAX_TOOL_LINES`]).
    #[serde(default)]
    pub tools: Vec<ToolRecord>,
    /// The handoffs it recorded (at most [`MAX_HANDOFF_IDS`]).
    #[serde(default)]
    pub handoffs: Vec<u64>,
    /// The memory writes it made (at most [`MAX_MEMORY_LINES`]).
    #[serde(default)]
    pub memory: Vec<MemoryLine>,
}

impl ExchangeRecord {
    fn clamp_fields(&mut self) {
        self.prompt = clamp(&self.prompt, MAX_PROMPT);
        clamp_about(&mut self.about);
        self.prose = clamp(&self.prose, MAX_STORED_PROSE);
        if let RecordEnding::Stopped(l) | RecordEnding::Failed(l) = &mut self.ending {
            *l = clamp(l, 512);
        }
        self.tools.truncate(MAX_TOOL_LINES);
        for t in &mut self.tools {
            t.name = clamp(&t.name, MAX_NAME);
        }
        self.handoffs.truncate(MAX_HANDOFF_IDS);
        self.memory.truncate(MAX_MEMORY_LINES);
        for m in &mut self.memory {
            m.file = clamp(&m.file, MAX_NAME);
            m.what = clamp(&m.what, 16);
        }
    }

    /// A record left `answering` by a HEXE that stopped: closed, incomplete.
    fn settle(&mut self) {
        if self.ending == RecordEnding::Answering {
            self.ending = RecordEnding::Closed;
            self.incomplete = true;
        }
    }
}

/// A task's result as main gets it (§16.3): one bounded line, data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskResultRecord {
    /// An id from the exchange counter (orders it among main's exchanges).
    pub id: u64,
    /// When (Unix milliseconds).
    pub at_unix_ms: u64,
    /// The task.
    pub task: ThreadId,
    /// Its title.
    pub title: String,
    /// How the task's answer ended (`done`, `stopped · …`).
    pub ending: String,
    /// The task's final prose, at most [`MAX_TASK_RESULT`] characters.
    pub summary: String,
}

impl TaskResultRecord {
    fn clamp_fields(&mut self) {
        self.title = clamp(&self.title, MAX_NAME);
        self.ending = clamp(&self.ending, 256);
        self.summary = clamp(&self.summary, MAX_TASK_RESULT);
    }
}

/// One line of a thread file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "t")]
pub enum Record {
    /// The header.
    Header(Header),
    /// An exchange.
    Exchange(ExchangeRecord),
    /// A task's result (main only).
    TaskResult(TaskResultRecord),
}

/// A thread item after loading, in id order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// An exchange.
    Exchange(ExchangeRecord),
    /// A task's result.
    TaskResult(TaskResultRecord),
}

impl Item {
    /// Its id.
    pub fn id(&self) -> u64 {
        match self {
            Self::Exchange(e) => e.id,
            Self::TaskResult(t) => t.id,
        }
    }

    fn record(&self) -> Record {
        match self {
            Self::Exchange(e) => Record::Exchange(e.clone()),
            Self::TaskResult(t) => Record::TaskResult(t.clone()),
        }
    }
}

/// One thread read from its file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedThread {
    /// Its header.
    pub header: Header,
    /// Its exchanges and task results, oldest first (at most the file's
    /// exchange cap).
    pub items: Vec<Item>,
    /// Lines skipped in it.
    pub skipped: usize,
}

/// Why a whole file was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// No readable header line.
    NoHeader,
    /// The header names another thread or kind.
    WrongId,
}

fn clamp_about(about: &mut Vec<String>) {
    about.truncate(MAX_ABOUT_REFS);
    for a in about.iter_mut() {
        *a = clamp(a, MAX_ABOUT);
    }
}

/// Decodes one file's bytes for thread `expect`. Bad lines are skipped and
/// counted; a missing header or one naming another thread refuses the file.
pub fn decode(bytes: &[u8], expect: &ThreadId) -> Result<LoadedThread, Refused> {
    let mut header: Option<Header> = None;
    let mut items: BTreeMap<u64, Item> = BTreeMap::new();
    let mut skipped = 0usize;
    let mut wrong_id = false;
    for line in bytes.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if line.len() > MAX_LINE {
            skipped += 1;
            continue;
        }
        let Ok(rec) = serde_json::from_slice::<Record>(line) else {
            skipped += 1;
            continue;
        };
        match rec {
            Record::Header(mut h) => {
                if h.id != *expect || h.kind != expect.kind() {
                    wrong_id = true;
                    skipped += 1;
                    continue;
                }
                h.clamp_fields();
                header = Some(h);
            }
            Record::Exchange(_) | Record::TaskResult(_) if rec_id(&rec) > MAX_EXCHANGE_ID => {
                skipped += 1;
                continue;
            }
            Record::Exchange(mut e) => {
                e.clamp_fields();
                e.settle();
                items.insert(e.id, Item::Exchange(e));
            }
            Record::TaskResult(mut t) => {
                if !expect.is_main() {
                    skipped += 1;
                    continue;
                }
                t.clamp_fields();
                items.insert(t.id, Item::TaskResult(t));
            }
        }
    }
    let Some(header) = header else {
        return Err(if wrong_id {
            Refused::WrongId
        } else {
            Refused::NoHeader
        });
    };
    let mut items: Vec<Item> = items.into_values().collect();
    let cap = expect.max_exchanges();
    if items.len() > cap {
        items.drain(..items.len() - cap);
    }
    Ok(LoadedThread {
        header,
        items,
        skipped,
    })
}

fn rec_id(rec: &Record) -> u64 {
    match rec {
        Record::Header(_) => 0,
        Record::Exchange(e) => e.id,
        Record::TaskResult(t) => t.id,
    }
}

/// One record as a line (with its `\n`).
pub fn encode(record: &Record) -> io::Result<Vec<u8>> {
    let mut line = serde_json::to_vec(record).map_err(io::Error::other)?;
    line.push(b'\n');
    Ok(line)
}

// ---------------------------------------------------------------------------
// The folder
// ---------------------------------------------------------------------------

/// What loading the folder found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadReport {
    /// Files loaded.
    pub loaded: usize,
    /// Lines skipped over all loaded files.
    pub skipped_lines: usize,
    /// Files refused (oversized, unreadable, a symlink, a wrong header) and
    /// set aside when they could be.
    pub refused_files: usize,
    /// Task files past [`MAX_TASK_FILES`] that were not loaded.
    pub extra_tasks: usize,
    /// The folder (or `apprentice/`) is a symlink or not a folder: nothing
    /// was read and nothing will be written.
    pub refused_dir: bool,
}

/// The `threads/` folder of one project.
#[derive(Debug, Clone)]
pub struct ThreadDir {
    dir: PathBuf,
}

impl ThreadDir {
    /// The folder `<apprentice_dir>/threads`.
    pub fn new(apprentice_dir: &Path) -> Self {
        Self {
            dir: apprentice_dir.join(THREADS_DIR),
        }
    }

    /// The folder's path.
    pub fn path(&self) -> &Path {
        &self.dir
    }

    /// Opens `apprentice/threads/` as directory descriptors (unix: `openat`
    /// with `O_NOFOLLOW | O_DIRECTORY` from the project folder, the memory
    /// folder's [`Dir`]), creating both 0700 when asked. A symlink at
    /// `apprentice/` or `threads/` is refused, also one swapped in after an
    /// earlier check (QA-1958): every file is then opened relative to the
    /// folder descriptor, never by path. `Ok(None)`: missing.
    fn open(&self, create: bool) -> io::Result<Option<Dir>> {
        let app = self.dir.parent().unwrap_or(Path::new("."));
        let project = app.parent().unwrap_or(Path::new("."));
        let name = app
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no apprentice folder"))?;
        if create && !project.exists() {
            // The operator's own project folder (it may be a symlink).
            fsutil::create_private_dir_all(project)?;
        }
        let Some(a) = Dir::open_root(project, name, create).map_err(dir_err)? else {
            return Ok(None);
        };
        a.child(THREADS_DIR, create).map_err(dir_err)
    }

    /// Loads every thread file HEXE could have written (blocking). Never
    /// panics; see the module docs for what is refused.
    pub fn load(&self) -> (Vec<LoadedThread>, LoadReport) {
        let mut report = LoadReport::default();
        let dir = match self.open(false) {
            Ok(Some(d)) => d,
            Ok(None) => return (Vec::new(), report),
            Err(_) => {
                report.refused_dir = true;
                return (Vec::new(), report);
            }
        };
        let Ok(names) = dir.names() else {
            return (Vec::new(), report);
        };
        let mut ids: Vec<ThreadId> = names
            .iter()
            .filter_map(|n| ThreadId::from_file_name(n))
            .collect();
        ids.sort_by_key(|id| id.task_number().unwrap_or(0));
        // Main first; the newest MAX_TASK_FILES tasks.
        let tasks = ids.iter().filter(|i| !i.is_main()).count();
        if tasks > MAX_TASK_FILES {
            report.extra_tasks = tasks - MAX_TASK_FILES;
            let mut drop = report.extra_tasks;
            ids.retain(|i| {
                if !i.is_main() && drop > 0 {
                    drop -= 1;
                    false
                } else {
                    true
                }
            });
        }
        let mut out = Vec::new();
        for id in ids {
            let name = id.file_name();
            match dir.read(&name, id.max_bytes()) {
                Ok(Some((bytes, _, _))) => match decode(&bytes, &id) {
                    Ok(t) => {
                        report.loaded += 1;
                        report.skipped_lines += t.skipped;
                        out.push(t);
                    }
                    Err(_) => {
                        report.refused_files += 1;
                        let _ = quarantine_in(&dir, &name);
                    }
                },
                Ok(None) => {}
                Err(MemoryError::TooLarge { .. }) => {
                    report.refused_files += 1;
                    let _ = quarantine_in(&dir, &name);
                }
                Err(_) => {
                    // A symlink, a FIFO, a folder: refused, left alone (a
                    // symlink is never followed, so nothing is read).
                    report.refused_files += 1;
                }
            }
        }
        (out, report)
    }

    /// Appends `records` to thread `header.id`'s file, writing `header`
    /// first when the file is new or empty (blocking; 0600, no symlink
    /// followed, never through a hard link). Compacts the file to its newest
    /// half once it passes its cap or `compact` is set. Returns the file's
    /// size afterwards.
    pub fn append(&self, header: &Header, records: &[Record], compact: bool) -> io::Result<u64> {
        let dir = self
            .open(true)?
            .ok_or_else(|| io::Error::other("cannot create the threads folder"))?;
        let name = header.id.file_name();
        let mut buf = Vec::new();
        if dir.size(&name).map_err(dir_err)?.unwrap_or(0) == 0 {
            buf.extend(encode(&Record::Header(header.clone()))?);
        }
        for r in records {
            let line = encode(r)?;
            if line.len() > MAX_LINE {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "a thread record is over the line cap",
                ));
            }
            buf.extend(line);
        }
        let len = dir.append(&name, &buf).map_err(dir_err)?;
        if compact || len > header.id.max_bytes() {
            return self.compact_in(&dir, header);
        }
        Ok(len)
    }

    /// Rewrites thread `header.id`'s file with `header` and its newest items
    /// that fit half its cap (and at most its exchange cap), atomically.
    pub fn compact(&self, header: &Header) -> io::Result<u64> {
        let dir = self
            .open(true)?
            .ok_or_else(|| io::Error::other("cannot create the threads folder"))?;
        self.compact_in(&dir, header)
    }

    fn compact_in(&self, dir: &Dir, header: &Header) -> io::Result<u64> {
        let id = &header.id;
        let name = id.file_name();
        // Appends may have gone past the cap by a few lines.
        let read_cap = id.max_bytes().saturating_add(4 * MAX_LINE as u64);
        let items = match dir.read(&name, read_cap) {
            Ok(Some((bytes, _, _))) => decode(&bytes, id).map(|t| t.items).unwrap_or_default(),
            _ => Vec::new(),
        };
        let budget = id.max_bytes() / 2;
        let mut lines: Vec<Vec<u8>> = Vec::new();
        let mut used = encode(&Record::Header(header.clone()))?.len() as u64;
        for item in items.iter().rev().take(id.max_exchanges() / 2) {
            let line = encode(&item.record())?;
            if used + line.len() as u64 > budget {
                break;
            }
            used += line.len() as u64;
            lines.push(line);
        }
        lines.reverse();
        let mut out = encode(&Record::Header(header.clone()))?;
        for l in lines {
            out.extend(l);
        }
        dir.write_replace(&name, &out).map_err(dir_err)?;
        Ok(out.len() as u64)
    }

    /// Deletes thread `id`'s file (a missing one is fine; a symlink there is
    /// removed itself, never its target).
    pub fn delete(&self, id: &ThreadId) -> io::Result<()> {
        let Some(dir) = self.open(false)? else {
            return Ok(());
        };
        let name = id.file_name();
        if !dir.exists(&name).map_err(dir_err)? {
            return Ok(());
        }
        dir.remove(&name).map_err(dir_err)
    }

    /// Moves `main.jsonl` aside as `main-<stamp>.jsonl` (or the next free
    /// `main-<stamp>-N.jsonl`); returns the new name, `None` when there was
    /// no main file. `stamp` is HEXE's `YYYYMMDD-HHMMSS`.
    pub fn archive_main(&self, stamp: &str) -> io::Result<Option<String>> {
        let Some(dir) = self.open(false)? else {
            return Ok(None);
        };
        let from = ThreadId::main().file_name();
        if !dir.exists(&from).map_err(dir_err)? {
            return Ok(None);
        }
        let stamp: String = stamp
            .chars()
            .filter(|c| c.is_ascii_digit() || *c == '-')
            .take(32)
            .collect();
        for n in 0..100u32 {
            let name = if n == 0 {
                format!("main-{stamp}.jsonl")
            } else {
                format!("main-{stamp}-{n}.jsonl")
            };
            if dir.exists(&name).map_err(dir_err)? {
                continue;
            }
            dir.rename(&from, &name).map_err(dir_err)?;
            return Ok(Some(name));
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "too many archived main threads with this time",
        ))
    }
}

/// A folder error in `io` terms: a symlink or special entry is
/// `InvalidInput`, named for the threads folder.
fn dir_err(e: MemoryError) -> io::Error {
    match e {
        MemoryError::Unsafe(_) => io::Error::new(
            io::ErrorKind::InvalidInput,
            "a symlink or special file is in the threads folder",
        ),
        other => io::Error::other(other.to_string()),
    }
}

/// Moves an unusable thread file aside to `<name>.bad` (or the next free
/// `<name>.bad.N`) inside the open folder, like `fsutil::quarantine`.
fn quarantine_in(dir: &Dir, name: &str) -> io::Result<String> {
    for n in 0..100u32 {
        let bad = if n == 0 {
            format!("{name}.bad")
        } else {
            format!("{name}.bad.{n}")
        };
        if dir.exists(&bad).map_err(dir_err)? {
            continue;
        }
        dir.rename(name, &bad).map_err(dir_err)?;
        return Ok(bad);
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "too many .bad files",
    ))
}

/// Reads at most `max` bytes of the regular file at `path` **without
/// following a symlink** (unix: `O_NOFOLLOW`; a symlink is an error) and
/// non-blocking (a FIFO cannot hang the caller).
pub fn read_nofollow(path: &Path, max: u64) -> Result<Vec<u8>, fsutil::ReadError> {
    use std::io::Read;
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => return Err(fsutil::ReadError::NotAFile),
        Ok(_) => {}
        Err(e) => return Err(e.into()),
    }
    let mut o = fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let flags = rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOFOLLOW;
        o.custom_flags(flags.bits() as i32);
    }
    let file = o.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(fsutil::ReadError::NotAFile);
    }
    if meta.len() > max {
        return Err(fsutil::ReadError::TooLarge(meta.len()));
    }
    let mut buf = Vec::new();
    file.take(max.saturating_add(1)).read_to_end(&mut buf)?;
    if buf.len() as u64 > max {
        return Err(fsutil::ReadError::TooLarge(buf.len() as u64));
    }
    Ok(buf)
}

/// Now, in Unix milliseconds.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
#[path = "thread_tests.rs"]
mod tests;
