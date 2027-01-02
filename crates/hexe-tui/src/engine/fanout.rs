//! The fan-out task: the only reader of the proxy's event channel.
//!
//! ```text
//! proxy + intercept ──unbounded──▶ fan-out ──unbounded──▶ HistoryRecorder ──▶ SQLite
//!                                    │  ▲                                        │
//!                                    │  └──────── HistoryEvent (broadcast) ◀─────┘
//!                                    └──bounded (offer / Resync)──▶ UI
//! ```
//!
//! Full events (with bodies) go only to the recorder, which drains to disk,
//! so an unbounded hop there is fine. The UI gets lightweight
//! [`EngineNotice`]s: history rows come from the store's broadcast (they
//! carry the row id the UI needs), intercept and error notices from the
//! proxy events. Every UI notice is *offered*: when the bounded channel is
//! full it is dropped and counted, the task marks itself stale, and as soon
//! as there is room again it sends one [`EngineNotice::Resync`] with its
//! counters. Nothing on this path ever waits for the UI, so the proxy (which
//! only ever pushes into an unbounded channel) is never blocked by it.
//!
//! If the fan-out falls behind the history broadcast (it lags), it drops
//! what is still buffered and recounts with [`HistoryStore::tally`] on a
//! task of its own, so the loop never waits on the database. The tally's
//! highest id tells which later `Added` events are already counted, so the
//! total stays exact; the resync waits for the recount.

use std::collections::BTreeSet;

use hexe_core::history::{HistoryEvent, HistoryId, HistoryResult, HistoryStore};
use hexe_core::http::HttpMessage;
use hexe_core::intercept::InterceptId;
use hexe_core::recast::RecastEvent;
use hexe_core::EngineEvent;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::task::{JoinError, JoinHandle};

use super::notice::{truncate, EngineNotice, NoticeTx, OastHealth, Snapshot};

/// The history side of the fan-out: the store (for re-counting after a
/// lag) and its change feed.
#[derive(Debug)]
pub(super) struct HistoryFeed {
    /// The store the recorder writes to.
    pub store: HistoryStore,
    /// Its change events.
    pub events: broadcast::Receiver<HistoryEvent>,
}

/// Everything the fan-out task owns.
#[derive(Debug)]
pub(super) struct Fanout {
    /// Proxy and intercept events.
    pub input: mpsc::UnboundedReceiver<EngineEvent>,
    /// Full events for the recorder (`None` when there is no history).
    pub recorder: Option<mpsc::UnboundedSender<EngineEvent>>,
    /// History change feed (`None` when there is no history).
    pub history: Option<HistoryFeed>,
    /// The UI channel.
    pub ui: NoticeTx,
    /// Fires when the engine shuts down.
    pub stop: oneshot::Receiver<()>,
    /// Intercept state at startup.
    pub intercept: bool,
    /// Plugin dispatch (I2): each proxied exchange is offered to it, which
    /// runs the HTTP-handler/passive-check hooks off this task when a plugin
    /// is loaded (nothing otherwise).
    pub plugins: Option<super::plugins::Dispatcher>,
}

/// What the fan-out task counted, returned when it exits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FanoutStats {
    /// Events read from the proxy channel.
    pub events: u64,
    /// Events forwarded to the recorder.
    pub recorded: u64,
    /// Resync notices sent.
    pub resyncs: u64,
}

struct Run {
    ui: NoticeTx,
    recorder: Option<mpsc::UnboundedSender<EngineEvent>>,
    plugins: Option<super::plugins::Dispatcher>,
    total: u64,
    pending: BTreeSet<InterceptId>,
    intercept: bool,
    /// A notice was dropped since the last resync.
    stale: bool,
    /// A recount after the history feed lagged; while it runs, resyncs
    /// wait for its result.
    recount: Option<JoinHandle<HistoryResult<Tally>>>,
    /// Ids of rows announced while the recount runs.
    added_during: Vec<HistoryId>,
    /// Rows with ids up to this one are in `total` already (set by the
    /// last recount); their late `Added` events are not counted again.
    counted_upto: Option<HistoryId>,
    stats: FanoutStats,
}

