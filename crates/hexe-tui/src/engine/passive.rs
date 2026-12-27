//! Passive checks in the engine (SC2): the project's
//! [`PassiveRunner`](hexe_core::scanner::PassiveRunner) on the history
//! insert-observer chain, booking into the scan tasks' issue book, and the
//! retroactive sweep.
//!
//! The slot is what the observer chain holds: it hands each inserted row to
//! the current runner (a cheap copy onto the runner's bounded queue; the
//! runner's own worker thread judges it), or drops it while passive checks
//! are off (`[scanner] passive = false`). The runner is rebuilt when the
//! user's passive check files load or the configuration changes; a rebuild
//! never blocks an insert. Every counted occurrence marks the book dirty
//! (written off the UI thread); the occurrences of one key within a short
//! window are offered to the UI as one [`EngineNotice::PassiveIssue`]
//! carrying their count. The runner takes no client.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};

use hexe_core::actions::replay::CancellationToken;
use hexe_core::history::{HistoryId, InsertObserver, ToolSource};
use hexe_core::net::Target;
use hexe_core::plugin::PluginRegistry;
use hexe_core::scanner::{Check, IssueKey, PassiveRunner};
use hexe_core::scope::SharedScope;
use std::time::Duration;

use super::notice::{EngineNotice, NoticeTx, PassiveSweepUpdate, RequestId};
use super::scanner::{issue_view, TaskSlot};
use super::{EngineHandle, Inner};

/// A passive issue's context label carrying the rest of its book key
/// (QA-2615): `passive.exchange`, then a tab and the path template, then a
/// tab and a digest of the check's item (a cookie name, a secret: never
/// shown, so the digest keeps a secret out of the UI). The Issues list
/// keys its passive rows by it; equal labels are one book key.
pub(crate) fn passive_context(key: &hexe_core::scanner::IssueKey) -> String {
    let mut s = hexe_core::scanner::passive::PASSIVE_CONTEXT.to_owned();
    if key.path_template.is_empty() && key.variant.is_none() {
        return s;
    }
    s.push('\t');
    s.push_str(&key.path_template);
    if let Some(item) = &key.variant {
        // FNV-1a: stable, enough to tell items apart.
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in item.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        s.push_str(&format!("\t{h:016x}"));
    }
    s
}

/// The path template a [`passive_context`] label names (empty: none).
pub(crate) fn passive_context_path(context: &str) -> &str {
    context.split('\t').nth(1).unwrap_or_default()
}

/// What the runner is built from.
#[derive(Clone)]
struct Parts {
    /// The built-in runner (TOML + native checks), loaded once.
    builtin: Option<PassiveRunner>,
    /// The user's and the project's passive check files.
    user: Vec<Check>,
    /// `[scanner] trusted_origins`.
    trusted_origins: Vec<String>,
}

/// The project's passive runner and its configuration. Cheap to clone.
#[derive(Clone)]
pub(super) struct PassiveSlot {
    runner: Arc<StdMutex<Option<PassiveRunner>>>,
    enabled: Arc<AtomicBool>,
    parts: Arc<StdMutex<Parts>>,
    scope: SharedScope,
    plugins: PluginRegistry,
    tasks: TaskSlot,
    ui: NoticeTx,
    /// The running sweep: its id and cancel token.
    sweep: Arc<StdMutex<Option<(RequestId, CancellationToken)>>>,
}

impl PassiveSlot {
    /// A slot over the project's scope, plugins and issue book; on, with
    /// the built-in checks.
    pub(super) fn new(
        scope: SharedScope,
        plugins: PluginRegistry,
        tasks: TaskSlot,
        ui: NoticeTx,
    ) -> Self {
        let builtin = match PassiveRunner::builtin() {
            Ok(r) => Some(r),
            Err(e) => {
                tracing::warn!(error = %e, "built-in passive checks did not load");
                None
            }
        };
        let slot = Self {
            runner: Arc::default(),
            enabled: Arc::new(AtomicBool::new(true)),
            parts: Arc::new(StdMutex::new(Parts {
                builtin,
                user: Vec::new(),
                trusted_origins: Vec::new(),
            })),
            scope,
            plugins,
            tasks,
            ui,
            sweep: Arc::default(),
        };
        slot.rebuild();
        slot
    }

