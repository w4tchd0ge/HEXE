//! AP6 §15, §17: the built-in driver's two **background roles**, the
//! live-traffic **observer** and the Recast tab **namer**.
//!
//! Both are turns nobody asked for, so both are held down in code:
//!
//! - **Tier 1, always.** Their facade is built with
//!   [`EngineApprenticeTools::background`]: no send path exists in it
//!   whatever the server's tier, no `task_start`; the core offer gives the
//!   observer `query_history`/`get_entity`/`list_insertion_points` and
//!   memory read/write, the namer **no tool at all**
//!   (`tools::background_offers_no_target_tool`).
//! - **Lowest priority.** A background turn starts only when the one model
//!   slot is free *and* no thread is answering or waiting; its rounds never
//!   queue for the slot (a busy slot cancels the turn, [`BackgroundGate`]);
//!   an operator or task answer that starts cancels it
//!   ([`DriverSlot::preempt_background`]). The cursor moves only on a turn
//!   that finished, so a cancelled one loses nothing.
//! - **Bounded input.** The observer reads at most
//!   [`observer::SCAN_ROWS`] new rows and shows the model at most
//!   [`observer::MAX_ROWS`] of them in at most
//!   [`observer::MAX_DIGEST_BYTES`] (metadata only); the namer reads one
//!   tab's [`TabDigest`]. Nothing new ⇒ no model call.
//! - **Remote.** The observer runs against a remote endpoint only with
//!   `observe_remote = true` **and** this session's observation consent (a
//!   separate one: digests and memory are uploaded); the namer never does.
//! - **Stops** with halt, server stop, the project closing (engine
//!   shutdown) and the operator's pause; never in the example project.
//! - **Visible.** Every turn writes an activity line (`observer · …`,
//!   `namer · …`); its tool calls are attributed; the snapshot carries
//!   [`ObserverView`] and [`NamerView`].

use std::collections::{HashMap, VecDeque};
use std::sync::PoisonError;
use std::time::{Duration, Instant, SystemTime};

use hexe_core::actions::replay::CancellationToken;
use hexe_core::apprentice::driver::run::{self as drive, DriverEvent, Ending, Stop};
use hexe_core::apprentice::driver::thread::{Record, ThreadId};
use hexe_core::apprentice::driver::{Ask, ModelGate};
use hexe_core::apprentice::handoff::Asked;
use hexe_core::apprentice::namer::{self, TabDigest};
use hexe_core::apprentice::observer::{self, ObservedRow, RemoteBlock, TrafficDigest};
use hexe_core::apprentice::{MemoryMode, Role, Tier};
use hexe_core::history::{HistoryBase, HistoryId, HistoryQuery, SortColumn, SortDir};
use hexe_core::scope::UrlParts;

use super::threads::{GatePermit, ThreadGate};
use super::{
    endpoint, notify_changed, policy, prepare, record, ApprenticeApi, DriverConfig, DriverSlot,
    Early, Inner, Job, KeyView,
};

/// How often the observer's timer looks for new traffic (cheap: one count
/// query; a model call only when a turn is due).
pub const OBSERVE_TICK: Duration = Duration::from_secs(15);
/// The namer renames one tab at most this often.
pub const NAMER_PER_TAB: Duration = Duration::from_secs(60);
/// The namer's renames per hour, over all tabs.
pub const NAMER_PER_HOUR: usize = 20;
/// Names waiting for the Recast tool to apply them.
pub const MAX_NAMES_QUEUED: usize = 16;
/// Prose the namer's answer may stream.
const NAMER_PROSE: usize = 1024;
/// Rounds the namer may take (it has no tool: one is enough).
const NAMER_ROUNDS: u32 = 1;

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// A background turn in flight.
pub(super) struct BgRun {
    /// Tells this turn from a later one (a pause, then a resume).
    id: u64,
    cancel: CancellationToken,
}

impl BgRun {
    fn new(cancel: CancellationToken) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            cancel,
        }
    }
}

