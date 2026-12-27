//! Engine wiring: starts the `hexe-core` subsystems for one session and
//! connects them to the UI (checklist W1).
//!
//! # Why here and not in `hexe-core`
//!
//! The pieces (CA, proxy, intercept, scope, history) are all core; what this
//! module adds is *policy* that belongs to the application: where files live
//! (the same platform base as the logs, or `--data-dir`), which config keys
//! feed which subsystem, how failures degrade (a busy port or broken CA
//! leaves the UI up with the proxy stopped; a locked database falls back to
//! in-memory history), the "empty scope means everything" rule, and the
//! shape of the UI notices. It imports nothing from ratatui or crossterm, so
//! it can move into a core `engine` facade unchanged once a second front end
//! needs it.
//!
//! # Layout
//!
//! ```text
//! <data>/ca/hexe-ca-{cert,key}.pem          local CA (B1), shared by projects
//! <project>/history.sqlite                   history (B4)
//! <project>/scope.toml                       target scope (B6/G1), 0600
//! <project>/oast/                            Oracle client + hits (K4), 0700
//! <project>/recast.json                    Recast tabs (V0), 0600
//! <project>/history.sqlite                   ALSO holds findings + pinned evidence (V1)
//!                                            and assets/hosts/services/nmap imports (S1)
//!                                            + jobs (S4) since F5 (one engagement DB)
//! <project>/findings.sqlite.pre-f5           retired pre-F5 findings DB, if one was absorbed
//! <project>/assets.sqlite.pre-f5             retired pre-F5 assets DB, if one was absorbed
//! <project>/project.toml [settings.actions]  "don't ask again" for service actions (S3)
//! <project>/credentials.toml               credential references (S6), 0600; secrets in the OS keychain
//! ```
//!
//! `<project>` is the open project's directory (V0, [`hexe_core::project`]):
//! `<data>/projects/<name>/` or any directory given with `--project`. The
//! binary opens (and locks) it before the engine starts;
//! [`DataPaths::for_project`] derives the paths from it.
//!
//! # Hook chain
//!
//! `ScopeHooks → InterceptController → PassThrough`, sharing one
//! [`SharedScope`]. The scope starts empty. Core's strict reading treats an
//! empty scope as "nothing is in scope"; by common convention it means
//! "everything", and so does hexe, with excludes still applying
//! ([`Scope::in_scope_or_everything`], target.md T1): the controller's
//! in-scope rule is given [`EmptyMeansEverything`], scope
//! pass-through starts off (so nothing bypasses intercept), and the recorder
//! records every exchange. The policy lives here, not in core.
//!
//! # Plumbing
//!
//! See [`fanout`]: proxy and intercept events go to one unbounded channel
//! that only the fan-out task reads; it feeds the recorder and offers
//! lightweight [`EngineNotice`]s to the bounded UI channel.
//!
//! # Tools
//!
//! Tools reach the engine through a cloneable [`EngineHandle`] (`cx.engine()`
//! in [`crate::tools::ToolCx`]): intercept and scope handles, the history
//! store, the upstream client, and asynchronous requests
//! ([`EngineHandle::query_history`], [`EngineHandle::load_history`]) whose
//! results come back as notices tagged with a [`RequestId`].
//!
//! Recast (D2): [`EngineHandle::recast`] is a [`RecastEngine`] on the
//! shared client that records every hop in the history store. Its progress
//! events go to a small forwarding task ([`fanout::forward_recast`]) that
//! *delivers* them to the UI as [`EngineNotice::Recast`]: sends are
//! user-initiated and few, so waiting for room never drops a result.
//!
//! Ritual (F4): [`EngineHandle::ritual_start`] prepares an attack on
//! the shared client with the scope as its target policy and reports
//! through [`EngineNotice::Ritual`]; see [`ritual`] for confirmation,
//! controls and batching.
//!
//! # Oracle (K4)
//!
//! With an `[oracle]` backend configured, start opens the project's
//! [`OastStore`] (`<project>/oast/`, owner-only) and an [`OastPoller`] that
//! restores the saved client or registers a new one. Its events go to their
//! own forwarding task ([`fanout::forward_oast`]), which never waits for
//! the UI: it offers [`EngineNotice::OastInteraction`]s and coalesces what
//! does not fit into one [`EngineNotice::OastResync`] (the hits are stored
//! first, so nothing is lost), and sends the latest
//! [`EngineNotice::OastStatus`] as soon as there is room. A saved
//! client that does not match the configured server is never discarded:
//! the engine warns, reports [`OastHealth::Stopped`] with `new_client`, and
//! [`EngineHandle::oast_reset_client`] sets the file aside before starting
//! afresh. Exit stops the poller without deregistering, so hits that
//! arrive while hexe is closed are picked up on the next start.
//!
//! # Scope and site map (G1)
//!
//! The scope is loaded from the project's `scope.toml` at start (see
//! [`scope_file`]) and shared by intercept, the history's
//! `in_scope_only` filter and tools. [`EngineHandle::set_scope`] swaps it
//! in at once, tells every tool ([`EngineNotice::ScopeChanged`]) and
//! saves it in the background. The site map is built from the history on
//! a spawned task ([`EngineHandle::rebuild_sitemap`]); the Target tool
//! keeps it current from `HistoryAdded` notices itself.
//!
//! Privacy consent (K7, `oracle.md` §12.2): with
//! [`OastOptions::consent`] set and neither a saved client nor a recorded
//! consent for that server, nothing registers. The engine reports
//! [`EngineNotice::OastConsent`] and waits (health `Starting`) until the UI
//! answers with [`EngineHandle::oast_consent`]; a yes is recorded in the
//! project, so the next start does not ask again.
//!
//! # Project files (V0)
//!
//! The engine runs on one open project; the binary has locked it. Recast
//! tabs are loaded from `recast.json` at start and handed to the Recast
//! tool once ([`EngineHandle::take_restored_recast`]); its snapshots are
//! saved by a background task ([`EngineHandle::save_recast`], see
//! [`recast_store`]) that shutdown waits for. Switching projects is a
//! restart, checked first with [`EngineHandle::check_project`] (see
//! `crate::project`).

pub mod actions;
pub mod apprentice;
pub mod assets;
pub(crate) mod bridge;
pub mod browser;
pub mod browser_ext;
pub mod canary;
pub(crate) mod cast;
pub mod compare;
pub mod config_writer;
pub mod creds;
pub mod engagement;
pub mod example;
mod facets;
mod fanout;
pub mod find;
pub mod findings;
pub mod findings_keep;
pub mod graph;
mod graph_plugins;
mod graph_select;
mod history_upgrade;
pub mod jobs;
pub mod notice;
mod oast_consent;
mod oast_responses;
pub(crate) mod passive;
pub mod pipe;
pub mod plugin_commands;
pub mod plugin_packages;
pub mod plugin_settings;
pub mod plugin_views;
pub mod plugins;
pub mod process_steps;
mod recast_store;
pub mod recipe_run;
mod recorder;
pub mod render;
mod ritual;
pub mod rtree;
#[cfg(test)]
pub(crate) use ritual::resolve_recipe_rules;
mod scanner;
mod signals;
mod stats;
mod surface;
mod tracer;
pub mod ui_tree;
mod world;
use surface::read_surface_extras;
pub mod scope_file;
pub mod template;
pub mod transmute;
pub mod upstream;
pub mod user_hooks;
pub mod vars;
pub mod waiting;

#[cfg(test)]
mod actions_tests;
#[cfg(test)]
mod assets_tests;
#[cfg(test)]
mod creds_tests;
#[cfg(test)]
mod engagement_tests;
#[cfg(test)]
pub(crate) mod example_tests;
#[cfg(test)]
mod findings_tests;
#[cfg(test)]
mod firstrun_gate_tests;
#[cfg(test)]
mod jobs_tests;
#[cfg(test)]
mod oast_tests;
#[cfg(test)]
mod passive_review_tests;
#[cfg(test)]
mod passive_tests;
#[cfg(test)]
mod plugin_settings_tests;
#[cfg(test)]
mod project_tests;
#[cfg(test)]
mod rtree_tests;
#[cfg(test)]
mod sc6_gating_tests;
#[cfg(test)]
mod scan_tasks_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tracer_tests;

use std::collections::BTreeSet;
use std::fmt;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock, PoisonError, RwLock};
use std::time::Duration;

use hexe_core::cert::{CertAuthority, CERT_FILE};
use hexe_core::history::{
    Highlight, HistoryCursor, HistoryId, HistoryQuery, HistoryRecorder, HistoryStore,
    RecorderStats, StoreOptions, WsMessageId, WsQuery,
};
use hexe_core::http::HttpMessage;
use hexe_core::intercept::{
    InterceptConfig, InterceptController, InterceptHandle, InterceptRules, ScopeCheck,
};
use hexe_core::net::tls::UpstreamTls;
use hexe_core::net::{Client, ClientConfig, Target};
use hexe_core::oast::hexe_oracle::{HexeOracleBackend, HexeOracleConfig};
use hexe_core::oast::interactsh::{InteractshBackend, InteractshConfig};
use hexe_core::oast::{
    ClientState, OastBackend, OastError, OastPoller, OastQuery, OastSeq, OastStore, OastStoreError,
    Payload, PayloadId, PayloadOptions, PollerConfig, PollerHandle, PollerStartError,
};
use hexe_core::project::ProjectDir;
use hexe_core::proxy::{
    PassThrough, ProxyConfig, ProxyHandle, ProxyHooks, ProxyServer, ProxyStartError,
};
use hexe_core::recast::RecastEngine;
use hexe_core::scope::{Scope, ScopeHooks, SharedScope};
use hexe_core::sitemap::{self, ScopeView, SiteMap};
use hexe_core::EngineEvent;
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio::task::JoinHandle;
use tokio::time::Instant;

pub use fanout::{FanoutStats, UI_RESPONSE_CAP};
pub use notice::{
    EngineNotice, ListenerState, NoticeStats, NoticeTx, OastHealth, PassiveSweepUpdate, PathKind,
    ProjectRefusal, RequestId, RitualUpdate, ScanFormOptions, ScanIssueView, ScanOastView,
    ScanUpdate, ScanVerdictView,
};
use oast_consent::Next;
pub use oast_consent::OastAnswer;
pub use oast_responses::ResponseRefused;
pub use ritual::{oracle_warn, OracleBlock, RitualWorked};
#[cfg(test)]
pub(crate) use scanner::issue_view;
pub(crate) use scanner::same_service;
pub use scanner::ScanRequest;
pub use scanner::{CatalogEntry, CheckClass};
#[cfg(test)]
pub use scanner::{ACTIVE_OFF, INTRUSIVE_OFF};

/// Default bound on the whole shutdown (proxy, fan-out, recorder flush).
pub const SHUTDOWN_BOUND: Duration = Duration::from_secs(3);

/// Tabs with hits per [`EngineNotice::RecastSearch`] batch (F7).
const RECAST_SEARCH_BATCH: usize = 16;

/// Grace in-flight proxy connections get on shutdown before being aborted;
/// below [`SHUTDOWN_BOUND`] so the recorder still gets time to flush.
const PROXY_GRACE: Duration = Duration::from_millis(1500);

/// Where the engine keeps its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataPaths {
    /// The CA directory.
    pub ca_dir: PathBuf,
    /// The default project's history database.
    pub history_db: PathBuf,
    /// The default project's Oracle directory (client, payloads,
    /// interactions).
    pub oast_dir: PathBuf,
    /// The default project's target scope.
    pub scope_file: PathBuf,
    /// The project's Recast tabs (V0).
    pub recast_file: PathBuf,
    /// The project's findings database (V1).
    pub findings_db: PathBuf,
    /// The project's assets database (S1).
    pub assets_db: PathBuf,
    /// The project directory (its manifest keeps per-project settings:
    /// "don't ask again" for service actions, S3).
    pub project_dir: PathBuf,
}

/// The directory under the data directory that job directories are made in
/// when `[jobs] temp_dir` names none.
pub const JOBS_DIR: &str = "jobs";

/// `jobs` with its directory settled (RT1): the user's `temp_dir`, else
/// `<data dir>/jobs`. Not the system temp dir, which is often RAM (a
/// tmpfs `/tmp`): a download is written there before it is kept.
fn jobs_config(
    jobs: &hexe_core::jobs::JobsConfig,
    data_dir: Option<&Path>,
) -> hexe_core::jobs::JobsConfig {
    let mut jobs = jobs.clone();
    if let (None, Some(data)) = (&jobs.temp_dir, data_dir) {
        let dir = data.join(JOBS_DIR);
        // A job whose directory cannot be made says so in its output.
        if let Err(e) = hexe_core::project::fsutil::create_private_dir_all(&dir) {
            tracing::warn!(error = %e, dir = %dir.display(), "no directory for jobs");
        }
        jobs.temp_dir = Some(dir);
    }
    jobs
}

impl DataPaths {
    /// The layout of the `default` project under the data directory `root`
    /// (see the module docs).
    #[allow(dead_code)] // tests: the default project under a data directory
    pub fn under(root: &Path) -> Self {
        let project =
            hexe_core::project::projects_root(root).join(hexe_core::project::DEFAULT_PROJECT);
        Self::for_project(&root.join("ca"), &ProjectDir::new(project))
    }

    /// The layout of `project`, with the CA in `ca_dir`.
    pub fn for_project(ca_dir: &Path, project: &ProjectDir) -> Self {
        Self {
            ca_dir: ca_dir.to_path_buf(),
            history_db: project.history_db(),
            oast_dir: project.oast_dir(),
            scope_file: project.scope_file(),
            recast_file: project.recast_file(),
            findings_db: project.findings_db(),
            assets_db: project.assets_db(),
            project_dir: project.path().to_path_buf(),
        }
    }

    /// The project's Canary token definitions (M7).
    pub fn canary_file(&self) -> PathBuf {
        ProjectDir::new(self.project_dir.clone()).canary_file()
    }

    /// The CA certificate users import.
    pub fn cert_path(&self) -> PathBuf {
        self.ca_dir.join(CERT_FILE)
    }
}

/// A project to check before switching to it
/// ([`EngineHandle::check_project`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectCheck {
    /// Its directory (relative paths resolve against the working directory).
    pub path: PathBuf,
    /// Whether it must exist, must not, or either.
    pub mode: hexe_core::project::OpenMode,
    /// The parent is the projects root, which opening creates.
    pub parent_made_on_open: bool,
}

/// `[scanner] passive` and `[scanner] trusted_origins`, applied when the
/// engine starts ([`Engine::start_with`]) and later by
/// [`EngineHandle::configure_passive`].
#[derive(Debug, Clone)]
pub struct PassiveConfig {
    /// Passive checks judge new rows.
    pub enabled: bool,
    /// Origins the project trusts (CORS).
    pub trusted_origins: Vec<String>,
    /// `[scanner] active_checks` (FIRSTRUN): checks that send requests are
    /// offered and may be started. It rides here because it is the other
    /// scanner setting applied before anything can run.
    pub active: bool,
}

impl Default for PassiveConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            trusted_origins: Vec::new(),
            active: true,
        }
    }
}

/// What the engine is started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineOptions {
    /// File locations; `None` (no home directory) runs without a CA (so
    /// without a proxy) and with in-memory history.
    pub paths: Option<DataPaths>,
    /// Proxy listen address (`[proxy] listen`).
    pub listen: SocketAddr,
    /// Start with intercept on (`[proxy] intercept_on_start`).
    pub intercept_on_start: bool,
    /// Verify upstream TLS certificates (`[proxy] upstream_tls_verify`).
    pub upstream_tls_verify: bool,
    /// Oracle (`[oracle]`); `None` when it is off.
    pub oracle: Option<OastOptions>,
    /// Jobs limits and caps (`[jobs]`).
    pub jobs: hexe_core::jobs::JobsConfig,
    /// Where credential secrets live (S6): the OS keychain in the app,
    /// none by default (tests never reach a real keychain).
    pub keychain: creds::KeychainChoice,
    /// Where Rhai plugin scripts are discovered (`<config>/plugins/`, I2);
    /// `None` runs with the built-in samples only (no config directory).
    pub plugins_dir: Option<PathBuf>,
    /// hexe's data folder (PC2): plugins' user-scope stores live under
    /// `<data dir>/plugins/`. `None`: those stores work in memory only.
    pub data_dir: Option<PathBuf>,
    /// The user's scanner check files (`<config>/checks/*.toml`), loaded over
    /// the built-ins; the project's own `checks/` loads over both. `None`
    /// runs with the built-ins (and the project's) only.
    pub checks_dir: Option<PathBuf>,
    /// The user's Quick Cast files (`<config>/casts/*.toml`, QC1), loaded
    /// over the built-ins; the project's own `casts/` loads over both.
    pub casts_dir: Option<PathBuf>,
    /// The recipe library (`<config>/recipes/`) a check's named `recipe`
    /// resolves from.
    pub recipes_dir: Option<PathBuf>,
    /// The user's variables file (`<config>/variables.toml`, P0.2); the
    /// project's own sits in its directory. `None`: no global variables.
    pub vars_file: Option<PathBuf>,
    /// The user's hooks file (`<config>/hooks.toml`, P0.3); the project's
    /// own sits in its directory. `None`: no global hooks.
    pub hooks_file: Option<PathBuf>,
    /// Offer and run scanner checks whose class is `intrusive`
    /// (`[scanner] intrusive_checks`; off by default).
    pub intrusive_checks: bool,
    /// The Apprentice send policy (`[apprentice]`: timeout + confirm policy,
    /// QA-1342/1344). Default = confirm mutations only, 30 s timeout.
    pub apprentice: apprentice::SendPolicy,
    /// The upstream proxy (`[upstream_proxy]`): one handle, read by every
    /// client and changed in place by a reload.
    pub upstream: hexe_core::net::Upstream,
    /// The example project (Q7): the demo shop, its scope, the seed and the
    /// loopback-only policy ([`example`]). `None` in every other project.
    pub example: Option<example::ExampleOptions>,
}

