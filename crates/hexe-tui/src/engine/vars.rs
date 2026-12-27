//! The variable store on the engine (P0.2): the shared
//! [`hexe_core::vars::SharedVars`] every sender substitutes from, loaded
//! from the user's `<config>/variables.toml` and the project's
//! `<project>/variables.toml`, and the calls that read, change and reload
//! it. Files are read and written off the UI thread; a file that does not
//! parse is reported with its reason and that scope starts empty (the file
//! itself is left alone).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};

use hexe_core::net::Target;
use hexe_core::project::fsutil::{create_private_dir_all, io_reason, write_bounded};
use hexe_core::vars::{SharedVars, VarError, VarFile, VarStore, MAX_FILE};

use super::{EngineHandle, EngineNotice, Inner, NoticeTx};

/// The file name of a variables file, in the config directory and in a
/// project.
pub const VARS_FILE: &str = "variables.toml";

/// Which variables file an edit goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VarHome {
    /// The user's file (`<config>/variables.toml`), every project.
    Global,
    /// The project's file (`<project>/variables.toml`).
    Project,
}

impl VarHome {
    /// `global` / `project`.
    pub fn label(self) -> &'static str {
        match self {
            VarHome::Global => "global",
            VarHome::Project => "project",
        }
    }
}

/// Where the two variables files live (`None`: that scope is memory-only).
#[derive(Debug, Clone, Default)]
pub(super) struct VarPaths {
    pub(super) global: Option<PathBuf>,
    pub(super) project: Option<PathBuf>,
    /// The scopes whose file did not load at the last (re)load, each with
    /// why: an edit to one is refused and never written, so a file with one
    /// typo is not replaced by the one variable just set (QA-2429); the
    /// Variables view and its reload say which and why (QA-2441). Shared by
    /// every copy.
    pub(super) unloaded: Arc<StdMutex<HashMap<VarHome, String>>>,
    /// Reloads finished so far (shared by every copy): the Variables view
    /// re-opens on the notice of the reload it asked for, not on an older
    /// edit's.
    pub(super) reloads: Arc<AtomicU64>,
}

impl VarPaths {
    fn of(&self, home: VarHome) -> Option<&PathBuf> {
        match home {
            VarHome::Global => self.global.as_ref(),
            VarHome::Project => self.project.as_ref(),
        }
    }

    /// True when `home`'s file did not load at the last (re)load.
    fn is_unloaded(&self, home: VarHome) -> bool {
        self.unloaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&home)
    }
}

/// Reads one variables file: a missing file is an empty scope; one that is
/// too large or does not parse is an error naming why.
fn read_file(path: &Path) -> Result<VarFile, String> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(VarFile::default()),
        Err(e) => return Err(e.to_string()),
    };
    // A FIFO or a device would block the read (and every later write, which
    // waits on the same lock) or never end.
    if !meta.is_file() {
        return Err("not a regular file".to_owned());
    }
    if meta.len() > MAX_FILE as u64 {
        return Err(VarError::TooLarge.to_string());
    }
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    VarFile::from_toml(&text).map_err(|e| e.to_string())
}

/// Reads both files (blocking); each failure is `(home, reason)`.
fn read_store(paths: &VarPaths) -> (VarStore, Vec<(VarHome, String)>) {
    let mut store = VarStore::default();
    let mut problems = Vec::new();
    for home in [VarHome::Global, VarHome::Project] {
        let Some(path) = paths.of(home) else { continue };
        match read_file(path) {
            Ok(file) => match home {
                VarHome::Global => store.global = file,
                VarHome::Project => store.project = file,
            },
            Err(why) => problems.push((home, why)),
        }
    }
    (store, problems)
}

/// `base` with every variable of `over` on top (same name: `over` wins).
fn overlay(mut base: VarStore, over: &VarStore) -> VarStore {
    for (file, top) in [
        (&mut base.global, &over.global),
        (&mut base.project, &over.project),
    ] {
        for (name, value) in &top.vars {
            file.vars.insert(name.clone(), value.clone());
        }
        for (key, vars) in &top.target {
            let table = file.target.entry(key.clone()).or_default();
            for (name, value) in vars {
                table.insert(name.clone(), value.clone());
            }
        }
    }
    base
}

