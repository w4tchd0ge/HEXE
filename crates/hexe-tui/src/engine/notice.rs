//! Lightweight engine → UI notices and the bounded channel that carries
//! them (follow-up B2a).
//!
//! The proxy reports full [`EngineEvent`](hexe_core::EngineEvent)s (with
//! bodies up to 64 MiB) on an unbounded channel that only the fan-out task
//! reads. The UI never sees those: it gets an [`EngineNotice`] per event it
//! cares about, without bodies, over a **bounded** channel. Notices derived
//! from traffic are *offered* ([`NoticeTx::offer`]): when the channel is
//! full they are dropped and counted, and the fan-out later sends one
//! [`EngineNotice::Resync`] with the authoritative counters, so the status
//! bar converges no matter how much was dropped. Lifecycle notices and
//! replies to tool requests are *delivered* ([`NoticeTx::deliver`]): the
//! sending task waits for room, which never involves the proxy.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::SystemTime;

use hexe_core::history::{HistoryRecord, HistorySummary, HistoryTally, WsRecord, WsSummary};
use hexe_core::intercept::{InterceptAction, InterceptId, InterceptSummary};
use hexe_core::net::Target;
use hexe_core::oast::{
    BackendStatus, InteractionSummary, PayloadHit, PayloadId, PollReport, StoredInteraction,
};
use hexe_core::proxy::ProxyErrorKind;
use hexe_core::recast::RecastEvent;
use hexe_core::ritual::{AttackEnd, AttackProgress, AttackResult};
use hexe_core::scope::Scope;
use hexe_core::sitemap::SiteMap;
use tokio::sync::mpsc;

/// What a `stat` found at a path (J5 path settings).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathKind {
    /// Nothing there.
    Missing,
    /// A regular file (or a link to one).
    File,
    /// A directory.
    Dir,
    /// Something else (a socket, a device).
    Other,
}

/// Default capacity of the engine → UI channel. Large enough for a burst of
/// a few hundred exchanges between two frames; past it notices are dropped
/// and a [`EngineNotice::Resync`] follows.
pub const UI_CHANNEL_CAPACITY: usize = 1024;

/// Longest text taken from an engine message into a notice (chars).
pub const MAX_NOTICE_CHARS: usize = 160;

/// Id of one asynchronous request a tool made through
/// [`EngineHandle`](super::EngineHandle); its reply notice carries it back.
pub type RequestId = u64;

/// Proxy listener state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListenerState {
    /// Being (re)started on the configured address.
    Starting(SocketAddr),
    /// Accepting connections on the bound address.
    Running(SocketAddr),
    /// Not listening; `reason` is short (`port in use`).
    Stopped {
        /// The address it tried.
        addr: SocketAddr,
        /// Why, in a few words.
        reason: String,
    },
}

/// Health of the Oracle (OAST) client, for the status bar (K4).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum OastHealth {
    /// No `[oracle]` backend configured: nothing is shown.
    #[default]
    Off,
    /// Configured; the client is being restored or registered.
    Starting,
    /// The last poll succeeded.
    Ok,
    /// Polls fail; the poller backs off and keeps trying.
    Unreachable {
        /// When the failure streak started.
        since: SystemTime,
        /// The latest error (cut to [`MAX_NOTICE_CHARS`]).
        error: String,
        /// Whether a client is registered (ids still mint, hits arrive
        /// once the server is back); without one nothing can be minted
        /// until the server answers (QA-110).
        client: bool,
    },
    /// Not polling.
    Stopped {
        /// Why, in a few words (`saved client mismatch`).
        reason: String,
        /// Whether "Start a new Oracle client" fixes it.
        new_client: bool,
    },
}

impl OastHealth {
    /// The health a poller status maps to; `client` says whether the
    /// poller has a registered client.
    pub fn from_status(status: &BackendStatus, client: bool) -> Self {
        match status {
            BackendStatus::Ok => Self::Ok,
            BackendStatus::Unreachable { since, error } => Self::Unreachable {
                since: *since,
                error: truncate(error),
                client,
            },
            BackendStatus::Disabled => Self::Stopped {
                reason: "disabled".to_owned(),
                new_client: false,
            },
        }
    }

    /// Whether a backend is configured.
    pub fn is_configured(&self) -> bool {
        *self != Self::Off
    }
}

/// The counters the status bar shows, as the fan-out knows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Snapshot {
    /// Rows in the history database.
    pub history: u64,
    /// Items parked in the intercept queue.
    pub pending: usize,
    /// Whether intercept is on.
    pub intercept: bool,
    /// Notices dropped so far because the UI channel was full.
    pub dropped: u64,
}

/// What Oracle asks before it reaches a server
/// ([`EngineNotice::OastConsent`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OastAsk {
    /// The privacy notice for a server (as the user wrote it).
    Server {
        /// The configured server.
        server: String,
    },
    /// The privacy notice for a plugin's provider.
    Provider {
        /// The plugin.
        plugin: String,
        /// Every host it was granted: a yes covers these.
        hosts: Vec<String>,
        /// Those of `hosts` granted since the user agreed to the provider;
        /// empty for a first notice.
        new_hosts: Vec<String>,
    },
    /// The project folder holds a client HEXE has no record of making on
    /// this machine: a new one, or that one (QA-3105)?
    Identity,
}

