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

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::{Duration, SystemTime};

use hexe_core::browser::launch::{self, LaunchPlan, PlanInput};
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
    /// Warning lines.
    pub warnings: Vec<String>,
    /// The exact argv, shell-quoted.
    pub argv: String,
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

    /// Tests: stands in a running browser's listener.
    #[cfg(test)]
    pub(super) fn set_live_for_test(&self, l: Option<Arc<ManagedListener>>) {
        *self.live.lock().unwrap_or_else(PoisonError::into_inner) = l;
    }

    /// `[browser]` as last configured.
    fn settings(&self) -> BrowserSettings {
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
            State::Planned { listener, .. } => listener.shutdown().await,
            State::Idle | State::Planning => {}
        }
        // Project close: throwaway profiles a crash left behind go too.
        sweep_orphans().await;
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
/// proxy (configured and bound) and the MCP server (bound or default).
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
            let found = tokio::task::spawn_blocking(move || {
                locate::locate(&settings.binary, &Env::current())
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
                if let State::Planned { listener, .. } = std::mem::take(&mut *state) {
                    drop(state);
                    listener.shutdown().await;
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
                if let State::Planned { listener, .. } = std::mem::take(&mut *state) {
                    listener.shutdown().await;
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
        Ok((plan, listener)) => {
            let id = inner.browser.next.fetch_add(1, Ordering::Relaxed) + 1;
            let view = BrowserPlanView {
                id,
                browser: plan.browser_line(),
                proxy: format!("127.0.0.1:{} (this browser only)", plan.port),
                profile: plan.profile_line(),
                trust: plan.trust.clone(),
                scope: plan.scope.clone(),
                warnings: plan.warnings.clone(),
                argv: plan.argv_display(),
            };
            let stats = listener.stats();
            *state = State::Planned {
                id,
                plan: Box::new(plan),
                listener,
                stats,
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
        hexe_core::project::manifest::MAX_MANIFEST,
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

async fn build_plan(inner: &Arc<Inner>) -> Result<(LaunchPlan, ManagedListener), String> {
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
    let (tx, rx) = mpsc::unbounded_channel();
    let own = OwnListeners::default();
    own.set(other_listeners(inner).await);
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
        },
    )
    .await
    .map_err(|e| format!("HEXE's browser listener did not start: {e}"))?;
    tokio::spawn(forward_events(inner.clone(), listener.port(), rx));
    let scope = inner.scope.get();
    let input = PlanInput {
        settings,
        project: dir,
        env: Env::current(),
        port: listener.port(),
        pin: trust::pin(&ca),
        ca_name: ca.common_name().to_owned(),
        scope_empty: scope.is_empty(),
        include_rules: scope.include.iter().filter(|r| r.enabled).count(),
        exclude_rules: scope.exclude.iter().filter(|r| r.enabled).count(),
        start_url: String::new(),
        upstream_unverified: !inner.options.upstream_tls_verify,
    };
    match launch::plan(input).await {
        Ok(plan) => Ok((plan, listener)),
        Err(why) => {
            listener.shutdown().await;
            Err(why)
        }
    }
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
            listener.shutdown().await;
            return Some(BrowserNotice::Unavailable(format!(
                "The browser did not start: {e}"
            )));
        }
    };
    let port = listener.port();
    let listener = Arc::new(listener);
    *inner
        .browser
        .live
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(listener.clone());
    let (close_tx, close_rx) = oneshot::channel();
    let task = tokio::spawn(supervise(
        inner.clone(),
        plan,
        running,
        listener,
        stats,
        close_rx,
    ));
    *state = State::Running {
        close: Some(close_tx),
        task,
    };
    tracing::info!(port, "managed browser started");
    Some(BrowserNotice::Started { port })
}

/// Owns a running browser until it is gone (module docs).
async fn supervise(
    inner: Arc<Inner>,
    plan: Box<LaunchPlan>,
    mut running: hexe_core::browser::process::Running,
    listener: Arc<ManagedListener>,
    stats: Arc<BrowserStats>,
    mut close: oneshot::Receiver<()>,
) {
    let stderr = running.stderr();
    let throwaway = plan.profile_mode == ProfileMode::Throwaway;
    let port = listener.port();
    let pid = running.pid();
    let mut tick = tokio::time::interval(STATUS_EVERY);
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
    // The browser is gone; only now does its listener close.
    *inner
        .browser
        .live
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = None;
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
mod tests {
    use super::*;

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
