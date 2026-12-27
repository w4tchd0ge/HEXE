//! The managed browser in the engine (Q10, `docs/design/managed-browser.md`).
//!
//! [`EngineHandle::browser_plan`] loads the project's own CA (blocking pool),
//! binds the managed listener (`127.0.0.1:0`), prepares the profile and the
//! exact argv, and answers [`BrowserNotice::Planned`] for the confirm
//! dialog (or [`BrowserNotice::Unavailable`] with the reason). Nothing runs
//! until [`EngineHandle::browser_launch`] confirms that plan;
//! [`EngineHandle::browser_cancel`] drops it (and closes its listener).
//!
//! A launched browser is owned by one task: it reports
//! [`BrowserNotice::Status`] every second (listener address, requests,
//! refusals), waits for the browser to exit or for a close
//! ([`EngineHandle::browser_close`], quitting, a project switch), terminates
//! the whole process group, **then** shuts the listener down (a browser
//! never outlives its listener), removes a throwaway profile and answers
//! [`BrowserNotice::Closed`]. One browser per project: a second launch says
//! [`BrowserNotice::AlreadyOpen`].
//!
//! The listener's exchanges go into the main proxy channel (history, the
//! UI, intercept see them as proxy rows tagged with its port); its upstream
//! errors are recorded here, tagged the same way.
//!
//! **Hexglass** (`docs/design/hexglass.md` §4, §5): with `[browser] extension`
//! on, the plan also starts the bridge (a fresh secret per launch, loopback,
//! [`super::bridge`]) beside the listener, writes the extension and
//! `bridge.json` into the profile, and names the bridge's port on the bypass
//! list and in HEXE's own ports the listener refuses. The bridge lives
//! exactly as long as the listener: a dropped or cancelled plan drops it, and
//! it is shut down when the browser is gone.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::{Duration, SystemTime};

use hexe_core::bridge::auth::Secret;
use hexe_core::bridge::server::{BridgeConfig, BridgeListener};
use hexe_core::browser::extension::{self, EXTENSION_ID};
use hexe_core::browser::launch::{self, BridgeSeed, LaunchPlan, PlanInput};
use hexe_core::browser::listener::{ListenerOptions, ManagedListener, FIRST_EXCHANGE_ID};
use hexe_core::browser::locate::{self, Env, Unavailable};
use hexe_core::browser::policy::{BrowserStats, LandingInfo, OwnListeners, Refusal};
use hexe_core::browser::process::{Scrollback, TERM_GRACE};
use hexe_core::browser::{profile, trust, BrowserSettings, ProfileMode};
use hexe_core::history::NewEntry;
use hexe_core::project::ProjectDir;
use hexe_core::EngineEvent;
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio::task::JoinHandle;

use super::notice::EngineNotice;
use super::{EngineHandle, Inner};

/// How often a running browser's numbers are sent.
const STATUS_EVERY: Duration = Duration::from_secs(1);
/// Stderr lines a status carries.
const STDERR_TAIL: usize = 20;
/// Refused hosts a status carries.
const HOSTS_SHOWN: usize = 50;

/// Everything the confirm dialog shows (note §3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserPlanView {
    /// The plan this answers ([`EngineHandle::browser_launch`] takes it).
    pub id: u64,
    /// `Browser` line: path and version.
    pub browser: String,
    /// `Proxy` line.
    pub proxy: String,
    /// `Profile` line.
    pub profile: String,
    /// `Trust` line.
    pub trust: String,
    /// `Outside scope` line.
    pub scope: String,
    /// `Extension` line: Hexglass and its control channel, or why not.
    pub extension: String,
    /// Warning lines.
    pub warnings: Vec<String>,
    /// The exact argv, shell-quoted.
    pub argv: String,
    /// The argv with Hexglass's flags taken out as one group (the confirm
    /// dialog draws it as one expandable token; `docs/ux/browser.md`).
    pub grouped: hexe_core::browser::args::GroupedArgv,
    /// One line per user extension the project turns on (BX-E): loaded
    /// with what it asks for, or why not. Names and manifest text are
    /// someone else's: escaped when drawn.
    pub user_extensions: Vec<String>,
    /// User extensions loaded by this plan (the `ext n` chip once it runs).
    pub user_loaded: usize,
    /// User extensions that are on but wait for the user's consent on this
    /// machine (a received project, changed files): asked before the
    /// confirm dialog.
    pub waiting: Vec<super::browser_ext::ExtView>,
}

/// A running browser's numbers (the Jobs strip).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserStatus {
    /// The listener's port.
    pub port: u16,
    /// The browser's process id.
    pub pid: u32,
    /// Requests the listener saw.
    pub requests: u64,
    /// Of those, refused.
    pub refused: u64,
    /// Of those, browser self-traffic.
    pub self_traffic: u64,
    /// Refused hosts (most first) with why and how often.
    pub hosts: Vec<(String, Refusal, u64)>,
    /// The last lines of the browser's stderr (untrusted text).
    pub stderr: Vec<String>,
    /// Kept or throwaway profile.
    pub throwaway: bool,
    /// `[proxy] upstream_tls_verify = false` (QA-1773): the strip says so.
    pub upstream_unverified: bool,
}

