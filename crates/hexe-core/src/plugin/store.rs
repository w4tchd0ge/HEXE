//! Plugin storage (PC2, `docs/arch/plugin-contributions.md` §6.6): a small
//! JSON key/value store per plugin and scope that survives reload, unload
//! and restart.
//!
//! The plugin side is [`Registrar::store`] and the [`PluginStore`] it
//! returns: `get`, `set` (`None` removes) and `keys`. A write over a cap
//! ([`MAX_STORE_KEYS`] keys of 1 to [`MAX_STORE_KEY_BYTES`] bytes, a value
//! of at most [`MAX_STORE_VALUE_BYTES`] serialized and [`MAX_STORE_DEPTH`]
//! levels, [`MAX_STORE_BYTES`] in all) is a [`StoreError`], never a cut.
//!
//! The stores live in a backend the [`PluginRegistry`] owns, keyed by the
//! plugin's config key ([`plugin_key`]) and the [`StoreScope`], so they
//! outlive the plugin's registrations. A store **belongs to a plugin id**:
//! the file records it, and a store whose recorded id is not the loading
//! plugin's is refused (two ids that fold to one key never share data).
//! A plugin gets no path and no file handle. The host side decides where
//! the files are and when they are written:
//!
//! - [`PluginRegistry::set_store_root`]: the folder of a scope
//!   (`<project>/plugins`, `<data dir>/plugins`); a store is the file
//!   `<root>/<key>/store.json`. No project root: the project store is
//!   refused. No user root: the user store works in memory only.
//! - A store is **read from disk when the plugin registers**
//!   ([`Registrar::store`], on the loader's thread) and again when the
//!   host moves its folder ([`PluginRegistry::set_store_root`], blocking).
//!   A [`PluginStore`] call never touches a file, so a plugin's code may
//!   use its store wherever it runs, the UI thread included.
//! - [`PluginRegistry::take_dirty_stores`] names the stores written since
//!   the last call; [`PluginRegistry::write_store`] writes one atomically,
//!   owner-only (blocking: call it off the UI thread, at most once a
//!   second, and on unload and quit).
//! - A file with another format tag, another plugin's id, that does not
//!   parse or is over [`MAX_STORE_BYTES`] is **left alone**: the plugin
//!   sees an empty store, every write is refused (a file hexe could not
//!   read is never overwritten) and [`PluginRegistry::store_problems`]
//!   says why.
//! - Nothing deletes a store except [`PluginRegistry::delete_store`], which
//!   never deletes a file another plugin wrote. The reads, writes and
//!   deletes of the files take turns, so a delete is never undone by a
//!   write that read the store before it.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Map, Value};

use crate::project::fsutil;

use super::registry::{PluginRegistry, Registrar};
use super::settings::plugin_key;
use super::PluginError;

/// The format tag of a store file.
pub const STORE_FORMAT: &str = "hexe.plugin-store/v1";
/// The file name of a store, in its plugin's folder.
pub const STORE_FILE: &str = "store.json";
/// Most keys a store holds.
pub const MAX_STORE_KEYS: usize = 256;
/// Longest key, in bytes.
pub const MAX_STORE_KEY_BYTES: usize = 64;
/// Largest value, in bytes of its JSON text.
pub const MAX_STORE_VALUE_BYTES: usize = 64 * 1024;
/// Largest store, in bytes of its file.
pub const MAX_STORE_BYTES: usize = 1024 * 1024;
/// Deepest nesting of a value.
pub const MAX_STORE_DEPTH: usize = 16;
/// What the file holds besides the entries (the format tag, the plugin id,
/// braces), with room to spare.
const HEADER_ROOM: usize = 512;
/// Most refused stores remembered.
const MAX_REFUSALS: usize = 64;

/// Which of a plugin's two stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StoreScope {
    /// Kept with the open project.
    Project,
    /// Kept with the user's hexe data, across projects.
    User,
}

impl StoreScope {
    /// The scope's name (`"project"`, `"user"`), as scripts write it.
    pub const fn label(self) -> &'static str {
        match self {
            StoreScope::Project => "project",
            StoreScope::User => "user",
        }
    }

    /// The scope with this [`label`](Self::label).
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "project" => Some(StoreScope::Project),
            "user" => Some(StoreScope::User),
            _ => None,
        }
    }

    const fn index(self) -> usize {
        match self {
            StoreScope::Project => 0,
            StoreScope::User => 1,
        }
    }
}

