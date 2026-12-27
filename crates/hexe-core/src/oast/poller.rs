//! [`OastPoller`]: the background task that owns one Oracle client
//! (K4).
//!
//! # Loop
//!
//! The task polls at once on start (picking up hits that arrived while hexe
//! was closed), then every [`PollerConfig::interval`]. While polls fail
//! (server unreachable, or a permanent error such as rejected credentials)
//! the delay doubles per failure up to [`PollerConfig::max_backoff`]; one
//! success resets it. [`PollerHandle::poll_now`] polls immediately.
//!
//! Each poll's batch is stored ([`OastStore::insert_interactions`] dedups by
//! interaction id) **before** it is reported: every new interaction becomes
//! one [`EngineEvent::OastInteraction`], so the UI never shows a hit that is
//! not on disk. If the store fails, the batch stays in memory (bounded) and
//! is retried on the next tick: interactions are drained from the server
//! when polled, so dropping them would lose them for good. Health changes
//! are reported as [`EngineEvent::OastStatus`], on change only (an outage
//! keeps its start time, so it repeats only when its error text changes).
//! Every poll ends with an [`EngineEvent::OastPolled`] heartbeat
//! ([`PollReport`]: the last successful poll, the next attempt, how many
//! hits it brought and whether the user asked for it), so a UI can show
//! absolute times without a timer of its own and answer "Poll now".
//!
//! # Client lifecycle
//!
//! [`OastPoller::start`] restores the project's saved client, or creates and
//! saves a new one (retrying with backoff while the server is unreachable).
//! A saved client that does not restore (another backend or server, a
//! damaged file) is an error: the caller decides, and
//! [`OastPoller::start_fresh`] first moves the old state aside. Shutdown
//! never deregisters, so hits keep collecting server-side while hexe is
//! closed; [`PollerHandle::reset_client`] (the user's explicit "new client")
//! drains and deregisters the old client.
//!
//! Payload records ([`PollerHandle::generate_payload`],
//! [`PollerHandle::record_payloads`]) are written in the background, and
//! [`OastPoller::shutdown`] waits for the writes still under way, so a
//! payload made just before quitting keeps its note (QA-3008).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, SystemTime};

use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use super::responses::{LinkResponse, Stale};
use super::store::{OastStore, OastStoreError, PayloadRecord};
use super::{
    BackendStatus, ClientState, Interaction, OastBackend, OastClient, OastError, Payload,
    PayloadId, PayloadOptions, ServerLocation,
};
use crate::EngineEvent;

/// Default poll interval.
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(5);
/// Shortest interval user configuration may set.
pub const MIN_POLL_INTERVAL: Duration = Duration::from_secs(1);
/// Default cap of the failure backoff.
pub const DEFAULT_MAX_BACKOFF: Duration = Duration::from_secs(60);
/// Floor the task enforces whatever it is given (no busy loop).
const FLOOR: Duration = Duration::from_millis(10);
/// Most interactions held in memory while the store fails.
pub const MAX_UNSAVED: usize = 50_000;

/// Poller timing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PollerConfig {
    /// Delay between successful polls.
    pub interval: Duration,
    /// Longest delay while polls fail.
    pub max_backoff: Duration,
}

impl Default for PollerConfig {
    fn default() -> Self {
        Self {
            interval: DEFAULT_POLL_INTERVAL,
            max_backoff: DEFAULT_MAX_BACKOFF,
        }
    }
}

impl PollerConfig {
    /// User-facing constructor: `secs` clamped to at least
    /// [`MIN_POLL_INTERVAL`], default backoff cap.
    pub fn from_secs(secs: u64) -> Self {
        Self {
            interval: Duration::from_secs(secs).max(MIN_POLL_INTERVAL),
            ..Self::default()
        }
    }

    /// The delay after `failures` consecutive failed polls: the interval,
    /// doubled per failure, capped at `max_backoff` (never below the
    /// interval).
    pub fn delay(&self, failures: u32) -> Duration {
        let interval = self.interval.max(FLOOR);
        let cap = self.max_backoff.max(interval);
        let factor = 1u32.checked_shl(failures.min(31)).unwrap_or(u32::MAX);
        interval.checked_mul(factor).unwrap_or(cap).min(cap)
    }
}

