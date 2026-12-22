//! Machine-local project trust (playtest PT-L3.1, proposal
//! `docs/design/proposals/playtest-L3-shell-step.md` §4.2):
//! `<data dir>/trust/projects.toml`, 0600, written atomically, the PT-L3.0
//! pattern of [`TrustStore`](crate::actions::TrustStore) and
//! [`ConsentStore`](super::consent::ConsentStore).
//!
//! ```toml
//! format = "hexe.project-trust/v1"
//! legacy = ["7c1e… 2049:18… /home/u/eng/old"]  # id, folder, path of the recent
//!                                   # projects at upgrade (decision 2)
//!
//! [global]
//! approved = ["sha256:0c4f…"]        # commands approved in global recipes
//!
//! [[project]]
//! id = "7c1e…"                       # project.toml id
//! path = "/home/u/eng/acme"          # canonical path at the time of trust
//! folder = "2049:1835012:1765…"      # the folder's identity
//! files = "sha256:91ab…"             # hash over the command-bearing files
//! commands = true                    # false: "Trust without commands"
//! approved = ["sha256:0c4f…"]        # commands approved in this project
//!
//! [project.file]                     # per-file hashes, for "what changed"
//! "hooks.toml" = "sha256:…"
//! ```
//!
//! - **Trusted**: an entry whose id, canonical path and folder identity
//!   match ([`ProjectKey`]) and whose `files` matches the folder's
//!   [`FilesSnapshot`] now.
//! - **Changed**: id, path and folder match, `files` does not (a `git
//!   pull`, an edit by hand): [`TrustState::Changed`] names the files that
//!   are new, changed or gone. It counts as untrusted for those.
//! - **Untrusted**: everything else, including a store that does not parse
//!   and a folder whose command-bearing files cannot be hashed within
//!   [`MAX_SNAPSHOT_FILES`] / [`MAX_SNAPSHOT_FILE_BYTES`].
//!
//! Trust is never read from inside the project folder, so a project cannot
//! trust itself. A wrong or tampered store is "untrusted", never
//! "trusted". **Upgrade** (decision 2): the first time the store is
//! created, the projects then in `recent-projects.toml` are listed under
//! `legacy` (id, folder identity and path, as they were then) and trusted
//! on their next check if all three still match. The upgrade runs once
//! ([`UPGRADED_MARKER`]): a store deleted later starts empty. Every call does file I/O:
//! call it off the UI thread and off the async threads.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::actions::ProjectKey;
use crate::project::{fsutil, ProjectDir, RecentProjects};

/// The store's folder inside the data directory (shared with the other
/// machine-local trust files).
pub const PROJECT_TRUST_DIR: &str = "trust";
/// The file's name in it.
pub const PROJECT_TRUST_FILE: &str = "projects.toml";
/// The format tag.
pub const PROJECT_TRUST_FORMAT: &str = "hexe.project-trust/v1";
/// Most projects kept; the one changed longest ago goes first.
pub const MAX_TRUSTED_PROJECTS: usize = 256;
/// Most approved command hashes per project (and globally).
pub const MAX_APPROVED: usize = 1024;
/// Largest store file, in bytes.
pub const MAX_PROJECT_TRUST_BYTES: u64 = 8 * 1024 * 1024;
/// Most command-bearing files hashed per project; more is "untrusted".
pub const MAX_SNAPSHOT_FILES: usize = 512;
/// Largest command-bearing file hashed; a larger one is "untrusted".
pub const MAX_SNAPSHOT_FILE_BYTES: u64 = 1024 * 1024;
/// How deep the command-bearing folders are walked.
const MAX_DEPTH: usize = 8;
/// The command-bearing files and folders of a project (proposal §4.3):
/// what can make something run on this machine.
pub const COMMAND_BEARING: [&str; 4] = ["hooks.toml", "checks", "recipes", "scripts"];
/// Longest hash text kept.
const MAX_HASH: usize = 80;
/// Longest project path kept, in bytes.
const MAX_PATH: usize = 4096;
/// Longest folder identity kept, in bytes.
const MAX_FOLDER: usize = 128;
/// Longest id kept, in bytes.
const MAX_ID: usize = 128;