/// Which Oracle backend the engine runs.
#[derive(Clone)]
pub enum OastBackendChoice {
    /// An interactsh server.
    Interactsh(InteractshConfig),
    /// A `hexe-oracle` server (K3).
    HexeOracle(HexeOracleConfig),
    /// A ready backend (tests, demos: `MemoryBackend`).
    #[allow(dead_code)] // tests
    Custom(Arc<dyn OastBackend>),
    /// A plugin's Oracle provider (PC7): built from the plugin registry
    /// when Oracle starts, and again when the provider is reloaded. Never
    /// replaced by another backend: while it cannot be had, Oracle is off
    /// with the reason.
    Plugin {
        /// The plugin id.
        plugin: String,
        /// The provider's name.
        name: String,
    },
}

impl fmt::Debug for OastBackendChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // InteractshConfig's Debug redacts the token.
            Self::Interactsh(c) => f.debug_tuple("Interactsh").field(c).finish(),
            // HexeOracleConfig's Debug redacts the token too.
            Self::HexeOracle(c) => f.debug_tuple("HexeOracle").field(c).finish(),
            Self::Custom(b) => f.debug_tuple("Custom").field(b).finish(),
            Self::Plugin { plugin, name } => f
                .debug_struct("Plugin")
                .field("plugin", plugin)
                .field("name", name)
                .finish(),
        }
    }
}

impl PartialEq for OastBackendChoice {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Interactsh(a), Self::Interactsh(b)) => a == b,
            (Self::HexeOracle(a), Self::HexeOracle(b)) => a == b,
            (Self::Custom(a), Self::Custom(b)) => std::ptr::addr_eq(Arc::as_ptr(a), Arc::as_ptr(b)),
            (Self::Plugin { plugin, name }, Self::Plugin { plugin: p, name: n }) => {
                plugin == p && name == n
            }
            _ => false,
        }
    }
}

impl Eq for OastBackendChoice {}

/// Oracle settings of the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OastOptions {
    /// The backend.
    pub backend: OastBackendChoice,
    /// Poll interval and backoff.
    pub poll: PollerConfig,
    /// The server the user must agree to before the first registration
    /// (the privacy notice); `None` registers without asking (tests,
    /// in-process backends).
    pub consent: Option<String>,
}

/// The "empty scope means everything" policy (the conventional behaviour,
/// with excludes still applying: [`Scope::in_scope_or_everything`]) on top of
/// a [`SharedScope`], for the intercept controller's in-scope rule.
#[derive(Debug, Clone)]
pub struct EmptyMeansEverything(pub SharedScope);

impl ScopeCheck for EmptyMeansEverything {
    fn in_scope(&self, target: &Target, request: &HttpMessage) -> bool {
        self.0.get().request_in_scope_or_everything(target, request)
    }
}

/// The proxy listener and what it needs to (re)start.
struct ProxySlot {
    ca: Option<Arc<CertAuthority>>,
    running: Option<ProxyHandle>,
    /// The address a restart asked for (`[proxy] listen` as it is now,
    /// QA-CQ4-T2), instead of the one hexe started with.
    listen: Option<SocketAddr>,
}

struct Inner {
    /// Keeps the open project folder from being re-created once it is gone.
    _project_guard: Option<hexe_core::project::fsutil::OpenProjectGuard>,
    options: EngineOptions,
    /// Why an upstream proxy's password could not be read.
    upstream_reasons: upstream::Reasons,
    intercept: InterceptHandle,
    scope: SharedScope,
    /// `[scope] manual_enforcement` as the app last set it (SCOPE-MAN):
    /// read by the tools that fire operator sends; never by the Apprentice.
    manual_enforcement: AtomicBool,
    /// The colours of the pages HEXE serves to a browser (playtest D1/D2):
    /// one handle read by the proxy listener and the managed browser's
    /// listener, set by the app from its theme.
    pages: hexe_core::page::SharedPageStyle,
    history: Option<HistoryStore>,
    client: Option<Client>,
    recast: Option<RecastEngine>,
    hooks: Arc<dyn ProxyHooks>,
    events: mpsc::UnboundedSender<EngineEvent>,
    ui: NoticeTx,
    proxy: Mutex<ProxySlot>,
    next_request: AtomicU64,
    /// The newest Recast search (F7): an older one stops when it sees
    /// another id here.
    recast_search: AtomicU64,
    oast: OastSlot,
    /// Serialises scope saves (each writes the scope current then).
    scope_save: Mutex<()>,
    attacks: ritual::Attacks,
    /// The project's Recast tabs (V0).
    recast_store: recast_store::RecastStore,
    /// Where the user is in the project (`left.json`).
    left_store: waiting::LeftStore,
    /// The project's findings (V1), unless even memory failed.
    findings: Option<hexe_core::findings::FindingsStore>,
    /// Edits of findings handed over on quit, until they are saved.
    findings_keep: findings_keep::KeepSlot,
    /// The project's hosts and services (S1), unless even memory failed.
    assets: Option<hexe_core::assets::AssetStore>,
    /// External tool jobs (S4), persisted in `assets`.
    jobs: hexe_core::jobs::JobManager,
    /// MAP-SRC: which account may list which share's folders without
    /// asking again. This session only; never persisted, never reachable
    /// from the tree's agent surface.
    browse_grants: StdMutex<hexe_core::rtree::browse::Grants>,
    /// Scry jobs: one at a time, superseded ones skipped (H3).
    compares: Arc<compare::CompareGate>,
    /// Scry's comparisons: a lane of their own, so the overlay and the
    /// Scry tab never supersede (cancel) each other's job.
    scry_compares: Arc<compare::CompareGate>,
    /// Service actions (S3): registry, tool presence, "don't ask again".
    actions: actions::ActionsSlot,
    /// The project's credentials (S6): references, keychain secrets.
    creds: creds::CredsSlot,
    /// Render jobs and the render service (R2).
    render: render::RenderJobs,
    /// The one `config.toml` write queue (J5; Render's saves too).
    config_writer: config_writer::ConfigWriter,
    /// Parent of every running ffuf-hit replay's token (S5): shutdown
    /// (quit or a project switch) cancels them all.
    replays: hexe_core::actions::replay::CancellationToken,
    /// The running replay of each service, so it can be stopped (L7, S5
    /// fold F1).
    replay_by_service: StdMutex<
        std::collections::HashMap<
            hexe_core::assets::ServiceId,
            hexe_core::actions::replay::CancellationToken,
        >,
    >,
    /// The plugin host and discovery directory (I2).
    plugins: plugins::PluginsSlot,
    /// The plugin views' own thread and forwarder (TV3).
    plugin_views: plugin_views::ViewsSlot,
    /// Plugin settings, secrets and stores (PC2).
    plugin_settings: Arc<plugin_settings::SettingsSvc>,
    /// Canary matcher (M7): the shared two-tier token tracker, registered as
    /// the history store's insert observer; definitions persist to
    /// `canary.toml`.
    canary: Arc<hexe_core::canary::CanaryEngine>,
    /// Scanner (M6): the loaded check registry the insertion dropdown joins
    /// against, and the running quick scans (for cancel).
    checks: scanner::CheckSlot,
    scans: scanner::Scans,
    /// Quick Cast (QC1): the loaded casts the `cast.quick` menu lists.
    casts: cast::CastSlot,
    /// The running pipe-to-shell commands (P0.4), for cancel.
    pipes: pipe::Pipes,
    /// The running recipe bakes (TX-T8), for cancel.
    bakes: recipe_run::Bakes,
    /// Process steps: settings, interpreter, this session's approvals
    /// (PT-L3.3, PT-L2.2).
    process: process_steps::ProcessSlot,
    /// The variable store every sender substitutes from (P0.2).
    vars: hexe_core::vars::SharedVars,
    /// Where the variables files live.
    var_paths: vars::VarPaths,
    /// Held while a variables file is read or written, so writes land in
    /// order and each writes the store as it is then.
    var_io: Arc<tokio::sync::Mutex<()>>,
    /// The hooks (P0.3) Recast, the scanner and the history observer run.
    user_hooks: hexe_core::hooks::SharedHooks,
    /// Where the hooks files live.
    hook_paths: user_hooks::HookPaths,
    /// Held while a hooks file is read or written (writes land in order).
    hook_io: Arc<tokio::sync::Mutex<()>>,
    /// Match and replace (MR): the proxy rules of `user_hooks`, run by the
    /// main and the managed browser's listeners before scope and intercept.
    proxy_rules: hexe_core::hooks::rules::ProxyRules,
    /// The project's scan tasks (Q5): what each scan ran, persisted.
    scan_tasks: scanner::TaskSlot,
    /// The stored-input tracer (SC8.c): the watches of the scans that
    /// planted a marker, on the history observer chain after Canary.
    tracer: tracer::TracerSlot,
    /// The passive checks (SC2): the runner on the history observer chain,
    /// booking into `scan_tasks`' issue book, and the running sweep.
    passive: passive::PassiveSlot,
    /// Apprentice Tier 1 (M10): the local MCP server toggle and the
    /// quarantined agent-notes layer.
    apprentice: apprentice::ApprenticeSlot,
    /// The Apprentice's queue to the window's tree (ST4).
    ui_tree: ui_tree::UiBridge,
    /// The running history facet pass of each table (U3, QA-1666).
    facet_passes: facets::FacetPasses,
    /// The Map's row build in flight (U8, QA-2201): a newer one cancels it.
    surface_build: surface::BuildSlot,
    /// The Map's entries as last indexed for "Remove…" (playtest J2).
    entry_index: assets::EntryCache,
    /// The Map card's derivation in flight (U9): a newer one aborts it.
    card_task: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// The end of the tag/note edit chain (`graph::GraphApi::edit`): it
    /// resolves when the edit sent last has finished, so the next one
    /// runs after it and edits are applied in the order they were sent.
    edit_chain: std::sync::Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
    /// The entity-graph world (EG2): the in-memory index derived from the
    /// stores, and the one task that writes it.
    world: world::WorldSlot,
    /// What HEXE's browser captured (BX6, G4), persisted with the project.
    observations: Arc<hexe_core::bridge::observations::ObservationStore>,
    /// Canary sightings from HEXE's browser (BX7, G5), persisted with the
    /// project.
    sightings: Arc<hexe_core::canary::sightings::SightingStore>,
    /// Which request carried which Oracle payload (Signals).
    planted: hexe_core::oast::planted::PlantedRecorder,
    /// Writes `sightings` at most once a second and coalesces their toasts
    /// (BX7); flushed at shutdown.
    sightings_writer: Arc<bridge::SightingsWriter>,
    /// The main listener's inner hooks (intercept and its rules), shared by
    /// the managed browser's listener (Q10).
    intercept_hooks: Arc<dyn ProxyHooks>,
    /// The managed browser (Q10).
    browser: browser::BrowserSlot,
    /// The user's extensions in HEXE's browser (BX-E): consent and writes.
    browser_ext: browser_ext::ExtSlot,
    /// Hexglass's menu and shortcuts (BX3).
    bridge: bridge::BridgeState,
    /// The example project (Q7): the demo shop and its policy.
    example: Option<Arc<example::ExampleSlot>>,
    /// Cancelled by shutdown: the demo shop and the example seed.
    example_stop: example::CancellationToken,
    /// The stats bar's samples: proxy byte totals, resident memory.
    stats: stats::StatsSlot,
}

/// The Oracle side of the engine (K4).
struct OastSlot {
    /// What `[oracle]` asked for (`None`: off).
    options: Option<OastOptions>,
    /// The backend, once built from the options.
    backend: StdMutex<Option<Arc<dyn OastBackend>>>,
    /// The project store, once opened.
    store: StdMutex<Option<OastStore>>,
    /// The running poller (owned; shut down with the engine).
    poller: Mutex<Option<OastPoller>>,
    /// Its handle, for synchronous calls (payload generation).
    handle: Arc<RwLock<Option<PollerHandle>>>,
    /// What the status bar shows; the forwarding task keeps it current.
    health: Arc<StdMutex<OastHealth>>,
    /// Where pollers send their events.
    events: mpsc::UnboundedSender<EngineEvent>,
    /// The question start waits on, if any. An answer counts for this one
    /// only: a yes never covers something the user was not shown.
    asked: StdMutex<Option<oast_consent::Asked>>,
    /// What the user agreed to in this session
    /// ([`ConsentBook`](oast_consent::ConsentBook)).
    consents: Arc<StdMutex<hexe_core::project::consent::Consent>>,
    /// The project those answers are recorded for, as first seen.
    opened: Arc<OnceLock<hexe_core::actions::ProjectKey>>,
    /// The plugin provider registration the running backend was built
    /// from (PC7; [`PluginRegistry::oracle_slot`](hexe_core::plugin::PluginRegistry::oracle_slot)).
    provider_slot: StdMutex<Option<u64>>,
    /// The hosts the user agreed the chosen provider may use (`None`: no
    /// privacy notice accepted yet). Its fetches go nowhere else (QA-3017).
    agreed_hosts: Arc<StdMutex<Option<BTreeSet<String>>>>,
    /// The provider's granted hosts at the last plugin change.
    seen_hosts: StdMutex<Vec<String>>,
    /// Held while a provider change, an answer to the notice or a new client
    /// changes what runs, so each sees what the one before it left.
    provider_turn: Mutex<()>,
}

impl OastSlot {
    fn handle(&self) -> Option<PollerHandle> {
        self.handle
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set_handle(&self, handle: PollerHandle) {
        *self.handle.write().unwrap_or_else(PoisonError::into_inner) = Some(handle);
    }

    fn set_health(&self, health: OastHealth) {
        *self.health.lock().unwrap_or_else(PoisonError::into_inner) = health;
    }

    fn health(&self) -> OastHealth {
        self.health
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn store(&self) -> Option<OastStore> {
        self.store
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Records that the user agreed to `hosts` for the chosen provider.
    fn agree(&self, hosts: Vec<String>) {
        self.agreed_hosts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(BTreeSet::new)
            .extend(hosts);
    }

    /// Those of `hosts` the user has not agreed to; `None` when no notice
    /// was accepted at all.
    fn not_agreed(&self, hosts: &[String]) -> Option<Vec<String>> {
        let agreed = self
            .agreed_hosts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let agreed = agreed.as_ref()?;
        Some(
            hosts
                .iter()
                .filter(|h| !agreed.contains(*h))
                .cloned()
                .collect(),
        )
    }

    /// Whether start waits for an answer.
    fn awaiting(&self) -> bool {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// Takes the open question if it is number `id`.
    fn take_asked(&self, id: u64) -> Option<oast_consent::Asked> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take_if(|a| a.id == id)
    }

    /// Withdraws the open question: an answer to it comes too late.
    fn withdraw_question(&self) {
        *self.asked.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// Cloneable access to the running engine for the UI and tools. Every
/// method returns at once; slow work runs on spawned tasks and answers with
/// an [`EngineNotice`].
#[derive(Clone)]
pub struct EngineHandle {
    inner: Arc<Inner>,
}

impl fmt::Debug for EngineHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineHandle")
            .field("listen", &self.inner.options.listen)
            .field("history", &self.inner.history.is_some())
            .finish_non_exhaustive()
    }
}

impl EngineHandle {
    /// A token for one ffuf-hit replay (S5), cancelled by shutdown.
    pub(super) fn replay_token(&self) -> hexe_core::actions::replay::CancellationToken {
        self.inner.replays.child_token()
    }

    /// A token for `service`'s replay, kept so [`Self::stop_replay`] can
    /// cancel it (L7, S5 fold F1); shutdown cancels it too.
    pub(super) fn service_replay_token(
        &self,
        service: hexe_core::assets::ServiceId,
    ) -> hexe_core::actions::replay::CancellationToken {
        let token = self.replay_token();
        self.inner
            .replay_by_service
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(service, token.clone());
        token
    }

    /// Forgets `service`'s replay token once its replay ended.
    pub(super) fn replay_ended(&self, service: hexe_core::assets::ServiceId) {
        self.inner
            .replay_by_service
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&service);
    }

    /// Stops `service`'s running ffuf-hit replay (between requests, the
    /// one in flight aborted); false if none runs. Its `Replayed` reply
    /// then says it was cancelled.
    pub fn stop_replay(&self, service: hexe_core::assets::ServiceId) -> bool {
        let token = self
            .inner
            .replay_by_service
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&service)
            .cloned();
        token.is_some_and(|t| {
            t.cancel();
            true
        })
    }

    /// The example project (Q7), if this engine runs one: the shop's and
    /// the proxy's addresses, the seed, the policy. The UI keeps what the
    /// notices said; this is the sync read (tests, the Apprentice facade).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn example(&self) -> Option<example::ExampleInfo> {
        self.inner.example.as_ref().map(|s| s.info())
    }

    /// The full example engagement: made-up data answers there where a
    /// tool would run ([`engagement::browse`]).
    pub(super) fn example_full(&self) -> bool {
        self.inner.example.as_ref().is_some_and(|s| s.options.full)
    }

    /// `Err(reason)` in the example project: a feature that could leave
    /// the machine is off there ([`example::UNAVAILABLE`]).
    pub fn refuse_in_example(&self, what: &str) -> Result<(), String> {
        match self.inner.example {
            Some(_) => Err(format!("{what} {}", example::UNAVAILABLE)),
            None => Ok(()),
        }
    }

    /// The intercept queue.
    pub fn intercept(&self) -> &InterceptHandle {
        &self.inner.intercept
    }

    /// The target scope (empty means everything; see the module docs).
    #[allow(dead_code)] // tests; tools check targets against it (G4)
    pub fn scope(&self) -> &SharedScope {
        &self.inner.scope
    }

    /// The colours of the pages HEXE serves to a browser (proxy error
    /// pages, the managed browser's pages). The app sets them from its
    /// theme, at start and on every theme change; the listeners read them
    /// per answer.
    pub fn page_style(&self) -> &hexe_core::page::SharedPageStyle {
        &self.inner.pages
    }

    /// `[scope] manual_enforcement` (SCOPE-MAN): whether a single Recast
    /// cast or a quick scan out of scope asks first. The app keeps it equal
    /// to the config (and to the dialog's `Turn enforcement off`).
    pub fn manual_enforcement(&self) -> bool {
        self.inner.manual_enforcement.load(Ordering::Relaxed)
    }

    /// Sets [`Self::manual_enforcement`] (the app, on a config load or the
    /// dialog's answer).
    pub fn set_manual_enforcement(&self, on: bool) {
        self.inner.manual_enforcement.store(on, Ordering::Relaxed);
    }

    /// The scope as the app reads it (empty means everything).
    pub fn scope_view(&self) -> ScopeView {
        ScopeView::of(&self.inner.scope, true)
    }