/// The observer's state inside the driver slot.
#[derive(Default)]
pub(super) struct ObserverState {
    /// The operator paused it this session (`apprentice.observe_toggle`).
    pub(super) paused: bool,
    /// This session's consent to observe through a remote endpoint.
    pub(super) consent: bool,
    /// The turn in flight.
    running: Option<BgRun>,
    /// The timer's token while the server runs.
    timer: Option<CancellationToken>,
    /// When the timer started (the first turn's reference).
    started: Option<Instant>,
    /// When the last turn finished.
    last_turn: Option<Instant>,
    /// When the last turn finished (wall clock, for the view).
    last_at: Option<SystemTime>,
    /// Failed turns in a row (backoff).
    failures: u32,
    /// No turn before this (backoff).
    retry_after: Option<Instant>,
    /// The highest row id the last finished turn read (persisted in the
    /// main thread's header).
    pub(super) cursor: Option<i64>,
    /// Finished turns this session.
    turns: u64,
    /// Turns skipped because the model was busy.
    skipped: u64,
    /// New rows read by finished turns this session.
    rows_seen: u64,
    /// The last turn's outcome line (escaped).
    last: Option<String>,
    /// When the last `skipped` activity line was written (one a minute).
    skip_line: Option<Instant>,
}

/// The namer's state inside the driver slot.
#[derive(Default)]
pub(super) struct NamerState {
    running: Option<BgRun>,
    /// When each tab was last named.
    per_tab: HashMap<u64, Instant>,
    /// Renames in the last hour.
    recent: VecDeque<Instant>,
    /// Names for the Recast tool to apply.
    done: VecDeque<TabName>,
    /// Names proposed this session.
    named: u64,
}

/// A title the namer chose for a tab, for the Recast tool to apply (it
/// re-checks that the operator has not named the tab since).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabName {
    /// The tab (`TabId.0`).
    pub tab: u64,
    /// The request fingerprint it was named for.
    pub fingerprint: u64,
    /// The sanitised title.
    pub title: String,
}

/// Why the observer does not run (QA-2171: the lens and the status line
/// say it in a few words, with the way to change it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObserverOff {
    /// The example project (never observed).
    Example,
    /// The Apprentice server is not running.
    ApprenticeOff,
    /// No project is open.
    NoProject,
    /// `observe = false`.
    ObserveOff,
    /// `memory = "off"`: the observer has nowhere to write.
    MemoryOff,
    /// The endpoint cannot be used for a background turn (the reason).
    Endpoint(&'static str),
    /// A remote endpoint with `observe_remote = false`.
    RemoteNotAllowed,
}

impl ObserverOff {
    /// The full reason (toasts, the activity log, tests).
    pub fn why(self) -> &'static str {
        match self {
            Self::Example => "not in the example project",
            Self::ApprenticeOff => "the Apprentice is off",
            Self::NoProject => "no project is open",
            Self::ObserveOff => "observe is off in Settings",
            Self::MemoryOff => "project memory is off",
            Self::Endpoint(why) => why,
            Self::RemoteNotAllowed => "the model endpoint is remote · observe_remote is off",
        }
    }

    /// The badge's few words after `observer off · ` (`memory off`), `None`
    /// where the lens already says it (the Apprentice off, no project).
    pub fn short(self) -> Option<&'static str> {
        match self {
            Self::Example => Some("example project"),
            Self::ApprenticeOff | Self::NoProject => None,
            Self::ObserveOff => Some("observe off"),
            Self::MemoryOff => Some("memory off"),
            Self::Endpoint(_) => Some("no usable model"),
            Self::RemoteNotAllowed => Some("remote not allowed"),
        }
    }

    /// A setting holds it back although `observe` is on: worth a word in
    /// every view and in the status chip (the user may not expect it).
    pub fn unexpected(self) -> bool {
        matches!(self, Self::MemoryOff | Self::RemoteNotAllowed)
    }

    /// It changes in Settings › Apprentice (the badge's click goes there).
    pub fn in_settings(self) -> bool {
        matches!(
            self,
            Self::ObserveOff | Self::MemoryOff | Self::Endpoint(_) | Self::RemoteNotAllowed
        )
    }
}

/// Where the observer is (the lens badge, the status chip, Settings).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObserverPhase {
    /// It does not run, and why (`observe is off`, `memory is off`, …).
    Off(ObserverOff),
    /// The operator paused it this session.
    Paused,
    /// A remote endpoint with `observe_remote = true`: it waits for this
    /// session's consent.
    NeedsConsent,
    /// Waiting for new traffic or the next interval.
    Idle,
    /// A turn is running.
    Observing,
}

impl Default for ObserverPhase {
    fn default() -> Self {
        Self::Off(ObserverOff::ApprenticeOff)
    }
}

