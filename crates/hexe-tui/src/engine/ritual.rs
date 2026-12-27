//! Ritual attacks (F4 engine wiring): start, confirm, pause, resume and
//! cancel by id, and the forwarding task that turns an attack's event
//! stream into [`EngineNotice::Ritual`]s.
//!
//! An attack id is a [`RequestId`] from [`EngineHandle::ritual_start`].
//! Its slot in [`Attacks`] moves `Starting` → `Pending` (out of scope,
//! waiting for the user) or `Running` → gone (ended). The scope policy is
//! the engine's [`SharedScope`](hexe_core::scope::SharedScope): in scope
//! runs at once, out of scope (an empty scope included) needs an explicit
//! confirmation, excluded is refused.
//!
//! **Delivery.** Results are user-requested and must not be lost, so they
//! are *delivered* (the forwarder waits for room in the UI channel, which
//! in turn makes the attack wait: core's bounded event channel). To keep
//! that cheap, one notice carries every event that is already queued (up
//! to [`MAX_BATCH`]) and only the newest progress counters. At most
//! [`MAX_IN_FLIGHT`] Ritual notices (all attacks together) sit in the UI
//! channel at once: each holds a [`Credit`] the UI gives back by dropping
//! the notice. That bounds what a stalled UI buffers (about
//! `MAX_IN_FLIGHT × MAX_BATCH` rows plus each attack's own event queue)
//! and leaves the shared channel's room to the proxy's notices. Controls
//! (pause, resume, cancel) are applied even while the forwarder waits for
//! the UI, so Cancel works on a stalled screen.
//!
//! **Oracle payloads (K6).** An attack with an Oracle payload
//! set gets the running poller's handle as its minter; without a
//! registered client (Oracle off, consent not given or still asked,
//! stopped) it is rejected with the reason ([`oracle_block`]) before
//! anything is sent. [`EngineHandle::oast_hits_for`] recounts an attack's
//! rows from the store (after a flood of hits the UI did not see one by
//! one).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex, PoisonError};

use hexe_core::oast::PayloadId;
use hexe_core::ritual::{
    Attack, AttackConfig, AttackEnd, AttackEvent, AttackHandle, AttackProgress, AttackStart,
    PayloadMinter, PayloadSet, PreparedAttack,
};
use hexe_core::tools::TargetPolicy;
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};

use super::notice::{truncate, OastHealth, RitualUpdate};
use super::{EngineHandle, EngineNotice, Inner, NoticeTx, RequestId, NO_OAST};

/// Why Oracle payloads cannot be minted now (`ritual.md` §6.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OracleBlock {
    /// Not configured, or the privacy notice was declined.
    Off,
    /// Starting, or waiting for the privacy consent.
    Starting,
    /// The poller stopped, for this reason.
    Stopped(String),
    /// The server is unreachable and no client registered yet (QA-110).
    NoClient,
}

impl OracleBlock {
    /// What blocks payloads in `health`; `None` when they can be minted
    /// (or may: an unreachable server with a registered client still
    /// mints, ids are local).
    pub fn of(health: &OastHealth) -> Option<Self> {
        match health {
            OastHealth::Off => Some(Self::Off),
            OastHealth::Starting => Some(Self::Starting),
            OastHealth::Stopped { reason, .. } => Some(Self::Stopped(reason.clone())),
            OastHealth::Unreachable { client: false, .. } => Some(Self::NoClient),
            OastHealth::Ok | OastHealth::Unreachable { client: true, .. } => None,
        }
    }

    /// The reason: the form's `✗` row, the set's problem under Requests,
    /// and the engine's refusal.
    pub fn reason(&self) -> String {
        match self {
            Self::Off => "Oracle is off · not configured or not agreed to".to_owned(),
            Self::Starting => "Oracle is starting · or waiting for your consent".to_owned(),
            Self::Stopped(reason) => truncate(&format!("Oracle stopped · {reason}")),
            Self::NoClient => "Oracle not registered · server unreachable".to_owned(),
        }
    }

    /// The muted next step under the reason; `{oast.show}` is the live
    /// binding of the Oracle tab.
    pub fn next_step(&self) -> &'static str {
        match self {
            Self::Off => "{oast.show} shows how to turn it on",
            Self::Starting => "{oast.show} · answer the privacy notice there",
            Self::Stopped(_) => "{oast.show} shows why",
            Self::NoClient => "Start works once the server answers",
        }
    }

    /// The Start-refusal toast, `what · next step` within 48 cells once
    /// `{oast.show}` is filled with a binding up to 11 cells
    /// (`Alt+Shift+C`).
    pub fn toast(&self) -> &'static str {
        match self {
            Self::Off => "Oracle is off · {oast.show} shows how",
            Self::Starting => "Oracle not ready · answer its notice",
            Self::Stopped(_) => "Oracle stopped · {oast.show} shows why",
            Self::NoClient => "Oracle not ready · server unreachable",
        }
    }
}

