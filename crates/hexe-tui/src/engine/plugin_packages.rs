//! Directory plugins, grants and autoload (PC6,
//! `docs/arch/plugin-contributions.md` §6.7, §6.8, D3;
//! `docs/ux/plugin-views.md` §13): the engine side.
//!
//! The plugins folder is **scanned** (manifests read, files hashed, no
//! plugin code run) at start, when Extensions asks for its list, on a load
//! and on `extensions.rescan`. Every scan, every grants read and write and
//! every load runs on a plugin thread ([`super::plugins`]), never on the
//! UI thread. The rows the Extensions tab draws are the host's loaded
//! plugins plus, after them, the folders and bare scripts that are not
//! loaded ([`merge_rows`]), each with a [`PackageInfo`].
//!
//! **What loads on its own.** Only at start, and only a directory plugin
//! whose `grants.toml` entry says `autoload = true` **and** whose files
//! still hash to the entry's hash ([`autoload`]). A plugin skipped because
//! its files changed is named in one notice; no dialog ever opens from
//! here (the consent dialog is the app's, opened by a user's enable).
//!
//! **What is loaded is what was hashed.** An enable re-reads the folder
//! once, compares the hash with the one the user saw, and compiles the
//! entry from those same bytes ([`enable_package`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};

use hexe_core::plugin::capability::Capability;
use hexe_core::plugin::grants::{GrantEntry, GrantStore, Grants, GrantsRead};
use hexe_core::plugin::manifest::Manifest;
use hexe_core::plugin::package::{read_package, scan_dir, Found, Package, PluginHash, Scan};
use hexe_core::plugin::{self, AccessRefusal, ApiVersion, DeclaredField, PluginAccess, PluginHost};

use super::plugins::{PluginRow, PluginsFailure};

/// The API a bare script is loaded as, forever (design D9).
pub const SCRIPT_API: ApiVersion = ApiVersion::new(1, 2);
/// The id prefix of an `INVALID` folder's row (never a plugin id: `/` is
/// not allowed in one).
pub const INVALID_PREFIX: &str = "plugins/";

/// What kind of file-backed plugin a row is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PkgKind {
    /// A folder with a `plugin.toml` (or an `INVALID` folder).
    Directory {
        /// The folder's name under the plugins folder.
        folder: String,
    },
    /// A bare `<stem>.rhai`.
    Script {
        /// The file's stem.
        stem: String,
    },
    /// Compiled into hexe, and it declares a capability or was refused
    /// one (no file, no dialog, no autoload: only its access is shown).
    Native,
}

/// Whether the user answered for the plugin's current files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answered {
    /// No entry (never enabled, or nothing to ask).
    No,
    /// An entry for this hash.
    Current,
    /// An entry for an older hash: the files changed since.
    Stale,
}

/// What Extensions shows about a file-backed plugin (§13.2, §13.6, §13.7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageInfo {
    /// Folder or script.
    pub kind: PkgKind,
    /// Why the folder cannot be loaded (`INVALID`).
    pub invalid: Option<String>,
    /// What it requests, in manifest order.
    pub requested: Vec<Capability>,
    /// What it holds now: the registry's when loaded, else the entry's
    /// for the current files.
    pub granted: Vec<Capability>,
    /// Whether the user answered for the current files.
    pub answered: Answered,
    /// Autoload is on for the current files.
    pub autoload: bool,
    /// Autoload was on for files that have changed since.
    pub autoload_lost: bool,
    /// The hash of the files on disk at the last scan.
    pub hash: Option<PluginHash>,
    /// The hash of the bytes that are running (loaded only).
    pub loaded_hash: Option<PluginHash>,
    /// What this load tried without the access (loaded only).
    pub refused: Vec<AccessRefusal>,
    /// How many settings fields the manifest declares.
    pub settings_fields: usize,
    /// `grants.toml` cannot be trusted: nothing counts as granted.
    pub grants_unreadable: bool,
}

impl PackageInfo {
    /// True when an enable must ask first: something to grant and no
    /// answer for these files.
    pub fn asks(&self) -> bool {
        !self.requested.is_empty() && self.answered != Answered::Current
    }