/// `sha256:<hex>` of `bytes`.
pub fn sha256_tag(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(7 + 64);
    out.push_str("sha256:");
    for b in digest.iter() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Whether `s` is a `sha256:<64 hex>` tag.
pub fn is_sha256_tag(s: &str) -> bool {
    s.strip_prefix("sha256:")
        .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The hashes of a project's command-bearing files at one moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilesSnapshot {
    /// Relative path (`/`-separated) → `sha256:` of its bytes (a symlink:
    /// of `symlink:` and its target; it is never followed).
    pub files: BTreeMap<String, String>,
    /// Folders walked (counted toward [`MAX_SNAPSHOT_FILES`]; not hashed).
    folders: usize,
}

impl FilesSnapshot {
    /// The hash over every file (path and hash, length-prefixed).
    pub fn digest(&self) -> String {
        let mut h = Sha256::new();
        for (path, hash) in &self.files {
            h.update((path.len() as u64).to_le_bytes());
            h.update(path.as_bytes());
            h.update((hash.len() as u64).to_le_bytes());
            h.update(hash.as_bytes());
        }
        let mut out = String::from("sha256:");
        for b in h.finalize().iter() {
            out.push_str(&format!("{b:02x}"));
        }
        out
    }

    /// The paths that differ from `old`: new, changed or gone, sorted.
    pub fn changed_since(&self, old: &BTreeMap<String, String>) -> Vec<String> {
        let mut out: BTreeSet<String> = BTreeSet::new();
        for (p, h) in &self.files {
            if old.get(p) != Some(h) {
                out.insert(p.clone());
            }
        }
        for p in old.keys() {
            if !self.files.contains_key(p) {
                out.insert(p.clone());
            }
        }
        out.into_iter().collect()
    }
}

/// Why a project's command-bearing files could not be hashed (the project
/// is then untrusted).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SnapshotError {
    /// More than [`MAX_SNAPSHOT_FILES`] files.
    #[error("more than {MAX_SNAPSHOT_FILES} command-bearing files")]
    TooMany,
    /// A file over [`MAX_SNAPSHOT_FILE_BYTES`].
    #[error("{0} is over 1 MiB")]
    TooLarge(String),
    /// Folders nested deeper than the walk goes.
    #[error("{0} is nested too deep")]
    TooDeep(String),
    /// A file or folder could not be read (the OS reason).
    #[error("{0}: {1}")]
    Unreadable(String, String),
}

/// Hashes the command-bearing files of the project folder `dir`
/// ([`COMMAND_BEARING`]): regular files by their bytes, symlinks by their
/// target text (never followed), other kinds by their kind. Bounded by
/// [`MAX_SNAPSHOT_FILES`] and [`MAX_SNAPSHOT_FILE_BYTES`].
pub fn snapshot(dir: &Path) -> Result<FilesSnapshot, SnapshotError> {
    let mut snap = FilesSnapshot::default();
    for top in COMMAND_BEARING {
        walk(&dir.join(top), top, 0, &mut snap)?;
    }
    Ok(snap)
}