/// A message from the engine to the UI. Never carries proxied bodies, except
/// [`EngineNotice::HistoryRecord`], [`EngineNotice::OastRecord`] and
/// [`EngineNotice::Recast`], which a tool asked for explicitly.
// Payloads are read by tools as they land (B3 queue view, B7 history
// table); the app itself only reads the counters.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum EngineNotice {
    /// The proxy listener changed state.
    Listener(ListenerState),
    /// The proxy could not listen on `addr` because other software holds
    /// the port (playtest C1); sent before the listener's `Stopped`.
    /// Never sent for the example project, which falls back by itself.
    ProxyPortInUse {
        /// The address that is taken.
        addr: SocketAddr,
        /// The next free port on that address, if one was found.
        free: Option<u16>,
    },
    /// The CA is loaded; its certificate is at `cert_path`.
    CaReady {
        /// The PEM certificate users import into their browser.
        cert_path: PathBuf,
    },
    /// Something degraded but hexe keeps running (toast level warn).
    Warning(String),
    /// The project database was damaged and set aside, never deleted
    /// (playtest B7, QA-2327); the app says so in a dialog naming the path.
    HistorySetAside {
        /// Where the damaged file is now.
        moved_to: PathBuf,
        /// A fresh database opened at the old path (else history is in
        /// memory for this session).
        fresh: bool,
    },
    /// Something failed (toast level error).
    Error(String),
    /// A free-form engine notice (from `EngineEvent::Notice`).
    Message(String),
    /// A row was added to the history.
    HistoryAdded {
        /// The row, without bodies.
        summary: Box<HistorySummary>,
        /// Rows in the history now.
        total: u64,
    },
    /// The open project's folder is gone (moved, renamed or deleted, CQ-1):
    /// the words for the toast. From here on nothing may claim the project
    /// is saved (the scope header, Save project as…).
    ProjectGone(String),
    /// A pending row got its end (CQ-5): the same id, now with its response
    /// or its failure. Lists replace the row in place.
    HistoryUpdated {
        /// The row as it is now, without bodies.
        summary: Box<HistorySummary>,
    },
    /// A row's mark or note was stored (here or by an agent): lists read
    /// their counts again, and themselves when their filter may name it.
    HistoryAnnotated,
    /// Rows got other tags (TAGS), here or by a rename: each with the tags
    /// it has now; empty when there are too many to name (read again).
    HistoryTagged(Vec<hexe_core::history::tags::RowTags>),
    /// The history changed in bulk (rows deleted, cleared, or the fan-out
    /// lost track); tools listing rows should re-query.
    HistoryChanged {
        /// Rows in the history now.
        total: u64,
    },
    /// The recorder could not store `count` rows.
    HistoryIngestFailed {
        /// Rows lost.
        count: usize,
    },
    /// An item was parked in the intercept queue.
    InterceptQueued {
        /// What the queue list shows.
        summary: Box<InterceptSummary>,
        /// Items queued now.
        pending: usize,
    },
    /// A parked item left the queue.
    InterceptResolved {
        /// Queue id.
        id: InterceptId,
        /// How it left.
        action: InterceptAction,
        /// Items queued now.
        pending: usize,
    },
    /// Intercept was switched on or off (also by "forward all").
    InterceptToggled {
        /// The new state.
        enabled: bool,
        /// Items queued now.
        pending: usize,
    },
    /// The proxy failed to serve something.
    ProxyError {
        /// Classification.
        kind: ProxyErrorKind,
        /// Cause, cut to [`MAX_NOTICE_CHARS`].
        message: String,
        /// The target `host:port`, when the proxy knew it (QA-2356: the
        /// host a client refused HEXE's certificate for).
        host: Option<String>,
    },
    /// Some notices were dropped; these are the authoritative counters.
    /// Tools that mirror history or the queue should re-query.
    Resync(Snapshot),
    /// Reply to [`EngineHandle::query_history`](super::EngineHandle::query_history).
    HistoryPage {
        /// The request this answers.
        request: RequestId,
        /// The rows, or the error text.
        result: Result<Vec<HistorySummary>, String>,
        /// The query's tally read in the same snapshot as the page (none
        /// on error): every row at or below its `last_id` is reflected in
        /// the page and the count, and the asked row's position is where
        /// it sits in that snapshot.
        tally: Option<HistoryTally>,
    },
    /// Reply to [`EngineHandle::count_history`](super::EngineHandle::count_history).
    HistoryCount {
        /// The request this answers.
        request: RequestId,
        /// Matching rows, the highest id counted and the asked row's
        /// position, or the error text.
        result: Result<HistoryTally, String>,
    },
    /// Reply to [`EngineHandle::history_facets`](super::EngineHandle::history_facets)
    /// (U3: the lens Traffic list's folded columns, size bars and minimap).
    HistoryFacets {
        /// The request this answers.
        request: RequestId,
        /// The facets of the query's whole filtered set (capped), or the
        /// error text.
        result: Result<std::sync::Arc<hexe_core::history::HistoryFacets>, String>,
    },
    /// Reply to [`EngineHandle::load_history`](super::EngineHandle::load_history).
    HistoryRecord {
        /// The request this answers.
        request: RequestId,
        /// The row with its bodies, `None` if it no longer exists, or the
        /// error text.
        result: Result<Option<Box<HistoryRecord>>, String>,
    },
    /// A WebSocket message was stored (B5).
    WsAdded(Box<WsSummary>),
    /// Reply to [`EngineHandle::query_ws`](super::EngineHandle::query_ws).
    WsPage {
        /// The request this answers.
        request: RequestId,
        /// The rows (newest first), or the error text.
        result: Result<Vec<WsSummary>, String>,
    },
    /// Reply to [`EngineHandle::load_ws`](super::EngineHandle::load_ws).
    WsRecord {
        /// The request this answers.
        request: RequestId,
        /// The message with its bytes, `None` if it no longer exists, or
        /// the error text.
        result: Result<Option<Box<WsRecord>>, String>,
    },
    /// The variable store changed or was (re)loaded (P0.2); read it with
    /// [`EngineHandle::vars`](super::EngineHandle::vars).
    VarsChanged,
    /// Replay-as (BK 1.1): the identities changed, the requests are ready,
    /// or one was answered.
    Replay(Box<super::replay::ReplayNotice>),
    /// The hooks were toggled or (re)loaded (P0.3); read them with
    /// [`EngineHandle::hooks`](super::EngineHandle::hooks).
    HooksChanged,
    /// The project's `hooks.toml` has proxy rules that are on but not
    /// allowed on this machine (MR review finding 1): they rewrite nothing
    /// until the user allows them. Sent once per rule content and session;
    /// the app asks ([`EngineHandle::proxy_rules_allow`](super::EngineHandle::proxy_rules_allow)).
    ProxyRulesWaiting(Vec<hexe_core::hooks::rules::WaitingRule>),
    /// The user's extension catalogue as inspected for the open project
    /// (BX-E, [`EngineHandle::browser_ext_inspect`](super::EngineHandle::browser_ext_inspect)).
    BrowserExtensions(std::sync::Arc<super::browser_ext::ExtReport>),
    /// A user extension could not be turned on or off (why, one line).
    BrowserExtensionsFailed(String),
    /// Post-receive hook flags (P0.3) that found no room on their way to
    /// the UI so far: a running total, never a per-flag notice (QA-2446).
    HookFlagsDropped(u64),
    /// The target scope changed ([`EngineHandle::set_scope`](super::EngineHandle::set_scope));
    /// read it with `engine.scope()`. Views filtered by scope re-query.
    ScopeChanged,
    /// Reply to [`EngineHandle::rebuild_sitemap`](super::EngineHandle::rebuild_sitemap)
    /// and [`EngineHandle::rescope_sitemap`](super::EngineHandle::rescope_sitemap).
    Sitemap {
        /// The request this answers.
        request: RequestId,
        /// The map (shared: the Target tool keeps it without a copy), or
        /// the error text.
        result: Result<Arc<SiteMap>, String>,
    },
    /// Reply to [`EngineHandle::surface_extras`](super::EngineHandle::surface_extras)
    /// (U8): the discovered endpoints and finding owners the Map's tree
    /// joins in, read in one bounded pass off the UI thread.
    Surface {
        /// The request this answers.
        request: RequestId,
        /// What was read (shared), or the error text.
        result: Result<Arc<hexe_core::surface::SurfaceExtras>, String>,
    },
    /// Reply to [`EngineHandle::surface_rows`](super::EngineHandle::surface_rows)
    /// (U8, QA-2201): the Map's rows built off the UI thread (shared; the
    /// tool keeps the picture without a copy), or why the build failed.
    SurfaceRows {
        /// The request this answers.
        request: RequestId,
        /// The picture, or the error text.
        result: Result<Arc<crate::tools::target::surface::Built>, String>,
    },
    /// Reply to [`EngineHandle::import_scope`](super::EngineHandle::import_scope).
    ScopeImported {
        /// The request this answers.
        request: RequestId,
        /// The rules read, or why not.
        result: Result<Box<Scope>, super::scope_file::FileError>,
    },
    /// Reply to [`EngineHandle::export_scope`](super::EngineHandle::export_scope).
    ScopeExported {
        /// The request this answers.
        request: RequestId,
        /// The file written, or why not.
        result: Result<PathBuf, super::scope_file::FileError>,
    },
    /// A new Oracle interaction, already stored (K4). Offered: when
    /// the UI is behind, an [`EngineNotice::OastResync`] covers it instead.
    OastInteraction(Box<InteractionSummary>),
    /// `missed` stored interactions were not announced one by one (the UI
    /// channel was full); tools listing interactions should re-query.
    OastResync {
        /// Interactions not announced.
        missed: u64,
    },
    /// The Oracle health changed.
    OastStatus(OastHealth),
    /// Reply to [`EngineHandle::query_oast`](super::EngineHandle::query_oast).
    OastPage {
        /// The request this answers.
        request: RequestId,
        /// The rows, or the error text.
        result: Result<Vec<InteractionSummary>, String>,
    },
    /// Reply to [`EngineHandle::count_oast`](super::EngineHandle::count_oast).
    OastCount {
        /// The request this answers.
        request: RequestId,
        /// Matching interactions, or the error text.
        result: Result<u64, String>,
    },
    /// Reply to [`EngineHandle::load_oast`](super::EngineHandle::load_oast).
    OastRecord {
        /// The request this answers.
        request: RequestId,
        /// The interaction with its details, `None` if unknown, or the
        /// error text.
        result: Result<Option<Box<StoredInteraction>>, String>,
    },
    /// Reply to `EngineHandle::oast_payloads` (tests only).
    #[cfg(test)]
    OastPayloads {
        /// The request this answers.
        request: RequestId,
        /// Generated payloads with their hit counts, newest first, or the
        /// error text.
        result: Result<Vec<hexe_core::oast::PayloadSummary>, String>,
    },
    /// Reply to [`EngineHandle::oast_hits_for`](super::EngineHandle::oast_hits_for):
    /// the stored interactions of a Ritual attack's Oracle
    /// payloads (K6).
    OastHits {
        /// The request this answers.
        request: RequestId,
        /// `(payload, hit)` in arrival order, or the error text.
        result: Result<Vec<(PayloadId, PayloadHit)>, String>,
    },
    /// An Oracle poll finished (the heartbeat; E1/E5).
    OastPolled(PollReport),
    /// What Oracle links answer changed, or whether their server lets it be
    /// changed (K10). Always the whole state; the newest is kept.
    OastResponses(std::sync::Arc<hexe_core::oast::responses::ResponsesView>),
    /// Reply to [`EngineHandle::waiting`](super::EngineHandle::waiting):
    /// what waits in the project.
    Waiting {
        /// The request this answers.
        request: RequestId,
        /// The counts and their previews (untrusted text).
        result: hexe_core::waiting::Waiting,
    },
    /// Oracle waits for an answer before it reaches its server; give it with
    /// [`EngineHandle::oast_consent`](super::EngineHandle::oast_consent).
    /// A newer question replaces an open one.
    OastConsent {
        /// The question's number, which the answer carries.
        id: u64,
        /// What is asked.
        ask: OastAsk,
    },
    /// Progress of a Recast send (from
    /// [`EngineHandle::recast`](super::EngineHandle::recast)); apply
    /// it with `RecastSet::apply`. `Completed` and `Failed` carry the
    /// response the user asked for.
    Recast(Box<RecastEvent>),
    /// Progress of a Ritual attack started with
    /// [`EngineHandle::ritual_start`](super::EngineHandle::ritual_start)
    /// (F4). Delivered, never dropped; results are batched and progress is
    /// coalesced so a fast attack costs one notice per batch.
    Ritual {
        /// The id `ritual_start` returned.
        attack: RequestId,
        /// What happened.
        update: RitualUpdate,
        /// Bounds the attack notices queued for the UI; released when the
        /// notice is dropped.
        credit: super::ritual::Credit,
    },
    /// Progress of a quick scan started with
    /// [`EngineHandle::scan_quick`](super::EngineHandle::scan_quick) (M6).
    /// Delivered, never dropped: `Started` once, an optional `Issue`, then
    /// exactly one `Ended` (or `Rejected` if nothing was sent).
    Scan {
        /// The id `scan_quick` returned.
        scan: RequestId,
        /// What happened.
        update: ScanUpdate,
    },
    /// A marker a scan planted surfaced in a later recorded response (the
    /// stored-input tracer, SC8.c): the late issue, keyed by its **task**.
    /// There is no request id: the task may have been reopened after a
    /// restart, long after its run's id was gone. Delivered, never dropped.
    ScanLate {
        /// The task as it is now (reopened: matched, `late`).
        task: Box<hexe_core::scanner::ScanTask>,
        /// The issue, with the plant and the surfacing as its evidence.
        issue: Box<ScanIssueView>,
        /// How long after the plant the marker surfaced (ms).
        late_by_ms: u64,
    },
    /// A passive check booked an issue on a recorded row (SC2), or a stored
    /// passive issue after a load. Delivered (a coalesced flush waits for
    /// room; nothing the list must show is dropped).
    PassiveIssue {
        /// Where the row was sent.
        target: hexe_core::net::Target,
        /// The issue.
        issue: Box<ScanIssueView>,
        /// A new entry in the book (else a repeat of one).
        new: bool,
        /// How many occurrences of the key it stands for (repeats within
        /// the coalescing window are one notice, plan §19 V4); at least 1.
        count: usize,
    },
    /// `[scanner] passive` was switched (SC2): the Scanner's title marks
    /// `passive off`. Offered.
    PassiveSwitched {
        /// On now.
        enabled: bool,
    },
    /// Progress of a retroactive passive sweep (SC2): offered `Progress`,
    /// then exactly one delivered `Done`.
    PassiveSweep {
        /// The id `passive_sweep` returned (or the engine's own sweep).
        sweep: RequestId,
        /// What happened.
        update: PassiveSweepUpdate,
    },
    /// Reply to
    /// [`EngineHandle::scan_issue_list`](super::EngineHandle::scan_issue_list):
    /// the issue book's rows the query asked for, ranked (the findings
    /// menu).
    ScanIssueList {
        /// The id the call returned.
        request: RequestId,
        /// The rows, severity then newest first.
        rows: Vec<hexe_core::scanner::IssueSummary>,
    },
    /// The project's stored scan tasks, loaded at engine start (Q5; a task
    /// that was running when HEXE closed is `interrupted`).
    ScanTasks(Vec<hexe_core::scanner::ScanTask>),
    /// Reply to
    /// [`EngineHandle::scan_form_options`](super::EngineHandle::scan_form_options)
    /// (Q5): the rerun form's point and recipe choices.
    ScanForm {
        /// The id the call returned.
        request: RequestId,
        /// The choices.
        options: Box<ScanFormOptions>,
    },
    /// Reply to [`EngineHandle::pipe`](super::EngineHandle::pipe) (P0.4):
    /// what the command printed and how it ended, or why it did not run.
    Piped {
        /// The id the call returned.
        request: RequestId,
        /// The run's output.
        result: Result<Box<hexe_core::pipe::PipeOutput>, String>,
    },
    /// Reply to [`EngineHandle::transmute`](super::EngineHandle::transmute)
    /// (G2): every step's output and the JWTs found, or the error text if
    /// the job died.
    Transmuted {
        /// The request this answers.
        request: RequestId,
        /// What the job produced.
        result: Result<Box<super::transmute::TransmuteOutput>, String>,
    },
    /// Reply to [`EngineHandle::recipe_run`](super::EngineHandle::recipe_run)
    /// (TX-T8): the bake's report and output bytes, or the error text if
    /// the job died. A cancelled bake answers too (its status says so).
    RecipeBaked {
        /// The request this answers.
        request: RequestId,
        /// What the bake produced.
        result: Result<Box<hexe_core::recipe::RunOutput>, String>,
    },
    /// Reply to [`EngineHandle::recipe_magic`](super::EngineHandle::recipe_magic)
    /// (TX-T17): the Magic search's report, or why there is none (the
    /// steps above the insertion point fail, cancelled, the job died).
    MagicSuggested {
        /// The request this answers.
        request: RequestId,
        /// The report.
        result: Result<Box<hexe_core::ops::magic::MagicReport>, String>,
    },
    /// Reply to
    /// [`EngineHandle::recipe_library`](super::EngineHandle::recipe_library)
    /// (TX-T8): what a library scan, load, save, export or import gave.
    RecipeLibrary {
        /// The request this answers.
        request: RequestId,
        /// The answer.
        reply: Box<super::recipe_run::LibraryReply>,
    },
    /// Reply to [`EngineHandle::compare`](super::EngineHandle::compare)
    /// (H3): the differences, or why the items were not compared.
    Compared {
        /// The request this answers.
        request: RequestId,
        /// The comparison, or the reason (too large, job died).
        result: Result<Box<hexe_core::compare::Comparison>, String>,
    },
    /// Reply to [`EngineHandle::render`](super::EngineHandle::render) (R2):
    /// the render (shared with the engine's cache), or why there is none.
    /// Not sent for cancelled requests.
    Rendered {
        /// The request this answers.
        request: RequestId,
        /// The result.
        result: Result<Arc<hexe_core::render::Rendered>, hexe_core::render::RenderFailure>,
    },
    /// Reply to [`EngineHandle::encode_image`](super::EngineHandle::encode_image)
    /// (R3): the scaled, encoded picture (`None`: the job failed).
    ImageEncoded {
        /// What was encoded.
        key: crate::render_view::image::ImageKey,
        /// The encoding.
        result: Option<Arc<crate::render_view::image::Encoded>>,
    },
    /// Reply to [`EngineHandle::cut_image`](super::EngineHandle::cut_image)
    /// (renderer audit run 4, R4-1): the escape of a part of an encoding
    /// (`None`: it could not be cut).
    ImageCut {
        /// What was cut.
        part: crate::render_view::image::PartKey,
        /// The escape.
        result: Option<Arc<Vec<u8>>>,
    },
    /// Reply to
    /// [`EngineHandle::save_image_defaults`](super::EngineHandle::save_image_defaults).
    ImageDefaultsSaved {
        /// `[render] image_backend` written.
        backend: String,
        /// `[render] protocol` written.
        protocol: String,
        /// Whether it was.
        result: Result<(), String>,
    },
    /// Reply to
    /// [`EngineHandle::save_layout`](super::EngineHandle::save_layout): the
    /// split pane layout write landed, or why not (logged, toasted on error).
    LayoutSaved {
        /// The tool whose `[layout.<id>]` was written.
        tool_id: String,
        /// Done, or why not.
        result: Result<(), String>,
    },
    /// Reply to
    /// [`EngineHandle::save_render_default`](super::EngineHandle::save_render_default).
    RenderDefaultSaved {
        /// The request this answers.
        request: RequestId,
        /// The category saved.
        category: hexe_core::render::Category,
        /// The value written (`body`, `auto`).
        choice: String,
        /// Done, or why not.
        result: Result<(), String>,
    },
    /// Reply to
    /// [`EngineHandle::save_settings`](super::EngineHandle::save_settings)
    /// (J5): the write landed, or why not.
    SettingsSaved {
        /// The request this answers.
        request: RequestId,
        /// Saved, or the reason.
        result: Result<crate::config::edit::Saved, crate::config::edit::SaveError>,
    },
    /// Reply to
    /// [`EngineHandle::reload_config`](super::EngineHandle::reload_config)
    /// (J5): the config files as read now, and whether they load.
    ConfigLoaded {
        /// The request this answers.
        request: RequestId,
        /// The texts read (`None`: they could not be read).
        sources: Option<crate::config::Sources>,
        /// The loaded config, or why it does not load.
        result: Result<Arc<crate::config::Config>, crate::config::ConfigError>,
    },
    /// Reply to
    /// [`EngineHandle::stat_path`](super::EngineHandle::stat_path) (J5):
    /// what is at a path a setting names.
    PathStat {
        /// The request this answers.
        request: RequestId,
        /// The path as written (`~` not expanded).
        path: String,
        /// What is there.
        kind: PathKind,
    },
    /// Reply to
    /// [`EngineHandle::save_part`](super::EngineHandle::save_part)
    /// (playtest E7): the path written and its size, or why nothing was.
    FileSaved {
        /// The request this answers.
        request: RequestId,
        /// What happened.
        result: crate::app::save_file::SaveResult,
    },
    /// Results of
    /// [`EngineHandle::search_recast`](super::EngineHandle::search_recast)
    /// (F7): the tabs scanned since the last batch that hold the text.
    /// Batches of one search arrive in tab order; the last says `done`.
    /// A search another one replaced stops without a `done`.
    RecastSearch {
        /// The request this answers.
        request: RequestId,
        /// The tabs with hits in this batch.
        hits: Vec<hexe_core::recast::search::TabHits>,
        /// Every tab was scanned.
        done: bool,
    },
    /// Reply to
    /// [`EngineHandle::decode_view`](super::EngineHandle::decode_view)
    /// (playtest E6): a message's decoded view, `None` if the work was
    /// lost. A tool asked for it explicitly, as for a record.
    DecodedView {
        /// The request this answers.
        request: RequestId,
        /// Head as received, body decoded.
        view: Option<Box<hexe_core::http::decode::DecodedView>>,
    },
    /// Reply to [`EngineHandle::find`](super::EngineHandle::find): the
    /// matches of a find, or the edits of a replace, in a message pane
    /// (the message role's bottom bar). The pane that asked takes it.
    Find {
        /// The request this answers.
        request: RequestId,
        /// What was found or planned.
        reply: Box<super::find::FindReply>,
    },
    /// Reply to
    /// [`EngineHandle::ritual_check_file`](super::EngineHandle::ritual_check_file):
    /// the file's size in bytes, or why it cannot be a wordlist.
    RitualFile {
        /// The request this answers.
        request: RequestId,
        /// Size of the regular file, or the reason it is refused.
        result: Result<u64, String>,
    },
    /// Reply to
    /// [`EngineHandle::ritual_work`](super::EngineHandle::ritual_work).
    RitualWorked {
        /// The request this answers.
        request: RequestId,
        /// What was worked out.
        done: super::ritual::RitualWorked,
    },
    /// Reply to [`EngineHandle::cast_save`](super::EngineHandle::cast_save)
    /// (QC2): where the Cast was written (the registry already reloaded),
    /// or why not ([`CastSaveError::Exists`](hexe_core::cast::CastSaveError)
    /// asks to overwrite).
    CastSaved {
        /// The request this answers.
        request: RequestId,
        /// The saved Cast, or why it was not saved.
        result: Result<super::cast::CastSaved, hexe_core::cast::CastSaveError>,
    },
    /// Reply to
    /// [`EngineHandle::check_project`](super::EngineHandle::check_project)
    /// (V0): the project's absolute directory if hexe could switch to it
    /// now, or why not.
    ProjectChecked {
        /// The request this answers.
        request: RequestId,
        /// The directory, or why not.
        result: Result<PathBuf, ProjectRefusal>,
    },
    /// Reply to a [`FindingsApi`](super::findings::FindingsApi) call (V1),
    /// or the error text (worded for a toast).
    Findings {
        /// The request this answers.
        request: RequestId,
        /// What it produced.
        result: Result<super::findings::FindingsReply, String>,
    },
    /// Reply to [`EngineHandle::recast_template`](super::EngineHandle::recast_template)
    /// (L7): the request to open in Recast, or the error text (worded for
    /// a toast).
    RecastTemplate {
        /// The request this answers.
        request: RequestId,
        /// What was built.
        result: Result<Box<super::template::TemplateReply>, String>,
    },
    /// A finding was created, changed or deleted (by any caller).
    FindingsChanged(hexe_core::findings::FindingsEvent),
    /// Findings changes were missed; re-query.
    FindingsResync,
    /// Reply to an [`AssetsApi`](super::assets::AssetsApi) call (S1), or
    /// the error text (worded for a toast).
    Assets {
        /// The request this answers.
        request: RequestId,
        /// What it produced.
        result: Result<super::assets::AssetsReply, String>,
    },
    /// Reply to an [`RtreeApi`](super::rtree::RtreeApi) call (MAP-SRC), or
    /// the error text (worded for a toast).
    Rtree {
        /// The request this answers.
        request: RequestId,
        /// What it produced.
        result: Result<super::rtree::RtreeReply, String>,
    },
    /// Reply to a tag call ([`super::tags`]), or the error text.
    Tags {
        /// The request this answers.
        request: RequestId,
        /// What it produced.
        result: Result<super::tags::TagReply, String>,
    },
    /// Reply to an entity-graph call of [`GraphApi`](super::graph::GraphApi)
    /// (EG5: the world read API, `entity_*`), or the error text (worded for
    /// a toast).
    Entity {
        /// The request this answers.
        request: RequestId,
        /// What it produced.
        result: Result<super::graph::EntityReply, String>,
    },
    /// Reply to an [`ActionsApi`](super::actions::ActionsApi) call (S3),
    /// or the error text (worded for a toast).
    Actions {
        /// The request this answers.
        request: RequestId,
        /// What it produced.
        result: Result<super::actions::ActionsReply, String>,
    },
    /// Reply to a [`CredsApi`](super::creds::CredsApi) call (S6), or the
    /// error text (worded for a toast; never a secret).
    Creds {
        /// The request this answers.
        request: RequestId,
        /// What it produced.
        result: Result<super::creds::CredsReply, String>,
    },
    /// Reply to a [`JobsApi`](super::jobs::JobsApi) call (S4), or the
    /// error text (worded for a toast).
    Jobs {
        /// The request this answers.
        request: RequestId,
        /// What it produced.
        result: Result<super::jobs::JobsReply, String>,
    },
    /// A job was queued, started or finished (the full row).
    JobChanged(Box<hexe_core::jobs::JobSummary>),
    /// New output lines of a running job (untrusted text: render escaped).
    JobOutput {
        /// The job.
        id: hexe_core::jobs::JobId,
        /// The lines, in order.
        lines: Vec<hexe_core::jobs::OutputLine>,
    },
    /// A finished nmap job's output went into the assets (L1), or why
    /// not (toast text). Comes before the job's final [`Self::JobChanged`].
    JobImported {
        /// The job.
        id: hexe_core::jobs::JobId,
        /// What the import did.
        result: Result<Box<hexe_core::assets::ImportOutcome>, String>,
    },
    /// A running job's line in progress and parsed progress (L2;
    /// untrusted text: render escaped). Only the newest per job matters.
    JobLive {
        /// The job.
        id: hexe_core::jobs::JobId,
        /// Its line and progress.
        live: hexe_core::jobs::JobLive,
    },
    /// Job notices were missed; re-list and re-read the shown output.
    JobsResync,
    /// A tool check that a card or menu answered without (its probe ran
    /// past the wait) is done: views that show tool availability ask again
    /// (QA-2979: the Map host card's rows read "checking…" until then).
    ToolsChecked,
    /// Reply to a [`PluginsApi`](super::plugins::PluginsApi) call (I2): the
    /// loaded plugins, or why not (worded for a toast).
    Plugins {
        /// The request this answers.
        request: RequestId,
        /// What it produced.
        result: Result<super::plugins::PluginsReply, super::plugins::PluginsFailure>,
    },
    /// The loaded plugins changed without a request behind it (a contained
    /// hook panic disabled one, I2): the Extensions tab replaces its list.
    PluginsChanged(Vec<super::plugins::PluginRow>),
    /// A plugin's refusal counts moved (PC6 §13.9, QA-2732): the rows with
    /// their access info as they are now. Extensions takes only the access
    /// info from them (selection, scroll and cursors stay).
    PluginRefusals(Vec<super::plugins::PluginRow>),
    /// At start, directory plugins with autoload on were not loaded
    /// because their files changed (PC6, `plugin-views.md` §13.7): their
    /// ids, for one Warn toast. Never a dialog.
    PluginsAutoloadSkipped(Vec<String>),
    /// A plugin's hooks reported something for one proxied exchange (I2):
    /// the Extensions tab's activity log. All text is from the plugin.
    PluginActivity(Box<super::plugins::PluginActivity>),
    /// The set of plugin views changed (TV3): after a load, enable,
    /// disable, unload or fault. Delivered, not coalesced; the app adds
    /// and removes plugin tabs from it.
    PluginViews(Box<super::plugin_views::ViewsUpdate>),
    /// One plugin view's newest state (TV3): its model (clamped in core),
    /// or that its provider is slow, or why it failed. Coalesced per
    /// `(plugin, view)` in the engine: the newest `rev` wins.
    PluginView {
        /// The plugin's id.
        plugin: String,
        /// The view's id within the plugin.
        view: String,
        /// The [`ViewsApi::model`](super::plugin_views::ViewsApi::model)
        /// call this answers; `None` for a push the plugin started.
        request: Option<RequestId>,
        /// The model, or what stands in for it.
        model: super::plugin_views::ViewUpdate,
    },
    /// What a plugin view asked hexe to do in its answer to a user event
    /// (TV4): clamped in core, at most eight. Delivered, in order, never
    /// coalesced. The app carries them out only for the tab the user is
    /// looking at.
    PluginViewEffects {
        /// The plugin's id.
        plugin: String,
        /// The view's id within the plugin.
        view: String,
        /// The [`ViewsApi::event`](super::plugin_views::ViewsApi::event)
        /// call this answers.
        request: Option<RequestId>,
        /// What to do, in the plugin's order.
        effects: Vec<hexe_core::plugin::ViewEffect>,
    },
    /// A user event for a plugin view was not queued (TV4): the plugin
    /// has too many waiting. Delivered; sent only for an event the user
    /// made on purpose (an action, an activation).
    PluginViewDropped {
        /// The plugin's id.
        plugin: String,
        /// The view's id within the plugin.
        view: String,
        /// The [`ViewsApi::event`](super::plugin_views::ViewsApi::event)
        /// call that was refused.
        request: RequestId,
    },
    /// What plugins registered as settings and what they stored changed
    /// (PC2): the sections, the refused ones, the values that do not fit,
    /// each secret's state, the stores. Delivered, not coalesced; Settings
    /// and Extensions follow it.
    PluginSettings(Box<super::plugin_settings::SettingsUpdate>),
    /// The set of plugin commands changed (PC3): after a load, enable,
    /// disable, unload or fault. Delivered, not coalesced; the palette,
    /// the Space menu, help, the keymap and Extensions follow it.
    PluginCommands(Box<super::plugin_commands::CommandsUpdate>),
    /// How one plugin command run ended (PC3). Delivered, in order.
    PluginCommandDone {
        /// The plugin's id.
        plugin: String,
        /// The command's id within the plugin.
        command: String,
        /// The [`CommandsApi::run`](super::plugin_commands::CommandsApi::run)
        /// call this answers.
        request: RequestId,
        /// What it produced.
        outcome: super::plugin_commands::CommandOutcome,
    },
    /// The upstream proxy: its setting, a password, a test.
    Upstream(super::upstream::UpstreamNotice),
    /// A plugin secret was stored in or removed from the keychain (PC2).
    /// Never carries the value.
    PluginSecretSaved {
        /// The [`PluginSettingsApi::set_secret`](super::plugin_settings::PluginSettingsApi::set_secret) call.
        request: RequestId,
        /// The section's config key.
        key: String,
        /// The field's key.
        field: String,
        /// Done, or why not (plain words).
        result: Result<(), String>,
    },
    /// A plugin secret read for the 30 s reveal (PC2); `None`: not set, or
    /// the keychain did not answer. `Debug` never shows it.
    PluginSecret {
        /// The [`PluginSettingsApi::reveal_secret`](super::plugin_settings::PluginSettingsApi::reveal_secret) call.
        request: RequestId,
        /// The section's config key.
        key: String,
        /// The field's key.
        field: String,
        /// The secret.
        value: Option<hexe_core::creds::Secret>,
    },
    /// A plugin's stored data was deleted (PC2), or why not.
    PluginStoreDeleted {
        /// The [`PluginSettingsApi::delete_store`](super::plugin_settings::PluginSettingsApi::delete_store) call.
        request: RequestId,
        /// The plugin's id (its stores are owned by the id).
        plugin: String,
        /// Which store.
        scope: hexe_core::plugin::StoreScope,
        /// Done, or why not.
        result: Result<(), String>,
    },
    /// The Apprentice (M10) changed — server state, activity log or notes.
    /// Coalescing "re-read the snapshot" signal (the Canary pattern); the
    /// drawer re-queries [`ApprenticeApi`](super::apprentice::ApprenticeApi).
    Apprentice(super::apprentice::ApprenticeNotice),
    /// The entity-graph world changed (EG5, design 5.6). Coalescing, latest
    /// wins: never a per-entity list. Sent by the world task after writes
    /// that changed something, at most one every 250 ms, with a last one
    /// after the last change; a view re-asks its query when `version`
    /// moved and `touched` meets what it shows
    /// (`tools::live`).
    GraphChanged {
        /// The world's version after the changes (grows across rebuilds).
        version: u64,
        /// What changed since the last notice that reached the UI.
        touched: hexe_core::graph::ComponentMask,
        /// True while a part of the background build (assets, findings,
        /// the history pass, the overlay, a rebuild) is still under way.
        building: bool,
    },
    /// The managed browser (Q10): a plan to confirm, why it cannot run, its
    /// running numbers, its end.
    Browser(super::browser::BrowserNotice),
    /// Hexglass asks the TUI to go to a place (`hexe.go`, BX3): the app
    /// moves (or answers `busy`) and replies on the request's channel.
    BrowserGo(Box<super::bridge::GoRequest>),
    /// Hexglass sets intercept (`intercept.set`, BX4): the app runs its own
    /// `Ctrl+T` path (or answers `busy`) and replies with the result.
    BrowserIntercept(Box<super::bridge::InterceptAsk>),
    /// Hexglass asks to add a host to scope (`scope.add_host`, BX4): Target
    /// asks the operator; the app replies at once and the decision follows.
    BrowserScope(Box<super::bridge::ScopeAsk>),
    /// Hexglass sends a page, link or form to HEXE (`traffic.show`,
    /// `recast.open`, `ritual.open`, BX5): the app selects the row or opens
    /// a preloaded tab (never sent), or answers `busy`.
    BrowserSend(Box<super::bridge::SendAsk>),
    /// Hexglass recorded a capture (`capture.state`, BX6): the app toasts
    /// and the Map reads its extras and card again. Delivered, not
    /// coalesced; nothing to answer.
    BrowserCaptured(Box<super::bridge::Captured>),
    /// HEXE kept a login or a tag for Hexglass (`identity.save`, `tag.add`,
    /// BX9): the app toasts. Delivered, not coalesced; nothing to answer.
    BrowserKept(Box<super::bridge::Kept>),
    /// Hexglass offers a token for a credential (`credential.offer`, BX6):
    /// Target opens its add form prefilled (or the app answers `busy`).
    BrowserCredential(Box<super::bridge::CredAsk>),
    /// Hexglass saw a canary reach a DOM sink, a new sighting
    /// (`canary.sighting`, BX7): the app toasts. Delivered, not coalesced;
    /// nothing to answer (Signals reads the store on its tick).
    CanarySighted(Box<super::bridge::Sighted>),
    /// A canary's Oracle pairing, as asked with
    /// [`EngineHandle::canary_pairing`](super::EngineHandle::canary_pairing)
    /// (BX7, G6).
    CanaryPairing {
        /// The request.
        request: RequestId,
        /// The canary asked about.
        canary: hexe_core::canary::CanaryId,
        /// The report, or why it could not be read.
        result: Result<hexe_core::canary::pairing::PairReport, String>,
    },
    /// Reply to [`EngineHandle::signals`](super::EngineHandle::signals).
    Signals {
        /// The request this answers.
        request: RequestId,
        /// What was planted and what came back, or the error text.
        result: Result<std::sync::Arc<hexe_core::signals::Snapshot>, String>,
    },
    /// Reply to
    /// [`EngineHandle::signal_exchange`](super::EngineHandle::signal_exchange).
    SignalExchange {
        /// The request this answers.
        request: RequestId,
        /// The row; `None` when it is gone or no longer carries the token.
        result: Result<Option<Box<HistoryRecord>>, String>,
    },
    /// The example project (Q7): the shop is up, the session is recorded,
    /// or something degraded. Delivered, not coalesced.
    Example(super::example::ExampleUpdate),
}

