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

use hexe_core::canary::pairing::{self, PairReport};
use hexe_core::canary::sightings::SightingStore;
use hexe_core::canary::{Canary, CanaryEngine, CanaryError, CanaryId, MatchForm};
use hexe_core::history::{HistoryQuery, HistoryStore, SortColumn, SortDir, ToolSource};
use hexe_core::oast::{OastQuery, PayloadId};
use hexe_core::project::fsutil::{create_private_dir_all, quarantine};

use super::{DataPaths, EngineHandle, EngineNotice, Inner, NoticeTx, RequestId};

/// Most proxy rows to a payload's host read for the self-trigger guard.
const OWN_LOADS: u32 = 256;

/// Builds the canary matcher from the project's `canary.toml` (empty if there is
/// none or it cannot be read; an unreadable file is set aside, so the next save
/// does not write over it, CRASHFILES-7).
pub(super) async fn open_canary(paths: Option<&DataPaths>, ui: &NoticeTx) -> CanaryEngine {
    let Some(path) = paths.map(DataPaths::canary_file) else {
        return CanaryEngine::new();
    };
    let loaded = tokio::task::spawn_blocking(move || {
        hexe_core::canary::load(&path).map_err(|e| (e, quarantine(&path).ok()))
    })
    .await;
    match loaded {
        Ok(Ok(canaries)) => CanaryEngine::with_canaries(canaries),
        Ok(Err((e, set_aside))) => {
            tracing::warn!(error = %e, ?set_aside, "canary.toml unreadable; starting with no canaries");
            let name = set_aside
                .as_deref()
                .and_then(std::path::Path::file_name)
                .map(|n| n.to_string_lossy().into_owned());
            ui.deliver(EngineNotice::Warning(match name {
                Some(name) => format!("canary.toml unreadable · set aside as {name} · no canaries"),
                None => "canary.toml unreadable · starting with no canaries".to_owned(),
            }))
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

    /// Watches `canary` and persists the set (the example project's fixed
    /// token; everything else mints its own with [`Self::canary_create`]).
    pub(super) fn canary_add(&self, canary: Canary) {
        self.inner.canary.add_canary(canary);
        persist(&self.inner);
    }

    /// Deletes a canary (and its hits and sightings) and persists.
    pub fn canary_remove(&self, id: &CanaryId) -> bool {
        let removed = self.inner.canary.remove_canary(id);
        if removed {
            persist(&self.inner);
            if self.inner.sightings.remove_canary(id) > 0 {
                self.inner.sightings_writer.changed(None);
            }
        }
        removed
    }

    /// The canary sightings HEXE's browser reported (BX7, G5). Cheap to
    /// clone; Signals reads its snapshot synchronously, as the hits.
    pub fn sightings(&self) -> Arc<SightingStore> {
        Arc::clone(&self.inner.sightings)
    }

    /// Pairs a canary with an Oracle payload, or unpairs it with `None`
    /// (BX7, G6), and persists `canary.toml`.
    pub fn canary_pair(&self, id: &CanaryId, payload: Option<PayloadId>) -> bool {
        let paired = self.inner.canary.set_oast(id, payload);
        if paired {
            persist(&self.inner);
        }
        paired
    }

    /// A canary's Oracle pairing (BX7, G6): its payload's callbacks, each
    /// judged self-triggered or not against the proxy's rows to the
    /// payload's host. Arrives as [`EngineNotice::CanaryPairing`].
    pub fn canary_pairing(&self, id: CanaryId) -> RequestId {
        let request = self.next_request();
        let inner = Arc::clone(&self.inner);
        tokio::spawn(async move {
            let result = pairing_report(&inner, &id).await;
            inner
                .ui
                .deliver(EngineNotice::CanaryPairing {
                    request,
                    canary: id,
                    result,
                })
                .await;
        });
        request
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

/// Reads the Oracle store and the history for `id`'s pairing report.
async fn pairing_report(inner: &Arc<Inner>, id: &CanaryId) -> Result<PairReport, String> {
    let canary = inner
        .canary
        .canary(id)
        .ok_or_else(|| "the canary is gone".to_owned())?;
    let Some(payload) = canary.oast else {
        return Ok(PairReport::not_paired());
    };
    let store = inner
        .oast
        .store()
        .ok_or_else(|| "Oracle is off · its callbacks cannot be read".to_owned())?;
    let mut query = OastQuery::all().by_payload(payload.clone());
    query.newest_first = true;
    query.limit = pairing::MAX_CALLBACKS;
    let rows = store.query(query).await.map_err(|e| e.to_string())?;
    let total = store
        .count(OastQuery::all().by_payload(payload.clone()))
        .await
        .map_err(|e| e.to_string())?;
    let total = usize::try_from(total).unwrap_or(usize::MAX);
    let own_loads = match inner.history.as_ref() {
        Some(history) => history
            .query(HistoryQuery {
                host_patterns: vec![pairing::host_pattern(&payload)],
                sources: vec![ToolSource::Proxy],
                sort: (SortColumn::Id, SortDir::Desc),
                limit: OWN_LOADS,
                ..HistoryQuery::default()
            })
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|s| s.started)
            .collect(),
        None => Vec::new(),
    };
    Ok(pairing::report(
        payload,
        rows.iter().map(|r| r.summary()).collect(),
        total,
        &own_loads,
    ))
}

/// Serialises the `canary.toml` writes (see [`persist`]).
static SAVE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Writes the current canary definitions to `canary.toml` off the UI thread.
fn persist(inner: &Arc<Inner>) {
    let Some(path) = inner.options.paths.as_ref().map(DataPaths::canary_file) else {
        return;
    };
    let engine = Arc::clone(&inner.canary);
    let ui = inner.ui.clone();
    tokio::spawn(async move {
        let result = tokio::task::spawn_blocking(move || {
            // One write at a time, each of the state as it is then: two
            // quick edits (create, then pair) could otherwise land in the
            // wrong order and leave the older state on disk (BX7).
            let _one = SAVE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let canaries = engine.canaries();
            if let Some(dir) = path.parent() {
                create_private_dir_all(dir).map_err(|e| e.to_string())?;
            }
            // One that does not load (it could not be set aside at the
            // start) is never written over.
            hexe_core::canary::load(&path)
                .map_err(|e| format!("the file there does not load ({e})"))?;
            hexe_core::canary::save(&path, &canaries).map_err(|e| e.to_string())
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        if let Err(e) = result {
            tracing::warn!(error = %e, "canary.toml not saved");
            ui.deliver(EngineNotice::Error(format!("canary.toml not saved · {e}")))
                .await;
        }
    });
}