/// Why a store call failed. A write that fails changes nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    /// The key is empty or over [`MAX_STORE_KEY_BYTES`].
    #[error("a key is 1 to {MAX_STORE_KEY_BYTES} bytes")]
    Key,
    /// The store already holds [`MAX_STORE_KEYS`] keys.
    #[error("a store holds at most {MAX_STORE_KEYS} keys")]
    TooManyKeys,
    /// The value's JSON text is over [`MAX_STORE_VALUE_BYTES`].
    #[error("a value is at most 64 KiB")]
    ValueTooLarge,
    /// The store would pass [`MAX_STORE_BYTES`].
    #[error("a store holds at most 1 MiB")]
    StoreFull,
    /// The value nests deeper than [`MAX_STORE_DEPTH`].
    #[error("a value nests at most {MAX_STORE_DEPTH} levels")]
    TooDeep,
    /// The store cannot be used: no project is open, its file could not be
    /// read, or its key belongs to another plugin.
    #[error("{0}")]
    Unavailable(String),
}

/// A store that cannot be used as asked, for the Extensions tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreProblem {
    /// The plugin that asked.
    pub plugin_id: String,
    /// Its config key.
    pub key: String,
    /// Which store.
    pub scope: StoreScope,
    /// Why (`no project is open`, `unknown format …`).
    pub reason: String,
}

/// A store in memory, for the Extensions tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreInfo {
    /// The plugin that owns it.
    pub plugin_id: String,
    /// Its config key.
    pub key: String,
    /// Which store.
    pub scope: StoreScope,
    /// How many keys it holds.
    pub keys: usize,
    /// How many bytes its entries take.
    pub bytes: usize,
}

/// What a store file holds.
#[derive(Debug, Clone, PartialEq)]
pub struct StoreFile {
    /// The id of the plugin that wrote it.
    pub plugin: String,
    /// The entries, in file order.
    pub entries: Vec<(String, Value)>,
}

/// True when `value` nests at most `left` levels.
fn within_depth(value: &Value, left: usize) -> bool {
    match value {
        Value::Array(items) => left > 0 && items.iter().all(|v| within_depth(v, left - 1)),
        Value::Object(map) => left > 0 && map.values().all(|v| within_depth(v, left - 1)),
        _ => true,
    }
}

/// The bytes entry `key` = `value` takes in the file, or why it may not be
/// stored.
fn entry_size(key: &str, value: &Value) -> Result<usize, StoreError> {
    if key.is_empty() || key.len() > MAX_STORE_KEY_BYTES {
        return Err(StoreError::Key);
    }
    if !within_depth(value, MAX_STORE_DEPTH) {
        return Err(StoreError::TooDeep);
    }
    // A `Value` always has a JSON text; a failure here would be a writer
    // error, which no in-memory writer has.
    let text = serde_json::to_vec(value).map_err(|_| StoreError::ValueTooLarge)?;
    if text.len() > MAX_STORE_VALUE_BYTES {
        return Err(StoreError::ValueTooLarge);
    }
    // The key as JSON text (quotes and escapes), a colon and a comma.
    let key_text = serde_json::to_vec(key).map_or(key.len().saturating_mul(6), |t| t.len());
    Ok(text.len().saturating_add(key_text).saturating_add(2))
}

