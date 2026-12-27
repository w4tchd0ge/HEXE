//! Machine-local consent for what a project folder asks to switch on
//! (MR review, user 2026-12-15): `<data dir>/trust/consent.toml`, 0600,
//! written atomically, the PT-L3.0 pattern of
//! [`TrustStore`](crate::actions::TrustStore).
//!
//! ```toml
//! format = "hexe.project-consent/v1"
//!
//! [[project]]
//! id = "7c1e0f0a-…"               # project.toml id
//! path = "/home/u/eng/acme"       # the folder's canonical path
//! folder = "2049:1835012:1765…"   # the folder's identity (device, inode, birth)
//!
//! [project.granted]
//! "proxy-rule:no-gzip" = "9b2e…"  # item → fingerprint of what was allowed
//! ```
//!
//! A project file can carry things that act on this machine the moment
//! the project opens (a proxy rule rewrites every request). Such an item
//! runs only once the user allowed it **here**: an entry counts for the
//! project whose id, canonical path **and** folder identity all match
//! ([`ProjectKey`]), and only for the exact content it was given for (its
//! fingerprint, chosen by the caller). A copied, received, moved or
//! re-created folder, or an item whose content changed, asks again.
//! Consent is never read from inside the project folder, so a project
//! cannot consent for itself.
//!
//! **Generic.** Items are `<kind>:<id>` strings with any fingerprint: the
//! proxy's match-and-replace rules use `proxy-rule:<id>`
//! ([`crate::hooks::rules::consent_item`]); the project's browser
//! extensions (BX-E) use `browser-ext:<name>`
//! ([`crate::browser::user_ext::consent_item`]) with the fingerprint of the
//! folder's path and content hash. Oracle's answers (QA-3105) are
//! `oracle-server:<url>`, `oracle-provider:<plugin>`,
//! `oracle-host:<plugin>:<host>` and `oracle-client`, the last with the
//! fingerprint of the client made on this machine
//! ([`crate::oast::ClientState::fingerprint`]).
//!
//! **Fail closed.** A file that is not exactly this format (another tag,
//! broken TOML, an unknown key, too large, too many entries, not a regular
//! file) consents to nothing: [`ConsentStore::load`] gives the empty set
//! and a warning; the next grant sets the damaged file aside as
//! `consent.toml.bad` and starts a new one. A file that cannot be read at
//! all (no permission) is left alone, and the grant is not saved. Changes
//! hold `consent.lock`, so two hexe processes never lose one. Every call
//! does file I/O: call it off the async threads.
//!
//! **Moves.** Only HEXE's own move of a project ([`ConsentStore::carry`],
//! `Save project as…`) takes the record along. A folder moved or copied
//! outside HEXE asks again.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::actions::ProjectKey;
use crate::project::fsutil;

/// The store's folder inside the data directory (shared with the action
/// trust store).
pub const CONSENT_DIR: &str = "trust";
/// The file's name in it.
pub const CONSENT_FILE: &str = "consent.toml";
/// The advisory lock every change takes.
const LOCK_FILE: &str = "consent.lock";
/// The format tag.
pub const CONSENT_FORMAT: &str = "hexe.project-consent/v1";
/// Most projects kept; the one changed longest ago goes first.
pub const MAX_CONSENT_PROJECTS: usize = 256;
/// Most items kept per project.
pub const MAX_CONSENT_ITEMS: usize = 1024;
/// Largest store file, in bytes.
pub const MAX_CONSENT_BYTES: u64 = 8 * 1024 * 1024;
/// Longest item or fingerprint, in bytes.
const MAX_WORD: usize = 512;
/// Longest project path kept, in bytes.
const MAX_PATH: usize = 4096;
/// Longest folder identity kept, in bytes.
const MAX_FOLDER: usize = 128;

/// The hex SHA-256 of `parts` (each length-prefixed, so no two different
/// lists hash alike): a fingerprint for [`ConsentStore::grant`].
pub fn fingerprint(parts: &[&[u8]]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_le_bytes());
        h.update(p);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// What the store holds for one project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Consent {
    granted: BTreeMap<String, String>,
    /// Why the store could not be read (it then consents to nothing).
    pub warning: Option<String>,
}