/// What the managed browser reports to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserNotice {
    /// A plan to confirm.
    Planned(Box<BrowserPlanView>),
    /// No plan: why, and what to do (one line).
    Unavailable(String),
    /// A browser of this project already runs.
    AlreadyOpen,
    /// The confirmed browser started.
    Started {
        /// The listener's port.
        port: u16,
        /// User extensions it loaded (BX-E).
        extensions: usize,
    },
    /// The running browser's numbers.
    Status(Box<BrowserStatus>),
    /// The browser is gone (`closed`, `exited with 1`, …).
    Closed(String),
    /// `browser.reset_profile` answered.
    ProfileReset(Result<(), String>),
    /// [`EngineHandle::browser_probe`] answered: a browser HEXE can start
    /// was found, or a few words on why not (`no Chromium found on this
    /// machine`). Nothing was started.
    Probed(Result<(), String>),
}

#[cfg_attr(test, allow(dead_code))]
/// Why HEXE's browser cannot be offered, in a few words for the tutorial's
/// last card and the walkthrough (the launch itself says it in full).
fn offer_reason(why: &Unavailable) -> String {
    match why {
        Unavailable::NotFound { .. } => "no Chromium found on this machine".to_owned(),
        Unavailable::BadBinary { .. } => "[browser] binary cannot be used".to_owned(),
        Unavailable::Confined { kind, .. } => format!("a {kind} build cannot be used"),
        Unavailable::NoDisplay => "no graphical display".to_owned(),
        Unavailable::Root => "HEXE runs as root".to_owned(),
        Unavailable::TooOld { .. } => "the browser found is too old".to_owned(),
        Unavailable::NoVersion { .. } => "the browser found cannot be used".to_owned(),
    }
}

/// The engine's managed-browser state.
#[derive(Default)]
pub(super) struct BrowserSlot {
    state: Mutex<State>,
    next: AtomicU64,
    settings: StdMutex<BrowserSettings>,
    /// The running browser's listener, for hot reloads.
    pub(super) live: StdMutex<Option<Arc<ManagedListener>>>,
    /// The running browser's Hexglass bridge address (one of HEXE's own
    /// listeners while it runs).
    live_bridge: StdMutex<Option<SocketAddr>>,
    /// The Chrome shortcuts the waiting plan wrote into the manifest.
    planned_shortcuts: StdMutex<Option<hexe_core::browser::extension::Shortcuts>>,
    /// User extensions the running browser loaded (BX-E, the `ext n` chip).
    pub(super) user_loaded: std::sync::atomic::AtomicUsize,
    /// Tests: the environment a plan sees (a fake browser on `PATH`).
    #[cfg(test)]
    env: StdMutex<Option<Env>>,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    /// Planning (between `browser_plan` and its answer).
    Planning,
    Planned {
        id: u64,
        plan: Box<LaunchPlan>,
        listener: ManagedListener,
        stats: Arc<BrowserStats>,
        /// Hexglass's bridge (dropped with the plan).
        bridge: Option<BridgeListener>,
    },
    Running {
        close: Option<oneshot::Sender<()>>,
        task: JoinHandle<()>,
    },
}

impl std::fmt::Debug for BrowserSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserSlot").finish_non_exhaustive()
    }
}

