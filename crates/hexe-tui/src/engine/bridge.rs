//! Hexglass bridge, engine side (BX1, `docs/design/hexglass.md` §5).
//!
//! The transport, handshake and dispatch live in `hexe_core::bridge`; this
//! module is the [`Handler`] over [`EngineHandle`] (rule 1: the browser calls
//! the same method API as the TUI and the Apprentice). It answers `status`
//! (with `menu`, BX3, and `scope_generation`, BX4), `hexe.go` (BX3),
//! `scope.check`, `scope.add_host` and `intercept.set` (BX4),
//! `history.find`, `traffic.show`, `recast.open` and `ritual.open` (BX5,
//! [`send`]), `capture.state` and `credential.offer` (BX6, [`capture`]),
//! `canary.watchlist` and `canary.sighting` (BX7, [`watch`]);
//! every other typed request gets an explicit `internal` error
//! naming the phase that builds it, never a silent no-op. The bridge is started with HEXE's
//! browser (BX2, `engine/browser.rs`).
//!
//! **What changes HEXE goes through the app** (`docs/ux/hexglass.md` §5):
//! `intercept.set` is the app's own `Ctrl+T` path
//! ([`EngineNotice::BrowserIntercept`]); `scope.add_host` asks the operator
//! through Target's confirm and undo ([`EngineNotice::BrowserScope`]),
//! replies `pending_operator` as soon as the question is on screen, and
//! pushes `event.scope_decision` once it is answered (or withdrawn). The
//! scope never changes without that answer.
//!
//! **`hexe.go`** (`docs/ux/hexglass.md` §2) moves the TUI and nothing else:
//! the handler checks the body, then hands a [`GoRequest`] to the UI as
//! [`EngineNotice::BrowserGo`] and waits (bounded) for its answer: `ok`
//! with the place, or `busy` while a dialog is open. No send, no scope
//! change (the no-target-send invariant holds: `hexe.go` is not a sending
//! type).
//!
//! **`status.menu`** is what the app last gave [`EngineHandle::bridge_menu`]:
//! the menu letters from `[browser_menu]`, the Chrome keys from `[browser]`,
//! the theme tokens (checked by the app) and the lens counts.

use std::io;
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::Duration;

use hexe_core::bridge::protocol::{ErrorCode, Request, RequestType, VERSION};
use hexe_core::bridge::server::{Answer, BridgeConfig, BridgeListener, Failure, Handler, Pusher};
use hexe_core::browser::extension::Shortcuts;
use hexe_core::browser::policy::Verdict;
use hexe_core::net::Target;
use hexe_core::scope::{Scope, ScopeStatus, UrlParts};
use serde_json::{json, Value};
use tokio::sync::oneshot;

use super::notice::EngineNotice;
use super::EngineHandle;

#[path = "bridge_capture.rs"]
mod capture;
#[path = "bridge_login.rs"]
mod login;
#[path = "bridge_send.rs"]
mod send;
#[path = "bridge_watch.rs"]
mod watch;
pub(crate) use capture::open_observations;
pub use capture::{Captured, CredAnswer, CredAsk};
pub use login::Kept;
pub use send::{Prepared, Provenance, SendAnswer, SendAsk, SendTool, SendWhat};
#[cfg(test)]
pub use send::{SendKind, MAX_FOUND};
pub(crate) use watch::open_sightings;
pub use watch::Sighted;
pub(crate) use watch::{SightingsWriter, SAVE_EVERY};

/// How long `hexe.go` waits for the UI's answer before `busy` (the popup
/// gives up after 3 s).
const GO_ANSWER: Duration = Duration::from_millis(2500);
/// Longest host `hexe.go` takes (a DNS name; an IPv6 literal in brackets).
const MAX_HOST: usize = 253;

