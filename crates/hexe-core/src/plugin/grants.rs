//! The user's answers to plugins (PC6, `docs/arch/plugin-contributions.md`
//! §6.8, D3; `docs/ux/plugin-views.md` §13.7, §13.12):
//! `<state dir>/plugins/grants.toml`, machine-local, mode 0600, written
//! atomically.
//!
//! ```toml
//! format = "hexe.plugin-grants/v1"
//!
//! [plugins."acme.oast"]
//! hash = "9f3c1a2b…"            # SHA-256 over every file of the plugin
//! granted = ["history.read"]    # what the user allowed for that hash
//! autoload = false              # load it by itself at start (D3)
//! ```
//!
//! An entry counts only while the plugin's files still hash to `hash`; a
//! changed file means the grants and autoload stop counting (the entry is
//! rewritten only when the user answers again). HEXE never deletes an
//! entry for a plugin it cannot see.
//!
//! **Fail closed.** A file that is not this format (another tag, broken
//! TOML, an unknown key, over [`MAX_GRANTS_BYTES`], more than
//! [`MAX_GRANT_ENTRIES`] entries, not a regular file) is
//! [`GrantsRead::Unreadable`]: nothing is granted, nothing autoloads, the
//! file is left untouched and no answer can be saved over it. A
//! capability name this build does not know is dropped from `granted`
//! (never granted), not a reason to distrust the file.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use super::capability::Capability;
use super::manifest::check_id;
use super::package::PluginHash;

/// The file's name in `<state dir>/plugins/`.
pub const GRANTS_FILE: &str = "grants.toml";
/// The format tag.
pub const GRANTS_FORMAT: &str = "hexe.plugin-grants/v1";
/// Largest grants file, in bytes.
pub const MAX_GRANTS_BYTES: u64 = 1024 * 1024;
/// Most entries.
pub const MAX_GRANT_ENTRIES: usize = 256;

/// What the user answered for one plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantEntry {
    /// The hash the answer is pinned to.
    pub hash: PluginHash,
    /// What was allowed (may be empty: `Enable without these`).
    pub granted: Vec<Capability>,
    /// Load it by itself at start while the hash matches (D3).
    pub autoload: bool,
}

/// Every answer, per plugin id.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Grants {
    entries: BTreeMap<String, GrantEntry>,
}

/// Why the grants could not be read or saved.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GrantsError {
    /// The file is not one HEXE can trust (the reason is for the log).
    #[error("grants.toml unreadable: {0}")]
    Unreadable(String),
    /// [`MAX_GRANT_ENTRIES`] entries already.
    #[error("grants.toml is full ({MAX_GRANT_ENTRIES} plugins)")]
    Full,
    /// Writing failed (the OS reason, for the log).
    #[error("grants.toml not saved: {0}")]
    Write(String),
}

impl Grants {
    /// The entry of plugin `id`, whatever its hash.
    pub fn get(&self, id: &str) -> Option<&GrantEntry> {
        self.entries.get(id)
    }

    /// The entry of plugin `id` when it is pinned to `hash`.
    pub fn current(&self, id: &str, hash: &PluginHash) -> Option<&GrantEntry> {
        self.entries.get(id).filter(|e| e.hash == *hash)
    }

    /// Sets the entry of plugin `id`; [`GrantsError::Full`] when a new id
    /// would pass the cap (an existing one is always replaced).
    pub fn set(&mut self, id: &str, entry: GrantEntry) -> Result<(), GrantsError> {
        if !self.entries.contains_key(id) && self.entries.len() >= MAX_GRANT_ENTRIES {
            return Err(GrantsError::Full);
        }
        self.entries.insert(id.to_owned(), entry);
        Ok(())
    }