    /// Where the scope is saved, if the session has a data directory.
    pub fn scope_path(&self) -> Option<&Path> {
        self.inner
            .options
            .paths
            .as_ref()
            .map(|p| p.scope_file.as_path())
    }

    /// Replaces the scope: intercept, history filters and tools see it at
    /// once; every tool gets [`EngineNotice::ScopeChanged`]; it is saved
    /// to the project in the background (a failure is reported as an
    /// [`EngineNotice::Error`]).
    pub fn set_scope(&self, scope: Scope) {
        self.inner.scope.set(scope);
        // EG4: the graph's scope markers follow (in the background).
        self.inner.world.scope_changed();
        let inner = self.inner.clone();
        tokio::spawn(async move {
            inner.ui.deliver(EngineNotice::ScopeChanged).await;
            save_scope(&inner).await;
        });
    }

    /// Builds the site map from the whole history on a spawned task (paged,
    /// inserted on the blocking pool); it arrives as
    /// [`EngineNotice::Sitemap`] with the returned id.
    pub fn rebuild_sitemap(&self) -> RequestId {
        let request = self.next_request();
        let store = self.inner.history.clone();
        let assets = self.inner.assets.clone();
        let ui = self.inner.ui.clone();
        let view = self.scope_view();
        tokio::spawn(async move {
            // Playtest J1: what the user removed from the Map stays out
            // (a failed read shows everything rather than nothing).
            let removed = match assets {
                Some(a) => a.removed_set().await.unwrap_or_else(|e| {
                    tracing::warn!(error = %e, "Map removal rules not read");
                    Default::default()
                }),
                None => Default::default(),
            };
            let result = match store {
                Some(s) => sitemap::build_without(&s, view, sitemap::MAX_NODES, Arc::new(removed))
                    .await
                    .map(Arc::new)
                    .map_err(|e| e.to_string()),
                None => Err("history is not available".to_owned()),
            };
            ui.deliver(EngineNotice::Sitemap { request, result }).await;
        });
        request
    }

