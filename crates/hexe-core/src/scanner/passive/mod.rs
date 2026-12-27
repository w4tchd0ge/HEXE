//! Passive checks (Phase SC2, plan `docs/design/scanner-checks-plan.md` §3
//! SC2 and §5): zero-request checks over observed, in-scope history,
//! reported as scanner [`Issue`](super::Issue)s in an [`IssueBook`].
//!
//! A [`PassiveRunner`] takes **no client**: it never builds a `SendEngine`
//! and never sends. It runs TOML `kind = "passive"` checks ([`rules`]) and
//! the native passive built-ins ([`builtins`], registered through the
//! plugin `passive_check` surface on a private registry, like third-party
//! ones) over each exchange, plus any plugin passive checks it is given
//! ([`PassiveRunner::with_plugins`]): their findings are booked as issues
//! too.
//!
//! **Where it runs.** On the history [`InsertObserver`] chain (beside Canary
//! and the hooks): the observer copies the exchange (each message cut at
//! its head plus [`MAX_PASSIVE_BODY`] of body) onto a bounded queue
//! ([`QUEUE_JOBS`] jobs, [`QUEUE_BYTES`] bytes) and returns; one worker
//! thread judges the rows in order. A full queue drops the row and counts
//! it ([`PassiveRunner::dropped`]), so a slow check never delays a history
//! insert. The retroactive [`sweep`](PassiveRunner::sweep_with) reads the
//! stored rows page by page, is cancellable, reports progress and is
//! idempotent (a re-swept row books no new issue).
//!
//! **What it reads.** Only **proxied** rows **in the project scope**, read
//! strictly (no scope attached: nothing is in scope); Scanner and Ritual
//! probes, Recast casts and Apprentice sends are not judged. One exception
//! (SR8.a, user decision 2026-12-23): a built-in check that declares it
//! (`referer-leakage`, no other, and no plugin can) is handed the request of
//! a proxied row to a host out of scope when its `Referer` names a page in
//! scope; the issue is filed under that page (`Core::leaking_page`), at most
//! [`MAX_THIRD_PARTY_PER_PAGE`] and one that counts the rest. Issues are
//! keyed per check × scheme / host / port, plus the path template and the
//! check's own item where the check says so ([`IssueKey::passive`]).

pub mod builtins;
pub(crate) mod rules;
pub(crate) mod util;

use std::collections::HashSet;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use bytes::Bytes;

use crate::actions::replay::CancellationToken;
use crate::apprentice::cage::{CageVerdict, ScopeCage};
use crate::contain::contained;
use crate::findings::Side;
use crate::history::{HistoryId, HistoryResult, HistoryStore, InsertObserver, ToolSource};
use crate::http::{HttpMessage, Span};
use crate::insertion::Context;
use crate::matcher::{EvidenceSpan, HitRecord, MatcherId, PayloadView, TransactionId};
use crate::net::{Scheme, Target};
use crate::plugin::{
    FindingSide, PassiveHit, PassiveInput, PluginContext, PluginHost, PluginRegistry, Source,
};
use crate::scope::{NormHost, SharedScope, UrlParts};

use super::check::{Check, CheckInfo};
use super::dedup::{path_template, IssueBook, IssueKey, Recorded};
use super::error::CheckLoadError;
use super::gate::ScanGate;
use super::outcome::Issue;
use super::view::Judged;

/// The most bytes of one message body a passive check reads (1 MiB); the
/// rest of a larger body is not scanned (plan §5: "the cap is stated").
pub const MAX_PASSIVE_BODY: usize = 1 << 20;
/// The most head bytes kept of one message (a longer head is cut).
pub const MAX_PASSIVE_HEAD: usize = 64 * 1024;
/// Most exchanges waiting for the passive worker.
pub const QUEUE_JOBS: usize = 256;
/// Most exchange bytes waiting for the passive worker.
pub const QUEUE_BYTES: usize = 32 << 20;
/// The surface-id prefix of the native built-ins (stripped to the plan id).
pub const BUILTIN_PREFIX: &str = "hexe.passive.";
/// The insertion context a passive issue carries (it has no point).
pub const PASSIVE_CONTEXT: &str = "passive.exchange";
/// The most issue keys one check books from one row (QA-2614).
pub const MAX_KEYS_PER_ROW: usize = 16;
/// The tag of an issue whose evidence row went to a host out of scope
/// (SR8.a): nothing may offer to send that request again.
pub const THIRD_PARTY_TAG: &str = "third-party-receiver";
/// The most third parties' issues one page (check × scheme / host / port) is
/// listed with (SR8.a). A third party picks its own host names, so it could
/// otherwise push every other passive issue out of the book; the rest are
/// counted on one more issue that says so.
pub const MAX_THIRD_PARTY_PER_PAGE: usize = 32;
/// The key item of that one issue. A listed one's names its receiver
/// (`to <host>:<parameter>`).
const UNLISTED_ITEM: &str = "unlisted";
/// How often (rows) a sweep reports progress.
const PROGRESS_EVERY: u64 = 250;

/// One observed exchange handed to the passive checks.
#[derive(Debug, Clone, Copy)]
pub struct PassiveExchange<'a> {
    /// The history row it is stored as (the evidence transaction).
    pub id: HistoryId,
    /// Which tool recorded it.
    pub source: &'a ToolSource,
    /// Where it was sent.
    pub target: &'a Target,
    /// The raw request bytes.
    pub request: &'a [u8],
    /// The raw response bytes, if any.
    pub response: Option<&'a [u8]>,
}

impl PassiveExchange<'_> {
    /// This exchange's URL scheme, from its target (`http` or `https`).
    pub fn scheme(&self) -> Scheme {
        self.target.scheme
    }

    /// The request's `Referer` header as a [`Referrer`] (the referring page),
    /// or `None` when the request carries none. Parsed from the stored request
    /// bytes through the hostile-safe HTTP parser — never panics on a truncated
    /// or malformed head.
    pub fn referrer(&self) -> Option<Referrer> {
        let request = HttpMessage::request(Bytes::copy_from_slice(cut(self.request)));
        let value = request.header_value("referer")?;
        Some(Referrer::from_value(value))
    }

    /// The **pair context** (roadmap §2 G8): this exchange's scheme and its
    /// referring-page context, derived from the stored target and request bytes
    /// only — never a second request. Cross-message passive checks (mixed
    /// content, a cookie observed over cleartext) judge from this view and still
    /// read nothing but observed bytes.
    pub fn pair_context(&self) -> PairContext {
        PairContext {
            scheme: self.scheme(),
            referrer: self.referrer(),
        }
    }
}

