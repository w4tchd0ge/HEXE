//! Quick Cast wiring (QC1): the engine's [`CastRegistry`], the scanner check
//! slot's pattern. The built-ins are there from the start (five tiny TOML
//! files, parsed in microseconds), so `cast.quick` works the moment the
//! engine is up; the user's `<config>/casts/` and the project's `casts/` load
//! over them on a blocking task and the whole registry is swapped in. A file
//! that does not load is logged and summarised in one warning notice.
//!
//! Running a cast is not done here: the app compiles it into a Ritual attack
//! and the Ritual tab starts it through [`EngineHandle::ritual_start`].
//!
//! Saving (QC2, [`EngineHandle::cast_save`]) writes `<dir>/<id>.toml` on a
//! blocking thread, reloads the whole registry the same way, and answers
//! with [`EngineNotice::CastSaved`], so the new Cast is in the menu at once.
//! The user's folder loads with [`FileTrust::UserConfig`] (absolute file
//! paths allowed), the project's with [`FileTrust::Confined`].

use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex, PoisonError};

use hexe_core::cast::{
    load_cast_dir_trusted, save_cast, Cast, CastRegistry, CastSaveError, FileTrust, SaveDest,
};

use super::{EngineHandle, EngineNotice, RequestId};

/// What a [`EngineHandle::cast_save`] wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CastSaved {
    /// The Cast's id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The file written.
    pub path: PathBuf,
    /// Which folder.
    pub dest: SaveDest,
    /// Its id is a built-in's: the saved copy shadows it.
    pub shadows_builtin: bool,
}

/// The loaded casts. Cheap to clone; readers take a snapshot.
#[derive(Clone)]
pub(super) struct CastSlot {
    registry: Arc<StdMutex<Arc<CastRegistry>>>,
    /// The user's casts folder (`<config>/casts`), if known.
    user_dir: Option<PathBuf>,
    /// The project's casts folder (`<project>/casts`), if a project is open.
    project_dir: Option<PathBuf>,
}

impl Default for CastSlot {
    fn default() -> Self {
        Self::new(None, None)
    }
}

impl CastSlot {
    /// A slot holding the built-ins, loading from `user_dir` then
    /// `project_dir` once [`fill_registry`] runs.
    pub(super) fn new(user_dir: Option<PathBuf>, project_dir: Option<PathBuf>) -> Self {
        Self {
            registry: Arc::new(StdMutex::new(Arc::new(builtin()))),
            user_dir,
            project_dir,
        }
    }

    /// The user's and the project's casts folders.
    pub(super) fn dirs(&self) -> (Option<PathBuf>, Option<PathBuf>) {
        (self.user_dir.clone(), self.project_dir.clone())
    }

    /// The current registry.
    pub(super) fn get(&self) -> Arc<CastRegistry> {
        self.registry
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set(&self, registry: CastRegistry) {
        *self.registry.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(registry);
    }
}

/// The built-ins. A malformed shipped file is a build-time invariant (the
/// core tests load every built-in), so a failure falls back to none rather
/// than refusing to start.
fn builtin() -> CastRegistry {
    CastRegistry::builtin().unwrap_or_else(|e| {
        tracing::warn!(error = %e, "built-in casts failed to load");
        CastRegistry::new()
    })
}

impl EngineHandle {
    /// The loaded casts (QC1), in menu order: built-ins first, then the
    /// user's and the project's. A snapshot; never blocks.
    pub fn casts(&self) -> Arc<CastRegistry> {
        self.inner.casts.get()
    }

    /// The user's casts folder (`<config>/casts`), if known: what the
    /// empty Quick Cast menu points at.
    pub fn casts_user_dir(&self) -> Option<PathBuf> {
        self.inner.casts.dirs().0
    }

    /// True if a project is open, so a Cast can be saved to its `casts/`.
    pub fn casts_project_open(&self) -> bool {
        self.inner.casts.dirs().1.is_some()
    }

    /// Saves `cast` to `dest` (QC2) on a blocking thread: `<dir>/<id>.toml`,
    /// 0600, never over an existing file unless `overwrite`; then reloads
    /// the registry. Answers with [`EngineNotice::CastSaved`].
    pub fn cast_save(&self, cast: Cast, dest: SaveDest, overwrite: bool) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        let slot = self.inner.casts.clone();
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                let (user, project) = slot.dirs();
                let dir = match dest {
                    SaveDest::User => user,
                    SaveDest::Project => project,
                }
                .ok_or_else(|| {
                    CastSaveError::Io(match dest {
                        SaveDest::User => "no config folder".to_owned(),
                        SaveDest::Project => "no project is open".to_owned(),
                    })
                })?;
                let path = save_cast(&dir, dest, &cast, overwrite)?;
                let (registry, _, _) = load_all(&slot);
                slot.set(registry);
                Ok(CastSaved {
                    id: cast.id().to_owned(),
                    name: cast.name().to_owned(),
                    path,
                    dest,
                    shadows_builtin: CastRegistry::is_builtin_id(cast.id()),
                })
            })
            .await
            .unwrap_or_else(|_| Err(CastSaveError::Io("the save failed".to_owned())));
            ui.deliver(EngineNotice::CastSaved { request, result })
                .await;
        });
        request
    }
}

/// Loads the built-ins, then `user_dir`, then `project_dir` off the UI
/// thread and puts the result in `slot`.
pub(super) async fn fill_registry(slot: CastSlot, ui: super::NoticeTx) {
    let (user_dir, project_dir) = slot.dirs();
    if user_dir.is_none() && project_dir.is_none() {
        return;
    }
    let reading = slot.clone();
    let loaded = tokio::task::spawn_blocking(move || load_all(&reading)).await;
    match loaded {
        Ok((registry, failed, first)) => {
            slot.set(registry);
            if let Some(first) = first {
                let text = if failed == 1 {
                    format!("Saved Cast {first} not loaded · see log")
                } else {
                    format!("{failed} saved Casts not loaded ({first}, …) · see log")
                };
                ui.deliver(EngineNotice::Warning(text)).await;
            }
        }
        Err(e) => tracing::warn!(error = %e, "cast loading failed"),
    }
}

/// The built-ins, then the user's folder (absolute paths allowed), then
/// the project's (confined): the registry, how many files failed and the
/// first one's name. Blocking.
fn load_all(slot: &CastSlot) -> (CastRegistry, usize, Option<String>) {
    let (user_dir, project_dir) = slot.dirs();
    let mut registry = builtin();
    let mut failed = 0usize;
    let mut first: Option<String> = None;
    let dirs = [
        user_dir.map(|d| (d, FileTrust::UserConfig)),
        project_dir.map(|d| (d, FileTrust::Confined)),
    ];
    for (dir, trust) in dirs.into_iter().flatten() {
        let report = load_cast_dir_trusted(&dir, &mut registry, trust);
        if !report.loaded.is_empty() {
            tracing::info!(dir = %dir.display(), casts = report.loaded.len(),
                    shadowed = report.shadowed.len(), "loaded casts");
        }
        if report.truncated {
            tracing::warn!(dir = %dir.display(), "too many cast files · the rest were skipped");
        }
        for e in &report.errors {
            tracing::warn!(file = %e.path.display(), error = %e.message, "cast not loaded");
            first.get_or_insert_with(|| {
                e.path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
        }
        failed += report.errors.len();
    }
    (registry, failed, first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slot_starts_with_the_builtins() {
        let slot = CastSlot::default();
        let reg = slot.get();
        assert_eq!(reg.list().first().map(|c| c.id()), Some("bytes-00-ff"));
    }
}