    /// Recomputes a copy of `map`'s scope marks under the current scope on
    /// the blocking pool; the copy arrives as [`EngineNotice::Sitemap`].
    pub fn rescope_sitemap(&self, map: Arc<SiteMap>) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        let view = self.scope_view();
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                let mut m = SiteMap::clone(&map);
                m.rescope(&view);
                Arc::new(m)
            })
            .await
            .map_err(|e| e.to_string());
            ui.deliver(EngineNotice::Sitemap { request, result }).await;
        });
        request
    }

    /// Reads what the Map's surface tree joins in besides the site map and
    /// the asset hosts (U8, `map.md` G5, G6) on a spawned task, bounded:
    /// every discovered URL with its source (at most
    /// [`hexe_core::surface::MAX_DISCOVERED`]) and where findings sit (at most
    /// [`hexe_core::surface::MAX_OWNERS`], their `#N` requests resolved to
    /// host, port and path in one batched lookup). A store that is missing
    /// gives nothing for its part; it arrives as [`EngineNotice::Surface`].
    pub fn surface_extras(&self) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        let assets = self.inner.assets.clone();
        let findings = self.inner.findings.clone();
        let history = self.inner.history.clone();
        // Two `Arc` clones on the UI thread; the store is read (endpoints
        // only, in the scope as it is now) in the task (rule 5).
        let store = Arc::clone(&self.inner.observations);
        let scope = self.scope().get();
        tokio::spawn(async move {
            let browser = store.endpoints_in_scope(&scope);
            let result = read_surface_extras(assets, findings, history, &browser)
                .await
                .map(Arc::new);
            ui.deliver(EngineNotice::Surface { request, result }).await;
        });
        request
    }

    /// Builds the Map's rows (the join, the visible rows and the filter,
    /// U8, QA-2201) on the blocking pool, cancelling the build still in
    /// flight; the picture arrives as [`EngineNotice::SurfaceRows`] (a
    /// cancelled build sends nothing: its successor answers).
    pub fn surface_rows(&self, job: Box<crate::tools::target::surface::SurfaceJob>) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        let inner = Arc::clone(&self.inner);
        let cancel = inner.surface_build.begin();
        tokio::spawn(async move {
            let c = cancel.clone();
            let out = tokio::task::spawn_blocking(move || job.run(&c)).await;
            inner.surface_build.end(&cancel);
            let result = match out {
                Ok(Some(built)) => Ok(Arc::new(built)),
                Ok(None) => return,
                Err(e) => Err(e.to_string()),
            };
            ui.deliver(EngineNotice::SurfaceRows { request, result })
                .await;
        });
        request
    }

    /// Drops a replaced Map picture on the blocking pool (tens of
    /// thousands of rows are not freed on the UI thread).
    pub fn retire<T: Send + 'static>(&self, old: T) {
        tokio::task::spawn_blocking(move || drop(old));
    }

    /// Puts the Map's discovered endpoints (U8) into a copy of `map` on the
    /// blocking pool; the copy arrives as [`EngineNotice::Sitemap`].
    pub fn discover_sitemap(
        &self,
        map: Arc<SiteMap>,
        found: Arc<hexe_core::surface::SurfaceExtras>,
    ) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        let view = self.scope_view();
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                let mut m = SiteMap::clone(&map);
                drop(map);
                for d in &found.discovered {
                    m.discover(&d.origin, &d.path, &view);
                }
                Arc::new(m)
            })
            .await
            .map_err(|e| e.to_string());
            ui.deliver(EngineNotice::Sitemap { request, result }).await;
        });
        request
    }

    /// Puts `rows` into a copy of `map` on the blocking pool (QA-2255: live
    /// rows that waited too long for a map the UI could not write without
    /// cloning it); the copy arrives as [`EngineNotice::Sitemap`].
    pub fn replay_into_sitemap(
        &self,
        map: Arc<SiteMap>,
        rows: Vec<hexe_core::history::HistorySummary>,
        view: hexe_core::sitemap::ScopeView,
    ) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                let mut m = SiteMap::clone(&map);
                drop(map);
                for s in &rows {
                    m.insert(s, &view);
                }
                Arc::new(m)
            })
            .await
            .map_err(|e| e.to_string());
            ui.deliver(EngineNotice::Sitemap { request, result }).await;
        });
        request
    }

    /// Reads a scope file to import (TOML or scope-export JSON, `~` expanded) on
    /// the blocking pool; it arrives as [`EngineNotice::ScopeImported`].
    pub fn import_scope(&self, path: String) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let path = scope_file::expand_home(&path);
            let result = tokio::task::spawn_blocking(move || scope_file::import(&path))
                .await
                .unwrap_or_else(|e| Err(scope_file::FileError::Io(e.to_string())))
                .map(Box::new);
            ui.deliver(EngineNotice::ScopeImported { request, result })
                .await;
        });
        request
    }

    /// Writes `scope` to a new file (format by extension, `~` expanded) on
    /// the blocking pool; the outcome arrives as
    /// [`EngineNotice::ScopeExported`].
    pub fn export_scope(&self, path: String, scope: Scope) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let path = scope_file::expand_home(&path);
            let result = tokio::task::spawn_blocking(move || {
                scope_file::export(&path, &scope).map(|_| path)
            })
            .await
            .unwrap_or_else(|e| Err(scope_file::FileError::Io(e.to_string())));
            ui.deliver(EngineNotice::ScopeExported { request, result })
                .await;
        });
        request
    }

    /// Runs a Transmuter job (transform chain, smart decode, JWT detection)
    /// on the blocking pool; the result arrives as
    /// [`EngineNotice::Transmuted`] with the returned id.
    pub fn transmute(&self, job: transmute::TransmuteJob) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || job.run())
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            ui.deliver(EngineNotice::Transmuted { request, result })
                .await;
        });
        request
    }

    /// Runs a Scry job (word or byte diff of two items) on the
    /// blocking pool; the result arrives as [`EngineNotice::Compared`] with
    /// the returned id. One job runs at a time; a job superseded by a newer
    /// one before its turn never runs, one superseded while it runs is
    /// cancelled, and neither gets an answer ([`compare::CompareGate`]).
    pub fn compare(&self, job: compare::CompareJob) -> RequestId {
        self.compare_in(Arc::clone(&self.inner.compares), job)
    }

    /// [`EngineHandle::compare`] for the Scry overlay, in a lane of its own
    /// (a Scry comparison never supersedes the Scry tab's).
    pub fn compare_scry(&self, job: compare::CompareJob) -> RequestId {
        self.compare_in(Arc::clone(&self.inner.scry_compares), job)
    }

    /// Cancels the Scry lane's running or waiting comparison (the overlay
    /// closed; nobody reads the answer): a fresh request supersedes it.
    pub fn cancel_scry_compare(&self) {
        let request = self.next_request();
        let _ = self.inner.scry_compares.issue(request);
    }

    /// Runs `job` through `gate` (see [`EngineHandle::compare`]).
    fn compare_in(&self, gate: Arc<compare::CompareGate>, job: compare::CompareJob) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        let cancel = gate.issue(request);
        tokio::spawn(async move {
            // One job at a time; one superseded while it waited never runs
            // (Scry drops its answer anyway).
            let Some(_turn) = gate.turn().await else {
                return;
            };
            if !gate.is_latest(request) {
                return;
            }
            let run = move || job.run_cancellable(&cancel);
            let result = match tokio::task::spawn_blocking(run).await {
                // Superseded while it ran: Scry wants the newer answer.
                Ok(Err(hexe_core::compare::CompareError::Cancelled)) => return,
                Ok(Ok(c)) => Ok(Box::new(c)),
                Ok(Err(e)) => Err(e.to_string()),
                Err(e) => Err(format!("scry job failed: {e}")),
            };
            ui.deliver(EngineNotice::Compared { request, result }).await;
        });
        request
    }

    /// Renders a response (R2) through the render service: decode,
    /// classify, resolve the renderer, render with a hard timeout, cache.
    /// The result arrives as [`EngineNotice::Rendered`] with the returned
    /// id. At most [`render::MAX_RUNNING`] run at once; a request
    /// cancelled with [`EngineHandle::cancel_render`] stops (or never
    /// starts) and gets no answer.
    pub fn render(&self, req: hexe_core::render::RenderRequest) -> RequestId {
        let request = self.next_request();
        let inner = Arc::clone(&self.inner);
        let token = inner.render.start(request);
        tokio::spawn(async move {
            let jobs = &inner.render;
            let Some(_slot) = jobs.slot(&token).await else {
                jobs.finish(request);
                return;
            };
            let service = Arc::clone(&jobs.service);
            let result = service.render(req, token.clone()).await;
            jobs.finish(request);
            if token.is_cancelled() {
                return;
            }
            inner
                .ui
                .deliver(EngineNotice::Rendered { request, result })
                .await;
        });
        request
    }

    /// Cancels render `request` (the pane moved on); no answer follows.
    pub fn cancel_render(&self, request: RequestId) {
        self.inner.render.cancel(request);
    }

    /// Applies `[render]` settings and the terminal's graphics to the
    /// render service; when anything changed its cache is emptied (the
    /// caller re-renders what is shown). Returns whether it changed.
    pub fn configure_render(
        &self,
        settings: hexe_core::render::RenderSettings,
        env: hexe_core::render::RenderEnv,
    ) -> bool {
        // R10: a project that opted into `history+live-in-scope` gets the
        // scoped live client attached to its image source (GET only, no
        // credentials, caps, redirects re-checked per hop, in-scope only);
        // any other policy keeps the history-only source with no client, so
        // it never fetches. The source is rebuilt from the live scope so it
        // tracks scope changes.
        let client = render::live_client(settings.chromium.images, self.inner.client.clone());
        self.inner.render.set_image_source(
            self.inner.history.clone(),
            self.inner.scope.clone(),
            client,
        );
        self.inner.render.service.configure(settings, env)
    }

    /// The render service (tests: settings and cache usage).
    #[cfg(test)]
    pub fn render_service(&self) -> &hexe_core::render::RenderService {
        &self.inner.render.service
    }

    /// Test gate (QA-ST5-01): hold a render slot so a request waits for
    /// one; dropping the permit releases it.
    #[cfg(test)]
    pub async fn hold_render_slot(&self) -> tokio::sync::SemaphorePermit<'_> {
        self.inner.render.hold_slot().await
    }

    /// Writes `[render.renderer] <category> = "<choice>"` into the config
    /// file at `path` off the UI thread ("Save as default", R2); answers
    /// with [`EngineNotice::RenderDefaultSaved`].
    pub fn save_render_default(
        &self,
        path: PathBuf,
        category: hexe_core::render::Category,
        choice: hexe_core::render::Choice,
    ) -> RequestId {
        let request = self.next_request();
        self.inner
            .config_writer
            .push(config_writer::WriteJob::RenderDefault {
                request,
                path,
                category,
                choice,
            });
        request
    }

    /// Queues a `[layout.*]` write (resizable split panes; PL2 every view
    /// of `tool_id` at once) on the one config write queue, off the UI
    /// thread, keeping comments and every other key; answers with
    /// [`EngineNotice::LayoutSaved`].
    pub fn save_layout(
        &self,
        path: PathBuf,
        tool_id: String,
        edits: Vec<crate::config::edit::LayoutEdit>,
    ) {
        self.inner
            .config_writer
            .push(config_writer::WriteJob::Layout {
                path,
                tool_id,
                edits,
            });
    }

    /// Queues a Settings edit of the `config.toml` in `dir` on the one
    /// config write queue (J5, `settings.md` §6.2): checked against what
    /// the UI saw, dry-run through the loader, written atomically off the
    /// UI thread; answers with [`EngineNotice::SettingsSaved`].
    pub fn save_settings(
        &self,
        dir: PathBuf,
        edit: crate::config::edit::SettingsEdit,
    ) -> RequestId {
        let request = self.next_request();
        self.inner
            .config_writer
            .push(config_writer::WriteJob::Settings { request, dir, edit });
        request
    }

    /// Reads and loads the config files in `dir` off the UI thread (the
    /// reload Settings asks for after a write, §6.2 step 5, and the text
    /// of a file whose reload failed, §8); answers with
    /// [`EngineNotice::ConfigLoaded`].
    pub fn reload_config(&self, dir: PathBuf) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let joined =
                tokio::task::spawn_blocking(move || match crate::config::Sources::read(&dir) {
                    Ok(sources) => {
                        let result = crate::config::from_sources(&dir, &sources).map(Arc::new);
                        (Some(sources), result)
                    }
                    Err(e) => (None, Err(e)),
                })
                .await;
            let (sources, result) = joined.unwrap_or_else(|e| {
                (
                    None,
                    Err(crate::config::ConfigError::Io {
                        path: PathBuf::from(crate::config::CONFIG_FILE),
                        message: e.to_string(),
                    }),
                )
            });
            ui.deliver(EngineNotice::ConfigLoaded {
                request,
                sources,
                result,
            })
            .await;
        });
        request
    }

    /// Looks at what is at `path` (as written in a setting; `~` expanded)
    /// off the UI thread, since a network mount can block (J5 §4.5);
    /// answers with [`EngineNotice::PathStat`].
    pub fn stat_path(&self, path: String) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let full = scope_file::expand_home(path.trim());
            let kind = tokio::task::spawn_blocking(move || match std::fs::metadata(&full) {
                Ok(m) if m.is_dir() => PathKind::Dir,
                Ok(m) if m.is_file() => PathKind::File,
                Ok(_) => PathKind::Other,
                Err(_) => PathKind::Missing,
            })
            .await
            .unwrap_or(PathKind::Missing);
            ui.deliver(EngineNotice::PathStat {
                request,
                path,
                kind,
            })
            .await;
        });
        request
    }

    /// Writes `part` of `message` to the typed path (playtest E7) on the
    /// blocking pool; answers with [`EngineNotice::FileSaved`]. An existing
    /// file is replaced only with `overwrite`.
    pub fn save_part(
        &self,
        typed: String,
        name: String,
        message: HttpMessage,
        part: hexe_core::http::save::SavePart,
        overwrite: bool,
    ) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                crate::app::save_file::write(&typed, &name, &message, part, overwrite)
            })
            .await
            .unwrap_or_else(|e| Err(crate::app::save_file::SaveError::Failed(e.to_string())));
            ui.deliver(EngineNotice::FileSaved { request, result })
                .await;
        });
        request
    }

    /// Builds the decoded view of `msg` (playtest E6: head as received,
    /// body with its codings undone, bounded) on the blocking pool;
    /// answers with [`EngineNotice::DecodedView`].
    pub fn decode_view(&self, msg: HttpMessage) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let view = tokio::task::spawn_blocking(move || {
                hexe_core::http::decode::decoded_view(&msg, &crate::tools::decoded::limits())
            })
            .await
            .ok()
            .map(Box::new);
            ui.deliver(EngineNotice::DecodedView { request, view })
                .await;
        });
        request
    }

    /// Searches a snapshot of the Recast tabs for `needle` (F7) on the
    /// blocking pool, never on the UI thread (rule 5): tab names, hosts,
    /// paths, statuses, every attempt's request and response, and the
    /// responses kept by reference in the history store. Hits stream back
    /// as [`EngineNotice::RecastSearch`] batches with the returned id; a
    /// newer search stops this one.
    pub fn search_recast(
        &self,
        corpus: hexe_core::recast::search::Corpus,
        needle: String,
    ) -> RequestId {
        use hexe_core::recast::search;
        let request = self.next_request();
        self.inner.recast_search.store(request, Ordering::Relaxed);
        let inner = Arc::clone(&self.inner);
        let rt = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let live = || inner.recast_search.load(Ordering::Relaxed) == request;
            let send = |hits: Vec<search::TabHits>, done: bool| {
                rt.block_on(inner.ui.deliver(EngineNotice::RecastSearch {
                    request,
                    hits,
                    done,
                }));
            };
            let Some(needle) = search::Needle::new(&needle) else {
                send(Vec::new(), true);
                return;
            };
            let store = inner.history.clone();
            let mut fetch = |row: i64| {
                let store = store.as_ref()?;
                let record = rt
                    .block_on(store.get(hexe_core::history::HistoryId(row)))
                    .ok()
                    .flatten()?;
                record.response.map(|m| m.raw().clone())
            };
            // Hits leave in small batches, so the first rows show while
            // the rest is scanned and a big set is not one notice per tab.
            let mut batch: Vec<search::TabHits> = Vec::new();
            let end = search::search(&corpus, &needle, &mut fetch, &|| !live(), &mut |hits| {
                batch.push(hits);
                if batch.len() >= RECAST_SEARCH_BATCH {
                    send(std::mem::take(&mut batch), false);
                }
            });
            if end == search::SearchEnd::Done && live() {
                send(batch, true);
            }
        });
        request
    }

    /// Scales and encodes a picture for the Render view off the UI thread
    /// (R3; blocking pool); answers with [`EngineNotice::ImageEncoded`].
    pub fn encode_image(
        &self,
        key: crate::render_view::image::ImageKey,
        source: crate::render_view::image::ImageRef,
    ) {
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                // Run 5, R5-6: where a refit's time goes (debug log).
                let started = std::time::Instant::now();
                let enc = source
                    .page()
                    .map(|page| Arc::new(crate::render_view::image::encode(page, &key)));
                tracing::debug!(
                    target: "hexe::render",
                    cols = key.cols,
                    rows = key.rows,
                    protocol = key.mode.protocol.key(),
                    bytes = enc.as_ref().and_then(|e| e.escape.as_ref()).map_or(0, Vec::len),
                    ms = started.elapsed().as_millis(),
                    "picture encoded"
                );
                enc
            })
            .await
            .ok()
            .flatten();
            ui.deliver(EngineNotice::ImageEncoded { key, result }).await;
        });
    }

    /// Cuts `part` off the encoding `enc` on tokio's blocking pool
    /// (renderer audit run 4, R4-1: a large Sixel / iTerm2 stand-in);
    /// answers with [`EngineNotice::ImageCut`].
    pub fn cut_image(
        &self,
        part: crate::render_view::image::PartKey,
        enc: Arc<crate::render_view::image::Encoded>,
    ) {
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let result =
                tokio::task::spawn_blocking(move || crate::render_view::image::cut(&enc, &part))
                    .await
                    .ok()
                    .flatten()
                    .map(Arc::new);
            ui.deliver(EngineNotice::ImageCut { part, result }).await;
        });
    }

    /// Writes `[render] image_backend` and `protocol` into the config file
    /// at `path` off the UI thread (R3 "Save image settings as default");
    /// answers with [`EngineNotice::ImageDefaultsSaved`].
    pub fn save_image_defaults(&self, path: PathBuf, backend: String, protocol: String) {
        self.inner
            .config_writer
            .push(config_writer::WriteJob::ImageDefaults {
                path,
                backend,
                protocol,
            });
    }

    /// Findings (V1): request-id calls answered by
    /// [`EngineNotice::Findings`]; changes arrive as
    /// [`EngineNotice::FindingsChanged`].
    pub fn findings(&self) -> findings::FindingsApi<'_> {
        findings::FindingsApi::new(self)
    }

    /// Assets (S1): nmap imports, hosts and services; request-id calls
    /// answered by [`EngineNotice::Assets`].
    pub fn assets(&self) -> assets::AssetsApi<'_> {
        assets::AssetsApi::new(self)
    }

    /// Map sources (MAP-SRC): what tools listed on a host's shares, read
    /// from the store, and the confirmed way to list one more folder or
    /// download one file; request-id calls answered by
    /// [`EngineNotice::Rtree`].
    pub fn rtree(&self) -> rtree::RtreeApi<'_> {
        rtree::RtreeApi::new(self)
    }

    /// Service actions (S3): the "Run ▸" rows of a service, vetted
    /// commands and "don't ask again"; request-id calls answered by
    /// [`EngineNotice::Actions`].
    pub fn actions(&self) -> actions::ActionsApi<'_> {
        actions::ActionsApi::new(self)
    }

    /// Jobs (S4): external tools run in the background, persisted in the
    /// project; request-id calls answered by [`EngineNotice::Jobs`], live
    /// rows and output as [`EngineNotice::JobChanged`] /
    /// [`EngineNotice::JobOutput`].
    pub fn jobs(&self) -> jobs::JobsApi<'_> {
        jobs::JobsApi::new(self)
    }

    /// Plugins (I2): load / list / enable / disable / unload; request-id
    /// calls answered by [`EngineNotice::Plugins`], fault-driven refreshes
    /// as [`EngineNotice::PluginsChanged`].
    pub fn plugins(&self) -> plugins::PluginsApi<'_> {
        plugins::PluginsApi::new(self)
    }

    /// Plugin views (TV3): asks for a view's current model, answered by
    /// [`EngineNotice::PluginView`]; the set of views arrives unasked as
    /// [`EngineNotice::PluginViews`].
    pub fn plugin_views(&self) -> plugin_views::ViewsApi<'_> {
        plugin_views::ViewsApi::new(self)
    }

    /// Plugin commands (PC3): run one on its plugin's worker.
    pub fn plugin_commands(&self) -> plugin_commands::CommandsApi<'_> {
        plugin_commands::CommandsApi::new(self)
    }

    /// Plugin settings, secrets and stored data (PC2).
    pub fn plugin_settings(&self) -> plugin_settings::PluginSettingsApi<'_> {
        plugin_settings::PluginSettingsApi::new(self)
    }

    /// The shared plugin registry (I2), for the UI's context-menu build to
    /// collect [`ContextMenuContributor`](hexe_core::plugin::ContextMenuContributor)
    /// items. Cheap to clone; hooks run contained.
    pub fn plugin_registry(&self) -> hexe_core::plugin::PluginRegistry {
        self.inner.plugins.registry()
    }

    /// The live operation registry (TX-T10): the built-in operations plus
    /// those of every enabled plugin, updated as plugins load, unload,
    /// reload or are turned off. Cheap to clone.
    pub fn ops(&self) -> hexe_core::ops::OpRegistry {
        self.inner.plugins.registry().operations()
    }

    /// Credentials (S6): the project's references, secrets in the OS
    /// keychain; request-id calls answered by [`EngineNotice::Creds`].
    pub fn creds(&self) -> creds::CredsApi<'_> {
        creds::CredsApi::new(self)
    }

    /// The history store, unless it could not be opened at all.
    #[allow(dead_code)] // first used by the history table (B7)
    pub fn history(&self) -> Option<&HistoryStore> {
        self.inner.history.as_ref()
    }

    /// The upstream client (Recast, Ritual), unless TLS setup failed.
    #[allow(dead_code)] // first used by Recast (D2)
    pub fn client(&self) -> Option<&Client> {
        self.inner.client.as_ref()
    }

    /// The Recast engine (sends on the shared client, records to
    /// history, reports as [`EngineNotice::Recast`]), unless the client
    /// could not be set up.
    pub fn recast(&self) -> Option<&RecastEngine> {
        self.inner.recast.as_ref()
    }

    fn next_request(&self) -> RequestId {
        self.inner.next_request.fetch_add(1, Ordering::Relaxed)
    }

    /// Runs `query` on a spawned task; the rows arrive as
    /// [`EngineNotice::HistoryPage`] with the returned id, with the tally
    /// of the query's filters (and the position of row `at`) read in the
    /// same snapshot.
    pub fn query_history(&self, query: HistoryQuery, at: Option<HistoryCursor>) -> RequestId {
        let request = self.next_request();
        let store = self.inner.history.clone();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let (result, tally) = match store {
                Some(s) => match s.query_seq(query, at).await {
                    Ok((rows, tally)) => (Ok(rows), Some(tally)),
                    Err(e) => (Err(e.to_string()), None),
                },
                None => (Err("history is not available".to_owned()), None),
            };
            ui.deliver(EngineNotice::HistoryPage {
                request,
                result,
                tally,
            })
            .await;
        });
        request
    }

    /// Loads row `id` with its bodies on a spawned task; it arrives as
    /// [`EngineNotice::HistoryRecord`] with the returned id.
    pub fn load_history(&self, id: HistoryId) -> RequestId {
        let request = self.next_request();
        let store = self.inner.history.clone();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let result = match store {
                Some(s) => s
                    .get(id)
                    .await
                    .map(|r| r.map(Box::new))
                    .map_err(|e| e.to_string()),
                None => Err("history is not available".to_owned()),
            };
            ui.deliver(EngineNotice::HistoryRecord { request, result })
                .await;
        });
        request
    }

    /// Counts the rows matching `query`'s filters (and finds row `at` among
    /// them) on a spawned task; the tally arrives as
    /// [`EngineNotice::HistoryCount`] with the returned id.
    pub fn count_history(&self, query: HistoryQuery, at: Option<HistoryCursor>) -> RequestId {
        let request = self.next_request();
        let store = self.inner.history.clone();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let result = match store {
                Some(s) => s.tally_matching(query, at).await.map_err(|e| e.to_string()),
                None => Err("history is not available".to_owned()),
            };
            ui.deliver(EngineNotice::HistoryCount { request, result })
                .await;
        });
        request
    }

    /// Reads the facets of the rows matching `query` (filters and sort; at
    /// most [`hexe_core::history::FACET_SCAN_CAP`] rows) on a spawned task;
    /// they arrive as [`EngineNotice::HistoryFacets`] with the returned id.
    /// `slot` names the asking table: a new request for it cancels its pass
    /// still running (QA-1666), whose answer is then an error.
    pub fn history_facets(&self, slot: u64, query: HistoryQuery) -> RequestId {
        let request = self.next_request();
        let store = self.inner.history.clone();
        let ui = self.inner.ui.clone();
        let inner = Arc::clone(&self.inner);
        let cancel = inner.facet_passes.begin(slot);
        tokio::spawn(async move {
            let result = match store {
                Some(s) => s
                    .facets_cancellable(query, hexe_core::history::FACET_SCAN_CAP, cancel.clone())
                    .await
                    .map(std::sync::Arc::new)
                    .map_err(|e| e.to_string()),
                None => Err("history is not available".to_owned()),
            };
            inner.facet_passes.end(slot, &cancel);
            ui.deliver(EngineNotice::HistoryFacets { request, result })
                .await;
        });
        request
    }

    /// Runs a WebSocket history query on a spawned task; the rows arrive
    /// as [`EngineNotice::WsPage`] with the returned id.
    pub fn query_ws(&self, query: WsQuery) -> RequestId {
        let request = self.next_request();
        let store = self.inner.history.clone();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let result = match store {
                Some(s) => s.ws_query(query).await.map_err(|e| e.to_string()),
                None => Err("history is not available".to_owned()),
            };
            ui.deliver(EngineNotice::WsPage { request, result }).await;
        });
        request
    }

    /// Loads one WebSocket message with its bytes on a spawned task; it
    /// arrives as [`EngineNotice::WsRecord`] with the returned id.
    pub fn load_ws(&self, id: WsMessageId) -> RequestId {
        let request = self.next_request();
        let store = self.inner.history.clone();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let result = match store {
                Some(s) => s
                    .ws_get(id)
                    .await
                    .map(|r| r.map(Box::new))
                    .map_err(|e| e.to_string()),
                None => Err("history is not available".to_owned()),
            };
            ui.deliver(EngineNotice::WsRecord { request, result }).await;
        });
        request
    }

    /// Sets or clears row `id`'s highlight on a spawned task. Failures are
    /// logged and reported as an [`EngineNotice::Error`].
    pub fn set_history_highlight(&self, id: HistoryId, highlight: Option<Highlight>) {
        let store = self.inner.history.clone();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            if let Some(s) = store {
                if let Err(e) = s.set_highlight(id, highlight).await {
                    report_history_error(&ui, "highlight not saved", &e).await;
                }
            }
        });
    }

    /// Sets (or with `None`, clears) row `id`'s comment on a spawned task.
    pub fn set_history_comment(&self, id: HistoryId, comment: Option<String>) {
        let store = self.inner.history.clone();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            if let Some(s) = store {
                if let Err(e) = s.set_comment(id, comment).await {
                    report_history_error(&ui, "comment not saved", &e).await;
                }
            }
        });
    }

    /// Deletes rows on a spawned task; the fan-out then sends
    /// [`EngineNotice::HistoryChanged`].
    pub fn delete_history(&self, ids: Vec<HistoryId>) {
        let store = self.inner.history.clone();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            if let Some(s) = store {
                if let Err(e) = s.delete(ids).await {
                    report_history_error(&ui, "rows not deleted", &e).await;
                }
            }
        });
    }

    /// A fresh Oracle payload (synchronous: ids are generated
    /// locally; K6 inserts it at the cursor). It is recorded in the
    /// project's payload list in the background.
    #[allow(dead_code)] // first used by K6 (insert payload)
    pub fn oast_generate_payload(&self, custom: Option<&str>) -> Result<Payload, OastError> {
        self.oast_generate_payload_noted(custom, None)
    }

    /// [`EngineHandle::oast_generate_payload`] with a note on where the
    /// payload goes (`Recast #3`), shown in the payload list.
    pub fn oast_generate_payload_noted(
        &self,
        custom: Option<&str>,
        note: Option<String>,
    ) -> Result<Payload, OastError> {
        match self.inner.oast.handle() {
            Some(h) => h.generate_payload(custom, PayloadOptions::default(), note),
            None if self.inner.oast.options.is_none() => Err(OastError::Disabled),
            None => Err(OastError::Unreachable(
                "the oracle client is not running".into(),
            )),
        }
    }

    /// Polls the Oracle server now. Without a running client the UI
    /// is told why.
    pub fn oast_poll_now(&self) {
        match self.inner.oast.handle() {
            Some(h) => h.poll_now(),
            None => {
                let ui = self.inner.ui.clone();
                let text = match self.inner.oast.health() {
                    OastHealth::Off => OAST_OFF,
                    _ => "Oracle is not running · see log",
                };
                tokio::spawn(async move {
                    ui.deliver(EngineNotice::Message(text.to_owned())).await;
                });
            }
        }
    }

    /// Replaces the Oracle client on a spawned task: with a running
    /// poller, its client is drained and deregistered; without one (the
    /// saved client did not match), the saved state is set aside as a
    /// backup and a new client started. The outcome arrives as notices.
    pub fn oast_reset_client(&self) {
        let inner = self.inner.clone();
        tokio::spawn(async move { reset_oast(&inner).await });
    }

    /// The Oracle health now ([`OastHealth::Off`] when not configured).
    #[allow(dead_code)] // the status bar follows notices; K5's header reads this
    pub fn oast_status(&self) -> OastHealth {
        self.inner.oast.health()
    }

    /// Runs `query` over the stored interactions on a spawned task; the
    /// rows arrive as [`EngineNotice::OastPage`] with the returned id.
    #[allow(dead_code)] // first used by the Oracle tab (K5)
    pub fn query_oast(&self, query: OastQuery) -> RequestId {
        let request = self.next_request();
        let store = self.inner.oast.store();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let result = match store {
                Some(s) => s
                    .query(query)
                    .await
                    .map(|rows| rows.iter().map(|r| r.summary()).collect())
                    .map_err(|e| e.to_string()),
                None => Err(NO_OAST.to_owned()),
            };
            ui.deliver(EngineNotice::OastPage { request, result }).await;
        });
        request
    }

    /// Counts the interactions matching `query`'s filters; the number
    /// arrives as [`EngineNotice::OastCount`].
    #[allow(dead_code)] // first used by the Oracle tab (K5)
    pub fn count_oast(&self, query: OastQuery) -> RequestId {
        let request = self.next_request();
        let store = self.inner.oast.store();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let result = match store {
                Some(s) => s.count(query).await.map_err(|e| e.to_string()),
                None => Err(NO_OAST.to_owned()),
            };
            ui.deliver(EngineNotice::OastCount { request, result })
                .await;
        });
        request
    }

    /// Loads interaction `seq` with its details; it arrives as
    /// [`EngineNotice::OastRecord`].
    #[allow(dead_code)] // first used by the Oracle tab (K5)
    pub fn load_oast(&self, seq: OastSeq) -> RequestId {
        let request = self.next_request();
        let store = self.inner.oast.store();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let result = match store {
                Some(s) => s
                    .get(seq)
                    .await
                    .map(|r| r.map(Box::new))
                    .map_err(|e| e.to_string()),
                None => Err(NO_OAST.to_owned()),
            };
            ui.deliver(EngineNotice::OastRecord { request, result })
                .await;
        });
        request
    }

    /// Lists generated payloads with their hit counts (newest first;
    /// `limit` 0 = a default page); they arrive as
    /// `EngineNotice::OastPayloads`. The Signals view reads its own snapshot
    /// instead; tests look at the store with this.
    #[cfg(test)]
    pub fn oast_payloads(&self, offset: usize, limit: usize) -> RequestId {
        let request = self.next_request();
        let store = self.inner.oast.store();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let result = match store {
                Some(s) => s
                    .payload_summaries(offset, limit)
                    .await
                    .map_err(|e| e.to_string()),
                None => Err(NO_OAST.to_owned()),
            };
            ui.deliver(EngineNotice::OastPayloads { request, result })
                .await;
        });
        request
    }

    /// Sets (or with `None`, clears) payload `id`'s note on a spawned task
    /// (E2); a failure is logged and toasted.
    pub fn oast_set_note(&self, id: PayloadId, note: Option<String>) {
        let store = self.inner.oast.store();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let Some(store) = store else {
                ui.deliver(EngineNotice::Message(OAST_OFF.to_owned())).await;
                return;
            };
            if let Err(e) = store.set_payload_note(id, note).await {
                tracing::warn!(target: "hexe::oast", error = %e, "payload note not saved");
                ui.deliver(EngineNotice::Error("Note not saved · see log".to_owned()))
                    .await;
            }
        });
    }

    /// The user's answer to Oracle question `id`
    /// ([`EngineNotice::OastConsent`]): a yes is recorded on this machine
    /// and Oracle goes on (or asks the next question); a no keeps it off
    /// for this session. Ignored when `id` is not the open question.
    pub fn oast_consent(&self, id: u64, answer: OastAnswer) {
        let inner = self.inner.clone();
        tokio::spawn(async move { answer_consent(&inner, id, answer).await });
    }

    /// Asks again what the user answered with a no (or starts, when nothing
    /// is left to ask). Does nothing unless Oracle is off and configured.
    pub fn oast_ask_again(&self) {
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let slot = &inner.oast;
            let _turn = slot.provider_turn.lock().await;
            if slot.awaiting() || slot.handle().is_some() || slot.health() != OastHealth::Off {
                return;
            }
            start_oast(&inner).await;
        });
    }

    /// The Recast tabs saved in the project, once: the Recast tool
    /// takes them when the engine attaches (V0).
    pub fn take_restored_recast(&self) -> Option<hexe_core::recast::RecastSet> {
        self.inner.recast_store.take_restored()
    }

    /// Saves a snapshot of the Recast tabs to the project in the
    /// background (the newest queued one wins; unchanged bytes are not
    /// rewritten). Ignored when the session does not persist them.
    pub fn save_recast(&self, set: hexe_core::recast::RecastSet) {
        self.inner.recast_store.save(set);
    }

    /// Whether Recast tabs are saved to the project this session.
    #[allow(dead_code)] // tests; the Recast tool saves regardless
    pub fn persists_recast(&self) -> bool {
        self.inner.recast_store.persists()
    }

    /// Checks on the blocking pool whether hexe could switch to the
    /// project `check` names (exists or not as asked, a hexe project, not
    /// open elsewhere), creating nothing; the answer arrives as
    /// [`EngineNotice::ProjectChecked`].
    pub fn check_project(&self, check: ProjectCheck) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let path = check.path.clone();
            let result = tokio::task::spawn_blocking(move || {
                hexe_core::project::preflight(&check.path, check.mode, check.parent_made_on_open)
                    .map_err(|e| ProjectRefusal::from_error(&check.path, &e))
            })
            .await
            .unwrap_or_else(|e| {
                Err(ProjectRefusal::Other {
                    path,
                    reason: e.to_string(),
                })
            });
            ui.deliver(EngineNotice::ProjectChecked { request, result })
                .await;
        });
        request
    }

    /// Stops the proxy if it runs and starts it again (loading the CA first
    /// if that failed before). Progress arrives as
    /// [`EngineNotice::Listener`].
    #[cfg(test)] // the app restarts on the configured address
    pub fn restart_proxy(&self) {
        self.restart_proxy_on(None);
    }

    /// [`Self::restart_proxy`] on `listen` when given: `[proxy] listen` as
    /// it is now, so a port changed in Settings (the way out of "port in
    /// use") applies without restarting hexe (QA-CQ4-T2). The example
    /// project keeps its own address.
    pub fn restart_proxy_on(&self, listen: Option<SocketAddr>) {
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let mut slot = inner.proxy.lock().await;
            if listen.is_some() {
                slot.listen = listen;
            }
            if let Some(old) = slot.running.take() {
                old.shutdown().await;
            }
            start_proxy(&inner, &mut slot).await;
        });
    }
}