/// A request's referring page, from its `Referer` header. Carries the raw
/// header value (untrusted bytes, never interpolated anywhere) and the scheme
/// parsed from it, if the value was an absolute URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Referrer {
    value: Vec<u8>,
    scheme: Option<Scheme>,
}

impl Referrer {
    /// The referrer from a raw `Referer` header value.
    fn from_value(value: &[u8]) -> Self {
        Self {
            value: value.to_vec(),
            scheme: scheme_of_url(value),
        }
    }

    /// The raw header value bytes (untrusted; do not interpolate).
    pub fn value(&self) -> &[u8] {
        &self.value
    }

    /// The referring URL's scheme, if it was an absolute URL.
    pub fn scheme(&self) -> Option<Scheme> {
        self.scheme
    }

    /// True when the referring page was loaded over HTTPS.
    pub fn is_secure(&self) -> bool {
        self.scheme == Some(Scheme::Https)
    }
}

/// The scheme/referrer pair context of one observed exchange (roadmap §2 G8).
/// A read-only view over stored bytes: it sends nothing and holds no evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairContext {
    scheme: Scheme,
    referrer: Option<Referrer>,
}

impl PairContext {
    /// This exchange's URL scheme.
    pub fn scheme(&self) -> Scheme {
        self.scheme
    }

    /// The referring page, if the request carried a `Referer`.
    pub fn referrer(&self) -> Option<&Referrer> {
        self.referrer.as_ref()
    }

    /// True when this exchange travelled over cleartext HTTP.
    pub fn is_cleartext(&self) -> bool {
        matches!(self.scheme, Scheme::Http)
    }

    /// True for the mixed-content shape: a cleartext exchange whose referring
    /// page was loaded over HTTPS (an `https` page pulling an `http`
    /// subresource). The fact two of the §4 checks judge; detection stays with
    /// those checks.
    pub fn is_mixed_content(&self) -> bool {
        self.is_cleartext() && self.referrer.as_ref().is_some_and(Referrer::is_secure)
    }
}

/// The scheme of an absolute URL (the `scheme` before `://`), or `None` for a
/// relative or schemeless value. Never panics on arbitrary bytes.
fn scheme_of_url(value: &[u8]) -> Option<Scheme> {
    let sep = value.windows(3).position(|w| w == b"://")?;
    Scheme::from_bytes(&value[..sep])
}

/// What a retroactive sweep did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SweepReport {
    /// Rows read.
    pub rows: u64,
    /// New issues booked by the sweep.
    pub issues: usize,
    /// Issues the sweep found that the book already held.
    pub known: usize,
    /// The sweep was cancelled before the last row.
    pub cancelled: bool,
}

/// The native built-ins, registered on a private plugin registry.
#[derive(Clone)]
struct Natives {
    registry: PluginRegistry,
    /// The checks that also read a third party's row (SR8.a), called
    /// directly: the plugin surface does not know such rows.
    third_party: Arc<Vec<builtins::Native>>,
    /// Keeps the built-ins' registration handles alive.
    _host: Arc<Mutex<PluginHost>>,
}

/// Hears of every issue a runner books: the target it is filed under (the
/// row's, or the leaking page's for a third party's row), the key, the issue,
/// and whether the entry is new (else a repeat). Called outside the book's
/// lock, on the worker thread or the sweep's; must not block.
pub type BookListener = Arc<dyn Fn(&Target, &IssueKey, &Issue, bool) + Send + Sync>;

/// Hears of the plugin passive checks' hits on a live row (never a sweep's):
/// the row, its tool and each hit with the surface that raised it. The
/// runner is where a plugin passive check runs for an in-scope row, so this
/// is how its result also reaches a log of plugin activity (SC2: one run,
/// two consumers). Called on the worker thread; must not block.
pub type PluginHitListener =
    Arc<dyn Fn(HistoryId, &ToolSource, &[(String, PassiveHit)]) + Send + Sync>;

/// What the worker and the sweep judge with (everything but the queue).
#[derive(Clone, Default)]
struct Core {
    listener: Option<BookListener>,
    plugin_listener: Option<PluginHitListener>,
    checks: Arc<Vec<Check>>,
    natives: Option<Natives>,
    scope: Option<SharedScope>,
    plugins: Option<PluginRegistry>,
    trusted_origins: Arc<Vec<String>>,
    book: Arc<Mutex<IssueBook>>,
}

/// One exchange waiting for the worker.
struct Job {
    id: HistoryId,
    source: ToolSource,
    target: Target,
    request: Bytes,
    response: Option<Bytes>,
}

impl Job {
    fn weight(&self) -> usize {
        self.request
            .len()
            .saturating_add(self.response.as_ref().map_or(0, Bytes::len))
    }
}

/// The queue to the one worker thread, started on the first row.
#[derive(Default)]
struct Queue {
    tx: OnceLock<Option<SyncSender<Job>>>,
    bytes: Arc<AtomicUsize>,
    submitted: AtomicU64,
    finished: Arc<AtomicU64>,
    dropped: AtomicU64,
}

/// Runs the passive checks over observed exchanges and books their issues.
/// Cheap to clone (shares its book and its worker). Takes no client.
#[derive(Clone, Default)]
pub struct PassiveRunner {
    core: Core,
    queue: Arc<Queue>,
}

impl std::fmt::Debug for PassiveRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PassiveRunner")
            .field("checks", &self.core.checks.len())
            .field("natives", &self.core.natives.is_some())
            .field("scoped", &self.core.scope.is_some())
            .field("plugins", &self.core.plugins.is_some())
            .field("trusted_origins", &self.core.trusted_origins.len())
            .finish_non_exhaustive()
    }
}

impl PassiveRunner {
    /// A runner with no checks.
    pub fn new() -> Self {
        Self::default()
    }