/// Why hexe cannot switch to a project (V0), by kind, so the UI can word
/// each one (`docs/ux/projects.md` §8). Paths are absolute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectRefusal {
    /// Nothing there (Open).
    NotFound(PathBuf),
    /// A folder with other files and no manifest.
    NotAProject(PathBuf),
    /// A folder of another user.
    NotOwned(PathBuf),
    /// Something is there already (New).
    Exists(PathBuf),
    /// The parent folder of a new project is missing.
    NoParent(PathBuf),
    /// The manifest is from a newer hexe.
    TooNew,
    /// The `project.toml` there is another tool's (its path).
    Foreign(PathBuf),
    /// Open in another hexe (its pid, if known).
    Locked(Option<u32>),
    /// The OS said no.
    PermissionDenied(PathBuf),
    /// Anything else: where, and the reason (one line, capped).
    Other {
        /// The project directory.
        path: PathBuf,
        /// What went wrong.
        reason: String,
    },
}

impl ProjectRefusal {
    /// The refusal for an error of [`hexe_core::project::preflight`] on
    /// `dir`.
    pub fn from_error(dir: &std::path::Path, e: &hexe_core::project::ProjectError) -> Self {
        use hexe_core::project::{ManifestError, ProjectError as E};
        match e {
            E::NotFound(p) => Self::NotFound(p.clone()),
            E::NotADirectory(p) | E::NotAProject { dir: p, .. } | E::Leftover { dir: p, .. } => {
                Self::NotAProject(p.clone())
            }
            E::NotOwned(p) => Self::NotOwned(p.clone()),
            E::Exists(p) => Self::Exists(p.clone()),
            E::NoParent(p) => Self::NoParent(p.clone()),
            E::Locked { pid, .. } => Self::Locked(*pid),
            E::Manifest {
                source: ManifestError::TooNew(_),
                ..
            } => Self::TooNew,
            E::Manifest {
                dir,
                source: ManifestError::Foreign(_),
            } => Self::Foreign(dir.join(hexe_core::project::MANIFEST_FILE)),
            E::Io { path, source, .. } if source.kind() == std::io::ErrorKind::PermissionDenied => {
                Self::PermissionDenied(path.clone())
            }
            other => Self::Other {
                path: dir.to_path_buf(),
                reason: other.to_string().chars().take(MAX_NOTICE_CHARS).collect(),
            },
        }
    }
}