impl Consent {
    /// True when `item` was allowed with exactly this `fingerprint`.
    pub fn allows(&self, item: &str, fingerprint: &str) -> bool {
        self.granted.get(item).is_some_and(|f| f == fingerprint)
    }

    /// True when `item` was allowed with any fingerprint (its content has
    /// changed since when [`Self::allows`] says no).
    pub fn knows(&self, item: &str) -> bool {
        self.granted.contains_key(item)
    }

    /// Records `item` as allowed with `fingerprint` (in memory: a session
    /// without a store, or before the file is written).
    pub fn grant(&mut self, item: &str, fingerprint: &str) {
        if self.granted.len() < MAX_CONSENT_ITEMS || self.granted.contains_key(item) {
            self.granted.insert(item.to_owned(), fingerprint.to_owned());
        }
    }

    /// Every allowed item and its fingerprint.
    pub fn items(&self) -> Vec<(String, String)> {
        self.granted
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    /// True when nothing is allowed.
    pub fn is_empty(&self) -> bool {
        self.granted.is_empty()
    }
}

/// One project's record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Entry {
    id: String,
    path: String,
    folder: Option<String>,
    granted: BTreeMap<String, String>,
}

impl Entry {
    /// Same id, path and folder (an entry without a folder never matches).
    fn is(&self, key: &ProjectKey) -> bool {
        self.same_place(key) && self.folder.is_some() && self.folder.as_deref() == key.folder()
    }

    fn same_place(&self, key: &ProjectKey) -> bool {
        self.id == key.id() && self.path == key.path()
    }
}

fn to_toml(projects: &[Entry]) -> String {
    let mut doc = toml::Table::new();
    doc.insert("format".into(), toml::Value::String(CONSENT_FORMAT.into()));
    let list = projects
        .iter()
        .map(|e| {
            let mut t = toml::Table::new();
            t.insert("id".into(), toml::Value::String(e.id.clone()));
            t.insert("path".into(), toml::Value::String(e.path.clone()));
            if let Some(f) = &e.folder {
                t.insert("folder".into(), toml::Value::String(f.clone()));
            }
            let granted: toml::Table = e
                .granted
                .iter()
                .map(|(k, v)| (k.clone(), toml::Value::String(v.clone())))
                .collect();
            t.insert("granted".into(), toml::Value::Table(granted));
            toml::Value::Table(t)
        })
        .collect();
    doc.insert("project".into(), toml::Value::Array(list));
    let text = toml::to_string(&doc).unwrap_or_default();
    format!(
        "# What projects may switch on, allowed per project on this machine.\n\
         # Written by hexe; delete the file to be asked again.\n\n{text}"
    )
}

/// Parses a store file. Pure, bounded, never panics; anything not exactly
/// this format is an error (the reason, for the warning).
fn parse(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    let bad = |why: &str| Err(why.to_owned());
    if bytes.len() as u64 > MAX_CONSENT_BYTES {
        return bad("too large");
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return bad("not UTF-8");
    };
    let Ok(doc) = toml::from_str::<toml::Table>(text) else {
        return bad("not TOML");
    };
    if doc.get("format").and_then(toml::Value::as_str) != Some(CONSENT_FORMAT) {
        return bad("another format");
    }
    if doc.keys().any(|k| k != "format" && k != "project") {
        return bad("an unknown key");
    }
    let Some(projects) = doc.get("project") else {
        return Ok(Vec::new());
    };
    let Some(projects) = projects.as_array() else {
        return bad("project is not a list");
    };
    if projects.len() > MAX_CONSENT_PROJECTS {
        return bad("too many projects");
    }
    let mut out = Vec::with_capacity(projects.len());
    for p in projects {
        let Some(t) = p.as_table() else {
            return bad("a project that is not a table");
        };
        if t.keys()
            .any(|k| !matches!(k.as_str(), "id" | "path" | "folder" | "granted"))
        {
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
            Some(_) => match word("folder", MAX_FOLDER) {
                Some(f) => Some(f.to_owned()),
                None => return bad("a folder that is not a short text"),
            },
        };
        let mut granted = BTreeMap::new();
        match t.get("granted") {
            None => {}
            Some(toml::Value::Table(items)) => {
                if items.len() > MAX_CONSENT_ITEMS {
                    return bad("a project with too many items");
                }
                for (item, fp) in items {
                    let Some(fp) = fp.as_str() else {
                        return bad("a fingerprint that is not text");
                    };
                    if item.len() > MAX_WORD || fp.len() > MAX_WORD {
                        return bad("an entry that is too long");
                    }
                    granted.insert(item.clone(), fp.to_owned());
                }
            }
            Some(_) => return bad("granted is not a table"),
        }
        out.push(Entry {
            id: id.to_owned(),
            path: path.to_owned(),
            folder,
            granted,
        });
    }
    Ok(out)
}