    /// A runner with every built-in passive check: the TOML ones
    /// ([`builtins::builtin_passive_checks`]) and the native ones
    /// ([`builtins::PassiveBuiltins`], loaded through the plugin host).
    pub fn builtin() -> Result<Self, CheckLoadError> {
        let checks = builtins::builtin_passive_checks()?;
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        host.load(Arc::new(builtins::PassiveBuiltins))
            .map_err(|e| CheckLoadError::Invalid {
                id: "hexe.passive".to_owned(),
                reason: e.to_string(),
            })?;
        let mut runner = Self::new();
        runner.core.checks = Arc::new(checks);
        runner.core.natives = Some(Natives {
            registry,
            third_party: Arc::new(builtins::third_party_checks()),
            _host: Arc::new(Mutex::new(host)),
        });
        Ok(runner)
    }

    /// A runner over the same configuration with its own worker (a builder
    /// changed something the running worker judges with).
    fn reconfigured(mut self) -> Self {
        self.queue = Arc::default();
        self
    }

    /// Adds a TOML `kind = "passive"` check (an active check is ignored:
    /// it needs probes). A check with the id of one already here replaces
    /// it.
    #[must_use]
    pub fn with_check(mut self, check: Check) -> Self {
        if check.is_passive() {
            let checks = Arc::make_mut(&mut self.core.checks);
            checks.retain(|c| c.id() != check.id());
            checks.push(check);
        }
        self.reconfigured()
    }

    /// The project scope: only in-scope rows are inspected (read strictly;
    /// the module header names the one exception).
    #[must_use]
    pub fn with_scope(mut self, scope: SharedScope) -> Self {
        self.core.scope = Some(scope);
        self.reconfigured()
    }

    /// Attaches the shared [`ScanGate`] (roadmap §2 G1): the passive runner
    /// takes the gate's scope, so it judges exactly the rows the active runner
    /// driven by the same gate may probe — one meaning of "in scope" for
    /// observing and for probing alike. The gate's budget is not used here:
    /// passive checks send nothing, so they spend nothing.
    #[must_use]
    pub fn with_gate(self, gate: &ScanGate) -> Self {
        self.with_scope(gate.scope().clone())
    }

    /// The plugin registry whose `passive_check` surfaces also run; their
    /// findings are booked as issues.
    #[must_use]
    pub fn with_plugins(mut self, plugins: PluginRegistry) -> Self {
        self.core.plugins = Some(plugins);
        self.reconfigured()
    }

    /// Hears of the plugin passive checks' hits on each live row (see
    /// [`PluginHitListener`]); a sweep does not report to it.
    #[must_use]
    pub fn with_plugin_listener(mut self, listener: PluginHitListener) -> Self {
        self.core.plugin_listener = Some(listener);
        self.reconfigured()
    }

    /// True when `exchange` is one this runner reads (in scope, strictly,
    /// and not a scanner or Ritual probe): its plugin passive checks run
    /// here, so another caller need not run them again.
    pub fn reads(&self, source: &ToolSource, target: &Target, request: &HttpMessage) -> bool {
        self.core.reads(source, target, request)
    }

    /// Origins the project trusts (`cors-reflected-origin` stays quiet
    /// when the reflected origin is one of them).
    #[must_use]
    pub fn with_trusted_origins(mut self, origins: Vec<String>) -> Self {
        self.core.trusted_origins = Arc::new(origins);
        self.reconfigured()
    }

    /// Books into `book` instead of the runner's own (the engine shares
    /// the project's issue book with the scan path).
    #[must_use]
    pub fn with_book(mut self, book: Arc<Mutex<IssueBook>>) -> Self {
        self.core.book = book;
        self.reconfigured()
    }

    /// Calls `listener` for every issue booked (new or repeated).
    #[must_use]
    pub fn with_listener(mut self, listener: BookListener) -> Self {
        self.core.listener = Some(listener);
        self.reconfigured()
    }

    /// The runner's TOML checks.
    pub fn checks(&self) -> &[Check] {
        &self.core.checks
    }

    /// The ids of the checks this runner runs: its TOML checks, then the
    /// native built-ins (by their plan ids).
    pub fn check_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.core.checks.iter().map(|c| c.id().to_owned()).collect();
        if let Some(n) = &self.core.natives {
            for id in n.registry.passive_check_ids() {
                let id = id.strip_prefix(BUILTIN_PREFIX).unwrap_or(&id).to_owned();
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        ids
    }

    /// The native checks of this runner (the built-ins and plugin passive
    /// checks) that no TOML check shadows: plan id and name.
    pub fn native_checks(&self) -> Vec<(String, String)> {
        let Some(n) = &self.core.natives else {
            return Vec::new();
        };
        n.registry
            .passive_check_names()
            .into_iter()
            .map(|(id, name)| {
                (
                    id.strip_prefix(BUILTIN_PREFIX).unwrap_or(&id).to_owned(),
                    name,
                )
            })
            .filter(|(id, _)| !self.core.checks.iter().any(|c| c.id() == id))
            .collect()
    }

    /// Runs every check over `exchange` and returns its issues without
    /// booking them (none for an out-of-scope row, but for the module
    /// header's one exception).
    pub fn inspect(&self, exchange: &PassiveExchange<'_>) -> Vec<Issue> {
        let request = HttpMessage::request(Bytes::copy_from_slice(cut(exchange.request)));
        let response = exchange
            .response
            .map(|r| HttpMessage::response(Bytes::copy_from_slice(cut(r))));
        self.core
            .judge(
                exchange.id,
                exchange.source,
                exchange.target,
                &request,
                response.as_ref(),
                false,
            )
            .1
            .into_iter()
            .map(|(_, issue)| issue)
            .collect()
    }

    /// Runs every check over `exchange` and books its issues; returns how
    /// many were booked (new entries and repeats).
    pub fn observe(&self, exchange: &PassiveExchange<'_>) -> usize {
        let request = HttpMessage::request(Bytes::copy_from_slice(cut(exchange.request)));
        let response = exchange
            .response
            .map(|r| HttpMessage::response(Bytes::copy_from_slice(cut(r))));
        let (new, known) = self.core.observe(
            exchange.id,
            exchange.source,
            exchange.target,
            &request,
            response.as_ref(),
        );
        new + known
    }

    /// The history observer that feeds inserted rows to this runner's
    /// bounded worker (never blocking the insert).
    pub fn observer(&self) -> Arc<dyn InsertObserver> {
        Arc::new(self.clone())
    }

    /// Hands one row to the worker; never waits. A full queue drops it.
    fn enqueue(&self, job: Job) {
        let q = &self.queue;
        let weight = job.weight();
        let tx = q.tx.get_or_init(|| start(self.core.clone(), q));
        q.submitted.fetch_add(1, Ordering::AcqRel);
        let mut cur = q.bytes.load(Ordering::Acquire);
        let room = loop {
            let next = cur.saturating_add(weight);
            if next > QUEUE_BYTES {
                break false;
            }
            match q
                .bytes
                .compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => break true,
                Err(now) => cur = now,
            }
        };
        let sent = room
            && match tx {
                Some(tx) => match tx.try_send(job) {
                    Ok(()) => true,
                    Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
                },
                None => false,
            };
        if sent {
            return;
        }
        if room {
            q.bytes.fetch_sub(weight, Ordering::AcqRel);
        }
        q.finished.fetch_add(1, Ordering::AcqRel);
        let total = q.dropped.fetch_add(1, Ordering::Relaxed).saturating_add(1);
        if total == 1 || total.is_multiple_of(100) {
            tracing::warn!(total, "passive queue full: rows not checked");
        }
    }