impl EngineNotice {
    /// A Ritual notice without a [`Credit`](super::ritual::Credit)
    /// (rare ones: rejections, confirmations).
    pub fn ritual(attack: RequestId, update: RitualUpdate) -> Self {
        Self::Ritual {
            attack,
            update,
            credit: super::ritual::Credit::default(),
        }
    }
}

/// One step of a Ritual attack, as the UI sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RitualUpdate {
    /// Not started: the configuration was refused, the target is excluded
    /// from scope, or there is no upstream client. Cut to
    /// [`MAX_NOTICE_CHARS`].
    Rejected(String),
    /// The target is not in scope: nothing was sent. Answer with
    /// [`EngineHandle::ritual_confirm`](super::EngineHandle::ritual_confirm)
    /// or [`EngineHandle::ritual_discard`](super::EngineHandle::ritual_discard).
    NeedsConfirmation {
        /// Where the requests would go (exact host and port).
        target: Target,
        /// Requests in the plan.
        total: u64,
    },
    /// The attack runs.
    Started {
        /// Requests in the whole plan.
        total: u64,
    },
    /// Results and skips since the last batch, in arrival order, and the
    /// newest progress counters if any arrived.
    Batch {
        /// Finished requests.
        results: Vec<AttackResult>,
        /// Request numbers a processing rule skipped.
        skipped: Vec<u64>,
        /// Latest coalesced counters.
        progress: Option<AttackProgress>,
    },
    /// No new requests start until resumed.
    Paused {
        /// Counters at the pause.
        progress: AttackProgress,
        /// Requests still finishing.
        in_flight: usize,
        /// Why the attack paused itself; `None`: the user paused it.
        reason: Option<Arc<str>>,
        /// The refused request may have reached the target all the same,
        /// and a resume sends it once more.
        may_have_arrived: bool,
    },
    /// Requests start again.
    Resumed,
    /// The attack is over (always the last update for an id).
    Ended {
        /// Why.
        end: AttackEnd,
        /// Final counters.
        progress: AttackProgress,
    },
}

