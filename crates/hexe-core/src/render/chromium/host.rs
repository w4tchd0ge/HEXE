//! The browser host (R5, design §4.6.9): one long-lived task that owns at
//! most one Chromium process and runs one page render at a time.
//!
//! - **Launch** ([`launch`]): fresh profile, command line from
//!   [`super::args`] (checked against the forbidden flags, logged once at
//!   debug level), the process in its network namespace, the CDP bridge,
//!   chromiumoxide connected to the bridge, its `Handler` drained in its
//!   own task. The first command (`Browser.setDownloadBehavior(deny)`)
//!   proves the browser is up; when it is not, the browser's last log
//!   lines say why ([`classify_failure`]), and a sandbox that cannot start
//!   makes the renderer unavailable.
//! - **Per render** ([`Host::render`]): a new `about:blank` target, the
//!   lockdown order of [`super::lockdown`], a hard timeout, and the target
//!   closed afterwards whatever happened ("page recycle"); a target that
//!   will not close restarts the browser.
//! - **Crash**: the handler task ending, the bridge closing or the process
//!   exiting marks the browser dead; the next render starts a new one.
//!   [`MAX_CRASHES`] crashes in a row without a good render make the
//!   renderer unavailable until the settings change.
//! - **Idle**: a browser unused for [`IDLE_SHUTDOWN`] is shut down.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use chromiumoxide::cdp::browser_protocol::browser::{
    SetDownloadBehaviorBehavior, SetDownloadBehaviorParams,
};
use chromiumoxide::cdp::browser_protocol::emulation::{
    SetDeviceMetricsOverrideParams, SetScriptExecutionDisabledParams,
};
use chromiumoxide::cdp::browser_protocol::fetch::{
    self, EventRequestPaused, FailRequestParams, FulfillRequestParams, HeaderEntry, RequestPattern,
    RequestStage,
};
use chromiumoxide::cdp::browser_protocol::network::{
    self, BlockPattern, ErrorReason, ResourceType, SetBlockedUrLsParams,
    SetBypassServiceWorkerParams,
};

/// Schemes blocked by `Network.setBlockedURLs` (QA-511); `data:` and
/// `about:` are not network loads and stay allowed. The hard URL block
/// pre-empts `Fetch`, so it is only used when images are never served
/// (`none`, or no source): see [`FETCH_ONLY_SCHEMES`].
pub const BLOCKED_SCHEMES: [&str; 5] = ["http", "https", "ws", "wss", "ftp"];

/// Schemes still hard-blocked when images may be served from history (R6):
/// `http`/`https` are left for the `Fetch` layer (so image requests pause
/// there and are fulfilled from history or failed), while `ws`/`wss`/`ftp`
/// — never images and not handled by our `Fetch` logic — stay blocked at
/// the URL layer. Network prediction is off in the profile, so prefetch and
/// preconnect never fire regardless.
pub const FETCH_ONLY_SCHEMES: [&str; 3] = ["ws", "wss", "ftp"];
use chromiumoxide::cdp::browser_protocol::page::{
    CaptureScreenshotFormat, CaptureScreenshotParams, EventFrameNavigated,
    EventFrameRequestedNavigation, EventLoadEventFired, EventWindowOpen, FrameId,
    GetFrameTreeParams, GetLayoutMetricsParams, NavigateParams, SetDocumentContentParams, Viewport,
};
use chromiumoxide::cdp::browser_protocol::target::{CloseTargetParams, CreateTargetParams};
use chromiumoxide::handler::HandlerConfig;
use chromiumoxide::listeners::EventStream;
use chromiumoxide::{Browser, Page};
use futures_util::StreamExt;
use tokio::io::AsyncReadExt;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::args::{check_argv, command_line, Isolation, ENV_REMOVED};
use super::bridge::{self, Bridge};
use super::lockdown::{
    decide, render_page, Capture, Decision, PageDriver, PageError, Resource, Shot, VIEWPORT_HEIGHT,
};
use super::profile::Profile;
use crate::render::{ImageOrigin, ImagePolicy, ImageSource, Why};
use base64::prelude::{Engine as _, BASE64_STANDARD};

/// How long a launch may take until the browser answers.
pub const LAUNCH_TIMEOUT: Duration = Duration::from_secs(20);

/// How long opening or closing a page may take before the browser is
/// considered stuck and restarted.
pub const PAGE_TIMEOUT: Duration = Duration::from_secs(5);

/// Longest wait for a page's load event (its requests all fail at once,
/// so this is only reached by a page that keeps loading).
pub const LOAD_WAIT: Duration = Duration::from_secs(3);

/// Pause after the load event before measuring the page.
pub const SETTLE: Duration = Duration::from_millis(150);

/// A browser unused this long is shut down.
pub const IDLE_SHUTDOWN: Duration = Duration::from_secs(120);

/// Crashes in a row (without a good render between) after which the
/// renderer is unavailable.
pub const MAX_CRASHES: u32 = 3;