    /// Rows the worker never judged because its queue was full, so far.
    pub fn dropped(&self) -> u64 {
        self.queue.dropped.load(Ordering::Relaxed)
    }

    /// Waits until the worker has judged every row handed to it so far.
    pub async fn drain(&self) {
        let goal = self.queue.submitted.load(Ordering::Acquire);
        while self.queue.finished.load(Ordering::Acquire) < goal {
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
    }

    /// The retroactive sweep: inspects every stored row of `store` (in
    /// scope), books new issues, sends nothing. Idempotent.
    pub async fn sweep(&self, store: &HistoryStore) -> HistoryResult<SweepReport> {
        self.sweep_with(store, &CancellationToken::new(), |_, _| {})
            .await
    }

    /// [`sweep`](Self::sweep), stopped by `cancel` (within one row) and
    /// reporting `progress(rows read, rows in the store)` every few hundred
    /// rows and at the end. Runs on the blocking pool.
    pub async fn sweep_with(
        &self,
        store: &HistoryStore,
        cancel: &CancellationToken,
        progress: impl Fn(u64, u64) + Send + Sync + 'static,
    ) -> HistoryResult<SweepReport> {
        let total = store.len().await?;
        let mut core = self.core.clone();
        // A sweep re-reads old rows: their plugin hits were reported live.
        core.plugin_listener = None;
        let new = Arc::new(AtomicUsize::new(0));
        let known = Arc::new(AtomicUsize::new(0));
        let stopped = Arc::new(AtomicBool::new(false));
        let (n2, k2, s2) = (new.clone(), known.clone(), stopped.clone());
        let cancel = cancel.clone();
        let cap = MAX_PASSIVE_HEAD + MAX_PASSIVE_BODY;
        let mut read = 0u64;
        let rows = store
            .for_each_message_with_target(cap, move |m| {
                if cancel.is_cancelled() {
                    s2.store(true, Ordering::Release);
                    return ControlFlow::Break(());
                }
                let request = HttpMessage::request(m.request);
                let response = m.response.map(HttpMessage::response);
                let (a, b) = core.observe(m.id, &m.source, &m.target, &request, response.as_ref());
                n2.fetch_add(a, Ordering::AcqRel);
                k2.fetch_add(b, Ordering::AcqRel);
                read += 1;
                if read.is_multiple_of(PROGRESS_EVERY) {
                    progress(read, total.max(read));
                }
                ControlFlow::Continue(())
            })
            .await?;
        let cancelled = stopped.load(Ordering::Acquire);
        Ok(SweepReport {
            rows: if cancelled {
                rows.saturating_sub(1)
            } else {
                rows
            },
            issues: new.load(Ordering::Acquire),
            known: known.load(Ordering::Acquire),
            cancelled,
        })
    }

    /// A copy of the issue book.
    pub fn issue_book(&self) -> IssueBook {
        self.core
            .book
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The shared issue book itself.
    pub fn book(&self) -> Arc<Mutex<IssueBook>> {
        Arc::clone(&self.core.book)
    }
}

/// Starts the worker thread (`None` if the system refused one).
fn start(core: Core, q: &Queue) -> Option<SyncSender<Job>> {
    let (tx, rx) = sync_channel::<Job>(QUEUE_JOBS);
    let bytes = Arc::clone(&q.bytes);
    let finished = Arc::clone(&q.finished);
    match std::thread::Builder::new()
        .name("hexe-passive".to_owned())
        .spawn(move || work(&core, &rx, &bytes, &finished))
    {
        Ok(_) => Some(tx),
        Err(e) => {
            tracing::warn!(error = %e, "passive worker did not start");
            None
        }
    }
}

/// The worker: judges each row in order until every sender is gone.
fn work(core: &Core, rx: &Receiver<Job>, bytes: &AtomicUsize, finished: &AtomicU64) {
    while let Ok(job) = rx.recv() {
        bytes.fetch_sub(job.weight(), Ordering::AcqRel);
        let request = HttpMessage::request(job.request);
        let response = job.response.map(HttpMessage::response);
        // A panicking check must not end the worker (later rows would wait
        // forever); the row is simply not judged.
        let judged = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            core.observe(
                job.id,
                &job.source,
                &job.target,
                &request,
                response.as_ref(),
            )
        }));
        if judged.is_err() {
            tracing::warn!(row = job.id.0, "a passive check panicked; row not judged");
        }
        finished.fetch_add(1, Ordering::AcqRel);
    }
}

/// `raw` cut at its head ([`MAX_PASSIVE_HEAD`] at most) plus
/// [`MAX_PASSIVE_BODY`] of body.
fn cut(raw: &[u8]) -> &[u8] {
    let window = raw.get(..raw.len().min(MAX_PASSIVE_HEAD)).unwrap_or(raw);
    let head_end = window
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|p| p + 4)
        .or_else(|| window.windows(2).position(|w| w == b"\n\n").map(|p| p + 2))
        .unwrap_or(window.len());
    let end = head_end.saturating_add(MAX_PASSIVE_BODY).min(raw.len());
    raw.get(..end).unwrap_or(raw)
}

/// The plugin [`Source`] of a history row's tool.
fn plugin_source(source: &ToolSource) -> Source {
    match source {
        ToolSource::Proxy => Source::Proxy,
        ToolSource::Recast => Source::Recast,
        ToolSource::Ritual => Source::Ritual,
        _ => Source::Other,
    }
}