/// Reads a store file: the pure half of loading. Refused (with one line
/// saying why, never the content): over [`MAX_STORE_BYTES`], not JSON,
/// another format tag, or an entry outside the caps.
pub fn parse_store(bytes: &[u8]) -> Result<StoreFile, String> {
    if bytes.len() > MAX_STORE_BYTES {
        return Err("the file is over 1 MiB".to_owned());
    }
    // serde_json stops at 128 levels on its own.
    let Ok(Value::Object(mut root)) = serde_json::from_slice::<Value>(bytes) else {
        return Err("the file is not a hexe plugin store".to_owned());
    };
    match root.get("format") {
        Some(Value::String(tag)) if tag == STORE_FORMAT => {}
        Some(Value::String(tag)) => {
            let shown: String = tag.chars().filter(|c| !c.is_control()).take(40).collect();
            return Err(format!("unknown format \"{shown}\""));
        }
        _ => return Err("the file is not a hexe plugin store".to_owned()),
    }
    let Some(Value::String(plugin)) = root.remove("plugin") else {
        return Err("the file names no plugin".to_owned());
    };
    let Some(Value::Object(entries)) = root.remove("entries") else {
        return Err("the file has no entries table".to_owned());
    };
    if entries.len() > MAX_STORE_KEYS {
        return Err(format!("the file holds over {MAX_STORE_KEYS} keys"));
    }
    let mut out = Vec::with_capacity(entries.len());
    for (key, value) in entries {
        if entry_size(&key, &value).is_err() {
            return Err("an entry is over hexe's limits".to_owned());
        }
        out.push((key, value));
    }
    Ok(StoreFile {
        plugin,
        entries: out,
    })
}

/// Writes a store file's bytes: the pure half of saving.
/// `{ "format": "hexe.plugin-store/v1", "plugin": "<id>", "entries": {…} }`.
pub fn serialize_store<'a>(
    plugin_id: &str,
    entries: impl Iterator<Item = (&'a str, &'a Value)>,
) -> Vec<u8> {
    let mut root = Map::new();
    root.insert("format".to_owned(), Value::String(STORE_FORMAT.to_owned()));
    root.insert("plugin".to_owned(), Value::String(plugin_id.to_owned()));
    root.insert(
        "entries".to_owned(),
        Value::Object(entries.map(|(k, v)| (k.to_owned(), v.clone())).collect()),
    );
    // A `Value` always has a JSON text (see `entry_size`).
    serde_json::to_vec(&Value::Object(root)).unwrap_or_default()
}