/// One step of a quick scan, as the Scanner tool sees it (M6).
#[derive(Debug, Clone, PartialEq)]
pub enum ScanUpdate {
    /// The scan was refused before anything was sent (out of scope, no
    /// upstream client, a transport failure). Cut to [`MAX_NOTICE_CHARS`].
    Rejected(String),
    /// The scan is running. Carries what the task row shows.
    Started {
        /// The check that is running.
        check_id: String,
        /// Its display name.
        name: String,
        /// Its severity.
        severity: hexe_core::findings::Severity,
        /// The insertion context being probed (taxonomy label).
        context: String,
    },
    /// The upstream proxy refused the login: nothing more is sent until the
    /// user corrects it (the scan then goes on by itself) or cancels.
    Paused(String),
    /// The login was corrected.
    Resumed,
    /// The check fired: an issue to list under Issues.
    Issue(Box<ScanIssueView>),
    /// The scan ended (always the last update for an id).
    Ended {
        /// The three-state verdict.
        verdict: ScanVerdictView,
        /// How many requests were sent.
        requests_sent: usize,
    },
    /// The scan's task as it is now (Q5): sent when it is created and when
    /// it ends, so the list keeps what it ran and its counts.
    Task(Box<hexe_core::scanner::ScanTask>),
    /// The Oracle interactions behind the issue just sent for this scan
    /// (SC3): `late` when they arrived after the run stopped waiting and
    /// reopened the task.
    Interactions(Box<ScanOastView>),
}