/// Why Oracle payloads cannot be minted in `health`; `None` when
/// they can (see [`OracleBlock::of`]).
pub fn oracle_block(health: &OastHealth) -> Option<String> {
    OracleBlock::of(health).map(|b| b.reason())
}

/// A caveat for Oracle payloads that does not block them.
pub fn oracle_warn(health: &OastHealth) -> Option<String> {
    matches!(health, OastHealth::Unreachable { client: true, .. })
        .then(|| "Server unreachable · hits arrive once it is back".to_owned())
}

/// The poller's handle as an attack's minter, or why there is none.
fn oracle_minter(inner: &Inner) -> Result<Arc<dyn PayloadMinter>, String> {
    match inner.oast.handle() {
        Some(h) if h.has_client() => Ok(Arc::new(h)),
        _ => Err(oracle_block(&inner.oast.health())
            .unwrap_or_else(|| "Oracle client not registered yet".to_owned())),
    }
}

/// What [`EngineHandle::ritual_work`] worked out for the Ritual view.
#[derive(Debug, Clone)]
pub enum RitualWorked {
    /// The rows a result table shows, in order, and the run's shapes.
    Table {
        /// Row numbers (arrival order) in the order shown.
        order: Vec<usize>,
        /// The kinds of answer.
        shapes: hexe_core::ritual::shapes::Shapes,
    },
    /// The lines of a response that differ from the baseline's (`None`:
    /// too large to compare).
    Lines(Option<Vec<usize>>),
}

/// Most attack events folded into one notice.
pub const MAX_BATCH: usize = 512;

/// Most attack notices (all attacks together) waiting in the UI channel.
pub const MAX_IN_FLIGHT: usize = 32;

/// A place among the [`MAX_IN_FLIGHT`] attack notices; given back when the
/// notice carrying it is dropped (the UI handled it). Clones carry none.
#[derive(Default)]
pub struct Credit(Option<OwnedSemaphorePermit>);

impl Clone for Credit {
    fn clone(&self) -> Self {
        Self(None)
    }
}

impl std::fmt::Debug for Credit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "Credit"
        } else {
            "NoCredit"
        })
    }
}

/// A control for a running attack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Control {
    Pause,
    Resume,
    Cancel,
}

/// Where an attack is.
enum Slot {
    /// Being prepared; `cancelled` once the user gave up on it.
    Starting { cancelled: bool },
    /// Out of scope, waiting for the user's answer.
    Pending(Box<PreparedAttack>),
    /// Running; its forwarder takes controls here.
    Running(mpsc::UnboundedSender<Control>),
}

/// Every attack the engine knows about, by id.
pub(super) struct Attacks {
    slots: StdMutex<HashMap<RequestId, Slot>>,
    credits: Arc<Semaphore>,
}

impl Default for Attacks {
    fn default() -> Self {
        Self {
            slots: StdMutex::default(),
            credits: Arc::new(Semaphore::new(MAX_IN_FLIGHT)),
        }
    }
}