    /// True when the running bytes are not the files on disk.
    pub fn changed_since_load(&self) -> bool {
        matches!((self.loaded_hash, self.hash), (Some(a), Some(b)) if a != b)
    }

    /// True for a directory plugin (not a script, not invalid).
    pub fn is_directory(&self) -> bool {
        matches!(self.kind, PkgKind::Directory { .. }) && self.invalid.is_none()
    }
}

/// What the consent dialog shows and pins (§13.4): built from a row, or
/// by the engine when the files changed under an open dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsentInfo {
    /// The plugin id.
    pub id: String,
    /// Its name (untrusted).
    pub name: String,
    /// Its version (untrusted).
    pub version: String,
    /// `1.6`.
    pub api: String,
    /// The folder under the plugins folder.
    pub folder: String,
    /// Its description (untrusted).
    pub description: String,
    /// What the dialog lists (for a review: only the ungranted ones).
    pub asks: Vec<Capability>,
    /// The hash the dialog was opened for.
    pub hash: PluginHash,
    /// The files changed since the user last answered.
    pub reask: bool,
    /// The plugin is running: `Allow more for …?` with `[ Grant ]`.
    pub review: bool,
}

impl ConsentInfo {
    /// The dialog for an enable of `row` (`None` when it has nothing to
    /// ask or is no directory plugin). `review` lists only what is not
    /// granted.
    pub fn for_row(row: &PluginRow, review: bool) -> Option<Self> {
        let pkg = row.pkg.as_deref()?;
        let PkgKind::Directory { folder } = &pkg.kind else {
            return None;
        };
        let hash = pkg.hash?;
        let asks: Vec<Capability> = pkg
            .requested
            .iter()
            .filter(|c| !(review && pkg.granted.contains(c)))
            .cloned()
            .collect();
        if asks.is_empty() {
            return None;
        }
        Some(Self {
            id: row.id.clone(),
            name: row.name.clone(),
            version: row.version.clone(),
            api: row.api_version.clone(),
            folder: folder.clone(),
            description: row.description.clone(),
            asks,
            hash,
            reask: pkg.answered == Answered::Stale,
            review,
        })
    }

    /// The dialog for `package` read again after its files changed.
    fn changed(package: &Package, review: bool) -> Self {
        let m = &package.manifest;
        Self {
            id: m.id.clone(),
            name: m.name.clone(),
            version: m.version.clone(),
            api: m.api.to_string(),
            folder: package.folder.clone(),
            description: m.description.clone(),
            asks: m.capabilities.clone(),
            hash: package.hash,
            reask: true,
            review,
        }
    }
}

/// Why a package call was not carried out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageFailure {
    /// The manifest is invalid now.
    Invalid(String),
    /// `grants.toml` could not be read or written: nothing was enabled.
    GrantsNotSaved(String),
    /// The files changed since the dialog was opened: nothing granted or
    /// loaded; the dialog is shown again from the new files.
    Changed(Box<ConsentInfo>),
    /// The plugin is not enabled (autoload).
    NotEnabled(String),
    /// The files differ from the running plugin (autoload).
    ReloadFirst(String),
    /// A reload found changed files that need an answer: the plugin was
    /// unloaded; an enable asks again.
    FilesChanged(String),
    /// The folder is gone.
    Gone(String),
    /// The load itself failed (worded for a toast).
    Load(String),
}

/// What the user chose for an enable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Nothing to ask, or answered for these files already.
    Answered,
    /// `Enable without these`: record `granted = []`.
    Without,
    /// `Grant and enable`: record these.
    Grant(Vec<Capability>),
}

/// The scan, the grants and what runs, shared by the plugin threads.
#[derive(Debug)]
pub struct PackageState {
    /// The plugins folder.
    dir: Option<PathBuf>,
    /// `<state dir>/plugins/grants.toml`.
    store: Option<GrantStore>,
    /// The last scan.
    scan: Scan,
    /// The grants as last read.
    grants: GrantsRead,
    /// The hash of the bytes each loaded directory plugin runs.
    loaded: HashMap<String, PluginHash>,
    /// The folder each loaded directory plugin came from.
    folders: HashMap<String, String>,
    /// A scan ran.
    scanned: bool,
}

/// The shared [`PackageState`].
pub type Packages = Arc<StdMutex<PackageState>>;