/// The request types this HEXE answers (`status.capabilities`): the popup
/// draws a row whose verb is missing as `not yet · BXn`.
pub const CAPABILITIES: [&str; 18] = [
    "ping",
    "status",
    "hexe.go",
    "scope.check",
    "scope.add_host",
    "intercept.set",
    "history.find",
    "traffic.show",
    "recast.open",
    "ritual.open",
    "capture.state",
    "credential.offer",
    "canary.watchlist",
    "canary.sighting",
    "replay.open",
    "identity.save",
    "tag.known",
    "tag.add",
];
/// Most URLs one `scope.check` takes.
pub const MAX_CHECK_URLS: usize = 64;
/// Longest URL `scope.check` takes (bytes).
const MAX_URL: usize = 8192;

/// Where `hexe.go` moves the TUI (`docs/ux/hexglass.md` §2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoTo {
    /// Traffic, with a host filter when the page's host came along.
    Traffic,
    /// Held.
    Held,
    /// Map, on the host's entity when it is mapped.
    Map,
    /// Findings.
    Findings,
    /// Signals.
    Signals,
    /// Jobs.
    Jobs,
    /// The Apprentice.
    Apprentice,
    /// Settings.
    Settings,
}

impl GoTo {
    /// Every place, in the popup's reading order.
    pub const ALL: [GoTo; 8] = [
        GoTo::Traffic,
        GoTo::Held,
        GoTo::Map,
        GoTo::Findings,
        GoTo::Signals,
        GoTo::Jobs,
        GoTo::Apprentice,
        GoTo::Settings,
    ];

    /// The wire name (`to`).
    pub const fn as_str(self) -> &'static str {
        match self {
            GoTo::Traffic => "traffic",
            GoTo::Held => "held",
            GoTo::Map => "map",
            GoTo::Findings => "findings",
            GoTo::Signals => "signals",
            GoTo::Jobs => "jobs",
            GoTo::Apprentice => "apprentice",
            GoTo::Settings => "settings",
        }
    }

    /// Parses a wire name.
    pub fn parse(s: &str) -> Option<GoTo> {
        GoTo::ALL.into_iter().find(|g| g.as_str() == s)
    }

    /// The place's name in the toast and the reply (`Map`).
    pub const fn title(self) -> &'static str {
        match self {
            GoTo::Traffic => "Traffic",
            GoTo::Held => "Held",
            GoTo::Map => "Map",
            GoTo::Findings => "Findings",
            GoTo::Signals => "Signals",
            GoTo::Jobs => "Jobs",
            GoTo::Apprentice => "Apprentice",
            GoTo::Settings => "Settings",
        }
    }

    /// True for the places a page's host narrows (Traffic, Map).
    pub const fn takes_host(self) -> bool {
        matches!(self, GoTo::Traffic | GoTo::Map)
    }
}

/// What the UI answered a [`GoRequest`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoAnswer {
    /// Done: the place's name (`Map`).
    Moved(&'static str),
    /// A dialog, menu or prompt is open: nothing moved.
    Busy,
}

/// A one-shot answer channel that fits in a `Clone` notice: the first
/// answer wins, later ones are dropped.
pub struct OnceReply<T>(Arc<StdMutex<Option<oneshot::Sender<T>>>>);

/// The answer channel of a [`GoRequest`].
pub type GoReply = OnceReply<GoAnswer>;

impl<T> OnceReply<T> {
    /// A reply channel and its receiver.
    pub fn new() -> (Self, oneshot::Receiver<T>) {
        let (tx, rx) = oneshot::channel();
        (Self(Arc::new(StdMutex::new(Some(tx)))), rx)
    }

    /// True once nobody waits for the answer: the bridge gave up (its
    /// 2.5 s ran out) or it was already answered. A request that arrives
    /// then is stale and must not change HEXE.
    pub fn is_closed(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_none_or(oneshot::Sender::is_closed)
    }

    /// Answers (once; later answers are ignored).
    pub fn send(&self, answer: T) {
        let tx = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(tx) = tx {
            let _ = tx.send(answer);
        }
    }
}

impl<T> Clone for OnceReply<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> PartialEq for OnceReply<T> {
    /// The same channel.
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T> std::fmt::Debug for OnceReply<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OnceReply")
    }
}