/// Counters of a poller.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PollerStats {
    /// Poll attempts (including failed client creation).
    pub polls: u64,
    /// Failed attempts.
    pub failures: u64,
    /// The current streak of failures (0 after a success).
    pub consecutive_failures: u32,
    /// The delay before the next scheduled poll.
    pub next_delay: Duration,
    /// New interactions stored.
    pub stored: u64,
    /// Interactions waiting for the store.
    pub unsaved: usize,
    /// Interactions dropped because [`MAX_UNSAVED`] was exceeded.
    pub dropped: u64,
}

/// The outcome of one poll ([`EngineEvent::OastPolled`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollReport {
    /// When the poll finished.
    pub at: SystemTime,
    /// Whether it succeeded.
    pub ok: bool,
    /// The last successful poll of this run, if any (this one when `ok`).
    pub last_ok: Option<SystemTime>,
    /// When the next poll is scheduled.
    pub next: SystemTime,
    /// New interactions it stored (and reported before this report).
    pub new: usize,
    /// Whether it ran because of [`PollerHandle::poll_now`].
    pub requested: bool,
    /// Why it failed (server-controlled text included; never toast it).
    pub error: Option<String>,
}

/// Why a poller did not start.
#[derive(Debug, thiserror::Error)]
pub enum PollerStartError {
    /// The saved client does not restore with this backend
    /// ([`OastError::StateMismatch`] and the like). Its file is untouched.
    #[error("saved oracle client cannot be restored: {0}")]
    Restore(OastError),
    /// The store failed (an unreadable client file is
    /// [`OastStoreError::Corrupt`]; it is untouched too).
    #[error(transparent)]
    Store(#[from] OastStoreError),
}

enum Cmd {
    PollNow,
    /// The links' responses changed (K10): the next contact is now.
    Responses,
    Reset(oneshot::Sender<Result<Option<ServerLocation>, OastError>>),
    Shutdown,
}

/// State shared between the task and its handles.
struct Shared {
    client: RwLock<Option<Arc<dyn OastClient>>>,
    status: Mutex<Option<BackendStatus>>,
    stats: Mutex<PollerStats>,
    store: OastStore,
    /// Payload record writes not known to be finished; shutdown awaits them.
    writes: Mutex<Vec<JoinHandle<()>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn client(&self) -> Option<Arc<dyn OastClient>> {
        self.client
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set_client(&self, client: Option<Arc<dyn OastClient>>) -> Option<Arc<dyn OastClient>> {
        let mut slot = self.client.write().unwrap_or_else(PoisonError::into_inner);
        std::mem::replace(&mut *slot, client)
    }

    /// Writes `records` to the store in the background, tracked so that
    /// shutdown waits for it. Never blocks; a failure is logged.
    fn record_in_background(&self, records: Vec<PayloadRecord>) {
        let store = self.store.clone();
        self.write_in_background(async move {
            if let Err(e) = store.record_payloads(records).await {
                tracing::warn!(target: "hexe::oast", error = %e, "payloads not recorded");
            }
        });
    }

    fn write_in_background(&self, write: impl std::future::Future<Output = ()> + Send + 'static) {
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            tracing::warn!(target: "hexe::oast", "no runtime; nothing recorded");
            return;
        };
        let write = rt.spawn(write);
        let mut writes = lock(&self.writes);
        writes.retain(|w| !w.is_finished());
        writes.push(write);
    }

    /// Takes the writes still tracked (for shutdown to await).
    fn take_writes(&self) -> Vec<JoinHandle<()>> {
        std::mem::take(&mut *lock(&self.writes))
    }
}

/// Cloneable access to a running poller.
#[derive(Clone)]
pub struct PollerHandle {
    cmds: mpsc::UnboundedSender<Cmd>,
    shared: Arc<Shared>,
}

impl std::fmt::Debug for PollerHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PollerHandle")
            .field("server", &self.server())
            .field("status", &self.status())
            .finish_non_exhaustive()
    }
}