/// The running engine; owned by the event loop, which shuts it down.
#[derive(Debug)]
pub struct Engine {
    handle: EngineHandle,
    fanout: Option<(oneshot::Sender<()>, JoinHandle<FanoutStats>)>,
    recorder: Option<HistoryRecorder>,
}

/// What [`Engine::shutdown`] got done.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShutdownReport {
    /// Intercepted items still parked when shutdown began (dropped: their
    /// clients are disconnected, nothing is forwarded).
    pub parked: usize,
    /// Recorder counters, if it finished in time.
    pub recorder: Option<RecorderStats>,
    /// Steps that did not finish within the bound.
    pub cut_off: Vec<&'static str>,
    /// Text on findings the project did not take, and where it is.
    pub unsaved: Option<findings_keep::Unsaved>,
    /// UI channel counters over the whole session.
    pub notices: NoticeStats,
}

impl Engine {
    /// Starts everything. Problems are reported on `ui` (a stopped
    /// listener, warnings) and logged, and the engine runs with what it
    /// has; the only error is intercept rules that do not compile even when
    /// empty, which would be a core bug. The app starts with
    /// [`Engine::start_with`] (its passive config); tests use this. It is
    /// bounded ([`Engine::start_bounded`]): every test rig's start fails
    /// loudly instead of hanging the run (QA-2721).
    #[cfg(test)]
    pub async fn start(
        options: EngineOptions,
        ui: NoticeTx,
    ) -> Result<Engine, hexe_core::intercept::RuleError> {
        Self::start_bounded(options, ui, PassiveConfig::default()).await
    }

    /// [`Engine::start_with`] for a test rig: a start that has not
    /// returned within the shared bound panics with what stalled
    /// (`testkit::engine::bounded_start`). A rig reads no notice until
    /// its engine is started, so a start waiting for room on the rig's
    /// channel would otherwise wait for good.
    #[cfg(test)]
    pub async fn start_bounded(
        options: EngineOptions,
        ui: NoticeTx,
        passive_config: PassiveConfig,
    ) -> Result<Engine, hexe_core::intercept::RuleError> {
        crate::testkit::engine::bounded_start(Self::start_with(options, ui, passive_config)).await
    }

    /// [`start`](Self::start) with `[scanner] passive` / `trusted_origins`
    /// applied before the passive runner joins the history observer chain
    /// (SC2), so a row recorded at start is never judged under the
    /// defaults.
    pub async fn start_with(
        mut options: EngineOptions,
        ui: NoticeTx,
        passive_config: PassiveConfig,
    ) -> Result<Engine, hexe_core::intercept::RuleError> {
        let (events, input) = mpsc::unbounded_channel();

        // The example project (Q7): what could leave the machine is off
        // before anything starts, and the shop runs before any client is
        // built (the policy names its address).
        let example_stop = example::CancellationToken::new();
        let example = options.example.clone().map(|ex| {
            example::force_options(&mut options);
            let mut slot = example::ExampleSlot::start(ex, &example_stop);
            if slot.options.full {
                let (backend, oracle) = engagement::oracle();
                slot.oracle = Some(backend);
                options.oracle = Some(oracle);
            }
            Arc::new(slot)
        });
        if let (Some(_), Some(dir)) = (&example, options.recipes_dir.clone()) {
            example::seed_recipes(dir).await;
        }

        // History: the project file, else memory. Its warning goes out
        // last (QA-PS3-2): the other start-up warnings would replace it.
        let (history, history_warning) = open_history(options.paths.as_ref(), &ui).await;
        // From here on the project folder exists: a later write must never
        // build it again once it is renamed or removed (CQ-1).
        let project_guard = options
            .paths
            .as_ref()
            .filter(|p| p.project_dir.is_dir())
            .map(|p| {
                let ui = ui.clone();
                hexe_core::project::fsutil::guard_open_project(&p.project_dir, move |root| {
                    tracing::error!(path = %root.display(), "project folder is gone");
                    ui.offer(EngineNotice::ProjectGone(project_gone_text(root)));
                })
            });

        // Hooks: ScopeHooks → InterceptController → PassThrough.
        let scope = SharedScope::new(match &example {
            // The shop's origin, as bound, and nothing else.
            Some(slot) => slot.scope(),
            None => load_scope(options.paths.as_ref(), &ui).await,
        });
        if let Some(store) = &history {
            store.set_scope(scope.clone(), true);
        }
        let config = InterceptConfig {
            enabled: options.intercept_on_start,
            ..InterceptConfig::default()
        };
        let controller =
            match InterceptController::new(config.clone(), Arc::new(PassThrough), events.clone()) {
                Ok(c) => c,
                Err(e) => {
                    tracing::error!(error = %e, "default intercept rules do not compile");
                    let fallback = InterceptConfig {
                        rules: InterceptRules::match_all(),
                        ..config
                    };
                    InterceptController::new(fallback, Arc::new(PassThrough), events.clone())?
                }
            }
            .with_scope(Arc::new(EmptyMeansEverything(scope.clone())));
        let intercept = controller.handle();
        let intercept_hooks: Arc<dyn ProxyHooks> = Arc::new(controller);
        let hooks: Arc<dyn ProxyHooks> =
            Arc::new(ScopeHooks::new(intercept_hooks.clone(), scope.clone()));

        // It hears of requests on their way from every client below.
        let planted = hexe_core::oast::planted::PlantedRecorder::new();
        let watch = hexe_core::net::SendWatch::new(Arc::new(planted.clone()));
        let client = match Client::new(client_config_for(&options, example.as_deref(), &planted)) {
            Ok(c) => Some(c),
            Err(e) => {
                tracing::error!(error = %e, "upstream client setup failed");
                None
            }
        };

        // Recorder and fan-out before the proxy, so no event is missed.
        let (recorder, feed, record_tx) = match &history {
            Some(store) => {
                let (tx, rx) = mpsc::unbounded_channel();
                let (rec, feed) = HistoryRecorder::spawn(store.clone(), rx);
                let feed = fanout::HistoryFeed {
                    store: store.clone(),
                    events: feed,
                };
                (Some(rec), Some(feed), Some(tx))
            }
            None => (None, None, None),
        };
        // Plugins (I2): the host over a shared registry; the fan-out gets a
        // dispatcher that runs hooks off the UI thread and off the proxy path.
        // PC6: the grants live in the state dir (`--data-dir`).
        let plugins = plugins::PluginsSlot::with_state(
            options.plugins_dir.clone(),
            options.data_dir.as_deref(),
        );
        // TX-T10: the consumers that are not handed a registry (scanner
        // checks, Ritual, the Apprentice) read the plugins' live one. The
        // process has one engine; the unit tests start many at once, so
        // they keep the built-ins there and read each engine's own.
        #[cfg(not(test))]
        hexe_core::ops::OpRegistry::install(plugins.registry().operations());
        let plugin_dispatch = plugins::spawn_dispatch(&plugins, ui.clone());
        let passive_gate = plugin_dispatch.passive_gate();
        // TX-T10: a plugin operation's contained panic happens on a bake's
        // or a scan's thread (or the UI's, in a build): the fault is
        // settled and the rows refreshed on a thread of its own, so nothing
        // waits for the host's lock there.
        {
            let settle = plugins.fault_notifier(ui.clone());
            plugins
                .registry()
                .set_fault_waker(Some(std::sync::Arc::new(move || {
                    let settle = std::sync::Arc::clone(&settle);
                    std::thread::spawn(move || settle());
                })));
        }
        // TV3: a plugin's views are served on a thread of their own, so a
        // stuck view holds up neither the hooks nor a frame.
        // PC2: settings, keychain secrets and stores; before the views'
        // thread, which announces them.
        let plugin_settings = plugin_settings::spawn(
            &plugins,
            options.keychain.backend(),
            options.paths.as_ref().map(|p| p.project_dir.clone()),
            options.data_dir.clone(),
            &ui,
        );
        let plugin_views = plugin_views::spawn(&plugins, ui.clone());
        // PC6: autoload-on directory plugins whose files are unchanged
        // load now, on a plugin thread (never a dialog).
        plugins::spawn_autoload(&plugins, ui.clone());

        let (stop_tx, stop_rx) = oneshot::channel();
        let fan = fanout::Fanout {
            input,
            recorder: record_tx,
            history: feed,
            ui: ui.clone(),
            stop: stop_rx,
            intercept: options.intercept_on_start,
            plugins: Some(plugin_dispatch),
        };
        let fan_task = tokio::spawn(fan.run());

        // Oracle: the poller's events have their own forwarder.
        let (oast_tx, oast_rx) = mpsc::unbounded_channel();
        let health = Arc::new(StdMutex::new(OastHealth::Off));
        let poller_handle = Arc::new(RwLock::new(None));
        tokio::spawn(fanout::forward_oast(
            oast_rx,
            ui.clone(),
            health.clone(),
            poller_handle.clone(),
        ));
        let oast = OastSlot {
            options: options.oracle.clone(),
            backend: StdMutex::new(None),
            store: StdMutex::new(None),
            poller: Mutex::new(None),
            handle: poller_handle,
            health,
            events: oast_tx,
            asked: StdMutex::default(),
            consents: Arc::default(),
            opened: Arc::default(),
            provider_slot: StdMutex::new(None),
            agreed_hosts: Arc::default(),
            seen_hosts: StdMutex::default(),
            provider_turn: Mutex::new(()),
        };

        // P0.2: the variable store, filled from its two files on a
        // background task (a send before that substitutes nothing).
        let shared_vars = hexe_core::vars::SharedVars::default();
        let var_paths = vars::VarPaths {
            global: options.vars_file.clone(),
            project: options
                .paths
                .as_ref()
                .map(|p| p.project_dir.join(vars::VARS_FILE)),
            unloaded: Arc::default(),
            reloads: Arc::default(),
        };
        let var_io = Arc::new(tokio::sync::Mutex::new(()));
        tokio::spawn(vars::load(
            shared_vars.clone(),
            var_paths.clone(),
            var_io.clone(),
            ui.clone(),
            false,
        ));

        // P0.3: the hooks, filled from their two files on a background task
        // (a send before that runs none); their reports reach the UI
        // through a forwarder of their own.
        let user_hooks = hexe_core::hooks::SharedHooks::default();
        let hook_paths = user_hooks::HookPaths {
            global: options.hooks_file.clone(),
            project: options
                .paths
                .as_ref()
                .map(|p| p.project_dir.join(user_hooks::HOOKS_FILE)),
            unloaded: Arc::default(),
            reloads: Arc::default(),
            wanted: Arc::default(),
            consent: user_hooks::ConsentCx::new(options.data_dir.as_deref()),
        };
        let hook_io = Arc::new(tokio::sync::Mutex::new(()));
        // MR: the proxy's rules read the same hooks, the project scope
        // (`in_scope`) and the variables (a `host` rule's `{{name}}`).
        let proxy_rules =
            hexe_core::hooks::rules::ProxyRules::new(user_hooks.clone(), Some(scope.clone()))
                .with_vars(shared_vars.clone());
        user_hooks::spawn_reports(&user_hooks, ui.clone());
        tokio::spawn(user_hooks::load(
            user_hooks.clone(),
            hook_paths.clone(),
            hook_io.clone(),
            ui.clone(),
            false,
        ));

        // Recast: its events are forwarded to the UI by their own task.
        let recast = client.as_ref().map(|c| {
            let (tx, rx) = mpsc::unbounded_channel();
            tokio::spawn(fanout::forward_recast(rx, ui.clone()));
            let engine = RecastEngine::new(c.clone())
                .with_events(tx)
                // SCOPE-MAN: a single cast out of scope goes out only with
                // the operator's acceptance of its target.
                .with_scope(scope.clone())
                // QA-2431: untargeted variables only for in-scope targets.
                .with_vars(hexe_core::vars::UserVars::new(
                    shared_vars.clone(),
                    scope.clone(),
                ))
                .with_hooks(user_hooks.clone());
            match &history {
                Some(store) => engine.with_history(store.clone()),
                None => engine,
            }
        });

        // The full example project's made-up data (never the user's: these
        // are the example project's own files).
        let engagement_shop = example
            .as_ref()
            .filter(|s| s.options.full && s.options.seed)
            .and_then(|s| s.info().shop);
        if let Some(shop) = engagement_shop {
            let file = options.paths.as_ref().map(|p| p.recast_file.clone());
            engagement::before_stores(file, shop).await;
        }
        let recast_store = recast_store::RecastStore::open(
            options.paths.as_ref().map(|p| p.recast_file.clone()),
            &ui,
        )
        .await;

        let left_store = waiting::LeftStore::open(
            options
                .paths
                .as_ref()
                .map(|p| p.project_dir.join(hexe_core::project::left::LEFT_FILE)),
        );

        // Findings: their changes have their own forwarder.
        let findings = findings::open_findings(options.paths.as_ref(), &ui).await;
        if let Some(store) = &findings {
            tokio::spawn(findings::forward_findings(store.clone(), ui.clone()));
        }

        let assets = assets::open_assets(options.paths.as_ref(), &ui).await;
        if let (Some(store), Some(shop)) = (&assets, engagement_shop) {
            let dir = options.paths.as_ref().map(|p| p.project_dir.as_path());
            engagement::seed_network(store, shop, dir).await;
        }
        // BX6: what HEXE's browser captured, with the project.
        let (observations, observations_warning) =
            bridge::open_observations(options.paths.as_ref()).await;
        // BX7: canary sightings, with the project.
        let (sightings, sightings_warning) = bridge::open_sightings(options.paths.as_ref()).await;
        let sightings_writer =
            bridge::SightingsWriter::new(Arc::clone(&sightings), ui.clone(), bridge::SAVE_EVERY);
        // PT-L3.0: "don't ask again" lives in the data folder, not the project.
        let trust_data_dir = options.data_dir.clone();
        let project_dir = options
            .paths
            .as_ref()
            .map(|p| ProjectDir::new(p.project_dir.clone()));
        // The quarantined agent-notes layer is persisted under the project dir
        // (QA-1290); an in-memory / no-project session keeps it in memory only.
        let apprentice_slot = apprentice::ApprenticeSlot::new(
            options
                .paths
                .as_ref()
                .map(|p| p.project_dir.join("apprentice").join("notes.jsonl")),
            options.apprentice,
        );

        // Jobs: persisted with the assets; events have their own forwarder.
        let jobs = hexe_core::jobs::JobManager::open(
            jobs_config(&options.jobs, options.data_dir.as_deref()),
            assets.clone(),
        )
        .await;
        // QA-530: the manager re-checks the live scope the moment a queued
        // job starts, so a host excluded while the job waited never runs.
        // The same raw scope `submit_vetted` uses (tools never fire on an
        // empty scope).
        jobs.watch_scope(Arc::new(scope.clone()));
        // A tool's own requests are unseen: Signals names no request for sure
        // once a tool was given the payload.
        jobs.watch_given(watch);
        // L11b: the manager starts a private recorder for a live ffuf run
        // (points `-replay-proxy` at it) and tears it down when the job
        // ends. The factory holds the CA, history and the live scope.
        jobs.set_recorder_factory(Arc::new(recorder::EngineRecorderFactory::new(
            options.paths.clone(),
            history.clone(),
            scope.clone(),
            options.upstream.clone(),
        )));
        tokio::spawn(jobs::forward_jobs(jobs.subscribe(), ui.clone()));

        let config_writer = config_writer::ConfigWriter::new(ui.clone());
        let creds = creds::CredsSlot::new(project_dir.clone(), options.keychain.clone());
        let findings_keep =
            findings_keep::KeepSlot::new(options.paths.as_ref().map(|p| p.project_dir.clone()));

        // R6: the Chromium `history-only` image policy resolves images from
        // the project history only (never the network). No live client is
        // attached at start — `history+live-in-scope` (R10) is opt-in per
        // project and only `configure_render` attaches the live client, once
        // the resolved `[render]` says the project opted in.
        let render = render::RenderJobs::default();
        if let Some(store) = &history {
            render.set_image_source(Some(store.clone()), scope.clone(), None);
        }

        let scan_tasks = scanner::TaskSlot::new(
            options
                .paths
                .as_ref()
                .map(|p| p.project_dir.join(scanner::TASKS_FILE)),
        );
        tokio::spawn(scan_tasks.clone().load(ui.clone()));
        // SC2: the passive checks judge every recorded in-scope row on a
        // worker of their own (zero requests) and book into the scan
        // tasks' issue book.
        let passive = passive::PassiveSlot::new(
            scope.clone(),
            plugins.registry(),
            scan_tasks.clone(),
            ui.clone(),
        );
        passive.configure(passive_config.enabled, passive_config.trusted_origins);
        {
            let slot = passive.clone();
            let _ = passive_gate.set(std::sync::Arc::new(move |t, r| slot.takes(t, r)));
        }

        // Canary (M7): load the project's token definitions, build the matcher,
        // register it as the history store's insert observer (so every surface's
        // traffic is scanned as it is recorded), and sweep any pre-existing
        // history once for a reopened project.
        let canary = Arc::new(canary::open_canary(options.paths.as_ref(), &ui).await);
        // EG2: the entity-graph world hears of every row too (a bounded
        // copy and a `try_send`; its own task does the rest).
        let (world_slot, graph_observer) = world::WorldSlot::new();
        // EG3: the saved part of the graph (tags, notes, plugin data) has
        // its own connection on the project database, like the stores above.
        let world_slot = world_slot.with_overlay(world::open_overlay(history.as_ref()).await);
        // P0.3: the post-receive hooks observe every row beside Canary (the
        // store has one observer slot: a composite holds them all).
        // SC8.c: the stored-input tracer reads a row right after Canary
        // (it asks Canary whether a scan-owned token surfaced in it); its
        // watches are rebuilt from the stored tasks' plants once they load.
        let tracer = tracer::TracerSlot::new(
            canary.clone(),
            scope.clone(),
            scan_tasks.clone(),
            ui.clone(),
        );
        {
            let tracer = tracer.clone();
            tokio::spawn(async move {
                let n = tracer.rebuild().await;
                if n > 0 {
                    tracing::debug!(watches = n, "stored-input watches rebuilt");
                }
            });
        }
        if let Some(store) = &history {
            store.set_insert_observer(Arc::new(
                hexe_core::history::InsertObservers::new()
                    .with(canary.clone())
                    .with(Arc::new(planted.clone()))
                    .with(Arc::new(tracer.clone()))
                    .with(graph_observer)
                    .with(Arc::new(passive.clone()))
                    // P0.5: script hooks see in-scope traffic (or the host
                    // they name) and a host-filtered one the variables.
                    .with(Arc::new(
                        hexe_core::hooks::HookObserver::new(user_hooks.clone())
                            .with_scope(scope.clone())
                            .with_vars(shared_vars.clone()),
                    )),
            ));
            canary::spawn_initial_sweep(canary.clone(), store.clone());
        }

        // Scanner (M6): the check registry the insertion dropdown joins against:
        // the built-ins, then the user's `<config>/checks/`, then the project's
        // `checks/` (a later layer shadows an earlier check of the same id).
        // Compiling the checks (their regexes) takes a moment, so it runs on
        // its own task and never holds up the start; until it lands the
        // registry is empty (the dropdown says no checks match).
        // Scan tasks (Q5): the project's stored tasks load on their own task;
        // a scan started before they land waits for them (numbers follow).
        let checks = scanner::CheckSlot::default();
        // FIRSTRUN: the class switches are set before anything can start a
        // scan. The example project keeps active checks on (the tutorial
        // scans the demo shop on loopback) and intrusive ones off.
        checks.policy().set(
            passive_config.active || options.example.is_some(),
            options.intrusive_checks,
        );
        // (Spawned once `inner` exists: the user's passive checks then go
        // to the passive runner, and the history is swept with them.)
        let fill_checks = scanner::fill_registry(
            checks.clone(),
            options.checks_dir.clone(),
            options.paths.as_ref().map(|p| p.project_dir.join("checks")),
            options.recipes_dir.clone(),
            Some(plugins.registry()),
            ui.clone(),
        );

        // Quick Cast (QC1): the casts the `cast.quick` menu lists, layered as
        // the checks are (built-ins → `<config>/casts/` → the project's
        // `casts/`), loaded on their own task so the start never waits.
        let casts = cast::CastSlot::new(
            options.casts_dir.clone(),
            options.paths.as_ref().map(|p| p.project_dir.join("casts")),
        );
        tokio::spawn(cast::fill_registry(casts.clone(), ui.clone()));

        let inner_ui_wake = ui.clone();
        let inner = Arc::new(Inner {
            _project_guard: project_guard,
            options,
            upstream_reasons: upstream::Reasons::default(),
            intercept,
            scope,
            manual_enforcement: AtomicBool::new(true),
            pages: hexe_core::page::SharedPageStyle::default(),
            history,
            client,
            recast,
            hooks,
            events,
            ui,
            proxy: Mutex::new(ProxySlot {
                ca: None,
                running: None,
                listen: None,
            }),
            next_request: AtomicU64::new(1),
            recast_search: AtomicU64::new(0),
            oast,
            scope_save: Mutex::new(()),
            attacks: ritual::Attacks::default(),
            recast_store,
            left_store,
            findings,
            findings_keep,
            assets,
            jobs,
            browse_grants: StdMutex::default(),
            compares: Arc::default(),
            scry_compares: Arc::default(),
            creds,
            actions: actions::ActionsSlot::new(project_dir, trust_data_dir.as_deref()),
            render,
            config_writer,
            replays: hexe_core::actions::replay::CancellationToken::new(),
            replay_by_service: StdMutex::default(),
            plugins,
            plugin_views,
            plugin_settings,
            canary,
            checks,
            scans: scanner::Scans::default(),
            casts,
            pipes: pipe::Pipes::default(),
            bakes: recipe_run::Bakes::default(),
            process: process_steps::ProcessSlot::default(),
            vars: shared_vars,
            var_paths,
            var_io,
            user_hooks,
            hook_paths,
            hook_io,
            proxy_rules,
            scan_tasks,
            tracer,
            passive,
            apprentice: apprentice_slot,
            ui_tree: ui_tree::UiBridge::new(inner_ui_wake),
            facet_passes: facets::FacetPasses::default(),
            surface_build: surface::BuildSlot::default(),
            entry_index: assets::EntryCache::default(),
            card_task: std::sync::Mutex::new(None),
            edit_chain: std::sync::Mutex::new(None),
            world: world_slot,
            observations,
            sightings_writer,
            sightings,
            planted,
            intercept_hooks,
            browser: browser::BrowserSlot::default(),
            browser_ext: browser_ext::ExtSlot::default(),
            bridge: bridge::BridgeState::default(),
            example,
            example_stop,
            stats: stats::StatsSlot::default(),
        });
        upstream::load_passwords(&inner);
        stats::spawn_resident_sampler(&inner.stats);
        {
            let inner = inner.clone();
            tokio::spawn(async move {
                fill_checks.await;
                let user = scanner::user_passive_checks(&inner.checks);
                let id = inner.next_request.fetch_add(1, Ordering::Relaxed);
                passive::user_checks_loaded(&inner, id, user).await;
            });
        }
        // EG2: the world builds in the background; start does not wait.
        world::WorldSlot::spawn(&inner);
        if let Some(slot) = &inner.example {
            // Written to the (temporary) project's own scope file; the
            // user's files are never read or written.
            save_scope(&inner).await;
            inner
                .ui
                .deliver(EngineNotice::Example(example::ExampleUpdate::Ready(
                    slot.info(),
                )))
                .await;
            if let Some(why) = slot.info().degraded {
                inner.ui.deliver(EngineNotice::Warning(why)).await;
            }
        }
        {
            let mut slot = inner.proxy.lock().await;
            start_proxy(&inner, &mut slot).await;
        }
        if let Some(slot) = inner.example.clone() {
            let proxy = inner
                .proxy
                .lock()
                .await
                .running
                .as_ref()
                .map(ProxyHandle::local_addr);
            slot.set_proxy(proxy);
            if slot.options.seed {
                let full = slot.options.full.then(|| EngineHandle {
                    inner: inner.clone(),
                });
                tokio::spawn(example::seed(
                    slot,
                    inner.history.clone(),
                    inner.assets.clone(),
                    inner.ui.clone(),
                    inner.example_stop.clone(),
                    full,
                ));
            }
        }
        // No network I/O here: a new client registers on the poller's task.
        start_oast(&inner).await;
        // PC7: a plugin provider that loads, reloads, faults or loses its
        // grant restarts or stops Oracle (never another backend).
        {
            let weak = Arc::downgrade(&inner);
            let rt = tokio::runtime::Handle::current();
            inner.plugins.on_change(Arc::new(move || {
                if let Some(inner) = weak.upgrade() {
                    rt.spawn(async move { provider_changed(&inner).await });
                }
            }));
        }
        if let Some(warning) = observations_warning {
            inner.ui.deliver(EngineNotice::Warning(warning)).await;
        }
        if let Some(warning) = sightings_warning {
            inner.ui.deliver(EngineNotice::Warning(warning)).await;
        }
        // After every other start-up warning, so it is the one on screen
        // (the status bar shows only the newest toast).
        if let Some(warning) = history_warning {
            inner.ui.deliver(EngineNotice::Warning(warning)).await;
        }
        // QA-1375: warm the tool-availability cache off the UI thread so the
        // first entity-graph focus/pivot (which builds the Orchestration
        // catalogue) pays no version-probe round on a cold engine.
        {
            let inner = Arc::clone(&inner);
            tokio::spawn(async move { inner.actions.warm_availability().await });
        }
        // PT-L3.0: the machine-local "don't ask again" set loads now, so a
        // project that still carries such entries is told at its first open
        // that they are not used (on its own task: file I/O).
        {
            let handle = EngineHandle {
                inner: Arc::clone(&inner),
            };
            tokio::spawn(async move { actions::announce_trust(&handle).await });
        }
        // QA-1769: throwaway browser profiles a crashed session left behind.
        tokio::spawn(browser::sweep_orphans());
        Ok(Engine {
            handle: EngineHandle { inner },
            fanout: Some((stop_tx, fan_task)),
            recorder,
        })
    }