/// True for a config key that may name a folder: `[a-z0-9_-]{1,64}` (what
/// [`plugin_key`] gives), so it can never leave its root.
fn key_ok(key: &str) -> bool {
    (1..=64).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

/// The file of the store of config key `key` under `root`.
fn store_path(root: &Path, key: &str) -> Option<PathBuf> {
    key_ok(key).then(|| root.join(key).join(STORE_FILE))
}

/// Writes one store's `bytes` to `<root>/<key>/store.json`: the folder is
/// made owner-only, the file is written atomically with mode 0600 (unix).
/// Blocking.
pub fn write_store_file(root: &Path, key: &str, bytes: &[u8]) -> io::Result<()> {
    let path = store_path(root, key)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a plugin config key"))?;
    if let Some(dir) = path.parent() {
        fsutil::create_private_dir_all(dir)?;
    }
    fsutil::write_atomic(&path, bytes)
}

/// One store in memory.
struct Data {
    plugin_id: String,
    /// Each value with the bytes its entry takes.
    entries: BTreeMap<String, (Value, usize)>,
    bytes: usize,
    /// Why the file could not be read: the store reads empty and takes no
    /// write.
    blocked: Option<String>,
}

#[derive(Default)]
struct BackendInner {
    roots: [Option<PathBuf>; 2],
    stores: HashMap<(String, StoreScope), Data>,
    dirty: BTreeSet<(String, StoreScope)>,
    refusals: Vec<StoreProblem>,
    /// The stores handed to a loaded plugin: (config key, scope, plugin
    /// id). Read again when their folder moves, and left empty (not
    /// gone) by a delete.
    handed: BTreeSet<(String, StoreScope, String)>,
}

/// Where every plugin's stores are kept; owned by the registry, shared by
/// the [`PluginStore`] handles.
#[derive(Clone, Default)]
pub(super) struct StoreBackend {
    inner: Arc<Mutex<BackendInner>>,
    /// Held across every file read, write and delete (taken before
    /// `inner`, never inside it), so they take turns.
    io: Arc<Mutex<()>>,
}

/// What reading a store's file gave.
enum Loaded {
    Entries(Vec<(String, Value)>),
    Blocked(String),
}

/// How [`StoreProblem::reason`] starts when the file is another plugin's.
const FOREIGN_PREFIX: &str = "the file belongs to plugin ";

/// Why a store file belongs to another plugin, for the user.
fn foreign_reason(other: &str) -> String {
    let other: String = other.chars().filter(|c| !c.is_control()).take(64).collect();
    format!("{FOREIGN_PREFIX}\"{other}\"")
}

impl StoreProblem {
    /// The file is another plugin's: it is never read, written or deleted
    /// for this one, so the UI offers no delete (QA-2709).
    pub fn is_foreign(reason: &str) -> bool {
        reason.starts_with(FOREIGN_PREFIX)
    }
}

/// Reads the store file at `path` for `plugin_id` (blocking).
fn load_file(path: &Path, plugin_id: &str) -> Loaded {
    let bytes = match fsutil::read_bounded(path, MAX_STORE_BYTES as u64) {
        Ok(bytes) => bytes,
        Err(fsutil::ReadError::NotFound) => return Loaded::Entries(Vec::new()),
        Err(fsutil::ReadError::TooLarge(_)) => {
            return Loaded::Blocked("the file is over 1 MiB".to_owned())
        }
        Err(fsutil::ReadError::NotAFile) => {
            return Loaded::Blocked("the store is not a file".to_owned())
        }
        Err(fsutil::ReadError::Io(e)) => return Loaded::Blocked(fsutil::io_reason(&e)),
    };
    match parse_store(&bytes) {
        Ok(file) if file.plugin == plugin_id => Loaded::Entries(file.entries),
        Ok(file) => Loaded::Blocked(foreign_reason(&file.plugin)),
        Err(reason) => Loaded::Blocked(reason),
    }
}

/// What a store call finds without reading a file.
enum Found {
    /// The store is in memory, for this plugin.
    Ready,
    /// It must be read from `root` first.
    Unread(PathBuf),
}

impl StoreBackend {
    fn lock(&self) -> MutexGuard<'_, BackendInner> {
        // No plugin code and no I/O runs under the lock.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn io_lock(&self) -> MutexGuard<'_, ()> {
        self.io.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the store of (`key`, `scope`) is in memory for
    /// `plugin_id`, without reading anything. A scope with no folder
    /// (the user store without a data dir) gets an empty store in memory.
    fn find(&self, key: &str, plugin_id: &str, scope: StoreScope) -> Result<Found, StoreError> {
        let mut inner = self.lock();
        if let Some(data) = inner.stores.get(&(key.to_owned(), scope)) {
            return if data.plugin_id == plugin_id {
                Ok(Found::Ready)
            } else {
                Err(StoreError::Unavailable(format!(
                    "store key taken by {}",
                    data.plugin_id
                )))
            };
        }
        match inner.roots.get(scope.index()).cloned().flatten() {
            Some(root) => Ok(Found::Unread(root)),
            None if scope == StoreScope::Project => {
                Err(StoreError::Unavailable("no project is open".to_owned()))
            }
            None => {
                // No user root: in memory only.
                inner
                    .stores
                    .insert((key.to_owned(), scope), Data::empty(plugin_id));
                Ok(Found::Ready)
            }
        }
    }

    /// Makes sure the store is in memory without touching a file: what
    /// every [`PluginStore`] call does. A store that was never read (its
    /// plugin did not register it) is not available.
    fn ready(&self, key: &str, plugin_id: &str, scope: StoreScope) -> Result<(), StoreError> {
        match self.find(key, plugin_id, scope)? {
            Found::Ready => Ok(()),
            Found::Unread(_) => Err(StoreError::Unavailable(
                "the store was not loaded; reload the plugin".to_owned(),
            )),
        }
    }

    /// Makes sure the store of (`key`, `scope`) is in memory for
    /// `plugin_id`, reading its file if it was not yet (blocking).
    fn load(&self, key: &str, plugin_id: &str, scope: StoreScope) -> Result<(), StoreError> {
        let _io = self.io_lock();
        self.load_locked(key, plugin_id, scope)
    }

    /// [`load`](Self::load) with the io lock held by the caller.
    fn load_locked(&self, key: &str, plugin_id: &str, scope: StoreScope) -> Result<(), StoreError> {
        let Found::Unread(root) = self.find(key, plugin_id, scope)? else {
            return Ok(());
        };
        let Some(path) = store_path(&root, key) else {
            return Err(StoreError::Unavailable(
                "the plugin id is not valid".to_owned(),
            ));
        };
        // The folder cannot change meanwhile: moving it takes the io lock.
        let loaded = load_file(&path, plugin_id);
        let mut data = Data::empty(plugin_id);
        match loaded {
            Loaded::Blocked(reason) => {
                tracing::warn!(plugin = plugin_id, scope = scope.label(), %reason, "plugin store left alone");
                data.blocked = Some(reason);
            }
            Loaded::Entries(entries) => {
                for (k, v) in entries {
                    // Checked by `parse_store`; an entry that does not fit
                    // is skipped rather than trusted.
                    if let Ok(size) = entry_size(&k, &v) {
                        data.bytes = data.bytes.saturating_add(size);
                        data.entries.insert(k, (v, size));
                    }
                }
            }
        }
        self.lock()
            .stores
            .entry((key.to_owned(), scope))
            .or_insert(data);
        Ok(())
    }

    /// Notes that `plugin_id` holds its store of `scope`.
    fn hand(&self, key: &str, plugin_id: &str, scope: StoreScope) {
        self.lock()
            .handed
            .insert((key.to_owned(), scope, plugin_id.to_owned()));
    }

    fn refuse(&self, plugin_id: &str, key: &str, scope: StoreScope, reason: String) {
        let mut inner = self.lock();
        inner
            .refusals
            .retain(|r| !(r.plugin_id == plugin_id && r.scope == scope));
        if inner.refusals.len() < MAX_REFUSALS {
            inner.refusals.push(StoreProblem {
                plugin_id: plugin_id.to_owned(),
                key: key.to_owned(),
                scope,
                reason,
            });
        }
    }

    pub(super) fn clear_refusals(&self, plugin_id: &str) {
        self.lock().refusals.retain(|r| r.plugin_id != plugin_id);
    }

    /// Forgets that `plugin_id` holds stores (it was unloaded). What it
    /// stored stays in memory and on disk.
    pub(super) fn forget_handed(&self, plugin_id: &str) {
        self.lock().handed.retain(|(_, _, id)| id != plugin_id);
    }
}

impl Data {
    fn empty(plugin_id: &str) -> Self {
        Data {
            plugin_id: plugin_id.to_owned(),
            entries: BTreeMap::new(),
            bytes: 0,
            blocked: None,
        }
    }
}

/// One plugin's store of one scope: cheap to clone, usable from any thread
/// (no call reads or writes a file; the host does that).
/// Values are JSON; a write past a cap is an error and changes nothing.
#[derive(Clone)]
pub struct PluginStore {
    backend: StoreBackend,
    key: String,
    plugin_id: String,
    scope: StoreScope,
}

impl PluginStore {
    /// Which store this is.
    pub fn scope(&self) -> StoreScope {
        self.scope
    }

    /// Whether the store can be used now, else why not (no project is
    /// open, the file could not be read).
    pub fn available(&self) -> Result<(), StoreError> {
        self.backend.ready(&self.key, &self.plugin_id, self.scope)?;
        let inner = self.backend.lock();
        match inner
            .stores
            .get(&(self.key.clone(), self.scope))
            .and_then(|d| d.blocked.clone())
        {
            Some(reason) => Err(StoreError::Unavailable(reason)),
            None => Ok(()),
        }
    }

    /// The value of `key`; `None` when there is none or the store cannot
    /// be used.
    pub fn get(&self, key: &str) -> Option<Value> {
        self.backend
            .ready(&self.key, &self.plugin_id, self.scope)
            .ok()?;
        let inner = self.backend.lock();
        inner
            .stores
            .get(&(self.key.clone(), self.scope))?
            .entries
            .get(key)
            .map(|(v, _)| v.clone())
    }

    /// Sets `key` to `value`; `None` removes it. Over a cap, or on a store
    /// that cannot be used, it fails and changes nothing.
    pub fn set(&self, key: &str, value: Option<Value>) -> Result<(), StoreError> {
        if key.is_empty() || key.len() > MAX_STORE_KEY_BYTES {
            return Err(StoreError::Key);
        }
        let sized = match value {
            Some(v) => {
                let size = entry_size(key, &v)?;
                Some((v, size))
            }
            None => None,
        };
        self.backend.ready(&self.key, &self.plugin_id, self.scope)?;
        let id = (self.key.clone(), self.scope);
        let mut inner = self.backend.lock();
        let Some(data) = inner.stores.get_mut(&id) else {
            // Its folder moved between the two locks.
            return Err(StoreError::Unavailable(
                "the store is gone; try again".to_owned(),
            ));
        };
        if let Some(reason) = &data.blocked {
            return Err(StoreError::Unavailable(reason.clone()));
        }
        let old = data.entries.get(key).map_or(0, |(_, n)| *n);
        match sized {
            None => {
                if data.entries.remove(key).is_none() {
                    return Ok(());
                }
                data.bytes = data.bytes.saturating_sub(old);
            }
            Some((v, size)) => {
                if !data.entries.contains_key(key) && data.entries.len() >= MAX_STORE_KEYS {
                    return Err(StoreError::TooManyKeys);
                }
                let total = data.bytes.saturating_sub(old).saturating_add(size);
                if total > MAX_STORE_BYTES - HEADER_ROOM {
                    return Err(StoreError::StoreFull);
                }
                data.bytes = total;
                data.entries.insert(key.to_owned(), (v, size));
            }
        }
        inner.dirty.insert(id);
        Ok(())
    }

    /// The keys, sorted; empty when the store cannot be used.
    pub fn keys(&self) -> Vec<String> {
        if self
            .backend
            .ready(&self.key, &self.plugin_id, self.scope)
            .is_err()
        {
            return Vec::new();
        }
        let inner = self.backend.lock();
        inner
            .stores
            .get(&(self.key.clone(), self.scope))
            .map(|d| d.entries.keys().cloned().collect())
            .unwrap_or_default()
    }
}

impl std::fmt::Debug for PluginStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginStore")
            .field("plugin_id", &self.plugin_id)
            .field("scope", &self.scope)
            .finish_non_exhaustive()
    }
}