impl BrowserSlot {
    /// The running browser's listener address (the Apprentice driver refuses
    /// an endpoint pointed at it, QA-1747).
    pub(super) fn live_addr(&self) -> Option<SocketAddr> {
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|l| l.local_addr())
    }

    /// The running browser's Hexglass bridge address.
    pub(super) fn live_bridge_addr(&self) -> Option<SocketAddr> {
        *self
            .live_bridge
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn set_live_bridge(&self, addr: Option<SocketAddr>) {
        *self
            .live_bridge
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = addr;
    }

    /// Tests: stands in a running browser's listener.
    #[cfg(test)]
    pub(super) fn set_live_for_test(&self, l: Option<Arc<ManagedListener>>) {
        *self.live.lock().unwrap_or_else(PoisonError::into_inner) = l;
    }

    /// The environment a plan and a probe see.
    fn env(&self) -> Env {
        #[cfg(test)]
        if let Some(env) = self
            .env
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            return env;
        }
        Env::current()
    }

    /// `[browser]` as last configured.
    pub(super) fn settings(&self) -> BrowserSettings {
        self.settings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Closes a running browser and waits for its task (quit, project
    /// switch), within `bound`; a planned one is dropped.
    pub(super) async fn shutdown(&self, bound: Duration) {
        let state = std::mem::take(&mut *self.state.lock().await);
        match state {
            State::Running { close, task } => {
                if let Some(c) = close {
                    let _ = c.send(());
                }
                let _ = tokio::time::timeout(bound, task).await;
            }
            State::Planned {
                plan,
                listener,
                bridge,
                ..
            } => close_planned(self, Some(&plan), listener, bridge).await,
            State::Idle | State::Planning => {}
        }
        // Project close: throwaway profiles a crash left behind go too.
        sweep_orphans().await;
    }
}

/// An [`EngineHandle`] over `inner`.
fn handle_of(inner: &Arc<Inner>) -> EngineHandle {
    EngineHandle {
        inner: inner.clone(),
    }
}

/// Closes a plan's listener and bridge (the plan was cancelled, replaced or
/// failed): the bridge leaves HEXE's own listeners, and `bridge.json` with
/// its now dead secret is removed from the profile.
async fn close_planned(
    slot: &BrowserSlot,
    plan: Option<&LaunchPlan>,
    listener: ManagedListener,
    bridge: Option<BridgeListener>,
) {
    if let Some(b) = bridge {
        slot.set_live_bridge(None);
        b.shutdown().await;
    }
    listener.shutdown().await;
    if let Some(plan) = plan {
        remove_bridge_file(plan.profile.path.clone()).await;
    }
}

/// Removes `bridge.json` from `profile` (blocking pool; logged on failure).
async fn remove_bridge_file(profile: std::path::PathBuf) {
    let done = tokio::task::spawn_blocking(move || extension::remove_bridge_file(&profile)).await;
    if let Ok(Err(e)) = done {
        tracing::warn!(error = %e, "could not remove Hexglass's bridge.json");
    }
}

/// Removes throwaway profiles whose HEXE is gone (QA-1769), on the blocking
/// pool: at engine start, on project close and after a browser closes.
pub(super) async fn sweep_orphans() {
    let removed = tokio::task::spawn_blocking(profile::sweep)
        .await
        .unwrap_or_default();
    if !removed.is_empty() {
        tracing::info!(
            count = removed.len(),
            "removed throwaway browser profiles left behind"
        );
    }
}

/// HEXE's other listeners the managed listener refuses (QA-1770): the main
/// proxy (configured and bound), the MCP server (bound or default) and, while
/// the browser runs, Hexglass's bridge.
async fn other_listeners(inner: &Arc<Inner>) -> Vec<SocketAddr> {
    let handle = EngineHandle {
        inner: inner.clone(),
    };
    let mut addrs: Vec<SocketAddr> = handle
        .apprentice()
        .own_listeners()
        .into_iter()
        .map(|o| o.addr)
        .collect();
    let bound = {
        let slot = inner.proxy.lock().await;
        slot.running.as_ref().map(super::ProxyHandle::local_addr)
    };
    addrs.extend(bound);
    addrs
}

impl EngineHandle {
    /// Hot-reloads `[browser]`: used by the next plan; a running browser's
    /// `block_out_of_scope` changes at once.
    pub fn browser_configure(&self, settings: BrowserSettings) {
        let slot = &self.inner.browser;
        if let Some(l) = slot
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            l.set_block_out_of_scope(settings.block_out_of_scope);
        }
        *slot.settings.lock().unwrap_or_else(PoisonError::into_inner) = settings;
    }

    // Not called under test (the answer depends on the machine).
    #[cfg_attr(test, allow(dead_code))]
    /// Looks for a browser HEXE could start, without planning a launch
    /// (no listener, no profile, nothing run): the file checks of
    /// [`locate::locate`] on the blocking pool. Answered by
    /// [`BrowserNotice::Probed`]; the tutorial's last card and the
    /// walkthrough lead with HEXE's browser or say why not (playtest B4).
    pub fn browser_probe(&self) {
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let settings = inner.browser.settings();
            let env = inner.browser.env();
            let found = tokio::task::spawn_blocking(move || {
                locate::locate(&settings.binary, &env)
                    .map(|_| ())
                    .map_err(|why| offer_reason(&why))
            })
            .await
            // A failed task says nothing either way: the offer stays.
            .unwrap_or(Ok(()));
            inner
                .ui
                .deliver(EngineNotice::Browser(BrowserNotice::Probed(found)))
                .await;
        });
    }

    /// Plans a launch (see the module docs); answered by
    /// [`BrowserNotice::Planned`], [`BrowserNotice::Unavailable`] or
    /// [`BrowserNotice::AlreadyOpen`].
    pub fn browser_plan(&self) {
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let notice = plan_into(&inner).await;
            inner.ui.deliver(EngineNotice::Browser(notice)).await;
        });
    }

    /// Starts the confirmed plan `id` (ignored when it is not the plan
    /// waiting).
    pub fn browser_launch(&self, id: u64) {
        let inner = self.inner.clone();
        tokio::spawn(async move {
            if let Some(n) = launch_planned(&inner, id).await {
                inner.ui.deliver(EngineNotice::Browser(n)).await;
            }
        });
    }

    /// Drops the plan `id` (the dialog was cancelled): its listener closes,
    /// a throwaway profile is removed.
    pub fn browser_cancel(&self, id: u64) {
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let mut state = inner.browser.state.lock().await;
            if matches!(&*state, State::Planned { id: p, .. } if *p == id) {
                if let State::Planned {
                    plan,
                    listener,
                    bridge,
                    ..
                } = std::mem::take(&mut *state)
                {
                    drop(state);
                    close_planned(&inner.browser, Some(&plan), listener, bridge).await;
                }
            }
        });
    }

    /// Closes the running browser (`SIGTERM` to its group, `SIGKILL` after
    /// 3 s); answered by [`BrowserNotice::Closed`] when it is gone.
    pub fn browser_close(&self) {
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let mut state = inner.browser.state.lock().await;
            if let State::Running { close, .. } = &mut *state {
                if let Some(c) = close.take() {
                    let _ = c.send(());
                }
            }
        });
    }

    /// Deletes the project's kept browser profile (refused while the
    /// browser runs); answered by [`BrowserNotice::ProfileReset`].
    pub fn browser_reset_profile(&self) {
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let result = reset_profile(&inner).await;
            inner
                .ui
                .deliver(EngineNotice::Browser(BrowserNotice::ProfileReset(result)))
                .await;
        });
    }
}

