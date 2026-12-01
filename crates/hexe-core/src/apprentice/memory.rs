//! Project memory (design note §14): a small folder the Apprentice owns.
//!
//! ```text
//! <project>/apprentice/            0700
//!   memory/                        0700
//!     MEMORY.md                    0600  the index: the engagement summary
//!     auth.md  api-cart.md         0600  topic files
//!     .versions/<stem>/<seq>.md    0600  previous versions (10 per file)
//!     log.jsonl                    0600  one line per write: who, which, hashes, size
//! ```
//!
//! **The model never chooses a path.** It passes a *name*; [`slug`] turns it
//! into a file name of `[a-z0-9-]` plus a fixed `.md` (`memory` is the fixed
//! index `MEMORY.md`), refusing what cannot be one (empty, too long, control
//! characters, reserved names). No separator survives, so every file is
//! directly inside `memory/`.
//!
//! **No symlink is followed.** On unix the folder chain is opened as
//! directory descriptors (`openat` with `O_NOFOLLOW | O_DIRECTORY` from the
//! project folder) and every file relative to them with `O_NOFOLLOW |
//! O_NONBLOCK`; a symlink anywhere (`apprentice/`, `memory/`, a file) is
//! refused, a FIFO or device is refused without blocking. Writes go to a
//! fresh `0600` temporary name, are synced, then renamed over the old file
//! (or hard-linked for a new one, so a write never replaces a file it did not
//! mean to). Elsewhere the same checks run on paths (`symlink_metadata`).
//!
//! **Caps before allocation and before writing** ([`MAX_INDEX_BYTES`],
//! [`MAX_FILE_BYTES`], [`MAX_FILES`], [`MAX_TOTAL_BYTES`]); a refused write
//! leaves the old file byte-identical. **No lost update:** a write of an
//! existing file must name the version it read (`base_version`, a short
//! content hash), otherwise `changed since you read it`. Every write keeps
//! the previous version ([`MAX_VERSIONS`] per file, [`MAX_VERSIONS_BYTES`] in
//! all, oldest dropped).
//!
//! **What these files hold, plainly:** what the agent wrote, which may quote
//! target data and secrets (auth and cookie values, JWTs) — they are **not
//! scrubbed** (user decision, revision 2). With a remote model endpoint
//! `MEMORY.md` is uploaded with every prompt.
//!
//! Everything here blocks: callers run it on the blocking pool.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The memory folder under `<project>/apprentice/`.
pub const MEMORY_DIR: &str = "memory";
/// The fixed index file.
pub const INDEX_FILE: &str = "MEMORY.md";
/// The name that maps to [`INDEX_FILE`].
pub const INDEX_STEM: &str = "memory";
/// The versions folder inside `memory/` (a dot name: never a slug).
pub const VERSIONS_DIR: &str = ".versions";
/// The write log inside `memory/`.
pub const LOG_FILE: &str = "log.jsonl";
/// Largest `MEMORY.md`.
pub const MAX_INDEX_BYTES: usize = 32 * 1024;
/// Largest other file.
pub const MAX_FILE_BYTES: usize = 64 * 1024;
/// Most files (excluding versions).
pub const MAX_FILES: usize = 64;
/// Most bytes over all current files.
pub const MAX_TOTAL_BYTES: u64 = 1024 * 1024;
/// Versions kept per file.
pub const MAX_VERSIONS: usize = 10;
/// Most bytes over all kept versions.
pub const MAX_VERSIONS_BYTES: u64 = 4 * 1024 * 1024;
/// Most kept version files over all files (a model writing empty files
/// under ever new names cannot grow the versions folder without bound: the
/// byte cap alone does not count empty versions, QA-1951).
pub const MAX_VERSION_FILES: usize = MAX_FILES * MAX_VERSIONS;
/// Lines the write log keeps (rewritten from the newest half past this).
pub const MAX_LOG_LINES: usize = 2000;
/// Writes per answer (stops a looping model churning the versions).
pub const MAX_WRITES_PER_ANSWER: usize = 8;
/// Writes per hour.
pub const MAX_WRITES_PER_HOUR: usize = 60;
/// Memory writes one observer turn may make (QA-2156): a poisoned row can
/// change a file at most once a turn, so the kept versions show it.
pub const MAX_OBSERVER_WRITES_PER_TURN: usize = 1;
/// Memory writes the observer may make an hour (QA-2156), out of
/// [`MAX_WRITES_PER_HOUR`]: it never rotates every kept version out in an
/// hour, nor uses up the main thread's budget.
pub const MAX_OBSERVER_WRITES_PER_HOUR: usize = 6;
/// Longest slug.
pub const MAX_SLUG: usize = 48;
/// Longest name accepted before slugging.
pub const MAX_RAW_NAME: usize = 256;
/// Characters of a version id (a SHA-256 prefix, hex).
pub const VERSION_LEN: usize = 12;

/// Names refused as stems: HEXE's own files and Windows device names.
const RESERVED: &[&str] = &[
    "log", "versions", "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6",
    "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Why a memory operation was refused, in HEXE's words (the model gets
/// [`Display`](std::fmt::Display); no path ever appears in it).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MemoryError {
    /// The name cannot be a memory file name.
    #[error("bad name · {0}")]
    BadName(String),
    /// The content is over the file's cap.
    #[error("{file} would be {bytes} B · at most {max} B")]
    TooLarge {
        /// The file.
        file: String,
        /// Its size.
        bytes: usize,
        /// The cap.
        max: usize,
    },
    /// [`MAX_FILES`] files exist already.
    #[error("memory is full · at most {MAX_FILES} files")]
    TooMany,
    /// [`MAX_TOTAL_BYTES`] would be passed.
    #[error("memory is full · at most {} KiB in all", MAX_TOTAL_BYTES / 1024)]
    Full,
    /// The file changed since the version the caller read.
    #[error("{0} changed since you read it · read it again")]
    Changed(String),
    /// An existing file was written without the version read.
    #[error("{0} exists · read it and pass its version as base_version")]
    NeedsBase(String),
    /// No such file (or version).
    #[error("no memory file {0}")]
    NotFound(String),
    /// A symlink, FIFO, device or folder where a memory file or folder
    /// should be: refused, never followed.
    #[error("refused · {0}")]
    Unsafe(String),
    /// A write limit (per answer, per hour).
    #[error("{0}")]
    Limit(String),
    /// Any other I/O failure.
    #[error("memory unavailable · {0}")]
    Io(String),
}