impl PluginRegistry {
    /// Sets the folder the stores of `scope` are kept in (`None`: there is
    /// none, e.g. no project is open). A store is
    /// `<root>/<config key>/store.json`. When the folder changes, the
    /// stores of that scope in memory are dropped (they belong to the old
    /// folder: write the dirty ones first,
    /// [`PluginRegistry::take_dirty_stores`]) and the ones loaded plugins
    /// hold are read from the new folder. **Blocking** when a plugin holds
    /// a store: never call it on the UI thread then.
    pub fn set_store_root(&self, scope: StoreScope, root: Option<PathBuf>) {
        let _io = self.stores.io_lock();
        let reread: Vec<(String, String)> = {
            let mut inner = self.stores.lock();
            let Some(slot) = inner.roots.get_mut(scope.index()) else {
                return;
            };
            if *slot == root {
                return;
            }
            *slot = root;
            inner.stores.retain(|(_, s), _| *s != scope);
            inner.dirty.retain(|(_, s)| *s != scope);
            inner
                .handed
                .iter()
                .filter(|(_, s, _)| *s == scope)
                .map(|(k, _, id)| (k.clone(), id.clone()))
                .collect()
        };
        for (key, id) in reread {
            // No folder for the project store is no store; any other
            // refusal is kept with the store (`store_problems`).
            let _ = self.stores.load_locked(&key, &id, scope);
        }
    }