/// The evidence record of a passive issue in row `id`.
fn hit_record(
    matcher: &str,
    confidence: f64,
    id: HistoryId,
    spans: &[(Side, Span)],
    judged: Option<&Judged>,
) -> HitRecord {
    let txn = TransactionId::from(id);
    let mut hit = HitRecord::empty(MatcherId::new(matcher), confidence);
    hit.touch_txn(txn);
    for (side, span) in spans {
        let (Ok(a), Ok(b)) = (u32::try_from(span.start), u32::try_from(span.end)) else {
            continue;
        };
        // A response span names the stored (raw) bytes, never the decoded
        // view's offsets (a content-coded body: the whole raw body).
        let (a, b) = match (side, judged) {
            (Side::Response, Some(j)) if b > a => {
                let r = j.to_raw(a..b);
                (r.start, r.end)
            }
            _ => (a, b),
        };
        if b <= a {
            continue;
        }
        hit.add_span(EvidenceSpan {
            txn,
            which: *side,
            byte_range: a..b,
        });
    }
    hit
}

impl Core {
    /// True when the row is one passive checks read: in scope (strictly,
    /// by its target and request line) and not a scanner or Ritual probe.
    fn reads(&self, source: &ToolSource, target: &Target, request: &HttpMessage) -> bool {
        // Plan §19 (spec §187): proxied rows only. Scanner and Ritual rows
        // carry probes; a Recast cast or an Apprentice send is the user's
        // (or the agent's) own request.
        if !matches!(source, ToolSource::Proxy) {
            return false;
        }
        let Some(scope) = &self.scope else {
            return false;
        };
        matches!(
            ScopeCage::new(scope.clone()).check_request(target, request),
            CageVerdict::Allowed
        )
    }

    /// The in-scope page a proxied request to a host **out of** scope came
    /// from, by its first `Referer` (SR8.a); `None` for every other row and
    /// for a `Referer` that is missing, relative, unreadable or out of scope.
    ///
    /// Asked for rows [`reads`](Self::reads) refused. The header comes
    /// first: most such rows end there.
    fn leaking_page(
        &self,
        source: &ToolSource,
        target: &Target,
        request: &HttpMessage,
    ) -> Option<Target> {
        if !matches!(source, ToolSource::Proxy) {
            return None;
        }
        let referer = request.header_value("referer")?;
        let scope = self.scope.as_ref()?.get();
        let referer = String::from_utf8_lossy(referer);
        let page = UrlParts::parse(referer.trim())?;
        // A path left out of a host in scope is no third party, also when
        // the scope says more about other ports or protocols of that host.
        // An excluded port or protocol itself is one: that is how the site
        // map writes an excluded host.
        if !scope.is_in_scope(&page)
            || scope.host_in_scope(&target.host)
            || scope.service_in_scope(target)
        {
            return None;
        }
        // One spelling per host: the page's issues share a key.
        let host = NormHost::parse(page.host).ok()?.text();
        Some(Target::new(page.scheme, host, page.port))
    }

    /// The issues of the declared checks on a third party's row, filed under
    /// `page`. They get the request only.
    fn judge_third_party(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        request: &HttpMessage,
        page: &Target,
    ) -> Vec<(IssueKey, Issue)> {
        let Some(natives) = &self.natives else {
            return Vec::new();
        };
        let scope = self.scope.as_ref().map(SharedScope::get);
        let input = PassiveInput {
            request,
            response: None,
            source: plugin_source(source),
            target,
            trusted_origins: &self.trusted_origins,
            scope: scope.as_deref(),
        };
        let mut out: Vec<(IssueKey, Issue)> = Vec::new();
        for check in natives.third_party.iter() {
            let hits = match contained(|| check.observe_third_party(&input)) {
                Ok(hits) => hits,
                Err(why) => {
                    tracing::warn!(row = id.0, panic = %why, "a passive check panicked");
                    continue;
                }
            };
            for hit in hits.into_iter().take(MAX_KEYS_PER_ROW) {
                let Some(check_id) = hit.check_id.clone() else {
                    continue;
                };
                let (key, mut issue) = hit_issue(&check_id, hit, id, page, "", None);
                issue.tags.push(THIRD_PARTY_TAG.to_owned());
                if !out.iter().any(|(k, _)| *k == key) {
                    out.push((key, issue));
                }
            }
        }
        out
    }

    /// Judges one row and books its issues: (new entries, repeats).
    fn observe(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        request: &HttpMessage,
        response: Option<&HttpMessage>,
    ) -> (usize, usize) {
        let (page, found) = self.judge(id, source, target, request, response, true);
        let filed = page.as_ref().unwrap_or(target);
        if found.is_empty() {
            return (0, 0);
        }
        let mut booked = Vec::new();
        let (mut new, mut known) = (0, 0);
        {
            let mut book = self.book.lock().unwrap_or_else(PoisonError::into_inner);
            for (key, issue) in found {
                let (key, issue) = match &page {
                    Some(page) if third_parties_full(&book, &key) => unlisted(page, issue),
                    _ => (key, issue),
                };
                // A row already counted under this key (a re-sweep) is not
                // another occurrence (QA-2612), and the UI is not told.
                let fresh = match book.record_row(key.clone(), &issue, TransactionId::from(id).0) {
                    None => {
                        known += 1;
                        continue;
                    }
                    Some(Recorded::New(_)) => {
                        new += 1;
                        true
                    }
                    Some(Recorded::Repeat(_)) => {
                        known += 1;
                        false
                    }
                };
                if self.listener.is_some() {
                    booked.push((key, issue, fresh));
                }
            }
        }
        if let Some(listen) = &self.listener {
            for (key, issue, fresh) in &booked {
                listen(filed, key, issue, *fresh);
            }
        }
        (new, known)
    }

    /// The issues on one row, and the page they are filed under when that is
    /// not the row's own target (a third party's row, SR8.a). The one place
    /// that decides whether a row reaches a check at all.
    fn judge(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        request: &HttpMessage,
        response: Option<&HttpMessage>,
        report: bool,
    ) -> (Option<Target>, Vec<(IssueKey, Issue)>) {
        if self.reads(source, target, request) {
            let found = self.judge_in_scope(id, source, target, request, response, report);
            return (None, found);
        }
        match self.leaking_page(source, target, request) {
            Some(page) => {
                let found = self.judge_third_party(id, source, target, request, &page);
                (Some(page), found)
            }
            None => (None, Vec::new()),
        }
    }