impl Attacks {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<RequestId, Slot>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Attacks running or waiting (for tests and the quit dialog's
    /// cross-check).
    pub(super) fn len(&self) -> usize {
        self.lock().len()
    }

    /// Cancels every attack (engine shutdown): running ones stop sending,
    /// waiting ones are discarded, ones being prepared never start.
    pub(super) fn cancel_all(&self) {
        let mut slots = self.lock();
        slots.retain(|_, slot| match slot {
            Slot::Running(tx) => {
                let _ = tx.send(Control::Cancel);
                true
            }
            Slot::Starting { cancelled } => {
                *cancelled = true;
                true
            }
            Slot::Pending(_) => false,
        });
    }
}

/// What the preparing task does once `Attack::start` returned (decided
/// under one lock, so a cancel cannot slip in between).
enum Next {
    Cancelled,
    Reject(String),
    Ask(RitualUpdate),
    Run(AttackHandle, mpsc::UnboundedReceiver<Control>),
}

impl EngineHandle {
    /// Prepares `config` on a spawned task and starts it if the target is
    /// in scope. Progress arrives as [`EngineNotice::Ritual`] tagged with
    /// the returned id: `NeedsConfirmation` (answer with
    /// [`ritual_confirm`](Self::ritual_confirm) or
    /// [`ritual_discard`](Self::ritual_discard)), `Rejected`, or
    /// `Started` followed by batches and exactly one `Ended`.
    pub fn ritual_start(&self, config: AttackConfig) -> RequestId {
        let id = self.next_request();
        self.inner
            .attacks
            .lock()
            .insert(id, Slot::Starting { cancelled: false });
        let inner = self.inner.clone();
        let mut config = config;
        tokio::spawn(async move {
            let ui = inner.ui.clone();
            let Some(client) = inner.client.clone() else {
                inner.attacks.lock().remove(&id);
                reject(&ui, id, "No upstream client · see log").await;
                return;
            };
            let oracle = config
                .payload_sets
                .iter()
                .any(|s| matches!(s.set, PayloadSet::Oracle(_)));
            if oracle {
                match oracle_minter(&inner) {
                    Ok(m) => config.oracle = Some(m),
                    Err(why) => {
                        inner.attacks.lock().remove(&id);
                        reject(&ui, id, &why).await;
                        return;
                    }
                }
            }
            // TX-T9: saved-recipe rules are read from the library now, at
            // use, so a recipe renamed or deleted since the rule was
            // written refuses the start, naming it, before anything is sent.
            let dir = inner.options.recipes_dir.clone();
            match tokio::task::spawn_blocking(move || resolve_recipe_rules(config, dir)).await {
                Ok(Ok(resolved)) => config = resolved,
                Ok(Err(why)) => {
                    inner.attacks.lock().remove(&id);
                    reject(&ui, id, &why).await;
                    return;
                }
                Err(_) => {
                    inner.attacks.lock().remove(&id);
                    reject(&ui, id, "the recipe library could not be read").await;
                    return;
                }
            }
            let policy: Arc<dyn TargetPolicy> = Arc::new(inner.scope.clone());
            let started = Attack::start(config, client, inner.history.clone(), policy).await;
            let next = {
                let mut slots = inner.attacks.lock();
                let cancelled = matches!(
                    slots.get(&id),
                    Some(Slot::Starting { cancelled: true }) | None
                );
                if cancelled {
                    slots.remove(&id);
                    // Dropping a running handle cancels it.
                    drop(started);
                    Next::Cancelled
                } else {
                    match started {
                        Err(e) => {
                            slots.remove(&id);
                            Next::Reject(e.to_string())
                        }
                        Ok(AttackStart::NeedsConfirmation(prepared)) => {
                            let update = RitualUpdate::NeedsConfirmation {
                                target: prepared.target().clone(),
                                total: prepared.total(),
                            };
                            slots.insert(id, Slot::Pending(prepared));
                            Next::Ask(update)
                        }
                        Ok(AttackStart::Running(handle)) => {
                            let (tx, rx) = mpsc::unbounded_channel();
                            slots.insert(id, Slot::Running(tx));
                            Next::Run(handle, rx)
                        }
                    }
                }
            };
            match next {
                Next::Cancelled => {
                    let end = RitualUpdate::Ended {
                        end: AttackEnd::Cancelled,
                        progress: AttackProgress::default(),
                    };
                    ui.deliver(EngineNotice::ritual(id, end)).await;
                }
                Next::Reject(why) => reject(&ui, id, &why).await,
                Next::Ask(update) => {
                    ui.deliver(EngineNotice::ritual(id, update)).await;
                }
                Next::Run(handle, rx) => spawn_forward(inner, id, handle, rx),
            }
        });
        id
    }