fn walk(
    path: &Path,
    rel: &str,
    depth: usize,
    snap: &mut FilesSnapshot,
) -> Result<(), SnapshotError> {
    let unreadable =
        |e: &std::io::Error| SnapshotError::Unreadable(rel.to_owned(), fsutil::io_reason(e));
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(unreadable(&e)),
    };
    let mut add = |hash: String| {
        if snap.files.len() >= MAX_SNAPSHOT_FILES {
            return Err(SnapshotError::TooMany);
        }
        snap.files.insert(rel.to_owned(), hash);
        Ok(())
    };
    let kind = meta.file_type();
    if kind.is_symlink() {
        let target = fs::read_link(path).map_err(|e| unreadable(&e))?;
        let mut text = b"symlink:".to_vec();
        text.extend_from_slice(target.to_string_lossy().as_bytes());
        return add(sha256_tag(&text));
    }
    if kind.is_file() {
        let bytes = match fsutil::read_bounded(path, MAX_SNAPSHOT_FILE_BYTES) {
            Ok(b) => b,
            Err(fsutil::ReadError::TooLarge(_)) => {
                return Err(SnapshotError::TooLarge(rel.to_owned()))
            }
            Err(fsutil::ReadError::NotFound) => return Ok(()),
            Err(fsutil::ReadError::NotAFile) => return add(sha256_tag(b"other:")),
            Err(fsutil::ReadError::Io(e)) => return Err(unreadable(&e)),
        };
        return add(sha256_tag(&bytes));
    }
    if !kind.is_dir() {
        return add(sha256_tag(b"other:"));
    }
    if depth >= MAX_DEPTH {
        return Err(SnapshotError::TooDeep(rel.to_owned()));
    }
    // Folders count toward the limit too, so a tree of empty folders
    // cannot make the walk long.
    snap.folders += 1;
    if snap.folders > MAX_SNAPSHOT_FILES {
        return Err(SnapshotError::TooMany);
    }
    let mut names: Vec<String> = Vec::new();
    for entry in fs::read_dir(path).map_err(|e| unreadable(&e))? {
        let entry = entry.map_err(|e| unreadable(&e))?;
        names.push(entry.file_name().to_string_lossy().into_owned());
        if names.len() > MAX_SNAPSHOT_FILES {
            return Err(SnapshotError::TooMany);
        }
    }
    names.sort();
    for name in names {
        walk(&path.join(&name), &format!("{rel}/{name}"), depth + 1, snap)?;
    }
    Ok(())
}

/// Why a project is untrusted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Untrusted {
    /// Not trusted on this machine in this folder (new, copied, received,
    /// moved, renamed, or forgotten with `project.untrust`).
    NotSeen,
    /// The store could not be read (the reason): nothing is trusted.
    StoreUnreadable(String),
    /// The command-bearing files could not be hashed.
    Unhashable(SnapshotError),
    /// The project's id or folder could not be read (the reason).
    NoKey(String),
}

/// A project's trust on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustState {
    /// Trusted as it is now. `commands`: process steps were trusted too
    /// (`Trust all`), not only the rest (`Trust without commands`).
    Trusted {
        /// Whether commands were trusted.
        commands: bool,
    },
    /// Trusted once, but command-bearing files changed since: untrusted for
    /// those (`changed`, relative paths, sorted).
    Changed {
        /// The new, changed or removed files.
        changed: Vec<String>,
        /// Whether commands were trusted before the change.
        commands: bool,
    },
    /// Not trusted.
    Untrusted(Untrusted),
}

impl TrustState {
    /// Trusted as it is now (with or without commands).
    pub fn is_trusted(&self) -> bool {
        matches!(self, Self::Trusted { .. })
    }

    /// Trusted as it is now, process steps included.
    pub fn commands_trusted(&self) -> bool {
        matches!(self, Self::Trusted { commands: true })
    }
}

/// What [`ProjectTrustStore::check`] found for one project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustReport {
    /// The project's trust.
    pub state: TrustState,
    /// Command hashes approved in this project (only while trusted with
    /// commands; empty otherwise).
    pub approved: BTreeSet<String>,
    /// Command hashes approved in global recipes.
    pub global_approved: BTreeSet<String>,
    /// The snapshot the check hashed (to trust exactly what was reviewed).
    pub snapshot: Option<FilesSnapshot>,
}

/// One project's record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Entry {
    id: String,
    path: String,
    folder: Option<String>,
    files: String,
    file: BTreeMap<String, String>,
    commands: bool,
    approved: BTreeSet<String>,
}

impl Entry {
    /// Same id, path and folder (an entry without a folder never matches).
    fn is(&self, key: &ProjectKey) -> bool {
        self.id == key.id()
            && self.path == key.path()
            && self.folder.is_some()
            && self.folder.as_deref() == key.folder()
    }
}

/// The whole file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Doc {
    legacy: Vec<String>,
    global: BTreeSet<String>,
    projects: Vec<Entry>,
}

fn strings(v: impl IntoIterator<Item = String>) -> toml::Value {
    toml::Value::Array(v.into_iter().map(toml::Value::String).collect())
}