    /// The folder the stores of `scope` are kept in.
    pub fn store_root(&self, scope: StoreScope) -> Option<PathBuf> {
        self.stores
            .lock()
            .roots
            .get(scope.index())
            .cloned()
            .flatten()
    }

    /// A handle on `plugin_id`'s store of `scope`, without reading
    /// anything yet. `None` when the id is not a plugin id.
    pub(super) fn store_handle(&self, plugin_id: &str, scope: StoreScope) -> Option<PluginStore> {
        Some(PluginStore {
            backend: self.stores.clone(),
            key: plugin_key(plugin_id)?,
            plugin_id: plugin_id.to_owned(),
            scope,
        })
    }

    /// Takes the stores written since the last call, as (config key,
    /// scope): each wants a [`PluginRegistry::write_store`].
    pub fn take_dirty_stores(&self) -> Vec<(String, StoreScope)> {
        std::mem::take(&mut self.stores.lock().dirty)
            .into_iter()
            .collect()
    }

    /// The file bytes of the store of (`key`, `scope`) as it is now.
    /// `None` when it is not in memory or its file was left alone.
    pub fn serialize_store(&self, key: &str, scope: StoreScope) -> Option<Vec<u8>> {
        let inner = self.stores.lock();
        let data = inner.stores.get(&(key.to_owned(), scope))?;
        if data.blocked.is_some() {
            return None;
        }
        Some(serialize_store(
            &data.plugin_id,
            data.entries.iter().map(|(k, (v, _))| (k.as_str(), v)),
        ))
    }