impl From<io::Error> for MemoryError {
    fn from(e: io::Error) -> Self {
        Self::Io(crate::project::fsutil::io_reason(&e))
    }
}

/// A memory file name HEXE made from the caller's name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Slug {
    stem: String,
}

impl Slug {
    /// The stem (`memory`, `auth`).
    pub fn stem(&self) -> &str {
        &self.stem
    }

    /// The file name (`MEMORY.md`, `auth.md`).
    pub fn file_name(&self) -> String {
        if self.is_index() {
            INDEX_FILE.to_owned()
        } else {
            format!("{}.md", self.stem)
        }
    }

    /// Whether this is the index.
    pub fn is_index(&self) -> bool {
        self.stem == INDEX_STEM
    }

    /// The file's size cap.
    pub fn cap(&self) -> usize {
        if self.is_index() {
            MAX_INDEX_BYTES
        } else {
            MAX_FILE_BYTES
        }
    }

    /// The slug of a file name found in the folder, if HEXE could have
    /// made it (`MEMORY.md`, `[a-z0-9-]{1,48}.md`).
    pub fn from_file_name(name: &str) -> Option<Self> {
        if name == INDEX_FILE {
            return Some(Self {
                stem: INDEX_STEM.into(),
            });
        }
        let stem = name.strip_suffix(".md")?;
        let ok = !stem.is_empty()
            && stem.len() <= MAX_SLUG
            && stem
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !stem.starts_with('-')
            && !stem.ends_with('-')
            && !stem.contains("--")
            && stem != INDEX_STEM
            && !RESERVED.contains(&stem);
        ok.then(|| Self { stem: stem.into() })
    }
}

/// The file a caller's `name` maps to (§14.2): lower-cased; one trailing
/// `.md` dropped; every byte outside `[a-z0-9]` becomes `-`, runs collapse,
/// ends trimmed; `memory` is [`INDEX_FILE`]. Refused: an empty result, more
/// than [`MAX_SLUG`] bytes (or [`MAX_RAW_NAME`] before slugging), control
/// characters (NUL included) and reserved names.
pub fn slug(name: &str) -> Result<Slug, MemoryError> {
    if name.len() > MAX_RAW_NAME {
        return Err(MemoryError::BadName(format!(
            "longer than {MAX_RAW_NAME} bytes"
        )));
    }
    if name.chars().any(super::tools::hidden_char) {
        return Err(MemoryError::BadName(
            "control, bidi or zero-width characters".into(),
        ));
    }
    let lower = name.trim().to_ascii_lowercase();
    let base = lower.strip_suffix(".md").unwrap_or(&lower);
    let mut stem = String::new();
    for b in base.bytes() {
        if b.is_ascii_lowercase() || b.is_ascii_digit() {
            stem.push(char::from(b));
        } else if !stem.ends_with('-') {
            stem.push('-');
        }
    }
    let stem = stem.trim_matches('-');
    if stem.is_empty() {
        return Err(MemoryError::BadName(
            "nothing is left of it · use letters and digits".into(),
        ));
    }
    if stem.len() > MAX_SLUG {
        return Err(MemoryError::BadName(format!(
            "longer than {MAX_SLUG} characters"
        )));
    }
    if RESERVED.contains(&stem) {
        return Err(MemoryError::BadName(format!("`{stem}` is reserved")));
    }
    Ok(Slug { stem: stem.into() })
}

/// A short content hash: the version id of a file's bytes.
pub fn version_of(bytes: &[u8]) -> String {
    let d = Sha256::digest(bytes);
    let mut out = String::with_capacity(VERSION_LEN);
    for b in d.iter().take(VERSION_LEN / 2) {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Lines added and removed between `old` and `new` (a multiset count: a
/// summary, not a patch).
pub fn diff_summary(old: &str, new: &str) -> (u32, u32) {
    let mut counts: HashMap<&str, i64> = HashMap::new();
    for l in old.lines() {
        *counts.entry(l).or_default() += 1;
    }
    for l in new.lines() {
        *counts.entry(l).or_default() -= 1;
    }
    let (mut added, mut removed) = (0u32, 0u32);
    for v in counts.values() {
        let n = u32::try_from(v.unsigned_abs()).unwrap_or(u32::MAX);
        if *v < 0 {
            added = added.saturating_add(n);
        } else {
            removed = removed.saturating_add(n);
        }
    }
    (added, removed)
}

/// Changed lines a [`diff_preview`] keeps at most (the rest is counted).
pub const MAX_PREVIEW_LINES: usize = 200;
/// Bytes of one previewed line kept at most (cut at a character boundary).
pub const MAX_PREVIEW_LINE_BYTES: usize = 512;

/// One changed line of a preview (raw text: the caller escapes it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    /// Added (`+`) or removed (`−`).
    pub added: bool,
    /// The line, at most [`MAX_PREVIEW_LINE_BYTES`].
    pub text: String,
    /// The line was longer and is cut.
    pub cut: bool,
}

/// The changed lines between two texts, bounded: the same multiset count as
/// [`diff_summary`] (so `lines.len() + more == added + removed`), removed
/// lines first in the old order, then added lines in the new order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiffPreview {
    /// The kept lines (at most `max`).
    pub lines: Vec<DiffLine>,
    /// Changed lines not kept.
    pub more: usize,
}

/// The bounded line preview of `old` → `new` (at most `max` lines kept,
/// capped at [`MAX_PREVIEW_LINES`]).
pub fn diff_preview(old: &str, new: &str, max: usize) -> DiffPreview {
    let max = max.min(MAX_PREVIEW_LINES);
    let mut in_new: HashMap<&str, usize> = HashMap::new();
    for l in new.lines() {
        *in_new.entry(l).or_default() += 1;
    }
    let mut in_old: HashMap<&str, usize> = HashMap::new();
    let mut out = DiffPreview::default();
    let push = |out: &mut DiffPreview, added: bool, l: &str| {
        if out.lines.len() >= max {
            out.more += 1;
            return;
        }
        let mut end = l.len().min(MAX_PREVIEW_LINE_BYTES);
        while end > 0 && !l.is_char_boundary(end) {
            end -= 1;
        }
        out.lines.push(DiffLine {
            added,
            text: l.get(..end).unwrap_or_default().to_owned(),
            cut: end < l.len(),
        });
    };
    for l in old.lines() {
        match in_new.get_mut(l) {
            Some(n) if *n > 0 => {
                *n -= 1;
                *in_old.entry(l).or_default() += 1;
            }
            _ => push(&mut out, false, l),
        }
    }
    for l in new.lines() {
        match in_old.get_mut(l) {
            Some(n) if *n > 0 => *n -= 1,
            _ => push(&mut out, true, l),
        }
    }
    out
}

/// Who wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Writer {
    /// The main thread of the built-in driver.
    Main,
    /// The operator (a revert, an accepted proposal is still `main`).
    Operator,
    /// The built-in driver's live-traffic observer (§15).
    Observer,
}