impl Run {
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            history: self.total,
            pending: self.pending.len(),
            intercept: self.intercept,
            dropped: self.ui.dropped(),
        }
    }

    fn offer(&mut self, notice: EngineNotice) {
        if !self.ui.offer(notice) {
            self.stale = true;
        }
    }

    fn record(&mut self, event: EngineEvent) {
        if let Some(tx) = &self.recorder {
            if tx.send(event).is_ok() {
                self.stats.recorded += 1;
            }
        }
    }

    fn on_event(&mut self, event: EngineEvent) {
        self.stats.events += 1;
        match event {
            // Observe/annotate the exchange with plugin hooks (I2) before
            // handing it to the recorder; the dispatcher clones the bytes only
            // when a handler is loaded, so an exchange with no plugin is free.
            EngineEvent::ProxyExchange(ref x) => {
                if let Some(d) = &self.plugins {
                    if !x.request_truncated && !x.response_truncated {
                        d.offer_to(&x.target, &x.request, x.response.as_ref());
                    }
                }
                self.record(event);
            }
            // WebSocket messages carry a backpressure charge that is
            // released once the recorder has stored (or dropped) them.
            EngineEvent::WsMessage(_) | EngineEvent::WsClosed(_) => self.record(event),
            // A request on its way (CQ-5): its row, pending until the
            // exchange's end arrives.
            EngineEvent::ProxyPending(_) => self.record(event),
            EngineEvent::ProxyError(ref e) => {
                let notice = EngineNotice::ProxyError {
                    kind: e.kind,
                    message: truncate(&e.message),
                    host: e.target.as_ref().map(|t| format!("{}:{}", t.host, t.port)),
                };
                self.offer(notice);
                self.record(event);
            }
            EngineEvent::InterceptQueued { id, summary, .. } => {
                self.pending.insert(id);
                let pending = self.pending.len();
                self.offer(EngineNotice::InterceptQueued { summary, pending });
            }
            EngineEvent::InterceptResolved { id, action } => {
                self.pending.remove(&id);
                let pending = self.pending.len();
                self.offer(EngineNotice::InterceptResolved {
                    id,
                    action,
                    pending,
                });
            }
            EngineEvent::InterceptToggled { enabled } => {
                self.intercept = enabled;
                let pending = self.pending.len();
                self.offer(EngineNotice::InterceptToggled { enabled, pending });
            }
            EngineEvent::Notice(text) => self.offer(EngineNotice::Message(truncate(&text))),
            // Future event kinds: nothing for the UI yet.
            _ => {}
        }
    }

    fn on_history(
        &mut self,
        event: Result<HistoryEvent, broadcast::error::RecvError>,
        feed: &mut Option<HistoryFeed>,
    ) {
        match event {
            // A pending row's end: the same row, counted when it was added.
            Ok(HistoryEvent::Completed(summary)) => {
                self.offer(EngineNotice::HistoryUpdated { summary });
            }
            // A pending row is a row: listed and counted now.
            Ok(HistoryEvent::Added(summary) | HistoryEvent::Pending(summary)) => {
                let id = summary.id;
                if self.recount.is_some() {
                    // Provisional; settled when the recount lands.
                    self.added_during.push(id);
                    self.total = self.total.saturating_add(1);
                } else if self.counted_upto.is_none_or(|m| id > m) {
                    self.total = self.total.saturating_add(1);
                }
                let total = self.total;
                self.offer(EngineNotice::HistoryAdded { summary, total });
            }
            Ok(HistoryEvent::Deleted(ids)) => {
                self.total = self.total.saturating_sub(ids.len() as u64);
                if self.recount.is_some() {
                    // The running count may or may not include this.
                    self.start_recount(feed.as_ref());
                }
                let total = self.total;
                self.offer(EngineNotice::HistoryChanged { total });
            }
            Ok(HistoryEvent::Cleared) => {
                self.total = 0;
                if self.recount.is_some() {
                    self.start_recount(feed.as_ref());
                }
                self.offer(EngineNotice::HistoryChanged { total: 0 });
            }
            Ok(HistoryEvent::IngestFailed { count, .. }) => {
                self.offer(EngineNotice::HistoryIngestFailed { count });
            }
            Ok(HistoryEvent::Updated(_)) => self.offer(EngineNotice::HistoryAnnotated),
            Ok(HistoryEvent::Tagged(rows)) => self.offer(EngineNotice::HistoryTagged(rows)),
            Ok(HistoryEvent::WsAdded(summary)) => self.offer(EngineNotice::WsAdded(summary)),
            Ok(_) => {}
            Err(broadcast::error::RecvError::Lagged(missed)) => {
                // Rows changed that we never saw. Skip what is still
                // buffered (all of it predates the recount, so it is in
                // the count) and count again on the store's reader, on a
                // task of its own: a slow read (a body search holding the
                // reader) must not stall the recorder's feed.
                tracing::debug!(missed, "history feed lagged; recounting");
                if let Some(f) = feed {
                    f.events = f.events.resubscribe();
                }
                self.start_recount(feed.as_ref());
                self.stale = true;
            }
            Err(broadcast::error::RecvError::Closed) => *feed = None,
        }
    }

    /// (Re)starts counting the history in the background.
    fn start_recount(&mut self, feed: Option<&HistoryFeed>) {
        if let Some(old) = self.recount.take() {
            old.abort();
        }
        self.added_during.clear();
        if let Some(f) = feed {
            let store = f.store.clone();
            self.recount = Some(tokio::spawn(async move { store.tally().await }));
        }
    }

    /// Settles the history total from a finished recount: the counted rows
    /// plus those announced meanwhile with ids past the count's snapshot.
    fn finish_recount(&mut self, result: Result<HistoryResult<Tally>, JoinError>) {
        self.recount = None;
        match result {
            Ok(Ok((count, upto))) => {
                let later = self
                    .added_during
                    .iter()
                    .filter(|id| upto.is_none_or(|m| **id > m))
                    .count() as u64;
                self.total = count.saturating_add(later);
                self.counted_upto = upto;
            }
            Ok(Err(e)) => tracing::warn!(error = %e, "could not recount history rows"),
            Err(e) => tracing::warn!(error = %e, "history recount task failed"),
        }
        self.added_during.clear();
        // Tell the UI the settled number.
        self.stale = true;
    }
}