    /// The file of the store of (`key`, `scope`), when the scope has a
    /// folder.
    pub fn store_path(&self, key: &str, scope: StoreScope) -> Option<PathBuf> {
        store_path(&self.store_root(scope)?, key)
    }

    /// Writes the store of (`key`, `scope`) to its file
    /// ([`write_store_file`]). `Ok(false)` when there is nothing to write
    /// (not in memory, left alone, the scope has no folder, or an empty
    /// store with no file). On an error the store is marked dirty again.
    /// **Blocking**: never call it on the UI thread.
    pub fn write_store(&self, key: &str, scope: StoreScope) -> io::Result<bool> {
        // Held from the read of the store to the rename: a delete runs
        // before (nothing left to write) or after (it removes this file).
        let _io = self.stores.io_lock();
        let (root, bytes, empty) = {
            let inner = self.stores.lock();
            let root = inner.roots.get(scope.index()).cloned().flatten();
            let Some(data) = inner.stores.get(&(key.to_owned(), scope)) else {
                return Ok(false);
            };
            if data.blocked.is_some() {
                return Ok(false);
            }
            let Some(root) = root else {
                return Ok(false);
            };
            let bytes = serialize_store(
                &data.plugin_id,
                data.entries.iter().map(|(k, (v, _))| (k.as_str(), v)),
            );
            (root, bytes, data.entries.is_empty())
        };
        if empty && store_path(&root, key).is_some_and(|p| !p.exists()) {
            return Ok(false);
        }
        match write_store_file(&root, key, &bytes) {
            Ok(()) => Ok(true),
            Err(e) => {
                let mut inner = self.stores.lock();
                if inner.stores.contains_key(&(key.to_owned(), scope)) {
                    inner.dirty.insert((key.to_owned(), scope));
                }
                Err(e)
            }
        }
    }