/// `hexe.go` for the UI: where to, the page's host (checked, lowercased;
/// untrusted text: escape it when shown) and the answer channel.
#[derive(Debug, Clone)]
pub struct GoRequest {
    /// The place.
    pub to: GoTo,
    /// The page's host, for Traffic and Map.
    pub host: Option<String>,
    /// Where the answer goes.
    pub reply: GoReply,
}

/// What the UI answered an [`InterceptAsk`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterceptAnswer {
    /// Intercept is now `on`; `forwarded` held requests went out (turning
    /// it off releases every held request, as `Ctrl+T` does).
    Done {
        /// The switch after the request.
        on: bool,
        /// Held requests released.
        forwarded: usize,
    },
    /// A dialog, menu or prompt is open: nothing changed.
    Busy,
}

/// `intercept.set` for the UI: the state the browser asks for.
#[derive(Debug, Clone)]
pub struct InterceptAsk {
    /// On or off.
    pub on: bool,
    /// Where the answer goes.
    pub reply: OnceReply<InterceptAnswer>,
}

/// What the UI answered a [`ScopeAsk`] at once (before the operator).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeAnswer {
    /// The question is on screen; the decision follows on `decided`.
    Asking,
    /// Already in scope: nothing to ask.
    AlreadyIn,
    /// An exclude rule takes it out: adding cannot help.
    Excluded,
    /// The host cannot be a scope rule.
    NotARule,
    /// A dialog, menu or prompt is open: nothing asked.
    Busy,
}

/// `scope.add_host` for the UI: the host (checked, lowercased; untrusted
/// text), whether its subdomains come too, and the two answers.
#[derive(Debug, Clone, PartialEq)]
pub struct ScopeAsk {
    /// The host to include (`shop.example`, `10.0.0.5`, `[::1]`).
    pub host: String,
    /// Also every subdomain (`*.shop.example`, D9 `Wildcard`).
    pub subdomains: bool,
    /// The immediate answer.
    pub reply: OnceReply<ScopeAnswer>,
    /// The operator's decision: `true` once the rule is in the scope;
    /// dropped (= declined) when the question is withdrawn.
    pub decided: OnceReply<bool>,
}

/// What the app hands the bridge for `status.menu` and the manifest
/// (`docs/ux/hexglass.md` §1.6, §3.4).
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeMenu {
    /// The Chrome shortcuts from `[browser]`, for the next launch's manifest.
    pub shortcuts: Shortcuts,
    /// `status.menu`: `letters`, `keys`, `theme`, `counts`.
    pub body: Value,
}

impl Default for BridgeMenu {
    fn default() -> Self {
        Self {
            shortcuts: Shortcuts::default(),
            body: json!({}),
        }
    }
}

/// The bridge's shared state in the engine: the menu the app last gave and
/// the shortcuts the running browser was launched with.
#[derive(Debug, Default)]
pub(crate) struct BridgeState {
    inner: StdMutex<BridgeStateInner>,
}

#[derive(Debug, Default)]
struct BridgeStateInner {
    menu: BridgeMenu,
    /// The project name of the live bridge (for its pushes).
    project: String,
    /// The Chrome shortcuts the running browser's manifest carries.
    launched: Option<Shortcuts>,
    /// Shortcuts already reported as "applies at the next launch".
    told: Option<Shortcuts>,
    /// Pushes to the running browser's bridge (late answers, BX4).
    pusher: Option<Pusher>,
    /// The scope last seen and its generation (`status.scope_generation`).
    scope_seen: Option<(Arc<Scope>, u64)>,
    /// The watchlist last seen and its generation (BX7,
    /// `status.canary_generation`).
    canary_seen: Option<(Vec<String>, u64)>,
    /// Tests: every push asked for, live bridge or not.
    #[cfg(test)]
    pushed: Vec<(String, Value)>,
}

impl BridgeState {
    fn lock(&self) -> std::sync::MutexGuard<'_, BridgeStateInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `status.menu` as last given.
    pub(crate) fn menu_body(&self) -> Value {
        self.lock().menu.body.clone()
    }