/// The observer in the snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ObserverView {
    /// Where it is.
    pub phase: ObserverPhase,
    /// Finished turns this session.
    pub turns: u64,
    /// Turns skipped because the model was busy.
    pub skipped: u64,
    /// New rows its finished turns read this session.
    pub rows_seen: u64,
    /// When the last turn finished.
    pub last_at: Option<SystemTime>,
    /// The last turn's line (`184 new rows · 3 calls · MEMORY.md updated`).
    pub last: Option<String>,
    /// The endpoint is remote (`observe_remote` uploads digests).
    pub remote: bool,
}

impl ObserverView {
    /// The quiet marker's words (`observing`, `observer paused`,
    /// `observer off · memory off`, …), `None` when there is nothing to
    /// say (the Apprentice itself is off).
    pub fn marker(&self) -> Option<String> {
        match self.phase {
            ObserverPhase::Off(off) => off.short().map(|s| format!("observer off · {s}")),
            ObserverPhase::Paused => Some("observer paused".to_owned()),
            ObserverPhase::NeedsConsent => Some("observer · waiting for consent".to_owned()),
            ObserverPhase::Idle => Some("observer on".to_owned()),
            ObserverPhase::Observing => Some("observing".to_owned()),
        }
    }
}

/// The namer in the snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NamerView {
    /// `name_recast_tabs` is on and it could run.
    pub enabled: bool,
    /// A turn is running.
    pub naming: bool,
    /// Names proposed this session.
    pub named: u64,
}

/// What one observer tick did (tests and the activity log).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObserveOutcome {
    /// It does not run (the reason).
    Off(&'static str),
    /// Paused by the operator.
    Paused,
    /// Waits for the remote consent.
    NeedsConsent,
    /// No row arrived since the cursor: no model call.
    NothingNew,
    /// New rows, but no turn is due yet.
    NotDue,
    /// Backing off after failures.
    BackingOff,
    /// The model was busy (or a turn already ran): skipped, never queued.
    Busy,
    /// A turn ran and finished; the cursor moved.
    Done {
        /// New rows it covered.
        rows: u64,
        /// Tool calls it made.
        calls: usize,
    },
    /// A turn ran and was cancelled (halt, pause, an operator prompt).
    Cancelled,
    /// A turn ran and failed (the backoff grows).
    Failed(String),
}

/// What [`ApprenticeApi::name_tab`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameOutcome {
    /// The namer does not run (the reason).
    Off(&'static str),
    /// Nothing to name.
    Empty,
    /// The model was busy: skipped, never queued.
    Busy,
    /// The rate limit holds.
    Limited,
    /// A naming turn started.
    Started,
}

// ---------------------------------------------------------------------------
// The gate a background turn uses
// ---------------------------------------------------------------------------

/// The model slot for a background turn: it takes the slot only when it is
/// free and nobody waits for it, and never waits itself (`acquire` never
/// returns; the run's `Queued` event cancels the turn instead).
struct BackgroundGate(ThreadGate);

impl ModelGate for BackgroundGate {
    type Permit = GatePermit;

    fn try_acquire(&self) -> Option<GatePermit> {
        self.0.try_acquire()
    }

    async fn acquire(&self) -> GatePermit {
        std::future::pending().await
    }
}

// ---------------------------------------------------------------------------
// The slot side
// ---------------------------------------------------------------------------

impl DriverSlot {
    /// Cancels every background turn and the observer's timer (halt,
    /// server stop, shutdown).
    pub(super) fn stop_background(&self) {
        let mut g = self.lock();
        if let Some(t) = g.observer.timer.take() {
            t.cancel();
        }
        if let Some(r) = g.observer.running.take() {
            r.cancel.cancel();
        }
        if let Some(r) = g.namer.running.take() {
            r.cancel.cancel();
        }
    }

    /// An operator or task answer is starting: background turns give way.
    pub(super) fn preempt_background(&self) {
        let g = self.lock();
        for r in [&g.observer.running, &g.namer.running]
            .into_iter()
            .flatten()
        {
            r.cancel.cancel();
        }
    }

    /// Whether the model is free for a background turn: the slot is free,
    /// no thread answers or waits, no other background turn runs.
    fn background_free(&self, g: &Inner) -> bool {
        !self.gate.busy()
            && !g.any_running()
            && g.observer.running.is_none()
            && g.namer.running.is_none()
    }
}