/// Rows in the history and the highest id handed out (see
/// [`HistoryStore::tally`]).
type Tally = (u64, Option<HistoryId>);

/// The running recount's result, or never when none runs.
async fn next_recount(
    task: &mut Option<JoinHandle<HistoryResult<Tally>>>,
) -> Result<HistoryResult<Tally>, JoinError> {
    match task {
        Some(t) => t.await,
        None => std::future::pending().await,
    }
}

/// Next history event, or never when there is no feed.
async fn next_history(
    feed: &mut Option<HistoryFeed>,
) -> Result<HistoryEvent, broadcast::error::RecvError> {
    match feed {
        Some(f) => f.events.recv().await,
        None => std::future::pending().await,
    }
}

impl Fanout {
    /// Runs until stopped (then drains what the proxy already sent to the
    /// recorder) or until every proxy sender is gone.
    pub async fn run(self) -> FanoutStats {
        let Fanout {
            mut input,
            recorder,
            mut history,
            ui,
            mut stop,
            intercept,
            plugins,
        } = self;
        let mut run = Run {
            ui,
            recorder,
            plugins,
            total: 0,
            pending: BTreeSet::new(),
            intercept,
            stale: false,
            recount: None,
            added_during: Vec::new(),
            counted_upto: None,
            stats: FanoutStats::default(),
        };
        // The subscription predates any traffic (the recorder subscribed
        // before the proxy started), so this count plus the feed is exact.
        if let Some(f) = &history {
            match f.store.len().await {
                Ok(n) => run.total = n,
                Err(e) => tracing::warn!(error = %e, "could not count history rows"),
            }
        }
        // A second sender for waiting on room: the select arm must not
        // borrow `run` while its handlers mutate it.
        let room = run.ui.clone();
        let first = run.snapshot();
        run.ui.deliver(EngineNotice::Resync(first)).await;
        loop {
            tokio::select! {
                biased;
                _ = &mut stop => {
                    // Hand everything the proxy already emitted to the
                    // recorder, then exit (dropping its sender).
                    while let Ok(ev) = input.try_recv() {
                        run.on_event(ev);
                    }
                    break;
                }
                ev = input.recv() => match ev {
                    Some(ev) => run.on_event(ev),
                    None => break,
                },
                ev = next_history(&mut history) => run.on_history(ev, &mut history),
                done = next_recount(&mut run.recount) => run.finish_recount(done),
                permit = room.reserve(), if run.stale && run.recount.is_none() => match permit {
                    Some(p) => {
                        p.send(EngineNotice::Resync(run.snapshot()));
                        run.ui.note_delivered();
                        run.stale = false;
                        run.stats.resyncs += 1;
                    }
                    // The UI is gone; nothing more to tell it.
                    None => run.stale = false,
                },
            }
        }
        if let Some(r) = run.recount.take() {
            r.abort();
        }
        run.stats
    }
}