    /// The number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True with no entry.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Every entry, by id.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &GrantEntry)> {
        self.entries.iter()
    }

    /// The file's text.
    pub fn to_toml(&self) -> String {
        let mut doc = toml::Table::new();
        doc.insert("format".into(), toml::Value::String(GRANTS_FORMAT.into()));
        let mut plugins = toml::Table::new();
        for (id, e) in &self.entries {
            let mut t = toml::Table::new();
            t.insert("hash".into(), toml::Value::String(e.hash.hex()));
            t.insert(
                "granted".into(),
                toml::Value::Array(
                    e.granted
                        .iter()
                        .map(|c| toml::Value::String(c.to_string()))
                        .collect(),
                ),
            );
            t.insert("autoload".into(), toml::Value::Boolean(e.autoload));
            plugins.insert(id.clone(), toml::Value::Table(t));
        }
        doc.insert("plugins".into(), toml::Value::Table(plugins));
        toml::to_string(&doc).unwrap_or_default()
    }
}

/// Parses a grants file. Pure, bounded, never panics; anything not
/// exactly this format is [`GrantsError::Unreadable`].
pub fn parse_grants(bytes: &[u8]) -> Result<Grants, GrantsError> {
    let bad = |why: &str| GrantsError::Unreadable(why.to_owned());
    if bytes.len() as u64 > MAX_GRANTS_BYTES {
        return Err(bad("over 1 MiB"));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| bad("not UTF-8"))?;
    let doc: toml::Table = toml::from_str(text).map_err(|_| bad("not TOML"))?;
    if doc.get("format").and_then(toml::Value::as_str) != Some(GRANTS_FORMAT) {
        return Err(bad("another format"));
    }
    if doc.keys().any(|k| k != "format" && k != "plugins") {
        return Err(bad("an unknown key"));
    }
    let mut grants = Grants::default();
    let Some(plugins) = doc.get("plugins") else {
        return Ok(grants);
    };
    let plugins = plugins
        .as_table()
        .ok_or_else(|| bad("plugins is not a table"))?;
    if plugins.len() > MAX_GRANT_ENTRIES {
        return Err(bad("too many entries"));
    }
    for (id, entry) in plugins {
        check_id(id).map_err(|_| bad("an entry with a bad id"))?;
        let t = entry
            .as_table()
            .ok_or_else(|| bad("an entry is not a table"))?;
        if t.keys()
            .any(|k| !matches!(k.as_str(), "hash" | "granted" | "autoload"))
        {
            return Err(bad("an entry with an unknown key"));
        }
        let hash = t
            .get("hash")
            .and_then(toml::Value::as_str)
            .and_then(PluginHash::from_hex)
            .ok_or_else(|| bad("an entry without a hash"))?;
        let granted = match t.get("granted") {
            None => Vec::new(),
            Some(v) => {
                let items = v.as_array().ok_or_else(|| bad("granted is not a list"))?;
                let mut out: Vec<Capability> = Vec::new();
                for item in items.iter().take(64) {
                    let name = item.as_str().ok_or_else(|| bad("granted is not names"))?;
                    // A name from a newer hexe: not granted here.
                    if let Ok(cap) = Capability::parse(name) {
                        if !out.contains(&cap) {
                            out.push(cap);
                        }
                    }
                }
                out
            }
        };
        let autoload = match t.get("autoload") {
            None => false,
            Some(v) => v
                .as_bool()
                .ok_or_else(|| bad("autoload is not true or false"))?,
        };
        grants.entries.insert(
            id.clone(),
            GrantEntry {
                hash,
                granted,
                autoload,
            },
        );
    }
    Ok(grants)
}

/// What reading the grants file found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrantsRead {
    /// The file (or no file: no answers yet).
    Ok(Grants),
    /// A file HEXE cannot trust: nothing is granted and nothing is saved
    /// over it.
    Unreadable(String),
}

impl GrantsRead {
    /// The answers that count (none when unreadable).
    pub fn grants(&self) -> Option<&Grants> {
        match self {
            GrantsRead::Ok(g) => Some(g),
            GrantsRead::Unreadable(_) => None,
        }
    }
}

/// The grants file at one path. Every call does file I/O: call it off
/// the UI thread.
#[derive(Debug, Clone)]
pub struct GrantStore {
    path: PathBuf,
}