    /// The stored interactions of Oracle payloads `ids` (an
    /// attack's rows); they arrive as [`EngineNotice::OastHits`]. At most
    /// [`hexe_core::oast::store::MAX_HIT_IDS`] ids per call.
    pub fn oast_hits_for(&self, ids: Vec<PayloadId>) -> RequestId {
        let request = self.next_request();
        let store = self.inner.oast.store();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let result = match store {
                Some(s) => s.hits_for(ids).await.map_err(|e| e.to_string()),
                None => Err(NO_OAST.to_owned()),
            };
            ui.deliver(EngineNotice::OastHits { request, result }).await;
        });
        request
    }

    /// Starts the out-of-scope attack `id` the user confirmed. Ignored
    /// unless it is waiting for confirmation.
    pub fn ritual_confirm(&self, id: RequestId) {
        let taken = {
            let mut slots = self.inner.attacks.lock();
            match slots.remove(&id) {
                Some(Slot::Pending(p)) => Some(p),
                Some(other) => {
                    slots.insert(id, other);
                    None
                }
                None => None,
            }
        };
        let Some(prepared) = taken else {
            return;
        };
        match prepared.confirm() {
            Ok(handle) => run(self.inner.clone(), id, handle),
            Err(e) => {
                let ui = self.inner.ui.clone();
                let text = e.to_string();
                tokio::spawn(async move { reject(&ui, id, &text).await });
            }
        }
    }

    /// Drops the out-of-scope attack `id` without sending anything.
    pub fn ritual_discard(&self, id: RequestId) {
        let mut slots = self.inner.attacks.lock();
        if matches!(slots.get(&id), Some(Slot::Pending(_))) {
            slots.remove(&id);
        }
    }

    /// Stops starting new requests in attack `id` (in-flight ones finish).
    pub fn ritual_pause(&self, id: RequestId) {
        self.control(id, Control::Pause);
    }

    /// Starts requests again in the paused attack `id`.
    pub fn ritual_resume(&self, id: RequestId) {
        self.control(id, Control::Resume);
    }

    /// Cancels attack `id` wherever it is: a running attack drops its
    /// in-flight requests, a waiting one is discarded, one still being
    /// prepared never starts.
    pub fn ritual_cancel(&self, id: RequestId) {
        let mut slots = self.inner.attacks.lock();
        match slots.get_mut(&id) {
            Some(Slot::Running(tx)) => {
                let _ = tx.send(Control::Cancel);
            }
            Some(Slot::Starting { cancelled }) => *cancelled = true,
            Some(Slot::Pending(_)) => {
                slots.remove(&id);
            }
            None => {}
        }
    }

    /// Attacks running, waiting for confirmation or being prepared.
    #[allow(dead_code)] // tests
    pub fn ritual_attacks(&self) -> usize {
        self.inner.attacks.len()
    }

    /// Checks on a blocking thread that `path` is a regular file a wordlist
    /// can be read from (never a device or FIFO); the answer arrives as
    /// [`EngineNotice::RitualFile`] with the returned id.
    pub fn ritual_check_file(&self, path: PathBuf) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || check_file(&path))
                .await
                .unwrap_or_else(|_| Err("the check failed".to_owned()));
            ui.deliver(EngineNotice::RitualFile { request, result })
                .await;
        });
        request
    }

    /// Runs `work` for the Ritual view on a blocking thread (the order of a
    /// large result table, a line diff); its answer arrives as
    /// [`EngineNotice::RitualWorked`] with the returned id. Nothing if the
    /// work panicked: the view keeps what it shows.
    pub fn ritual_work(&self, work: impl FnOnce() -> RitualWorked + Send + 'static) -> RequestId {
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            match tokio::task::spawn_blocking(work).await {
                Ok(done) => {
                    ui.deliver(EngineNotice::RitualWorked { request, done })
                        .await;
                }
                Err(e) => tracing::error!(error = %e, "Ritual: background work failed"),
            }
        });
        request
    }

    fn control(&self, id: RequestId, control: Control) {
        if let Some(Slot::Running(tx)) = self.inner.attacks.lock().get(&id) {
            let _ = tx.send(control);
        }
    }
}

/// Size of `path` if it is a regular file (symlinks followed).
fn check_file(path: &std::path::Path) -> Result<u64, String> {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => Ok(m.len()),
        Ok(m) if m.is_dir() => Err("is a directory".to_owned()),
        Ok(_) => Err("not a regular file".to_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err("no such file".to_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            Err("permission denied".to_owned())
        }
        Err(e) => Err(truncate(&e.to_string())),
    }
}

/// Reads every saved-recipe processing rule of `config` from the library
/// folder `dir` (TX-T9). Blocking I/O: called on the blocking pool. `Err`
/// names the payload set and the rule (`payload set 1: rule 2 (recipe
/// prefs-dark): no saved recipe …`).
pub(crate) fn resolve_recipe_rules(
    mut config: AttackConfig,
    dir: Option<PathBuf>,
) -> Result<AttackConfig, String> {
    use hexe_core::ritual::{resolve_recipes, ProcessingRule};
    use hexe_core::scanner::{DirRecipeResolver, NoRecipeResolver, RecipeResolver};
    let any = config.payload_sets.iter().any(|s| {
        s.processing
            .iter()
            .any(|r| matches!(r, ProcessingRule::Recipe(_)))
    });
    if !any {
        return Ok(config);
    }
    let resolver: Box<dyn RecipeResolver> = match dir {
        Some(dir) => Box::new(DirRecipeResolver::new(dir)),
        None => Box::new(NoRecipeResolver),
    };
    for (set, s) in config.payload_sets.iter_mut().enumerate() {
        resolve_recipes(&mut s.processing, resolver.as_ref())
            .map_err(|e| format!("payload set {}: {e}", hexe_core::ritual::ordinal(&set)))?;
    }
    Ok(config)
}