    /// Deletes what plugin `plugin_id` stored in `scope`: from memory and
    /// its file, also a file that was left alone as unreadable. A plugin
    /// that holds the store sees it empty at once. Refused (nothing
    /// deleted) when the store or its file belongs to another plugin. The
    /// only call that removes stored data (the Extensions tab's `Delete
    /// stored data`, after a confirm). **Blocking**: never call it on the
    /// UI thread.
    pub fn delete_store(&self, plugin_id: &str, scope: StoreScope) -> io::Result<()> {
        let refused = |why: String| io::Error::new(io::ErrorKind::PermissionDenied, why);
        let Some(key) = plugin_key(plugin_id) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a plugin id",
            ));
        };
        let _io = self.stores.io_lock();
        let id = (key.clone(), scope);
        let path = {
            let inner = self.stores.lock();
            // A store another plugin holds in memory is its own; one it
            // could not read is judged by its file, below.
            if let Some(data) = inner.stores.get(&id) {
                if data.plugin_id != plugin_id && data.blocked.is_none() {
                    return Err(refused(foreign_reason(&data.plugin_id)));
                }
            }
            inner
                .roots
                .get(scope.index())
                .cloned()
                .flatten()
                .and_then(|root| store_path(&root, &key))
        };
        if let Some(path) = &path {
            // A file another plugin wrote is not this plugin's to delete;
            // one hexe cannot read at all is (that is how a user recovers).
            if let Ok(bytes) = fsutil::read_bounded(path, MAX_STORE_BYTES as u64) {
                if let Ok(file) = parse_store(&bytes) {
                    if file.plugin != plugin_id {
                        return Err(refused(foreign_reason(&file.plugin)));
                    }
                }
            }
        }
        {
            let mut inner = self.stores.lock();
            inner.dirty.remove(&id);
            // Whoever holds the store (this plugin, or one that was
            // refused this file) sees it empty at once.
            let holder = inner
                .stores
                .get(&id)
                .map_or_else(|| plugin_id.to_owned(), |d| d.plugin_id.clone());
            let holds = inner.handed.contains(&(key.clone(), scope, holder.clone()));
            if holds {
                inner.stores.insert(id, Data::empty(&holder));
            } else {
                inner.stores.remove(&id);
            }
        }
        let Some(path) = path else {
            return Ok(());
        };
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => {
                // The plugin's folder goes when nothing else is in it.
                if let Some(dir) = path.parent() {
                    let _ = std::fs::remove_dir(dir);
                }
                Ok(())
            }
        }
    }

    /// The stores in memory.
    pub fn stores(&self) -> Vec<StoreInfo> {
        let inner = self.stores.lock();
        let mut out: Vec<StoreInfo> = inner
            .stores
            .iter()
            .map(|((key, scope), d)| StoreInfo {
                plugin_id: d.plugin_id.clone(),
                key: key.clone(),
                scope: *scope,
                keys: d.entries.len(),
                bytes: d.bytes,
            })
            .collect();
        out.sort_by(|a, b| (&a.key, a.scope).cmp(&(&b.key, b.scope)));
        out
    }

    /// The stores that cannot be used as asked, with why: a store refused
    /// at registration (no project is open) and a file that was left alone
    /// (another format, unreadable, too large). Not faults.
    pub fn store_problems(&self) -> Vec<StoreProblem> {
        let inner = self.stores.lock();
        let mut out = inner.refusals.clone();
        let mut blocked: Vec<StoreProblem> = inner
            .stores
            .iter()
            .filter_map(|((key, scope), d)| {
                d.blocked.as_ref().map(|reason| StoreProblem {
                    plugin_id: d.plugin_id.clone(),
                    key: key.clone(),
                    scope: *scope,
                    reason: reason.clone(),
                })
            })
            .collect();
        blocked.sort_by(|a, b| (&a.key, a.scope).cmp(&(&b.key, b.scope)));
        out.append(&mut blocked);
        out
    }
}

impl Registrar<'_> {
    /// The plugin's store of `scope`, read from disk now if it was not yet
    /// (this may take as long as reading a 1 MiB file; `register` runs on
    /// the loader's thread). Refused, with the reason kept
    /// ([`PluginRegistry::store_problems`]): the project store while no
    /// project is open, a plugin id that is not one, a config key another
    /// plugin's store holds. A refusal is an `Err` the plugin may ignore;
    /// it is not a fault.
    pub fn store(&self, scope: StoreScope) -> Result<PluginStore, PluginError> {
        let refused = |key: &str, reason: String| {
            self.registry()
                .stores
                .refuse(self.plugin_id(), key, scope, reason.clone());
            PluginError::Registration(format!("store refused: {reason}"))
        };
        let Some(store) = self.registry().store_handle(self.plugin_id(), scope) else {
            return Err(refused("", "the plugin id is not valid".to_owned()));
        };
        store.backend.hand(&store.key, &store.plugin_id, scope);
        match store.backend.load(&store.key, &store.plugin_id, scope) {
            Ok(()) => Ok(store),
            Err(e) => Err(refused(&store.key, e.to_string())),
        }
    }

    /// [`store`](Self::store) without refusing anything: for a bridge
    /// that hands every script both stores and lets each call say whether
    /// it can be used. The store is read now, like `store`.
    pub(super) fn store_handle(&self, scope: StoreScope) -> Option<PluginStore> {
        let store = self.registry().store_handle(self.plugin_id(), scope)?;
        store.backend.hand(&store.key, &store.plugin_id, scope);
        // A store that cannot be used says why on each call.
        let _ = store.backend.load(&store.key, &store.plugin_id, scope);
        Some(store)
    }
}