/// A fresh state over plugins folder `dir` and state dir `state`.
pub fn packages(dir: Option<PathBuf>, state: Option<&Path>) -> Packages {
    Arc::new(StdMutex::new(PackageState {
        dir,
        store: state.map(GrantStore::in_state_dir),
        scan: Scan::default(),
        grants: GrantsRead::Ok(Grants::default()),
        loaded: HashMap::new(),
        folders: HashMap::new(),
        scanned: false,
    }))
}

fn lock(p: &Packages) -> std::sync::MutexGuard<'_, PackageState> {
    p.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock_host(host: &StdMutex<PluginHost>) -> std::sync::MutexGuard<'_, PluginHost> {
    host.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Scans the plugins folder and reads the grants (file I/O: plugin
/// thread only). The lock is not held across the I/O.
pub fn rescan(packages: &Packages) {
    let (dir, store) = {
        let p = lock(packages);
        (p.dir.clone(), p.store.clone())
    };
    #[cfg(test)]
    if let Ok(mut seen) = SCAN_THREADS.lock() {
        seen.push((
            std::thread::current().name().map(str::to_owned),
            dir.clone(),
        ));
    }
    let scan = dir.as_deref().map(scan_dir).unwrap_or_default();
    let grants = store.map_or(GrantsRead::Ok(Grants::default()), |s| s.read());
    if let GrantsRead::Unreadable(why) = &grants {
        tracing::warn!(reason = %why, "grants.toml is unreadable; nothing is granted");
    }
    let mut p = lock(packages);
    p.scan = scan;
    p.grants = grants;
    p.scanned = true;
}

/// The access a package gets with `granted`.
fn access_for(m: &Manifest, granted: &[Capability]) -> PluginAccess {
    PluginAccess::manifest(
        m.capabilities.clone(),
        granted.to_vec(),
        m.settings.as_ref().map(DeclaredField::all),
        m.oracle.iter().map(|o| o.name.clone()).collect(),
    )
}

/// The plugin a package's entry compiles to: exactly the hashed bytes.
fn compile(package: &Package) -> Result<Arc<dyn plugin::Plugin>, PackageFailure> {
    let m = &package.manifest;
    let source = package
        .entry_source()
        .map_err(|e| PackageFailure::Invalid(e.to_string()))?;
    let meta = plugin::PluginMeta {
        id: m.id.clone(),
        name: m.name.clone(),
        version: m.version.clone(),
        api_version: m.api,
        description: m.description.clone(),
    };
    plugin::rhai_bridge::load_rhai_with(
        meta,
        source,
        plugin::rhai_bridge::Budget::default(),
        m.settings.clone(),
    )
    .map_err(|e| PackageFailure::Load(e.to_string()))
}

/// Loads (or, when loaded, reloads) `package` with `granted`, the host's
/// lock free around its `register`.
fn load_package(
    host: &StdMutex<PluginHost>,
    packages: &Packages,
    package: &Package,
    granted: &[Capability],
) -> Result<(), PackageFailure> {
    let plugin = compile(package)?;
    let id = package.manifest.id.clone();
    let registry = lock_host(host).registry().clone();
    let access = access_for(&package.manifest, granted);
    let loaded = {
        let h = lock_host(host);
        h.is_loaded(&id)
    };
    let said = |e: plugin::PluginError| PackageFailure::Load(e.to_string());
    // The access is set only once the old code is out of the way (PC6
    // review): a reload that is refused (busy, another API) leaves the
    // old bytes running with the access they were approved with, never
    // with the new hash's grants. It is set before `register` runs, which
    // checks it.
    if loaded {
        let pending = lock_host(host)
            .begin_reload(&id, Some(plugin))
            .map_err(said)?;
        if let Some(pending) = pending {
            registry.set_access(&id, access);
            // The new bytes took the plugin's place, whatever follows.
            lock(packages).loaded.insert(id.clone(), package.hash);
            let registered = pending.run();
            lock_host(host).finish(pending, registered).map_err(said)?;
        }
    } else {
        let pending = lock_host(host).begin_load(plugin).map_err(said)?;
        registry.set_access(&id, access);
        let registered = pending.run();
        if let Err(e) = lock_host(host).finish(pending, registered) {
            // A first load that failed leaves nothing: no access either,
            // so the plugin still counts as not loaded (its Settings
            // section stays pending).
            registry.forget_access(&id);
            return Err(said(e));
        }
    }
    let mut p = lock(packages);
    p.loaded.insert(id.clone(), package.hash);
    p.folders.insert(id, package.folder.clone());
    Ok(())
}

/// The folder of directory plugin `id` (from the last scan, or where it
/// was loaded from).
fn folder_of(packages: &Packages, id: &str) -> Option<(PathBuf, String)> {
    let p = lock(packages);
    let dir = p.dir.clone()?;
    let folder = p
        .scan
        .package(id)
        .map(|pk| pk.folder.clone())
        .or_else(|| p.folders.get(id).cloned())?;
    Some((dir.join(&folder), folder))
}

/// Reads directory plugin `id` again (plugin thread only).
fn reread(packages: &Packages, id: &str) -> Result<Package, PackageFailure> {
    let (path, folder) =
        folder_of(packages, id).ok_or_else(|| PackageFailure::Gone(id.to_owned()))?;
    let package =
        read_package(&path, &folder).map_err(|_| PackageFailure::Invalid(id.to_owned()))?;
    if package.manifest.id != id {
        return Err(PackageFailure::Invalid(id.to_owned()));
    }
    Ok(package)
}

/// Writes `change` to the grants file, failing closed.
fn save(
    packages: &Packages,
    id: &str,
    change: impl FnOnce(&mut Grants) -> Result<(), hexe_core::plugin::grants::GrantsError>,
) -> Result<(), PackageFailure> {
    let store = lock(packages).store.clone();
    let Some(store) = store else {
        return Err(PackageFailure::GrantsNotSaved(id.to_owned()));
    };
    match store.update(change) {
        Ok(g) => {
            lock(packages).grants = GrantsRead::Ok(g);
            Ok(())
        }
        Err(e) => {
            tracing::warn!(plugin = id, error = %e, "grants not saved");
            if matches!(e, hexe_core::plugin::grants::GrantsError::Unreadable(_)) {
                lock(packages).grants = GrantsRead::Unreadable(e.to_string());
            }
            Err(PackageFailure::GrantsNotSaved(id.to_owned()))
        }
    }
}

/// Enables directory plugin `id` (loads it, or reloads it when loaded):
/// re-reads and re-hashes once; files that no longer hash to `expected`
/// (the hash the user saw) grant and load nothing ([`PackageFailure::
/// Changed`]). `Without` and `Grant` write the entry first (fail closed);
/// `Answered` uses the entry for these files, or none when nothing is
/// requested; a plugin that would ask is never loaded by it.
pub fn enable_package(
    host: &StdMutex<PluginHost>,
    packages: &Packages,
    id: &str,
    expected: Option<PluginHash>,
    decision: Decision,
) -> Result<(), PackageFailure> {
    let package = reread(packages, id)?;
    let loaded = lock_host(host).is_loaded(id);
    if expected.is_some_and(|h| h != package.hash) {
        return Err(PackageFailure::Changed(Box::new(ConsentInfo::changed(
            &package, false,
        ))));
    }
    let requested = package.manifest.capabilities.clone();
    let granted = match decision {
        Decision::Answered => {
            if requested.is_empty() {
                Vec::new()
            } else {
                let p = lock(packages);
                let entry = p
                    .grants
                    .grants()
                    .and_then(|g| g.current(id, &package.hash))
                    .cloned();
                drop(p);
                match entry {
                    Some(e) => e.granted,
                    // Would ask: the caller must open the dialog.
                    None if loaded => {
                        lock_host(host).unload(id);
                        lock(packages).loaded.remove(id);
                        return Err(PackageFailure::FilesChanged(id.to_owned()));
                    }
                    None => {
                        return Err(PackageFailure::Changed(Box::new(ConsentInfo::changed(
                            &package, false,
                        ))))
                    }
                }
            }
        }
        Decision::Without | Decision::Grant(_) => {
            let chosen: Vec<Capability> = match decision {
                Decision::Grant(caps) => caps
                    .into_iter()
                    .filter(|c| requested.contains(c) && c.available())
                    .collect(),
                _ => Vec::new(),
            };
            let hash = package.hash;
            let keep = chosen.clone();
            save(packages, id, move |g| {
                // A new answer starts with autoload off (D3: it pins what
                // was approved, and these files are new to it).
                let autoload = g.current(id, &hash).is_some_and(|e| e.autoload);
                g.set(
                    id,
                    GrantEntry {
                        hash,
                        granted: keep,
                        autoload,
                    },
                )
            })?;
            chosen
        }
    };
    load_package(host, packages, &package, &granted)
}

/// Grants a running plugin more (the review dialog's `[ Grant ]`): the
/// files must still hash to what runs and to `expected`; the entry gains
/// `caps` (hash and autoload kept) and the registry grants them at once.
pub fn grant_more(
    host: &StdMutex<PluginHost>,
    packages: &Packages,
    id: &str,
    expected: PluginHash,
    caps: Vec<Capability>,
) -> Result<(), PackageFailure> {
    let package = reread(packages, id)?;
    let running = lock(packages).loaded.get(id).copied();
    if package.hash != expected || running != Some(package.hash) {
        return Err(PackageFailure::Changed(Box::new(ConsentInfo::changed(
            &package, true,
        ))));
    }
    let caps: Vec<Capability> = caps
        .into_iter()
        .filter(|c| package.manifest.capabilities.contains(c) && c.available())
        .collect();
    let hash = package.hash;
    let add = caps.clone();
    save(packages, id, move |g| {
        let mut entry = g.current(id, &hash).cloned().unwrap_or(GrantEntry {
            hash,
            granted: Vec::new(),
            autoload: false,
        });
        for c in add {
            if !entry.granted.contains(&c) {
                entry.granted.push(c);
            }
        }
        g.set(id, entry)
    })?;
    let registry = lock_host(host).registry().clone();
    registry.grant(id, &caps);
    Ok(())
}

/// Withdraws `cap` from plugin `id` at once (§13.6): the registry refuses
/// its next use; the entry loses it (hash and autoload kept). Never
/// unloads or faults the plugin.
pub fn revoke(
    host: &StdMutex<PluginHost>,
    packages: &Packages,
    id: &str,
    cap: &Capability,
) -> Result<(), PackageFailure> {
    let registry = lock_host(host).registry().clone();
    registry.revoke(id, cap);
    let running = lock(packages).loaded.get(id).copied();
    let cap = cap.clone();
    save(packages, id, move |g| {
        if let Some(mut entry) = g.get(id).cloned() {
            if running.is_none_or(|h| h == entry.hash) {
                entry.granted.retain(|c| *c != cap);
                g.set(id, entry)?;
            }
        }
        Ok(())
    })
}

/// Turns autoload on or off for plugin `id` (§13.7): only while it runs
/// and its files still hash to what runs and to the entry; pinned to that
/// hash. Answers the pin's short form.
pub fn set_autoload(
    host: &StdMutex<PluginHost>,
    packages: &Packages,
    id: &str,
    on: bool,
) -> Result<String, PackageFailure> {
    let enabled = lock_host(host).state(id) == Some(plugin::PluginState::Enabled);
    if on && !enabled {
        return Err(PackageFailure::NotEnabled(id.to_owned()));
    }
    let package = reread(packages, id)?;
    let running = lock(packages).loaded.get(id).copied();
    if on && running != Some(package.hash) {
        return Err(PackageFailure::ReloadFirst(id.to_owned()));
    }
    let hash = package.hash;
    let needs_entry = !package.manifest.capabilities.is_empty();
    save(packages, id, move |g| {
        let entry = match g.current(id, &hash).cloned() {
            Some(mut e) => {
                e.autoload = on;
                e
            }
            // An entry exists for other files: never rewritten by a turn
            // off (it is not this plugin's answer any more).
            None if !on => return Ok(()),
            // A plugin that asks needs its answer first (it has one: it
            // runs these bytes, which were approved).
            None if needs_entry => return Ok(()),
            None => GrantEntry {
                hash,
                granted: Vec::new(),
                autoload: on,
            },
        };
        g.set(id, entry)
    })?;
    Ok(hash.short())
}

/// Forgets what runs for plugin `id` (it was unloaded).
pub fn forget(packages: &Packages, id: &str) {
    lock(packages).loaded.remove(id);
}

/// Start: scans, then loads every directory plugin whose entry says
/// autoload **and** whose files hash to it. Returns the ids skipped
/// because their files changed (one notice names them). Never asks.
pub fn autoload(host: &StdMutex<PluginHost>, packages: &Packages) -> (Vec<String>, Vec<String>) {
    rescan(packages);
    let (todo, skipped) = {
        let p = lock(packages);
        let Some(grants) = p.grants.grants() else {
            return (Vec::new(), Vec::new());
        };
        let mut todo: Vec<(Package, Vec<Capability>)> = Vec::new();
        let mut skipped = Vec::new();
        for (id, entry) in grants.iter().filter(|(_, e)| e.autoload) {
            match p.scan.package(id) {
                Some(pk) if pk.hash == entry.hash => todo.push((pk.clone(), entry.granted.clone())),
                Some(_) => skipped.push(id.clone()),
                // Not here (an unmounted folder): kept, not named.
                None => {}
            }
        }
        (todo, skipped)
    };
    let mut errors = Vec::new();
    for (package, granted) in todo {
        if lock_host(host).is_loaded(&package.manifest.id) {
            continue;
        }
        if let Err(e) = load_package(host, packages, &package, &granted) {
            errors.push(match e {
                PackageFailure::Load(text) => text,
                other => format!("{other:?}"),
            });
        }
    }
    (skipped, errors)
}

/// The directory plugins a load may take without a question: nothing
/// requested, or an answer for these files.
pub fn loadable(packages: &Packages) -> Vec<(Package, Vec<Capability>)> {
    let p = lock(packages);
    let grants = p.grants.grants();
    p.scan
        .folders
        .iter()
        .filter_map(|f| match f {
            Found::Package(pk) => Some(pk.as_ref()),
            Found::Invalid { .. } => None,
        })
        .filter_map(|pk| {
            let m = &pk.manifest;
            if m.capabilities.is_empty() {
                return Some((pk.clone(), Vec::new()));
            }
            let entry = grants?.current(&m.id, &pk.hash)?;
            Some((pk.clone(), entry.granted.clone()))
        })
        .collect()
}

/// [`load_package`] for [`super::plugins`]'s load.
pub fn load_loadable(
    host: &StdMutex<PluginHost>,
    packages: &Packages,
    package: &Package,
    granted: &[Capability],
) -> Result<(), String> {
    load_package(host, packages, package, granted).map_err(|e| match e {
        PackageFailure::Load(text) => text,
        other => format!("{other:?}"),
    })
}

/// The info of a loaded or scanned directory plugin.
fn dir_info(
    p: &PackageState,
    registry: &plugin::PluginRegistry,
    id: &str,
    loaded: bool,
) -> Option<PackageInfo> {
    let scanned = p.scan.package(id);
    let folder = scanned
        .map(|pk| pk.folder.clone())
        .or_else(|| p.folders.get(id).cloned())?;
    let hash = scanned.map(|pk| pk.hash);
    let unreadable = p.grants.grants().is_none();
    let entry = p.grants.grants().and_then(|g| g.get(id));
    let (answered, autoload, autoload_lost) = match (entry, hash) {
        (Some(e), Some(h)) if e.hash == h => (Answered::Current, e.autoload, false),
        (Some(e), _) => (Answered::Stale, false, e.autoload),
        (None, _) => (Answered::No, false, false),
    };
    let manifest = scanned.map(|pk| &pk.manifest);
    let (requested, granted, refused) = match registry.access(id).filter(|_| loaded) {
        Some((a, r)) => (a.requested, a.granted, r),
        None => (
            manifest.map(|m| m.capabilities.clone()).unwrap_or_default(),
            if answered == Answered::Current {
                entry.map(|e| e.granted.clone()).unwrap_or_default()
            } else {
                Vec::new()
            },
            Vec::new(),
        ),
    };
    Some(PackageInfo {
        kind: PkgKind::Directory { folder },
        invalid: None,
        requested,
        granted,
        answered,
        autoload,
        autoload_lost,
        hash,
        loaded_hash: if loaded {
            p.loaded.get(id).copied()
        } else {
            None
        },
        refused,
        settings_fields: manifest
            .and_then(|m| m.settings.as_ref())
            .map_or(0, |s| s.fields.len()),
        grants_unreadable: unreadable,
    })
}

/// A bare script's info.
fn script_info(stem: &str, unreadable: bool, refused: Vec<AccessRefusal>) -> PackageInfo {
    PackageInfo {
        kind: PkgKind::Script {
            stem: stem.to_owned(),
        },
        invalid: None,
        requested: Vec::new(),
        granted: Vec::new(),
        answered: Answered::No,
        autoload: false,
        autoload_lost: false,
        hash: None,
        loaded_hash: None,
        refused,
        settings_fields: 0,
        grants_unreadable: unreadable,
    }
}

/// A native plugin's info, when it has any access to show: what its code
/// declares, what it holds (`secrets`, without a dialog) and what it
/// tried without. `None` for a native that asks for nothing and was
/// refused nothing (it is listed as before PC6).
fn native_info(registry: &plugin::PluginRegistry, id: &str) -> Option<PackageInfo> {
    let (access, refused) = registry.access(id)?;
    if access.kind != plugin::AccessKind::Native
        || (access.requested.is_empty() && refused.is_empty())
    {
        return None;
    }
    Some(PackageInfo {
        kind: PkgKind::Native,
        invalid: None,
        requested: access.requested,
        granted: access.granted,
        // Nothing to ask: a native never opens the dialog.
        answered: Answered::Current,
        autoload: false,
        autoload_lost: false,
        hash: None,
        loaded_hash: None,
        refused,
        settings_fields: 0,
        grants_unreadable: false,
    })
}

/// The Extensions rows: the loaded plugins (each file-backed one with its
/// info), then the directory plugins, `INVALID` folders and bare scripts
/// that are not loaded, by folder or stem. Before the first scan only the
/// loaded plugins.
pub fn merge_rows(
    mut loaded: Vec<PluginRow>,
    registry: &plugin::PluginRegistry,
    packages: &Packages,
) -> Vec<PluginRow> {
    let p = lock(packages);
    let unreadable = p.grants.grants().is_none();
    for row in &mut loaded {
        if let Some(stem) = row.id.strip_prefix("script.") {
            let refused = registry.access(&row.id).map(|(_, r)| r).unwrap_or_default();
            row.pkg = Some(Box::new(script_info(stem, unreadable, refused)));
            row.api_version = SCRIPT_API.to_string();
        } else if p.loaded.contains_key(&row.id) {
            row.pkg = dir_info(&p, registry, &row.id, true).map(Box::new);
        } else if row.source == plugin::PluginSource::Native.label() {
            row.pkg = native_info(registry, &row.id).map(Box::new);
        }
    }
    if !p.scanned {
        return loaded;
    }
    let is_loaded = |id: &str| loaded.iter().any(|r| r.id == id);
    let mut more = Vec::new();
    for f in &p.scan.folders {
        match f {
            Found::Package(pk) => {
                let m = &pk.manifest;
                if is_loaded(&m.id) {
                    continue;
                }
                more.push(PluginRow {
                    id: m.id.clone(),
                    name: m.name.clone(),
                    version: m.version.clone(),
                    source: "Rhai",
                    api_version: m.api.to_string(),
                    state: "UNLOADED",
                    description: m.description.clone(),
                    surfaces: m.declared_surfaces(),
                    fault: None,
                    operations: Vec::new(),
                    refused_operations: Vec::new(),
                    pkg: dir_info(&p, registry, &m.id, false).map(Box::new),
                });
            }
            Found::Invalid { folder, reason } => more.push(PluginRow {
                id: format!("{INVALID_PREFIX}{folder}"),
                name: folder.clone(),
                version: String::new(),
                source: "Rhai",
                api_version: String::new(),
                state: "INVALID",
                description: String::new(),
                surfaces: Vec::new(),
                fault: None,
                operations: Vec::new(),
                refused_operations: Vec::new(),
                pkg: Some(Box::new(PackageInfo {
                    kind: PkgKind::Directory {
                        folder: folder.clone(),
                    },
                    invalid: Some(reason.to_string()),
                    ..script_info("", unreadable, Vec::new())
                })),
            }),
        }
    }
    for stem in &p.scan.scripts {
        let id = format!("script.{stem}");
        if is_loaded(&id) {
            continue;
        }
        more.push(PluginRow {
            id,
            name: stem.clone(),
            version: "—".to_owned(),
            source: "Rhai",
            api_version: SCRIPT_API.to_string(),
            state: "UNLOADED",
            description: String::new(),
            surfaces: Vec::new(),
            fault: None,
            operations: Vec::new(),
            refused_operations: Vec::new(),
            pkg: Some(Box::new(script_info(stem, unreadable, Vec::new()))),
        });
    }
    loaded.extend(more);
    loaded
}

/// The manifest settings sections of directory plugins that are not
/// loaded (§13.8): `(plugin id, name, section, asks, changed)`, by id.
/// Loaded is what runs ([`Packages`]' own record) or what `is_loaded`
/// says; a plugin whose load failed is not loaded.
pub fn unloaded_sections(
    packages: &Packages,
    is_loaded: impl Fn(&str) -> bool,
) -> Vec<(String, String, plugin::SettingsSection, bool, bool)> {
    let p = lock(packages);
    let grants = p.grants.grants();
    let mut out: Vec<_> = p
        .scan
        .folders
        .iter()
        .filter_map(|f| match f {
            Found::Package(pk) => Some(pk),
            Found::Invalid { .. } => None,
        })
        .filter(|pk| !p.loaded.contains_key(&pk.manifest.id) && !is_loaded(&pk.manifest.id))
        .filter_map(|pk| {
            let m = &pk.manifest;
            let section = m.settings.clone()?;
            let entry = grants.and_then(|g| g.get(&m.id));
            let changed = entry.is_some_and(|e| e.hash != pk.hash);
            let asks = !m.capabilities.is_empty() && !entry.is_some_and(|e| e.hash == pk.hash);
            Some((m.id.clone(), m.name.clone(), section, asks, changed))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// True when plugin `id` is a directory plugin: loaded from a folder, or
/// found in the last scan.
pub fn is_directory(packages: &Packages, id: &str) -> bool {
    let p = lock(packages);
    p.loaded.contains_key(id) || p.scan.package(id).is_some()
}

/// Installs the plugin in ZIP archive `archive` into the plugins folder
/// (PC11; plugin thread only). Nothing is loaded or granted: the plugin
/// lists `UNLOADED` and its enable asks for consent like any folder's.
/// With `overwrite` an existing folder is replaced, and any plugin loaded
/// from it is unloaded first (all its handles dropped, rule 8): new files
/// are never run under the old ones' approval.
pub fn install_zip(
    host: &StdMutex<PluginHost>,
    packages: &Packages,
    archive: &Path,
    overwrite: bool,
) -> Result<hexe_core::plugin::install::Installed, PluginsFailure> {
    let dir = lock(packages)
        .dir
        .clone()
        .ok_or_else(|| PluginsFailure::Other("Plugin not installed · no plugins folder".into()))?;
    let installed = hexe_core::plugin::install::install_zip(archive, &dir, overwrite)
        .map_err(|e| PluginsFailure::Other(format!("Plugin not installed · {e}")))?;
    if installed.replaced {
        let ids: Vec<String> = {
            let p = lock(packages);
            p.folders
                .iter()
                .filter(|(_, folder)| **folder == installed.folder)
                .map(|(id, _)| id.clone())
                .chain(std::iter::once(installed.id.clone()))
                .collect()
        };
        for id in ids {
            lock_host(host).unload(&id);
            let mut p = lock(packages);
            p.loaded.remove(&id);
            p.folders.remove(&id);
        }
    }
    rescan(packages);
    Ok(installed)
}

/// Maps a package failure for [`super::plugins`]' reply.
pub fn failed(e: PackageFailure) -> PluginsFailure {
    PluginsFailure::Package(Box::new(e))
}

/// Which thread scanned which folder (tests: never the UI thread).
#[cfg(test)]
pub(super) static SCAN_THREADS: StdMutex<Vec<(Option<String>, Option<PathBuf>)>> =
    StdMutex::new(Vec::new());

#[cfg(test)]
#[path = "plugin_packages_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "plugin_install_tests.rs"]
mod install_tests;