impl PollerHandle {
    /// A fresh payload from the current client (synchronous: ids are local),
    /// recorded in the store in the background with `note`. Fails while no
    /// client is registered yet (server unreachable at first start).
    pub fn generate_payload(
        &self,
        custom_data: Option<&str>,
        opts: PayloadOptions,
        note: Option<String>,
    ) -> Result<Payload, OastError> {
        let client = self.shared.client().ok_or_else(|| {
            OastError::Unreachable("the oracle client is not registered yet".into())
        })?;
        let payload = client.generate_payload(custom_data, opts)?;
        self.shared.store.known_clients().learn(payload.id());
        let record = PayloadRecord {
            payload: payload.clone(),
            created: SystemTime::now(),
            note,
        };
        self.shared.record_in_background(vec![record]);
        Ok(payload)
    }

    /// A fresh payload from the current client, *not* recorded: callers
    /// that mint many (Ritual, K6) record them in batches with
    /// [`record_payloads`](Self::record_payloads).
    pub fn mint_payload(
        &self,
        custom_data: Option<&str>,
        opts: PayloadOptions,
    ) -> Result<Payload, OastError> {
        let client = self.shared.client().ok_or_else(|| {
            OastError::Unreachable("the oracle client is not registered yet".into())
        })?;
        let payload = client.generate_payload(custom_data, opts)?;
        self.shared.store.known_clients().learn(payload.id());
        Ok(payload)
    }

    /// Records `records` in the store in the background, in one
    /// transaction. Never blocks; a failure is logged.
    pub fn record_payloads(&self, records: Vec<PayloadRecord>) {
        if records.is_empty() {
            return;
        }
        self.shared.record_in_background(records);
    }

    /// Has link `id` answer `response` (`None`: the default one): written to
    /// the project in the background and sent at once. `seen` is the state
    /// the user looked at ([`ResponseBook::set`](super::responses::ResponseBook::set)).
    pub fn set_response(
        &self,
        id: &PayloadId,
        response: Option<LinkResponse>,
        seen: u64,
    ) -> Result<u64, Stale> {
        let rev = self.shared.store.responses().set(id, response, seen)?;
        self.write_responses();
        Ok(rev)
    }

    /// Ends link `id`'s conflict with the server's response.
    pub fn take_servers_response(&self, id: &PayloadId) {
        self.shared.store.responses().take_servers(id);
        self.write_responses();
    }

    /// Compares the links' responses with the server's now.
    pub fn check_responses(&self) {
        self.shared.store.responses().look_again();
        let _ = self.cmds.send(Cmd::Responses);
    }

    fn write_responses(&self) {
        let (store, cmds) = (self.shared.store.clone(), self.cmds.clone());
        self.shared.write_in_background(async move {
            store.write_responses().await;
            let _ = cmds.send(Cmd::Responses);
        });
    }

    /// Polls now instead of waiting for the next tick.
    pub fn poll_now(&self) {
        let _ = self.cmds.send(Cmd::PollNow);
    }

    /// Replaces the client: registers a new one, drains and deregisters
    /// the old one (its state file is set aside if deregistering fails, so
    /// hits it may still collect stay readable), saves the new state, and
    /// polls. On error the old client stays. Returns the new server.
    pub async fn reset_client(&self) -> Result<Option<ServerLocation>, OastError> {
        let (tx, rx) = oneshot::channel();
        self.cmds
            .send(Cmd::Reset(tx))
            .map_err(|_| OastError::Unreachable("the oracle poller stopped".into()))?;
        rx.await
            .map_err(|_| OastError::Unreachable("the oracle poller stopped".into()))?
    }

    /// The last known health; `None` before the first poll.
    pub fn status(&self) -> Option<BackendStatus> {
        lock(&self.shared.status).clone()
    }

    /// The server of the current client (`None` before one is registered).
    pub fn server(&self) -> Option<ServerLocation> {
        self.shared.client().and_then(|c| c.server())
    }

    /// Whether a client is registered.
    pub fn has_client(&self) -> bool {
        self.shared.client().is_some()
    }

    /// The store the poller writes to.
    pub fn store(&self) -> &OastStore {
        &self.shared.store
    }