/// Loads the store from its files into `shared`, with a warning per file
/// that did not load. `announce` also tells the UI
/// ([`EngineNotice::VarsChanged`]): a reload does, the load at engine start
/// does not (nothing shows variables yet, and the start's notices stay as
/// they were on a small channel).
pub(super) async fn load(
    shared: SharedVars,
    paths: VarPaths,
    io: Arc<tokio::sync::Mutex<()>>,
    ui: NoticeTx,
    announce: bool,
) {
    let _io = io.lock().await;
    let unloaded = Arc::clone(&paths.unloaded);
    let reloads = Arc::clone(&paths.reloads);
    let memory_only = (paths.global.is_none(), paths.project.is_none());
    let read = tokio::task::spawn_blocking(move || read_store(&paths)).await;
    let (store, problems) = match read {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(error = %e, "variables load task failed");
            return;
        }
    };
    // The load at engine start may land after an edit (a variable set
    // right away): what the store holds by then goes on top of the files.
    // A reload replaces the store with the files, as asked; a scope with
    // no file (no project open) is memory-only and keeps what it holds.
    let now = shared.get();
    let mut store = if announce {
        store
    } else {
        overlay(store, &now)
    };
    if memory_only.0 {
        store.global = now.global.clone();
    }
    if memory_only.1 {
        store.project = now.project.clone();
    }
    shared.set(store);
    *unloaded.lock().unwrap_or_else(PoisonError::into_inner) = problems.iter().cloned().collect();
    for (home, why) in problems {
        tracing::warn!(scope = home.label(), error = %why, "variables.toml not loaded");
        ui.deliver(EngineNotice::Warning(format!(
            "{} variables.toml not loaded · {why}",
            home.label()
        )))
        .await;
    }
    if announce {
        reloads.fetch_add(1, Ordering::SeqCst);
        ui.deliver(EngineNotice::VarsChanged).await;
    }
}

/// Writes `file` to `path` (owner-only, atomic), blocking.
fn write_file(path: &Path, file: &VarFile) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        create_private_dir_all(dir).map_err(|e| e.to_string())?;
    }
    // The load at engine start can add the file's variables to ones set
    // meanwhile, so the whole is checked here too.
    write_bounded(path, file.to_toml().as_bytes(), MAX_FILE as u64).map_err(|e| io_reason(&e))
}

/// `edit` applied to `home`'s file of the shared store (the store is
/// unchanged when it fails).
fn apply(
    shared: &SharedVars,
    home: VarHome,
    edit: &impl Fn(&mut VarFile) -> Result<(), VarError>,
) -> Result<(), VarError> {
    let mut store = (*shared.get()).clone();
    let file = match home {
        VarHome::Global => &mut store.global,
        VarHome::Project => &mut store.project,
    };
    edit(file)?;
    shared.set(store);
    Ok(())
}

/// Applies `edit` to `home`'s file in the shared store, then writes that
/// file off the UI thread and tells the UI. The store changes at once (the
/// next send uses it); a failed write is reported. The edit is applied
/// again under the io lock before the write (QA-2433): a reload that was
/// reading the files when the edit was made replaces the store with them,
/// and the edit goes back on top instead of being lost. Every edit is a
/// set or a remove, so applying it twice changes nothing more.
fn change(
    inner: &Arc<Inner>,
    home: VarHome,
    edit: impl Fn(&mut VarFile) -> Result<(), VarError> + Send + 'static,
) -> Result<(), VarError> {
    if inner.var_paths.is_unloaded(home) {
        return Err(VarError::NotLoaded);
    }
    apply(&inner.vars, home, &edit)?;
    let path = inner.var_paths.of(home).cloned();
    let paths = inner.var_paths.clone();
    let ui = inner.ui.clone();
    let (shared, io) = (inner.vars.clone(), inner.var_io.clone());
    tokio::spawn(async move {
        if let Some(path) = path {
            // Writes land in order, and each writes the store as it is
            // when its turn comes (two quick edits end with the newer one).
            let _io = io.lock().await;
            // The engine-start load may have found the file broken after
            // this edit was made: the file is kept as it is (QA-2429).
            if paths.is_unloaded(home) {
                ui.deliver(EngineNotice::Error(format!(
                    "{} variables.toml not saved · it did not load; fix it, then Reload",
                    home.label()
                )))
                .await;
                return;
            }
            if let Err(e) = apply(&shared, home, &edit) {
                ui.deliver(EngineNotice::Error(format!(
                    "{} variables.toml not saved · {e}",
                    home.label()
                )))
                .await;
                return;
            }
            let now = shared.get();
            let written = match home {
                VarHome::Global => now.global.clone(),
                VarHome::Project => now.project.clone(),
            };
            let result = tokio::task::spawn_blocking(move || write_file(&path, &written))
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            if let Err(e) = result {
                tracing::warn!(error = %e, "variables.toml not saved");
                ui.deliver(EngineNotice::Error(format!(
                    "{} variables.toml not saved · {e}",
                    home.label()
                )))
                .await;
            }
        }
        ui.deliver(EngineNotice::VarsChanged).await;
    });
    Ok(())
}