    /// Every check's issues on one in-scope row, one per key.
    fn judge_in_scope(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        request: &HttpMessage,
        response: Option<&HttpMessage>,
        report: bool,
    ) -> Vec<(IssueKey, Issue)> {
        // QA-2611: checks read the body as the application meant it (chunk
        // framing removed, `Content-Encoding` undone, bounded like the read
        // itself); every span is mapped back onto the stored bytes.
        let judged = response.map(|r| Judged::of_limited(r, MAX_PASSIVE_BODY as u64));
        let response = judged.as_ref().map(|j| &j.view);
        let judged = judged.as_ref();
        let path = request
            .request_line()
            .map(|l| path_template(&String::from_utf8_lossy(request.span_bytes(l.path))))
            .unwrap_or_default();
        let mut out: Vec<(IssueKey, Issue)> = Vec::new();
        let mut seen: HashSet<IssueKey> = HashSet::new();
        let mut per_check: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        let mut push = |key: IssueKey, issue: Issue| {
            // QA-2614: one row books at most MAX_KEYS_PER_ROW keys per check
            // (5,000 fresh cookie names must not flush the book).
            let n = per_check.entry(key.check_id.clone()).or_insert(0);
            if *n >= MAX_KEYS_PER_ROW {
                return;
            }
            if seen.insert(key.clone()) {
                *n += 1;
                out.push((key, issue));
            }
        };

        for check in self.checks.iter() {
            let Some(rules) = check.passive_rules() else {
                continue;
            };
            if let Some(w) = check.when() {
                if w.scheme_mismatch(target.scheme).is_some()
                    || w.request_mismatch(request, None).is_some()
                {
                    continue;
                }
                if w.needs_response() {
                    match response {
                        Some(r) if w.response_mismatch(r).is_none() => {}
                        _ => continue,
                    }
                }
            }
            let Some(hit) = rules.judge(request, response) else {
                continue;
            };
            let severity = hit
                .severity_floor
                .map_or(check.severity(), |f| f.max(check.severity()));
            let key = IssueKey::passive(
                check.id(),
                target,
                rules.per_path.then(|| path.clone()),
                Some(hit.item.clone()),
            );
            let issue = Issue {
                check_id: check.id().to_owned(),
                name: check.name().to_owned(),
                severity,
                tags: check.tags().to_vec(),
                confidence: hit.confidence,
                insertion: Context::Plugin(PASSIVE_CONTEXT.to_owned()),
                payload: PayloadView::verbatim(Vec::new()),
                hit: hit_record("signature", hit.confidence, id, &hit.spans, judged),
                origin_ref: format!("passive/{}", check.id()),
                info: check.info_arc(),
                oast: Vec::new(),
            };
            push(key, issue);
        }

        let scope = self.scope.as_ref().map(SharedScope::get);
        let input = PassiveInput {
            request,
            response,
            source: plugin_source(source),
            target,
            trusted_origins: &self.trusted_origins,
            scope: scope.as_deref(),
        };
        let cx = PluginContext::new(input.source);
        if let Some(n) = &self.natives {
            for (surface, hit) in n.registry.passive_hits(&input, &cx) {
                let check_id = hit.check_id.clone().unwrap_or_else(|| {
                    surface
                        .strip_prefix(BUILTIN_PREFIX)
                        .unwrap_or(&surface)
                        .to_owned()
                });
                let (key, issue) = hit_issue(&check_id, hit, id, target, &path, judged);
                push(key, issue);
            }
        }
        if let Some(plugins) = &self.plugins {
            let hits = plugins.passive_hits(&input, &cx);
            if let Some(listen) = self.plugin_listener.as_ref().filter(|_| report) {
                if !hits.is_empty() {
                    listen(id, source, &hits);
                }
            }
            for (surface, hit) in hits {
                // A plugin's issue is filed under its own surface: it may
                // not speak for a built-in check.
                let check_id = match &hit.check_id {
                    Some(c) => format!("{surface}:{c}"),
                    None => surface,
                };
                let (key, issue) = hit_issue(&check_id, hit, id, target, &path, judged);
                push(key, issue);
            }
        }
        out
    }
}

/// True when `key`, a third party's, would be a new entry on a page that is
/// listed with [`MAX_THIRD_PARTY_PER_PAGE`] of them already. (Merging a book
/// read from a file with what was booked meanwhile can put a page over it,
/// once per project opened.)
fn third_parties_full(book: &IssueBook, key: &IssueKey) -> bool {
    let mut listed = 0usize;
    for e in book.entries() {
        if e.key == *key {
            return false;
        }
        let same_page = e.key.check_id == key.check_id
            && e.key.scheme == key.scheme
            && e.key.host == key.host
            && e.key.port == key.port;
        if same_page
            && e.key.variant.as_deref() != Some(UNLISTED_ITEM)
            && e.issue.tags.iter().any(|t| t == THIRD_PARTY_TAG)
        {
            listed += 1;
        }
    }
    listed >= MAX_THIRD_PARTY_PER_PAGE
}

/// The issue (and its key) that counts `issue` on a full page: one for every
/// third party that is not listed. It keeps the tag, the grade and the row.
fn unlisted(page: &Target, issue: Issue) -> (IssueKey, Issue) {
    let key = IssueKey::passive(&issue.check_id, page, None, Some(UNLISTED_ITEM.to_owned()));
    let info = CheckInfo {
        description: Some(format!(
            "This page is already listed with {MAX_THIRD_PARTY_PER_PAGE} leaks to hosts out of scope, one for each host and parameter. Further ones are not listed: they are counted here, one for each request. The evidence is one of these requests."
        )),
        ..CheckInfo::default()
    };
    let issue = Issue {
        name: "Referer leaked to further hosts: counted, not listed".to_owned(),
        info: Arc::new(info),
        ..issue
    };
    (key, issue)
}

/// The most characters a passive issue's title keeps (plan §19 V1).
pub const MAX_TITLE_CHARS: usize = 200;
/// The most characters a passive issue's detail keeps.
pub const MAX_DETAIL_CHARS: usize = 2_000;

/// `text` through the shared visible-escape model, cut with `…` to `max`
/// characters.
fn visible(text: &str, max: usize) -> String {
    // The cut mark is one character of the bound.
    crate::transmuter::selection::escape_display(text.as_bytes(), max.saturating_sub(1))
}