    /// The counters now.
    pub fn stats(&self) -> PollerStats {
        *lock(&self.shared.stats)
    }
}

/// A running poller; shut it down with [`OastPoller::shutdown`].
#[derive(Debug)]
pub struct OastPoller {
    handle: PollerHandle,
    task: JoinHandle<()>,
}

impl OastPoller {
    /// Restores the project's saved client (or, if there is none, starts
    /// registering a new one in the background) and starts polling.
    pub async fn start(
        backend: Arc<dyn OastBackend>,
        store: OastStore,
        config: PollerConfig,
        events: mpsc::UnboundedSender<EngineEvent>,
    ) -> Result<Self, PollerStartError> {
        let saved = store.load_client().await?;
        Self::start_with(backend, store, config, events, saved).await
    }

    /// [`Self::start`] with the saved client the caller has loaded and
    /// checked. The client file is not read again: what was checked is what
    /// runs, whatever the file holds by now.
    pub async fn start_with(
        backend: Arc<dyn OastBackend>,
        store: OastStore,
        config: PollerConfig,
        events: mpsc::UnboundedSender<EngineEvent>,
        saved: Option<ClientState>,
    ) -> Result<Self, PollerStartError> {
        let client = match saved {
            Some(state) => Some(Arc::<dyn OastClient>::from(
                backend
                    .restore_client(state)
                    .await
                    .map_err(PollerStartError::Restore)?,
            )),
            None => None,
        };
        Ok(Self::spawn(backend, store, config, events, client))
    }

    /// Moves any saved client state aside (see
    /// [`OastStore::backup_client`]) and starts with a new client.
    pub async fn start_fresh(
        backend: Arc<dyn OastBackend>,
        store: OastStore,
        config: PollerConfig,
        events: mpsc::UnboundedSender<EngineEvent>,
    ) -> Result<Self, PollerStartError> {
        store.backup_client().await?;
        Ok(Self::spawn(backend, store, config, events, None))
    }

    fn spawn(
        backend: Arc<dyn OastBackend>,
        store: OastStore,
        config: PollerConfig,
        events: mpsc::UnboundedSender<EngineEvent>,
        client: Option<Arc<dyn OastClient>>,
    ) -> Self {
        let shared = Arc::new(Shared {
            client: RwLock::new(client),
            status: Mutex::new(None),
            stats: Mutex::new(PollerStats::default()),
            store,
            writes: Mutex::new(Vec::new()),
        });
        let (cmds, rx) = mpsc::unbounded_channel();
        let task = Task {
            backend,
            shared: Arc::clone(&shared),
            config,
            events,
            unsaved: Vec::new(),
            store_failing: false,
            since: None,
            last_ok: None,
        };
        let task = tokio::spawn(task.run(rx));
        Self {
            handle: PollerHandle { cmds, shared },
            task,
        }
    }

    /// A handle for the UI and tools.
    pub fn handle(&self) -> PollerHandle {
        self.handle.clone()
    }

    /// Stops the task, letting a poll in progress finish (and store its
    /// batch) and the payload records under way land, within `bound`; the
    /// task is aborted after that. Never deregisters. True if all of it
    /// ended in time.
    pub async fn shutdown(self, bound: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + bound;
        let _ = self.handle.cmds.send(Cmd::Shutdown);
        let mut task = self.task;
        let stopped = match tokio::time::timeout_at(deadline, &mut task).await {
            Ok(_) => true,
            Err(_) => {
                task.abort();
                tracing::warn!(target: "hexe::oast", "oracle poller cut off at shutdown");
                false
            }
        };
        // A record write is one short transaction: it is awaited, not
        // aborted (an abort would not stop the blocking write anyway).
        let mut written = true;
        for write in self.handle.shared.take_writes() {
            if tokio::time::timeout_at(deadline, write).await.is_err() {
                written = false;
            }
        }
        if !written {
            tracing::warn!(target: "hexe::oast", "payload records still being written at shutdown");
        }
        stopped && written
    }
}