    /// The shortcuts a plan writes into the manifest.
    pub(crate) fn shortcuts(&self) -> Shortcuts {
        self.lock().menu.shortcuts.clone()
    }

    /// A browser started with `shortcuts` for `project` (or ended: `None`).
    pub(crate) fn launched(&self, project: &str, shortcuts: Option<Shortcuts>) {
        let mut g = self.lock();
        g.project = project.to_owned();
        g.told = None;
        g.launched = shortcuts;
    }

    /// The live bridge's project name.
    pub(crate) fn project(&self) -> String {
        self.lock().project.clone()
    }

    /// Tests: the pushes asked for so far (taken).
    #[cfg(test)]
    pub(crate) fn take_pushed(&self) -> Vec<(String, Value)> {
        std::mem::take(&mut self.lock().pushed)
    }

    /// Where late answers go: the bridge just started (or none).
    pub(crate) fn set_pusher(&self, pusher: Option<Pusher>) {
        self.lock().pusher = pusher;
    }

    /// Pushes `kind` to the running browser's bridge, if any.
    pub(crate) fn push(&self, kind: &str, body: Value) {
        #[cfg(test)]
        self.lock().pushed.push((kind.to_owned(), body.clone()));
        let pusher = self.lock().pusher.clone();
        if let Some(p) = pusher {
            p.push(kind, body);
        }
    }

    /// The generation of `scope`: it grows by one each time the scope seen
    /// differs from the last one (whatever changed it), so the extension
    /// rebuilds what it derives from the scope only when it changed.
    pub(crate) fn scope_generation(&self, scope: Arc<Scope>) -> u64 {
        let mut g = self.lock();
        match &mut g.scope_seen {
            Some((seen, n)) if Arc::ptr_eq(seen, &scope) || **seen == *scope => *n,
            Some((seen, n)) => {
                *seen = scope;
                *n += 1;
                *n
            }
            None => {
                g.scope_seen = Some((scope, 1));
                1
            }
        }
    }

    /// The generation of the canary watchlist `ids` (BX7): it grows by one
    /// each time the list differs from the last one seen, so the worker
    /// asks `canary.watchlist` again only when it changed.
    pub(crate) fn canary_generation(&self, ids: &[String]) -> u64 {
        let mut g = self.lock();
        match &mut g.canary_seen {
            Some((seen, n)) if seen.as_slice() == ids => *n,
            Some((seen, n)) => {
                *seen = ids.to_vec();
                *n += 1;
                *n
            }
            None => {
                g.canary_seen = Some((ids.to_vec(), 1));
                1
            }
        }
    }

    /// Stores `menu`; true the first time its shortcuts differ from the
    /// running browser's (they apply at its next launch: §3.4 toast).
    fn set(&self, menu: BridgeMenu) -> bool {
        let mut g = self.lock();
        let differs = g
            .launched
            .as_ref()
            .is_some_and(|l| *l != menu.shortcuts && g.told.as_ref() != Some(&menu.shortcuts));
        if differs {
            g.told = Some(menu.shortcuts.clone());
        }
        g.menu = menu;
        differs
    }
}

impl EngineHandle {
    /// The app's menu data for Hexglass (`status.menu` and the manifest's
    /// shortcuts). Call it when any of it changes. True when the Chrome
    /// shortcuts now differ from the running browser's: they apply at its
    /// next launch, and the app says so once.
    pub fn bridge_menu(&self, menu: BridgeMenu) -> bool {
        self.inner.bridge.set(menu)
    }
}

/// The `status` body (also pushed as `event.status`).
pub(crate) fn status_body(handle: &EngineHandle, project: &str) -> Value {
    let (canary_generation, ids) = watch::watchlist(handle);
    json!({
        "version": VERSION,
        "project": project,
        "example": handle.example().is_some(),
        "scope_generation": handle.inner.bridge.scope_generation(handle.scope().get()),
        "intercept": intercept_body(handle),
        "menu": handle.inner.bridge.menu_body(),
        "capabilities": CAPABILITIES,
        "canary_generation": canary_generation,
        "canaries": ids.len(),
    })
}

