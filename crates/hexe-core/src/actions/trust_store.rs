//! Where "don't ask again" is kept: `<data dir>/trust/actions.toml`,
//! machine-local, mode 0600, written atomically (playtest PT-L3.0).
//!
//! ```toml
//! format = "hexe.action-trust/v1"
//!
//! [[project]]
//! id = "7c1e0f0a-…"                 # project.toml id
//! path = "/home/u/eng/acme"         # the folder's canonical path
//! folder = "2049:1835012:1765…"     # the folder's identity (device, inode, birth)
//! legacy_notice = true              # old manifest entries were announced
//!
//! [project.trusted]
//! "http.ffuf.common" = "3f1c…"      # PreparedAction::trust_key
//! ```
//!
//! **Never inside the project folder.** The record used to live in the
//! project manifest (`[settings.actions.trusted]`), so a project received
//! from someone else could arrive with entries that skip the first-run
//! confirmation of a tool action. An entry now counts only for a project
//! whose **id and canonical path** both match: a copied, received, moved
//! or renamed folder starts with none and asks again. Both halves are
//! predictable (a project re-sent with its old id and unpacked where the
//! deleted one was), so an entry is also bound to the **folder itself**
//! ([`folder_identity`]: device and inode, and the creation time where the
//! platform gives it): a folder that is not the one the answer was given
//! in trusts nothing and its entry is dropped. When hexe deletes a project
//! itself (a temporary one), its entries go too ([`TrustStore::forget`]).
//! Entries still found
//! in a manifest are not read and not migrated
//! ([`trust::legacy_entries`](super::trust::legacy_entries)).
//!
//! **Fail closed.** A file that is not exactly this format (another tag,
//! broken TOML, an unknown key, over [`MAX_TRUST_BYTES`], more than
//! [`MAX_TRUST_PROJECTS`] projects, not a regular file) trusts nothing:
//! [`TrustStore::load`] gives the empty set and a warning. The next answer
//! the user gives replaces the file (what is lost is only that other
//! projects ask once more).
//!
//! Two hexe processes that save at the same moment can lose one of the two
//! answers (read, change, rename); the action then asks again.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::trust::{TrustedActions, MAX_TRUSTED};
use crate::project::{fsutil, ProjectDir, ProjectId};

/// The store's folder inside the data directory.
pub const TRUST_DIR: &str = "trust";
/// The file's name in it.
pub const TRUST_FILE: &str = "actions.toml";
/// The format tag.
pub const TRUST_FORMAT: &str = "hexe.action-trust/v1";
/// Most projects kept; the one changed longest ago goes first.
pub const MAX_TRUST_PROJECTS: usize = 256;
/// Largest store file, in bytes.
pub const MAX_TRUST_BYTES: u64 = 8 * 1024 * 1024;
/// Longest action id or trust key kept, in bytes.
const MAX_WORD: usize = 512;
/// Longest project path kept, in bytes.
const MAX_PATH: usize = 4096;

/// Longest folder identity kept, in bytes.
const MAX_FOLDER: usize = 128;

/// The identity of the folder `meta` describes, beyond its path: device
/// and inode on unix, and the creation (birth) time where the platform
/// and file system give it. A folder deleted and made again at the same
/// path has another one (a reused inode still has a new birth time; where
/// there is no birth time, an inode reused at once is the case left).
pub fn folder_identity(meta: &std::fs::Metadata) -> String {
    let birth = meta
        .created()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or_else(|| "-".to_owned(), |d| d.as_nanos().to_string());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}:{birth}", meta.dev(), meta.ino())
    }
    #[cfg(not(unix))]
    {
        format!("-:-:{birth}")
    }
}

/// Which project an entry belongs to: its id, where its folder is, and
/// which folder that is ([`folder_identity`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectKey {
    id: String,
    path: String,
    folder: Option<String>,
}