async fn reject(ui: &NoticeTx, id: RequestId, why: &str) {
    let update = RitualUpdate::Rejected(truncate(why));
    ui.deliver(EngineNotice::ritual(id, update)).await;
}

/// Registers the running attack and spawns its forwarder.
fn run(inner: Arc<Inner>, id: RequestId, handle: AttackHandle) {
    let (tx, rx) = mpsc::unbounded_channel();
    inner.attacks.lock().insert(id, Slot::Running(tx));
    spawn_forward(inner, id, handle, rx);
}

/// Spawns the forwarder of a registered running attack.
fn spawn_forward(
    inner: Arc<Inner>,
    id: RequestId,
    handle: AttackHandle,
    rx: mpsc::UnboundedReceiver<Control>,
) {
    tokio::spawn(async move {
        let credits = inner.attacks.credits.clone();
        forward(&inner.ui, &credits, id, handle, rx).await;
        inner.attacks.lock().remove(&id);
    });
}

fn apply(handle: &AttackHandle, control: Option<Control>) {
    match control {
        Some(Control::Pause) => handle.pause(),
        Some(Control::Resume) => handle.resume(),
        // The slot (and so the sender) is gone only after this task ends,
        // so `None` means the engine is going away: stop.
        Some(Control::Cancel) | None => handle.cancel(),
    }
}

/// Delivers `update` once a [`Credit`] is free, applying controls while it
/// waits (for a credit or for room in the UI channel). False if the UI is
/// gone.
async fn deliver(
    ui: &NoticeTx,
    credits: &Arc<Semaphore>,
    id: RequestId,
    update: RitualUpdate,
    handle: &AttackHandle,
    controls: &mut mpsc::UnboundedReceiver<Control>,
) -> bool {
    let send = async {
        // The semaphore is never closed; `None` would only skip the bound.
        let credit = Credit(credits.clone().acquire_owned().await.ok());
        ui.deliver(EngineNotice::Ritual {
            attack: id,
            update,
            credit,
        })
        .await
    };
    tokio::pin!(send);
    let mut open = true;
    loop {
        tokio::select! {
            ok = &mut send => return ok,
            c = controls.recv(), if open => {
                open = c.is_some();
                apply(handle, c);
            }
        }
    }
}

/// What a batch has collected so far.
#[derive(Default)]
struct Pending {
    results: Vec<hexe_core::ritual::AttackResult>,
    skipped: Vec<u64>,
    progress: Option<AttackProgress>,
}

impl Pending {
    fn is_empty(&self) -> bool {
        self.results.is_empty() && self.skipped.is_empty() && self.progress.is_none()
    }

    fn take(&mut self) -> RitualUpdate {
        let p = std::mem::take(self);
        RitualUpdate::Batch {
            results: p.results,
            skipped: p.skipped,
            progress: p.progress,
        }
    }
}

/// Turns `event` into an update to send now, or folds it into `batch`.
fn fold(event: AttackEvent, batch: &mut Pending) -> Option<RitualUpdate> {
    match event {
        AttackEvent::Result(r) => batch.results.push(*r),
        AttackEvent::Skipped { index } => batch.skipped.push(index),
        AttackEvent::Progress(p) => batch.progress = Some(p),
        AttackEvent::Started { total, .. } => return Some(RitualUpdate::Started { total }),
        AttackEvent::Paused {
            progress,
            in_flight,
            reason,
            may_have_arrived,
        } => {
            return Some(RitualUpdate::Paused {
                progress,
                in_flight,
                reason,
                may_have_arrived,
            })
        }
        AttackEvent::Resumed => return Some(RitualUpdate::Resumed),
        AttackEvent::Ended { end, progress } => return Some(RitualUpdate::Ended { end, progress }),
        // A newer core event the UI does not know yet.
        _ => {}
    }
    None
}