impl GrantStore {
    /// The store at `<state dir>/plugins/grants.toml`.
    pub fn in_state_dir(state_dir: &Path) -> Self {
        Self {
            path: state_dir.join("plugins").join(GRANTS_FILE),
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

    /// Reads the file: no file is no answers; anything untrustworthy is
    /// [`GrantsRead::Unreadable`].
    pub fn read(&self) -> GrantsRead {
        let meta = match std::fs::symlink_metadata(&self.path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return GrantsRead::Ok(Grants::default())
            }
            Err(e) => return GrantsRead::Unreadable(e.to_string()),
        };
        if !meta.is_file() {
            return GrantsRead::Unreadable("not a regular file".to_owned());
        }
        if meta.len() > MAX_GRANTS_BYTES {
            return GrantsRead::Unreadable("over 1 MiB".to_owned());
        }
        let mut bytes = Vec::new();
        // QA-2722: not followed, never blocking, and still a regular file
        // once open (a swap after the `lstat` above is refused).
        let read = super::package::open_no_follow(&self.path).and_then(|f| {
            if !f.metadata()?.is_file() {
                return Err(std::io::Error::other("not a regular file"));
            }
            f.take(MAX_GRANTS_BYTES + 1).read_to_end(&mut bytes)
        });
        if let Err(e) = read {
            return GrantsRead::Unreadable(e.to_string());
        }
        match parse_grants(&bytes) {
            Ok(g) => GrantsRead::Ok(g),
            Err(e) => GrantsRead::Unreadable(e.to_string()),
        }
    }

    /// Writes `grants` atomically, owner-only (0600), creating the folder.
    pub fn write(&self, grants: &Grants) -> Result<(), GrantsError> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| GrantsError::Write(e.to_string()))?;
        }
        let text = grants.to_toml();
        crate::project::fsutil::write_bounded(&self.path, text.as_bytes(), MAX_GRANTS_BYTES)
            .map_err(|e| GrantsError::Write(e.to_string()))
    }

    /// Reads the file, applies `change` and writes it back, failing
    /// closed: an unreadable file is never written over.
    pub fn update(
        &self,
        change: impl FnOnce(&mut Grants) -> Result<(), GrantsError>,
    ) -> Result<Grants, GrantsError> {
        let mut grants = match self.read() {
            GrantsRead::Ok(g) => g,
            GrantsRead::Unreadable(why) => return Err(GrantsError::Unreadable(why)),
        };
        change(&mut grants)?;
        self.write(&grants)?;
        Ok(grants)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(byte: u8, granted: Vec<Capability>, autoload: bool) -> GrantEntry {
        GrantEntry {
            hash: PluginHash([byte; 32]),
            granted,
            autoload,
        }
    }

    #[test]
    fn grants_round_trip_through_the_file() {
        let mut g = Grants::default();
        g.set(
            "acme.oast",
            entry(
                1,
                vec![Capability::HistoryRead, Capability::Net("a.example".into())],
                true,
            ),
        )
        .unwrap();
        g.set("b.c", entry(2, Vec::new(), false)).unwrap();
        let text = g.to_toml();
        assert!(
            text.contains("format = \"hexe.plugin-grants/v1\""),
            "{text}"
        );
        assert_eq!(parse_grants(text.as_bytes()).unwrap(), g);
        assert!(g.current("acme.oast", &PluginHash([1; 32])).is_some());
        assert!(g.current("acme.oast", &PluginHash([9; 32])).is_none());
    }

    #[test]
    fn an_untrustworthy_file_is_unreadable() {
        for text in [
            "",
            "format = \"other\"\n",
            "format = \"hexe.plugin-grants/v1\"\nextra = 1\n",
            "format = \"hexe.plugin-grants/v1\"\n[plugins.\"Bad Id\"]\nhash = \"00\"\n",
            "format = \"hexe.plugin-grants/v1\"\n[plugins.\"a.b\"]\nhash = \"zz\"\n",
            "format = \"hexe.plugin-grants/v1\"\n[plugins.\"a.b\"]\nhash = \"0000000000000000000000000000000000000000000000000000000000000000\"\nwho = 1\n",
            "not toml [",
        ] {
            assert!(parse_grants(text.as_bytes()).is_err(), "{text:?}");
        }
        assert!(parse_grants(&vec![b'#'; 1024 * 1024 + 1]).is_err());
    }

    #[test]
    fn a_capability_from_a_newer_hexe_is_not_granted_here() {
        let text = format!(
            "format = \"{GRANTS_FORMAT}\"\n[plugins.\"a.b\"]\nhash = \"{}\"\ngranted = [\"secrets\", \"teleport\"]\n",
            "ab".repeat(32)
        );
        let g = parse_grants(text.as_bytes()).unwrap();
        assert_eq!(g.get("a.b").unwrap().granted, [Capability::Secrets]);
        assert!(!g.get("a.b").unwrap().autoload);
    }

    #[test]
    fn the_store_writes_owner_only_and_never_over_an_unreadable_file() {
        let tmp = tempfile::tempdir().unwrap();
        let store = GrantStore::in_state_dir(tmp.path());
        assert_eq!(store.read(), GrantsRead::Ok(Grants::default()));
        store
            .update(|g| g.set("a.b", entry(3, vec![Capability::Secrets], false)))
            .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(store.path())
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(
            store.read().grants().unwrap().get("a.b").unwrap().granted,
            [Capability::Secrets]
        );
        std::fs::write(store.path(), "garbage [").unwrap();
        assert!(matches!(store.read(), GrantsRead::Unreadable(_)));
        assert!(matches!(
            store.update(|g| g.set("c.d", entry(4, Vec::new(), false))),
            Err(GrantsError::Unreadable(_))
        ));
        assert_eq!(std::fs::read_to_string(store.path()).unwrap(), "garbage [");
    }

    /// QA-2722: a FIFO or a symlink where `grants.toml` belongs is not
    /// trusted and never blocks the read.
    #[cfg(unix)]
    #[test]
    fn a_fifo_or_symlink_grants_file_is_unreadable_and_never_blocks() {
        let tmp = tempfile::tempdir().unwrap();
        let store = GrantStore::in_state_dir(tmp.path());
        std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        let real = tmp.path().join("real.toml");
        std::fs::write(&real, format!("format = \"{GRANTS_FORMAT}\"\n")).unwrap();
        std::os::unix::fs::symlink(&real, store.path()).unwrap();
        assert!(matches!(store.read(), GrantsRead::Unreadable(_)));
        std::fs::remove_file(store.path()).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(store.path())
            .status();
        if !made.is_ok_and(|s| s.success()) {
            return; // no mkfifo here
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(matches!(store.read(), GrantsRead::Unreadable(_)));
        });
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(10)),
            Ok(true)
        );
    }

    #[test]
    fn the_cap_refuses_a_new_entry_but_replaces_an_old_one() {
        let mut g = Grants::default();
        for i in 0..MAX_GRANT_ENTRIES {
            g.set(&format!("p{i}"), entry(0, Vec::new(), false))
                .unwrap();
        }
        assert_eq!(
            g.set("new.one", entry(0, Vec::new(), false)),
            Err(GrantsError::Full)
        );
        assert!(g.set("p0", entry(1, Vec::new(), true)).is_ok());
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

        /// Any bytes: read or refused, never a panic.
        #[test]
        fn any_grants_bytes_never_panic(bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..2048)) {
            if let Ok(g) = parse_grants(&bytes) {
                proptest::prop_assert!(g.len() <= MAX_GRANT_ENTRIES);
            }
        }

        /// Text that looks like a grants file, hostile in every slot.
        #[test]
        fn near_grants_never_panic(
            id in "\\PC{0,70}",
            hash in "[0-9a-fA-Fz]{0,70}",
            cap in "\\PC{0,30}",
            junk in "\\PC{0,30}",
        ) {
            let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
            let text = format!(
                "format = \"{GRANTS_FORMAT}\"\n[plugins.\"{}\"]\nhash = \"{}\"\ngranted = [\"{}\"]\nautoload = true\n{}\n",
                esc(&id), esc(&hash), esc(&cap), junk
            );
            if let Ok(g) = parse_grants(text.as_bytes()) {
                for (id, _) in g.iter() {
                    proptest::prop_assert!(check_id(id).is_ok());
                }
            }
        }
    }
}