    fn parts(&self) -> std::sync::MutexGuard<'_, Parts> {
        self.parts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The current runner (`None`: passive checks are off).
    pub(super) fn runner(&self) -> Option<PassiveRunner> {
        if !self.enabled.load(Ordering::Acquire) {
            return None;
        }
        self.runner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Every passive check the runner holds (id, name, severity where the
    /// check declares one), whether passive checks are on or off: its TOML
    /// checks, then the native ones. What the first-start card lists.
    pub(super) fn all_checks(
        &self,
    ) -> Vec<(String, String, Option<hexe_core::findings::Severity>)> {
        let guard = self.runner.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(runner) = guard.as_ref() else {
            return Vec::new();
        };
        let mut out: Vec<_> = runner
            .checks()
            .iter()
            .filter(|c| !c.is_disabled())
            .map(|c| (c.id().to_owned(), c.name().to_owned(), Some(c.severity())))
            .collect();
        out.extend(
            runner
                .native_checks()
                .into_iter()
                .map(|(id, name)| (id, name, None)),
        );
        out
    }

    /// Calls the slot's book listener for a booked issue (the runner calls
    /// it only for a counted row, a visible change, plan §19 V4).
    fn listener(&self) -> hexe_core::scanner::BookListener {
        let tasks = self.tasks.clone();
        let rt = tokio::runtime::Handle::try_current().ok();
        let notes = Coalescer::new(self.ui.clone(), rt.clone());
        Arc::new(move |target: &Target, key, issue, new| {
            // The writer schedules itself on the runtime.
            let _guard = rt.as_ref().map(tokio::runtime::Handle::enter);
            tasks.issues_changed();
            notes.add(target, key, issue, new);
        })
    }

    /// Reports the plugin passive checks' hits on a live row to the
    /// Extensions activity log (SC2: the runner ran them, once).
    fn plugin_listener(&self) -> hexe_core::scanner::PluginHitListener {
        let ui = self.ui.clone();
        Arc::new(move |id: HistoryId, source: &ToolSource, hits| {
            let findings: Vec<_> = hits.iter().map(|(_, h)| plugin_finding(h)).collect();
            if findings.is_empty() {
                return;
            }
            ui.offer(EngineNotice::PluginActivity(Box::new(
                super::plugins::PluginActivity {
                    source: source_label(source),
                    notes: Vec::new(),
                    annotations: 0,
                    findings,
                    hook: None,
                    row: Some(id),
                },
            )));
        })
    }

    /// True when the current runner reads this proxied exchange: in scope
    /// and passive checks on. The hook dispatcher then leaves the plugin
    /// passive checks to the runner (one run per row).
    pub(super) fn takes(&self, target: &Target, request: &hexe_core::http::HttpMessage) -> bool {
        self.runner()
            .is_some_and(|r| r.reads(&ToolSource::Proxy, target, request))
    }

    /// A runner with `checks` (plus the built-ins when `builtin`) over the
    /// slot's scope, plugins, trusted origins and book.
    fn build(&self, builtin: bool, checks: &[Check]) -> PassiveRunner {
        let parts = self.parts().clone();
        let mut runner = match (builtin, parts.builtin) {
            (true, Some(b)) => b
                .with_plugins(self.plugins.clone())
                .with_plugin_listener(self.plugin_listener()),
            _ => PassiveRunner::new(),
        };
        for c in checks {
            runner = runner.with_check(c.clone());
        }
        runner
            .with_scope(self.scope.clone())
            .with_trusted_origins(parts.trusted_origins)
            .with_book(self.tasks.issues_shared())
            .with_listener(self.listener())
    }

    /// Rebuilds the runner from the current parts (a new worker; the old
    /// one finishes its queue and exits).
    fn rebuild(&self) {
        let user = self.parts().user.clone();
        let runner = self.build(true, &user);
        *self.runner.lock().unwrap_or_else(PoisonError::into_inner) = Some(runner);
    }

    /// Applies `[scanner] passive` and `trusted_origins`; returns what
    /// `passive` was before.
    pub(super) fn configure(&self, enabled: bool, trusted_origins: Vec<String>) -> bool {
        let was = self.enabled.swap(enabled, Ordering::AcqRel);
        let changed = {
            let mut p = self.parts();
            let changed = p.trusted_origins != trusted_origins;
            p.trusted_origins = trusted_origins;
            changed
        };
        if changed {
            self.rebuild();
        }
        was
    }

    /// The user's and the project's passive check files loaded: the runner
    /// takes them.
    pub(super) fn set_user_checks(&self, checks: Vec<Check>) {
        self.parts().user = checks;
        self.rebuild();
    }

    /// The user checks among `checks` the book has not swept the history
    /// with in their current text (plan §19 V2: new or changed).
    fn unswept(&self, checks: &[Check]) -> Vec<Check> {
        let shared = self.tasks.issues_shared();
        let book = shared.lock().unwrap_or_else(PoisonError::into_inner);
        checks
            .iter()
            .filter(|c| book.swept_digest(c.id()) != Some(hex(&c.source_digest()).as_str()))
            .cloned()
            .collect()
    }

    /// The user checks (id, digest) a sweep with `runner` covers.
    fn covered(&self, runner: &PassiveRunner) -> Vec<(String, [u8; 32])> {
        let user = self.parts().user.clone();
        user.iter()
            .filter(|u| {
                runner
                    .checks()
                    .iter()
                    .any(|c| c.id() == u.id() && c.source_digest() == u.source_digest())
            })
            .map(|u| (u.id().to_owned(), u.source_digest()))
            .collect()
    }
}

/// Lower-case hex of `b` (the book's swept digests).
fn hex(b: &[u8]) -> String {
    use std::fmt::Write as _;
    b.iter()
        .fold(String::with_capacity(b.len() * 2), |mut s, x| {
            let _ = write!(s, "{x:02x}");
            s
        })
}

impl PassiveSlot {}

/// How long repeats of one key are gathered into one notice.
const COALESCE: Duration = Duration::from_millis(100);

/// One key's gathered repeats.
struct Gathered {
    target: Target,
    issue: hexe_core::scanner::Issue,
    new: bool,
    count: usize,
}

/// Gathers the booked issues of a short window into one
/// [`EngineNotice::PassiveIssue`] per key (plan §19 V4: a flood of one
/// flaw is a few notices, each standing for its count).
#[derive(Clone)]
struct Coalescer {
    ui: NoticeTx,
    rt: Option<tokio::runtime::Handle>,
    pending: Arc<StdMutex<Pending>>,
}

/// The gathered keys in first-seen order, their index, and whether a
/// flush is due.
#[derive(Default)]
struct Pending {
    order: Vec<(IssueKey, Gathered)>,
    at: std::collections::HashMap<IssueKey, usize>,
    armed: bool,
}

impl Coalescer {
    fn new(ui: NoticeTx, rt: Option<tokio::runtime::Handle>) -> Self {
        Self {
            ui,
            rt,
            pending: Arc::default(),
        }
    }

    /// Gathers one booked issue; the first of a window arms a flush.
    fn add(&self, target: &Target, key: &IssueKey, issue: &hexe_core::scanner::Issue, new: bool) {
        let Some(rt) = &self.rt else {
            // No runtime to wait on: offer it now.
            let _ = self.ui.offer(Self::notice(
                key,
                Gathered {
                    target: target.clone(),
                    issue: issue.clone(),
                    new,
                    count: 1,
                },
            ));
            return;
        };
        let arm = {
            let mut p = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            let p = &mut *p;
            match p.at.get(key).and_then(|&i| p.order.get_mut(i)) {
                Some((_, g)) => {
                    g.target = target.clone();
                    g.issue = issue.clone();
                    g.new |= new;
                    g.count = g.count.saturating_add(1);
                }
                None => {
                    p.at.insert(key.clone(), p.order.len());
                    p.order.push((
                        key.clone(),
                        Gathered {
                            target: target.clone(),
                            issue: issue.clone(),
                            new,
                            count: 1,
                        },
                    ));
                }
            }
            !std::mem::replace(&mut p.armed, true)
        };
        if arm {
            let me = self.clone();
            rt.spawn(async move {
                tokio::time::sleep(COALESCE).await;
                let due = {
                    let mut p = me.pending.lock().unwrap_or_else(PoisonError::into_inner);
                    p.armed = false;
                    p.at.clear();
                    std::mem::take(&mut p.order)
                };
                // Delivered, not offered: a full channel waits here (off the
                // proxy path) rather than losing a new key the list never
                // hears of again.
                for (key, g) in due {
                    if !me.ui.deliver(Self::notice(&key, g)).await {
                        break;
                    }
                }
            });
        }
    }

    fn notice(key: &IssueKey, g: Gathered) -> EngineNotice {
        let mut view = issue_view(&g.issue);
        view.context = passive_context(key);
        EngineNotice::PassiveIssue {
            target: g.target,
            issue: Box::new(view),
            new: g.new,
            count: g.count.max(1),
        }
    }
}

/// The activity log's finding for a plugin's passive hit (its first span).
fn plugin_finding(h: &hexe_core::plugin::PassiveHit) -> hexe_core::plugin::PluginFinding {
    let first = h.spans.first();
    hexe_core::plugin::PluginFinding {
        title: h.title.clone(),
        severity: h.severity,
        detail: h.detail.clone(),
        side: first.map_or(hexe_core::plugin::FindingSide::Response, |(s, _)| *s),
        span: first.map(|(_, sp)| *sp),
    }
}

/// The activity log's name for a row's tool.
fn source_label(source: &ToolSource) -> &'static str {
    match source {
        ToolSource::Proxy => "Proxy",
        ToolSource::Recast => "Recast",
        ToolSource::Ritual => "Ritual",
        ToolSource::Scanner => "Scanner",
        ToolSource::Apprentice => "Apprentice",
        _ => "other",
    }
}

/// The observer chain's entry: the current runner, if passive checks are on.
impl InsertObserver for PassiveSlot {
    fn observe_insert(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        request: &[u8],
        response: Option<&[u8]>,
    ) {
        if let Some(runner) = self.runner() {
            runner.observe_insert(id, source, target, request, response);
        }
    }
}

/// Runs a sweep of `runner` over the project history, reporting to the UI.
async fn run_sweep(
    inner: Arc<Inner>,
    id: RequestId,
    label: String,
    runner: PassiveRunner,
    cancel: CancellationToken,
) {
    let Some(store) = inner.history.clone() else {
        let _ = inner
            .ui
            .deliver(EngineNotice::PassiveSweep {
                sweep: id,
                update: PassiveSweepUpdate::Done {
                    new: 0,
                    known: 0,
                    cancelled: false,
                },
            })
            .await;
        return;
    };
    let ui = inner.ui.clone();
    let check = label.clone();
    let res = runner
        .sweep_with(&store, &cancel, move |done, total| {
            ui.offer(EngineNotice::PassiveSweep {
                sweep: id,
                update: PassiveSweepUpdate::Progress {
                    check: check.clone(),
                    done,
                    total,
                },
            });
        })
        .await;
    if let Ok(r) = &res {
        if !r.cancelled {
            // Plan §19 V2: the user checks this sweep covered need no sweep
            // at the next start while their text stays the same.
            let covered = inner.passive.covered(&runner);
            let changed = {
                let shared = inner.scan_tasks.issues_shared();
                let mut book = shared.lock().unwrap_or_else(PoisonError::into_inner);
                covered
                    .iter()
                    .fold(false, |acc, (id, d)| book.set_swept(id, d) | acc)
            };
            if changed {
                inner.scan_tasks.issues_changed();
            }
        }
    }
    let update = match res {
        Ok(r) => PassiveSweepUpdate::Done {
            new: r.issues,
            known: r.known,
            cancelled: r.cancelled,
        },
        Err(e) => {
            tracing::warn!(error = %e, "passive sweep failed");
            PassiveSweepUpdate::Done {
                new: 0,
                known: 0,
                cancelled: true,
            }
        }
    };
    {
        // Clear the slot unless a newer sweep replaced this one.
        let mut slot = inner
            .passive
            .sweep
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if slot.as_ref().is_some_and(|(s, _)| *s == id) {
            *slot = None;
        }
    }
    let _ = inner
        .ui
        .deliver(EngineNotice::PassiveSweep { sweep: id, update })
        .await;
}

/// Starts a sweep with `runner` (cancelling a running one).
fn start_sweep(inner: &Arc<Inner>, id: RequestId, label: String, runner: PassiveRunner) {
    let cancel = CancellationToken::new();
    if let Some((_, old)) = inner
        .passive
        .sweep
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .replace((id, cancel.clone()))
    {
        old.cancel();
    }
    tokio::spawn(run_sweep(inner.clone(), id, label, runner, cancel));
}

/// The user's passive checks loaded (engine start): the runner takes them
/// and, once the stored book is read, the history is swept with the ones it
/// was not swept with in their current text (plan §19 V2).
pub(super) async fn user_checks_loaded(inner: &Arc<Inner>, id: RequestId, checks: Vec<Check>) {
    inner.passive.set_user_checks(checks.clone());
    inner.scan_tasks.wait_loaded().await;
    let fresh = inner.passive.unswept(&checks);
    if fresh.is_empty() || inner.passive.runner().is_none() {
        return;
    }
    let label = fresh.iter().map(Check::id).collect::<Vec<_>>().join(", ");
    let runner = inner.passive.build(false, &fresh);
    start_sweep(inner, id, label, runner);
}

impl EngineHandle {
    /// Sweeps the project history with the passive checks (`check`: only
    /// that one; `None`: all of them), booking new issues; reports
    /// [`EngineNotice::PassiveSweep`] progress and one `Done`. Idempotent,
    /// sends nothing; a running sweep is cancelled first.
    pub fn passive_sweep(&self, check: Option<&str>) -> RequestId {
        let id = self.next_request();
        let slot = &self.inner.passive;
        let Some(all) = slot.runner() else {
            let ui = self.inner.ui.clone();
            tokio::spawn(async move {
                let _ = ui
                    .deliver(EngineNotice::PassiveSweep {
                        sweep: id,
                        update: PassiveSweepUpdate::Done {
                            new: 0,
                            known: 0,
                            cancelled: true,
                        },
                    })
                    .await;
            });
            return id;
        };
        let (label, runner) = match check {
            Some(c) => {
                let user = slot.parts().user.clone();
                let mut all_checks: Vec<Check> = all.checks().to_vec();
                all_checks.extend(user);
                match all_checks.into_iter().find(|x| x.id() == c) {
                    Some(found) => (c.to_owned(), slot.build(false, &[found])),
                    // A native check: sweep with every check (idempotent).
                    None => (c.to_owned(), all),
                }
            }
            None => ("passive checks".to_owned(), all),
        };
        start_sweep(&self.inner, id, label, runner);
        id
    }