/// Bytes of the browser's log kept for error messages.
const LOG_TAIL: usize = 8 * 1024;

/// Longest reason shown, characters.
const DETAIL_CHARS: usize = 100;

/// Which browser to start, and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    /// The browser executable.
    pub browser: PathBuf,
    /// Namespace wrappers to try, in order.
    pub isolation: Vec<Isolation>,
}

/// A page render's result.
#[derive(Debug)]
pub struct PageShot {
    /// The screenshot.
    pub shot: Shot,
    /// Requests refused.
    pub blocked: u32,
    /// Images served from the project history (R6 `history-only`).
    pub images_history: u32,
    /// Images served from a live scoped fetch (R6 `history+live-in-scope`).
    pub images_live: u32,
}

/// Why a job produced no screenshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobError {
    /// The browser cannot run here (sandbox, start failure, crashes).
    Unavailable(Why),
    /// This page failed (navigation attempt, CDP error, crash).
    Failed(String),
    /// Over the job's timeout.
    TimedOut(Duration),
    /// Cancelled by the caller.
    Cancelled,
}

/// One render for the host.
#[derive(Debug)]
pub struct Job {
    /// How to start the browser if it is not running (a different spec
    /// than the running browser's restarts it).
    pub spec: LaunchSpec,
    /// The page, as text.
    pub html: String,
    /// The URL the page answered ([`RenderInput::url`](crate::render::RenderInput::url)),
    /// when known: the page is loaded as that URL's document.
    pub url: Option<String>,
    /// Viewport width and device scale factor.
    pub width: Capture,
    /// Hard limit for the page render.
    pub timeout: Duration,
    /// Image policy.
    pub policy: ImagePolicy,
    /// Resolves image requests (project history, and R10 a scoped live
    /// client). `None` disables image serving (every image is failed).
    pub source: Option<Arc<dyn ImageSource>>,
    /// Fires when the caller gave up.
    pub cancel: CancellationToken,
    /// The answer.
    pub reply: oneshot::Sender<Result<PageShot, JobError>>,
}

/// The browser's last log bytes.
#[derive(Debug, Default)]
struct Tail(VecDeque<u8>);

impl Tail {
    fn push(&mut self, bytes: &[u8]) {
        self.0.extend(bytes);
        let over = self.0.len().saturating_sub(LOG_TAIL);
        self.0.drain(..over);
    }

    fn text(&self) -> String {
        let (a, b) = self.0.as_slices();
        let mut v = a.to_vec();
        v.extend_from_slice(b);
        String::from_utf8_lossy(&v).into_owned()
    }
}

/// A started browser.
struct Running {
    spec: LaunchSpec,
    browser: Browser,
    child: tokio::process::Child,
    bridge: Bridge,
    handler: JoinHandle<()>,
    alive: Arc<AtomicBool>,
    log: Arc<Mutex<Tail>>,
    profile: Option<Profile>,
}

impl std::fmt::Debug for Running {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Running")
            .field("spec", &self.spec)
            .field("alive", &self.alive)
            .finish_non_exhaustive()
    }
}

impl Running {
    /// True while the handler runs, the bridge relays and the process
    /// lives.
    fn is_alive(&mut self) -> bool {
        self.alive.load(Ordering::Relaxed)
            && !self.bridge.is_finished()
            && matches!(self.child.try_wait(), Ok(None))
    }

    /// Closes the browser (gracefully, then by force), stops its tasks
    /// and deletes its profile.
    async fn shutdown(mut self) {
        if self.alive.load(Ordering::Relaxed) {
            let _ = tokio::time::timeout(Duration::from_secs(2), self.browser.close()).await;
        }
        let _ = self.child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await;
        self.handler.abort();
        drop(self.bridge);
        if let Some(p) = self.profile.take() {
            // Removing a profile is file I/O: off the async threads.
            let _ = tokio::task::spawn_blocking(move || drop(p)).await;
        }
    }

    fn log(&self) -> String {
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .text()
    }
}

/// `s` without control characters, at most [`DETAIL_CHARS`].
fn clean(s: &str) -> String {
    let t: String = s
        .chars()
        .filter(|c| !c.is_control() && !crate::http::display::is_hidden_char(*c))
        .take(DETAIL_CHARS)
        .collect();
    t.trim().to_owned()
}

/// Why a launch failed, from the browser's (and wrapper's) last log
/// lines: sandbox and namespace failures are [`Why::SandboxUnavailable`],
/// anything else [`Why::StartFailed`].
pub fn classify_failure(log: &str, fallback: &str) -> Why {
    let lines: Vec<&str> = log.lines().filter(|l| !l.trim().is_empty()).collect();
    let sandboxy = |l: &str| {
        let l = l.to_ascii_lowercase();
        l.contains("sandbox")
            || l.contains("namespace")
            || l.starts_with("bwrap:")
            || l.starts_with("unshare:")
            || l.contains("operation not permitted")
            || l.contains("uid_map")
    };
    if let Some(l) = lines.iter().rev().find(|l| sandboxy(l)) {
        return Why::SandboxUnavailable { detail: clean(l) };
    }
    let detail = lines
        .last()
        .map(|l| clean(l))
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| fallback.to_owned());
    Why::StartFailed { detail }
}