async fn reset_profile(inner: &Arc<Inner>) -> Result<(), String> {
    let state = inner.browser.state.lock().await;
    if matches!(&*state, State::Running { .. } | State::Planned { .. }) {
        return Err("Close HEXE's browser first".to_owned());
    }
    let Some(dir) = project_dir(inner) else {
        return Err("No project directory".to_owned());
    };
    tokio::task::spawn_blocking(move || profile::reset_project(&dir))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Could not delete the browser profile: {e}"))
}

fn project_dir(inner: &Inner) -> Option<ProjectDir> {
    inner
        .options
        .paths
        .as_ref()
        .map(|p| ProjectDir::new(p.project_dir.clone()))
}

/// Builds a plan into the slot; the notice to send.
async fn plan_into(inner: &Arc<Inner>) -> BrowserNotice {
    {
        let mut state = inner.browser.state.lock().await;
        match &*state {
            State::Running { .. } => return BrowserNotice::AlreadyOpen,
            // A plan already waiting (or being made) is replaced.
            State::Planned { .. } => {
                if let State::Planned {
                    plan,
                    listener,
                    bridge,
                    ..
                } = std::mem::take(&mut *state)
                {
                    close_planned(&inner.browser, Some(&plan), listener, bridge).await;
                }
            }
            State::Planning => return BrowserNotice::AlreadyOpen,
            State::Idle => {}
        }
        *state = State::Planning;
    }
    let result = build_plan(inner).await;
    let mut state = inner.browser.state.lock().await;
    match result {
        Ok(((plan, listener, bridge), ext)) => {
            let id = inner.browser.next.fetch_add(1, Ordering::Relaxed) + 1;
            let view = BrowserPlanView {
                id,
                browser: plan.browser_line(),
                proxy: format!("127.0.0.1:{} (this browser only)", plan.port),
                profile: plan.profile_line(),
                trust: plan.trust.clone(),
                scope: plan.scope.clone(),
                extension: plan.extension.clone(),
                warnings: plan.warnings.clone(),
                argv: plan.argv_display(),
                grouped: plan.argv_grouped(),
                user_extensions: user_ext_lines(&plan, ext.lines),
                user_loaded: plan.user_loaded(),
                waiting: ext.waiting,
            };
            let stats = listener.stats();
            // HEXE's own from now on: the Apprentice refuses it while the
            // dialog waits, not only once the browser runs.
            inner
                .browser
                .set_live_bridge(bridge.as_ref().map(BridgeListener::local_addr));
            *state = State::Planned {
                id,
                plan: Box::new(plan),
                listener,
                stats,
                bridge,
            };
            BrowserNotice::Planned(Box::new(view))
        }
        Err(why) => {
            *state = State::Idle;
            BrowserNotice::Unavailable(why)
        }
    }
}

/// The project's name from its manifest (blocking), else its folder's.
fn project_name(dir: &ProjectDir) -> String {
    let from_manifest = hexe_core::project::fsutil::read_bounded(
        &dir.manifest(),
        hexe_core::project::manifest::MAX_MANIFEST_READ,
    )
    .ok()
    .and_then(|b| String::from_utf8(b).ok())
    .and_then(|t| hexe_core::project::Manifest::parse(&t).ok())
    .map(|p| p.manifest.name);
    from_manifest.filter(|n| !n.is_empty()).unwrap_or_else(|| {
        dir.path()
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    })
}

/// A plan, its listener and (when Hexglass loads) its bridge.
type Built = (LaunchPlan, ManagedListener, Option<BridgeListener>);

/// Starts Hexglass's bridge for the project named `project`, with a fresh
/// secret. `None` (logged) when it cannot start: the browser then launches
/// without the extension and the plan says so.
async fn start_bridge(inner: &Arc<Inner>, project: String) -> Option<(BridgeListener, Secret)> {
    let secret = match Secret::generate() {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(error = %e, "Hexglass bridge: no secret");
            return None;
        }
    };
    let handle = EngineHandle {
        inner: inner.clone(),
    };
    let config = BridgeConfig {
        secret: secret.clone(),
        extension_id: EXTENSION_ID.to_owned(),
    };
    inner.bridge.launched(&project, None);
    match super::bridge::start(handle, project, config).await {
        Ok(b) => {
            // Late answers (the operator's scope decision) go to this one.
            inner.bridge.set_pusher(Some(b.pusher()));
            Some((b, secret))
        }
        Err(e) => {
            tracing::warn!(error = %e, "Hexglass bridge did not start");
            None
        }
    }
}