/// Why a grant was not saved.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConsentError {
    /// Writing failed (the OS reason).
    #[error("cannot save {CONSENT_FILE}: {0}")]
    Write(String),
}

/// Why the file gives no entries.
enum Unreadable {
    /// It was read, or is no regular file, and is not a consent file.
    Damaged(String),
    /// It could not be read; it may be fine.
    Io(String),
}

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Damaged(why) | Self::Io(why)) = self;
        f.write_str(why)
    }
}

/// The consent file at one path. Every call does file I/O.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsentStore {
    path: PathBuf,
}

impl ConsentStore {
    /// The store at `<data dir>/trust/consent.toml`.
    pub fn in_data_dir(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(CONSENT_DIR).join(CONSENT_FILE),
        }
    }

    /// Where it is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read(&self) -> Result<Vec<Entry>, Unreadable> {
        match fsutil::read_bounded(&self.path, MAX_CONSENT_BYTES) {
            Ok(bytes) => parse(&bytes).map_err(Unreadable::Damaged),
            Err(fsutil::ReadError::NotFound) => Ok(Vec::new()),
            Err(fsutil::ReadError::TooLarge(_)) => Err(Unreadable::Damaged("too large".to_owned())),
            Err(fsutil::ReadError::NotAFile) => {
                Err(Unreadable::Damaged("not a regular file".to_owned()))
            }
            Err(fsutil::ReadError::Io(e)) => Err(Unreadable::Io(fsutil::io_reason(&e))),
        }
    }

    /// The entries for a grant (lock held): a damaged file is moved aside,
    /// never overwritten; one that cannot be read stays and is an error.
    fn read_for_grant(&self) -> Result<Vec<Entry>, ConsentError> {
        let why = match self.read() {
            Ok(list) => return Ok(list),
            Err(Unreadable::Io(why)) => return Err(ConsentError::Write(why)),
            Err(Unreadable::Damaged(why)) => why,
        };
        let aside = fsutil::quarantine(&self.path).map_err(|e| {
            ConsentError::Write(format!(
                "damaged ({why}) and not moved aside: {}",
                fsutil::io_reason(&e)
            ))
        })?;
        tracing::warn!(file = %aside.display(), "{CONSENT_FILE} damaged ({why}); set aside");
        Ok(Vec::new())
    }

    /// Holds the store's advisory lock until dropped (`None` where it
    /// cannot be had: the change goes on unlocked).
    fn lock(&self) -> Option<std::fs::File> {
        fsutil::lock_exclusive(self.path.parent()?, LOCK_FILE)
    }

    /// What the project `key` was allowed on this machine: nothing for a
    /// project not seen with this id at this path in this very folder, and
    /// nothing (with a warning) when the file cannot be read.
    pub fn load(&self, key: &ProjectKey) -> Consent {
        match self.read() {
            Ok(list) => list
                .into_iter()
                .find(|e| e.is(key))
                .map(|e| Consent {
                    granted: e.granted,
                    warning: None,
                })
                .unwrap_or_default(),
            Err(why) => Consent {
                warning: Some(format!("{CONSENT_FILE} unreadable ({why})")),
                ..Consent::default()
            },
        }
    }

    /// Records `items` (item, fingerprint) as allowed for the project
    /// `key`, over what it had for them. Entries for the same id and path
    /// in another folder, or another project at this path, are dropped.
    pub fn grant(&self, key: &ProjectKey, items: &[(String, String)]) -> Result<(), ConsentError> {
        let _lock = self.lock();
        let mut list = self.read_for_grant()?;
        let mut entry = match list.iter().position(|e| e.is(key)) {
            Some(i) => list.remove(i),
            None => Entry {
                id: key.id().to_owned(),
                path: key.path().to_owned(),
                folder: key.folder().map(str::to_owned),
                granted: BTreeMap::new(),
            },
        };
        list.retain(|e| e.path != key.path());
        for (item, fp) in items {
            if item.len() > MAX_WORD || fp.len() > MAX_WORD {
                continue;
            }
            if entry.granted.len() < MAX_CONSENT_ITEMS || entry.granted.contains_key(item) {
                entry.granted.insert(item.clone(), fp.clone());
            }
        }
        list.push(entry);
        let over = list.len().saturating_sub(MAX_CONSENT_PROJECTS);
        list.drain(..over);
        self.write(list)
    }

    /// Takes the record of the project `from` along to `to`, the same
    /// project after hexe itself moved its folder; `from` no longer has
    /// one. `Ok(false)`, and nothing written, when `from` had no record
    /// that counts (id, path and folder), or when `to` is another project.
    pub fn carry(&self, from: &ProjectKey, to: &ProjectKey) -> Result<bool, ConsentError> {
        if from.id() != to.id() || to.folder().is_none() {
            return Ok(false);
        }
        let _lock = self.lock();
        let Ok(mut list) = self.read() else {
            return Ok(false);
        };
        let Some(at) = list.iter().position(|e| e.is(from)) else {
            return Ok(false);
        };
        let mut entry = list.remove(at);
        entry.path = to.path().to_owned();
        entry.folder = to.folder().map(str::to_owned);
        list.retain(|e| e.path != to.path());
        list.push(entry);
        self.write(list).map(|()| true)
    }

    /// Drops every entry of the project folder `canonical`: hexe is
    /// deleting the project there. No file or no entry: nothing written.
    pub fn forget(&self, canonical: &Path) -> Result<(), ConsentError> {
        let Some(path) = canonical.to_str() else {
            return Ok(());
        };
        let _lock = self.lock();
        let Ok(mut list) = self.read() else {
            return Ok(());
        };
        let before = list.len();
        list.retain(|e| e.path != path);
        if list.len() == before {
            return Ok(());
        }
        self.write(list)
    }

    fn write(&self, mut list: Vec<Entry>) -> Result<(), ConsentError> {
        let mut text = to_toml(&list);
        while text.len() as u64 > MAX_CONSENT_BYTES && list.len() > 1 {
            list.remove(0);
            text = to_toml(&list);
        }
        let write = |e: std::io::Error| ConsentError::Write(fsutil::io_reason(&e));
        if let Some(dir) = self.path.parent() {
            fsutil::create_private_dir_all(dir).map_err(write)?;
        }
        fsutil::write_atomic(&self.path, text.as_bytes()).map_err(write)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{OpenMode, Project, ProjectDir};

    fn project(dir: &Path) -> ProjectKey {
        drop(Project::open(dir, OpenMode::Create).unwrap());
        ProjectKey::for_dir(&ProjectDir::new(dir)).unwrap()
    }

    fn items(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    }

    #[test]
    fn a_grant_counts_for_this_folder_and_content_only() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ConsentStore::in_data_dir(&tmp.path().join("data"));
        let here = project(&tmp.path().join("acme"));
        assert!(store.load(&here).is_empty());
        store
            .grant(&here, &items(&[("proxy-rule:a", "f1")]))
            .unwrap();
        let c = ConsentStore::in_data_dir(&tmp.path().join("data")).load(&here);
        assert!(c.allows("proxy-rule:a", "f1"));
        // Changed content asks again.
        assert!(!c.allows("proxy-rule:a", "f2"));
        assert!(!c.allows("proxy-rule:b", "f1"));
        // A copy of the folder (same id, another path) has nothing.
        let copy = tmp.path().join("acme-copy");
        std::fs::create_dir(&copy).unwrap();
        for f in std::fs::read_dir(tmp.path().join("acme")).unwrap() {
            let f = f.unwrap();
            if f.file_type().unwrap().is_file() {
                std::fs::copy(f.path(), copy.join(f.file_name())).unwrap();
            }
        }
        let copied = ProjectKey::for_dir(&ProjectDir::new(&copy)).unwrap();
        assert_eq!(copied.id(), here.id());
        assert!(store.load(&copied).is_empty());
        // A key not bound to a folder never matches.
        let id: crate::project::ProjectId = here.id().parse().unwrap();
        let unbound = ProjectKey::new(&id, Path::new(here.path())).unwrap();
        assert!(store.load(&unbound).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_owner_only_and_a_corrupt_one_consents_to_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let store = ConsentStore::in_data_dir(&tmp.path().join("data"));
        let here = project(&tmp.path().join("p"));
        store.grant(&here, &items(&[("k:a", "f")])).unwrap();
        let mode = std::fs::metadata(store.path())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        for bad in [
            "garbage [[",
            "format = \"other\"\n",
            "format = \"hexe.project-consent/v1\"\nx = 1\n",
        ] {
            std::fs::write(store.path(), bad).unwrap();
            let c = store.load(&here);
            assert!(c.is_empty() && c.warning.is_some(), "{bad}");
        }
        // The next grant starts a new file and keeps the damaged one.
        store.grant(&here, &items(&[("k:b", "g")])).unwrap();
        let c = store.load(&here);
        assert!(c.allows("k:b", "g") && c.warning.is_none());
        assert_eq!(
            std::fs::read_to_string(store.path().with_extension("toml.bad")).unwrap(),
            "format = \"hexe.project-consent/v1\"\nx = 1\n"
        );
        store.forget(Path::new(here.path())).unwrap();
        assert!(store.load(&here).is_empty());
    }

    /// Review of QA-3105: a grant read, changed and wrote the file without
    /// a lock, so of two at once one was lost.
    #[test]
    fn grants_at_the_same_time_are_all_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let here = project(&tmp.path().join("p"));
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|s| {
            for t in 0..8 {
                let (data, here, start) = (&data, &here, &start);
                s.spawn(move || {
                    let store = ConsentStore::in_data_dir(data);
                    start.wait();
                    for n in 0..10 {
                        let item = format!("k:{t}-{n}");
                        store.grant(here, &[(item, "f".to_owned())]).unwrap();
                    }
                });
            }
        });
        let c = ConsentStore::in_data_dir(&data).load(&here);
        assert_eq!(c.items().len(), 80);
    }

    #[test]
    fn a_record_is_carried_only_from_a_key_that_has_one() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ConsentStore::in_data_dir(&tmp.path().join("data"));
        let old = project(&tmp.path().join("old"));
        store.grant(&old, &items(&[("k:a", "f")])).unwrap();
        // The same project, moved.
        std::fs::rename(tmp.path().join("old"), tmp.path().join("new")).unwrap();
        let new = ProjectKey::for_dir(&ProjectDir::new(tmp.path().join("new"))).unwrap();
        // Another folder at the old path is not the one that was agreed to.
        let other = old.clone().with_folder("1:2:3".to_owned());
        assert_eq!(store.carry(&other, &new), Ok(false));
        assert!(store.load(&new).is_empty());
        // Nor does another project get the record.
        let stranger = project(&tmp.path().join("stranger"));
        assert_eq!(store.carry(&old, &stranger), Ok(false));
        assert_eq!(store.carry(&old, &new), Ok(true));
        assert!(store.load(&new).allows("k:a", "f"));
        assert!(store.load(&old).is_empty());
    }

    #[test]
    fn fingerprints_separate_their_parts() {
        assert_ne!(fingerprint(&[b"ab", b"c"]), fingerprint(&[b"a", b"bc"]));
        assert_eq!(fingerprint(&[b"x"]).len(), 64);
    }

    proptest::proptest! {
        /// Any bytes: a list or a reason, never a panic.
        #[test]
        fn parsing_never_panics(bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..512)) {
            let _ = parse(&bytes);
        }
    }
}