fn handler_config() -> HandlerConfig {
    HandlerConfig {
        ignore_https_errors: false,
        ignore_invalid_messages: true,
        viewport: None,
        context_ids: Vec::new(),
        request_timeout: Duration::from_secs(30),
        // hexe answers every paused request itself; chromiumoxide must
        // never continue one.
        request_intercept: false,
        cache_enabled: false,
    }
}

/// Starts the browser through `isolation`.
async fn launch_with(spec: &LaunchSpec, isolation: &Isolation) -> Result<Running, Why> {
    let profile = tokio::task::spawn_blocking(Profile::create)
        .await
        .map_err(|e| Why::StartFailed {
            detail: clean(&e.to_string()),
        })?
        .map_err(|e| Why::StartFailed {
            detail: clean(&format!("profile directory: {e}")),
        })?;
    let (program, args) = command_line(isolation, &spec.browser, profile.path());
    check_argv(&args).map_err(|detail| Why::SandboxUnavailable { detail })?;
    tracing::debug!(?program, ?args, "launching Chromium");
    let mut cmd = tokio::process::Command::new(&program);
    cmd.args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    for v in ENV_REMOVED {
        cmd.env_remove(v);
    }
    // QA-1746: no HEXE_* variable (the API key above all).
    crate::childenv::scrub_own(&mut cmd);
    // R5 QA-544: Chromium's `org.chromium.Chromium.*` scratch dirs follow
    // TMPDIR; keeping it inside the profile means they go when the profile
    // is deleted, instead of accumulating in the shared temp dir.
    cmd.env("TMPDIR", profile.browser_tmp());
    // QA-2366: crashpad and other per-user state follow the XDG dirs, not
    // --user-data-dir: point them inside the profile too, so a render never
    // creates ~/.config/chromium (Crash Reports) in the user's home.
    cmd.env("XDG_CONFIG_HOME", profile.browser_tmp());
    cmd.env("XDG_CACHE_HOME", profile.browser_tmp());
    let mut child = cmd.spawn().map_err(|e| Why::StartFailed {
        detail: clean(&format!("{}: {e}", isolation.name())),
    })?;
    let (Some(stdin), Some(stdout), Some(mut stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(Why::StartFailed {
            detail: "no pipes to the browser".into(),
        });
    };
    let log = Arc::new(Mutex::new(Tail::default()));
    let sink = Arc::clone(&log);
    tokio::spawn(async move {
        let mut buf = [0u8; 4096];
        while let Ok(n) = stderr.read(&mut buf).await {
            if n == 0 {
                break;
            }
            sink.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(buf.get(..n).unwrap_or_default());
        }
    });
    let bridge = bridge::start(stdout, stdin)
        .await
        .map_err(|e| Why::StartFailed {
            detail: clean(&format!("CDP bridge: {e}")),
        })?;
    let fail = |log: &Arc<Mutex<Tail>>, fallback: &str| {
        let text = log.lock().unwrap_or_else(PoisonError::into_inner).text();
        classify_failure(&text, fallback)
    };
    let connected = tokio::time::timeout(
        LAUNCH_TIMEOUT,
        Browser::connect_with_config(bridge.url.clone(), handler_config()),
    )
    .await;
    let (browser, mut handler) = match connected {
        Ok(Ok(b)) => b,
        Ok(Err(e)) => return Err(fail(&log, &clean(&e.to_string()))),
        Err(_) => return Err(fail(&log, "no answer within 20 s")),
    };
    let alive = Arc::new(AtomicBool::new(true));
    let flag = Arc::clone(&alive);
    // chromiumoxide's Handler drives the connection; it runs in its own
    // task for the browser's life. Any error ends it (`ignore_invalid_
    // messages` swallows only malformed messages), and the browser is
    // restarted on the next render.
    let handler = tokio::spawn(async move {
        while let Some(r) = handler.next().await {
            if let Err(e) = r {
                tracing::debug!(%e, "Chromium handler ended");
                break;
            }
        }
        flag.store(false, Ordering::Relaxed);
    });
    let mut running = Running {
        spec: spec.clone(),
        browser,
        child,
        bridge,
        handler,
        alive,
        log,
        profile: Some(profile),
    };
    let first = tokio::time::timeout(
        LAUNCH_TIMEOUT,
        running.browser.execute(SetDownloadBehaviorParams {
            behavior: SetDownloadBehaviorBehavior::Deny,
            browser_context_id: None,
            download_path: None,
            events_enabled: Some(false),
        }),
    )
    .await;
    match first {
        Ok(Ok(_)) => Ok(running),
        other => {
            // Let the process finish writing why it died.
            let _ = tokio::time::timeout(Duration::from_millis(500), running.child.wait()).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
            let fallback = match other {
                Ok(Err(e)) => clean(&e.to_string()),
                _ => "no answer within 20 s".into(),
            };
            let why = classify_failure(&running.log(), &fallback);
            running.shutdown().await;
            Err(why)
        }
    }
}

/// Starts the browser through the first wrapper that works; the last
/// failure if none does.
async fn launch(spec: &LaunchSpec) -> Result<Running, Why> {
    let mut last = Why::SandboxUnavailable {
        detail: super::NO_ISOLATION.into(),
    };
    for iso in &spec.isolation {
        match launch_with(spec, iso).await {
            Ok(r) => return Ok(r),
            Err(why) => {
                tracing::debug!(tool = iso.name(), %why, "Chromium launch failed");
                last = why;
            }
        }
    }
    Err(last)
}

/// State shared between the renderer and its host task.
#[derive(Debug, Default)]
pub struct Shared {
    /// Set when the browser cannot run; cleared when the settings change.
    pub unavailable: Mutex<Option<Why>>,
}

impl Shared {
    fn set_unavailable(&self, why: Why) {
        *self
            .unavailable
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(why);
    }
}

/// The host task: see the [module docs](self). Ends when every sender is
/// gone, shutting the browser down.
pub async fn run(mut rx: mpsc::Receiver<Job>, shared: Arc<Shared>) {
    let mut host = Host {
        running: None,
        crashes: 0,
        shared,
    };
    loop {
        let job = if host.running.is_some() {
            tokio::select! {
                j = rx.recv() => j,
                () = tokio::time::sleep(IDLE_SHUTDOWN) => {
                    host.stop().await;
                    continue;
                }
            }
        } else {
            rx.recv().await
        };
        let Some(job) = job else { break };
        let Job {
            reply, ref cancel, ..
        } = job;
        let result = if cancel.is_cancelled() {
            Err(JobError::Cancelled)
        } else {
            host.render(
                &job.spec,
                &job.html,
                job.url.as_deref(),
                job.width,
                job.timeout,
                job.policy,
                job.source.clone(),
                cancel,
            )
            .await
        };
        let _ = reply.send(result);
    }
    host.stop().await;
}

struct Host {
    running: Option<Running>,
    crashes: u32,
    shared: Arc<Shared>,
}

impl Host {
    async fn stop(&mut self) {
        if let Some(r) = self.running.take() {
            r.shutdown().await;
        }
    }

    /// A running browser for `spec`: the current one if alive and for the
    /// same spec, else a new one.
    async fn browser(&mut self, spec: &LaunchSpec) -> Result<&mut Running, JobError> {
        if let Some(r) = self.running.as_mut() {
            if !r.is_alive() {
                tracing::debug!("Chromium died; restarting");
                self.crashes += 1;
                self.stop().await;
            } else if r.spec != *spec {
                self.stop().await;
            }
        }
        if self.crashes >= MAX_CRASHES {
            let why = Why::StartFailed {
                detail: format!("Chromium crashed {MAX_CRASHES} times in a row"),
            };
            self.shared.set_unavailable(why.clone());
            self.crashes = 0;
            return Err(JobError::Unavailable(why));
        }
        if self.running.is_none() {
            match launch(spec).await {
                Ok(r) => self.running = Some(r),
                Err(why) => {
                    self.shared.set_unavailable(why.clone());
                    return Err(JobError::Unavailable(why));
                }
            }
        }
        self.running
            .as_mut()
            .ok_or_else(|| JobError::Failed("Chromium did not start".into()))
    }

    /// One page render on a fresh target, closed afterwards.
    #[allow(clippy::too_many_arguments)]
    async fn render(
        &mut self,
        spec: &LaunchSpec,
        html: &str,
        url: Option<&str>,
        width: Capture,
        timeout: Duration,
        policy: ImagePolicy,
        source: Option<Arc<dyn ImageSource>>,
        cancel: &CancellationToken,
    ) -> Result<PageShot, JobError> {
        let started = Instant::now();
        let running = self.browser(spec).await?;
        let page = match tokio::time::timeout(
            PAGE_TIMEOUT,
            running
                .browser
                .new_page(CreateTargetParams::new("about:blank")),
        )
        .await
        {
            Ok(Ok(p)) => p,
            other => {
                let e = match other {
                    Ok(Err(e)) => clean(&e.to_string()),
                    _ => "timed out".into(),
                };
                self.crashes += 1;
                self.stop().await;
                return Err(JobError::Failed(format!(
                    "Chromium could not open a page: {e}"
                )));
            }
        };
        let target = page.target_id().clone();
        let mut driver = CdpPage::new(page, policy, source);
        let remaining = timeout.saturating_sub(started.elapsed());
        let result = tokio::select! {
            r = tokio::time::timeout(remaining, render_page(&mut driver, html, url, width)) => match r {
                Ok(r) => r.map_err(|e| JobError::Failed(e.to_string())),
                Err(_) => Err(JobError::TimedOut(timeout)),
            },
            () = cancel.cancelled() => Err(JobError::Cancelled),
        };
        let blocked = driver.blocked();
        let images_history = driver.images_history();
        let images_live = driver.images_live();
        drop(driver);
        // Page recycle: the target goes whatever happened; a browser that
        // cannot close it is restarted.
        let closed = tokio::time::timeout(
            PAGE_TIMEOUT,
            running.browser.execute(CloseTargetParams::new(target)),
        )
        .await;
        let healthy = matches!(closed, Ok(Ok(_))) && running.is_alive();
        if !healthy {
            self.crashes += 1;
            self.stop().await;
            if let Err(JobError::Failed(e)) = &result {
                return Err(JobError::Failed(format!(
                    "{e} · Chromium restarts on the next render"
                )));
            }
        } else if result.is_ok() {
            self.crashes = 0;
        }
        result.map(|shot| PageShot {
            shot,
            blocked,
            images_history,
            images_live,
        })
    }
}

/// The lockdown steps over a real chromiumoxide page.
struct CdpPage {
    page: Page,
    policy: ImagePolicy,
    /// Resolves image requests under `policy` (R6). `None` fails them.
    source: Option<Arc<dyn ImageSource>>,
    main_frame: Option<FrameId>,
    escaped: Arc<Mutex<Option<String>>>,
    blocked: Arc<AtomicU32>,
    /// Images served from history / a live fetch (R6).
    images_history: Arc<AtomicU32>,
    images_live: Arc<AtomicU32>,
    load: Option<EventStream<EventLoadEventFired>>,
    /// The page's content while our own navigation waits for its document
    /// request ([`PageDriver::navigate`]): the `Fetch` responder takes it
    /// for the first `Document` request, so it answers exactly one.
    document: Arc<Mutex<Option<String>>>,
    /// True from our own `Page.navigate` until its main-frame commit: the
    /// one navigation the watch does not treat as the page escaping.
    own_navigation: Arc<AtomicBool>,
    tasks: Vec<JoinHandle<()>>,
}

/// Largest page loaded as its URL's document (the content travels as
/// base64 in one CDP message, under [`bridge::MAX_TO_BROWSER`]); a larger
/// one is set on `about:blank`.
pub const MAX_NAVIGATED_DOCUMENT: usize = 8 * 1024 * 1024;

/// Answers the paused main-document request `id` with `html` (UTF-8; the
/// header's charset outranks any `<meta>` in the page, whose text was
/// already decoded). No header of the stored response is replayed.
async fn fulfil_document(page: &Page, id: fetch::RequestId, html: &str) -> bool {
    let params = match FulfillRequestParams::builder()
        .request_id(id)
        .response_code(200)
        .response_header(HeaderEntry::new("content-type", "text/html; charset=utf-8"))
        .body(BASE64_STANDARD.encode(html))
        .build()
    {
        Ok(p) => p,
        Err(e) => {
            tracing::debug!(%e, "Fetch.fulfillRequest build failed");
            return false;
        }
    };
    match page.execute(params).await {
        Ok(_) => true,
        Err(e) => {
            tracing::debug!(%e, "Fetch.fulfillRequest (document) failed");
            false
        }
    }
}

impl Drop for CdpPage {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

fn cdp(e: chromiumoxide::error::CdpError) -> PageError {
    PageError::Cdp(clean(&e.to_string()))
}

/// The classifier's view of a CDP resource type.
pub fn resource_of(t: &ResourceType) -> Resource {
    match t {
        ResourceType::Image => Resource::Image,
        ResourceType::Document => Resource::Document,
        _ => Resource::Other,
    }
}

/// Fails a paused request with `BlockedByClient` (the browser gets no
/// bytes and never reaches the network).
async fn fail_request(page: &Page, id: fetch::RequestId) {
    let fail = FailRequestParams::new(id, ErrorReason::BlockedByClient);
    if let Err(e) = page.execute(fail).await {
        tracing::debug!(%e, "Fetch.failRequest failed");
    }
}

/// Resolves an image URL under `policy` and fulfils the paused request with
/// the decoded, magic-checked bytes and their sniffed MIME. History is tried
/// first (R6); under the per-project `history+live-in-scope` opt-in (R10) a
/// history miss falls through to a scoped live fetch. Returns where the
/// served bytes came from, or `None` (the caller then fails the request) on
/// a miss or a CDP error.
async fn serve_image(
    page: &Page,
    source: &dyn ImageSource,
    url: &str,
    policy: ImagePolicy,
    id: fetch::RequestId,
) -> Option<ImageOrigin> {
    // History first, then — only under the per-project live opt-in — a
    // scoped live fetch (see `render::resolve_image`).
    let image = crate::render::resolve_image(source, url, policy).await?;
    let origin = image.origin;
    // CDP carries the body as base64 text (`Binary`).
    let body = BASE64_STANDARD.encode(&image.bytes);
    let params = match FulfillRequestParams::builder()
        .request_id(id)
        .response_code(200)
        .response_header(HeaderEntry::new("content-type", image.content_type))
        .body(body)
        .build()
    {
        Ok(p) => p,
        Err(e) => {
            tracing::debug!(%e, "Fetch.fulfillRequest build failed");
            return None;
        }
    };
    if let Err(e) = page.execute(params).await {
        tracing::debug!(%e, "Fetch.fulfillRequest failed");
        return None;
    }
    Some(origin)
}

impl CdpPage {
    fn new(page: Page, policy: ImagePolicy, source: Option<Arc<dyn ImageSource>>) -> Self {
        Self {
            page,
            policy,
            source,
            main_frame: None,
            escaped: Arc::default(),
            blocked: Arc::default(),
            images_history: Arc::default(),
            images_live: Arc::default(),
            load: None,
            document: Arc::default(),
            own_navigation: Arc::default(),
            tasks: Vec::new(),
        }
    }

    fn blocked(&self) -> u32 {
        self.blocked.load(Ordering::Relaxed)
    }

    fn images_history(&self) -> u32 {
        self.images_history.load(Ordering::Relaxed)
    }

    fn images_live(&self) -> u32 {
        self.images_live.load(Ordering::Relaxed)
    }

    /// Whether this page may fulfil an image request from a source (R6, and
    /// the R10 live opt-in). When false, images are always failed, so the
    /// hard URL block can pre-empt `Fetch` for every network scheme (R5
    /// behaviour).
    fn serves_images(&self) -> bool {
        self.source.is_some() && self.policy.serves_images()
    }

    fn flag(escaped: &Mutex<Option<String>>, url: &str) {
        if url.is_empty() || url == "about:blank" {
            return;
        }
        let mut e = escaped.lock().unwrap_or_else(PoisonError::into_inner);
        if e.is_none() {
            *e = Some(clean(url));
        }
    }
}

impl PageDriver for CdpPage {
    async fn disable_scripts(&mut self) -> Result<(), PageError> {
        self.page
            .execute(SetScriptExecutionDisabledParams::new(true))
            .await
            .map_err(cdp)?;
        Ok(())
    }

    async fn harden(&mut self) -> Result<(), PageError> {
        self.page
            .execute(SetBypassServiceWorkerParams::new(true))
            .await
            .map_err(cdp)?;
        // QA-511: a second request layer in the network service. Fetch
        // interception does not see `<link rel=prefetch>` (sent detached
        // from the frame); blocked URLs apply to every load of the page.
        self.page
            .execute(network::EnableParams::default())
            .await
            .map_err(cdp)?;
        // When images can be served from history, `http`/`https` must reach
        // the `Fetch` layer (the hard URL block would pre-empt it); only the
        // never-image schemes stay hard-blocked. Otherwise every network
        // scheme is hard-blocked (R5 behaviour).
        let schemes: &[&str] = if self.serves_images() {
            &FETCH_ONLY_SCHEMES
        } else {
            &BLOCKED_SCHEMES
        };
        let block = schemes
            .iter()
            .map(|s| BlockPattern::new(format!("{s}://*:*/*"), true));
        self.page
            .execute(SetBlockedUrLsParams::builder().url_patterns(block).build())
            .await
            .map_err(cdp)?;
        Ok(())
    }

    async fn set_viewport(&mut self, capture: Capture) -> Result<(), PageError> {
        self.page
            .execute(SetDeviceMetricsOverrideParams::new(
                i64::from(capture.css_width),
                i64::from(VIEWPORT_HEIGHT),
                f64::from(capture.scale.max(1)),
                false,
            ))
            .await
            .map_err(cdp)?;
        Ok(())
    }

    async fn watch_navigation(&mut self) -> Result<(), PageError> {
        // From the browser, not chromiumoxide's frame cache (which may
        // not hold the main frame yet).
        self.main_frame_url().await?;
        let main = self.main_frame.clone();
        let mut requested = self
            .page
            .event_listener::<EventFrameRequestedNavigation>()
            .await
            .map_err(cdp)?;
        let mut navigated = self
            .page
            .event_listener::<EventFrameNavigated>()
            .await
            .map_err(cdp)?;
        let mut opened = self
            .page
            .event_listener::<EventWindowOpen>()
            .await
            .map_err(cdp)?;
        let escaped = Arc::clone(&self.escaped);
        let own = Arc::clone(&self.own_navigation);
        self.tasks.push(tokio::spawn(async move {
            loop {
                tokio::select! {
                    Some(ev) = requested.next() => {
                        // Not ours while it is pending: the page holds
                        // nothing yet that could ask for one.
                        if main.as_ref() == Some(&ev.frame_id) && !own.load(Ordering::Relaxed) {
                            CdpPage::flag(&escaped, &ev.url);
                        }
                    }
                    Some(ev) = navigated.next() => {
                        // Our own navigation commits once; any other
                        // main-frame navigation is the page escaping.
                        if ev.frame.parent_id.is_none() && !own.swap(false, Ordering::Relaxed) {
                            CdpPage::flag(&escaped, &ev.frame.url);
                        }
                    }
                    Some(ev) = opened.next() => CdpPage::flag(&escaped, &ev.url),
                    else => break,
                }
            }
        }));
        Ok(())
    }

    async fn listen_paused(&mut self) -> Result<(), PageError> {
        let mut paused = self
            .page
            .event_listener::<EventRequestPaused>()
            .await
            .map_err(cdp)?;
        // Requests refused by `Network.setBlockedURLs` (QA-511) never
        // pause: count them from their failure.
        let mut failed = self
            .page
            .event_listener::<network::EventLoadingFailed>()
            .await
            .map_err(cdp)?;
        let counter = Arc::clone(&self.blocked);
        self.tasks.push(tokio::spawn(async move {
            while let Some(ev) = failed.next().await {
                if ev.blocked_reason == Some(network::BlockedReason::Inspector) {
                    counter.fetch_add(1, Ordering::Relaxed);
                }
            }
        }));
        let page = self.page.clone();
        let blocked = Arc::clone(&self.blocked);
        let images_history = Arc::clone(&self.images_history);
        let images_live = Arc::clone(&self.images_live);
        let policy = self.policy;
        let source = self.source.clone();
        let document = Arc::clone(&self.document);
        self.tasks.push(tokio::spawn(async move {
            while let Some(ev) = paused.next().await {
                let id = ev.request_id.clone();
                let resource = resource_of(&ev.resource_type);
                // D1: the document request of our own navigation is
                // answered with the stored page (once; nothing is armed
                // otherwise, and any later document is blocked below).
                if resource == Resource::Document {
                    let html = document
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .take();
                    if let Some(html) = html {
                        if !fulfil_document(&page, id.clone(), &html).await {
                            fail_request(&page, id).await;
                        }
                        continue;
                    }
                }
                match decide(resource, &ev.request.url, policy) {
                    // Non-images are always failed (`BlockedByClient`).
                    Decision::Block => {
                        blocked.fetch_add(1, Ordering::Relaxed);
                        fail_request(&page, id).await;
                    }
                    // Images are never continued to the browser's network.
                    // Under `history-only` hexe serves them from the project
                    // history (magic-checked) and fails a miss; under the
                    // per-project `history+live-in-scope` opt-in a miss falls
                    // through to a scoped live fetch (R10); under `none` (or
                    // without a source) every image is failed.
                    Decision::BlockImage => {
                        let served = match source.as_ref() {
                            Some(src) if policy.serves_images() => {
                                serve_image(
                                    &page,
                                    src.as_ref(),
                                    &ev.request.url,
                                    policy,
                                    id.clone(),
                                )
                                .await
                            }
                            _ => None,
                        };
                        match served {
                            Some(ImageOrigin::History) => {
                                images_history.fetch_add(1, Ordering::Relaxed);
                            }
                            Some(ImageOrigin::Live) => {
                                images_live.fetch_add(1, Ordering::Relaxed);
                            }
                            None => {
                                blocked.fetch_add(1, Ordering::Relaxed);
                                fail_request(&page, id).await;
                            }
                        }
                    }
                }
            }
        }));
        Ok(())
    }

    async fn fetch_enable(&mut self) -> Result<(), PageError> {
        let enable = fetch::EnableParams {
            patterns: Some(vec![RequestPattern {
                url_pattern: Some("*".into()),
                resource_type: None,
                request_stage: Some(RequestStage::Request),
            }]),
            handle_auth_requests: Some(false),
        };
        self.page.execute(enable).await.map_err(cdp)?;
        Ok(())
    }

    async fn main_frame_url(&mut self) -> Result<String, PageError> {
        let tree = self
            .page
            .execute(GetFrameTreeParams::default())
            .await
            .map_err(cdp)?;
        let frame = &tree.result.frame_tree.frame;
        if self.main_frame.as_ref() != Some(&frame.id) {
            self.main_frame = Some(frame.id.clone());
        }
        Ok(frame.url.clone())
    }

    async fn set_content(&mut self, html: &str) -> Result<(), PageError> {
        let frame = self
            .main_frame
            .clone()
            .ok_or_else(|| PageError::Cdp("no main frame".into()))?;
        self.load = Some(
            self.page
                .event_listener::<EventLoadEventFired>()
                .await
                .map_err(cdp)?,
        );
        self.page
            .execute(SetDocumentContentParams::new(frame, html))
            .await
            .map_err(cdp)?;
        Ok(())
    }

    async fn navigate(&mut self, url: &str, html: &str) -> Result<(), PageError> {
        // Without image serving `http(s)` is hard-blocked before `Fetch`
        // (QA-511), so our own document request could not be answered; no
        // image would load there anyway. The same for a page too large for
        // one CDP message.
        if !self.serves_images() || html.len() > MAX_NAVIGATED_DOCUMENT {
            return self.set_content(html).await;
        }
        self.load = Some(
            self.page
                .event_listener::<EventLoadEventFired>()
                .await
                .map_err(cdp)?,
        );
        *self.document.lock().unwrap_or_else(PoisonError::into_inner) = Some(html.to_owned());
        self.own_navigation.store(true, Ordering::Relaxed);
        let done = self.page.execute(NavigateParams::new(url)).await;
        // Whatever happened, nothing else may be answered with the page.
        let unanswered = self
            .document
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .is_some();
        let done = done.map_err(cdp)?;
        if let Some(e) = done.result.error_text.as_deref().filter(|e| !e.is_empty()) {
            return Err(PageError::Cdp(format!("page load: {}", clean(e))));
        }
        if unanswered {
            return Err(PageError::Cdp("the page's request was not seen".into()));
        }
        Ok(())
    }

    async fn wait_load(&mut self) {
        if let Some(load) = self.load.as_mut() {
            let _ = tokio::time::timeout(LOAD_WAIT, load.next()).await;
        }
        // A zero-delay meta refresh fires just after load: give it the
        // chance to be seen (and abandon the render) before the shot.
        tokio::time::sleep(SETTLE).await;
    }

    fn escaped(&self) -> Option<String> {
        self.escaped
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    async fn content_size(&mut self) -> Result<(f64, f64), PageError> {
        let m = self
            .page
            .execute(GetLayoutMetricsParams::default())
            .await
            .map_err(cdp)?;
        // The document's scroll size (scrollWidth × scrollHeight): R5-1
        // needs the width too, a page wider than the viewport.
        let size = &m.result.css_content_size;
        Ok((size.width, size.height))
    }

    async fn screenshot(&mut self, capture: Capture, height: u32) -> Result<Vec<u8>, PageError> {
        let params = CaptureScreenshotParams {
            format: Some(CaptureScreenshotFormat::Png),
            clip: Some(Viewport {
                x: 0.0,
                y: 0.0,
                width: capture.clip_width(),
                height: f64::from(height),
                scale: 1.0,
            }),
            capture_beyond_viewport: Some(true),
            from_surface: Some(true),
            ..CaptureScreenshotParams::default()
        };
        let shot = self.page.execute(params).await.map_err(cdp)?;
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(AsRef::<str>::as_ref(&shot.result.data))
            .map_err(|e| PageError::Cdp(format!("screenshot: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_failures_are_classified() {
        let log = "[1:1:FATAL:zygote_host_impl_linux.cc(127)] No usable sandbox! \
                   Update your kernel\n\n";
        assert!(matches!(
            classify_failure(log, "x"),
            Why::SandboxUnavailable { detail } if detail.contains("No usable sandbox")
        ));
        assert!(matches!(
            classify_failure(
                "unshare: write failed /proc/self/uid_map: Operation not permitted",
                "x"
            ),
            Why::SandboxUnavailable { .. }
        ));
        assert!(matches!(
            classify_failure("bwrap: No permissions to creating new namespace", "x"),
            Why::SandboxUnavailable { .. }
        ));
        assert_eq!(
            classify_failure("some\nerror while loading shared libraries\n", "x"),
            Why::StartFailed {
                detail: "error while loading shared libraries".into()
            }
        );
        assert_eq!(
            classify_failure("", "no answer within 20 s"),
            Why::StartFailed {
                detail: "no answer within 20 s".into()
            }
        );
        // Hostile log bytes stay one clean line.
        let Why::StartFailed { detail } = classify_failure("\x1b]52;c;eA==\x07boom\u{202e}x", "")
        else {
            panic!("start failure");
        };
        assert_eq!(detail, "]52;c;eA==boomx");
    }

    #[test]
    fn the_log_tail_is_bounded() {
        let mut t = Tail::default();
        for _ in 0..100 {
            t.push(&[b'a'; 1000]);
        }
        t.push(b"end");
        assert_eq!(t.0.len(), LOG_TAIL);
        assert!(t.text().ends_with("aend"));
    }

    #[test]
    fn resource_types_map_onto_the_classifier() {
        assert_eq!(resource_of(&ResourceType::Image), Resource::Image);
        assert_eq!(resource_of(&ResourceType::Document), Resource::Document);
        for t in [
            ResourceType::Stylesheet,
            ResourceType::Font,
            ResourceType::Fetch,
            ResourceType::Xhr,
            ResourceType::Prefetch,
            ResourceType::WebSocket,
            ResourceType::Ping,
            ResourceType::Media,
            ResourceType::Other,
        ] {
            assert_eq!(resource_of(&t), Resource::Other);
        }
    }
}