impl ProjectKey {
    /// The key of project `id` in the folder `canonical` (an absolute,
    /// symlink-free path), not yet bound to the folder's identity
    /// ([`Self::with_folder`]; [`Self::for_dir`] does both). `None` when
    /// the path is not UTF-8 or too long: such a project's answers are
    /// kept for the session only.
    pub fn new(id: &ProjectId, canonical: &Path) -> Option<Self> {
        let path = canonical.to_str()?;
        (canonical.is_absolute() && path.len() <= MAX_PATH).then(|| Self {
            id: id.to_string(),
            path: path.to_owned(),
            folder: None,
        })
    }

    /// This key bound to the folder identity `folder` ([`folder_identity`]).
    pub fn with_folder(mut self, folder: String) -> Self {
        self.folder = (!folder.is_empty() && folder.len() <= MAX_FOLDER).then_some(folder);
        self
    }

    /// The project's id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The folder's canonical path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The folder's identity, when bound ([`Self::with_folder`]).
    pub fn folder(&self) -> Option<&str> {
        self.folder.as_deref()
    }

    /// The key of the project in `dir`: its manifest's id, the folder's
    /// canonical path and its identity, as they are now. Blocks.
    pub fn for_dir(dir: &ProjectDir) -> Result<Self, String> {
        let id = crate::project::read_id(dir).map_err(|e| e.to_string())?;
        let canonical = std::fs::canonicalize(dir.path()).map_err(|e| fsutil::io_reason(&e))?;
        let meta = std::fs::metadata(&canonical).map_err(|e| fsutil::io_reason(&e))?;
        let key = Self::new(&id, &canonical)
            .ok_or_else(|| "the project's path is not UTF-8".to_owned())?;
        Ok(key.with_folder(folder_identity(&meta)))
    }
}

/// Why an answer was not saved.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TrustStoreError {
    /// Writing failed (the OS reason).
    #[error("cannot save {TRUST_FILE}: {0}")]
    Write(String),
}

/// One project's record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Entry {
    id: String,
    path: String,
    /// The folder's identity when the entry was made; `None` (an entry
    /// written before it was recorded) never matches a real folder.
    folder: Option<String>,
    legacy_notice: bool,
    trusted: BTreeMap<String, String>,
}

impl Entry {
    /// The entry of the project `key`: same id, path **and** folder.
    fn is(&self, key: &ProjectKey) -> bool {
        self.same_place(key) && self.folder == key.folder
    }

    /// Same id and path, whichever folder (another folder there means the
    /// one the answers were given in is gone).
    fn same_place(&self, key: &ProjectKey) -> bool {
        self.id == key.id && self.path == key.path
    }
}

/// The file's content, oldest change first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Doc {
    projects: Vec<Entry>,
}

impl Doc {
    fn to_toml(&self) -> String {
        let mut doc = toml::Table::new();
        doc.insert("format".into(), toml::Value::String(TRUST_FORMAT.into()));
        let projects = self
            .projects
            .iter()
            .map(|e| {
                let mut t = toml::Table::new();
                t.insert("id".into(), toml::Value::String(e.id.clone()));
                t.insert("path".into(), toml::Value::String(e.path.clone()));
                if let Some(folder) = &e.folder {
                    t.insert("folder".into(), toml::Value::String(folder.clone()));
                }
                if e.legacy_notice {
                    t.insert("legacy_notice".into(), toml::Value::Boolean(true));
                }
                let trusted: toml::Table = e
                    .trusted
                    .iter()
                    .map(|(k, v)| (k.clone(), toml::Value::String(v.clone())))
                    .collect();
                t.insert("trusted".into(), toml::Value::Table(trusted));
                toml::Value::Table(t)
            })
            .collect();
        doc.insert("project".into(), toml::Value::Array(projects));
        let text = toml::to_string(&doc).unwrap_or_default();
        format!(
            "# Tool actions confirmed with \"don't ask again\", per project on this\n\
             # machine. Written by hexe; delete the file to be asked again.\n\n{text}"
        )
    }
}