struct Task {
    backend: Arc<dyn OastBackend>,
    shared: Arc<Shared>,
    config: PollerConfig,
    events: mpsc::UnboundedSender<EngineEvent>,
    /// Polled but not stored yet, with their receive times.
    unsaved: Vec<(Interaction, SystemTime)>,
    /// Whether the last store attempt failed (warn once per streak).
    store_failing: bool,
    /// Start of the current failure streak of our own making.
    since: Option<SystemTime>,
    /// The last successful poll of this run.
    last_ok: Option<SystemTime>,
}

impl Task {
    async fn run(mut self, mut cmds: mpsc::UnboundedReceiver<Cmd>) {
        let mut failures: u32 = 0;
        let mut queued: Option<Cmd> = None;
        let mut requested = false;
        loop {
            let (ok, new, error) = self.tick().await;
            if let Some(client) = self.shared.client() {
                let store = &self.shared.store;
                store.responses().sync(client.as_ref(), ok).await;
                store.write_responses().await;
            }
            failures = if ok { 0 } else { failures.saturating_add(1) };
            let delay = self.config.delay(failures);
            {
                let mut stats = lock(&self.shared.stats);
                stats.polls += 1;
                if !ok {
                    stats.failures += 1;
                }
                stats.consecutive_failures = failures;
                stats.next_delay = delay;
                stats.unsaved = self.unsaved.len();
            }
            let at = SystemTime::now();
            if ok {
                self.last_ok = Some(at);
            }
            let _ = self.events.send(EngineEvent::OastPolled(PollReport {
                at,
                ok,
                last_ok: self.last_ok,
                next: at.checked_add(delay).unwrap_or(at),
                new,
                requested: std::mem::take(&mut requested),
                error,
            }));
            let cmd = match queued.take() {
                Some(cmd) => Some(cmd),
                None => tokio::select! {
                    () = tokio::time::sleep(delay) => continue,
                    cmd = cmds.recv() => cmd,
                },
            };
            match cmd {
                Some(Cmd::PollNow) => {
                    requested = true;
                    // Coalesce a burst of poll-now requests into one poll.
                    while let Ok(next) = cmds.try_recv() {
                        if !matches!(next, Cmd::PollNow) {
                            queued = Some(next);
                            break;
                        }
                    }
                }
                Some(Cmd::Responses) => {}
                Some(Cmd::Reset(reply)) => {
                    let result = self.reset().await;
                    let _ = reply.send(result);
                }
                Some(Cmd::Shutdown) | None => break,
            }
            if matches!(queued, Some(Cmd::Shutdown)) {
                break;
            }
        }
        // A batch the store refused is lost now; say so.
        if !self.unsaved.is_empty() {
            tracing::warn!(target: "hexe::oast", count = self.unsaved.len(), "oracle interactions not stored at shutdown");
        }
    }

    /// One poll (creating the client first if needed): whether it
    /// succeeded, how many new interactions it reported, and the error.
    async fn tick(&mut self) -> (bool, usize, Option<String>) {
        let client = match self.shared.client() {
            Some(c) => c,
            None => match self.create().await {
                Ok(c) => c,
                Err(e) => {
                    let error = e.to_string();
                    self.fail(e);
                    let new = self.persist(Vec::new()).await;
                    return (false, new, Some(error));
                }
            },
        };
        let (batch, status) = match client.poll().await {
            Ok(batch) => (batch, client.status()),
            Err(OastError::Disabled) => (Vec::new(), BackendStatus::Disabled),
            Err(e) => (Vec::new(), self.unreachable(e.to_string())),
        };
        let new = self.persist(batch).await;
        let ok = status == BackendStatus::Ok;
        if ok {
            self.since = None;
        }
        let error = match &status {
            BackendStatus::Ok => None,
            BackendStatus::Unreachable { error, .. } => Some(error.clone()),
            BackendStatus::Disabled => Some(OastError::Disabled.to_string()),
        };
        self.set_status(status);
        (ok, new, error)
    }