/// The out-of-band evidence of one scan issue (SC3, `docs/ux/scanner-oast.md`
/// §2.3, §5): typed fields only, no server-controlled text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanOastView {
    /// `Some` for a late hit: how long after the run stopped waiting (ms).
    pub late_by_ms: Option<u64>,
    /// The interactions, oldest first (bounded by the issue's own cap).
    pub rows: Vec<ScanOastRow>,
}

/// One Oracle interaction on an issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanOastRow {
    /// `dns`, `http` or `smtp`.
    pub channel: &'static str,
    /// Who made it (address, as text).
    pub client: String,
    /// The payload's label (validated `a-z0-9`).
    pub label: String,
    /// The Oracle's interaction id (to open it in Oracle).
    pub interaction_id: String,
    /// For a late hit: how long after the run stopped waiting (ms).
    pub late_by_ms: Option<u64>,
}

/// What the Rerun with changes… form offers (Q5), computed off the UI
/// thread: the points discovered on the task's base request and the saved
/// recipes (`recipes/*.toml`, by file stem).
#[derive(Debug, Clone, Default)]
pub struct ScanFormOptions {
    /// The points on the base request (headers and `Host` included).
    pub points: Vec<hexe_core::insertion::InsertionPoint>,
    /// The saved recipes: file stem and recipe.
    pub recipes: Vec<(String, hexe_core::recipe::Recipe)>,
}