async fn build_plan(inner: &Arc<Inner>) -> Result<(Built, ExtPlan), String> {
    let Some(dir) = project_dir(inner) else {
        return Err("No project directory · HEXE's browser keeps its CA in the project".to_owned());
    };
    let settings = inner.browser.settings();
    let ca_dir = dir.clone();
    let (ca, project) = tokio::task::spawn_blocking(move || {
        trust::load_or_create(&ca_dir).map(|ca| (ca, project_name(&ca_dir)))
    })
    .await
    .map_err(|e| format!("CA task failed: {e}"))?
    .map_err(|e| format!("The project CA is unavailable: {e}"))?;
    let bridge = if settings.extension {
        start_bridge(inner, project.clone()).await
    } else {
        None
    };
    let (tx, rx) = mpsc::unbounded_channel();
    let own = OwnListeners::default();
    let mut others = other_listeners(inner).await;
    others.extend(bridge.as_ref().map(|(b, _)| b.local_addr()));
    own.set(others);
    let listener = ManagedListener::start(
        ca.clone(),
        inner.scope.clone(),
        inner.intercept_hooks.clone(),
        tx,
        ListenerOptions {
            listen: std::net::SocketAddr::from(([127, 0, 0, 1], 0)),
            block_out_of_scope: settings.block_out_of_scope,
            landing: LandingInfo {
                project,
                ca_name: ca.common_name().to_owned(),
                ca_pem: ca.cert_pem().to_owned(),
            },
            client: super::client_config(inner),
            first_exchange_id: FIRST_EXCHANGE_ID,
            own_listeners: own,
            pages: inner.pages.clone(),
            rewriter: inner.rewriter(),
        },
    )
    .await
    .map_err(|e| format!("HEXE's browser listener did not start: {e}"))?;
    let (bridge, seed) = match bridge {
        Some((b, secret)) => {
            let shortcuts = inner.bridge.shortcuts();
            *inner
                .browser
                .planned_shortcuts
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(shortcuts.clone());
            let seed = BridgeSeed {
                port: b.local_addr().port(),
                secret,
                shortcuts,
            };
            (Some(b), Some(seed))
        }
        None => (None, None),
    };
    tokio::spawn(forward_events(inner.clone(), listener.port(), rx));
    let scope = inner.scope.get();
    // BX-E: the project's extensions allowed for their current files load;
    // the rest are lines, or wait for the question.
    let i2 = inner.clone();
    let s2 = settings.clone();
    let (to_load, ext_lines, waiting, report) =
        tokio::task::spawn_blocking(move || super::browser_ext::plan_list(&i2, &s2))
            .await
            .unwrap_or_default();
    if !report.views.is_empty() || !report.unlisted.is_empty() {
        inner
            .ui
            .deliver(EngineNotice::BrowserExtensions(Arc::new(report)))
            .await;
    }
    let input = PlanInput {
        settings,
        project: dir,
        env: inner.browser.env(),
        port: listener.port(),
        pin: trust::pin(&ca),
        ca_name: ca.common_name().to_owned(),
        scope_empty: scope.is_empty(),
        include_rules: scope.include.iter().filter(|r| r.enabled).count(),
        exclude_rules: scope.exclude.iter().filter(|r| r.enabled).count(),
        start_url: String::new(),
        upstream_unverified: !inner.options.upstream_tls_verify,
        bridge: seed,
        user_extensions: to_load,
    };
    match launch::plan(input).await {
        Ok(plan) => {
            // Not loaded (off, Google Chrome, not written): no bridge either.
            let bridge = match bridge {
                Some(b) if !plan.extension_loaded => {
                    b.shutdown().await;
                    None
                }
                b => b,
            };
            Ok((
                (plan, listener, bridge),
                ExtPlan {
                    lines: ext_lines,
                    waiting,
                },
            ))
        }
        Err(why) => {
            close_planned(&inner.browser, None, listener, bridge).await;
            Err(why)
        }
    }
}

/// What a plan says about the project's user extensions besides what it
/// loads (BX-E).
struct ExtPlan {
    /// Lines for entries not loaded (refused, not listed, waiting).
    lines: Vec<String>,
    /// Entries waiting for the user's question.
    waiting: Vec<super::browser_ext::ExtView>,
}

/// The confirm dialog's user-extension lines: what the plan loaded (name,
/// version, permissions) or why not, then `others`.
fn user_ext_lines(plan: &LaunchPlan, others: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = plan
        .user_extensions
        .iter()
        .map(|(name, r)| match r {
            Ok(i) => format!(
                "{name} {} · {} · allowed on this machine",
                i.manifest.version,
                i.manifest.permissions_line()
            ),
            Err(why) => format!("{name} · not loaded · {why}"),
        })
        .collect();
    out.extend(others);
    out
}

/// Moves the listener's events into the main proxy channel. An upstream
/// error carrying a request is recorded here, tagged with the listener's
/// port, and forwarded without the request (so the recorder does not store
/// it a second time, untagged); the UI still gets its notice.
async fn forward_events(
    inner: Arc<Inner>,
    port: u16,
    mut rx: mpsc::UnboundedReceiver<EngineEvent>,
) {
    while let Some(event) = rx.recv().await {
        let event = match event {
            EngineEvent::ProxyError(mut e) if e.request.is_some() => {
                if let (Some(store), Some(mut entry)) = (
                    inner.history.as_ref(),
                    NewEntry::from_proxy_error((*e).clone(), SystemTime::now()),
                ) {
                    entry.listener_port = Some(port);
                    if let Err(err) = store.insert(vec![entry]).await {
                        tracing::warn!(error = %err, "could not record a browser proxy error");
                    }
                }
                e.request = None;
                EngineEvent::ProxyError(e)
            }
            other => other,
        };
        if inner.events.send(event).is_err() {
            return;
        }
    }
}

