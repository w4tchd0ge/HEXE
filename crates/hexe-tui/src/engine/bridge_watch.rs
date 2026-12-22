//! Canary sightings from the browser (BX7, `docs/ux/hexglass.md` §10;
//! design G5): the bridge's `canary.watchlist` and `canary.sighting`.
//!
//! - **`canary.watchlist`** answers the ids of the user's active canaries
//!   and their generation; the worker keeps them to itself (the list never
//!   reaches a page or a content script, §10.3). `status` carries the same
//!   generation, so the 1 s tick pushes `event.canary_changed`.
//! - **`canary.sighting`** reads the untrusted body
//!   ([`hexe_core::canary::sightings::parse_sighting`]), drops and counts an
//!   id that is no active canary (`unknown_id`, not an error), refuses a page
//!   out of scope (strict, like a capture), finds the page's history row (the
//!   "page" link) and records the sighting in the project's sightings store.
//! - **Writes and toasts are coalesced** ([`SightingsWriter`]): a burst of
//!   sightings (a page flooding them, say) is one write of the newest state
//!   and one toast with the burst's count of new rows
//!   ([`EngineNotice::CanarySighted`]), [`SAVE_EVERY`] after the burst's
//!   first sighting; a repeat writes but does not toast. Shutdown flushes
//!   the last state.
//!
//! Neither sends traffic or changes the scope (the bridge invariant).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hexe_core::bridge::protocol::{ErrorCode, Request};
use hexe_core::bridge::server::{Answer, Failure};
use hexe_core::canary::sightings::{parse_sighting, SightingError, SightingStore};
use hexe_core::history::{HistoryId, HistoryQuery, SortColumn, SortDir, ToolSource};
use hexe_core::scope::{ScopeStatus, UrlParts};
use serde_json::json;

use super::{bad, EngineBridge, GO_ANSWER};
use crate::engine::notice::{EngineNotice, NoticeTx};
use crate::engine::DataPaths;

/// Most ids `canary.watchlist` answers.
pub const MAX_WATCHLIST: usize = 512;
/// Rows of the page's URL looked at for its link (newest first).
const PAGE_ROWS: u32 = 16;

/// How long the sightings store waits after a change before it writes:
/// at most one write (and one toast) a second, however many sightings come.
pub(crate) const SAVE_EVERY: Duration = Duration::from_secs(1);

/// New sightings, for the UI's toast (page-reported text: escape it): the
/// latest one's sink and host and how many came in the burst.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sighted {
    /// The latest sighting's sink (`innerHTML`).
    pub sink: &'static str,
    /// The latest sighting's page host.
    pub host: String,
    /// New sightings in the burst (at least 1).
    pub count: u32,
}

#[derive(Debug, Default)]
struct Pending {
    /// The store changed since the last write.
    dirty: bool,
    /// A write is scheduled.
    armed: bool,
    /// The burst's toast.
    toast: Option<Sighted>,
    /// The last write failed (told to the UI once until one succeeds).
    failing: bool,
}

/// Debounces the sightings store's writes and coalesces the new-sighting
/// toasts (BX7 security review: a flood rewrote the whole file and toasted
/// for every sighting). Each change marks the store dirty; the first one of
/// a burst schedules one flush `every` later, which writes the state as it
/// is then and sends one toast with the burst's count.
#[derive(Debug)]
pub(crate) struct SightingsWriter {
    store: Arc<SightingStore>,
    ui: NoticeTx,
    every: Duration,
    pending: Mutex<Pending>,
    writes: AtomicU64,
}