    /// A handle for the UI and tools.
    pub fn handle(&self) -> EngineHandle {
        self.handle.clone()
    }

    /// The bound proxy address, if it is running.
    #[allow(dead_code)] // tests and the CA onboarding (J3)
    pub async fn proxy_addr(&self) -> Option<SocketAddr> {
        let slot = self.handle.inner.proxy.lock().await;
        slot.running.as_ref().map(ProxyHandle::local_addr)
    }

    /// Stops the proxy (parked intercept items are released as their
    /// clients are disconnected; nothing is forwarded), lets the fan-out
    /// hand the last events to the recorder, and flushes the recorder.
    /// Gives up on whatever is left after `bound` and reports it.
    pub async fn shutdown(mut self, bound: Duration) -> ShutdownReport {
        let deadline = Instant::now() + bound;
        let inner = self.handle.inner.clone();
        // Quitting stops every attack (the quit dialog said so), and every
        // ffuf-hit replay: none may keep writing to this project's history.
        inner.attacks.cancel_all();
        inner.scans.cancel_all();
        inner.pipes.cancel_all();
        inner.bakes.cancel_all();
        // Running scan tasks are recorded as interrupted, never running.
        let _ = tokio::time::timeout(bound, inner.scan_tasks.close()).await;
        inner.replays.cancel();
        // The example seed and the demo shop stop with the project.
        inner.example_stop.cancel();
        if let Some(slot) = &inner.example {
            let _ = tokio::time::timeout(bound, slot.stop()).await;
        }
        // The entity-graph world stops being written. It is derived data,
        // except for the overlay (EG3): its writer saves the queued row
        // writes on its own task from here on, and is waited for below,
        // beside the other flushes, so its wait for the database lock
        // takes nothing from the history flush's share of `deadline`.
        inner.world.stop().await;
        // PC2: what plugins stored since the last flush is written.
        let _ = tokio::time::timeout(bound, inner.plugin_settings.flush_now()).await;
        // BX7: the newest canary sightings are written (their writes wait
        // up to a second to coalesce a burst).
        if tokio::time::timeout(bound, inner.sightings_writer.flush())
            .await
            .is_err()
        {
            tracing::warn!("canary sightings: the last write was cut off");
        }
        // Stop the Apprentice MCP server (no agent outlives the engine).
        inner.apprentice.shutdown();
        // Their last states (`denied · app closed`) reach handoffs.jsonl.
        let _ = tokio::time::timeout(bound, async {
            // The driver's cancelled answer ends first (its parked send
            // already reads `denied · app closed`).
            inner.apprentice.join_driver().await;
            inner.apprentice.flush_handoffs().await;
        })
        .await;
        let mut report = ShutdownReport {
            parked: inner.intercept.pending().len(),
            ..ShutdownReport::default()
        };
        // The managed browser (Q10) is closed alongside the rest (its own
        // listener closes only once its process group is gone); whatever
        // the bound cuts off is killed when the task drops it.
        let browser = {
            let inner = inner.clone();
            tokio::spawn(async move { inner.browser.shutdown(bound).await })
        };
        let proxy = async {
            let mut slot = inner.proxy.lock().await;
            if let Some(p) = slot.running.take() {
                p.shutdown().await;
            }
        };
        if tokio::time::timeout_at(deadline, proxy).await.is_err() {
            report.cut_off.push("proxy connections");
        }
        if let Some((stop, task)) = self.fanout.take() {
            let _ = stop.send(());
            match tokio::time::timeout_at(deadline, task).await {
                Ok(Ok(stats)) => tracing::debug!(?stats, "fan-out stopped"),
                Ok(Err(e)) => tracing::warn!(error = %e, "fan-out task failed"),
                Err(_) => report.cut_off.push("event fan-out"),
            }
        }
        // The poller and the history flush are independent: they share the
        // remaining time side by side, so a poll or a client reset stuck on
        // the network never eats the history's share.
        // Never deregisters: hits keep collecting while hexe is closed.
        let poller = async {
            let taken = inner.oast.poller.lock().await.take();
            match taken {
                Some(p) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    p.shutdown(left).await
                }
                None => true,
            }
        };
        let recorder = self.recorder.take();
        let flush = async {
            let done = match recorder {
                Some(rec) => Some(tokio::time::timeout_at(deadline, rec.shutdown()).await),
                None => None,
            };
            // The history flush may just have handed it the last requests.
            // In here, so that a stuck poll does not eat its share either.
            let links = tokio::time::timeout_at(deadline, inner.planted.flush()).await;
            (done, links.is_ok())
        };
        let tabs = async {
            let (tabs, left) = tokio::join!(
                inner.recast_store.flush(deadline),
                inner.left_store.flush(deadline)
            );
            if !left {
                tracing::warn!("where the project was left is not saved: out of time");
            }
            tabs
        };
        // Quitting stops every job (the quit dialog said so); each one's
        // output is stored as cancelled.
        let jobs = inner
            .jobs
            .shutdown(deadline.saturating_duration_since(Instant::now()));
        // The overlay is the only copy of the user's tags, notes and plugin
        // data: its last flush has a bound of its own (the store's lock wait
        // and one retry, see `WorldSlot::flush_overlay`), which only a
        // writer that still has rows to save while the database is locked
        // uses. With nothing to save this adds no time.
        let overlay = inner.world.flush_overlay();
        // So is a note on a finding: its bound is its own too.
        let kept = inner.findings_keep.close();
        let (poller, (flush, links), tabs, jobs, overlay, unsaved) = tokio::join!(
            tokio::time::timeout_at(deadline, poller),
            flush,
            tabs,
            jobs,
            overlay,
            kept
        );
        if !links {
            report.cut_off.push("payload links");
        }
        report.unsaved = unsaved;
        if !overlay {
            report.cut_off.push("graph overlay save");
        }
        if !matches!(poller, Ok(true)) {
            report.cut_off.push("oracle poller");
        }
        if !tabs {
            report.cut_off.push("recast save");
        }
        if !jobs {
            report.cut_off.push("jobs");
        }
        if tokio::time::timeout_at(deadline, browser).await.is_err() {
            report.cut_off.push("managed browser");
        }
        // S6: whatever a job could not clean up (cut off above) goes now.
        // This engine's jobs only: a process-wide wipe would also delete
        // the files of jobs another engine in the process is running.
        let wiped = inner.jobs.wipe_secret_files();
        if wiped > 0 {
            tracing::info!(files = wiped, "removed credential files at shutdown");
        }
        match flush {
            Some(Ok(Ok(stats))) => report.recorder = Some(stats),
            Some(Ok(Err(e))) => tracing::warn!(error = %e, "history recorder failed"),
            Some(Err(_)) => report.cut_off.push("history flush"),
            None => {}
        }
        report.notices = inner.ui.stats();
        if report.cut_off.is_empty() {
            tracing::info!(
                parked = report.parked,
                recorder = ?report.recorder,
                notices = ?report.notices,
                "engine stopped"
            );
        } else {
            tracing::warn!(
                cut_off = ?report.cut_off,
                parked = report.parked,
                "engine shutdown hit its {} ms bound",
                bound.as_millis()
            );
        }
        report
    }
}

/// Error text when the Oracle store is not open.
const NO_OAST: &str = "oracle is not available";
/// Toast when an Oracle action runs with Oracle off.
pub const OAST_OFF: &str = "Oracle off · turn it on in Settings › Oracle";

/// A stopped Oracle health.
fn oast_stopped(reason: &str, new_client: bool) -> OastHealth {
    OastHealth::Stopped {
        reason: reason.to_owned(),
        new_client,
    }
}

/// Records `health` and tells the UI.
async fn report_oast(inner: &Inner, health: OastHealth) {
    inner.oast.set_health(health.clone());
    inner.ui.deliver(EngineNotice::OastStatus(health)).await;
}