/// Starts plan `id`; the notice to send (none when it was not the plan).
async fn launch_planned(inner: &Arc<Inner>, id: u64) -> Option<BrowserNotice> {
    let mut state = inner.browser.state.lock().await;
    if !matches!(&*state, State::Planned { id: p, .. } if *p == id) {
        return None;
    }
    let State::Planned {
        plan,
        listener,
        stats,
        bridge,
        ..
    } = std::mem::take(&mut *state)
    else {
        return None;
    };
    // Spawned here, on an async task (not the blocking pool): `setpriv`'s
    // parent-death signal follows the spawning thread.
    let running = match plan.spawn() {
        Ok(r) => r,
        Err(e) => {
            drop(state);
            close_planned(&inner.browser, Some(&plan), listener, bridge).await;
            return Some(BrowserNotice::Unavailable(format!(
                "The browser did not start: {e}"
            )));
        }
    };
    let port = listener.port();
    let extensions = plan.user_loaded();
    inner
        .browser
        .user_loaded
        .store(extensions, Ordering::Relaxed);
    let listener = Arc::new(listener);
    *inner
        .browser
        .live
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(listener.clone());
    inner
        .browser
        .set_live_bridge(bridge.as_ref().map(BridgeListener::local_addr));
    // The shortcuts this browser's manifest carries: a keymap change while
    // it runs applies at the next launch, and the app says so once.
    let planned = inner
        .browser
        .planned_shortcuts
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let project = inner.bridge.project();
    inner
        .bridge
        .launched(&project, planned.filter(|_| bridge.is_some()));
    let (close_tx, close_rx) = oneshot::channel();
    let task = tokio::spawn(supervise(
        inner.clone(),
        plan,
        running,
        listener,
        stats,
        bridge,
        close_rx,
    ));
    *state = State::Running {
        close: Some(close_tx),
        task,
    };
    tracing::info!(port, "managed browser started");
    Some(BrowserNotice::Started { port, extensions })
}

/// Owns a running browser until it is gone (module docs).
async fn supervise(
    inner: Arc<Inner>,
    plan: Box<LaunchPlan>,
    mut running: hexe_core::browser::process::Running,
    listener: Arc<ManagedListener>,
    stats: Arc<BrowserStats>,
    bridge: Option<BridgeListener>,
    mut close: oneshot::Receiver<()>,
) {
    let stderr = running.stderr();
    let throwaway = plan.profile_mode == ProfileMode::Throwaway;
    let port = listener.port();
    let pid = running.pid();
    let mut tick = tokio::time::interval(STATUS_EVERY);
    // The last `event.status` pushed: a changed one goes out at most once a
    // tick (`docs/ux/hexglass.md` §1.1, counts at most 1/s).
    let mut pushed = bridge
        .as_ref()
        .map(|_| super::bridge::status_body(&handle_of(&inner), &inner.bridge.project()));
    let ended = loop {
        tokio::select! {
            status = running.wait() => {
                break Some(match status {
                    Ok(s) if s.success() => "closed".to_owned(),
                    Ok(s) => match s.code() {
                        Some(c) => format!("exited with {c}"),
                        None => "ended by a signal".to_owned(),
                    },
                    Err(e) => format!("lost: {e}"),
                });
            }
            // A close (or the engine's shutdown dropping the sender).
            _ = &mut close => break None,
            _ = tick.tick() => {
                // A proxy restarted or an MCP server started since launch is
                // refused too (QA-1770).
                listener.set_other_listeners(other_listeners(&inner).await);
                let mut status = status_of(&stats, &stderr, port, pid, throwaway);
                status.upstream_unverified = !inner.options.upstream_tls_verify;
                inner.ui.offer(EngineNotice::Browser(BrowserNotice::Status(Box::new(status))));
                if let Some(b) = &bridge {
                    let now = super::bridge::status_body(&handle_of(&inner), &inner.bridge.project());
                    for push in super::bridge::changes(pushed.as_ref(), &now) {
                        b.push(push.0, push.1);
                    }
                    pushed = Some(now);
                }
            }
        }
    };
    let why = match ended {
        Some(why) => why,
        None => {
            running.terminate(TERM_GRACE).await;
            "closed".to_owned()
        }
    };
    // The browser is gone; only now do its listener and bridge close.
    *inner
        .browser
        .live
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = None;
    inner.browser.set_live_bridge(None);
    inner.browser.user_loaded.store(0, Ordering::Relaxed);
    inner.bridge.launched("", None);
    if let Some(b) = bridge {
        b.shutdown().await;
        remove_bridge_file(plan.profile.path.clone()).await;
    }
    match Arc::try_unwrap(listener) {
        Ok(l) => l.shutdown().await,
        Err(l) => drop(l),
    }
    // A throwaway profile goes with the plan; one a straggling browser
    // process kept writing to is removed again, and leftovers of earlier
    // crashed sessions are swept (QA-1769).
    let leftover = throwaway.then(|| plan.profile.path.clone());
    drop(plan);
    if let Some(path) = leftover {
        let _ = tokio::task::spawn_blocking(move || {
            if path.exists() {
                let _ = std::fs::remove_dir_all(&path);
            }
        })
        .await;
    }
    sweep_orphans().await;
    let last_err = stderr.tail(3);
    if why != "closed" && !last_err.is_empty() {
        tracing::info!(?last_err, "managed browser ended");
    }
    // QA-1971: a browser that failed says why (its last stderr line,
    // bounded; untrusted text, the UI escapes it).
    let why = with_reason(why, &last_err);
    {
        let mut state = inner.browser.state.lock().await;
        if matches!(&*state, State::Running { .. }) {
            *state = State::Idle;
        }
    }
    inner
        .ui
        .deliver(EngineNotice::Browser(BrowserNotice::Closed(why)))
        .await;
}