fn to_toml(doc: &Doc) -> String {
    let mut t = toml::Table::new();
    t.insert(
        "format".into(),
        toml::Value::String(PROJECT_TRUST_FORMAT.into()),
    );
    if !doc.legacy.is_empty() {
        t.insert("legacy".into(), strings(doc.legacy.iter().cloned()));
    }
    let mut global = toml::Table::new();
    global.insert("approved".into(), strings(doc.global.iter().cloned()));
    t.insert("global".into(), toml::Value::Table(global));
    let list = doc
        .projects
        .iter()
        .map(|e| {
            let mut p = toml::Table::new();
            p.insert("id".into(), toml::Value::String(e.id.clone()));
            p.insert("path".into(), toml::Value::String(e.path.clone()));
            if let Some(f) = &e.folder {
                p.insert("folder".into(), toml::Value::String(f.clone()));
            }
            p.insert("files".into(), toml::Value::String(e.files.clone()));
            p.insert("commands".into(), toml::Value::Boolean(e.commands));
            p.insert("approved".into(), strings(e.approved.iter().cloned()));
            let file: toml::Table = e
                .file
                .iter()
                .map(|(k, v)| (k.clone(), toml::Value::String(v.clone())))
                .collect();
            p.insert("file".into(), toml::Value::Table(file));
            toml::Value::Table(p)
        })
        .collect();
    t.insert("project".into(), toml::Value::Array(list));
    let text = toml::to_string(&t).unwrap_or_default();
    format!(
        "# Projects trusted on this machine and the commands approved to run.\n\
         # Written by hexe; delete the file to trust nothing.\n\n{text}"
    )
}

/// A list of `sha256:` tags, at most [`MAX_APPROVED`].
fn hash_list(v: Option<&toml::Value>) -> Result<BTreeSet<String>, String> {
    let Some(v) = v else {
        return Ok(BTreeSet::new());
    };
    let Some(items) = v.as_array() else {
        return Err("approved is not a list".into());
    };
    if items.len() > MAX_APPROVED {
        return Err("too many approved commands".into());
    }
    items
        .iter()
        .map(|i| match i.as_str() {
            Some(s) if is_sha256_tag(s) => Ok(s.to_owned()),
            _ => Err("an approved entry that is not a sha256 hash".to_owned()),
        })
        .collect()
}

/// Parses a store file. Pure, bounded, never panics; anything not exactly
/// this format is an error (the reason, for the warning).
fn parse(bytes: &[u8]) -> Result<Doc, String> {
    let bad = |why: &str| Err(why.to_owned());
    if bytes.len() as u64 > MAX_PROJECT_TRUST_BYTES {
        return bad("too large");
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return bad("not UTF-8");
    };
    let Ok(t) = toml::from_str::<toml::Table>(text) else {
        return bad("not TOML");
    };
    if t.get("format").and_then(toml::Value::as_str) != Some(PROJECT_TRUST_FORMAT) {
        return bad("another format");
    }
    if t.keys()
        .any(|k| !matches!(k.as_str(), "format" | "legacy" | "global" | "project"))
    {
        return bad("an unknown key");
    }
    let mut doc = Doc::default();
    if let Some(legacy) = t.get("legacy") {
        let Some(items) = legacy.as_array() else {
            return bad("legacy is not a list");
        };
        if items.len() > MAX_TRUSTED_PROJECTS {
            return bad("too many legacy projects");
        }
        for i in items {
            match i.as_str() {
                Some(s)
                    if s.len() <= MAX_PATH + MAX_ID + MAX_FOLDER && legacy_path(s).is_some() =>
                {
                    doc.legacy.push(s.to_owned())
                }
                _ => return bad("a legacy entry that is not \"<id> <folder> <path>\""),
            }
        }
    }
    if let Some(global) = t.get("global") {
        let Some(g) = global.as_table() else {
            return bad("global is not a table");
        };
        if g.keys().any(|k| k != "approved") {
            return bad("global has an unknown key");
        }
        doc.global = hash_list(g.get("approved"))?;
    }
    let projects = match t.get("project") {
        None => return Ok(doc),
        Some(toml::Value::Array(a)) => a,
        Some(_) => return bad("project is not a list"),
    };
    if projects.len() > MAX_TRUSTED_PROJECTS {
        return bad("too many projects");
    }
    for p in projects {
        let Some(p) = p.as_table() else {
            return bad("a project that is not a table");
        };
        if p.keys().any(|k| {
            !matches!(
                k.as_str(),
                "id" | "path" | "folder" | "files" | "commands" | "approved" | "file"
            )
        }) {
            return bad("a project with an unknown key");
        }
        let word = |key: &str, max: usize| {
            p.get(key)
                .and_then(toml::Value::as_str)
                .filter(|s| !s.is_empty() && s.len() <= max)
        };
        let (Some(id), Some(path), Some(files)) = (
            word("id", MAX_ID),
            word("path", MAX_PATH),
            word("files", MAX_HASH).filter(|f| is_sha256_tag(f)),
        ) else {
            return bad("a project without an id, a path or a files hash");
        };
        let folder = match p.get("folder") {
            None => None,
            Some(_) => match word("folder", MAX_FOLDER) {
                Some(f) => Some(f.to_owned()),
                None => return bad("a folder that is not a short text"),
            },
        };
        let commands = match p.get("commands") {
            None => false,
            Some(toml::Value::Boolean(b)) => *b,
            Some(_) => return bad("commands is not true or false"),
        };
        let approved = hash_list(p.get("approved"))?;
        let mut file = BTreeMap::new();
        match p.get("file") {
            None => {}
            Some(toml::Value::Table(items)) => {
                if items.len() > MAX_SNAPSHOT_FILES {
                    return bad("a project with too many files");
                }
                for (name, hash) in items {
                    match hash.as_str() {
                        Some(h) if is_sha256_tag(h) && name.len() <= MAX_PATH => {
                            file.insert(name.clone(), h.to_owned());
                        }
                        _ => return bad("a file entry that is not a sha256 hash"),
                    }
                }
            }
            Some(_) => return bad("file is not a table"),
        }
        doc.projects.push(Entry {
            id: id.to_owned(),
            path: path.to_owned(),
            folder,
            files: files.to_owned(),
            file,
            commands,
            approved,
        });
    }
    Ok(doc)
}