    /// Stops the running passive sweep (what it booked stays).
    pub fn passive_sweep_cancel(&self) {
        if let Some((_, t)) = self
            .inner
            .passive
            .sweep
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            t.cancel();
        }
    }

    /// Applies `[scanner] passive` and `[scanner] trusted_origins`. A
    /// switch is told to the UI ([`EngineNotice::PassiveSwitched`]); one
    /// back on sweeps the history again (the book keeps what it knew, so
    /// only new issues are booked, `scanner-issues.md` §6).
    pub fn configure_passive(&self, enabled: bool, trusted_origins: Vec<String>) {
        let was = self.inner.passive.configure(enabled, trusted_origins);
        if was == enabled {
            return;
        }
        self.inner
            .ui
            .offer(EngineNotice::PassiveSwitched { enabled });
        if enabled {
            self.passive_sweep(None);
        }
    }

    /// `[scanner] passive` as applied.
    pub fn passive_enabled(&self) -> bool {
        self.inner.passive.enabled.load(Ordering::Acquire)
    }

    /// Waits until the passive worker judged every row inserted so far
    /// (tests).
    #[allow(dead_code)]
    pub async fn passive_drain(&self) {
        if let Some(r) = self.inner.passive.runner() {
            r.drain().await;
        }
    }
}