/// Longest stderr reason carried on [`BrowserNotice::Closed`] (chars).
const REASON_CHARS: usize = 160;

/// `why` plus the browser's own last stderr line when it did not close
/// normally (`exited with 1 · Missing X server or $DISPLAY`). Chromium's
/// log prefix (`[pid:tid:date:ERROR:file.cc(12)] `) is dropped; the text
/// stays untrusted (the UI escapes it).
fn with_reason(why: String, tail: &[String]) -> String {
    if why == "closed" {
        return why;
    }
    let Some(line) = tail.iter().rev().map(|l| l.trim()).find(|l| !l.is_empty()) else {
        return why;
    };
    let line = match (line.starts_with('['), line.find("] ")) {
        (true, Some(i)) => line.get(i + 2..).unwrap_or(line).trim(),
        _ => line,
    };
    if line.is_empty() {
        return why;
    }
    let mut cut: String = line.chars().take(REASON_CHARS).collect();
    if line.chars().count() > REASON_CHARS {
        cut.push('…');
    }
    format!("{why} · {cut}")
}

fn status_of(
    stats: &BrowserStats,
    stderr: &Scrollback,
    port: u16,
    pid: u32,
    throwaway: bool,
) -> BrowserStatus {
    let snap = stats.snapshot();
    let mut hosts = snap.hosts;
    hosts.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    hosts.truncate(HOSTS_SHOWN);
    BrowserStatus {
        port,
        pid,
        requests: snap.requests,
        refused: snap.refused,
        self_traffic: snap.self_traffic,
        hosts,
        stderr: stderr.tail(STDERR_TAIL),
        throwaway,
        upstream_unverified: false,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::testkit::engine::RealEngine;

    /// A fake Chromium on a private `PATH`: answers `--version`, otherwise
    /// runs for `secs` seconds (the "browser window").
    fn fake_browser(dir: &std::path::Path, secs: u32) -> Env {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("chromium");
        std::fs::write(
            &p,
            format!(
                "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'Chromium 156.0.1.2'; exit 0; fi\n\
                 exec sleep {secs}\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        Env {
            path: Some(dir.as_os_str().to_owned()),
            has_display: true,
            is_root: false,
            home: None,
        }
    }

    async fn plan(rig: &mut RealEngine) -> BrowserPlanView {
        rig.engine.handle().browser_plan();
        match rig
            .wait_for("a plan", |n| {
                matches!(
                    n,
                    EngineNotice::Browser(
                        BrowserNotice::Planned(_) | BrowserNotice::Unavailable(_)
                    )
                )
            })
            .await
        {
            EngineNotice::Browser(BrowserNotice::Planned(v)) => *v,
            other => panic!("{other:?}"),
        }
    }

    /// The bridge port named on the plan's `Extension` line.
    fn bridge_port(view: &BrowserPlanView) -> u16 {
        let rest = view
            .extension
            .split("channel 127.0.0.1:")
            .nth(1)
            .unwrap_or_else(|| panic!("{}", view.extension));
        rest.split(' ').next().unwrap().parse().unwrap()
    }

    async fn listening(port: u16) -> bool {
        tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
    }

    /// Up to 3 s for `port` to stop listening.
    async fn closes(port: u16) -> bool {
        for _ in 0..crate::testkit::engine::polls(50) {
            if !listening(port).await {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    fn bridge_file(rig: &RealEngine) -> serde_json::Value {
        let text = std::fs::read_to_string(bridge_path(rig)).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    fn bridge_path(rig: &RealEngine) -> std::path::PathBuf {
        let profile = ProjectDir::new(
            rig.engine
                .handle()
                .inner
                .options
                .paths
                .as_ref()
                .unwrap()
                .project_dir
                .clone(),
        )
        .browser_profile_dir();
        extension::dir(&profile).join(extension::BRIDGE_FILE)
    }

    /// BX2 (`docs/design/hexglass.md` §4, §12): the bridge starts with the
    /// plan, is named on the `Extension` line and in `bridge.json`, closes
    /// with a cancelled plan, gets a new port and secret on the next plan,
    /// is one of HEXE's own listeners while the browser runs, and closes
    /// when the browser is closed or exits on its own.
    #[tokio::test]
    async fn the_bridge_lives_and_dies_with_the_browser() {
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let bin = tempfile::tempdir().unwrap();
        *handle.inner.browser.env.lock().unwrap() = Some(fake_browser(bin.path(), 30));

        // Planned: listening, named, written. Cancelled: closed.
        let first = plan(&mut rig).await;
        let port = bridge_port(&first);
        assert!(listening(port).await);
        assert!(
            first.argv.contains(&format!("127.0.0.1:{port}")),
            "{}",
            first.argv
        );
        let file = bridge_file(&rig);
        assert_eq!(file["port"], port);
        let secret = file["secret"].as_str().unwrap().to_owned();
        // QA (BX2): HEXE's own while the dialog waits, not only once running.
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        assert_eq!(handle.inner.browser.live_bridge_addr(), Some(addr));
        assert!(handle
            .apprentice()
            .own_listeners()
            .iter()
            .any(|o| o.addr == addr));
        handle.browser_cancel(first.id);
        assert!(closes(port).await, "a cancelled plan closes its bridge");
        assert_eq!(handle.inner.browser.live_bridge_addr(), None);
        assert!(!bridge_path(&rig).exists(), "its dead secret is removed");

        // A new plan: a new port and secret; launched, it is HEXE's own.
        // A plan replaced by another: the first one's bridge closes.
        let replaced = plan(&mut rig).await;
        let port_r = bridge_port(&replaced);
        let second = plan(&mut rig).await;
        let port2 = bridge_port(&second);
        assert!(closes(port_r).await, "a replaced plan closes its bridge");
        assert_ne!(port2, port);
        assert_eq!(bridge_file(&rig)["port"], port2);
        assert_ne!(bridge_file(&rig)["secret"].as_str().unwrap(), secret);
        handle.browser_launch(second.id);
        rig.wait_for("started", |n| {
            matches!(n, EngineNotice::Browser(BrowserNotice::Started { .. }))
        })
        .await;
        let addr = SocketAddr::from(([127, 0, 0, 1], port2));
        assert_eq!(handle.inner.browser.live_bridge_addr(), Some(addr));
        assert!(handle
            .apprentice()
            .own_listeners()
            .iter()
            .any(|o| o.addr == addr));
        assert!(listening(port2).await);
        handle.browser_close();
        rig.wait_for("closed", |n| {
            matches!(n, EngineNotice::Browser(BrowserNotice::Closed(_)))
        })
        .await;
        assert!(closes(port2).await, "a closed browser closes its bridge");
        assert_eq!(handle.inner.browser.live_bridge_addr(), None);
        assert!(!bridge_path(&rig).exists());

        // A browser that exits on its own takes its bridge with it.
        *handle.inner.browser.env.lock().unwrap() = Some(fake_browser(bin.path(), 1));
        let third = plan(&mut rig).await;
        let port3 = bridge_port(&third);
        handle.browser_launch(third.id);
        rig.wait_for("exited", |n| {
            matches!(n, EngineNotice::Browser(BrowserNotice::Closed(_)))
        })
        .await;
        assert!(closes(port3).await, "an exited browser closes its bridge");

        // A plan dropped by a project close (the slot's shutdown) too.
        let fourth = plan(&mut rig).await;
        let port4 = bridge_port(&fourth);
        handle.inner.browser.shutdown(Duration::from_secs(5)).await;
        assert!(closes(port4).await, "a dropped plan closes its bridge");
        rig.shutdown(Duration::from_secs(5)).await;
    }

    /// `[browser] extension = false`: no bridge, Q10's argv, the line says so.
    #[tokio::test]
    async fn extension_off_starts_no_bridge() {
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let bin = tempfile::tempdir().unwrap();
        *handle.inner.browser.env.lock().unwrap() = Some(fake_browser(bin.path(), 30));
        handle.browser_configure(BrowserSettings {
            extension: false,
            ..BrowserSettings::default()
        });
        let view = plan(&mut rig).await;
        assert_eq!(view.extension, launch::EXTENSION_OFF);
        assert!(
            view.argv.contains(" --disable-extensions "),
            "{}",
            view.argv
        );
        assert!(!view.argv.contains("hexglass"), "{}", view.argv);
        handle.browser_launch(view.id);
        rig.wait_for("started", |n| {
            matches!(n, EngineNotice::Browser(BrowserNotice::Started { .. }))
        })
        .await;
        assert_eq!(handle.inner.browser.live_bridge_addr(), None);
        handle.browser_close();
        rig.wait_for("closed", |n| {
            matches!(n, EngineNotice::Browser(BrowserNotice::Closed(_)))
        })
        .await;
        rig.shutdown(Duration::from_secs(5)).await;
    }

    /// QA-1971: a failed start carries the browser's own reason, bounded,
    /// Chromium's log prefix dropped; a normal close carries none.
    #[test]
    fn a_failed_browser_says_why() {
        let tail = vec![
            String::new(),
            "[4242:4242:1120/101010.123:ERROR:ozone_platform_x11.cc(244)] Missing X server or \
             $DISPLAY"
                .to_owned(),
            "  ".to_owned(),
        ];
        assert_eq!(
            with_reason("exited with 1".into(), &tail),
            "exited with 1 · Missing X server or $DISPLAY"
        );
        assert_eq!(with_reason("closed".into(), &tail), "closed");
        assert_eq!(with_reason("exited with 1".into(), &[]), "exited with 1");
        let long = vec!["x".repeat(500)];
        let r = with_reason("ended by a signal".into(), &long);
        assert!(r.ends_with('…'));
        assert!(r.chars().count() < 200, "{r}");
    }
}