/// A legacy entry's text: `<id> <folder> <path>` (id and folder hold no
/// space; the path may).
fn legacy_entry(key: &ProjectKey) -> Option<String> {
    let folder = key.folder()?;
    if key.id().contains(' ') || folder.contains(' ') {
        return None;
    }
    Some(format!("{} {folder} {}", key.id(), key.path()))
}

/// The path of a legacy entry, if it is well formed.
fn legacy_path(entry: &str) -> Option<&str> {
    let mut parts = entry.splitn(3, ' ');
    let (id, folder, path) = (parts.next()?, parts.next()?, parts.next()?);
    (!id.is_empty() && !folder.is_empty() && !path.is_empty()).then_some(path)
}

/// The marker that the upgrade list was taken once (decision 2): a store
/// that goes missing later is recreated empty, never from the recent list.
pub const UPGRADED_MARKER: &str = "projects.upgraded";
/// The advisory lock every change takes (two hexe processes, or an
/// `approve` racing an `untrust`, never lose an update).
const LOCK_FILE: &str = "projects.lock";

/// Why a change to the store was not saved.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProjectTrustError {
    /// Writing failed (the OS reason).
    #[error("cannot save {PROJECT_TRUST_FILE}: {0}")]
    Write(String),
    /// The command-bearing files could not be hashed: nothing to trust.
    #[error("cannot trust the project: {0}")]
    Snapshot(SnapshotError),
    /// The project's id or folder could not be read.
    #[error("cannot trust the project: {0}")]
    Key(String),
    /// Not a `sha256:` hash.
    #[error("not a command hash")]
    BadHash,
    /// An approval for a project that is not trusted with commands.
    #[error("the project is not trusted with commands")]
    NotTrusted,
}

/// Where an approved command was approved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalScope<'a> {
    /// A recipe of the user's global library (or one from a share string
    /// or a file).
    Global,
    /// A recipe of this project (trusted with commands).
    Project(&'a ProjectKey),
}

/// The project trust file at one path. Every call does file I/O.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectTrustStore {
    path: PathBuf,
    data_dir: PathBuf,
}