impl EngineHandle {
    /// The variables as they are now (a cheap snapshot; sync, like the
    /// scope).
    pub fn vars(&self) -> Arc<VarStore> {
        self.inner.vars.get()
    }

    /// Sets `name` in `home`'s file (for `target` only when given). The
    /// store changes at once; the file is written off the UI thread and
    /// [`EngineNotice::VarsChanged`] follows.
    pub fn var_set(
        &self,
        home: VarHome,
        target: Option<&Target>,
        name: &str,
        value: &str,
    ) -> Result<(), VarError> {
        let (target, name, value) = (target.cloned(), name.to_owned(), value.to_owned());
        change(&self.inner, home, move |f| {
            f.set(target.as_ref(), &name, &value)
        })
    }

    /// Removes `name` from `home`'s file (its `target` table when given).
    #[allow(dead_code)] // tests; the editable Variables view (follow-up) deletes with it
    pub fn var_remove(&self, home: VarHome, target: Option<&Target>, name: &str) {
        // Removing cannot fail; a name that is not there changes nothing.
        let (target, name) = (target.cloned(), name.to_owned());
        let _ = change(&self.inner, home, move |f| {
            f.remove(target.as_ref(), &name);
            Ok(())
        });
    }

    /// True when `home` has a file, so an edit to it outlives the session
    /// (no project open: the project scope is memory-only).
    pub fn var_persists(&self, home: VarHome) -> bool {
        self.inner.var_paths.of(home).is_some()
    }

    /// The project's variables file, if a project is open.
    #[cfg(test)]
    pub fn var_project_path(&self) -> Option<PathBuf> {
        self.inner.var_paths.project.clone()
    }

    /// The scopes whose file did not load at the last (re)load, global
    /// first, each with why (QA-2441).
    pub fn vars_not_loaded(&self) -> Vec<(VarHome, String)> {
        let map = self
            .inner
            .var_paths
            .unloaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        [VarHome::Global, VarHome::Project]
            .into_iter()
            .filter_map(|h| map.get(&h).map(|why| (h, why.clone())))
            .collect()
    }

    /// Reloads finished so far; [`EngineNotice::VarsChanged`] follows each.
    pub fn vars_reloads(&self) -> u64 {
        self.inner.var_paths.reloads.load(Ordering::SeqCst)
    }