impl SightingsWriter {
    /// A writer for `store`, flushing `every` after a burst starts.
    pub(crate) fn new(store: Arc<SightingStore>, ui: NoticeTx, every: Duration) -> Arc<Self> {
        Arc::new(Self {
            store,
            ui,
            every,
            pending: Mutex::new(Pending::default()),
            writes: AtomicU64::new(0),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The store changed (`new`: a new row's sink and page host, for the
    /// toast). Schedules a flush unless one is; never waits. Call it from
    /// inside the runtime.
    pub(crate) fn changed(self: &Arc<Self>, new: Option<(&'static str, String)>) {
        let arm = {
            let mut p = self.lock();
            p.dirty = true;
            if let Some((sink, host)) = new {
                match p.toast.as_mut() {
                    Some(t) => {
                        t.count = t.count.saturating_add(1);
                        t.sink = sink;
                        t.host = host;
                    }
                    None => {
                        p.toast = Some(Sighted {
                            sink,
                            host,
                            count: 1,
                        })
                    }
                }
            }
            !std::mem::replace(&mut p.armed, true)
        };
        if arm {
            let me = Arc::clone(self);
            tokio::spawn(async move {
                tokio::time::sleep(me.every).await;
                me.flush().await;
            });
        }
    }

    /// Writes the store if it changed and sends the burst's toast, now
    /// (the scheduled flush, and shutdown so the last state is kept).
    pub(crate) async fn flush(&self) {
        let (dirty, toast) = {
            let mut p = self.lock();
            p.armed = false;
            (std::mem::take(&mut p.dirty), p.toast.take())
        };
        if dirty {
            self.writes.fetch_add(1, Ordering::Relaxed);
            let result = self.store.save().await;
            let tell = {
                let mut p = self.lock();
                let was = p.failing;
                p.failing = result.is_err();
                result.is_err() && !was
            };
            if let Err(e) = result {
                tracing::warn!(error = %e, "Hexglass: canary sightings could not be saved");
                if tell {
                    let notice = EngineNotice::Error(
                        "Canary sightings not saved · see HEXE's log".to_owned(),
                    );
                    let _ = tokio::time::timeout(GO_ANSWER, self.ui.deliver(notice)).await;
                }
            }
        }
        if let Some(t) = toast {
            let notice = EngineNotice::CanarySighted(Box::new(t));
            let _ = tokio::time::timeout(GO_ANSWER, self.ui.deliver(notice)).await;
        }
    }

    /// How many writes were started (tests).
    #[cfg(test)]
    pub(crate) fn writes(&self) -> u64 {
        self.writes.load(Ordering::Relaxed)
    }
}

/// Opens the project's sightings store, off the UI thread; a session with
/// no project keeps one in memory. The warning says why a stored one could
/// not be read (it was set aside, never deleted).
pub(crate) async fn open_sightings(
    paths: Option<&DataPaths>,
) -> (Arc<SightingStore>, Option<String>) {
    let Some(dir) = paths.map(|p| p.project_dir.clone()) else {
        return (Arc::new(SightingStore::in_memory()), None);
    };
    match tokio::task::spawn_blocking(move || SightingStore::open(&dir)).await {
        Ok((store, None)) => (Arc::new(store), None),
        Ok((store, Some(e))) => {
            tracing::warn!(error = %e, "canary sightings unreadable");
            (
                Arc::new(store),
                Some(format!("Canary sightings could not be read · {e}")),
            )
        }
        Err(e) => {
            tracing::warn!(error = %e, "canary sightings not opened");
            (Arc::new(SightingStore::in_memory()), None)
        }
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn sighting_err(e: SightingError) -> Failure {
    match e {
        SightingError::Bad { field, message } => bad(field, message),
    }
}

/// The ids the browser watches for and their generation (`status` and
/// `canary.watchlist`).
pub(crate) fn watchlist(handle: &super::EngineHandle) -> (u64, Vec<String>) {
    let ids: Vec<String> = handle
        .canary()
        .watchlist(MAX_WATCHLIST)
        .iter()
        .map(|i| i.as_str().to_owned())
        .collect();
    (handle.inner.bridge.canary_generation(&ids), ids)
}

impl EngineBridge {
    /// `canary.watchlist`: the active canaries' ids and their generation.
    pub(super) fn watchlist(&self) -> Result<Answer, Failure> {
        self.need_project()?;
        let (generation, ids) = watchlist(&self.handle);
        Ok(("ok", json!({ "generation": generation, "ids": ids })))
    }

    /// `canary.sighting`: record what the browser saw (in scope only).
    pub(super) async fn sighting(&self, req: &Request) -> Result<Answer, Failure> {
        let report = parse_sighting(&req.body).map_err(sighting_err)?;
        self.need_project()?;
        let store = Arc::clone(&self.handle.inner.sightings);
        let known = self
            .handle
            .canary()
            .canary(&report.canary)
            .is_some_and(|c| c.active && !c.is_scan_owned());
        if !known {
            let dropped = store.note_unknown();
            tracing::info!(dropped, "Hexglass: a sighting of an unknown id was dropped");
            return Ok(("unknown_id", json!({ "dropped": dropped })));
        }
        let u = &report.page;
        let parts = UrlParts::new(u.scheme, &u.host, u.port, &u.target);
        if self.handle.scope().get().url_status(&parts) != ScopeStatus::InScope {
            return Err(Failure::new(
                ErrorCode::OutOfScope,
                "out of scope · add the host in HEXE first",
            ));
        }
        let page = self.page_row(&report.page).await;
        let rec = store.record(&report, page.map(|p| p.0), now_ms());
        // Written and toasted once per burst (see `SightingsWriter`).
        self.handle.inner.sightings_writer.changed(
            rec.new
                .then(|| (report.sink.as_str(), report.page.host.clone())),
        );
        tracing::debug!(
            sink = report.sink.as_str(),
            new = rec.new,
            linked = rec.page.is_some(),
            "Hexglass: the browser saw a canary in a DOM sink"
        );
        Ok((
            "recorded",
            json!({ "sighting": rec.n, "new": rec.new, "page": rec.page }),
        ))
    }

    /// The history row of the page: the newest `GET` of exactly that URL
    /// HEXE's proxy recorded (any of its listeners), or none.
    async fn page_row(&self, url: &hexe_core::assets::validate::HttpUrl) -> Option<HistoryId> {
        let history = self.handle.inner.history.as_ref()?;
        let rows = history
            .query(HistoryQuery {
                host: Some(url.host.clone()),
                scheme: Some(url.scheme),
                port: Some(url.port),
                method: Some("GET".to_owned()),
                path_prefix: Some(url.target.clone()),
                sources: vec![ToolSource::Proxy],
                sort: (SortColumn::Id, SortDir::Desc),
                limit: PAGE_ROWS,
                ..HistoryQuery::default()
            })
            .await
            .map_err(|e| tracing::warn!(error = %e, "Hexglass: history unreadable"))
            .ok()?;
        rows.into_iter().find(|s| s.url == url.target).map(|s| s.id)
    }
}

#[cfg(test)]
#[path = "bridge_watch_tests.rs"]
mod tests;