impl Writer {
    /// `main` / `operator`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Operator => "operator",
            Self::Observer => "observer",
        }
    }
}

/// One memory file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileInfo {
    /// The file (`MEMORY.md`).
    pub file: String,
    /// Its size.
    pub bytes: u64,
    /// When it last changed (Unix milliseconds).
    pub modified_unix_ms: u64,
    /// Its version id.
    pub version: String,
    /// Previous versions kept.
    pub versions_kept: usize,
}

/// A file as read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReadOut {
    /// The file.
    pub file: String,
    /// Its version id (of the whole file, also when cut).
    pub version: String,
    /// Its size.
    pub bytes: u64,
    /// The text (lossy UTF-8), at most the cap asked for.
    pub text: String,
    /// The text was cut at this many bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut_at: Option<usize>,
}

/// What a write (or delete) did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WriteOut {
    /// The file.
    pub file: String,
    /// The new version id (empty after a delete).
    pub version: String,
    /// Size before (`None`: a new file).
    pub bytes_before: Option<u64>,
    /// Size after (0: deleted).
    pub bytes_after: u64,
    /// Lines added.
    pub added: u32,
    /// Lines removed.
    pub removed: u32,
    /// The kept previous version's number, if there was one.
    pub kept_version: Option<u32>,
    /// The file was deleted.
    pub deleted: bool,
}

/// One kept version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VersionInfo {
    /// Its number (newest highest).
    pub seq: u32,
    /// Its size.
    pub bytes: u64,
    /// When it was kept (Unix milliseconds).
    pub kept_unix_ms: u64,
    /// Its version id.
    pub version: String,
}

/// One line of `log.jsonl`: the audit trail (no content).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogLine {
    /// Unix milliseconds.
    pub at: u64,
    /// `main` / `operator`.
    pub writer: Writer,
    /// The file.
    pub file: String,
    /// The old version id (`None`: new).
    pub old: Option<String>,
    /// The new version id (`None`: deleted).
    pub new: Option<String>,
    /// Size after.
    pub bytes: u64,
}

/// The memory folder of one project. Clones share one write lock, so the
/// read–check–replace of a write, delete, revert or wipe never interleaves
/// with another one made through the same `MemoryDir` (the engine keeps one
/// per project): the lost-update check holds between the main thread and the
/// operator too (QA-1953).
#[derive(Debug, Clone)]
pub struct MemoryDir {
    apprentice: PathBuf,
    writes: std::sync::Arc<std::sync::Mutex<()>>,
}

impl MemoryDir {
    /// The memory folder under `apprentice_dir` (`<project>/apprentice`).
    pub fn new(apprentice_dir: &Path) -> Self {
        Self {
            apprentice: apprentice_dir.to_path_buf(),
            writes: std::sync::Arc::default(),
        }
    }