    /// Registers a new client and saves its state.
    async fn create(&mut self) -> Result<Arc<dyn OastClient>, OastError> {
        let client: Arc<dyn OastClient> = Arc::from(self.backend.create_client().await?);
        if let Err(e) = self.shared.store.save_client(&client.state()).await {
            tracing::error!(target: "hexe::oast", error = %e, "oracle client not saved");
            self.notice("Oracle client not saved · see log");
        }
        self.shared.set_client(Some(Arc::clone(&client)));
        // A registered client changes what an outage means to the UI
        // (payloads mint again): the next status is reported even when it
        // equals the last one.
        *lock(&self.shared.status) = None;
        Ok(client)
    }

    async fn reset(&mut self) -> Result<Option<ServerLocation>, OastError> {
        let new: Arc<dyn OastClient> = Arc::from(self.backend.create_client().await?);
        let mut set_aside = false;
        if let Some(old) = self.shared.client() {
            // Last drain, so nothing already on the server is lost.
            if let Ok(batch) = old.poll().await {
                self.persist(batch).await;
            }
            if let Err(e) = old.deregister().await {
                tracing::warn!(target: "hexe::oast", error = %e, "old oracle client not deregistered");
                set_aside = true;
            }
        }
        if set_aside {
            if let Err(e) = self.shared.store.backup_client().await {
                tracing::warn!(target: "hexe::oast", error = %e, "old oracle client not set aside");
            }
        }
        if let Err(e) = self.shared.store.save_client(&new.state()).await {
            tracing::error!(target: "hexe::oast", error = %e, "oracle client not saved");
            self.notice("Oracle client not saved · see log");
        }
        let server = new.server();
        self.shared.set_client(Some(new));
        // The next tick (right after this) reports the new client's health.
        Ok(server)
    }

    /// Stores what is pending plus `batch`, then reports the new ones;
    /// returns how many were new.
    async fn persist(&mut self, batch: Vec<Interaction>) -> usize {
        let now = SystemTime::now();
        self.unsaved.extend(batch.into_iter().map(|i| (i, now)));
        if self.unsaved.is_empty() {
            return 0;
        }
        // Shared, not cloned: up to MAX_UNSAVED interactions (with bodies)
        // are retried on every tick while the store fails.
        let pending = Arc::new(std::mem::take(&mut self.unsaved));
        match self.shared.store.insert_shared(Arc::clone(&pending)).await {
            Ok(added) => {
                self.store_failing = false;
                let new = added.len();
                lock(&self.shared.stats).stored += new as u64;
                for stored in added {
                    let _ = self
                        .events
                        .send(EngineEvent::OastInteraction(Box::new(stored.summary())));
                }
                new
            }
            Err(e) => {
                // The worker dropped its reference before returning.
                let mut pending = Arc::try_unwrap(pending).unwrap_or_else(|a| (*a).clone());
                let over = pending.len().saturating_sub(MAX_UNSAVED);
                if over > 0 {
                    pending.drain(..over);
                    lock(&self.shared.stats).dropped += over as u64;
                }
                self.unsaved = pending;
                if !self.store_failing {
                    self.store_failing = true;
                    tracing::error!(target: "hexe::oast", error = %e, "oracle interactions not stored; retrying");
                    self.notice("Oracle hits not saved · retrying, see log");
                }
                0
            }
        }
    }

    fn unreachable(&mut self, error: String) -> BackendStatus {
        let since = *self.since.get_or_insert_with(SystemTime::now);
        BackendStatus::Unreachable { since, error }
    }

    fn fail(&mut self, e: OastError) {
        let status = match e {
            OastError::Disabled => BackendStatus::Disabled,
            other => self.unreachable(other.to_string()),
        };
        self.set_status(status);
    }

    /// Records `status`; reports it when it changed. An ongoing outage
    /// keeps its `since`, so it is reported again only when its error text
    /// (or, after a client reset, its start) changes: at most once per
    /// (backed-off) poll, and the UI never shows a stale reason.
    fn set_status(&self, status: BackendStatus) {
        let mut slot = lock(&self.shared.status);
        let changed = slot.as_ref() != Some(&status);
        *slot = Some(status.clone());
        drop(slot);
        if changed {
            let _ = self.events.send(EngineEvent::OastStatus(status));
        }
    }

    fn notice(&self, text: &str) {
        let _ = self.events.send(EngineEvent::Notice(text.to_owned()));
    }
}

#[cfg(test)]
mod tests;