/// Builds the backend, opens the store and starts the poller, telling the
/// UI how it went. Does nothing when Oracle is off.
async fn start_oast(inner: &Arc<Inner>) {
    let slot = &inner.oast;
    let Some(options) = slot.options.clone() else {
        open_stored(inner).await;
        return;
    };
    let ui = &inner.ui;
    report_oast(inner, OastHealth::Starting).await;
    let backend: Arc<dyn OastBackend> = match options.backend.clone() {
        OastBackendChoice::Interactsh(config) => match InteractshBackend::new(config) {
            Ok(b) => Arc::new(b),
            Err(e) => {
                tracing::error!(target: "hexe::oast", error = %e, "oracle backend not configured");
                report_oast(inner, oast_stopped("configuration error", false)).await;
                ui.deliver(EngineNotice::Error(
                    "Oracle off: bad [oracle] config".to_owned(),
                ))
                .await;
                open_stored(inner).await;
                return;
            }
        },
        OastBackendChoice::HexeOracle(config) => match HexeOracleBackend::new(config) {
            Ok(b) => Arc::new(b),
            Err(e) => {
                tracing::error!(target: "hexe::oast", error = %e, "oracle backend not configured");
                report_oast(inner, oast_stopped("configuration error", false)).await;
                ui.deliver(EngineNotice::Error(
                    "Oracle off: bad [oracle] config".to_owned(),
                ))
                .await;
                open_stored(inner).await;
                return;
            }
        },
        OastBackendChoice::Custom(b) => b,
        OastBackendChoice::Plugin { plugin, name } => {
            match provider_backend(inner, &plugin, &name) {
                Ok(b) => b,
                Err(reason) => {
                    tracing::warn!(target: "hexe::oast", %plugin, %name, %reason, "oracle provider not available; oracle off");
                    // The Oracle tab says why; no toast: at start an
                    // autoloaded plugin may still be on its way, and its
                    // arrival starts Oracle (`provider_changed`).
                    report_oast(inner, oast_stopped(&reason, false)).await;
                    open_stored(inner).await;
                    return;
                }
            }
        }
    };
    *slot.backend.lock().unwrap_or_else(PoisonError::into_inner) = Some(backend.clone());
    let store = match open_oast_store(inner.options.paths.as_ref(), ui).await {
        Ok(store) => store,
        Err(reason) => {
            report_oast(inner, oast_stopped(&reason, false)).await;
            return;
        }
    };
    *slot.store.lock().unwrap_or_else(PoisonError::into_inner) = Some(store.clone());
    inner.planted.attach(store.clone());
    oast_responses::follow(&store, inner.ui.clone());
    oast_consent::ConsentBook::of(inner).watch(&store);
    match oast_consent::next_question(inner, &options, &store, true).await {
        Next::Ask(question) => {
            tracing::info!(target: "hexe::oast", "oracle waits for the user's answer");
            ask_consent(inner, question).await;
        }
        Next::Start(saved) => launch_poller(inner, backend, store, options.poll, saved).await,
    }
}

/// Opens the Oracle store a project already has while Oracle does not run
/// (off, or its server cannot be used), so that Signals still shows what was
/// planted and what came back. Creates no store, starts no poller, sends
/// nothing. A request that carries an old payload is still linked to it.
async fn open_stored(inner: &Inner) {
    let slot = &inner.oast;
    let Some(paths) = inner.options.paths.as_ref() else {
        return;
    };
    let db = paths.oast_dir.join(hexe_core::oast::store::DB_FILE);
    if slot.store().is_some() || !db.exists() {
        return;
    }
    match OastStore::open(&paths.oast_dir).await {
        Ok(store) => {
            *slot.store.lock().unwrap_or_else(PoisonError::into_inner) = Some(store.clone());
            oast_responses::follow(&store, inner.ui.clone());
            inner.planted.attach(store);
        }
        Err(e) => {
            tracing::warn!(target: "hexe::oast", error = %e, "stored oracle hits not readable");
        }
    }
}

/// Builds plugin provider `plugin`/`name`'s backend (PC7): fetches refuse
/// hosts in the project's scope, every fetch is a line in the Extensions
/// activity log. `Err` is why Oracle stays off.
fn provider_backend(
    inner: &Arc<Inner>,
    plugin: &str,
    name: &str,
) -> Result<Arc<dyn OastBackend>, String> {
    let registry = inner.plugins.registry();
    let slot_id = registry.oracle_slot(plugin, name);
    let scope = inner.scope.clone();
    let in_scope: hexe_core::plugin::fetch::ScopeCheck =
        Arc::new(move |host: &str| scope.get().host_in_scope(host));
    let own = own_listeners_of(inner);
    // QA-3017: a host granted after the privacy notice waits for its own
    // yes; until `provider_changed` has asked, fetch refuses it.
    let agreed = Arc::clone(&inner.oast.agreed_hosts);
    let policy = hexe_core::plugin::fetch::FetchPolicy::new(in_scope)
        .with_own_listeners(own)
        .with_watch(hexe_core::net::SendWatch::new(Arc::new(
            inner.planted.clone(),
        )))
        .with_agreed_hosts(Arc::new(move |host: &str| {
            agreed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .is_some_and(|hosts| hosts.contains(host))
        }));
    let ui = inner.ui.clone();
    let observer: hexe_core::plugin::fetch::FetchObserver = Arc::new(move |log| {
        ui.offer(EngineNotice::PluginActivity(Box::new(
            plugins::PluginActivity::fetch(log),
        )));
    });
    // A cut answer is a toast and an activity line: interactions past the
    // cut may be missing, which the user must know (not only the script).
    let ui = inner.ui.clone();
    let notice: hexe_core::oast::ProviderNotice = Arc::new(move |text: &str| {
        ui.offer(EngineNotice::Warning(text.to_owned()));
        ui.offer(EngineNotice::PluginActivity(Box::new(
            plugins::PluginActivity::provider_note(text),
        )));
    });
    let backend = registry.oracle_backend(plugin, name, policy, Some(observer), Some(notice))?;
    *inner
        .oast
        .provider_slot
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = slot_id;
    Ok(backend)
}

/// HEXE's own listeners as they are when a provider fetch asks: the
/// configured proxy address, the bound one (and a restart's) when the slot
/// is free, the managed browser's and the Apprentice's MCP server's. Holds
/// the engine weakly: the backend lives in the engine.
fn own_listeners_of(inner: &Arc<Inner>) -> hexe_core::plugin::fetch::OwnListeners {
    let weak = Arc::downgrade(inner);
    Arc::new(move || {
        let Some(inner) = weak.upgrade() else {
            return Vec::new();
        };
        let mut own = Vec::new();
        if let Ok(slot) = inner.proxy.try_lock() {
            own.extend(slot.running.as_ref().map(ProxyHandle::local_addr));
            own.extend(slot.listen);
        }
        // The same list the agent's own calls are checked against.
        let known = EngineHandle { inner }.apprentice().own_listeners();
        own.extend(known.into_iter().map(|l| l.addr));
        own
    })
}

/// Shows a question ([`oast_consent::next_question`]) and waits for
/// [`EngineHandle::oast_consent`] with its number. It replaces an open one.
async fn ask_consent(inner: &Inner, (ask, client): (notice::OastAsk, Option<String>)) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    *inner
        .oast
        .asked
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(oast_consent::Asked {
        id,
        ask: ask.clone(),
        client,
    });
    inner
        .ui
        .deliver(EngineNotice::OastConsent { id, ask })
        .await;
}

/// A plugin changed (PC7): when the chosen provider's registration is not
/// the one the running backend was built from, Oracle stops with the
/// reason, and starts again on the new registration when there is one.
/// Never another backend. A provider granted a host the user has not agreed
/// to stops too, until the notice naming that host is answered (QA-3017).
async fn provider_changed(inner: &Arc<Inner>) {
    let slot = &inner.oast;
    let Some(OastBackendChoice::Plugin { plugin, name }) =
        slot.options.as_ref().map(|o| o.backend.clone())
    else {
        return;
    };
    let _turn = slot.provider_turn.lock().await;
    if slot.awaiting() {
        return; // the answer looks at the grants again
    }
    let registry = inner.plugins.registry();
    let hosts = registry.granted_hosts(&plugin);
    let now = registry.oracle_slot(&plugin, &name);
    let built = *slot
        .provider_slot
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let before = std::mem::replace(
        &mut *slot
            .seen_hosts
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
        hosts.clone(),
    );
    if now == built && !hosts_need_restart(slot, &hosts) {
        // QA-3012: a host granted again ends the refusal that made polling
        // back off; one poll says so now instead of after the backoff.
        let regranted = hosts.iter().any(|h| !before.contains(h));
        if regranted && matches!(slot.health(), OastHealth::Unreachable { .. }) {
            if let Some(handle) = slot.handle() {
                handle.poll_now();
            }
        }
        return;
    }
    // Not started yet (the engine's start does it), starting, or turned
    // off by the user's answer to the privacy notice: nothing to redo.
    if built.is_none() && matches!(slot.health(), OastHealth::Off | OastHealth::Starting) {
        return;
    }
    let taken = slot.poller.lock().await.take();
    if let Some(p) = taken {
        p.shutdown(Duration::from_secs(2)).await;
    }
    *slot.handle.write().unwrap_or_else(PoisonError::into_inner) = None;
    *slot
        .provider_slot
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = None;
    // The backend built from the old registration goes too (rule 8):
    // nothing of an unloaded provider outlives it, and "Start a new Oracle
    // client" cannot reach it.
    *slot.backend.lock().unwrap_or_else(PoisonError::into_inner) = None;
    match now {
        Some(_) => start_oast(inner).await,
        None => {
            let reason = registry
                .oracle_unavailable(&plugin, &name)
                .unwrap_or_else(|| "provider not available".to_owned());
            tracing::warn!(target: "hexe::oast", %plugin, %name, %reason, "oracle provider gone; oracle off");
            report_oast(inner, oast_stopped(&reason, false)).await;
        }
    }
}

/// Whether the provider's granted `hosts` alone (same registration) call for
/// a restart: one the user has not agreed to while it runs, or, after a no
/// to such a host, that host revoked again.
fn hosts_need_restart(slot: &OastSlot, hosts: &[String]) -> bool {
    match slot.not_agreed(hosts) {
        None => false, // no notice accepted: a declined one stays declined
        Some(new) if slot.handle().is_some() => !new.is_empty(),
        Some(new) => new.is_empty() && slot.health() == OastHealth::Off,
    }
}

/// The form a consent is recorded and compared in: the normalised server
/// URL, so `https://Oast.Fun/` and `oast.fun` are one server (QA K7). A URL
/// that does not parse is kept as written (its backend fails to build, so
/// nothing registers with it anyway).
fn consent_key(server: &str) -> String {
    hexe_core::oast::interactsh::normalize_server_url(server)
        .unwrap_or_else(|| server.trim().to_owned())
}

/// Answers Oracle question `id` (see [`EngineHandle::oast_consent`]).
async fn answer_consent(inner: &Arc<Inner>, id: u64, answer: OastAnswer) {
    let slot = &inner.oast;
    let turn = slot.provider_turn.lock().await;
    let Some(asked) = slot.take_asked(id) else {
        return;
    };
    let (Some(options), Some(store)) = (slot.options.clone(), slot.store()) else {
        return;
    };
    let backend = slot
        .backend
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let Some(backend) = backend else {
        return;
    };
    let book = oast_consent::ConsentBook::of(inner);
    match (&asked.ask, answer, asked.client) {
        // Made elsewhere, taken over by the user: it counts as made here.
        (notice::OastAsk::Identity, OastAnswer::KeepIdentity, Some(client)) => {
            book.accept_client(client).await;
        }
        // A new identity: the saved one is set aside, never deleted.
        (notice::OastAsk::Identity, OastAnswer::Yes, _) => {
            let Ok(backup) = set_client_aside(inner, &store).await else {
                return;
            };
            if let Some(name) = backup.as_deref().and_then(Path::file_name) {
                let name = name.to_string_lossy();
                tracing::info!(target: "hexe::oast", %name, "old oracle identity set aside");
                inner
                    .ui
                    .deliver(EngineNotice::Message(format!(
                        "Old identity kept · oast/{name}"
                    )))
                    .await;
            }
        }
        (ask, OastAnswer::Yes, _) => {
            book.agree(ask).await;
            if let notice::OastAsk::Provider { hosts, .. } = ask {
                slot.agree(hosts.clone());
            }
        }
        (_, OastAnswer::No | OastAnswer::KeepIdentity, _) => {
            tracing::info!(target: "hexe::oast", "oracle kept off for this session");
            report_oast(inner, OastHealth::Off).await;
            return;
        }
    }
    tracing::info!(target: "hexe::oast", "oracle question answered");
    if let OastBackendChoice::Plugin { plugin, name } = &options.backend {
        // The plugin may have changed while the notice was open: gone or
        // reloaded.
        let now = inner.plugins.registry().oracle_slot(plugin, name);
        let built = *slot
            .provider_slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if now != built {
            drop(turn);
            provider_changed(inner).await;
            return;
        }
    }
    // What is still open: the next question, a host the provider was
    // granted while this one was shown, a client file changed since.
    match oast_consent::next_question(inner, &options, &store, true).await {
        Next::Ask(question) => ask_consent(inner, question).await,
        Next::Start(saved) => launch_poller(inner, backend, store, options.poll, saved).await,
    }
}

/// Moves the saved client to a backup file and returns where; tells the UI
/// when that fails.
async fn set_client_aside(inner: &Inner, store: &OastStore) -> Result<Option<PathBuf>, ()> {
    let e = match store.backup_client().await {
        Ok(backup) => return Ok(backup),
        Err(e) => e,
    };
    tracing::error!(target: "hexe::oast", error = %e, "old oracle client not set aside");
    report_oast(inner, oast_stopped("saved client mismatch", true)).await;
    inner
        .ui
        .deliver(EngineNotice::Error(
            "New Oracle client failed · see log".to_owned(),
        ))
        .await;
    Err(())
}

/// Starts the poller on `store` with the client `saved`, as
/// [`oast_consent::next_question`] checked it, and reports how that went.
async fn launch_poller(
    inner: &Inner,
    backend: Arc<dyn OastBackend>,
    store: OastStore,
    poll: PollerConfig,
    saved: Result<Option<ClientState>, OastStoreError>,
) {
    let slot = &inner.oast;
    let ui = &inner.ui;
    oast_consent::ConsentBook::of(inner).vouch(&store).await;
    let started = match saved {
        Ok(saved) => OastPoller::start_with(backend, store, poll, slot.events.clone(), saved).await,
        Err(e) => Err(e.into()),
    };
    match started {
        Ok(poller) => {
            slot.set_handle(poller.handle());
            *slot.poller.lock().await = Some(poller);
        }
        Err(e) => {
            tracing::warn!(target: "hexe::oast", error = %e, "oracle client not restored");
            let unusable = matches!(
                e,
                PollerStartError::Restore(_)
                    | PollerStartError::Store(OastStoreError::Corrupt { .. })
            );
            if unusable {
                // The file stays; "Start a new Oracle client" backs it up.
                report_oast(inner, oast_stopped("saved client mismatch", true)).await;
                ui.deliver(EngineNotice::Warning(
                    "Saved Oracle client unusable · see palette".to_owned(),
                ))
                .await;
            } else {
                report_oast(inner, oast_stopped("storage unavailable", false)).await;
                ui.deliver(EngineNotice::Error(
                    "Oracle storage failed · see log".to_owned(),
                ))
                .await;
            }
        }
    }
}

/// Opens the project's Oracle store, else an in-memory one (with a
/// warning: the client would not survive a restart). `Err` is why Oracle
/// stays off: no store at all, or one a received project must not hand us
/// (a link), which is never papered over with one in memory.
async fn open_oast_store(paths: Option<&DataPaths>, ui: &NoticeTx) -> Result<OastStore, String> {
    if let Some(p) = paths {
        match OastStore::open(&p.oast_dir).await {
            Ok(s) => return Ok(s),
            Err(OastStoreError::Refused { path, what }) => {
                tracing::error!(target: "hexe::oast", path = %path.display(), %what, "oracle store refused; oracle off");
                ui.deliver(EngineNotice::Error(format!("Oracle off · {what}")))
                    .await;
                return Err(what);
            }
            Err(e) => {
                tracing::error!(target: "hexe::oast", error = %e, "oracle store unavailable; keeping it in memory");
            }
        }
    }
    ui.deliver(EngineNotice::Warning(
        "Oracle in memory only · see log".to_owned(),
    ))
    .await;
    match OastStore::open_in_memory().await {
        Ok(s) => Ok(s),
        Err(e) => {
            tracing::error!(target: "hexe::oast", error = %e, "in-memory oracle store failed");
            Err("storage unavailable".to_owned())
        }
    }
}

/// "Start a new Oracle client" (see [`EngineHandle::oast_reset_client`]).
async fn reset_oast(inner: &Inner) {
    let slot = &inner.oast;
    let ui = &inner.ui;
    let Some(options) = slot.options.clone() else {
        ui.deliver(EngineNotice::Message(OAST_OFF.to_owned())).await;
        return;
    };
    let turn = slot.provider_turn.lock().await;
    let mut poller = slot.poller.lock().await;
    if let Some(handle) = poller.as_ref().map(OastPoller::handle) {
        // Not across the registration (network): shutdown takes this lock.
        drop(poller);
        drop(turn);
        let notice = match handle.reset_client().await {
            Ok(_) => EngineNotice::Message("New Oracle client started".to_owned()),
            Err(e) => {
                tracing::warn!(target: "hexe::oast", error = %e, "new oracle client failed");
                EngineNotice::Error("New Oracle client failed · see log".to_owned())
            }
        };
        ui.deliver(notice).await;
        return;
    }
    let backend = slot
        .backend
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let (Some(backend), Some(store)) = (backend, slot.store()) else {
        ui.deliver(EngineNotice::Error(
            "Oracle cannot start · see log".to_owned(),
        ))
        .await;
        return;
    };
    report_oast(inner, OastHealth::Starting).await;
    // A new client for a server the user never agreed to: ask first (the
    // old client is set aside now, as start_fresh would). For a plugin
    // provider that is its notice, never `options.consent` (QA-3013).
    slot.withdraw_question();
    if let Next::Ask(question) = oast_consent::next_question(inner, &options, &store, false).await {
        if set_client_aside(inner, &store).await.is_ok() {
            ask_consent(inner, question).await;
        }
        return;
    }
    match OastPoller::start_fresh(backend, store, options.poll, slot.events.clone()).await {
        Ok(p) => {
            slot.set_handle(p.handle());
            *poller = Some(p);
            ui.deliver(EngineNotice::Message(
                "Old client kept as backup · new one started".to_owned(),
            ))
            .await;
        }
        Err(e) => {
            tracing::error!(target: "hexe::oast", error = %e, "old oracle client not set aside");
            report_oast(inner, oast_stopped("saved client mismatch", true)).await;
            ui.deliver(EngineNotice::Error(
                "New Oracle client failed · see log".to_owned(),
            ))
            .await;
        }
    }
}

