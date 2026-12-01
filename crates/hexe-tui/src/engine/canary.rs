//! Canary engine wiring (M7): load/save the project's token definitions, build
//! the two-tier matcher, register it as the history store's insert observer, and
//! drive the retroactive sweeps.
//!
//! The matcher itself lives in [`hexe_core::canary`]; this module is only the
//! glue between it, the project's `canary.toml` and the history store. The TUI
//! reaches the shared [`CanaryEngine`] through [`EngineHandle::canary`] (a cheap
//! `Arc` clone, read synchronously like the scope) and mutates it through the
//! handle methods here, which persist and sweep off the UI thread.

use std::sync::Arc;

use hexe_core::canary::{Canary, CanaryEngine, CanaryError, CanaryId, MatchForm};
use hexe_core::history::HistoryStore;
use hexe_core::project::fsutil::create_private_dir_all;

use super::{DataPaths, EngineHandle, EngineNotice, Inner, NoticeTx};

/// Builds the canary matcher from the project's `canary.toml` (empty if there is
/// none or it cannot be read).
pub(super) async fn open_canary(paths: Option<&DataPaths>, ui: &NoticeTx) -> CanaryEngine {
    let Some(path) = paths.map(DataPaths::canary_file) else {
        return CanaryEngine::new();
    };
    let loaded = tokio::task::spawn_blocking(move || hexe_core::canary::load(&path)).await;
    match loaded {
        Ok(Ok(canaries)) => CanaryEngine::with_canaries(canaries),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "canary.toml unreadable; starting with no canaries");
            ui.deliver(EngineNotice::Warning(
                "canary.toml unreadable · starting with no canaries".to_owned(),
            ))
            .await;
            CanaryEngine::new()
        }
        Err(e) => {
            tracing::warn!(error = %e, "canary load task failed");
            CanaryEngine::new()
        }
    }
}

/// Sweeps every stored transaction once through the matcher (a reopened project
/// may already hold traffic carrying a canary). Runs on a spawned task; the
/// dedup in the engine makes it harmless if it races a live insert.
pub(super) fn spawn_initial_sweep(canary: Arc<CanaryEngine>, store: HistoryStore) {
    tokio::spawn(async move {
        sweep(&canary, &store).await;
    });
}

/// One retroactive pass over the store, feeding each row through the matcher.
async fn sweep(canary: &Arc<CanaryEngine>, store: &HistoryStore) {
    let engine = Arc::clone(canary);
    let result = store
        .for_each_message(move |id, source, request, response| {
            engine.scan_entry(id, &source, &request, response.as_deref());
        })
        .await;
    match result {
        Ok(n) => tracing::debug!(rows = n, "canary retroactive sweep complete"),
        Err(e) => tracing::warn!(error = %e, "canary retroactive sweep failed"),
    }
}

impl EngineHandle {
    /// The shared canary matcher (M7). Cheap to clone; the Canary tab reads its
    /// snapshot synchronously, as tools read the scope.
    pub fn canary(&self) -> Arc<CanaryEngine> {
        Arc::clone(&self.inner.canary)
    }

    /// Creates an armed canary labelled `label`, persists the set and returns
    /// it. A brand-new token has no history, so no sweep is needed.
    pub fn canary_create(&self, label: &str) -> Result<Canary, CanaryError> {
        let canary = Canary::create(label)?;
        self.inner.canary.add_canary(canary.clone());
        persist(&self.inner);
        Ok(canary)
    }

    /// Deletes a canary (and its hits) and persists.
    pub fn canary_remove(&self, id: &CanaryId) -> bool {
        let removed = self.inner.canary.remove_canary(id);
        if removed {
            persist(&self.inner);
        }
        removed
    }

    /// Toggles a canary active/inactive, persists, and — when turning it back
    /// on — sweeps history to backfill the hits it missed while off.
    pub fn canary_set_active(&self, id: &CanaryId, active: bool) -> Option<bool> {
        let r = self.inner.canary.set_active(id, active)?;
        persist(&self.inner);
        if active {
            self.spawn_sweep();
        }
        Some(r)
    }

    /// Renames a canary and persists.
    pub fn canary_rename(&self, id: &CanaryId, label: &str) -> bool {
        let renamed = self.inner.canary.rename(id, label);
        if renamed {
            persist(&self.inner);
        }
        renamed
    }

    /// Adds a custom match form to a canary (tier-2 part a: promote to the
    /// automaton), persists, then sweeps history to record the retroactive hits
    /// (tier-2 part b). Returns false if the canary is absent or the form is
    /// empty.
    pub fn canary_add_form(&self, id: &CanaryId, form: MatchForm) -> bool {
        if !self.inner.canary.add_form(id, form) {
            return false;
        }
        persist(&self.inner);
        self.spawn_sweep();
        true
    }

    /// Spawns a retroactive sweep over the whole store (used after a form is
    /// added or a canary reactivated).
    fn spawn_sweep(&self) {
        if let Some(store) = self.inner.history.clone() {
            let canary = Arc::clone(&self.inner.canary);
            tokio::spawn(async move {
                sweep(&canary, &store).await;
            });
        }
    }
}

/// Writes the current canary definitions to `canary.toml` off the UI thread.
fn persist(inner: &Arc<Inner>) {
    let Some(path) = inner.options.paths.as_ref().map(DataPaths::canary_file) else {
        return;
    };
    let canaries = inner.canary.canaries();
    let ui = inner.ui.clone();
    tokio::spawn(async move {
        let result = tokio::task::spawn_blocking(move || {
            if let Some(dir) = path.parent() {
                create_private_dir_all(dir).map_err(|e| e.to_string())?;
            }
            hexe_core::canary::save(&path, &canaries).map_err(|e| e.to_string())
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        if let Err(e) = result {
            tracing::warn!(error = %e, "canary.toml not saved");
            ui.deliver(EngineNotice::Error(
                "canary.toml not saved · see log".to_owned(),
            ))
            .await;
        }
    });
}