/// Progress of a retroactive passive sweep (SC2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PassiveSweepUpdate {
    /// Rows read so far.
    Progress {
        /// The check (or checks) swept.
        check: String,
        /// Rows read.
        done: u64,
        /// Rows in the history.
        total: u64,
    },
    /// The sweep ended.
    Done {
        /// New issues booked.
        new: usize,
        /// Issues found that the book already held.
        known: usize,
        /// Stopped before the last row.
        cancelled: bool,
    },
}

/// An issue the Scanner tool lists, built from a matched
/// [`Issue`](hexe_core::scanner::Issue) (M6). All text is already safe.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanIssueView {
    /// The check id.
    pub check_id: String,
    /// The check's display name.
    pub name: String,
    /// Severity.
    pub severity: hexe_core::findings::Severity,
    /// Blended detect confidence, `0.0..=1.0`.
    pub confidence: f64,
    /// Insertion context (taxonomy label).
    pub context: String,
    /// The matcher that produced the evidence.
    pub matcher: String,
    /// The `origin_ref` of the triggering exchange(s).
    pub origin_ref: String,
    /// The transactions the evidence references (for history navigation).
    pub txns: Vec<i64>,
    /// How many byte-range highlights the evidence carries.
    pub evidence_spans: usize,
    /// The first evidence highlight (a transaction, a side and a byte range),
    /// so the detail viewer can open the carrying message with the matched
    /// bytes marked. `None` for a timing-only verdict (no span).
    pub primary: Option<ScanEvidenceLoc>,
    /// The payload that triggered the issue, with control characters shown as
    /// escapes and cut to a short preview (a check that reports every
    /// matching payload raises one issue each).
    pub payload: String,
    /// What a person should verify before promoting the issue to a finding
    /// (the check's `verify` line), if it has one.
    pub verify: Option<String>,
    /// The finding this issue promotes to (the check's title, severity,
    /// tags, description and remediation; UA2, FINDINGS-04).
    pub finding: Box<hexe_core::findings::FindingDraft>,
}

