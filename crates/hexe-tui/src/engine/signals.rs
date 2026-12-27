//! Engine side of the Signals view: gathers what
//! [`hexe_core::signals::build`] joins, off the UI thread, and loads the
//! exchange a hit leads back to.

use std::collections::HashSet;
use std::sync::Arc;

use hexe_core::findings::Side;
use hexe_core::history::{HistoryId, HistoryRecord};
use hexe_core::oast::planted::{carries, PlantedRecorder};
use hexe_core::oast::store::{PayloadSummary, MAX_PAGE};
use hexe_core::oast::{OastStore, PayloadId};
use hexe_core::signals::{build, Snapshot, Sources};

use super::{EngineHandle, EngineNotice, Inner, RequestId};

/// Interactions read for one snapshot (each is decoded in full).
const MAX_INTERACTIONS: usize = 2_000;
/// Of each payload: its first interactions and its newest.
const FIRST: usize = 16;
const NEWEST: usize = 256;
/// The same for the one payload the view was asked to show.
const MAX_ASKED: usize = 1_000;

impl EngineHandle {
    /// Everything planted and what came back, computed off the UI thread;
    /// arrives as [`EngineNotice::Signals`]. With Oracle off it holds the
    /// canaries and what the project's store has from before. `asked` is a payload to show whoever made it, read
    /// deeper than the others.
    pub fn signals(&self, asked: Option<PayloadId>) -> RequestId {
        let request = self.next_request();
        let inner = Arc::clone(&self.inner);
        tokio::spawn(async move {
            let result = snapshot(&inner, asked).await.map(Arc::new);
            inner
                .ui
                .deliver(EngineNotice::Signals { request, result })
                .await;
        });
        request
    }

    /// Changes whenever a snapshot from [`Self::signals`] may be out of
    /// date for a reason no notice tells of: a canary matched, or a request
    /// with a payload went out or was recorded.
    pub fn signals_revision(&self) -> (u64, usize) {
        (
            self.inner.planted.revision(),
            self.inner.canary.user_hits_ever(),
        )
    }

    /// History row `entry`, which `payload` (if given) was planted in or came
    /// back through. The row is only returned while its request still carries
    /// the payload, so a stored link never shows a different request.
    /// Arrives as [`EngineNotice::SignalExchange`].
    pub fn signal_exchange(&self, entry: HistoryId, payload: Option<PayloadId>) -> RequestId {
        let request = self.next_request();
        let inner = Arc::clone(&self.inner);
        tokio::spawn(async move {
            let result = exchange(&inner, entry, payload).await;
            inner
                .ui
                .deliver(EngineNotice::SignalExchange { request, result })
                .await;
        });
        request
    }
}

async fn exchange(
    inner: &Inner,
    entry: HistoryId,
    payload: Option<PayloadId>,
) -> Result<Option<Box<HistoryRecord>>, String> {
    let store = inner
        .history
        .as_ref()
        .ok_or_else(|| "history is not available".to_owned())?;
    let row = store.get(entry).await.map_err(|e| e.to_string())?;
    Ok(row
        .filter(|r| match &payload {
            Some(p) => carries(r.request.as_bytes(), p).is_some(),
            None => true,
        })
        .map(Box::new))
}

pub(super) async fn snapshot(
    inner: &Arc<Inner>,
    asked: Option<PayloadId>,
) -> Result<Snapshot, String> {
    let mut sources = Sources {
        asked,
        sightings: inner.sightings.snapshot(),
        ..Sources::default()
    };
    if let Some(store) = inner.oast.store() {
        oracle_side(&store, &inner.planted, &mut sources)
            .await
            .map_err(|e| e.to_string())?;
    }
    let canary = Arc::clone(&inner.canary);
    // The canary clone, the join and the sorts of a large project are CPU
    // work.
    let mut sources = tokio::task::spawn_blocking(move || {
        sources.canaries = canary.tab_canaries();
        sources.canary_hits = canary.tab_hits();
        sources
    })
    .await
    .map_err(|e| e.to_string())?;
    if let Some(store) = &inner.history {
        // A match is made after its row is stored, so the row is there. When
        // this cannot be read there is no snapshot: it would be too certain.
        let sent = sources.canary_hits.iter();
        let sent: HashSet<HistoryId> = sent
            .filter(|h| h.side == Side::Request)
            .map(|h| HistoryId(h.txn.0))
            .collect();
        if !sent.is_empty() {
            sources.refused = store
                .refused_rows(sent.into_iter().collect())
                .await
                .map_err(|e| e.to_string())?;
        }
    }
    tokio::task::spawn_blocking(move || build(sources))
        .await
        .map_err(|e| e.to_string())
}

/// Reads the Oracle store's part of the snapshot.
async fn oracle_side(
    store: &OastStore,
    planted: &PlantedRecorder,
    sources: &mut Sources,
) -> Result<(), hexe_core::oast::OastStoreError> {
    let hidden = |total: u64, read: usize| {
        usize::try_from(total)
            .unwrap_or(usize::MAX)
            .saturating_sub(read)
    };
    let mut ends = store
        .ends_per_payload(None, sources.asked.clone(), FIRST, NEWEST, MAX_INTERACTIONS)
        .await?;
    if let Some(id) = &sources.asked {
        let own = store
            .ends_per_payload(Some(id.clone()), None, MAX_ASKED, MAX_ASKED, 2 * MAX_ASKED)
            .await?;
        ends.hidden = ends.hidden.saturating_add(own.hidden);
        ends.rows.extend(own.rows);
        ends.unread.extend(own.unread);
    }
    sources.interactions = ends.rows.iter().map(|r| r.summary()).collect();
    sources.unread = ends.unread;
    sources.interactions_hidden = ends.hidden;
    sources.payloads = store.payload_summaries(0, MAX_PAGE).await?;
    sources.payloads_hidden = hidden(store.payload_count().await?, sources.payloads.len());
    // A hit on a payload older than the page still gets its name.
    let known: HashSet<&PayloadId> = sources
        .payloads
        .iter()
        .map(|p| p.record.payload.id())
        .collect();
    let old: HashSet<PayloadId> = sources
        .interactions
        .iter()
        .map(|i| &i.payload_id)
        .chain(&sources.asked)
        .filter(|id| !known.contains(id))
        .cloned()
        .collect();
    if !old.is_empty() {
        let records = store.payload_records(old.into_iter().collect()).await?;
        sources.payloads_hidden = sources.payloads_hidden.saturating_sub(records.len());
        let hit: HashSet<PayloadId> = sources
            .interactions
            .iter()
            .map(|i| i.payload_id.clone())
            .collect();
        sources
            .payloads
            .extend(records.into_iter().map(|record| PayloadSummary {
                hits: u64::from(hit.contains(record.payload.id())),
                record,
            }));
    }
    // Before the links: one written in between is in at least one of them.
    sources.unlinked = planted.unlinked();
    sources.plantings = store.plantings().await?;
    sources.links = store.planted_totals().await?;
    Ok(())
}