    /// Holds the write lock (a poisoned one is still a lock: the guarded
    /// state is the folder on disk, which every write re-reads).
    fn write_lock(&self) -> std::sync::MutexGuard<'_, ()> {
        self.writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn open(&self, create: bool) -> Result<Option<sys::Dir>, MemoryError> {
        let parent = self.apprentice.parent().unwrap_or(Path::new("."));
        let name = self
            .apprentice
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| MemoryError::Unsafe("no apprentice folder".into()))?;
        let Some(app) = sys::Dir::open_root(parent, name, create)? else {
            return Ok(None);
        };
        app.child(MEMORY_DIR, create)
    }

    /// Every memory file, index first (at most [`MAX_FILES`] listed).
    pub fn list(&self) -> Result<Vec<FileInfo>, MemoryError> {
        let Some(dir) = self.open(false)? else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for name in dir.names()? {
            let Some(slug) = Slug::from_file_name(&name) else {
                continue;
            };
            // Symlinks and other non-files are left out of the list.
            let Ok(Some((bytes, size, modified))) = dir.read(&name, MAX_FILE_BYTES as u64 * 4)
            else {
                continue;
            };
            out.push(FileInfo {
                file: slug.file_name(),
                bytes: size,
                modified_unix_ms: modified,
                version: version_of(&bytes),
                versions_kept: self.version_list(&dir, &slug).map_or(0, |v| v.len()),
            });
        }
        out.sort_by(|a, b| (a.file != INDEX_FILE, &a.file).cmp(&(b.file != INDEX_FILE, &b.file)));
        out.truncate(MAX_FILES);
        Ok(out)
    }

    /// Reads `name` (slugged), at most `cap` bytes of text (cut at a
    /// character boundary, `cut_at` set). Any larger file (an operator edit)
    /// reads cut, never refused.
    pub fn read(&self, name: &str, cap: usize) -> Result<ReadOut, MemoryError> {
        let slug = slug(name)?;
        let dir = self
            .open(false)?
            .ok_or_else(|| MemoryError::NotFound(slug.file_name()))?;
        let (bytes, size) = read_whole(&dir, &slug)?;
        Ok(read_out(slug.file_name(), &bytes, size, cap))
    }

    /// The current text of `name` (lossy UTF-8; `None`: no such file), for a
    /// proposal's preview. Same no-follow opens as [`Self::read`].
    pub fn current_text(&self, name: &str) -> Result<Option<String>, MemoryError> {
        let slug = slug(name)?;
        let Some(dir) = self.open(false)? else {
            return Ok(None);
        };
        Ok(current(&dir, &slug)?.map(|b| String::from_utf8_lossy(&b).into_owned()))
    }

    /// Checks a whole-file write of `content` to `name` without writing (a
    /// `review` proposal): the same refusals [`Self::write`] gives.
    pub fn check_write(
        &self,
        name: &str,
        content: &str,
        base: Option<&str>,
    ) -> Result<WriteOut, MemoryError> {
        let slug = slug(name)?;
        check_size(&slug, content.len())?;
        let dir = self.open(false)?;
        let old = match &dir {
            Some(d) => current(d, &slug)?,
            None => None,
        };
        self.preflight(dir.as_ref(), &slug, old.as_deref(), content, base)
    }

    /// Replaces `name` (slugged) with `content` (§14.3): `base` must be the
    /// version last read when the file exists. The previous version is kept.
    /// A refused write changes nothing on disk.
    pub fn write(
        &self,
        name: &str,
        content: &str,
        base: Option<&str>,
        writer: Writer,
    ) -> Result<WriteOut, MemoryError> {
        let slug = slug(name)?;
        // The cap before any I/O or allocation of our own.
        check_size(&slug, content.len())?;
        let _lock = self.write_lock();
        let dir = self
            .open(true)?
            .ok_or_else(|| MemoryError::Io("cannot create the memory folder".into()))?;
        let old = current(&dir, &slug)?;
        let mut out = self.preflight(Some(&dir), &slug, old.as_deref(), content, base)?;
        let file = slug.file_name();
        if let Some(old) = &old {
            out.kept_version = Some(self.keep_version(&dir, &slug, old)?);
            dir.write_replace(&file, content.as_bytes())?;
        } else {
            match dir.write_new(&file, content.as_bytes()) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    return Err(MemoryError::Changed(file));
                }
                Err(e) => return Err(e.into()),
            }
        }
        self.log(
            &dir,
            LogLine {
                at: now_ms(),
                writer,
                file,
                old: old.as_deref().map(version_of),
                new: Some(out.version.clone()),
                bytes: out.bytes_after,
            },
        );
        Ok(out)
    }

    /// The checks of a write, without writing.
    fn preflight(
        &self,
        dir: Option<&sys::Dir>,
        slug: &Slug,
        old: Option<&[u8]>,
        content: &str,
        base: Option<&str>,
    ) -> Result<WriteOut, MemoryError> {
        let file = slug.file_name();
        match (old, base) {
            (Some(_), None) => return Err(MemoryError::NeedsBase(file)),
            (Some(old), Some(b)) if version_of(old) != b.trim() => {
                return Err(MemoryError::Changed(file))
            }
            (None, Some(_)) => return Err(MemoryError::Changed(file)),
            _ => {}
        }
        let (files, total) = match dir {
            Some(d) => totals(d)?,
            None => (0, 0),
        };
        let before = old.map(|o| o.len() as u64);
        if before.is_none() && files >= MAX_FILES {
            return Err(MemoryError::TooMany);
        }
        let after = content.len() as u64;
        if total
            .saturating_sub(before.unwrap_or(0))
            .saturating_add(after)
            > MAX_TOTAL_BYTES
        {
            return Err(MemoryError::Full);
        }
        let (added, removed) = match old {
            Some(o) => diff_summary(&String::from_utf8_lossy(o), content),
            None => diff_summary("", content),
        };
        Ok(WriteOut {
            file,
            version: version_of(content.as_bytes()),
            bytes_before: before,
            bytes_after: after,
            added,
            removed,
            kept_version: None,
            deleted: false,
        })
    }

    /// Deletes `name` (slugged); `base`, when given, must match. Its last
    /// version is kept (so a delete can be reverted).
    pub fn delete(
        &self,
        name: &str,
        base: Option<&str>,
        writer: Writer,
    ) -> Result<WriteOut, MemoryError> {
        let slug = slug(name)?;
        let file = slug.file_name();
        let _lock = self.write_lock();
        let dir = self
            .open(false)?
            .ok_or_else(|| MemoryError::NotFound(file.clone()))?;
        let old = current(&dir, &slug)?.ok_or_else(|| MemoryError::NotFound(file.clone()))?;
        if base.is_some_and(|b| version_of(&old) != b.trim()) {
            return Err(MemoryError::Changed(file));
        }
        let kept = self.keep_version(&dir, &slug, &old)?;
        dir.remove(&file)?;
        let (_, removed) = diff_summary(&String::from_utf8_lossy(&old), "");
        self.log(
            &dir,
            LogLine {
                at: now_ms(),
                writer,
                file: file.clone(),
                old: Some(version_of(&old)),
                new: None,
                bytes: 0,
            },
        );
        Ok(WriteOut {
            file,
            version: String::new(),
            bytes_before: Some(old.len() as u64),
            bytes_after: 0,
            added: 0,
            removed,
            kept_version: Some(kept),
            deleted: true,
        })
    }

    /// The kept versions of `name`, newest first.
    pub fn versions(&self, name: &str) -> Result<Vec<VersionInfo>, MemoryError> {
        let slug = slug(name)?;
        let Some(dir) = self.open(false)? else {
            return Ok(Vec::new());
        };
        let mut v = self.version_list(&dir, &slug)?;
        v.reverse();
        Ok(v)
    }

    /// Reads kept version `seq` of `name`.
    pub fn read_version(&self, name: &str, seq: u32, cap: usize) -> Result<ReadOut, MemoryError> {
        let slug = slug(name)?;
        let missing = || MemoryError::NotFound(format!("{} version {seq}", slug.file_name()));
        let dir = self.open(false)?.ok_or_else(missing)?;
        let vdir = versions_dir(&dir, &slug, false)?.ok_or_else(missing)?;
        let (bytes, size, _) = vdir
            .read(&version_name(seq), MAX_FILE_BYTES as u64 * 4)?
            .ok_or_else(missing)?;
        Ok(read_out(slug.file_name(), &bytes, size, cap))
    }

    /// **Operator only.** Puts kept version `seq` of `name` back (the
    /// current text, if any, is kept as a version first). Byte-exact.
    pub fn revert(&self, name: &str, seq: u32) -> Result<WriteOut, MemoryError> {
        let slug = slug(name)?;
        let _lock = self.write_lock();
        let missing = || MemoryError::NotFound(format!("{} version {seq}", slug.file_name()));
        let dir = self.open(false)?.ok_or_else(missing)?;
        let vdir = versions_dir(&dir, &slug, false)?.ok_or_else(missing)?;
        let (bytes, _, _) = vdir
            .read(&version_name(seq), MAX_FILE_BYTES as u64 * 4)?
            .ok_or_else(missing)?;
        let file = slug.file_name();
        let old = current(&dir, &slug)?;
        let kept = match &old {
            Some(o) => Some(self.keep_version(&dir, &slug, o)?),
            None => None,
        };
        dir.write_replace(&file, &bytes)?;
        let (added, removed) = diff_summary(
            &String::from_utf8_lossy(old.as_deref().unwrap_or_default()),
            &String::from_utf8_lossy(&bytes),
        );
        let out = WriteOut {
            file: file.clone(),
            version: version_of(&bytes),
            bytes_before: old.as_ref().map(|o| o.len() as u64),
            bytes_after: bytes.len() as u64,
            added,
            removed,
            kept_version: kept,
            deleted: false,
        };
        self.log(
            &dir,
            LogLine {
                at: now_ms(),
                writer: Writer::Operator,
                file,
                old: old.as_deref().map(version_of),
                new: Some(out.version.clone()),
                bytes: out.bytes_after,
            },
        );
        Ok(out)
    }

    /// **Operator only.** Removes every memory file and every kept version
    /// (the log stays: it holds no content). Returns how many files went.
    pub fn wipe(&self) -> Result<usize, MemoryError> {
        let _lock = self.write_lock();
        let Some(dir) = self.open(false)? else {
            return Ok(0);
        };
        let mut n = 0;
        for name in dir.names()? {
            if Slug::from_file_name(&name).is_some() && dir.remove(&name).is_ok() {
                n += 1;
            }
        }
        if let Some(vroot) = dir.child(VERSIONS_DIR, false)? {
            for stem in vroot.names()? {
                if let Some(vd) = vroot.child(&stem, false).ok().flatten() {
                    for v in vd.names()? {
                        let _ = vd.remove(&v);
                    }
                    drop(vd);
                    let _ = vroot.remove_dir(&stem);
                }
            }
        }
        Ok(n)
    }

    /// Copies `old` into the versions of `slug` and prunes them. Returns the
    /// new version's number.
    fn keep_version(&self, dir: &sys::Dir, slug: &Slug, old: &[u8]) -> Result<u32, MemoryError> {
        let vdir = versions_dir(dir, slug, true)?
            .ok_or_else(|| MemoryError::Io("cannot create the versions folder".into()))?;
        let list = self.version_list(dir, slug)?;
        let seq = list.last().map_or(1, |v| v.seq.saturating_add(1));
        vdir.write_new(&version_name(seq), old)?;
        // Per file: the newest MAX_VERSIONS.
        let mut list = self.version_list(dir, slug)?;
        while list.len() > MAX_VERSIONS {
            let v = list.remove(0);
            let _ = vdir.remove(&version_name(v.seq));
        }
        drop(vdir);
        self.prune_versions(dir);
        Ok(seq)
    }

    /// All versions over [`MAX_VERSIONS_BYTES`] or [`MAX_VERSION_FILES`]:
    /// the oldest go first; a version folder left empty goes too.
    fn prune_versions(&self, dir: &sys::Dir) {
        let Ok(Some(vroot)) = dir.child(VERSIONS_DIR, false) else {
            return;
        };
        let mut all: Vec<(u64, String, u32, u64)> = Vec::new();
        for stem in vroot.names().unwrap_or_default() {
            let Some(slug) = Slug::from_file_name(&format!("{stem}.md")).or_else(|| {
                (stem == INDEX_STEM).then(|| Slug {
                    stem: INDEX_STEM.into(),
                })
            }) else {
                continue;
            };
            for v in self.version_list(dir, &slug).unwrap_or_default() {
                all.push((v.kept_unix_ms, stem.clone(), v.seq, v.bytes));
            }
        }
        let mut total: u64 = all.iter().map(|v| v.3).sum();
        let mut count = all.len();
        all.sort();
        let mut emptied: Vec<String> = Vec::new();
        for (_, stem, seq, bytes) in all {
            if total <= MAX_VERSIONS_BYTES && count <= MAX_VERSION_FILES {
                break;
            }
            if let Ok(Some(vd)) = vroot.child(&stem, false) {
                if vd.remove(&version_name(seq)).is_ok() {
                    total = total.saturating_sub(bytes);
                    count = count.saturating_sub(1);
                    if !emptied.contains(&stem) {
                        emptied.push(stem);
                    }
                }
            }
        }
        // Only an empty folder is removed (`unlinkat(AT_REMOVEDIR)` refuses
        // a non-empty one).
        for stem in emptied {
            let _ = vroot.remove_dir(&stem);
        }
    }

    /// The kept versions of `slug`, oldest first.
    fn version_list(&self, dir: &sys::Dir, slug: &Slug) -> Result<Vec<VersionInfo>, MemoryError> {
        let Some(vdir) = versions_dir(dir, slug, false)? else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for name in vdir.names()? {
            let Some(seq) = parse_version_name(&name) else {
                continue;
            };
            if let Ok(Some((bytes, size, modified))) = vdir.read(&name, MAX_FILE_BYTES as u64 * 4) {
                out.push(VersionInfo {
                    seq,
                    bytes: size,
                    kept_unix_ms: modified,
                    version: version_of(&bytes),
                });
            }
        }
        out.sort_by_key(|v| v.seq);
        Ok(out)
    }

    /// Appends one line to the write log, pruning it past
    /// [`MAX_LOG_LINES`] (best effort: a log failure never fails a write).
    fn log(&self, dir: &sys::Dir, line: LogLine) {
        let Ok(mut text) = serde_json::to_vec(&line) else {
            return;
        };
        text.push(b'\n');
        if dir.append(LOG_FILE, &text).is_err() {
            return;
        }
        if let Ok(Some((bytes, _, _))) = dir.read(LOG_FILE, 8 * 1024 * 1024) {
            let lines: Vec<&[u8]> = bytes
                .split(|b| *b == b'\n')
                .filter(|l| !l.is_empty())
                .collect();
            if lines.len() > MAX_LOG_LINES {
                let keep = lines
                    .get(lines.len() - MAX_LOG_LINES / 2..)
                    .unwrap_or_default();
                let mut out = Vec::new();
                for l in keep {
                    out.extend_from_slice(l);
                    out.push(b'\n');
                }
                let _ = dir.write_replace(LOG_FILE, &out);
            }
        }
    }

    /// The newest `n` lines of the write log (the audit trail).
    pub fn log_lines(&self, n: usize) -> Vec<LogLine> {
        let Ok(Some(dir)) = self.open(false) else {
            return Vec::new();
        };
        let Ok(Some((bytes, _, _))) = dir.read(LOG_FILE, 8 * 1024 * 1024) else {
            return Vec::new();
        };
        let mut out: Vec<LogLine> = bytes
            .split(|b| *b == b'\n')
            .filter_map(|l| serde_json::from_slice(l).ok())
            .collect();
        let skip = out.len().saturating_sub(n);
        out.drain(..skip);
        out
    }
}