/// Parses a store file. Pure, bounded, never panics; anything not exactly
/// this format is an error (the reason, for the warning).
fn parse(bytes: &[u8]) -> Result<Doc, String> {
    let bad = |why: &str| Err(why.to_owned());
    if bytes.len() as u64 > MAX_TRUST_BYTES {
        return bad("too large");
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return bad("not UTF-8");
    };
    let Ok(doc) = toml::from_str::<toml::Table>(text) else {
        return bad("not TOML");
    };
    if doc.get("format").and_then(toml::Value::as_str) != Some(TRUST_FORMAT) {
        return bad("another format");
    }
    if doc.keys().any(|k| k != "format" && k != "project") {
        return bad("an unknown key");
    }
    let mut out = Doc::default();
    let Some(projects) = doc.get("project") else {
        return Ok(out);
    };
    let Some(projects) = projects.as_array() else {
        return bad("project is not a list");
    };
    if projects.len() > MAX_TRUST_PROJECTS {
        return bad("too many projects");
    }
    for p in projects {
        let Some(t) = p.as_table() else {
            return bad("a project that is not a table");
        };
        if t.keys().any(|k| {
            !matches!(
                k.as_str(),
                "id" | "path" | "folder" | "legacy_notice" | "trusted"
            )
        }) {
            return bad("a project with an unknown key");
        }
        let word = |key: &str, max: usize| {
            t.get(key)
                .and_then(toml::Value::as_str)
                .filter(|s| !s.is_empty() && s.len() <= max)
        };
        let (Some(id), Some(path)) = (word("id", MAX_WORD), word("path", MAX_PATH)) else {
            return bad("a project without an id or a path");
        };
        let folder = match t.get("folder") {
            None => None,
            Some(v) => match v
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= MAX_FOLDER)
            {
                Some(f) => Some(f.to_owned()),
                None => return bad("a folder that is not a short text"),
            },
        };
        let legacy_notice = match t.get("legacy_notice") {
            None => false,
            Some(toml::Value::Boolean(b)) => *b,
            Some(_) => return bad("legacy_notice is not true or false"),
        };
        let mut trusted = BTreeMap::new();
        match t.get("trusted") {
            None => {}
            Some(toml::Value::Table(entries)) => {
                if entries.len() > MAX_TRUSTED {
                    return bad("a project with too many actions");
                }
                for (action, key) in entries {
                    let Some(key) = key.as_str() else {
                        return bad("a trust key that is not text");
                    };
                    if action.len() > MAX_WORD || key.len() > MAX_WORD {
                        return bad("an entry that is too long");
                    }
                    trusted.insert(action.clone(), key.to_owned());
                }
            }
            Some(_) => return bad("trusted is not a table"),
        }
        out.projects.push(Entry {
            id: id.to_owned(),
            path: path.to_owned(),
            folder,
            legacy_notice,
            trusted,
        });
    }
    Ok(out)
}

/// What the store holds for one project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadedTrust {
    /// The actions that do not ask (none when the store is unreadable).
    pub trusted: TrustedActions,
    /// The manifest's old entries were already announced for this project.
    pub legacy_noticed: bool,
    /// Why the store could not be read (it then trusts nothing).
    pub warning: Option<String>,
}

/// The store file at one path. Every call does file I/O: call it off the
/// async threads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustStore {
    path: PathBuf,
}