impl ScanIssueView {
    /// True when the evidence request went to a host out of scope (SR8.a):
    /// it is shown, and no surface offers to send it again.
    pub fn third_party(&self) -> bool {
        self.finding
            .tags
            .contains(hexe_core::scanner::THIRD_PARTY_TAG)
    }
}

/// One evidence highlight the Scanner detail viewer can open to (M6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanEvidenceLoc {
    /// The transaction id.
    pub txn: i64,
    /// Request or response side.
    pub side: hexe_core::findings::Side,
    /// The matched byte range on that side.
    pub range: std::ops::Range<u32>,
}

/// The three-state verdict the Scanner tool shows for a finished scan (M6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanVerdictView {
    /// The check fired.
    Matched,
    /// Everything ran, nothing fired.
    NotMatched,
    /// No confident decision (required capture missing, no response).
    Inconclusive(String),
    /// The check's preconditions did not hold; it says nothing either way.
    NotApplicable(String),
}

/// Counters of the UI channel.
#[derive(Debug, Default)]
struct Counters {
    offered: AtomicU64,
    accepted: AtomicU64,
    delivered: AtomicU64,
    dropped: AtomicU64,
}

/// A copy of the UI channel counters. While the UI is alive,
/// `offered == accepted + dropped`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NoticeStats {
    /// Droppable notices offered.
    pub offered: u64,
    /// Offered notices that found room.
    pub accepted: u64,
    /// Notices put on the channel (accepted offers, deliveries, resyncs).
    pub delivered: u64,
    /// Offered notices dropped because the channel was full.
    pub dropped: u64,
}

/// What [`NoticeTx::try_deliver`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TryDeliver {
    /// On the channel.
    Sent,
    /// The channel was full: not sent, not counted as dropped.
    Full,
    /// The UI is gone.
    Closed,
}

/// Sending side of the engine → UI channel (cheap to clone).
#[derive(Debug, Clone)]
pub struct NoticeTx {
    tx: mpsc::Sender<EngineNotice>,
    counters: Arc<Counters>,
}

/// A bounded engine → UI channel of `capacity` notices (at least 1).
pub fn channel(capacity: usize) -> (NoticeTx, mpsc::Receiver<EngineNotice>) {
    let (tx, rx) = mpsc::channel(capacity.max(1));
    (
        NoticeTx {
            tx,
            counters: Arc::default(),
        },
        rx,
    )
}

impl NoticeTx {
    /// Puts `notice` on the channel if there is room, never waiting. False
    /// (and counted as dropped) when full; false when the UI is gone.
    pub fn offer(&self, notice: EngineNotice) -> bool {
        self.counters.offered.fetch_add(1, Ordering::Relaxed);
        match self.tx.try_send(notice) {
            Ok(()) => {
                self.counters.accepted.fetch_add(1, Ordering::Relaxed);
                self.counters.delivered.fetch_add(1, Ordering::Relaxed);
                true
            }
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.counters.dropped.fetch_add(1, Ordering::Relaxed);
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        }
    }

    /// Waits for room and sends `notice`; false if the UI is gone. Only for
    /// tasks that may wait (lifecycle, request replies), never the proxy
    /// path.
    pub async fn deliver(&self, notice: EngineNotice) -> bool {
        let ok = self.tx.send(notice).await.is_ok();
        if ok {
            self.counters.delivered.fetch_add(1, Ordering::Relaxed);
        }
        ok
    }

    /// Sends `notice` if there is room, never waiting and never counting a
    /// drop. For a sender that keeps what it could not send and tries
    /// again later (the graph-changed notice), so a full channel neither
    /// loses its news nor shows as dropped traffic.
    pub fn try_deliver(&self, notice: EngineNotice) -> TryDeliver {
        match self.tx.try_send(notice) {
            Ok(()) => {
                self.counters.delivered.fetch_add(1, Ordering::Relaxed);
                TryDeliver::Sent
            }
            Err(mpsc::error::TrySendError::Full(_)) => TryDeliver::Full,
            Err(mpsc::error::TrySendError::Closed(_)) => TryDeliver::Closed,
        }
    }

    /// Waits for room for one notice (cancel-safe enough for `select!`:
    /// a dropped wait only loses its place in line).
    pub async fn reserve(&self) -> Option<mpsc::Permit<'_, EngineNotice>> {
        self.tx.reserve().await.ok()
    }

    /// Records a notice sent through a [`NoticeTx::reserve`] permit.
    pub fn note_delivered(&self) {
        self.counters.delivered.fetch_add(1, Ordering::Relaxed);
    }

    /// True once the UI is gone.
    pub fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }

    /// Notices dropped so far.
    pub fn dropped(&self) -> u64 {
        self.counters.dropped.load(Ordering::Relaxed)
    }

    /// The counters now.
    pub fn stats(&self) -> NoticeStats {
        NoticeStats {
            offered: self.counters.offered.load(Ordering::Relaxed),
            accepted: self.counters.accepted.load(Ordering::Relaxed),
            delivered: self.counters.delivered.load(Ordering::Relaxed),
            dropped: self.counters.dropped.load(Ordering::Relaxed),
        }
    }
}

/// Cuts `text` to [`MAX_NOTICE_CHARS`] chars (on a char boundary) plus `…`.
pub fn truncate(text: &str) -> String {
    match text.char_indices().nth(MAX_NOTICE_CHARS) {
        Some((cut, _)) => format!("{}…", text.get(..cut).unwrap_or_default()),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn offers_drop_and_count_when_full_deliveries_wait() {
        let (tx, mut rx) = channel(2);
        assert!(tx.offer(EngineNotice::Message("a".into())));
        assert!(tx.offer(EngineNotice::Message("b".into())));
        assert!(!tx.offer(EngineNotice::Message("c".into())));
        assert_eq!(
            tx.stats(),
            NoticeStats {
                offered: 3,
                accepted: 2,
                delivered: 2,
                dropped: 1
            }
        );
        let waiting = tokio::spawn({
            let tx = tx.clone();
            async move { tx.deliver(EngineNotice::Message("d".into())).await }
        });
        assert!(matches!(rx.recv().await, Some(EngineNotice::Message(m)) if m == "a"));
        assert!(matches!(waiting.await, Ok(true)));
        assert_eq!(tx.stats().delivered, 3);
        drop(rx);
        assert!(!tx.offer(EngineNotice::Message("e".into())));
        assert_eq!(tx.dropped(), 1, "a closed channel is not a drop");
    }

    #[test]
    fn truncation_is_char_safe() {
        assert_eq!(truncate("short"), "short");
        let long = "ß".repeat(500);
        let t = truncate(&long);
        assert_eq!(t.chars().count(), MAX_NOTICE_CHARS + 1);
        assert!(t.ends_with('…'));
    }
}