fn check_size(slug: &Slug, len: usize) -> Result<(), MemoryError> {
    if len > slug.cap() {
        return Err(MemoryError::TooLarge {
            file: slug.file_name(),
            bytes: len,
            max: slug.cap(),
        });
    }
    Ok(())
}

/// The current bytes of `slug` (`None`: no such file). A file over four
/// times its cap is refused rather than read.
fn current(dir: &sys::Dir, slug: &Slug) -> Result<Option<Vec<u8>>, MemoryError> {
    Ok(dir
        .read(&slug.file_name(), slug.cap() as u64 * 4)?
        .map(|(b, _, _)| b))
}

fn read_whole(dir: &sys::Dir, slug: &Slug) -> Result<(Vec<u8>, u64), MemoryError> {
    dir.read(&slug.file_name(), slug.cap() as u64 * 4)?
        .map(|(b, s, _)| (b, s))
        .ok_or_else(|| MemoryError::NotFound(slug.file_name()))
}

fn read_out(file: String, bytes: &[u8], size: u64, cap: usize) -> ReadOut {
    let version = version_of(bytes);
    let text = String::from_utf8_lossy(bytes);
    let (text, cut_at) = if text.len() > cap {
        let mut end = cap;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        (text.get(..end).unwrap_or_default().to_owned(), Some(end))
    } else {
        (text.into_owned(), None)
    };
    ReadOut {
        file,
        version,
        bytes: size,
        text,
        cut_at,
    }
}