    /// Re-reads both variables files (after an edit outside HEXE);
    /// [`EngineNotice::VarsChanged`] follows.
    pub fn vars_reload(&self) {
        tokio::spawn(load(
            self.inner.vars.clone(),
            self.inner.var_paths.clone(),
            self.inner.var_io.clone(),
            self.inner.ui.clone(),
            true,
        ));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_startup_load_keeps_an_edit_made_before_it_landed() {
        let mut files = VarStore::default();
        files.project.vars.insert("a".into(), "file".into());
        files.project.vars.insert("b".into(), "file".into());
        let mut edited = VarStore::default();
        edited.project.vars.insert("b".into(), "edit".into());
        edited
            .project
            .target
            .entry("https://x.example".into())
            .or_default()
            .insert("t".into(), "edit".into());
        let got = overlay(files, &edited);
        assert_eq!(got.project.vars.get("a").map(String::as_str), Some("file"));
        assert_eq!(got.project.vars.get("b").map(String::as_str), Some("edit"));
        assert!(got.project.target.contains_key("https://x.example"));
    }

    use std::time::Duration;

    use hexe_core::net::{Scheme, Target};

    use super::*;
    use crate::testkit::engine::RealEngine;

    async fn changed(rig: &mut RealEngine) {
        rig.wait_for("the variables notice", |n| {
            matches!(n, EngineNotice::VarsChanged)
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_variable_is_set_written_and_read_back_after_a_reload() {
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let api = Target::new(Scheme::Https, "api.example.com", 443);
        handle
            .var_set(
                VarHome::Project,
                None,
                "base",
                "https://staging.example.com",
            )
            .expect("set");
        handle
            .var_set(VarHome::Project, Some(&api), "token", "abc")
            .expect("set");
        // The store changes at once.
        assert_eq!(
            handle.vars().project.vars.get("base").map(String::as_str),
            Some("https://staging.example.com")
        );
        let path = handle
            .inner
            .var_paths
            .project
            .clone()
            .expect("a project file");
        // Both edits are in the file once both writes have had their turn:
        // each edit's write task sends its notice after writing. Polling the
        // file is not enough (QA-3062): the first task writes the whole
        // store, both edits included, while the second still waits on the
        // io lock and would rewrite the file over the outside edit below.
        changed(&mut rig).await;
        changed(&mut rig).await;
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            text.contains("base = \"https://staging.example.com\""),
            "{text}"
        );
        assert!(
            text.contains("[target.\"https://api.example.com\"]"),
            "{text}"
        );
        // An edit outside HEXE is picked up by a reload.
        std::fs::write(&path, "[vars]\nbase = \"https://prod.example.com\"\n").expect("edit");
        handle.vars_reload();
        // The edits' notices are taken, so the next one is the reload's.
        changed(&mut rig).await;
        assert_eq!(handle.vars_reloads(), 1, "the notice is the reload's");
        let vars = handle.vars();
        assert_eq!(
            vars.project.vars.get("base").map(String::as_str),
            Some("https://prod.example.com")
        );
        assert!(vars.project.target.is_empty());
        // A bad name is refused and changes nothing.
        assert!(handle
            .var_set(VarHome::Project, None, "bad name", "x")
            .is_err());
        handle.var_remove(VarHome::Project, None, "base");
        assert!(handle.vars().project.vars.is_empty());
        rig.shutdown(Duration::from_secs(3)).await;
    }

    /// QA-3062: the wait above holds when the second edit's write is still
    /// queued after the first has written both edits (the interleaving the
    /// old file poll lost under load: that write then landed over the
    /// outside edit and the reload read `staging` back). Forced here by a
    /// task holding the io lock between the two writes.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_reload_reads_the_outside_edit_after_a_queued_write() {
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let api = Target::new(Scheme::Https, "api.example.com", 443);
        let path = handle
            .inner
            .var_paths
            .project
            .clone()
            .expect("a project file");
        let io = handle.inner.var_io.clone();
        let held = io.clone().lock_owned().await;
        handle
            .var_set(
                VarHome::Project,
                None,
                "base",
                "https://staging.example.com",
            )
            .expect("set");
        // Let the first write queue, then a blocker behind it, then the
        // second write behind the blocker (the io lock is fair).
        tokio::time::sleep(Duration::from_millis(100)).await;
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        let blocker = tokio::spawn(async move {
            let _io = io.lock_owned().await;
            let _ = released.await;
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        handle
            .var_set(VarHome::Project, Some(&api), "token", "abc")
            .expect("set");
        tokio::time::sleep(Duration::from_millis(100)).await;
        drop(held);
        // The first write lands with both edits; the second still waits.
        changed(&mut rig).await;
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(text.contains("[target."), "{text}");
        let _ = release.send(());
        blocker.await.expect("blocker");
        changed(&mut rig).await;
        std::fs::write(&path, "[vars]\nbase = \"https://prod.example.com\"\n").expect("edit");
        handle.vars_reload();
        changed(&mut rig).await;
        assert_eq!(handle.vars_reloads(), 1, "the notice is the reload's");
        assert_eq!(
            handle.vars().project.vars.get("base").map(String::as_str),
            Some("https://prod.example.com")
        );
        rig.shutdown(Duration::from_secs(3)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_file_that_does_not_parse_is_reported_and_left_alone() {
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let path = handle
            .inner
            .var_paths
            .project
            .clone()
            .expect("a project file");
        std::fs::write(&path, "[vars]\nx = 1\n").expect("write");
        handle.vars_reload();
        let warning = rig
            .wait_for("the warning", |n| matches!(n, EngineNotice::Warning(_)))
            .await;
        match warning {
            EngineNotice::Warning(text) => {
                assert!(
                    text.starts_with("project variables.toml not loaded"),
                    "{text}"
                );
            }
            other => panic!("{other:?}"),
        }
        assert!(handle.vars().project.is_empty());
        assert_eq!(
            std::fs::read_to_string(&path).expect("kept"),
            "[vars]\nx = 1\n"
        );
        rig.shutdown(Duration::from_secs(3)).await;
    }

    /// QA-2429: setting a variable while its scope's file did not load is
    /// refused and the file is never rewritten (it would have been replaced
    /// by the one variable set); a fixed file and a reload lift that.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_file_that_did_not_load_is_never_overwritten_by_an_edit() {
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let path = handle
            .inner
            .var_paths
            .project
            .clone()
            .expect("a project file");
        let broken = "[vars]\nkeep = \"me\"\nother = \"too\"\noops = 1\n";
        std::fs::write(&path, broken).expect("write");
        handle.vars_reload();
        rig.wait_for("the warning", |n| matches!(n, EngineNotice::Warning(_)))
            .await;
        assert_eq!(
            handle.var_set(VarHome::Project, None, "new", "x"),
            Err(VarError::NotLoaded)
        );
        assert_eq!(std::fs::read_to_string(&path).expect("kept"), broken);
        assert!(handle.vars().project.is_empty());
        // Fixed and reloaded: edits are taken again and keep the file's own.
        std::fs::write(&path, "[vars]\nkeep = \"me\"\n").expect("fix");
        handle.vars_reload();
        for _ in 0..crate::testkit::engine::polls(25) {
            if !handle.vars().project.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        handle
            .var_set(VarHome::Project, None, "new", "x")
            .expect("set");
        let mut text = String::new();
        for _ in 0..crate::testkit::engine::polls(25) {
            text = std::fs::read_to_string(&path).unwrap_or_default();
            if text.contains("new = ") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(text.contains("keep = \"me\""), "{text}");
        assert!(text.contains("new = \"x\""), "{text}");
        rig.shutdown(Duration::from_secs(3)).await;
    }

    /// QA-2433: an edit made while a reload is reading the files is not
    /// lost: the reload replaces the store with the files, then the edit's
    /// write puts it back on top before writing, so the store and the file
    /// both end with the file's own variables and the edit.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_edit_made_during_a_reload_is_kept() {
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let path = handle
            .inner
            .var_paths
            .project
            .clone()
            .expect("a project file");
        // The reload is held at its read: it takes the io lock first and
        // waits there, then the edit is made and its write queues behind.
        let held = handle.inner.var_io.clone().lock_owned().await;
        std::fs::write(&path, "[vars]\noutside = \"file\"\n").expect("write");
        handle.vars_reload();
        // Let the reload reach the lock before the edit's write does.
        tokio::time::sleep(Duration::from_millis(150)).await;
        handle
            .var_set(VarHome::Project, None, "edit", "kept")
            .expect("set");
        drop(held);
        let mut text = String::new();
        for _ in 0..crate::testkit::engine::polls(25) {
            text = std::fs::read_to_string(&path).unwrap_or_default();
            if text.contains("edit = ") && handle.vars_reloads() > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let vars = handle.vars();
        assert_eq!(
            vars.project.vars.get("edit").map(String::as_str),
            Some("kept"),
            "the edit survived the reload in memory"
        );
        assert_eq!(
            vars.project.vars.get("outside").map(String::as_str),
            Some("file"),
            "the reload read the file"
        );
        assert!(text.contains("edit = \"kept\""), "{text}");
        assert!(text.contains("outside = \"file\""), "{text}");
        rig.shutdown(Duration::from_secs(3)).await;
    }

    /// A FIFO in the file's place is refused, not read (which would block
    /// the load, and every write after it, forever).
    #[cfg(unix)]
    #[test]
    fn a_fifo_is_not_read() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join(VARS_FILE);
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success());
        if !made {
            return; // no mkfifo here
        }
        assert_eq!(read_file(&path), Err("not a regular file".to_owned()));
    }
}