/// The pushes a new `status` body calls for, against the last one pushed:
/// `event.intercept {on, pending}` and `event.scope_changed {generation}`
/// and `event.canary_changed {generation}` (BX7) when those parts moved
/// (the badge, the scope readers and the canary watch listen for them),
/// then `event.status` when anything did.
pub(crate) fn changes(last: Option<&Value>, now: &Value) -> Vec<(&'static str, Value)> {
    let mut out = Vec::new();
    if last == Some(now) {
        return out;
    }
    let part = |k: &str| last.and_then(|l| l.get(k));
    if part("intercept") != now.get("intercept") {
        out.push(("event.intercept", now["intercept"].clone()));
    }
    if part("scope_generation") != now.get("scope_generation") {
        out.push((
            "event.scope_changed",
            json!({ "generation": now["scope_generation"] }),
        ));
    }
    if part("canary_generation") != now.get("canary_generation") {
        out.push((
            "event.canary_changed",
            json!({ "generation": now["canary_generation"] }),
        ));
    }
    out.push(("event.status", now.clone()));
    out
}

/// `{on, pending}`: `status.intercept` and the `event.intercept` body.
pub(crate) fn intercept_body(handle: &EngineHandle) -> Value {
    let intercept = handle.intercept();
    json!({ "on": intercept.is_enabled(), "pending": intercept.pending().len() })
}

/// The bridge's view of the engine.
#[derive(Debug, Clone)]
pub(crate) struct EngineBridge {
    handle: EngineHandle,
    project: String,
    /// The login (origin, name) last answered `exists`: only that one may be
    /// replaced by the next `identity.save` (BX9).
    asked: Arc<StdMutex<Option<(String, String)>>>,
}

impl EngineBridge {
    /// A handler for the project named `project` (the name the managed
    /// browser's landing page shows).
    pub(crate) fn new(handle: EngineHandle, project: String) -> Self {
        Self {
            handle,
            project,
            asked: Arc::default(),
        }
    }

    fn status_body(&self) -> Value {
        status_body(&self.handle, &self.project)
    }

    /// `hexe.go`: check the body, ask the UI, relay its answer.
    async fn go(&self, req: &Request) -> Result<Answer, Failure> {
        let (to, host) = parse_go(req)?;
        self.need_project()?;
        let (reply, answer) = GoReply::new();
        let notice = EngineNotice::BrowserGo(Box::new(GoRequest { to, host, reply }));
        match self.ask_ui(notice, answer).await? {
            GoAnswer::Moved(place) => {
                tracing::info!(to = to.as_str(), "Hexglass: the browser moved HEXE");
                Ok(("ok", json!({ "place": place })))
            }
            GoAnswer::Busy => Err(Failure::new(
                ErrorCode::Busy,
                "HEXE is busy · close its dialog first",
            )),
        }
    }
}

impl EngineBridge {
    /// No project, no question: `no_project`.
    fn need_project(&self) -> Result<(), Failure> {
        if self.handle.inner.options.paths.is_none() {
            return Err(Failure::new(ErrorCode::NoProject, "no project is open"));
        }
        Ok(())
    }

    /// Hands `notice` to the UI and waits for its answer on `answer`, both
    /// within [`GO_ANSWER`] (past it the UI sees a closed reply and skips
    /// the request).
    async fn ask_ui<T>(
        &self,
        notice: EngineNotice,
        answer: oneshot::Receiver<T>,
    ) -> Result<T, Failure> {
        let deadline = tokio::time::Instant::now() + GO_ANSWER;
        match tokio::time::timeout_at(deadline, self.handle.inner.ui.deliver(notice)).await {
            Ok(true) => {}
            Ok(false) => return Err(Failure::new(ErrorCode::Internal, "HEXE's screen is gone")),
            Err(_) => return Err(Failure::new(ErrorCode::Busy, "HEXE did not answer")),
        }
        match tokio::time::timeout_at(deadline, answer).await {
            Ok(Ok(a)) => Ok(a),
            Ok(Err(_)) | Err(_) => Err(Failure::new(ErrorCode::Busy, "HEXE did not answer")),
        }
    }