impl ProjectTrustStore {
    /// The store at `<data dir>/trust/projects.toml`.
    pub fn in_data_dir(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(PROJECT_TRUST_DIR).join(PROJECT_TRUST_FILE),
            data_dir: data_dir.to_owned(),
        }
    }

    /// Where it is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The store, `Ok(None)` when there is no file yet.
    fn read(&self) -> Result<Option<Doc>, String> {
        match fsutil::read_bounded(&self.path, MAX_PROJECT_TRUST_BYTES) {
            Ok(bytes) => parse(&bytes).map(Some),
            Err(fsutil::ReadError::NotFound) => Ok(None),
            Err(fsutil::ReadError::TooLarge(_)) => Err("too large".to_owned()),
            Err(fsutil::ReadError::NotAFile) => Err("not a regular file".to_owned()),
            Err(fsutil::ReadError::Io(e)) => Err(fsutil::io_reason(&e)),
        }
    }

    /// The store for a change: an unreadable one is replaced (it trusted
    /// nothing anyway); a missing one starts with the upgrade list the
    /// first time only.
    fn read_for_change(&self) -> Doc {
        match self.read() {
            Ok(Some(doc)) => doc,
            Ok(None) => self.fresh_doc(),
            Err(why) => {
                tracing::warn!(file = %self.path.display(), "{PROJECT_TRUST_FILE} unreadable ({why}); it is replaced");
                Doc::default()
            }
        }
    }

    fn marker(&self) -> PathBuf {
        self.path.with_file_name(UPGRADED_MARKER)
    }

    /// A store for a missing file: the upgrade list the first time
    /// ([`UPGRADED_MARKER`] absent), else empty.
    fn fresh_doc(&self) -> Doc {
        if fs::symlink_metadata(self.marker()).is_ok() {
            Doc::default()
        } else {
            self.upgrade_doc()
        }
    }

    /// A new store with the recent projects of this machine as `legacy`
    /// (decision 2: projects already here at upgrade are trusted), each
    /// bound to its id and folder identity as they are now.
    fn upgrade_doc(&self) -> Doc {
        let recent = RecentProjects::load(&self.data_dir).unwrap_or_default();
        let legacy = recent
            .projects
            .iter()
            .filter_map(|p| ProjectKey::for_dir(&ProjectDir::new(&p.path)).ok())
            .filter_map(|k| legacy_entry(&k))
            .take(MAX_TRUSTED_PROJECTS)
            .collect();
        Doc {
            legacy,
            ..Doc::default()
        }
    }

    /// Holds the store's advisory lock until dropped (`None` where it
    /// cannot be had: the change goes on unlocked, as before).
    fn lock(&self) -> Option<fs::File> {
        let dir = self.path.parent()?;
        fsutil::create_private_dir_all(dir).ok()?;
        let mut o = fs::OpenOptions::new();
        o.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let file = o.open(dir.join(LOCK_FILE)).ok()?;
        #[cfg(unix)]
        rustix::fs::flock(&file, rustix::fs::FlockOperation::LockExclusive).ok()?;
        Some(file)
    }

    /// Creates the store with the upgrade list when there is none yet and
    /// the upgrade never ran (decision 2). Call it before a project opened
    /// now is added to the recent list, so a project first opened after
    /// the upgrade is never listed as one that was already here.
    pub fn ensure_created(&self) {
        let _lock = self.lock();
        if let Ok(None) = self.read() {
            if let Err(e) = self.write(self.fresh_doc()) {
                tracing::warn!(error = %e, "project trust store not created");
            }
        }
    }

    /// The trust of the project in `dir` as it is now. Creates the store on
    /// first use (the upgrade list) and records a legacy project as trusted
    /// on its first check.
    pub fn check(&self, dir: &ProjectDir) -> TrustReport {
        let snap = snapshot(dir.path());
        let key = ProjectKey::for_dir(dir);
        let _lock = self.lock();
        let doc = match self.read() {
            Ok(Some(doc)) => doc,
            Ok(None) => {
                let doc = self.fresh_doc();
                if let Err(e) = self.write(doc.clone()) {
                    tracing::warn!(error = %e, "project trust store not created");
                }
                doc
            }
            Err(why) => {
                return TrustReport {
                    state: TrustState::Untrusted(Untrusted::StoreUnreadable(why)),
                    approved: BTreeSet::new(),
                    global_approved: BTreeSet::new(),
                    snapshot: snap.ok(),
                }
            }
        };
        let untrusted = |why: Untrusted, snapshot: Option<FilesSnapshot>| TrustReport {
            state: TrustState::Untrusted(why),
            approved: BTreeSet::new(),
            global_approved: doc.global.clone(),
            snapshot,
        };
        let key = match key {
            Ok(k) => k,
            Err(why) => return untrusted(Untrusted::NoKey(why), snap.ok()),
        };
        let snap = match snap {
            Ok(s) => s,
            Err(e) => return untrusted(Untrusted::Unhashable(e), None),
        };
        if let Some(e) = doc.projects.iter().find(|e| e.is(&key)) {
            let state = if e.files == snap.digest() {
                TrustState::Trusted {
                    commands: e.commands,
                }
            } else {
                TrustState::Changed {
                    changed: snap.changed_since(&e.file),
                    commands: e.commands,
                }
            };
            let approved = if state.commands_trusted() {
                e.approved.clone()
            } else {
                BTreeSet::new()
            };
            return TrustReport {
                state,
                approved,
                global_approved: doc.global.clone(),
                snapshot: Some(snap),
            };
        }
        if legacy_entry(&key).is_some_and(|l| doc.legacy.contains(&l)) {
            // Upgrade: trusted as it is, once; the entry leaves the list.
            match self.trust_locked(&key, &snap, true) {
                Ok(()) => {
                    return TrustReport {
                        state: TrustState::Trusted { commands: true },
                        approved: BTreeSet::new(),
                        global_approved: doc.global.clone(),
                        snapshot: Some(snap),
                    }
                }
                Err(e) => tracing::warn!(error = %e, "legacy project not recorded as trusted"),
            }
        }
        untrusted(Untrusted::NotSeen, Some(snap))
    }

    /// Trusts the project `key` as `snap` shows it (`project.trust_all`
    /// with `commands`, `project.trust_without_commands` without). Its
    /// approvals are kept while the entry stays in the same folder.
    pub fn trust(
        &self,
        key: &ProjectKey,
        snap: &FilesSnapshot,
        commands: bool,
    ) -> Result<(), ProjectTrustError> {
        let _lock = self.lock();
        self.trust_locked(key, snap, commands)
    }

    /// [`Self::trust`] with the lock already held.
    fn trust_locked(
        &self,
        key: &ProjectKey,
        snap: &FilesSnapshot,
        commands: bool,
    ) -> Result<(), ProjectTrustError> {
        if key.folder().is_none() {
            return Err(ProjectTrustError::Key(
                "the project folder has no identity".into(),
            ));
        }
        let mut doc = self.read_for_change();
        let approved = doc
            .projects
            .iter()
            .find(|e| e.is(key))
            .map(|e| e.approved.clone())
            .unwrap_or_default();
        // Another project at this path, or this one in another folder,
        // goes: one entry per path.
        doc.projects.retain(|e| e.path != key.path());
        doc.legacy.retain(|p| legacy_path(p) != Some(key.path()));
        doc.projects.push(Entry {
            id: key.id().to_owned(),
            path: key.path().to_owned(),
            folder: key.folder().map(str::to_owned),
            files: snap.digest(),
            file: snap.files.clone(),
            commands,
            approved,
        });
        let over = doc.projects.len().saturating_sub(MAX_TRUSTED_PROJECTS);
        doc.projects.drain(..over);
        self.write(doc)
    }

    /// Trusts the project HEXE just created in `dir` (new, `Save project
    /// as…`, an adopted empty folder): the user made it here.
    pub fn trust_created(&self, dir: &ProjectDir) -> Result<(), ProjectTrustError> {
        let key = ProjectKey::for_dir(dir).map_err(ProjectTrustError::Key)?;
        let snap = snapshot(dir.path()).map_err(ProjectTrustError::Snapshot)?;
        self.trust(&key, &snap, true)
    }

    /// Re-records the files of a project that is trusted, after HEXE's own
    /// UI changed them (the user made the change here). `Ok(false)` when
    /// the project is not trusted in this folder (nothing written): a
    /// change by hand is never folded in this way.
    pub fn record_own_change(&self, dir: &ProjectDir) -> Result<bool, ProjectTrustError> {
        let key = ProjectKey::for_dir(dir).map_err(ProjectTrustError::Key)?;
        let snap = snapshot(dir.path()).map_err(ProjectTrustError::Snapshot)?;
        let _lock = self.lock();
        let Ok(Some(mut doc)) = self.read() else {
            return Ok(false);
        };
        let Some(e) = doc.projects.iter_mut().find(|e| e.is(&key)) else {
            return Ok(false);
        };
        e.files = snap.digest();
        e.file = snap.files;
        self.write(doc).map(|()| true)
    }

    /// Forgets the project `key` (`project.untrust`): it is untrusted from
    /// now on, its approvals gone. No entry: nothing written.
    pub fn untrust(&self, key: &ProjectKey) -> Result<(), ProjectTrustError> {
        let _lock = self.lock();
        let Ok(Some(mut doc)) = self.read() else {
            return Ok(());
        };
        let before = (doc.projects.len(), doc.legacy.len());
        doc.projects.retain(|e| e.path != key.path());
        doc.legacy.retain(|p| legacy_path(p) != Some(key.path()));
        if before == (doc.projects.len(), doc.legacy.len()) {
            return Ok(());
        }
        self.write(doc)
    }

    /// Records the command `hash` as approved (`Run and remember`): in
    /// global recipes, or in the project `key`, which must be trusted with
    /// commands in this folder.
    pub fn approve(&self, scope: ApprovalScope<'_>, hash: &str) -> Result<(), ProjectTrustError> {
        if !is_sha256_tag(hash) {
            return Err(ProjectTrustError::BadHash);
        }
        let _lock = self.lock();
        let mut doc = self.read_for_change();
        let set = match scope {
            ApprovalScope::Global => &mut doc.global,
            ApprovalScope::Project(key) => match doc.projects.iter_mut().find(|e| e.is(key)) {
                Some(e) if e.commands => &mut e.approved,
                _ => return Err(ProjectTrustError::NotTrusted),
            },
        };
        if set.len() >= MAX_APPROVED && !set.contains(hash) {
            // The oldest cannot be told apart in a set: refuse the new one
            // rather than drop an arbitrary approval.
            return Err(ProjectTrustError::Write(
                "too many approved commands".into(),
            ));
        }
        set.insert(hash.to_owned());
        self.write(doc)
    }

    /// The commands approved in global recipes (empty when the store is
    /// missing or unreadable).
    pub fn global_approved(&self) -> BTreeSet<String> {
        match self.read() {
            Ok(Some(doc)) => doc.global,
            _ => BTreeSet::new(),
        }
    }

    /// Drops every entry of the project folder `canonical`: hexe is
    /// deleting the project there.
    pub fn forget(&self, canonical: &Path) -> Result<(), ProjectTrustError> {
        let Some(path) = canonical.to_str() else {
            return Ok(());
        };
        let _lock = self.lock();
        let Ok(Some(mut doc)) = self.read() else {
            return Ok(());
        };
        let before = (doc.projects.len(), doc.legacy.len());
        doc.projects.retain(|e| e.path != path);
        doc.legacy.retain(|p| legacy_path(p) != Some(path));
        if before == (doc.projects.len(), doc.legacy.len()) {
            return Ok(());
        }
        self.write(doc)
    }

    fn write(&self, mut doc: Doc) -> Result<(), ProjectTrustError> {
        let mut text = to_toml(&doc);
        while text.len() as u64 > MAX_PROJECT_TRUST_BYTES && !doc.projects.is_empty() {
            doc.projects.remove(0);
            text = to_toml(&doc);
        }
        let write = |e: std::io::Error| ProjectTrustError::Write(fsutil::io_reason(&e));
        if let Some(dir) = self.path.parent() {
            fsutil::create_private_dir_all(dir).map_err(write)?;
        }
        fsutil::write_atomic(&self.path, text.as_bytes()).map_err(write)?;
        // The upgrade ran: a store deleted later never takes the recent
        // list again (it would trust projects first opened since).
        if fs::symlink_metadata(self.marker()).is_err() {
            fsutil::write_atomic(&self.marker(), b"# hexe: the project trust upgrade ran\n")
                .map_err(write)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "trust_tests.rs"]
mod tests;