/// Current files and their total size.
fn totals(dir: &sys::Dir) -> Result<(usize, u64), MemoryError> {
    let mut files = 0;
    let mut total = 0u64;
    for name in dir.names()? {
        if Slug::from_file_name(&name).is_none() {
            continue;
        }
        if let Ok(Some(size)) = dir.size(&name) {
            files += 1;
            total = total.saturating_add(size);
        }
    }
    Ok((files, total))
}

fn versions_dir(
    dir: &sys::Dir,
    slug: &Slug,
    create: bool,
) -> Result<Option<sys::Dir>, MemoryError> {
    let Some(root) = dir.child(VERSIONS_DIR, create)? else {
        return Ok(None);
    };
    root.child(slug.stem(), create)
}

fn version_name(seq: u32) -> String {
    format!("{seq:08}.md")
}

fn parse_version_name(name: &str) -> Option<u32> {
    let digits = name.strip_suffix(".md")?;
    (digits.len() == 8 && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse().ok())
        .flatten()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn unsafe_entry() -> MemoryError {
    MemoryError::Unsafe("a symlink or special file is in the memory folder".into())
}

#[cfg(unix)]
pub(crate) mod sys {
    //! Directory descriptors: nothing is ever resolved through a symlink.

    use std::io::{self, Read, Write};
    use std::os::fd::OwnedFd;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    use rustix::fs::{self as rfs, AtFlags, FileType, Mode, OFlags};

    use super::{unsafe_entry, MemoryError};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    /// An open directory.
    pub(crate) struct Dir {
        fd: OwnedFd,
    }

    fn refused(e: rustix::io::Errno) -> MemoryError {
        match e {
            rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR | rustix::io::Errno::NXIO => {
                unsafe_entry()
            }
            other => MemoryError::from(io::Error::from(other)),
        }
    }

    impl Dir {
        /// Opens `parent/name` (`parent` may be reached through symlinks:
        /// it is the operator's project folder; `name` may not be one).
        pub(crate) fn open_root(
            parent: &Path,
            name: &str,
            create: bool,
        ) -> Result<Option<Self>, MemoryError> {
            let fd = rfs::open(
                parent,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(refused)?;
            Self { fd }.child(name, create)
        }

        /// Opens the child folder `name`, creating it 0700 if asked.
        pub(crate) fn child(&self, name: &str, create: bool) -> Result<Option<Self>, MemoryError> {
            let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            match rfs::openat(&self.fd, name, flags, Mode::empty()) {
                Ok(fd) => Ok(Some(Self { fd })),
                Err(rustix::io::Errno::NOENT) if create => {
                    match rfs::mkdirat(&self.fd, name, Mode::from_raw_mode(0o700)) {
                        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                        Err(e) => return Err(refused(e)),
                    }
                    rfs::openat(&self.fd, name, flags, Mode::empty())
                        .map(|fd| Some(Self { fd }))
                        .map_err(refused)
                }
                Err(rustix::io::Errno::NOENT) => Ok(None),
                Err(e) => Err(refused(e)),
            }
        }

        /// Entry names (UTF-8 only; `.`/`..` skipped).
        pub(crate) fn names(&self) -> Result<Vec<String>, MemoryError> {
            let dir = rfs::Dir::read_from(&self.fd).map_err(refused)?;
            let mut out = Vec::new();
            for entry in dir {
                let Ok(entry) = entry else { break };
                let Ok(name) = entry.file_name().to_str() else {
                    continue;
                };
                if name != "." && name != ".." {
                    out.push(name.to_owned());
                }
                if out.len() > 4096 {
                    break;
                }
            }
            Ok(out)
        }

        /// The size of regular file `name` (`None`: missing). A symlink or
        /// special file is refused.
        pub(crate) fn size(&self, name: &str) -> Result<Option<u64>, MemoryError> {
            match rfs::statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(st) if FileType::from_raw_mode(st.st_mode) == FileType::RegularFile => {
                    Ok(Some(u64::try_from(st.st_size).unwrap_or(0)))
                }
                Ok(_) => Err(unsafe_entry()),
                Err(rustix::io::Errno::NOENT) => Ok(None),
                Err(e) => Err(refused(e)),
            }
        }

        /// Reads regular file `name`: `(bytes, size, modified ms)`, `None`
        /// when missing. Refuses a symlink, FIFO or device without blocking,
        /// and a file over `max` bytes.
        // `st_mtime`/`st_mtime_nsec` types differ per platform.
        #[allow(clippy::useless_conversion)]
        pub(crate) fn read(
            &self,
            name: &str,
            max: u64,
        ) -> Result<Option<(Vec<u8>, u64, u64)>, MemoryError> {
            let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
            let fd = match rfs::openat(&self.fd, name, flags, Mode::empty()) {
                Ok(fd) => fd,
                Err(rustix::io::Errno::NOENT) => return Ok(None),
                Err(e) => return Err(refused(e)),
            };
            let st = rfs::fstat(&fd).map_err(refused)?;
            if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
                return Err(unsafe_entry());
            }
            let size = u64::try_from(st.st_size).unwrap_or(u64::MAX);
            if size > max {
                return Err(MemoryError::TooLarge {
                    file: name.to_owned(),
                    bytes: usize::try_from(size).unwrap_or(usize::MAX),
                    max: usize::try_from(max).unwrap_or(usize::MAX),
                });
            }
            let mut buf = Vec::new();
            std::fs::File::from(fd)
                .take(max.saturating_add(1))
                .read_to_end(&mut buf)?;
            if buf.len() as u64 > max {
                return Err(unsafe_entry());
            }
            let modified = u64::try_from(st.st_mtime)
                .unwrap_or(0)
                .saturating_mul(1000)
                .saturating_add(u64::try_from(st.st_mtime_nsec).unwrap_or(0) / 1_000_000);
            Ok(Some((buf, size, modified)))
        }

        /// Writes `bytes` to a fresh 0600 temporary name, synced.
        fn temp(&self, bytes: &[u8]) -> Result<String, MemoryError> {
            let name = format!(
                ".tmp-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            );
            let flags =
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let fd = rfs::openat(&self.fd, name.as_str(), flags, Mode::from_raw_mode(0o600))
                .map_err(refused)?;
            let mut f = std::fs::File::from(fd);
            let res = f.write_all(bytes).and_then(|()| f.sync_all());
            if let Err(e) = res {
                let _ = rfs::unlinkat(&self.fd, name.as_str(), AtFlags::empty());
                return Err(e.into());
            }
            Ok(name)
        }

        /// Replaces `name` with `bytes` atomically (a symlink at `name` is
        /// refused, never written through).
        pub(crate) fn write_replace(&self, name: &str, bytes: &[u8]) -> Result<(), MemoryError> {
            if let Err(e @ MemoryError::Unsafe(_)) = self.size(name) {
                return Err(e);
            }
            let tmp = self.temp(bytes)?;
            if let Err(e) = rfs::renameat(&self.fd, tmp.as_str(), &self.fd, name) {
                let _ = rfs::unlinkat(&self.fd, tmp.as_str(), AtFlags::empty());
                return Err(refused(e));
            }
            let _ = rfs::fsync(&self.fd);
            Ok(())
        }

        /// Creates `name` with `bytes`; `AlreadyExists` if anything is there.
        pub(crate) fn write_new(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
            let tmp = self
                .temp(bytes)
                .map_err(|e| io::Error::other(e.to_string()))?;
            let res = rfs::linkat(&self.fd, tmp.as_str(), &self.fd, name, AtFlags::empty());
            let _ = rfs::unlinkat(&self.fd, tmp.as_str(), AtFlags::empty());
            let _ = rfs::fsync(&self.fd);
            res.map_err(io::Error::from)
        }

        /// Whether anything (a symlink included, never followed) is at `name`.
        pub(crate) fn exists(&self, name: &str) -> Result<bool, MemoryError> {
            match rfs::statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(_) => Ok(true),
                Err(rustix::io::Errno::NOENT) => Ok(false),
                Err(e) => Err(refused(e)),
            }
        }

        /// Renames entry `from` to `to` inside this folder (a symlink is
        /// moved itself, never followed).
        pub(crate) fn rename(&self, from: &str, to: &str) -> Result<(), MemoryError> {
            rfs::renameat(&self.fd, from, &self.fd, to).map_err(refused)
        }

        /// Appends `bytes` to `name` (created 0600; never through a symlink),
        /// synced; returns the file's size afterwards.
        pub(crate) fn append(&self, name: &str, bytes: &[u8]) -> Result<u64, MemoryError> {
            let flags = OFlags::WRONLY
                | OFlags::APPEND
                | OFlags::CREATE
                | OFlags::NOFOLLOW
                | OFlags::NONBLOCK
                | OFlags::CLOEXEC;
            let fd =
                rfs::openat(&self.fd, name, flags, Mode::from_raw_mode(0o600)).map_err(refused)?;
            let st = rfs::fstat(&fd).map_err(refused)?;
            // A hard link (a planted `log.jsonl` naming another file of the
            // user's) is never appended through (QA-1952): writes elsewhere
            // replace by rename, which never writes through a link.
            if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile || st.st_nlink > 1 {
                return Err(unsafe_entry());
            }
            let mut f = std::fs::File::from(fd);
            f.write_all(bytes)?;
            f.sync_data()?;
            Ok(f.metadata()?.len())
        }

        /// Removes file `name` (a symlink itself, never its target).
        pub(crate) fn remove(&self, name: &str) -> Result<(), MemoryError> {
            rfs::unlinkat(&self.fd, name, AtFlags::empty()).map_err(refused)
        }

        /// Removes the empty folder `name`.
        pub(crate) fn remove_dir(&self, name: &str) -> Result<(), MemoryError> {
            rfs::unlinkat(&self.fd, name, AtFlags::REMOVEDIR).map_err(refused)
        }
    }
}