/// Why a background turn may not talk to the endpoint now (the shared
/// part: configured, policy, key).
fn endpoint_block(
    cfg: &DriverConfig,
    g: &Inner,
    own: &[endpoint::OwnListener],
) -> Option<&'static str> {
    let (Some(ep), Some(_)) = (&cfg.endpoint, &cfg.model) else {
        return Some("no model endpoint is configured");
    };
    if endpoint::check(ep, &policy(cfg, own)).is_err() {
        return Some("the model endpoint is refused");
    }
    if cfg.use_api_key {
        if ep.is_remote_plaintext() {
            return Some("the API key is never sent over plain http");
        }
        if matches!(g.key, Some(KeyView::Missing(_))) {
            return Some("the API key is unavailable");
        }
    }
    None
}

// ---------------------------------------------------------------------------
// The engine API
// ---------------------------------------------------------------------------

impl ApprenticeApi<'_> {
    /// Why the observer does not run, or what it waits for.
    fn observer_phase(&self) -> ObserverPhase {
        if self.handle.inner.example.is_some() {
            return ObserverPhase::Off(ObserverOff::Example);
        }
        if !self.is_running() {
            return ObserverPhase::Off(ObserverOff::ApprenticeOff);
        }
        if self.handle.inner.history.is_none() {
            return ObserverPhase::Off(ObserverOff::NoProject);
        }
        let own = self.own_listeners();
        let g = self.driver().lock();
        let cfg = g.config.clone();
        if !cfg.observe {
            return ObserverPhase::Off(ObserverOff::ObserveOff);
        }
        if !cfg.memory.enabled() {
            return ObserverPhase::Off(ObserverOff::MemoryOff);
        }
        if let Some(why) = endpoint_block(&cfg, &g, &own) {
            return ObserverPhase::Off(ObserverOff::Endpoint(why));
        }
        match observer::remote_rule(cfg.remote(), cfg.observe_remote, g.observer.consent) {
            Err(RemoteBlock::NotAllowed) => {
                return ObserverPhase::Off(ObserverOff::RemoteNotAllowed)
            }
            Err(RemoteBlock::NeedsConsent) if !g.observer.paused => {
                return ObserverPhase::NeedsConsent
            }
            _ => {}
        }
        if g.observer.paused {
            return ObserverPhase::Paused;
        }
        if g.observer.running.is_some() {
            return ObserverPhase::Observing;
        }
        ObserverPhase::Idle
    }

    /// The observer in the snapshot.
    pub fn observer_view(&self) -> ObserverView {
        let phase = self.observer_phase();
        let g = self.driver().lock();
        let o = &g.observer;
        ObserverView {
            phase,
            turns: o.turns,
            skipped: o.skipped,
            rows_seen: o.rows_seen,
            last_at: o.last_at,
            last: o.last.clone(),
            remote: g.config.remote(),
        }
    }

    /// The namer in the snapshot.
    pub fn namer_view(&self) -> NamerView {
        let enabled = self.namer_block().is_none();
        let g = self.driver().lock();
        NamerView {
            enabled,
            naming: g.namer.running.is_some(),
            named: g.namer.named,
        }
    }

    /// Pauses (`true`) or resumes the observer for this session; a pause
    /// cancels a running turn (its cursor does not move).
    pub fn set_observer_paused(&self, paused: bool) {
        {
            let mut g = self.driver().lock();
            g.observer.paused = paused;
            if paused {
                if let Some(r) = g.observer.running.take() {
                    r.cancel.cancel();
                }
            } else {
                // A resume is a fresh start: no stale backoff.
                g.observer.failures = 0;
                g.observer.retry_after = None;
            }
        }
        record(
            &self.slot().state,
            "observer",
            if paused {
                "paused by you"
            } else {
                "resumed by you"
            },
            false,
        );
        notify_changed(&self.handle.inner.ui);
    }

    /// This session's answer to the observation consent (remote endpoint,
    /// `observe_remote = true`): traffic digests and memory are uploaded.
    pub fn consent_observe(&self, yes: bool) {
        self.driver().lock().observer.consent = yes;
        if yes {
            tracing::warn!("apprentice: the observer may upload traffic digests this session");
        }
        record(
            &self.slot().state,
            "observer",
            if yes {
                "remote observing allowed by you · this session"
            } else {
                "remote observing declined by you"
            },
            false,
        );
        notify_changed(&self.handle.inner.ui);
    }

    /// Starts the observer's timer (the server started). Idempotent.
    pub(in crate::engine) fn observer_start(&self) {
        let token = CancellationToken::new();
        {
            let mut g = self.driver().lock();
            if let Some(old) = g.observer.timer.replace(token.clone()) {
                old.cancel();
            }
            g.observer.started = Some(Instant::now());
        }
        let handle = self.handle.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    () = token.cancelled() => break,
                    () = tokio::time::sleep(OBSERVE_TICK) => {}
                }
                let out = handle.apprentice().observe_once(false).await;
                tracing::debug!(?out, "apprentice observer tick");
            }
        });
    }

    /// One observer tick: decides whether a turn is due and, if so, runs it
    /// to its end. `force` skips the timing rules (never "nothing new", the
    /// busy rule or the gates). The timer calls it every [`OBSERVE_TICK`].
    pub async fn observe_once(&self, force: bool) -> ObserveOutcome {
        match self.observer_phase() {
            ObserverPhase::Off(off) => return ObserveOutcome::Off(off.why()),
            ObserverPhase::Paused => return ObserveOutcome::Paused,
            ObserverPhase::NeedsConsent => return ObserveOutcome::NeedsConsent,
            ObserverPhase::Observing => return ObserveOutcome::Busy,
            ObserverPhase::Idle => {}
        }
        let Some(history) = self.handle.inner.history.clone() else {
            return ObserveOutcome::Off("no project is open");
        };
        let (cursor, since_last, interval) = {
            let g = self.driver().lock();
            let o = &g.observer;
            if !force && o.retry_after.is_some_and(|t| Instant::now() < t) {
                return ObserveOutcome::BackingOff;
            }
            let from = o.last_turn.or(o.started).unwrap_or_else(Instant::now);
            let interval = Duration::from_secs(
                g.config
                    .observe_interval_secs
                    .clamp(observer::MIN_INTERVAL_SECS, observer::MAX_INTERVAL_SECS),
            );
            (o.cursor, from.elapsed(), interval)
        };
        // Cheap first: the highest id ever assigned (no scan).
        let last = match history.tally().await {
            Ok((_, last)) => last,
            Err(e) => return ObserveOutcome::Failed(format!("history: {e}")),
        };
        // QA-2158: a cursor past the newest row (a hostile or stale
        // `observer_cursor` in threads/main.jsonl) would hide every new row
        // for good: clamp it to the newest id.
        let cursor = match (cursor, last) {
            (Some(c), Some(l)) if c > l.0 => {
                self.driver().lock().observer.cursor = Some(l.0);
                Some(l.0)
            }
            (Some(_), None) => {
                self.driver().lock().observer.cursor = None;
                None
            }
            (c, _) => c,
        };
        if last.is_none_or(|l| cursor.is_some_and(|c| l.0 <= c)) {
            return ObserveOutcome::NothingNew;
        }
        let base = HistoryBase {
            sources: Vec::new(),
            hidden_ids: cursor
                .map(|c| vec![HistoryId(i64::MIN)..=HistoryId(c)])
                .unwrap_or_default(),
        };
        let count = HistoryQuery {
            base: base.clone(),
            ..HistoryQuery::default()
        };
        let new_rows = match history.count(count).await {
            Ok(n) => n,
            Err(e) => return ObserveOutcome::Failed(format!("history: {e}")),
        };
        if new_rows == 0 {
            return ObserveOutcome::NothingNew;
        }
        if !observer::due(since_last, new_rows, interval, force) {
            return ObserveOutcome::NotDue;
        }
        let rows = match history
            .query(HistoryQuery {
                base,
                sort: (SortColumn::Id, SortDir::Desc),
                limit: observer::SCAN_ROWS,
                ..HistoryQuery::default()
            })
            .await
        {
            Ok(r) => r,
            Err(e) => return ObserveOutcome::Failed(format!("history: {e}")),
        };
        let newest = rows.iter().map(|r| r.id.0).max();
        let scope = self.handle.inner.scope.get();
        let shown: Vec<ObservedRow> = rows
            .iter()
            .filter(|r| {
                scope.in_scope_or_everything(&UrlParts::new(r.scheme, &r.host, r.port, &r.url))
            })
            .map(ObservedRow::from_summary)
            .collect();
        let digest = TrafficDigest::build(shown, new_rows, newest);
        let cancel = CancellationToken::new();
        let run_id;
        {
            let mut g = self.driver().lock();
            if !self.driver().background_free(&g) {
                g.observer.skipped = g.observer.skipped.saturating_add(1);
                let quiet = g
                    .observer
                    .skip_line
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(60));
                if !quiet {
                    g.observer.skip_line = Some(Instant::now());
                }
                drop(g);
                if !quiet {
                    record(
                        &self.slot().state,
                        "observer",
                        "skipped · the model is busy",
                        false,
                    );
                }
                notify_changed(&self.handle.inner.ui);
                return ObserveOutcome::Busy;
            }
            let run = BgRun::new(cancel.clone());
            run_id = run.id;
            g.observer.running = Some(run);
        }
        notify_changed(&self.handle.inner.ui);
        let memory = self.driver().lock().config.memory;
        let outcome = self
            .run_background(Role::Observer, memory, digest.render(), cancel.clone())
            .await;
        self.observer_finish(&digest, outcome, &cancel, run_id)
    }

    /// Ends an observer turn: the cursor (only when it finished), the
    /// counters, the backoff, the activity line.
    fn observer_finish(
        &self,
        digest: &TrafficDigest,
        outcome: Result<drive::Outcome, String>,
        cancel: &CancellationToken,
        run_id: u64,
    ) -> ObserveOutcome {
        let mut g = self.driver().lock();
        if g.observer.running.as_ref().is_some_and(|r| r.id == run_id) {
            g.observer.running = None;
        }
        let interval = Duration::from_secs(
            g.config
                .observe_interval_secs
                .clamp(observer::MIN_INTERVAL_SECS, observer::MAX_INTERVAL_SECS),
        );
        let (result, line, error) = match outcome {
            Ok(o) if o.ending == Ending::Done => {
                let calls = o.tool_lines.len();
                let wrote = o
                    .tool_lines
                    .iter()
                    .any(|l| l.ok && l.name == "memory_write");
                let o = &mut g.observer;
                o.cursor = digest.newest.or(o.cursor);
                o.turns = o.turns.saturating_add(1);
                o.rows_seen = o.rows_seen.saturating_add(digest.new_rows);
                o.failures = 0;
                o.retry_after = None;
                o.last_turn = Some(Instant::now());
                o.last_at = Some(SystemTime::now());
                let line = format!(
                    "{} new rows · {calls} call{} · {}",
                    digest.new_rows,
                    if calls == 1 { "" } else { "s" },
                    if wrote {
                        "MEMORY.md updated"
                    } else {
                        "no memory change"
                    }
                );
                (
                    ObserveOutcome::Done {
                        rows: digest.new_rows,
                        calls,
                    },
                    line,
                    false,
                )
            }
            Ok(o) if matches!(o.ending, Ending::Stopped(Stop::ByUser)) || cancel.is_cancelled() => {
                (
                    ObserveOutcome::Cancelled,
                    "stopped · the cursor did not move".to_owned(),
                    false,
                )
            }
            Ok(o) => {
                let why = match &o.ending {
                    Ending::Stopped(s) => s.message(),
                    Ending::Done => String::new(),
                };
                observer_failed(&mut g.observer, interval);
                (
                    ObserveOutcome::Failed(why.clone()),
                    format!("failed · {why}"),
                    true,
                )
            }
            Err(why) if cancel.is_cancelled() => {
                let _ = why;
                (
                    ObserveOutcome::Cancelled,
                    "stopped · the cursor did not move".to_owned(),
                    false,
                )
            }
            Err(why) => {
                observer_failed(&mut g.observer, interval);
                (
                    ObserveOutcome::Failed(why.clone()),
                    format!("failed · {why}"),
                    true,
                )
            }
        };
        let line = super::escape(&line);
        g.observer.last = Some(line.clone());
        // The cursor survives a restart (the main thread's header, §15.2).
        if matches!(result, ObserveOutcome::Done { .. }) {
            let cursor = g.observer.cursor;
            let main = g.main();
            main.header.observer_cursor = cursor;
            let header = main.header.clone();
            g.persist(&ThreadId::main(), vec![Record::Header(header)]);
        }
        drop(g);
        record(&self.slot().state, "observer", line, error);
        notify_changed(&self.handle.inner.ui);
        result
    }

    /// Why the namer does not run now, if it does not.
    fn namer_block(&self) -> Option<&'static str> {
        if self.handle.inner.example.is_some() {
            return Some("not in the example project");
        }
        if !self.is_running() {
            return Some("the Apprentice is off");
        }
        let own = self.own_listeners();
        let g = self.driver().lock();
        let cfg = g.config.clone();
        if !cfg.name_recast_tabs {
            return Some("name_recast_tabs is off");
        }
        if let Some(why) = endpoint_block(&cfg, &g, &own) {
            return Some(why);
        }
        // §17.4: never through a remote endpoint (it would upload what
        // every tab does, in the background).
        if cfg.remote() {
            return Some("the model endpoint is remote");
        }
        None
    }

    /// Whether the namer may run (`name_recast_tabs` on, the Apprentice
    /// running, a loopback model): the Recast tool asks before it builds a
    /// digest.
    pub fn namer_enabled(&self) -> bool {
        self.namer_block().is_none()
    }

    /// Asks the namer for a title for tab `tab` from `digest` (bounded:
    /// method, host, path, parameter names). Returns at once; the title
    /// arrives through [`Self::take_tab_names`] after an
    /// `ApprenticeNotice::Changed`. Skipped (never queued) when the model is
    /// busy; rate-limited per tab and per hour.
    pub fn name_tab(&self, tab: u64, digest: TabDigest) -> NameOutcome {
        if let Some(why) = self.namer_block() {
            return NameOutcome::Off(why);
        }
        if digest.is_empty() {
            return NameOutcome::Empty;
        }
        let cancel = CancellationToken::new();
        let run_id;
        {
            let mut g = self.driver().lock();
            let now = Instant::now();
            while g
                .namer
                .recent
                .front()
                .is_some_and(|t| now.duration_since(*t) > Duration::from_secs(3600))
            {
                g.namer.recent.pop_front();
            }
            if g.namer.recent.len() >= NAMER_PER_HOUR
                || g.namer
                    .per_tab
                    .get(&tab)
                    .is_some_and(|t| now.duration_since(*t) < NAMER_PER_TAB)
            {
                return NameOutcome::Limited;
            }
            if !self.driver().background_free(&g) {
                return NameOutcome::Busy;
            }
            let run = BgRun::new(cancel.clone());
            run_id = run.id;
            g.namer.running = Some(run);
            g.namer.recent.push_back(now);
            g.namer.per_tab.insert(tab, now);
            if g.namer.per_tab.len() > 256 {
                g.namer
                    .per_tab
                    .retain(|_, t| now.duration_since(*t) < NAMER_PER_TAB);
            }
        }
        let handle = self.handle.clone();
        let fingerprint = digest.fingerprint();
        tokio::spawn(async move {
            let api = handle.apprentice();
            let out = api
                .run_background(
                    Role::Namer,
                    MemoryMode::Off,
                    digest.render(),
                    cancel.clone(),
                )
                .await;
            api.namer_finish(tab, fingerprint, out, &cancel, run_id);
        });
        notify_changed(&self.handle.inner.ui);
        NameOutcome::Started
    }

    fn namer_finish(
        &self,
        tab: u64,
        fingerprint: u64,
        outcome: Result<drive::Outcome, String>,
        cancel: &CancellationToken,
        run_id: u64,
    ) {
        // A rambling answer cut at the prose cap still starts with its
        // title; only the first line is ever read.
        let title = match &outcome {
            Ok(o)
                if !cancel.is_cancelled()
                    && matches!(o.ending, Ending::Done | Ending::Stopped(Stop::ProseCap)) =>
            {
                namer::sanitize_title(&o.prose)
            }
            _ => None,
        };
        let line = {
            let mut g = self.driver().lock();
            if g.namer.running.as_ref().is_some_and(|r| r.id == run_id) {
                g.namer.running = None;
            }
            match &title {
                Some(t) => {
                    g.namer.named = g.namer.named.saturating_add(1);
                    if g.namer.done.len() >= MAX_NAMES_QUEUED {
                        g.namer.done.pop_front();
                    }
                    g.namer.done.push_back(TabName {
                        tab,
                        fingerprint,
                        title: t.clone(),
                    });
                    format!("recast:{tab} → \"{t}\"")
                }
                None if cancel.is_cancelled() => format!("recast:{tab} · stopped"),
                None => match &outcome {
                    Ok(o) => match &o.ending {
                        Ending::Stopped(s) => format!("recast:{tab} · failed · {}", s.message()),
                        Ending::Done => format!("recast:{tab} · no usable title"),
                    },
                    Err(e) => format!("recast:{tab} · failed · {e}"),
                },
            }
        };
        record(
            &self.slot().state,
            "namer",
            super::escape(&line),
            title.is_none() && !cancel.is_cancelled(),
        );
        notify_changed(&self.handle.inner.ui);
    }

    /// The names the namer chose since the last call (the Recast tool
    /// applies them, re-checking that the operator has not named the tab).
    pub fn take_tab_names(&self) -> Vec<TabName> {
        self.driver().lock().namer.done.drain(..).collect()
    }

    /// The Recast tool applied (or refused) a name: the activity line.
    pub fn tab_name_applied(&self, tab: u64, refused: Option<String>) {
        if let Some(why) = refused {
            record(
                &self.slot().state,
                "namer",
                super::escape(&format!("recast:{tab} · not applied · {why}")),
                false,
            );
            notify_changed(&self.handle.inner.ui);
        }
    }

    /// Runs one background turn of `role` with `prompt` as its user
    /// message (the digest, data): the role's facade (Tier 1, no send path),
    /// the driver's transport, the [`BackgroundGate`], no earlier
    /// exchanges.
    pub(in crate::engine) async fn run_background(
        &self,
        role: Role,
        memory: MemoryMode,
        prompt: String,
        cancel: CancellationToken,
    ) -> Result<drive::Outcome, String> {
        let Some(tools) = self.build_tools() else {
            return Err("no project is open".into());
        };
        let tools = tools.background(role, memory).with_asked(Asked {
            prompt: Some(format!("{} · background turn", role.word())),
            about: None,
            exchange: None,
            thread: None,
            step: None,
        });
        let (config, consent) = {
            let g = self.driver().lock();
            (g.config.clone(), g.observer.consent)
        };
        // QA-2153: the gates ran before the history reads (observer) or
        // before the spawn (namer); the config may have changed since (an
        // endpoint edited from loopback to remote, a hot reload). Check
        // again on the very snapshot `prepare` and the transport use, so
        // nothing reaches an endpoint the rules refuse.
        if let Some(why) = background_refused(role, &config, consent) {
            return Err(why.into());
        }
        let job = Job {
            exchange: 0,
            thread: ThreadId::main(),
            tier: Tier::ReadOnly,
            config,
            tools,
            ask: Ask {
                prompt,
                about: Vec::new(),
                selection: None,
            },
            earlier: Vec::new(),
            cancel: cancel.clone(),
            own: self.own_listeners(),
            backend: self.handle.inner.options.keychain.backend(),
            env_key: self.driver().env_key(),
            resolver: self
                .driver()
                .resolver
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
            inner: self.driver().inner.clone(),
            gate: self.driver().gate.clone(),
            state: self.slot().state.clone(),
            ui: self.handle.inner.ui.clone(),
            handle: self.handle.clone(),
        };
        let (transport, mut rc) = match prepare(&job).await {
            Ok(p) => p,
            Err(Early::Stop(s)) => return Err(s.message()),
        };
        if role == Role::Namer {
            rc.memory = None;
            rc.max_rounds = NAMER_ROUNDS;
            rc.prose_bytes = NAMER_PROSE;
        }
        let gate = BackgroundGate(ThreadGate {
            gate: job.gate.clone(),
            thread: ThreadId::main(),
        });
        let state = job.state.clone();
        let ui = job.ui.clone();
        let word = role.word();
        let stop = cancel.clone();
        let outcome = drive::run_gated(
            &job.tools,
            &transport,
            &gate,
            &rc,
            &[],
            &job.ask,
            &cancel,
            |ev| match ev {
                // Never wait for the slot: give way and lose nothing.
                DriverEvent::Queued => stop.cancel(),
                DriverEvent::ToolFinished(line) => {
                    record(
                        &state,
                        &line.name,
                        format!("{word} · {}", if line.ok { "ok" } else { "refused" }),
                        !line.ok,
                    );
                    notify_changed(&ui);
                }
                _ => {}
            },
        )
        .await;
        Ok(outcome)
    }
}

/// Why a background turn of `role` may not run on `config` (with the
/// observation `consent` of this session), checked on the snapshot the turn
/// sends with (QA-2153).
pub(super) fn background_refused(
    role: Role,
    config: &DriverConfig,
    consent: bool,
) -> Option<&'static str> {
    match role {
        Role::Observer => {
            if !config.observe {
                return Some("observe is off in Settings");
            }
            if !config.memory.enabled() {
                return Some("project memory is off");
            }
            observer::remote_rule(config.remote(), config.observe_remote, consent)
                .err()
                .map(|_| "the model endpoint is remote · observing it is not allowed")
        }
        Role::Namer => {
            if !config.name_recast_tabs {
                return Some("name_recast_tabs is off");
            }
            config.remote().then_some("the model endpoint is remote")
        }
        Role::Main | Role::Task | Role::Mcp | Role::Planner | Role::Worker => {
            Some("not a background role")
        }
    }
}

fn observer_failed(o: &mut ObserverState, interval: Duration) {
    o.failures = o.failures.saturating_add(1);
    o.retry_after = Some(Instant::now() + observer::backoff(interval, o.failures));
    o.last_turn = Some(Instant::now());
}