    /// `scope.check`: each URL as this browser would treat it now.
    fn scope_check(&self, req: &Request) -> Result<Answer, Failure> {
        let urls = parse_urls(req)?;
        let scope = self.handle.scope().get();
        let generation = self.handle.inner.bridge.scope_generation(scope.clone());
        let live = self
            .handle
            .inner
            .browser
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let results: Vec<Value> = urls
            .iter()
            .map(|(url, parts)| {
                let (status, why) = classify(&scope, live.as_deref(), parts);
                let mut r = json!({ "url": url, "status": status });
                if let Some(why) = why {
                    r["why"] = json!(why);
                }
                r
            })
            .collect();
        Ok((
            "ok",
            json!({ "generation": generation, "results": results }),
        ))
    }

    /// `scope.add_host`: ask the operator in HEXE; `pending_operator` once
    /// the question is on screen, `event.scope_decision` when answered.
    async fn scope_add(&self, req: &Request) -> Result<Answer, Failure> {
        let (host, subdomains) = parse_add(req)?;
        self.need_project()?;
        let (reply, answer) = OnceReply::new();
        let (decided, decision) = OnceReply::new();
        let notice = EngineNotice::BrowserScope(Box::new(ScopeAsk {
            host: host.clone(),
            subdomains,
            reply,
            decided,
        }));
        match self.ask_ui(notice, answer).await? {
            ScopeAnswer::Asking => {
                tracing::info!(
                    subdomains,
                    "Hexglass: the browser asked to add a host to scope"
                );
                let handle = self.handle.clone();
                let (h, sub) = (host.clone(), subdomains);
                tokio::spawn(async move {
                    // Dropped (the question was withdrawn, HEXE closing)
                    // reads as declined: the scope did not change.
                    let accepted = decision.await.unwrap_or(false);
                    tracing::info!(
                        accepted,
                        "Hexglass: the operator answered the scope question"
                    );
                    handle.inner.bridge.push(
                        "event.scope_decision",
                        json!({ "host": h, "subdomains": sub, "accepted": accepted }),
                    );
                });
                Ok((
                    "pending_operator",
                    json!({ "host": host, "subdomains": subdomains }),
                ))
            }
            ScopeAnswer::AlreadyIn => Ok(("ok", json!({ "host": host, "status": "in" }))),
            ScopeAnswer::Excluded => Err(Failure {
                code: ErrorCode::Denied,
                message: "an exclude rule takes this host out · remove it in HEXE".into(),
                detail: json!({ "status": "excluded" }),
            }),
            ScopeAnswer::NotARule => Err(bad("host", "this host cannot be a scope rule")),
            ScopeAnswer::Busy => Err(Failure::new(
                ErrorCode::Busy,
                "HEXE is busy · close its dialog first",
            )),
        }
    }

    /// `intercept.set`: HEXE's one switch, through the app's `Ctrl+T` path.
    async fn intercept_set(&self, req: &Request) -> Result<Answer, Failure> {
        let on = req
            .body
            .get("on")
            .and_then(Value::as_bool)
            .ok_or_else(|| bad("on", "on must be true or false"))?;
        let (reply, answer) = OnceReply::new();
        let notice = EngineNotice::BrowserIntercept(Box::new(InterceptAsk { on, reply }));
        match self.ask_ui(notice, answer).await? {
            InterceptAnswer::Done { on, forwarded } => {
                tracing::info!(on, forwarded, "Hexglass: the browser set intercept");
                Ok(("ok", json!({ "on": on, "forwarded": forwarded })))
            }
            InterceptAnswer::Busy => Err(Failure::new(
                ErrorCode::Busy,
                "HEXE is busy · close its dialog first",
            )),
        }
    }
}