/// Reads the attack's events until it ends, batching them into notices.
async fn forward(
    ui: &NoticeTx,
    credits: &Arc<Semaphore>,
    id: RequestId,
    mut handle: AttackHandle,
    mut controls: mpsc::UnboundedReceiver<Control>,
) {
    let mut controls_open = true;
    let mut ended = false;
    while !ended {
        let first = tokio::select! {
            ev = handle.next_event() => ev,
            c = controls.recv(), if controls_open => {
                controls_open = c.is_some();
                apply(&handle, c);
                continue;
            }
        };
        let Some(first) = first else {
            break;
        };
        // Everything already queued goes into the same notice(s), in order.
        let mut out: Vec<RitualUpdate> = Vec::new();
        let mut batch = Pending::default();
        let mut next = Some(first);
        let mut n = 0usize;
        while let Some(event) = next.take() {
            n += 1;
            if let Some(update) = fold(event, &mut batch) {
                if !batch.is_empty() {
                    out.push(batch.take());
                }
                ended = matches!(update, RitualUpdate::Ended { .. });
                out.push(update);
                if ended {
                    break;
                }
            }
            if n < MAX_BATCH {
                next = handle.events_mut().try_recv().ok();
            }
        }
        if !batch.is_empty() {
            out.push(batch.take());
        }
        for update in out {
            if !deliver(ui, credits, id, update, &handle, &mut controls).await {
                handle.cancel();
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_file_refuses_directories_and_missing_files() {
        let dir = match tempfile::tempdir() {
            Ok(d) => d,
            Err(e) => panic!("{e}"),
        };
        assert_eq!(check_file(dir.path()), Err("is a directory".to_owned()));
        assert_eq!(
            check_file(&dir.path().join("nope")),
            Err("no such file".to_owned())
        );
        let f = dir.path().join("words.txt");
        if let Err(e) = std::fs::write(&f, b"a\nb\n") {
            panic!("{e}");
        }
        assert_eq!(check_file(&f), Ok(4));
        #[cfg(unix)]
        assert_eq!(
            check_file(std::path::Path::new("/dev/null")),
            Err("not a regular file".to_owned())
        );
    }

    #[test]
    fn fold_batches_results_and_flushes_on_state_changes() {
        let mut batch = Pending::default();
        assert!(fold(AttackEvent::Skipped { index: 3 }, &mut batch).is_none());
        assert!(fold(
            AttackEvent::Progress(AttackProgress {
                total: 9,
                done: 1,
                ..AttackProgress::default()
            }),
            &mut batch
        )
        .is_none());
        assert!(!batch.is_empty());
        assert_eq!(
            fold(AttackEvent::Resumed, &mut batch),
            Some(RitualUpdate::Resumed)
        );
        match batch.take() {
            RitualUpdate::Batch {
                skipped, progress, ..
            } => {
                assert_eq!(skipped, [3]);
                assert_eq!(progress.map(|p| p.done), Some(1));
            }
            other => panic!("{other:?}"),
        }
        assert!(batch.is_empty());
    }

    // ---- engine wiring (real engine, loopback origin) -----------------

    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use hexe_core::http::{HttpMessage, Span};
    use hexe_core::insertion::{InsertionPoint, InsertionPoints};
    use hexe_core::net::{Scheme, Target};
    use hexe_core::ritual::{AttackType, PayloadSet, PayloadSetConfig};
    use hexe_core::scope::{Scope, ScopeRule};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::testkit::engine::{RealEngine, WAIT};

    /// A loopback origin answering `200` after `delay`; counts requests.
    async fn counting_origin(delay: Duration) -> (u16, Arc<AtomicUsize>) {
        let listener = match TcpListener::bind("127.0.0.1:0").await {
            Ok(l) => l,
            Err(e) => panic!("bind: {e}"),
        };
        let port = match listener.local_addr() {
            Ok(a) => a.port(),
            Err(e) => panic!("{e}"),
        };
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let h = h.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 1024];
                    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match s.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
                        }
                    }
                    h.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(delay).await;
                    let _ = s
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        )
                        .await;
                });
            }
        });
        (port, hits)
    }

    /// A Single attack on `127.0.0.1:port` with `n` payloads; the
    /// template's Host header names another host.
    fn config(port: u16, n: usize) -> AttackConfig {
        let msg =
            HttpMessage::request(b"GET /x?q=abc HTTP/1.1\r\nHost: in-scope.test\r\n\r\n".to_vec());
        let point = match InsertionPoint::from_selection(&msg, Span::new(9, 12)) {
            Ok(p) => p,
            Err(e) => panic!("{e}"),
        };
        let points = match InsertionPoints::new(&msg, vec![point]) {
            Ok(p) => p,
            Err(e) => panic!("{e}"),
        };
        let items = (0..n).map(|i| format!("p{i}").into_bytes()).collect();
        AttackConfig::new(
            Target::new(Scheme::Http, "127.0.0.1", port),
            msg,
            points,
            AttackType::Single,
            vec![PayloadSetConfig {
                set: PayloadSet::SimpleList(items),
                processing: Vec::new(),
            }],
        )
    }

    fn set_scope(rig: &RealEngine, scope: Scope) {
        rig.engine.handle().scope().set(scope);
    }

    fn rule(host: &str) -> ScopeRule {
        match ScopeRule::host(host) {
            Ok(r) => r,
            Err(e) => panic!("{e}"),
        }
    }

    /// Reads attack `id`'s updates until it ends: results seen, the end.
    async fn until_end(rig: &mut RealEngine, id: RequestId) -> (usize, AttackEnd) {
        let mut results = 0;
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let n = match tokio::time::timeout_at(deadline, rig.rx.recv()).await {
                Ok(Some(n)) => n,
                Ok(None) => panic!("channel closed"),
                Err(_) => panic!("attack {id} did not end"),
            };
            if let EngineNotice::Ritual { attack, update, .. } = n {
                assert_eq!(attack, id);
                match update {
                    RitualUpdate::Batch { results: r, .. } => results += r.len(),
                    RitualUpdate::Ended { end, .. } => return (results, end),
                    RitualUpdate::Rejected(why) => panic!("rejected: {why}"),
                    _ => {}
                }
            }
        }
    }

    /// The next update of attack `id` that is not a batch.
    async fn next_state(rig: &mut RealEngine, id: RequestId) -> RitualUpdate {
        let n = rig
            .wait_for("an attack state", |n| {
                matches!(n, EngineNotice::Ritual { attack, update, .. }
                    if *attack == id && !matches!(update, RitualUpdate::Batch { .. }))
            })
            .await;
        match n {
            EngineNotice::Ritual { update, .. } => update,
            other => panic!("{other:?}"),
        }
    }

    /// Waits until the engine knows no attack (ended slots are removed by
    /// the forwarder after it delivered `Ended`).
    async fn wait_no_attacks(handle: &EngineHandle) {
        let deadline = tokio::time::Instant::now() + WAIT;
        while handle.ritual_attacks() != 0 {
            assert!(tokio::time::Instant::now() < deadline, "slot never removed");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Waits until `hits` has not moved for 300 ms.
    async fn settle(hits: &AtomicUsize) -> usize {
        let mut last = hits.load(Ordering::SeqCst);
        loop {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let now = hits.load(Ordering::SeqCst);
            if now == last {
                return now;
            }
            last = now;
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn in_scope_attack_runs_and_delivers_every_result() {
        let (port, hits) = counting_origin(Duration::ZERO).await;
        let mut rig = RealEngine::start().await;
        set_scope(&rig, Scope::new().include(rule("127.0.0.1")));
        let id = rig.engine.handle().ritual_start(config(port, 40));
        assert_eq!(
            next_state(&mut rig, id).await,
            RitualUpdate::Started { total: 40 }
        );
        assert_eq!(until_end(&mut rig, id).await, (40, AttackEnd::Finished));
        assert_eq!(hits.load(Ordering::SeqCst), 40);
        // The forwarder removes the slot right after delivering Ended.
        let deadline = tokio::time::Instant::now() + WAIT;
        while rig.engine.handle().ritual_attacks() != 0 {
            assert!(tokio::time::Instant::now() < deadline, "slot never removed");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        rig.shutdown(Duration::from_secs(3)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn out_of_scope_sends_nothing_until_confirmed() {
        let (port, hits) = counting_origin(Duration::ZERO).await;
        let mut rig = RealEngine::start().await;
        // The template's Host header is in scope, the target is not: the
        // target decides.
        set_scope(&rig, Scope::new().include(rule("in-scope.test")));
        let handle = rig.engine.handle();
        let id = handle.ritual_start(config(port, 3));
        match next_state(&mut rig, id).await {
            RitualUpdate::NeedsConfirmation { target, total } => {
                assert_eq!(target, Target::new(Scheme::Http, "127.0.0.1", port));
                assert_eq!(total, 3);
            }
            other => panic!("{other:?}"),
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing sent before Y");
        handle.ritual_confirm(id);
        assert_eq!(until_end(&mut rig, id).await, (3, AttackEnd::Finished));
        assert_eq!(hits.load(Ordering::SeqCst), 3);
        // The forwarder removes the slot just *after* delivering Ended, so
        // the finished attack can still be counted for a moment. Wait for
        // it, or the count below races it (seen once as 1 instead of 0).
        wait_no_attacks(&handle).await;

        // Discarding sends nothing and forgets the attack.
        let id = handle.ritual_start(config(port, 3));
        assert!(matches!(
            next_state(&mut rig, id).await,
            RitualUpdate::NeedsConfirmation { .. }
        ));
        handle.ritual_discard(id);
        assert_eq!(handle.ritual_attacks(), 0);
        handle.ritual_confirm(id);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(
            hits.load(Ordering::SeqCst),
            3,
            "a discarded attack never runs"
        );
        rig.shutdown(Duration::from_secs(3)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_excluded_target_is_refused() {
        let (port, hits) = counting_origin(Duration::ZERO).await;
        let mut rig = RealEngine::start().await;
        let scope = Scope::new()
            .include(rule("in-scope.test"))
            .exclude(rule("127.0.0.1"));
        set_scope(&rig, scope);
        let id = rig.engine.handle().ritual_start(config(port, 3));
        assert!(matches!(
            next_state(&mut rig, id).await,
            RitualUpdate::Rejected(_)
        ));
        rig.engine.handle().ritual_confirm(id);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        assert_eq!(rig.engine.handle().ritual_attacks(), 0);
        rig.shutdown(Duration::from_secs(3)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stalled_ui_bounds_queued_notices_and_cancel_still_works() {
        let (port, hits) = counting_origin(Duration::ZERO).await;
        let mut rig = RealEngine::start().await;
        set_scope(&rig, Scope::new().include(rule("127.0.0.1")));
        let mut cfg = config(port, 3000);
        // About one event per notice: the credits, not batching, stop it.
        cfg.options.event_capacity = 1;
        let id = rig.engine.handle().ritual_start(cfg);
        // The UI reads nothing: the attack stalls instead of queueing.
        let sent = settle(&hits).await;
        assert!(sent < 3000, "a stalled UI stalls the attack ({sent} sent)");
        // Count the attack notices among what is queued (history notices
        // of the sent requests share the channel).
        let mut queued = 0;
        for _ in 0..rig.rx.len() {
            if let Ok(EngineNotice::Ritual { .. }) = rig.rx.try_recv() {
                queued += 1;
            }
        }
        assert!(queued <= MAX_IN_FLIGHT, "{queued} attack notices queued");
        assert!(queued > 0);
        // Cancel gets through while the forwarder waits for the UI.
        rig.engine.handle().ritual_cancel(id);
        let (_, end) = until_end(&mut rig, id).await;
        assert_eq!(end, AttackEnd::Cancelled);
        let after = settle(&hits).await;
        assert!(after < 3000, "{after}");
        rig.shutdown(Duration::from_secs(3)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn shutdown_cancels_running_attacks() {
        let (port, hits) = counting_origin(Duration::from_millis(5)).await;
        let mut rig = RealEngine::start().await;
        set_scope(&rig, Scope::new().include(rule("127.0.0.1")));
        let mut cfg = config(port, 2000);
        cfg.options.concurrency = 1;
        let id = rig.engine.handle().ritual_start(cfg);
        assert!(matches!(
            next_state(&mut rig, id).await,
            RitualUpdate::Started { .. }
        ));
        let RealEngine {
            engine,
            mut rx,
            dir,
            ..
        } = rig;
        let handle = engine.handle();
        engine.shutdown(Duration::from_secs(3)).await;
        // The UI still reads: the attack must end cancelled, not finish.
        let deadline = tokio::time::Instant::now() + crate::testkit::engine::WAIT;
        let end = loop {
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Some(EngineNotice::Ritual {
                    update: RitualUpdate::Ended { end, .. },
                    ..
                })) => break end,
                Ok(Some(_)) => {}
                Ok(None) => panic!("channel closed"),
                Err(_) => panic!("the attack kept running after shutdown"),
            }
        };
        assert_eq!(end, AttackEnd::Cancelled);
        assert!(hits.load(Ordering::SeqCst) < 2000);
        let deadline = tokio::time::Instant::now() + WAIT;
        while handle.ritual_attacks() != 0 {
            assert!(tokio::time::Instant::now() < deadline, "slot never removed");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        drop(dir);
    }
}