/// Forwards Recast progress to the UI until the engine's senders are gone
/// or the UI is. Each event is *delivered* (waits for room): sends are
/// user-initiated, so there are few, and a dropped result would leave a tab
/// "sending" forever. Responses are capped for the UI first
/// ([`cap_for_ui`]).
pub(super) async fn forward_recast(mut events: mpsc::UnboundedReceiver<RecastEvent>, ui: NoticeTx) {
    while let Some(mut event) = events.recv().await {
        cap_for_ui(&mut event);
        if !ui.deliver(EngineNotice::Recast(Box::new(event))).await {
            break;
        }
    }
}

/// Most Oracle warnings kept while the UI is behind; later ones are
/// dropped (the poller logs them anyway).
const OAST_WARNING_BACKLOG: usize = 8;

/// What [`forward_oast`] counted, returned when it exits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OastForwardStats {
    /// Interaction events read from the poller.
    pub interactions: u64,
    /// Interactions not announced one by one (the UI channel was full);
    /// covered by [`EngineNotice::OastResync`].
    pub missed: u64,
    /// [`EngineNotice::OastResync`] notices sent.
    pub resyncs: u64,
}

/// Forwards the Oracle poller's events to the UI (K4), keeping
/// `health` (what [`EngineHandle::oast_status`](super::EngineHandle::oast_status)
/// reads) current. `poller` is the engine's poller handle slot: an
/// unreachable status says whether a client is registered (QA-110).
///
/// It never waits for the UI while events come in, so a flood of hits (a
/// hostile server returning thousands per poll) cannot grow the poller's
/// unbounded channel or crowd the UI channel: interactions are *offered*;
/// one that finds no room (or arrives while older notices still wait) is
/// counted, and as soon as there is room one [`EngineNotice::OastResync`]
/// carries the count. Every interaction is stored before it is reported,
/// so tools re-query and lose nothing. Status changes are coalesced (the
/// latest wins) and, like the few warnings, sent as soon as there is room.
pub(super) async fn forward_oast(
    mut events: mpsc::UnboundedReceiver<EngineEvent>,
    ui: NoticeTx,
    health: std::sync::Arc<std::sync::Mutex<OastHealth>>,
    poller: std::sync::Arc<std::sync::RwLock<Option<hexe_core::oast::PollerHandle>>>,
) -> OastForwardStats {
    use std::collections::VecDeque;
    // A second sender for waiting on room (the select arm borrows it).
    let room = ui.clone();
    let mut stats = OastForwardStats::default();
    // Undelivered, in the order they go out: warnings, status, resync.
    let mut warnings: VecDeque<String> = VecDeque::new();
    let mut status: Option<OastHealth> = None;
    let mut missed: u64 = 0;
    let mut polled: Option<hexe_core::oast::PollReport> = None;
    loop {
        let waiting = !warnings.is_empty() || status.is_some() || missed > 0 || polled.is_some();
        tokio::select! {
            biased;
            permit = room.reserve(), if waiting => {
                // The UI is gone; nothing more to tell it.
                let Some(permit) = permit else { break };
                let notice = if let Some(text) = warnings.pop_front() {
                    EngineNotice::Warning(text)
                } else if let Some(h) = status.take() {
                    EngineNotice::OastStatus(h)
                } else if missed > 0 {
                    stats.resyncs += 1;
                    EngineNotice::OastResync {
                        missed: std::mem::take(&mut missed),
                    }
                } else if let Some(r) = polled.take() {
                    EngineNotice::OastPolled(r)
                } else {
                    continue;
                };
                permit.send(notice);
                ui.note_delivered();
            }
            ev = events.recv() => match ev {
                None => break,
                Some(EngineEvent::OastInteraction(summary)) => {
                    stats.interactions += 1;
                    // Behind already: keep the order, count it.
                    if waiting || !ui.offer(EngineNotice::OastInteraction(summary)) {
                        missed = missed.saturating_add(1);
                        stats.missed += 1;
                    }
                }
                Some(EngineEvent::OastStatus(s)) => {
                    // Read when the status is handled: a client registered
                    // since then makes the core report its next status
                    // again, so this never sticks at "no client".
                    let client = poller
                        .read()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .as_ref()
                        .is_some_and(hexe_core::oast::PollerHandle::has_client);
                    let h = OastHealth::from_status(&s, client);
                    *health
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = h.clone();
                    status = Some(h);
                }
                Some(EngineEvent::Notice(text)) => {
                    if warnings.len() < OAST_WARNING_BACKLOG {
                        warnings.push_back(truncate(&text));
                    } else {
                        tracing::debug!(target: "hexe::oast", "oracle warning dropped (UI behind)");
                    }
                }
                Some(EngineEvent::OastPolled(r)) => {
                    // The heartbeat waits behind everything else; a newer
                    // one replaces it, keeping "the user asked" (E5) and
                    // the hits of the ones it replaces (QA K5: a requested
                    // poll that found hits must not read "no new").
                    if waiting || !ui.offer(EngineNotice::OastPolled(r.clone())) {
                        let (requested, new) = match polled.take() {
                            Some(p) => (p.requested || r.requested, p.new.saturating_add(r.new)),
                            None => (r.requested, r.new),
                        };
                        polled = Some(hexe_core::oast::PollReport {
                            requested,
                            new,
                            ..r
                        });
                    }
                }
                Some(_) => {}
            },
        }
    }
    stats
}