/// `scope.check`'s answer for one URL: `in`, `out`, `excluded`, or
/// `refused` with why (the managed listener's rule; `out-of-scope` is the
/// one adding the host fixes).
fn classify(
    scope: &Scope,
    live: Option<&hexe_core::browser::listener::ManagedListener>,
    url: &UrlParts<'_>,
) -> (&'static str, Option<&'static str>) {
    let status = scope.url_status(url);
    if status == ScopeStatus::Excluded {
        return ("excluded", None);
    }
    if let Some(l) = live {
        let host = url
            .host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(url.host);
        let target = Target::new(url.scheme, host, url.port);
        if let Verdict::Refuse(why) = l.verdict_for(&target, url.path.as_bytes()) {
            return ("refused", Some(why.as_str()));
        }
    }
    match status {
        ScopeStatus::InScope => ("in", None),
        _ => ("out", None),
    }
}

/// `scope.check`'s `urls`: 1 to [`MAX_CHECK_URLS`] absolute http(s) URLs.
fn parse_urls(req: &Request) -> Result<Vec<(&str, UrlParts<'_>)>, Failure> {
    let urls = req
        .body
        .get("urls")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("urls", "urls must be a list"))?;
    if urls.is_empty() || urls.len() > MAX_CHECK_URLS {
        return Err(bad("urls", "urls takes 1 to 64 URLs"));
    }
    urls.iter()
        .map(|u| {
            let s = u
                .as_str()
                .filter(|s| s.len() <= MAX_URL)
                .ok_or_else(|| bad("urls", "each URL must be a string under 8 KiB"))?;
            let parts =
                UrlParts::parse(s).ok_or_else(|| bad("urls", "not an absolute http(s) URL"))?;
            Ok((s, parts))
        })
        .collect()
}

/// `scope.add_host`'s body: a host from a URL, and `subdomains` (D9: a
/// wildcard needs a DNS name of at least two labels, never an address).
fn parse_add(req: &Request) -> Result<(String, bool), Failure> {
    let host = match req.body.get("host") {
        Some(Value::String(h)) => clean_host(h).ok_or_else(|| bad("host", "not a host name"))?,
        _ => return Err(bad("host", "host must be a string")),
    };
    let subdomains = match req.body.get("subdomains") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad("subdomains", "subdomains must be true or false")),
    };
    if subdomains && !takes_subdomains(&host) {
        return Err(bad(
            "subdomains",
            "subdomains need a name of two labels or more",
        ));
    }
    Ok((host, subdomains))
}

/// True for a DNS name of two labels or more (`shop.example`), not an IP
/// address or a bare name (D9: parents stop at two labels).
pub fn takes_subdomains(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|l| !l.is_empty())
        && host.parse::<std::net::IpAddr>().is_err()
        && !host.starts_with('[')
        // As the extension: digits and dots only (`1.2.3`) is no DNS name.
        && !host.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// A `bad_body` failure naming `field`.
fn bad(field: &str, message: &str) -> Failure {
    Failure {
        code: ErrorCode::BadBody,
        message: message.to_owned(),
        detail: json!({ "field": field }),
    }
}

/// Places `hexe.go` does not take because a verb of their own opens them
/// with the page (`docs/ux/hexglass.md` §1.7, BX5): named, so the error says
/// which.
const GO_ELSEWHERE: [(&str, &str); 2] = [("recast", "recast.open"), ("ritual", "ritual.open")];

/// `hexe.go`'s body: `to` and the optional `context.host` (page-derived:
/// checked here, never trusted further).
fn parse_go(req: &Request) -> Result<(GoTo, Option<String>), Failure> {
    let to = req
        .body
        .get("to")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("to", "to must be a string"))?;
    if let Some((_, verb)) = GO_ELSEWHERE.iter().find(|(t, _)| *t == to) {
        return Err(Failure {
            code: ErrorCode::BadBody,
            message: format!("{verb} opens {to} with the page"),
            detail: json!({ "field": "to", "use": verb }),
        });
    }
    let to = GoTo::parse(to).ok_or_else(|| bad("to", "not a place HEXE can go to"))?;
    let host = match req.body.get("context") {
        None | Some(Value::Null) => None,
        Some(Value::Object(c)) => match c.get("host") {
            None | Some(Value::Null) => None,
            Some(Value::String(h)) => {
                Some(clean_host(h).ok_or_else(|| bad("context.host", "not a host name"))?)
            }
            Some(_) => return Err(bad("context.host", "context.host must be a string")),
        },
        Some(_) => return Err(bad("context", "context must be an object")),
    };
    // A host only narrows Traffic and Map; elsewhere it is not used.
    Ok((to, host.filter(|_| to.takes_host())))
}