impl TrustStore {
    /// The store at `<data dir>/trust/actions.toml`.
    pub fn in_data_dir(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(TRUST_DIR).join(TRUST_FILE),
        }
    }

    /// The store at `path`.
    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    /// Where it is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read(&self) -> Result<Doc, String> {
        match fsutil::read_bounded(&self.path, MAX_TRUST_BYTES) {
            Ok(bytes) => parse(&bytes),
            Err(fsutil::ReadError::NotFound) => Ok(Doc::default()),
            Err(fsutil::ReadError::TooLarge(_)) => Err("too large".to_owned()),
            Err(fsutil::ReadError::NotAFile) => Err("not a regular file".to_owned()),
            Err(fsutil::ReadError::Io(e)) => Err(fsutil::io_reason(&e)),
        }
    }

    /// What is recorded for the project `key`: nothing for a project the
    /// store has not seen at this path with this id in this very folder,
    /// and nothing (with a warning) when the file cannot be trusted. An
    /// entry of the same id and path but another folder (the one it was
    /// given in was deleted) is dropped from the file.
    pub fn load(&self, key: &ProjectKey) -> LoadedTrust {
        let stale = |e: &Entry| e.same_place(key) && !e.is(key);
        match self.read() {
            Ok(doc) => {
                if doc.projects.iter().any(stale) {
                    if let Err(e) = self.drop_where(stale) {
                        tracing::warn!("a stale trust entry was not dropped: {e}");
                    }
                }
                doc.projects
                    .into_iter()
                    .find(|e| e.is(key))
                    .map(|e| LoadedTrust {
                        trusted: TrustedActions::from_entries(e.trusted),
                        legacy_noticed: e.legacy_notice,
                        warning: None,
                    })
                    .unwrap_or_default()
            }
            Err(why) => LoadedTrust {
                warning: Some(format!("{TRUST_FILE} unreadable ({why})")),
                ..LoadedTrust::default()
            },
        }
    }

    /// Records `trusted` as the whole set of the project `key`.
    pub fn save(&self, key: &ProjectKey, trusted: &TrustedActions) -> Result<(), TrustStoreError> {
        self.update(key, |e| {
            e.trusted = trusted
                .iter()
                .filter(|(action, k)| action.len() <= MAX_WORD && k.len() <= MAX_WORD)
                .map(|(action, k)| (action.to_owned(), k.to_owned()))
                .collect();
        })
    }

    /// Records that the old manifest entries of the project `key` were
    /// announced, so it is said once.
    pub fn note_legacy(&self, key: &ProjectKey) -> Result<(), TrustStoreError> {
        self.update(key, |e| e.legacy_notice = true)
    }

    /// Drops every entry of the project folder `canonical` (an absolute,
    /// symlink-free path): hexe is deleting the project there, so nothing
    /// put in its place later inherits its answers. No file, or no entry
    /// for it: nothing is written.
    pub fn forget(&self, canonical: &Path) -> Result<(), TrustStoreError> {
        let Some(path) = canonical.to_str() else {
            return Ok(());
        };
        self.drop_where(|e| e.path == path)
    }

    /// Removes the entries `gone` matches and writes the file back when
    /// one was there. An unreadable file is left as it is (it trusts
    /// nothing already).
    fn drop_where(&self, gone: impl Fn(&Entry) -> bool) -> Result<(), TrustStoreError> {
        let Ok(mut doc) = self.read() else {
            return Ok(());
        };
        let before = doc.projects.len();
        doc.projects.retain(|e| !gone(e));
        if doc.projects.len() == before {
            return Ok(());
        }
        self.write(doc)
    }

    /// Reads the file, changes the entry of `key` and writes it back
    /// (atomic, 0600, the folder created owner-only). An unreadable file
    /// counts as empty and is replaced.
    fn update(
        &self,
        key: &ProjectKey,
        change: impl FnOnce(&mut Entry),
    ) -> Result<(), TrustStoreError> {
        let mut doc = self.read().unwrap_or_else(|why| {
            tracing::warn!(
                file = %self.path.display(),
                "{TRUST_FILE} unreadable ({why}); it is replaced"
            );
            Doc::default()
        });
        let mut entry = match doc.projects.iter().position(|e| e.is(key)) {
            Some(i) => doc.projects.remove(i),
            None => Entry {
                id: key.id.clone(),
                path: key.path.clone(),
                folder: key.folder.clone(),
                ..Entry::default()
            },
        };
        // Another project's record for this folder is dead: that project
        // is no longer there.
        doc.projects.retain(|e| e.path != key.path);
        change(&mut entry);
        if entry.legacy_notice || !entry.trusted.is_empty() {
            doc.projects.push(entry);
        }
        let over = doc.projects.len().saturating_sub(MAX_TRUST_PROJECTS);
        doc.projects.drain(..over);
        self.write(doc)
    }

    /// Writes `doc` (atomic, 0600, the folder created owner-only), the
    /// oldest projects dropped while it is over [`MAX_TRUST_BYTES`].
    fn write(&self, mut doc: Doc) -> Result<(), TrustStoreError> {
        let mut text = doc.to_toml();
        while text.len() as u64 > MAX_TRUST_BYTES && doc.projects.len() > 1 {
            doc.projects.remove(0);
            text = doc.to_toml();
        }
        let write = |e: std::io::Error| TrustStoreError::Write(fsutil::io_reason(&e));
        if let Some(dir) = self.path.parent() {
            fsutil::create_private_dir_all(dir).map_err(write)?;
        }
        fsutil::write_atomic(&self.path, text.as_bytes()).map_err(write)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::ActionClass;

    fn key(id_byte: u8, path: &str) -> ProjectKey {
        let id: ProjectId = format!("{id_byte:02x}000000-0000-4000-8000-000000000000")
            .parse()
            .unwrap();
        ProjectKey::new(&id, Path::new(path)).unwrap()
    }

    fn set(pairs: &[(&str, &str)]) -> TrustedActions {
        let mut t = TrustedActions::new();
        for (id, k) in pairs {
            assert!(t.trust(id, k, ActionClass::Active));
        }
        t
    }

    #[test]
    fn an_answer_persists_for_the_same_id_and_path_only() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TrustStore::in_data_dir(tmp.path());
        assert_eq!(
            store.path(),
            tmp.path().join("trust").join("actions.toml").as_path()
        );
        let here = key(1, "/eng/acme");
        assert_eq!(store.load(&here), LoadedTrust::default());
        store.save(&here, &set(&[("http.ffuf", "k1")])).unwrap();

        // A new store object (a restart) still has it.
        let again = TrustStore::in_data_dir(tmp.path()).load(&here);
        assert!(again.trusted.is_trusted("http.ffuf", "k1"));
        assert!(!again.trusted.is_trusted("http.ffuf", "other"));
        assert_eq!(again.warning, None);

        // The same id in another folder (moved, copied) and another id in
        // this folder (a received project put in its place) have none.
        assert!(store.load(&key(1, "/eng/acme-moved")).trusted.is_empty());
        assert!(store.load(&key(2, "/eng/acme")).trusted.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn the_file_and_its_folder_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let store = TrustStore::in_data_dir(tmp.path());
        store.save(&key(1, "/p"), &set(&[("a", "k")])).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(store.path()), 0o600);
        assert_eq!(mode(&tmp.path().join("trust")), 0o700);
        // Rewritten, not appended; no temporary file is left behind.
        store.save(&key(1, "/p"), &set(&[("b", "k")])).unwrap();
        assert_eq!(mode(store.path()), 0o600);
        let names: Vec<_> = std::fs::read_dir(tmp.path().join("trust"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, [std::ffi::OsString::from("actions.toml")]);
        let back = store.load(&key(1, "/p")).trusted;
        assert!(back.is_trusted("b", "k") && !back.is_trusted("a", "k"));
    }

    #[test]
    fn projects_keep_separate_sets_and_the_notice_flag() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TrustStore::in_data_dir(tmp.path());
        let (a, b) = (key(1, "/a"), key(2, "/b"));
        store.save(&a, &set(&[("x", "ka")])).unwrap();
        store.note_legacy(&b).unwrap();
        store.save(&b, &set(&[("x", "kb")])).unwrap();
        let (la, lb) = (store.load(&a), store.load(&b));
        assert!(la.trusted.is_trusted("x", "ka") && !la.legacy_noticed);
        assert!(lb.trusted.is_trusted("x", "kb") && lb.legacy_noticed);
        // Emptying a set without a flag drops the record.
        store.save(&a, &TrustedActions::new()).unwrap();
        let text = std::fs::read_to_string(store.path()).unwrap();
        assert!(!text.contains("\"/a\""), "{text}");
        assert!(text.contains("\"/b\""), "{text}");
        // A new project in a known folder replaces the old record there.
        store.save(&key(3, "/b"), &set(&[("y", "k3")])).unwrap();
        assert!(store.load(&b).trusted.is_empty());
        assert!(!store.load(&b).legacy_noticed);
    }

    #[test]
    fn a_corrupt_store_trusts_nothing_and_is_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TrustStore::in_data_dir(tmp.path());
        let here = key(1, "/eng/acme");
        store.save(&here, &set(&[("a", "k")])).unwrap();
        let good = std::fs::read_to_string(store.path()).unwrap();
        let other_format = good.replace(TRUST_FORMAT, "hexe.action-trust/v9");
        let unknown_key = format!("{good}\n[extra]\nx = 1\n");
        let wrong_type = good.replace("\"k\"", "7");
        let huge = "x".repeat(MAX_TRUST_BYTES as usize + 1);
        for (bad, why) in [
            ("\u{0}\u{1}not toml [[[", "not TOML"),
            ("", "another format"),
            (other_format.as_str(), "another format"),
            (unknown_key.as_str(), "an unknown key"),
            (wrong_type.as_str(), "a trust key that is not text"),
            (
                "format = \"hexe.action-trust/v1\"\nproject = 3\n",
                "project is not a list",
            ),
            (
                "format = \"hexe.action-trust/v1\"\n[[project]]\nid = \"x\"\n",
                "a project without an id or a path",
            ),
            (huge.as_str(), "too large"),
        ] {
            std::fs::write(store.path(), bad).unwrap();
            let loaded = store.load(&here);
            assert!(loaded.trusted.is_empty(), "{why}");
            assert_eq!(
                loaded.warning.as_deref(),
                Some(format!("actions.toml unreadable ({why})").as_str())
            );
        }
        std::fs::write(store.path(), [0xff, 0xfe, 0x00]).unwrap();
        assert!(store.load(&here).warning.is_some());
        // Not a regular file: nothing trusted, no panic, no hang.
        std::fs::remove_file(store.path()).unwrap();
        std::fs::create_dir(store.path()).unwrap();
        assert!(store.load(&here).warning.is_some());
        assert!(store.save(&here, &set(&[("a", "k")])).is_err());
        std::fs::remove_dir(store.path()).unwrap();
        // The next answer replaces a corrupt file.
        std::fs::write(store.path(), "garbage").unwrap();
        store.save(&here, &set(&[("b", "k2")])).unwrap();
        let loaded = store.load(&here);
        assert_eq!(loaded.warning, None);
        assert!(loaded.trusted.is_trusted("b", "k2"));
        assert!(!loaded.trusted.is_trusted("a", "k"));
    }

    /// Makes a project in `dir` with the manifest `manifest` (a copy of
    /// another one: the same id) or a fresh one, and gives its key.
    fn project_at(dir: &Path, manifest: Option<&[u8]>) -> (ProjectKey, Vec<u8>) {
        use crate::project::{OpenMode, Project};
        match manifest {
            Some(bytes) => {
                std::fs::create_dir(dir).unwrap();
                std::fs::write(ProjectDir::new(dir).manifest(), bytes).unwrap();
            }
            None => drop(Project::open(dir, OpenMode::Create).unwrap()),
        }
        let pdir = ProjectDir::new(dir);
        let bytes = std::fs::read(pdir.manifest()).unwrap();
        (ProjectKey::for_dir(&pdir).unwrap(), bytes)
    }

    /// PT-L3.0 QA: the id and the path are both predictable, so a project
    /// deleted and sent again (same id) into the same place must not get
    /// the old answers back.
    #[test]
    fn a_folder_made_again_at_the_same_path_with_the_same_id_asks_again() {
        let data = tempfile::tempdir().unwrap();
        let store = TrustStore::in_data_dir(data.path());
        let dir = data.path().join("projects").join("acme");
        std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
        let (old, manifest) = project_at(&dir, None);
        store.save(&old, &set(&[("http.ffuf", "k1")])).unwrap();
        assert!(store.load(&old).trusted.is_trusted("http.ffuf", "k1"));

        std::fs::remove_dir_all(&dir).unwrap();
        let (new, _) = project_at(&dir, Some(&manifest));
        assert_eq!((&new.id, &new.path), (&old.id, &old.path), "same id, path");
        if new.folder == old.folder {
            // No birth time here and the inode came back at once: the
            // purge on delete (temporary::discard) is what covers it.
            eprintln!("skipped: the file system gives the same folder identity");
            return;
        }
        let loaded = store.load(&new);
        assert!(loaded.trusted.is_empty(), "the new folder asks again");
        assert!(!loaded.legacy_noticed);
        // The dead entry is dropped from the file.
        let text = std::fs::read_to_string(store.path()).unwrap();
        assert!(!text.contains("http.ffuf"), "{text}");
        // An entry written before folders were recorded never matches.
        let legacy = format!(
            "format = \"{TRUST_FORMAT}\"\n[[project]]\nid = \"{}\"\npath = \"{}\"\n\
             [project.trusted]\n\"a\" = \"k\"\n",
            new.id, new.path
        );
        std::fs::write(store.path(), legacy).unwrap();
        assert!(store.load(&new).trusted.is_empty());
        assert_eq!(store.load(&new).warning, None);
    }

    #[test]
    fn forgetting_a_folder_drops_its_entries_only() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TrustStore::in_data_dir(tmp.path());
        // No file: nothing is written.
        store.forget(Path::new("/a")).unwrap();
        assert!(!store.path().exists());
        let (a, b) = (key(1, "/a"), key(2, "/b"));
        store.save(&a, &set(&[("x", "k")])).unwrap();
        store.save(&b, &set(&[("x", "k")])).unwrap();
        store.forget(Path::new("/a")).unwrap();
        assert!(store.load(&a).trusted.is_empty());
        assert!(store.load(&b).trusted.is_trusted("x", "k"));
        // A folder identity that is not a short text is not this format.
        let text = std::fs::read_to_string(store.path()).unwrap();
        let bad = text.replace("path = \"/b\"", "path = \"/b\"\nfolder = 3");
        std::fs::write(store.path(), bad).unwrap();
        assert_eq!(
            store.load(&b).warning.as_deref(),
            Some("actions.toml unreadable (a folder that is not a short text)")
        );
    }

    #[test]
    fn the_store_is_bounded() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TrustStore::in_data_dir(tmp.path());
        for i in 0..=MAX_TRUST_PROJECTS {
            store
                .save(&key(1, &format!("/p/{i}")), &set(&[("a", "k")]))
                .unwrap();
        }
        // The oldest went; the newest and the second oldest are there.
        assert!(store.load(&key(1, "/p/0")).trusted.is_empty());
        assert!(store.load(&key(1, "/p/1")).trusted.is_trusted("a", "k"));
        let last = format!("/p/{MAX_TRUST_PROJECTS}");
        assert!(store.load(&key(1, &last)).trusted.is_trusted("a", "k"));
        // A file with more projects than the cap is not read.
        let mut doc = Doc::default();
        for i in 0..=MAX_TRUST_PROJECTS {
            doc.projects.push(Entry {
                id: "i".into(),
                path: format!("/q/{i}"),
                folder: None,
                legacy_notice: true,
                trusted: BTreeMap::new(),
            });
        }
        assert_eq!(
            parse(doc.to_toml().as_bytes()),
            Err("too many projects".to_owned())
        );
        // Relative, over-long and (on unix) non-UTF-8 paths have no key.
        let id: ProjectId = "01000000-0000-4000-8000-000000000000".parse().unwrap();
        assert!(ProjectKey::new(&id, Path::new("relative/p")).is_none());
        let long = format!("/{}", "x".repeat(MAX_PATH));
        assert!(ProjectKey::new(&id, Path::new(&long)).is_none());
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let raw = std::ffi::OsStr::from_bytes(b"/p/\xff");
            assert!(ProjectKey::new(&id, Path::new(raw)).is_none());
        }
    }

    proptest::proptest! {
        /// Any bytes: a set or a reason, never a panic.
        #[test]
        fn parsing_never_panics(bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..512)) {
            let _ = parse(&bytes);
        }
    }
}