/// The issue (and its key) of one native or plugin [`PassiveHit`].
fn hit_issue(
    check_id: &str,
    hit: PassiveHit,
    id: HistoryId,
    target: &Target,
    path: &str,
    judged: Option<&Judged>,
) -> (IssueKey, Issue) {
    let spans: Vec<(Side, Span)> = hit
        .spans
        .iter()
        .map(|(side, span)| {
            let side = match side {
                FindingSide::Request => Side::Request,
                FindingSide::Response => Side::Response,
            };
            (side, *span)
        })
        .collect();
    let key = IssueKey::passive(
        check_id,
        target,
        hit.per_path.then(|| path.to_owned()),
        hit.item.clone(),
    );
    // Plan §19 V1: a title or detail can carry server text (a cookie name,
    // a JWT issuer, a plugin echoing a header): the shared visible-escape
    // model (controls, bidi, zero-width shown as escapes) and a cut.
    let detail = visible(&hit.detail, MAX_DETAIL_CHARS);
    let info = CheckInfo {
        description: (!detail.trim().is_empty()).then_some(detail),
        ..CheckInfo::default()
    };
    let issue = Issue {
        check_id: check_id.to_owned(),
        name: visible(&hit.title, MAX_TITLE_CHARS),
        severity: hit.severity,
        tags: vec!["passive".to_owned()],
        confidence: hit.confidence,
        insertion: Context::Plugin(PASSIVE_CONTEXT.to_owned()),
        payload: PayloadView::verbatim(Vec::new()),
        hit: hit_record("passive", hit.confidence, id, &spans, judged),
        origin_ref: format!("passive/{check_id}"),
        info: Arc::new(info),
        oast: Vec::new(),
    };
    (key, issue)
}