/// `h` lowercased when it reads as a host from a URL (a DNS name in ASCII,
/// IPv4, or an IPv6 literal in brackets); `None` otherwise.
pub fn clean_host(h: &str) -> Option<String> {
    let h = h.to_ascii_lowercase();
    if h.is_empty() || h.len() > MAX_HOST {
        return None;
    }
    let ok = if let Some(inner) = h.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        !inner.is_empty()
            && inner
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.')
    } else {
        // `_` too: Chrome keeps it (`web_app:8080`, Docker and internal names).
        h.chars().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.' || c == '_'
        }) && !h.starts_with('.')
    };
    ok.then_some(h)
}

/// The phase that builds `kind` (for the error until it exists).
fn phase_of(kind: RequestType) -> &'static str {
    match kind {
        RequestType::Hello | RequestType::Ping | RequestType::Status => "BX1",
        RequestType::HexeGo => "BX3",
        RequestType::ScopeCheck | RequestType::ScopeAddHost | RequestType::InterceptSet => "BX4",
        RequestType::HistoryFind
        | RequestType::TrafficShow
        | RequestType::RecastOpen
        | RequestType::RitualOpen => "BX5",
        RequestType::CaptureState | RequestType::CredentialOffer => "BX6",
        RequestType::CanaryWatchlist | RequestType::CanarySighting => "BX7",
        RequestType::ReplayOpen
        | RequestType::IdentitySave
        | RequestType::TagKnown
        | RequestType::TagAdd => "BX9",
    }
}

impl Handler for EngineBridge {
    async fn status(&self) -> Value {
        self.status_body()
    }

    async fn handle(&self, req: Request) -> Result<Answer, Failure> {
        match req.kind {
            RequestType::Status => Ok(("ok", self.status_body())),
            RequestType::HexeGo => self.go(&req).await,
            RequestType::ScopeCheck => self.scope_check(&req),
            RequestType::ScopeAddHost => self.scope_add(&req).await,
            RequestType::InterceptSet => self.intercept_set(&req).await,
            RequestType::HistoryFind => self.history_find(&req).await,
            RequestType::TrafficShow => self.traffic_show(&req).await,
            RequestType::RecastOpen => self.open(&req, SendTool::Recast).await,
            RequestType::RitualOpen => self.open(&req, SendTool::Ritual).await,
            RequestType::CaptureState => self.capture(&req).await,
            RequestType::CredentialOffer => self.offer(&req).await,
            RequestType::CanaryWatchlist => self.watchlist(),
            RequestType::CanarySighting => self.sighting(&req).await,
            RequestType::ReplayOpen => self.replay_open(&req).await,
            RequestType::IdentitySave => self.identity_save(&req).await,
            RequestType::TagKnown => self.tag_known().await,
            RequestType::TagAdd => self.tag_add(&req).await,
            kind => Err(Failure {
                code: ErrorCode::Internal,
                message: format!("{} is not built in this HEXE yet", kind.as_str()),
                detail: json!({ "phase": phase_of(kind) }),
            }),
        }
    }
}

/// Starts a bridge for this engine (with HEXE's browser, at plan time).
pub(crate) async fn start(
    handle: EngineHandle,
    project: String,
    config: BridgeConfig,
) -> io::Result<BridgeListener> {
    BridgeListener::start(config, Arc::new(EngineBridge::new(handle, project))).await
}

#[cfg(test)]
#[path = "bridge_tests.rs"]
mod tests;