#[cfg(not(unix))]
pub(crate) mod sys {
    //! Paths, with every entry checked by `symlink_metadata` first.

    use std::fs;
    use std::io::{self, Read, Write};
    use std::path::{Path, PathBuf};

    use super::{unsafe_entry, MemoryError};

    /// A checked directory path.
    pub(crate) struct Dir {
        path: PathBuf,
    }

    fn kind(p: &Path) -> io::Result<Option<fs::FileType>> {
        match fs::symlink_metadata(p) {
            Ok(m) => Ok(Some(m.file_type())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    impl Dir {
        pub(crate) fn open_root(
            parent: &Path,
            name: &str,
            create: bool,
        ) -> Result<Option<Self>, MemoryError> {
            Self {
                path: parent.to_path_buf(),
            }
            .child(name, create)
        }

        pub(crate) fn child(&self, name: &str, create: bool) -> Result<Option<Self>, MemoryError> {
            let p = self.path.join(name);
            match kind(&p)? {
                Some(t) if t.is_dir() => Ok(Some(Self { path: p })),
                Some(_) => Err(unsafe_entry()),
                None if create => {
                    crate::project::fsutil::create_private_dir(&p)?;
                    Ok(Some(Self { path: p }))
                }
                None => Ok(None),
            }
        }

        pub(crate) fn names(&self) -> Result<Vec<String>, MemoryError> {
            Ok(fs::read_dir(&self.path)?
                .filter_map(Result::ok)
                .filter_map(|e| e.file_name().to_str().map(str::to_owned))
                .take(4096)
                .collect())
        }

        pub(crate) fn size(&self, name: &str) -> Result<Option<u64>, MemoryError> {
            let p = self.path.join(name);
            match fs::symlink_metadata(&p) {
                Ok(m) if m.file_type().is_file() => Ok(Some(m.len())),
                Ok(_) => Err(unsafe_entry()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.into()),
            }
        }

        pub(crate) fn read(
            &self,
            name: &str,
            max: u64,
        ) -> Result<Option<(Vec<u8>, u64, u64)>, MemoryError> {
            let Some(size) = self.size(name)? else {
                return Ok(None);
            };
            if size > max {
                return Err(unsafe_entry());
            }
            let p = self.path.join(name);
            let f = fs::File::open(&p)?;
            let modified = f
                .metadata()?
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0));
            let mut buf = Vec::new();
            f.take(max.saturating_add(1)).read_to_end(&mut buf)?;
            Ok(Some((buf, size, modified)))
        }

        pub(crate) fn write_replace(&self, name: &str, bytes: &[u8]) -> Result<(), MemoryError> {
            if let Err(e @ MemoryError::Unsafe(_)) = self.size(name) {
                return Err(e);
            }
            crate::project::fsutil::write_atomic(&self.path.join(name), bytes)?;
            Ok(())
        }

        pub(crate) fn write_new(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
            crate::project::fsutil::write_new_atomic(&self.path.join(name), bytes)
        }

        pub(crate) fn exists(&self, name: &str) -> Result<bool, MemoryError> {
            Ok(kind(&self.path.join(name))?.is_some())
        }

        pub(crate) fn rename(&self, from: &str, to: &str) -> Result<(), MemoryError> {
            fs::rename(self.path.join(from), self.path.join(to))?;
            Ok(())
        }

        pub(crate) fn append(&self, name: &str, bytes: &[u8]) -> Result<u64, MemoryError> {
            if let Err(e @ MemoryError::Unsafe(_)) = self.size(name) {
                return Err(e);
            }
            let mut f = fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(self.path.join(name))?;
            f.write_all(bytes)?;
            f.sync_data()?;
            Ok(f.metadata()?.len())
        }

        pub(crate) fn remove(&self, name: &str) -> Result<(), MemoryError> {
            fs::remove_file(self.path.join(name))?;
            Ok(())
        }

        pub(crate) fn remove_dir(&self, name: &str) -> Result<(), MemoryError> {
            fs::remove_dir(self.path.join(name))?;
            Ok(())
        }
    }
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