/// Most bytes of one response (head included) a Recast result carries to
/// the UI. The client accepts up to 64 MiB per hop and a tab keeps every
/// send in memory, so a few large downloads would otherwise pin gigabytes
/// in the UI. The history store already holds every hop in full (the
/// engine records before it reports, `history_ids` point there).
pub const UI_RESPONSE_CAP: usize = 8 * 1024 * 1024;

/// Cuts every response in a `Completed`/`Failed` event to
/// [`UI_RESPONSE_CAP`] bytes, flagging it `response_truncated`. The kept
/// part is copied so the large buffer is freed with the event.
pub(super) fn cap_for_ui(event: &mut RecastEvent) {
    fn cap(msg: &mut HttpMessage, truncated: &mut bool) {
        if msg.len() > UI_RESPONSE_CAP {
            let kept = msg.as_bytes().get(..UI_RESPONSE_CAP).unwrap_or_default();
            *msg = HttpMessage::response(kept.to_vec());
            *truncated = true;
        }
    }
    if let RecastEvent::Completed { item, .. } | RecastEvent::Failed { item, .. } = event {
        let item = &mut **item;
        if let Some(r) = item.response.as_mut() {
            cap(r, &mut item.response_truncated);
        }
        for hop in &mut item.redirects {
            cap(&mut hop.response, &mut hop.response_truncated);
        }
    }
}