/// Loads the project scope; a missing file is an empty scope, an
/// unreadable one is moved aside (with a warning) and also empty.
async fn load_scope(paths: Option<&DataPaths>, ui: &NoticeTx) -> Scope {
    let Some(path) = paths.map(|p| p.scope_file.clone()) else {
        return Scope::new();
    };
    let loaded = tokio::task::spawn_blocking(move || match scope_file::load(&path) {
        Ok(scope) => Ok(scope.unwrap_or_default()),
        Err(e) => Err((e, scope_file::quarantine(&path))),
    })
    .await;
    match loaded {
        Ok(Ok(scope)) => scope,
        Ok(Err((e, moved))) => {
            tracing::warn!(error = %e, "scope file unreadable; starting with no scope rules");
            let text = match moved {
                Ok(_) => "scope.toml unreadable · kept as scope.toml.bad",
                Err(m) => {
                    tracing::warn!(error = %m, "could not move the scope file aside");
                    "scope.toml unreadable · see log"
                }
            };
            ui.deliver(EngineNotice::Warning(text.to_owned())).await;
            Scope::new()
        }
        Err(e) => {
            tracing::warn!(error = %e, "scope load task failed");
            Scope::new()
        }
    }
}

/// Saves the current scope to the project file (one save at a time, each
/// writing the scope current when it runs, so the last one wins).
async fn save_scope(inner: &Inner) {
    let Some(path) = inner.options.paths.as_ref().map(|p| p.scope_file.clone()) else {
        return;
    };
    let _turn = inner.scope_save.lock().await;
    let scope = inner.scope.get();
    let result = tokio::task::spawn_blocking(move || {
        if let Some(dir) = path.parent() {
            create_private_dir_all(dir).map_err(|e| e.to_string())?;
        }
        scope_file::save(&path, &scope)
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    if let Err(e) = result {
        tracing::warn!(error = %e, "scope not saved");
        // A vanished project folder is named: "see log" hid that the
        // change was written nowhere (CQ-1).
        let why = if e.contains("project folder is gone") {
            PROJECT_GONE_WHY
        } else {
            "see log"
        };
        inner
            .ui
            .deliver(EngineNotice::Error(format!("Scope not saved · {why}")))
            .await;
    }
}

/// Why a project file was not saved once the folder is gone, and the way
/// out, for a toast (no raw core error text).
pub(crate) const PROJECT_GONE_WHY: &str = "project folder is gone: reopen the project";

/// The widest [`project_gone_text`] (an 80-column screen).
const PROJECT_GONE_CELLS: usize = 80;

/// The toast for a project folder that vanished while open: what happened
/// and what is not saved first, the path last and cut in the middle so the
/// end of the folder name stays. Only the files hexe writes by path are
/// lost (scope, Recast tabs, settings files); the open databases keep
/// writing into the moved folder.
fn project_gone_text(root: &Path) -> String {
    const HEAD: &str = "Project folder gone (moved?) · scope and tabs are not saved · ";
    let room = PROJECT_GONE_CELLS.saturating_sub(HEAD.chars().count());
    let path: Vec<char> = root.display().to_string().chars().collect();
    let shown: String = if path.len() <= room {
        path.into_iter().collect()
    } else {
        let tail = room.saturating_sub(1) * 2 / 3;
        let head = room.saturating_sub(1 + tail);
        let start = path.len().saturating_sub(tail);
        path.iter()
            .take(head)
            .chain(std::iter::once(&'…'))
            .chain(path.iter().skip(start))
            .collect()
    };
    format!("{HEAD}{shown}")
}

/// Logs a failed history write and tells the UI in a short toast.
async fn report_history_error(ui: &NoticeTx, what: &str, e: &hexe_core::history::HistoryError) {
    tracing::warn!(error = %e, "history: {what}");
    ui.deliver(EngineNotice::Error(format!("History: {what} · see log")))
        .await;
}

/// Upstream client settings of the running engine.
fn client_config(inner: &Inner) -> ClientConfig {
    client_config_for(&inner.options, inner.example.as_deref(), &inner.planted)
}

/// Upstream client settings from the config; in the example project every
/// client gets its loopback-only policy guarded to the shop (Q7).
fn client_config_for(
    options: &EngineOptions,
    example: Option<&example::ExampleSlot>,
    planted: &hexe_core::oast::planted::PlantedRecorder,
) -> ClientConfig {
    let mut c = ClientConfig {
        watch: hexe_core::net::SendWatch::new(Arc::new(planted.clone())),
        // Named, not `UpstreamTls::default()`: the setting's default (off,
        // playtest B1) lives in the config; core's default stays verifying.
        tls: if options.upstream_tls_verify {
            UpstreamTls::Verify {
                extra_roots: Vec::new(),
            }
        } else {
            UpstreamTls::InsecureNoVerify
        },
        ..ClientConfig::default()
    };
    if example.is_none() {
        c.upstream = options.upstream.clone();
    }
    if let Some(ex) = example {
        c.connect = ex.connect.clone();
        c.probe = ex.options.probe.clone();
    }
    c
}

/// Opens the project history, falling back to memory when the file is
/// unusable, and to nothing when even that fails. The second value is the
/// warning for the fallback, which the caller sends once its other
/// start-up notices are out (QA-PS3-2).
async fn open_history(
    paths: Option<&DataPaths>,
    ui: &NoticeTx,
) -> (Option<HistoryStore>, Option<String>) {
    let mut why = "no data directory".to_owned();
    let mut locked = false;
    // The warning when the upgrade to the piece store failed.
    let mut warning: Option<String> = None;
    if let Some(p) = paths {
        let dir_ok = match p.history_db.parent().map(Path::to_path_buf) {
            Some(dir) => {
                let made = tokio::task::spawn_blocking({
                    let dir = dir.clone();
                    move || create_private_dir_all(&dir)
                })
                .await;
                match made {
                    Ok(Ok(())) => true,
                    Ok(Err(e)) => {
                        why = format!("cannot create {}: {e}", dir.display());
                        false
                    }
                    Err(e) => {
                        why = format!("directory task failed: {e}");
                        false
                    }
                }
            }
            None => true,
        };
        if dir_ok {
            // PS3: a file of an older build is upgraded on the way, with
            // toasts; the open runs on a blocking thread.
            let (opened, upgrade) = history_upgrade::open(&p.history_db, ui).await;
            let failed_upgrade = opened.as_ref().err().and_then(|e| upgrade.failure(e));
            match opened {
                Ok(s) => return (Some(s), None),
                // The upgrade runs in one transaction: a failed one leaves
                // the file as it was, so it is never set aside as damaged
                // (the core reports every error of it as an upgrade
                // failure, QA-PS3-1).
                Err(e) if failed_upgrade.is_some() => {
                    why = e.to_string();
                    tracing::warn!(reason = %why, "history upgrade failed; the file is unchanged");
                    warning = failed_upgrade;
                }
                // Playtest B7 (QA-2327): a damaged file is kept (renamed
                // aside, never deleted), the user is told where, and a
                // fresh database takes its place.
                Err(e) if e.is_corrupt() => {
                    why = e.to_string();
                    if let Some(s) = set_aside_and_reopen(&p.history_db, &why, ui).await {
                        return (Some(s), None);
                    }
                }
                // A link in the file's place (a received project): the user
                // is told which file, as deleting it is the way out.
                Err(hexe_core::history::HistoryError::NotAFile(file)) => {
                    let name = file
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    why = format!("{} is a link or not a regular file", file.display());
                    warning = Some(format!(
                        "History in memory only · {name} is a link or not a regular file"
                    ));
                }
                Err(e) => {
                    locked = e.is_locked();
                    why = e.to_string();
                }
            }
        }
    }
    tracing::warn!(reason = %why, "history database unavailable; keeping history in memory");
    let warning = warning.unwrap_or_else(|| {
        let short = if locked {
            "database locked"
        } else if paths.is_none() {
            "no data directory"
        } else {
            "database unavailable"
        };
        format!("History in memory only ({short}) · see log")
    });
    match HistoryStore::open_in_memory(StoreOptions::default()).await {
        Ok(s) => (Some(s), Some(warning)),
        Err(e) => {
            tracing::error!(error = %e, "in-memory history failed; history is off");
            (None, Some(warning))
        }
    }
}

/// Moves a damaged project database aside (off the UI thread), opens a
/// fresh one at its path and tells the UI; `None` (the caller falls back
/// to memory) when it cannot be moved or the fresh one does not open.
/// The damaged file is never deleted.
async fn set_aside_and_reopen(db: &Path, why: &str, ui: &NoticeTx) -> Option<HistoryStore> {
    let path = db.to_path_buf();
    let moved = tokio::task::spawn_blocking(move || hexe_core::history::set_aside_corrupt(&path))
        .await
        .ok()
        .and_then(Result::ok);
    let Some(moved_to) = moved else {
        tracing::error!(reason = %why, "damaged history database could not be set aside");
        return None;
    };
    tracing::warn!(reason = %why, moved_to = %moved_to.display(), "damaged history database set aside");
    let fresh = HistoryStore::open(db, StoreOptions::default()).await.ok();
    ui.deliver(EngineNotice::HistorySetAside {
        moved_to,
        fresh: fresh.is_some(),
    })
    .await;
    fresh
}

/// `create_dir_all`, but directories it creates are owner-only (0700 on
/// unix): the data directory holds the CA key and captured traffic.
/// Existing directories (a user-chosen `--data-dir`) keep their mode.
fn create_private_dir_all(dir: &Path) -> std::io::Result<()> {
    // Core's: it also refuses to re-create a vanished project folder.
    hexe_core::project::fsutil::create_private_dir_all(dir)
}

/// Folds a pre-F5 standalone `findings.sqlite` into the engagement DB once,
/// then retires the old file (F5 convergence). On failure both files are left
/// untouched and only a log warning is emitted; the engagement DB's findings
/// tables remain authoritative.
pub(super) async fn absorb_legacy_findings(
    store: &hexe_core::findings::FindingsStore,
    legacy: &Path,
    ui: &NoticeTx,
) {
    if !legacy.is_file() {
        return;
    }
    match store.absorb_legacy(legacy).await {
        Ok(a) if a.absorbed => {
            tracing::info!(
                findings = a.findings,
                evidence = a.evidence,
                "absorbed pre-F5 findings database into the engagement DB"
            );
            retire_legacy_db(legacy).await;
            ui.deliver(EngineNotice::Message(format!(
                "Merged {} finding(s) from the old findings database",
                a.findings
            )))
            .await;
        }
        Ok(_) => {}
        Err(e) => {
            tracing::warn!(
                error = %e,
                "could not fold the pre-F5 findings database; it was left in place"
            );
        }
    }
}

/// Folds a pre-F5 standalone `assets.sqlite` into the engagement DB once, then
/// retires the old file (F5 convergence). Same failure policy as
/// [`absorb_legacy_findings`].
pub(super) async fn absorb_legacy_assets(
    store: &hexe_core::assets::AssetStore,
    legacy: &Path,
    ui: &NoticeTx,
) {
    if !legacy.is_file() {
        return;
    }
    match store.absorb_legacy(legacy).await {
        Ok(a) if a.absorbed => {
            tracing::info!(
                hosts = a.hosts,
                services = a.services,
                jobs = a.jobs,
                "absorbed pre-F5 assets database into the engagement DB"
            );
            retire_legacy_db(legacy).await;
            ui.deliver(EngineNotice::Message(format!(
                "Merged {} host(s) from the old assets database",
                a.hosts
            )))
            .await;
        }
        Ok(_) => {}
        Err(e) => {
            tracing::warn!(
                error = %e,
                "could not fold the pre-F5 assets database; it was left in place"
            );
        }
    }
}

/// Retires an absorbed pre-F5 database file: renames it to `<name>.pre-f5`
/// (keeping a copy for the paranoid) and removes its WAL sidecars. If a
/// `.pre-f5` backup already exists the now-redundant file is just removed. All
/// work is best-effort on a blocking thread; failures only warn.
async fn retire_legacy_db(legacy: &Path) {
    let legacy = legacy.to_path_buf();
    let _ = tokio::task::spawn_blocking(move || {
        for suffix in ["-wal", "-shm"] {
            let mut side = legacy.clone().into_os_string();
            side.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(side));
        }
        let backup = {
            let mut b = legacy.clone().into_os_string();
            b.push(".pre-f5");
            PathBuf::from(b)
        };
        let outcome = if backup.exists() {
            std::fs::remove_file(&legacy)
        } else {
            std::fs::rename(&legacy, &backup)
        };
        if let Err(e) = outcome {
            tracing::warn!(error = %e, file = %legacy.display(), "could not retire pre-F5 database file");
        }
    })
    .await;
}

/// Loads (or creates) the CA on a blocking thread.
async fn load_ca(paths: Option<&DataPaths>) -> Result<Arc<CertAuthority>, String> {
    let Some(dir) = paths.map(|p| p.ca_dir.clone()) else {
        return Err("no data directory".to_owned());
    };
    let loaded = tokio::task::spawn_blocking(move || {
        // Owner-only, like core's own: the key file is 0600 but the
        // directory should not list it to everyone either.
        create_private_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        CertAuthority::load_or_create(&dir).map_err(|e| e.to_string())
    })
    .await;
    match loaded {
        Ok(r) => r.map(Arc::new),
        Err(e) => Err(format!("CA task failed: {e}")),
    }
}

/// Short reason for a failed bind (`port in use`).
fn bind_reason(e: &ProxyStartError) -> String {
    match e {
        ProxyStartError::Bind { source, .. } => match source.kind() {
            std::io::ErrorKind::AddrInUse => "port in use".to_owned(),
            std::io::ErrorKind::PermissionDenied => "permission denied".to_owned(),
            std::io::ErrorKind::AddrNotAvailable => "address not available".to_owned(),
            _ => "cannot listen".to_owned(),
        },
        _ => "client setup failed".to_owned(),
    }
}

/// How many ports after a taken one are tried for a free one.
const FREE_PORT_TRIES: u16 = 50;

/// The first port after `taken`'s that can be bound on its address right
/// now (bound and released at once; another process may still take it,
/// in which case the start on it fails and this is asked again).
async fn next_free_port(taken: SocketAddr) -> Option<u16> {
    for step in 1..=FREE_PORT_TRIES {
        let port = taken.port().checked_add(step)?;
        let candidate = SocketAddr::new(taken.ip(), port);
        if tokio::net::TcpListener::bind(candidate).await.is_ok() {
            return Some(port);
        }
    }
    None
}

/// Starts the proxy into `slot` (loading the CA if needed) and tells the UI
/// how it went.
async fn start_proxy(inner: &Inner, slot: &mut ProxySlot) {
    // The example project keeps its own address (`tour-demo.md` §2).
    let addr = slot
        .listen
        .filter(|_| inner.example.is_none())
        .unwrap_or(inner.options.listen);
    let fallback = inner.example.is_some() && addr.port() != 0;
    inner
        .ui
        .deliver(EngineNotice::Listener(ListenerState::Starting(addr)))
        .await;
    if slot.ca.is_none() {
        match load_ca(inner.options.paths.as_ref()).await {
            Ok(ca) => {
                slot.ca = Some(ca);
                if let Some(p) = &inner.options.paths {
                    inner
                        .ui
                        .deliver(EngineNotice::CaReady {
                            cert_path: p.cert_path(),
                        })
                        .await;
                }
            }
            Err(e) => {
                tracing::error!(error = %e, "CA unavailable; proxy not started");
                inner
                    .ui
                    .deliver(EngineNotice::Error("CA unavailable · see log".to_owned()))
                    .await;
                let stopped = ListenerState::Stopped {
                    addr,
                    reason: "CA unavailable".to_owned(),
                };
                inner.ui.deliver(EngineNotice::Listener(stopped)).await;
                return;
            }
        }
    }
    let Some(ca) = slot.ca.clone() else {
        return;
    };
    let config = ProxyConfig {
        listen: addr,
        shutdown_grace: PROXY_GRACE,
        client: client_config(inner),
        // CQ-5: a forwarded held request, or a slow exchange, has its row
        // while it waits for the server.
        pending_after: Some(hexe_core::proxy::PENDING_AFTER),
        pages: inner.pages.clone(),
        // MR: match and replace before scope and the intercept hold.
        rewriter: inner.rewriter(),
        ..ProxyConfig::default()
    };
    let mut started = ProxyServer::start_counted(
        config.clone(),
        ca.clone(),
        inner.hooks.clone(),
        inner.events.clone(),
        inner.stats.traffic.clone(),
    )
    .await;
    if started.is_err() && fallback {
        // The example project's `8080` is taken: any free loopback port
        // (the shown address is the real one).
        let config = ProxyConfig {
            listen: SocketAddr::new(addr.ip(), 0),
            ..config
        };
        started = ProxyServer::start_counted(
            config,
            ca,
            inner.hooks.clone(),
            inner.events.clone(),
            inner.stats.traffic.clone(),
        )
        .await;
    }
    match started {
        Ok(handle) => {
            let bound = handle.local_addr();
            if !bound.ip().is_loopback() {
                tracing::warn!(%bound, "proxy listens on a non-loopback address");
            }
            slot.running = Some(handle);
            inner
                .ui
                .deliver(EngineNotice::Listener(ListenerState::Running(bound)))
                .await;
        }
        Err(e) => {
            let reason = bind_reason(&e);
            tracing::error!(error = %e, "proxy did not start");
            inner
                .ui
                .deliver(EngineNotice::Error(format!("Proxy not started: {reason}")))
                .await;
            // Playtest C1: a taken port comes with the next free one, so
            // the UI can offer it at once (the example project has its own
            // fallback above).
            let in_use = matches!(&e, ProxyStartError::Bind { source, .. }
                if source.kind() == std::io::ErrorKind::AddrInUse);
            if in_use && inner.example.is_none() {
                let free = next_free_port(addr).await;
                inner
                    .ui
                    .deliver(EngineNotice::ProxyPortInUse { addr, free })
                    .await;
            }
            inner
                .ui
                .deliver(EngineNotice::Listener(ListenerState::Stopped {
                    addr,
                    reason,
                }))
                .await;
        }
    }
}