/// The runner as a history observer: each inserted row is copied onto the
/// bounded queue (never blocking the insert).
impl InsertObserver for PassiveRunner {
    fn observe_insert(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        request: &[u8],
        response: Option<&[u8]>,
    ) {
        // An early out that saves the copy; `Core::reads` is the rule (the
        // sweep path relies on it alone).
        if !matches!(source, ToolSource::Proxy) {
            return;
        }
        self.enqueue(Job {
            id,
            source: source.clone(),
            target: target.clone(),
            request: Bytes::copy_from_slice(cut(request)),
            response: response.map(|r| Bytes::copy_from_slice(cut(r))),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_keeps_the_head_and_caps_the_body() {
        let mut raw = b"HTTP/1.1 200 OK\r\nA: b\r\n\r\n".to_vec();
        let head = raw.len();
        raw.extend(std::iter::repeat_n(b'x', MAX_PASSIVE_BODY + 10));
        assert_eq!(cut(&raw).len(), head + MAX_PASSIVE_BODY);
        assert_eq!(cut(b"GET / HTTP/1.1\r\n"), b"GET / HTTP/1.1\r\n");
        assert_eq!(cut(b""), b"");
    }

    // ---- G8 pair context (roadmap §2) ------------------------------------

    fn exchange<'a>(target: &'a Target, request: &'a [u8]) -> PassiveExchange<'a> {
        PassiveExchange {
            id: HistoryId(1),
            source: &ToolSource::Proxy,
            target,
            request,
            response: None,
        }
    }

    #[test]
    fn pair_context_reads_scheme_from_the_target() {
        let https = Target::new(Scheme::Https, "shop.test", 443);
        let http = Target::new(Scheme::Http, "shop.test", 80);
        let req = b"GET / HTTP/1.1\r\nHost: shop.test\r\n\r\n";
        assert_eq!(exchange(&https, req).scheme(), Scheme::Https);
        assert!(!exchange(&https, req).pair_context().is_cleartext());
        assert_eq!(exchange(&http, req).scheme(), Scheme::Http);
        assert!(exchange(&http, req).pair_context().is_cleartext());
    }

    #[test]
    fn pair_context_parses_the_referer_header() {
        let http = Target::new(Scheme::Http, "cdn.test", 80);
        let req = b"GET /a.js HTTP/1.1\r\nHost: cdn.test\r\nReferer: https://shop.test/p\r\n\r\n";
        let cx = exchange(&http, req).pair_context();
        let referrer = cx.referrer().expect("a referrer");
        assert_eq!(referrer.value(), b"https://shop.test/p");
        assert_eq!(referrer.scheme(), Some(Scheme::Https));
        assert!(referrer.is_secure());
        // An https page pulling this http subresource is the mixed-content shape.
        assert!(cx.is_mixed_content());
    }

    #[test]
    fn mixed_content_needs_both_a_cleartext_hop_and_a_secure_referrer() {
        let https = Target::new(Scheme::Https, "shop.test", 443);
        let http = Target::new(Scheme::Http, "cdn.test", 80);
        // https subresource, https referrer: not mixed content.
        let secure = b"GET /a.js HTTP/1.1\r\nHost: cdn.test\r\nReferer: https://shop.test/\r\n\r\n";
        assert!(!exchange(&https, secure).pair_context().is_mixed_content());
        // http subresource, http referrer: cleartext throughout, not mixed.
        let plain = b"GET /a.js HTTP/1.1\r\nHost: cdn.test\r\nReferer: http://shop.test/\r\n\r\n";
        let cx = exchange(&http, plain).pair_context();
        assert!(cx.is_cleartext());
        assert!(!cx.is_mixed_content());
        assert_eq!(cx.referrer().and_then(Referrer::scheme), Some(Scheme::Http));
    }

    #[test]
    fn referrer_is_none_when_absent_and_schemeless_when_relative() {
        let http = Target::new(Scheme::Http, "cdn.test", 80);
        let none = b"GET / HTTP/1.1\r\nHost: cdn.test\r\n\r\n";
        assert!(exchange(&http, none).referrer().is_none());
        // A relative referrer has no scheme (and so is not a mixed-content hit).
        let relative = b"GET / HTTP/1.1\r\nHost: cdn.test\r\nReferer: /prev\r\n\r\n";
        let r = exchange(&http, relative).referrer().expect("a referrer");
        assert_eq!(r.scheme(), None);
        assert!(!exchange(&http, relative).pair_context().is_mixed_content());
    }

    #[test]
    fn pair_context_does_not_panic_on_a_truncated_head() {
        let http = Target::new(Scheme::Http, "cdn.test", 80);
        // A head cut mid-header-value: parsing must not panic; no referrer.
        let truncated = b"GET / HTTP/1.1\r\nHost: cdn.test\r\nRefer";
        let cx = exchange(&http, truncated).pair_context();
        assert_eq!(cx.scheme(), Scheme::Http);
        let _ = cx.referrer();
    }

    /// A simple reference for the scheme of an absolute URL: the text before
    /// `://`, lowercased, must be exactly `http` or `https`.
    fn reference_scheme(value: &[u8]) -> Option<Scheme> {
        let sep = value.windows(3).position(|w| w == b"://")?;
        match value[..sep].to_ascii_lowercase().as_slice() {
            b"http" => Some(Scheme::Http),
            b"https" => Some(Scheme::Https),
            _ => None,
        }
    }

    proptest::proptest! {
        /// Parsing the pair context from arbitrary request bytes never panics,
        /// and the referrer scheme matches the reference (untrusted input,
        /// roadmap §2 G8 / rule 2).
        #[test]
        fn pair_context_is_panic_free_over_arbitrary_bytes(
            value in proptest::collection::vec(proptest::num::u8::ANY, 0..64),
        ) {
            let http = Target::new(Scheme::Http, "h.test", 80);
            let mut req = b"GET / HTTP/1.1\r\nHost: h.test\r\nReferer: ".to_vec();
            req.extend_from_slice(&value);
            req.extend_from_slice(b"\r\n\r\n");
            let cx = exchange(&http, &req).pair_context();
            // A header value cannot contain CR/LF/NUL and still be one value;
            // compare against the parser's own view of the value.
            if let Some(r) = cx.referrer() {
                proptest::prop_assert_eq!(r.scheme(), reference_scheme(r.value()));
            }
        }
    }

    /// The built-in runner with `shop.test` in scope, built once: the
    /// property below asks it for every case.
    fn shop_runner() -> &'static PassiveRunner {
        use crate::scope::{Scope, ScopeRule};

        static RUNNER: OnceLock<PassiveRunner> = OnceLock::new();
        RUNNER.get_or_init(|| {
            let scope = Scope::new().include(ScopeRule::host("shop.test").unwrap());
            PassiveRunner::builtin()
                .expect("built-ins")
                .with_scope(SharedScope::new(scope))
        })
    }

    proptest::proptest! {
        /// SR8.a: a hostile `Referer` on a row to a host out of scope never
        /// panics. A page in scope is found, and its secret reported,
        /// whatever follows it; what is reported is that one check's, for
        /// that page, tagged, and names the receiver.
        #[test]
        fn a_hostile_referer_of_a_third_party_row_is_contained(
            value in proptest::collection::vec(proptest::num::u8::ANY, 0..64),
            in_scope_start in proptest::bool::ANY,
        ) {
            let runner = shop_runner();
            let mut req = b"GET / HTTP/1.1\r\nHost: cdn.test\r\nReferer: ".to_vec();
            if in_scope_start {
                req.extend_from_slice(b"https://shop.test/?api_key=");
                req.extend_from_slice(b"q8Xz1LmN0pR4sT7vW2yA5bC9&");
            }
            req.extend_from_slice(&value);
            req.extend_from_slice(b"\r\n\r\n");
            let target = Target::new(Scheme::Https, "cdn.test", 443);
            let issues = runner.inspect(&exchange(&target, &req));
            let request = HttpMessage::request(req);
            let page = runner.core.leaking_page(&ToolSource::Proxy, &target, &request);
            if in_scope_start {
                proptest::prop_assert!(!issues.is_empty());
            }
            match page {
                Some(page) => proptest::prop_assert_eq!(page.host, "shop.test"),
                None => proptest::prop_assert!(!in_scope_start && issues.is_empty()),
            }
            for issue in &issues {
                proptest::prop_assert_eq!(issue.check_id.as_str(), "referer-leakage");
                proptest::prop_assert!(issue.name.contains("cdn.test"), "{}", issue.name);
                proptest::prop_assert!(issue.tags.iter().any(|t| t == THIRD_PARTY_TAG));
            }
        }
    }

    /// G1: the passive runner judges through the gate's **live** scope. A row
    /// that is in scope is inspected; after the gate's scope is narrowed through
    /// the shared handle, the same row is out of scope and yields nothing — the
    /// scope change applies to passive judging as it does to active probing.
    #[test]
    fn a_scope_change_through_the_gate_applies_to_passive_judging() {
        use crate::scope::{Scope, ScopeRule, SharedScope};

        let scope = SharedScope::new(Scope::new().include(ScopeRule::host("shop.test").unwrap()));
        let gate = ScanGate::new(scope.clone());
        let runner = PassiveRunner::builtin()
            .expect("built-ins")
            .with_gate(&gate);

        let target = Target::new(Scheme::Https, "shop.test", 443);
        let req = b"GET / HTTP/1.1\r\nHost: shop.test\r\n\r\n";
        let resp = b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<p>";
        let ex = PassiveExchange {
            id: HistoryId(1),
            source: &ToolSource::Proxy,
            target: &target,
            request: req,
            response: Some(resp),
        };
        assert!(
            !runner.inspect(&ex).is_empty(),
            "in scope: the html response is judged"
        );

        // Narrow the gate's scope to exclude the host; the same row is now out
        // of scope and nothing is judged.
        scope.set(Scope::new().include(ScopeRule::host("other.test").unwrap()));
        assert!(
            runner.inspect(&ex).is_empty(),
            "out of scope after the change: nothing judged"
        );
    }

    #[tokio::test]
    async fn an_unscoped_runner_reads_nothing() {
        let runner = PassiveRunner::builtin().expect("built-ins");
        let target = Target::new(crate::net::Scheme::Https, "shop.test", 443);
        let req = b"GET / HTTP/1.1\r\nHost: shop.test\r\n\r\n";
        let resp = b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<p>";
        let ex = PassiveExchange {
            id: HistoryId(1),
            source: &ToolSource::Proxy,
            target: &target,
            request: req,
            response: Some(resp),
        };
        assert!(runner.inspect(&ex).is_empty(), "no scope: nothing in scope");
        for i in 0..10 {
            runner.observe_insert(HistoryId(i), &ToolSource::Proxy, &target, req, Some(resp));
        }
        runner.drain().await;
        assert!(runner.issue_book().is_empty());
    }
}
