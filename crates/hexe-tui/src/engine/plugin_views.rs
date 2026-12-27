//! Plugin views (TV3, TV4): the engine side of a plugin's tabs
//! (`docs/arch/tabs-and-views.md` section 6.6).
//!
//! A plugin's [`ViewProvider`](hexe_core::plugin::ViewProvider) is only
//! ever called on **its plugin's worker thread** ([`WORKER_THREAD_NAME`],
//! one per plugin, started when the plugin is first asked for a model):
//! not the UI thread, not a runtime worker, not the task that runs the
//! HTTP hooks ([`super::plugins::spawn_dispatch`]) and not the
//! **coordinator** ([`THREAD_NAME`]), which announces the set of views
//! and never runs plugin code. So a view that never returns holds up no
//! frame, no traffic hook, no other plugin's views, and not the notice
//! that its own plugin was disabled or unloaded (QA-2533): the worker is
//! then abandoned, never joined, and its answer thrown away.
//!
//! What reaches the UI:
//!
//! - [`EngineNotice::PluginViews`]: the set of views after a load, enable,
//!   disable, unload or fault. Delivered (never dropped); sent only when
//!   the set changed. A faulted plugin's views stay in the set with the
//!   fault text, so its tab can show why until it is reloaded or unloaded.
//! - [`EngineNotice::PluginView`]: one view's newest model, already clamped
//!   in core. Coalesced per `(plugin, view)`: while the UI channel is full,
//!   a newer model replaces the one waiting (the greater `rev` wins). Also
//!   carries [`ViewUpdate::Waiting`] once a call has run for
//!   [`WAITING_AFTER`] (the UI keeps the last model) and
//!   [`ViewUpdate::Failed`] with the panic text when the provider panicked.
//!
//! - [`EngineNotice::PluginViewEffects`]: what a view asked hexe to do in
//!   its answer to a user event (TV4). Delivered, in order, never
//!   coalesced; never sent for a view that is no longer in the set.
//! - [`EngineNotice::PluginViewDropped`]: an event the user made on
//!   purpose could not be queued because the plugin's queue is full
//!   (delivered, so the UI can say so).
//!
//! A plugin says "my view changed" through its
//! [`ViewNotifier`](hexe_core::plugin::ViewNotifier); however often it
//! says so, its worker asks for the model once per batch.
//! [`ViewsApi::model`] is how the UI asks for a view's current model, and
//! [`ViewsApi::event`] how it hands over what the user did: events wait in
//! their plugin's queue (at most [`MAX_QUEUED_EVENTS`]; a selection that
//! moved again replaces the one still waiting) and run on that plugin's
//! worker like every other call.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex as StdMutex, PoisonError, TryLockError, Weak};
use std::time::{Duration, Instant};

use hexe_core::plugin::view::{config_key, ViewEvent, ViewModel, ViewSpec, MAX_PLUGIN_VIEWS};
use hexe_core::plugin::{PluginHost, PluginRegistry, ViewCallError, ViewId};

use super::notice::{EngineNotice, NoticeTx, RequestId};
use super::plugin_commands::{commands_update, CommandOutcome, CommandsUpdate};
use super::plugins::{PluginRow, PluginsSlot};
use super::EngineHandle;

/// How long a provider may take before its view is reported as waiting.
pub const WAITING_AFTER: Duration = Duration::from_secs(2);
/// How often a running call is checked against [`WAITING_AFTER`].
const WATCH_EVERY: Duration = Duration::from_millis(250);
/// How long the coordinator waits before it asks a busy plugin host
/// again (an announcement made without it, QA-2553).
const HOST_RETRY: Duration = Duration::from_millis(250);
/// How often the coordinator compares the registry's refusal counter
/// (PC6, QA-2732): a refusal shows within about this long.
const REFUSAL_POLL: Duration = Duration::from_millis(500);
/// The coordinator thread's name (logs, debuggers).
pub const THREAD_NAME: &str = "hexe-plugin-views";
/// The name of every worker thread (the one place providers are called).
pub const WORKER_THREAD_NAME: &str = "hexe-plugin-view";
/// Most worker threads alive at once, counting the ones abandoned inside
/// a call that has not returned. A plugin has one worker and there are at
/// most [`MAX_PLUGIN_VIEWS`] plugins with a view, so this is only reached
/// by reloading plugins whose calls never return; past it a view shows as
/// loading or waiting until a thread ends.
pub const MAX_WORKER_THREADS: usize = 2 * MAX_PLUGIN_VIEWS;
/// The least time between two batches of models sent to the UI. A plugin
/// may invalidate on every request it sees (the demo does): the models it
/// makes meanwhile replace the one waiting, so the shared notice channel
/// carries at most one model per view per gap and is never filled with
/// models the UI would only replace (QA-2530).
pub const MODEL_GAP: Duration = Duration::from_millis(100);
/// Most model requests queued at once; one per view is ever needed, so
/// this is only reached by requests for views that do not exist.
const MAX_QUEUED: usize = 256;
/// Most user events waiting in one plugin's queue. Past it a selection is
/// dropped (the next one says where the user is) and anything the user
/// asked for on purpose is refused with [`EngineNotice::PluginViewDropped`].
pub const MAX_QUEUED_EVENTS: usize = 16;

/// One registered plugin view, as the UI learns of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewRow {
    /// The plugin's id.
    pub plugin: String,
    /// The view's id within the plugin.
    pub view: String,
    /// The bare config key (`plugin-<plugin>-<view>`).
    pub key: String,
    /// What the plugin declared, clamped.
    pub spec: ViewSpec,
    /// Why the plugin is faulted; its views are not called while it is.
    pub fault: Option<String>,
    /// Which registration of the view this is
    /// ([`RegisteredView::generation`](hexe_core::plugin::RegisteredView)):
    /// another number after a reload, so the tab is made anew.
    pub generation: u64,
}

/// A view refused at registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedRow {
    /// The plugin's id.
    pub plugin: String,
    /// The view id it offered.
    pub view: String,
    /// Why, in the words the Extensions tab shows.
    pub reason: String,
}

/// The plugin views that exist now ([`EngineNotice::PluginViews`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ViewsUpdate {
    /// Every view of an enabled or faulted plugin, in registration order.
    pub views: Vec<ViewRow>,
    /// The views that were refused.
    pub refused: Vec<RefusedRow>,
}

/// What [`EngineNotice::PluginView`] says about one view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewUpdate {
    /// Its newest model.
    Model(Arc<ViewModel>),
    /// Its provider has not answered for [`WAITING_AFTER`]; the last model
    /// stands.
    Waiting,
    /// Its provider panicked: the text for the error pane.
    Failed(String),
}

/// What a job asks of the provider.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ask {
    /// The view's model.
    Model,
    /// Its answer to what the user did.
    Event(ViewEvent),
    /// PC2: tell the plugin which of its settings changed (the keys). Not
    /// about a view: the job's view is a placeholder nothing is told of.
    Settings(Vec<String>),
    /// PC3: run one of the plugin's commands. Not about a view either.
    Command(CommandAsk),
}

/// PC3: a command to run, with what the user had selected and which
/// registration of it was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CommandAsk {
    id: String,
    cx: hexe_core::plugin::MenuContext,
    generation: u64,
}

/// The view id a settings job carries (never announced, never shown).
// A valid view id (`[a-z0-9_]`), or the job could not be built.
const SETTINGS_JOB_VIEW: &str = "settings_changed";
/// The view id a command job carries (never announced, never shown).
const COMMAND_JOB_VIEW: &str = "run_command";

/// One call to make: a model to fetch or an event to hand over.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Job {
    plugin: String,
    view: ViewId,
    request: Option<RequestId>,
    ask: Ask,
}

impl Job {
    /// A model to fetch.
    fn model(plugin: String, view: ViewId, request: Option<RequestId>) -> Self {
        Self {
            plugin,
            view,
            request,
            ask: Ask::Model,
        }
    }

    fn is_event(&self) -> bool {
        matches!(self.ask, Ask::Event(_))
    }

    /// PC2: `keys` of `plugin`'s settings changed.
    fn settings(plugin: String, keys: Vec<String>) -> Option<Self> {
        Some(Self {
            plugin,
            view: ViewId::new(SETTINGS_JOB_VIEW).ok()?,
            request: None,
            ask: Ask::Settings(keys),
        })
    }

    fn is_settings(&self) -> bool {
        matches!(self.ask, Ask::Settings(_))
    }

    /// PC3: run command `ask` of `plugin`.
    fn command(plugin: String, ask: CommandAsk, request: RequestId) -> Option<Self> {
        Some(Self {
            plugin,
            view: ViewId::new(COMMAND_JOB_VIEW).ok()?,
            request: Some(request),
            ask: Ask::Command(ask),
        })
    }

    /// A job about no view (settings, a command): no view waits on it.
    fn is_viewless(&self) -> bool {
        matches!(self.ask, Ask::Settings(_) | Ask::Command(_))
    }
}

/// What waits to be sent to the UI for one view.
#[derive(Debug, Default)]
struct Pending {
    plugin: String,
    view: String,
    request: Option<RequestId>,
    model: Option<Arc<ViewModel>>,
    /// Sent after the model: waiting, or failed.
    flag: Option<ViewUpdate>,
}

/// The call a worker is in.
#[derive(Debug)]
struct Running {
    job: Job,
    started: Instant,
    /// The UI was told it is waiting.
    flagged: bool,
}

/// One plugin's worker: its queue and the call it is in. The entry is the
/// worker's licence: a thread whose entry is gone (the plugin was
/// disabled, unloaded or faulted) is abandoned, and whatever its call
/// returns is thrown away.
#[derive(Debug)]
struct Worker {
    /// Never reused, so a late thread cannot take a newer worker's entry.
    id: u64,
    plugin: String,
    jobs: VecDeque<Job>,
    running: Option<Running>,
    /// Its thread was started.
    spawned: bool,
    /// A call of it ran past [`WAITING_AFTER`] and the UI was told: until
    /// its queue is empty, an event answered without a model is followed
    /// by a fetch of the model, whose arrival ends the wait on screen.
    overdue: bool,
}

#[derive(Debug, Default)]
struct State {
    /// One per plugin with something asked of it.
    workers: Vec<Worker>,
    next_worker: u64,
    /// A plugin marked a view dirty.
    dirty: bool,
    /// The set of views may have changed.
    refresh: bool,
    /// The last announcement could not read the plugin host (a load,
    /// enable or unload held it): it is made again after [`HOST_RETRY`],
    /// with the faults settled and their text (QA-2553).
    retry: bool,
    /// No worker thread could be started ([`MAX_WORKER_THREADS`], or the
    /// OS said no): tried again when a worker thread ends.
    starved: bool,
    closed: bool,
    /// Notices that must arrive, in order.
    announce: VecDeque<EngineNotice>,
    /// Coalesced per view, oldest first.
    pending: Vec<Pending>,
    /// The set last announced.
    last: Option<ViewsUpdate>,
    /// PC3: the commands last announced.
    last_commands: Option<CommandsUpdate>,
    /// PC6 (QA-2732): the registry's refusal counter last said, and when
    /// it was last compared.
    refusal_epoch: u64,
    refusals_checked: Option<Instant>,
    /// The counter moved: say the new counts.
    refusals_due: bool,
}

/// Reads of the refusal counts [`refusals`] makes for one the counter
/// stood still across (QA-2760); past them the last read is said, and the
/// next look may say its counts again (harmless: the UI's rows and its
/// once-per-plugin warning are idempotent).
const STABLE_READS: u32 = 3;

impl State {
    /// The entry for `(plugin, view)`, made if absent.
    fn pending(&mut self, plugin: &str, view: &str) -> &mut Pending {
        let at = self
            .pending
            .iter()
            .position(|p| p.plugin == plugin && p.view == view);
        let at = at.unwrap_or_else(|| {
            self.pending.push(Pending {
                plugin: plugin.to_owned(),
                view: view.to_owned(),
                ..Pending::default()
            });
            self.pending.len() - 1
        });
        // In range: found above or just pushed.
        &mut self.pending[at]
    }

    /// Jobs queued, over every worker.
    fn queued(&self) -> usize {
        self.workers.iter().map(|w| w.jobs.len()).sum()
    }

    /// A provider call is running.
    fn busy(&self) -> bool {
        self.workers.iter().any(|w| w.running.is_some())
    }

    /// A worker has jobs and no thread yet.
    fn wants_thread(&self) -> bool {
        self.workers
            .iter()
            .any(|w| !w.spawned && !w.jobs.is_empty())
    }

    /// Queues `job` on its plugin's worker unless the same view is queued
    /// already (the request id of the newer ask replaces the older).
    fn enqueue(&mut self, mut job: Job) {
        let at = self.workers.iter().position(|w| w.plugin == job.plugin);
        // PC2: changed keys join a notification that still waits.
        if let Ask::Settings(keys) = &mut job.ask {
            let queued = at
                .and_then(|at| self.workers.get_mut(at))
                .and_then(|w| w.jobs.iter_mut().find(|q| q.is_settings()));
            if let Some(Job {
                ask: Ask::Settings(waiting),
                ..
            }) = queued
            {
                for k in keys.drain(..) {
                    if !waiting.contains(&k) {
                        waiting.push(k);
                    }
                }
                return;
            }
            if self.queued() < MAX_QUEUED {
                self.push(job);
            }
            return;
        }
        if let Some(q) = at.and_then(|at| self.workers.get_mut(at)).and_then(|w| {
            w.jobs
                .iter_mut()
                .find(|q| q.view == job.view && q.ask == Ask::Model)
        }) {
            q.request = job.request.or(q.request);
            return;
        }
        if self.queued() >= MAX_QUEUED {
            return;
        }
        self.push(job);
    }

    /// Queues the event `job` on its plugin's worker. A selection replaces
    /// the selection of the same view that is last in the queue (nothing
    /// the user asked for stands behind it), and is dropped when the queue
    /// is full. Anything else is refused when the queue is full: false,
    /// and nothing was queued.
    fn enqueue_event(&mut self, job: Job) -> bool {
        let Ask::Event(event) = &job.ask else {
            self.enqueue(job);
            return true;
        };
        // A selection (by index or, in a `Rows` pane, by key) may be
        // replaced by a newer one; nothing else may.
        let select = !event.must_arrive();
        let at = self.workers.iter().position(|w| w.plugin == job.plugin);
        let worker = at.and_then(|at| self.workers.get_mut(at));
        let mut waiting = 0;
        if let Some(w) = worker {
            if select {
                let last = w
                    .jobs
                    .iter_mut()
                    .rev()
                    .find(|q| q.view == job.view && q.is_event());
                if let Some(q) = last {
                    if matches!(&q.ask, Ask::Event(e) if !e.must_arrive()) {
                        *q = job;
                        return true;
                    }
                }
            }
            waiting = w.jobs.iter().filter(|q| q.is_event()).count();
        }
        if waiting >= MAX_QUEUED_EVENTS || self.queued() >= MAX_QUEUED {
            return select;
        }
        self.push(job);
        true
    }

    /// Puts `job` at the end of its plugin's queue, starting the worker's
    /// entry if there is none.
    fn push(&mut self, job: Job) {
        let at = self.workers.iter().position(|w| w.plugin == job.plugin);
        // Behind a call that is already overdue: waiting too.
        let overdue = !job.is_viewless()
            && at
                .and_then(|at| self.workers.get(at))
                .and_then(|w| w.running.as_ref())
                .is_some_and(|r| r.flagged);
        if overdue {
            let p = self.pending(&job.plugin, job.view.as_str());
            if p.flag.is_none() {
                p.flag = Some(ViewUpdate::Waiting);
            }
        }
        match at.and_then(|at| self.workers.get_mut(at)) {
            Some(w) => w.jobs.push_back(job),
            None => {
                let id = self.next_worker;
                self.next_worker = self.next_worker.wrapping_add(1);
                self.workers.push(Worker {
                    id,
                    plugin: job.plugin.clone(),
                    jobs: VecDeque::from([job]),
                    running: None,
                    spawned: false,
                    overdue: false,
                });
            }
        }
    }
}

struct Shared {
    state: StdMutex<State>,
    /// Wakes the coordinator and every worker.
    work: Condvar,
    /// Wakes the forwarder task.
    out: tokio::sync::Notify,
    registry: PluginRegistry,
    host: Arc<StdMutex<PluginHost>>,
    /// Worker threads alive, abandoned ones included.
    threads: Arc<AtomicUsize>,
    /// PC2: the settings and stores service, when the engine runs one.
    settings: Option<Arc<super::plugin_settings::SettingsSvc>>,
    /// PC6: the scanned packages, for the rows a refusal update carries.
    packages: Option<super::plugin_packages::Packages>,
    /// Tests: runs once between a refusal read's counts and its second
    /// look at the counter (a refusal landing mid-read, QA-2760).
    #[cfg(test)]
    between_reads: StdMutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Shared {
    fn new(registry: PluginRegistry, host: Arc<StdMutex<PluginHost>>) -> Self {
        Self {
            state: StdMutex::new(State::default()),
            work: Condvar::new(),
            out: tokio::sync::Notify::new(),
            registry,
            host,
            threads: Arc::new(AtomicUsize::new(0)),
            settings: None,
            packages: None,
            #[cfg(test)]
            between_reads: StdMutex::new(None),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        // No plugin code runs under this lock, so nothing can poison it;
        // recover anyway.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The engine's plugin-view service: the coordinator thread, the worker
/// threads and the task that forwards their results to the UI. Dropping
/// it stops them (a call a worker is stuck in cannot be interrupted: that
/// thread is left behind, holding nothing of the service, and ends when
/// the call returns; nothing ever joins it).
pub struct ViewsSlot {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for ViewsSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ViewsSlot").finish_non_exhaustive()
    }
}

impl Drop for ViewsSlot {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.work.notify_all();
        self.shared.out.notify_one();
        self.shared.registry.set_view_waker(None);
    }
}

impl ViewsSlot {
    /// Asks the coordinator to look at the set of views again.
    pub fn refresh(&self) {
        refresh(&self.shared);
    }

    /// Queues a model request.
    fn ask(&self, plugin: &str, view: &str, request: RequestId) {
        let Ok(view) = ViewId::new(view) else {
            return;
        };
        self.shared
            .lock()
            .enqueue(Job::model(plugin.to_owned(), view, Some(request)));
        self.shared.work.notify_all();
    }

    /// Queues a user event. One the user made on purpose that does not
    /// fit in the plugin's queue is answered with
    /// [`EngineNotice::PluginViewDropped`].
    fn tell(&self, plugin: &str, view: &str, mut event: ViewEvent, request: RequestId) {
        let Ok(view_id) = ViewId::new(view) else {
            return;
        };
        // An action id that is not one never reaches a plugin.
        if !event.clamp() {
            return;
        }
        let deliberate = event.allows_effects();
        let mut st = self.shared.lock();
        let queued = st.enqueue_event(Job {
            plugin: plugin.to_owned(),
            view: view_id,
            request: Some(request),
            ask: Ask::Event(event),
        });
        if !queued && deliberate {
            st.announce.push_back(EngineNotice::PluginViewDropped {
                plugin: plugin.to_owned(),
                view: view.to_owned(),
                request,
            });
        }
        drop(st);
        self.shared.work.notify_all();
        if !queued {
            self.shared.out.notify_one();
        }
    }
}

fn refresh(shared: &Shared) {
    shared.lock().refresh = true;
    shared.work.notify_all();
}

/// Starts the coordinator thread and the forwarder for the plugins in
/// `slot`, reporting to `ui`. Must be called inside the runtime.
pub fn spawn(slot: &PluginsSlot, ui: NoticeTx) -> ViewsSlot {
    let mut shared = Shared::new(slot.registry(), slot.host());
    shared.settings = slot.settings();
    shared.packages = Some(slot.packages());
    let shared = Arc::new(shared);
    if let Some(svc) = &shared.settings {
        let weak: Weak<Shared> = Arc::downgrade(&shared);
        svc.on_refresh(Arc::new(move || {
            if let Some(shared) = weak.upgrade() {
                refresh(&shared);
            }
        }));
    }
    // Weak in both hooks: the registry and the slot outlive nothing of
    // ours, and neither may keep the service alive.
    let weak: Weak<Shared> = Arc::downgrade(&shared);
    shared.registry.set_view_waker(Some(Arc::new(move || {
        if let Some(shared) = weak.upgrade() {
            shared.lock().dirty = true;
            shared.work.notify_all();
        }
    })));
    let weak: Weak<Shared> = Arc::downgrade(&shared);
    slot.on_change(Arc::new(move || {
        if let Some(shared) = weak.upgrade() {
            refresh(&shared);
        }
    }));
    let for_thread = Arc::clone(&shared);
    let started = std::thread::Builder::new()
        .name(THREAD_NAME.to_owned())
        .spawn(move || run(&for_thread));
    if let Err(e) = started {
        // No thread: plugin tabs stay on their loading text; nothing else
        // depends on it.
        tracing::warn!(error = %e, "plugin view thread did not start");
    }
    tokio::spawn(forward(Arc::clone(&shared), ui));
    ViewsSlot { shared }
}

/// The coordinator thread: announces the set of views, hands dirty views
/// to their plugins' workers and starts worker threads. It never calls
/// plugin code, so nothing a provider does can hold it (QA-2533).
fn run(shared: &Arc<Shared>) {
    loop {
        let mut st = shared.lock();
        loop {
            if st.closed {
                return;
            }
            // PC6 (QA-2732): a plugin refused something since the last
            // look (a hook reading a secret it was not granted): at most
            // one comparison per REFUSAL_POLL, so a busy plugin cannot
            // make this spin.
            let now = Instant::now();
            if st
                .refusals_checked
                .is_none_or(|at| now.saturating_duration_since(at) >= REFUSAL_POLL)
            {
                st.refusals_checked = Some(now);
                if shared.registry.refusal_epoch() != st.refusal_epoch {
                    st.refusals_due = true;
                }
            }
            if st.refresh || st.dirty || st.refusals_due || (st.wants_thread() && !st.starved) {
                break;
            }
            if st.retry {
                // The host was busy: look again shortly, and meanwhile
                // wake for everything else as usual.
                let (guard, timeout) = shared
                    .work
                    .wait_timeout(st, HOST_RETRY)
                    .unwrap_or_else(PoisonError::into_inner);
                st = guard;
                if timeout.timed_out() && st.retry {
                    st.retry = false;
                    st.refresh = true;
                }
            } else {
                // Wakes for everything as before, and at least every
                // REFUSAL_POLL to compare the refusal counter.
                let (guard, _) = shared
                    .work
                    .wait_timeout(st, REFUSAL_POLL)
                    .unwrap_or_else(PoisonError::into_inner);
                st = guard;
            }
        }
        if st.refusals_due {
            st.refusals_due = false;
            drop(st);
            refusals(shared);
            continue;
        }
        if st.refresh {
            st.refresh = false;
            drop(st);
            announce(shared);
            // PC2: the settings that changed since the last look go to
            // their plugins' workers (never told on this thread).
            let changes = shared.registry.take_settings_changes();
            if !changes.is_empty() {
                let mut st = shared.lock();
                for (plugin, keys) in changes {
                    if let Some(job) = Job::settings(plugin, keys) {
                        st.enqueue(job);
                    }
                }
                drop(st);
                shared.work.notify_all();
            }
            continue;
        }
        if st.dirty {
            st.dirty = false;
            drop(st);
            // One model per dirty view, however often it was marked.
            let dirty = shared.registry.take_dirty_views();
            let mut st = shared.lock();
            for (plugin, view) in dirty {
                st.enqueue(Job::model(plugin, view, None));
            }
            drop(st);
            shared.work.notify_all();
            continue;
        }
        // Workers with jobs and no thread yet.
        let ids: Vec<u64> = st
            .workers
            .iter_mut()
            .filter(|w| !w.spawned && !w.jobs.is_empty())
            .map(|w| {
                w.spawned = true;
                w.id
            })
            .collect();
        drop(st);
        for id in ids {
            if !start_worker(shared, id) {
                let mut st = shared.lock();
                st.starved = true;
                if let Some(w) = st.workers.iter_mut().find(|w| w.id == id) {
                    w.spawned = false;
                }
            }
        }
    }
}

/// Counts a worker thread while it lives; when it ends, the coordinator
/// may start the threads it could not before.
struct Live {
    threads: Arc<AtomicUsize>,
    shared: Weak<Shared>,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.threads.fetch_sub(1, Ordering::SeqCst);
        if let Some(shared) = self.shared.upgrade() {
            shared.lock().starved = false;
            shared.work.notify_all();
        }
    }
}

/// Starts the thread of worker `id`; false when there are too many
/// already or the OS refuses one.
fn start_worker(shared: &Arc<Shared>, id: u64) -> bool {
    if shared.threads.load(Ordering::SeqCst) >= MAX_WORKER_THREADS {
        tracing::warn!("too many plugin view threads; a view waits");
        return false;
    }
    // Only the coordinator starts workers, so the count cannot pass the
    // cap between the check and here.
    shared.threads.fetch_add(1, Ordering::SeqCst);
    let live = Live {
        threads: Arc::clone(&shared.threads),
        shared: Arc::downgrade(shared),
    };
    let weak = Arc::downgrade(shared);
    let registry = shared.registry.clone();
    let started = std::thread::Builder::new()
        .name(WORKER_THREAD_NAME.to_owned())
        .spawn(move || work(&weak, &registry, id, live));
    match started {
        Ok(_) => true,
        // The closure, and `live` with it, was dropped: the count is back.
        Err(e) => {
            tracing::warn!(error = %e, "plugin view worker did not start");
            false
        }
    }
}

/// A worker thread: the only place the providers of one plugin are
/// called. While it is inside a call it holds no lock and nothing of the
/// service but a weak reference, so a call that never returns keeps
/// neither the service nor the engine alive.
// `live` is held for the thread's whole life and dropped last, after any
// lock guard of the body.
#[allow(clippy::needless_pass_by_value)]
fn work(weak: &Weak<Shared>, registry: &PluginRegistry, id: u64, live: Live) {
    let _live = live;
    loop {
        let job = {
            let Some(shared) = weak.upgrade() else {
                return;
            };
            let mut st = shared.lock();
            let job = loop {
                if st.closed {
                    return;
                }
                // Retired: the plugin is gone, disabled or faulted.
                let Some(me) = st.workers.iter_mut().find(|w| w.id == id) else {
                    return;
                };
                if let Some(job) = me.jobs.pop_front() {
                    me.running = Some(Running {
                        job: job.clone(),
                        started: Instant::now(),
                        flagged: false,
                    });
                    break job;
                }
                st = shared.work.wait(st).unwrap_or_else(PoisonError::into_inner);
            };
            drop(st);
            // The forwarder starts watching the clock.
            shared.out.notify_one();
            job
        };
        // A model, or the answer to an event: its model (if the view
        // changed) and what it asks hexe to do. Both come back clamped.
        let (result, effects) = match &job.ask {
            // PC2: contained by the registry; a panic is the plugin's
            // fault and the coordinator settles it.
            Ask::Settings(keys) => {
                let told = registry.settings_changed(&job.plugin, keys);
                let Some(shared) = weak.upgrade() else {
                    return;
                };
                let mut st = shared.lock();
                st.refresh |= !told;
                let idle = match st.workers.iter_mut().find(|w| w.id == id) {
                    Some(w) => {
                        w.running = None;
                        w.jobs.is_empty()
                    }
                    None => {
                        drop(st);
                        shared.work.notify_all();
                        return;
                    }
                };
                // A plugin without a view keeps no thread waiting.
                let viewless = !st
                    .last
                    .as_ref()
                    .is_some_and(|set| set.views.iter().any(|v| v.plugin == job.plugin));
                if idle && viewless {
                    st.workers.retain(|w| w.id != id);
                }
                drop(st);
                shared.out.notify_one();
                shared.work.notify_all();
                if idle && viewless {
                    return;
                }
                continue;
            }
            Ask::Command(ask) => {
                if !run_command_job(weak, registry, id, &job, ask) {
                    return;
                }
                continue;
            }
            Ask::Model => (registry.view_model(&job.plugin, &job.view).map(Some), None),
            Ask::Event(event) => match registry.view_event(&job.plugin, &job.view, event.clone()) {
                Ok(answer) => (Ok(answer.model), Some(answer.effects)),
                Err(e) => (Err(e), None),
            },
        };
        let Some(shared) = weak.upgrade() else {
            return;
        };
        let panicked = matches!(result, Err(ViewCallError::Panicked(_)));
        let mut st = shared.lock();
        // The plugin is faulted now: the coordinator settles it and says so.
        st.refresh |= panicked;
        let Some(at) = st.workers.iter().position(|w| w.id == id) else {
            // Abandoned while the call ran: its answer is nobody's.
            drop(st);
            shared.work.notify_all();
            return;
        };
        let (was_flagged, idle, overdue) = match st.workers.get_mut(at) {
            Some(w) => {
                let flagged = w.running.take().is_some_and(|r| r.flagged);
                let idle = w.jobs.is_empty();
                let overdue = w.overdue;
                // The queue is empty: whatever waited behind the slow
                // call has been answered.
                w.overdue &= !idle;
                (flagged, idle, overdue)
            }
            None => (false, true, false),
        };
        let mut gone = false;
        let mut refetch = false;
        match result {
            Ok(Some(model)) => {
                let p = st.pending(&job.plugin, job.view.as_str());
                p.request = job.request.or(p.request);
                // The greater `rev` is the newer; an equal one too.
                if p.model.as_ref().is_none_or(|old| old.rev <= model.rev) {
                    p.model = Some(Arc::new(model));
                }
                // An answer ends the wait.
                if p.flag == Some(ViewUpdate::Waiting) {
                    p.flag = None;
                }
            }
            // An event answered without a model. If the UI was (or may
            // have been) told this view waits, only a model ends that on
            // screen: fetch one.
            Ok(None) => {
                if let Some(p) = st
                    .pending
                    .iter_mut()
                    .find(|p| p.plugin == job.plugin && p.view == job.view.as_str())
                {
                    if p.flag == Some(ViewUpdate::Waiting) {
                        p.flag = None;
                    }
                }
                refetch = was_flagged || overdue;
            }
            Err(ViewCallError::Panicked(msg)) => {
                let p = st.pending(&job.plugin, job.view.as_str());
                p.request = job.request.or(p.request);
                p.flag = Some(ViewUpdate::Failed(msg));
            }
            // Unloaded or disabled meanwhile: the set of views says so.
            Err(ViewCallError::Gone) => {
                if was_flagged {
                    st.pending
                        .retain(|p| !(p.plugin == job.plugin && p.view == job.view.as_str()));
                }
                // Nothing to call and nothing asked: no thread is kept
                // for a plugin that has no such view.
                if idle {
                    st.workers.remove(at);
                    gone = true;
                }
            }
        }
        if refetch {
            st.enqueue(Job::model(job.plugin.clone(), job.view.clone(), None));
        }
        // Effects go out in order and only for a view that is still in
        // the set the UI knows: an answer that comes after its view was
        // unregistered asks for nothing.
        if let Some(effects) = effects.filter(|e| !e.is_empty()) {
            let listed = st.last.as_ref().is_some_and(|set| {
                set.views.iter().any(|v| {
                    v.plugin == job.plugin && v.view == job.view.as_str() && v.fault.is_none()
                })
            });
            if listed {
                st.announce.push_back(EngineNotice::PluginViewEffects {
                    plugin: job.plugin.clone(),
                    view: job.view.as_str().to_owned(),
                    request: job.request,
                    effects,
                });
            }
        }
        drop(st);
        shared.out.notify_one();
        if panicked || refetch {
            shared.work.notify_all();
        }
        if gone {
            return;
        }
    }
}

/// Says the refusal counts as they are now ([`EngineNotice::PluginRefusals`],
/// PC6 §13.9, QA-2732): the rows of every plugin with their access info,
/// read from the registry and the last scan (no rescan, no hashing). Like
/// [`announce`] it never waits for the plugin host: while a load holds it
/// the counter is left unread and compared again after [`REFUSAL_POLL`].
fn refusals(shared: &Shared) {
    let read = |host: &PluginHost| -> Vec<PluginRow> {
        host.views().iter().map(PluginRow::from_view).collect()
    };
    let mut tries = 0;
    let (epoch, rows) = loop {
        let before = shared.registry.refusal_epoch();
        let loaded = match shared.host.try_lock() {
            Ok(host) => read(&host),
            Err(TryLockError::Poisoned(poisoned)) => read(&poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => return,
        };
        let rows = match &shared.packages {
            Some(pk) => super::plugin_packages::merge_rows(loaded, &shared.registry, pk),
            None => loaded,
        };
        #[cfg(test)]
        if let Some(hook) = shared
            .between_reads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            hook();
        }
        tries += 1;
        // QA-2760: counts read while the counter stood still hold exactly
        // the refusals it counted, so the next look says nothing unless a
        // refusal comes after. A refusal landing mid-read is in the counts
        // and moves the counter after them: read again. (No dedup on the
        // counts themselves: a reload clears them without moving the
        // counter, and the same count after it must still be said,
        // QA-2763.)
        if shared.registry.refusal_epoch() == before || tries >= STABLE_READS {
            break (before, rows);
        }
    };
    let mut st = shared.lock();
    st.refusal_epoch = epoch;
    st.announce.push_back(EngineNotice::PluginRefusals(rows));
    drop(st);
    shared.out.notify_one();
}

/// Settles pending faults, retires the workers of plugins that have no
/// callable view any more, and queues [`EngineNotice::PluginViews`] when
/// the set of views changed (and [`EngineNotice::PluginsChanged`] when a
/// fault was settled here). Only the coordinator calls it, so two
/// announcements never cross; it calls no plugin code.
///
/// It never waits for the plugin host (QA-2553): a load holds that mutex
/// while the plugin's `register` runs, and a `register` that does not
/// return must not stop the views and models of every other plugin. While
/// the host is busy the set is announced from the registry alone (a
/// freshly faulted view keeps the fault text it had, or a plain one), and
/// the coordinator comes back after [`HOST_RETRY`] to settle the faults.
fn announce(shared: &Shared) {
    let read = |host: &mut PluginHost| {
        let settled = host.poll_faults();
        let rows: Vec<PluginRow> = host.views().iter().map(PluginRow::from_view).collect();
        (settled, rows)
    };
    let from_host = match shared.host.try_lock() {
        Ok(mut host) => Some(read(&mut host)),
        Err(TryLockError::Poisoned(poisoned)) => Some(read(&mut poisoned.into_inner())),
        Err(TryLockError::WouldBlock) => None,
    };
    let busy = from_host.is_none();
    let (settled, rows) = from_host.unwrap_or_default();
    // What the last announcement said of a faulted view, for a host that
    // cannot be asked now.
    let known_faults: Vec<(String, String)> = if busy {
        shared
            .lock()
            .last
            .iter()
            .flat_map(|u| u.views.iter())
            .filter_map(|v| Some((v.plugin.clone(), v.fault.clone()?)))
            .collect()
    } else {
        Vec::new()
    };
    let fault_of = |plugin: &str| {
        rows.iter()
            .find(|r| r.id == plugin)
            .and_then(|r| r.fault.clone())
            .or_else(|| {
                known_faults
                    .iter()
                    .find(|(p, _)| p == plugin)
                    .map(|(_, f)| f.clone())
            })
            .unwrap_or_else(|| "the plugin stopped".to_owned())
    };
    let row = |v: hexe_core::plugin::RegisteredView, fault: Option<String>| {
        // Registered views always have a key: the registry checked both ids.
        let key = config_key(&v.plugin_id, v.spec.id.as_str())?;
        Some(ViewRow {
            view: v.spec.id.as_str().to_owned(),
            plugin: v.plugin_id,
            key,
            generation: v.generation,
            spec: v.spec,
            fault,
        })
    };
    let mut views: Vec<ViewRow> = shared
        .registry
        .views()
        .into_iter()
        .filter_map(|v| row(v, None))
        .collect();
    // The plugins a worker may still call.
    let mut callable: Vec<String> = views.iter().map(|v| v.plugin.clone()).collect();
    // PC2: a plugin with a settings section is told of changes on its
    // worker, view or not (a disabled one is never called: the registry
    // answers for it).
    callable.extend(
        shared
            .registry
            .registered_settings()
            .into_iter()
            .map(|s| s.plugin_id),
    );
    // PC3: a plugin with a command runs it on its worker, view or not.
    let commands = commands_update(&shared.registry, &rows);
    callable.extend(
        commands
            .commands
            .iter()
            .filter(|c| c.fault.is_none())
            .map(|c| c.plugin.clone()),
    );
    // PC2: the settings sections, refusals, problems and stores.
    let names: Vec<(String, String)> = rows
        .iter()
        .map(|r| (r.id.clone(), r.name.clone()))
        .collect();
    let settings = shared.settings.as_ref().and_then(|svc| svc.update(&names));
    for v in shared.registry.faulted_views() {
        let fault = fault_of(&v.plugin_id);
        views.extend(row(v, Some(fault)));
    }
    let refused = shared
        .registry
        .view_refusals()
        .into_iter()
        .map(|r| RefusedRow {
            plugin: r.plugin_id,
            view: r.view,
            reason: r.reason.to_string(),
        })
        .collect();
    let update = ViewsUpdate { views, refused };
    {
        let mut st = shared.lock();
        st.retry = busy;
        // A worker of a plugin that is gone, disabled or faulted is
        // dropped here, stuck or not: its thread finds its entry missing
        // and ends (when its call returns, if it is in one), and a plugin
        // that comes back gets a new worker.
        st.workers.retain(|w| callable.contains(&w.plugin));
        if settled > 0 {
            st.announce.push_back(EngineNotice::PluginsChanged(rows));
        }
        if let Some(update) = settings {
            st.announce
                .push_back(EngineNotice::PluginSettings(Box::new(update)));
        }
        // PC3: the commands, when they changed (an empty set before any
        // was announced is no news).
        let known = st.last_commands.clone().unwrap_or_default();
        if known != commands {
            st.last_commands = Some(commands.clone());
            st.announce
                .push_back(EngineNotice::PluginCommands(Box::new(commands)));
        }
        // Before anything was announced the UI knows of no view: an empty
        // set is no news then.
        let known = st.last.take().unwrap_or_default();
        st.last = Some(known.clone());
        if known != update {
            // A view that was registered again (its plugin reloaded, or
            // disabled and enabled within one wake) is another
            // provider's: what the old one still owes (a model, a
            // `Failed`) is not the new tab's, and a call of the old one
            // that has not returned is abandoned like any retired
            // worker's (TV5).
            let again = |plugin: &str, view: &str| {
                let was = known
                    .views
                    .iter()
                    .find(|v| v.plugin == plugin && v.view == view);
                let is = update
                    .views
                    .iter()
                    .find(|v| v.plugin == plugin && v.view == view);
                matches!((was, is), (Some(a), Some(b)) if a.generation != b.generation)
            };
            let reloaded: Vec<String> = update
                .views
                .iter()
                .filter(|v| again(&v.plugin, &v.view))
                .map(|v| v.plugin.clone())
                .collect();
            st.workers.retain(|w| !reloaded.contains(&w.plugin));
            // Nothing is owed to a view that is gone.
            st.pending.retain(|p| {
                !again(&p.plugin, &p.view)
                    && update
                        .views
                        .iter()
                        .any(|v| v.plugin == p.plugin && v.view == p.view)
            });
            st.last = Some(update.clone());
            st.announce
                .push_back(EngineNotice::PluginViews(Box::new(update)));
        }
    }
    // Retired workers that are idle end now.
    shared.work.notify_all();
    shared.out.notify_one();
}

/// Marks every overdue call and everything queued behind it as waiting.
fn watch(shared: &Shared, now: Instant) {
    let mut st = shared.lock();
    let mut keys: Vec<(String, String)> = Vec::new();
    for w in &mut st.workers {
        let Some(r) = w.running.as_mut() else {
            continue;
        };
        if r.flagged || now.duration_since(r.started) < WAITING_AFTER {
            continue;
        }
        r.flagged = true;
        w.overdue = true;
        // PC2: a settings notification is no view's wait.
        if !r.job.is_viewless() {
            keys.push((r.job.plugin.clone(), r.job.view.as_str().to_owned()));
        }
        keys.extend(
            w.jobs
                .iter()
                .filter(|j| !j.is_viewless())
                .map(|j| (j.plugin.clone(), j.view.as_str().to_owned())),
        );
    }
    for (plugin, view) in keys {
        let p = st.pending(&plugin, &view);
        if p.flag.is_none() {
            p.flag = Some(ViewUpdate::Waiting);
        }
    }
}

/// The forwarder: sends what the workers and the coordinator produced,
/// and watches the clock while a call runs.
async fn forward(shared: Arc<Shared>, ui: NoticeTx) {
    let mut last_models: Option<Instant> = None;
    loop {
        let running = shared.lock().busy();
        if running {
            tokio::select! {
                () = shared.out.notified() => {}
                () = tokio::time::sleep(WATCH_EVERY) => {}
            }
        } else {
            shared.out.notified().await;
        }
        if shared.lock().closed || ui.is_closed() {
            return;
        }
        watch(&shared, Instant::now());
        // What must arrive, in order: the set of views before any model.
        if !deliver_announced(&shared, &ui).await {
            return;
        }
        // At most one batch of models per gap; newer models coalesce in
        // `pending` while this waits.
        let gap = last_models.map_or(Duration::ZERO, |at| MODEL_GAP.saturating_sub(at.elapsed()));
        if !gap.is_zero() && !shared.lock().pending.is_empty() {
            tokio::time::sleep(gap).await;
            if shared.lock().closed || !deliver_announced(&shared, &ui).await {
                return;
            }
        }
        let mut sent = false;
        // Models: the entry is taken only once there is room, so while the
        // channel is full a newer model replaces the one waiting.
        loop {
            if shared.lock().pending.is_empty() {
                break;
            }
            let Some(permit) = ui.reserve().await else {
                return;
            };
            let notice = {
                let mut st = shared.lock();
                let Some(p) = st.pending.first_mut() else {
                    break;
                };
                let model = match p.model.take() {
                    Some(m) => ViewUpdate::Model(m),
                    None => match p.flag.take() {
                        Some(flag) => flag,
                        None => {
                            st.pending.remove(0);
                            continue;
                        }
                    },
                };
                let notice = EngineNotice::PluginView {
                    plugin: p.plugin.clone(),
                    view: p.view.clone(),
                    request: p.request.take(),
                    model,
                };
                if p.flag.is_none() {
                    st.pending.remove(0);
                }
                notice
            };
            permit.send(notice);
            ui.note_delivered();
            sent = true;
        }
        if sent {
            last_models = Some(Instant::now());
        }
    }
}

/// Sends the notices that must arrive, in order; false once the UI is gone.
async fn deliver_announced(shared: &Shared, ui: &NoticeTx) -> bool {
    loop {
        let next = shared.lock().announce.pop_front();
        let Some(notice) = next else {
            return true;
        };
        if !ui.deliver(notice).await {
            return false;
        }
    }
}

/// PC3: runs command job `job` on worker `id` and says how it ended
/// ([`EngineNotice::PluginCommandDone`]). An answer is sent with its
/// effects only while the same registration of the command is still
/// enabled: one that comes after the plugin was disabled, unloaded or
/// reloaded is [`CommandOutcome::Dropped`] (no effect, no toast). False
/// when the worker is retired and its thread ends.
fn run_command_job(
    weak: &Weak<Shared>,
    registry: &PluginRegistry,
    id: u64,
    job: &Job,
    ask: &CommandAsk,
) -> bool {
    // A run asked of a registration that is gone (the plugin was reloaded
    // while the job waited in the queue) is never handed to the new
    // instance: the user asked the old one.
    let asked =
        |r: &PluginRegistry| r.command_generation(&job.plugin, &ask.id) == Some(ask.generation);
    let result = if asked(registry) {
        registry.run_command(&job.plugin, &ask.id, &ask.cx)
    } else {
        Err(ViewCallError::Gone)
    };
    let current = asked(registry);
    let outcome = match result {
        Ok(answer) if current => CommandOutcome::Done(answer.effects),
        Ok(_) | Err(ViewCallError::Gone) => CommandOutcome::Dropped,
        Err(ViewCallError::Panicked(msg)) => CommandOutcome::Failed(msg),
    };
    let panicked = matches!(outcome, CommandOutcome::Failed(_));
    let Some(shared) = weak.upgrade() else {
        return false;
    };
    let mut st = shared.lock();
    // The plugin is faulted now: the coordinator settles it and says so.
    st.refresh |= panicked;
    let Some(at) = st.workers.iter().position(|w| w.id == id) else {
        // Abandoned while the call ran: the app clears its busy mark when
        // the command leaves the set it knows.
        drop(st);
        shared.work.notify_all();
        return false;
    };
    let idle = match st.workers.get_mut(at) {
        Some(w) => {
            w.running = None;
            w.jobs.is_empty()
        }
        None => true,
    };
    if let Some(request) = job.request {
        st.announce.push_back(EngineNotice::PluginCommandDone {
            plugin: job.plugin.clone(),
            command: ask.id.clone(),
            request,
            outcome,
        });
    }
    // A plugin without a view keeps no thread waiting.
    let viewless = !st
        .last
        .as_ref()
        .is_some_and(|set| set.views.iter().any(|v| v.plugin == job.plugin));
    let retire = idle && viewless;
    if retire {
        st.workers.retain(|w| w.id != id);
    }
    drop(st);
    shared.out.notify_one();
    shared.work.notify_all();
    !retire
}

impl ViewsSlot {
    /// PC3: queues command `command` of `plugin` (registration
    /// `generation`) on the plugin's worker. Never runs plugin code here.
    pub(super) fn run_command(
        &self,
        plugin: &str,
        command: &str,
        cx: hexe_core::plugin::MenuContext,
        generation: u64,
        request: RequestId,
    ) {
        let ask = CommandAsk {
            id: command.to_owned(),
            cx,
            generation,
        };
        let Some(job) = Job::command(plugin.to_owned(), ask, request) else {
            return;
        };
        let mut st = self.shared.lock();
        if st.queued() >= MAX_QUEUED {
            st.announce.push_back(EngineNotice::PluginCommandDone {
                plugin: plugin.to_owned(),
                command: command.to_owned(),
                request,
                outcome: CommandOutcome::Busy,
            });
            drop(st);
            self.shared.out.notify_one();
            return;
        }
        st.push(job);
        drop(st);
        self.shared.work.notify_all();
    }
}

/// Request-id access to plugin views ([`EngineHandle::plugin_views`]).
#[derive(Debug, Clone, Copy)]
pub struct ViewsApi<'a> {
    handle: &'a EngineHandle,
}

impl<'a> ViewsApi<'a> {
    pub(super) fn new(handle: &'a EngineHandle) -> Self {
        Self { handle }
    }

    /// Asks for the current model of `view` of `plugin`. Returns at once;
    /// the model arrives as [`EngineNotice::PluginView`] carrying the
    /// returned id (several asks for one view may be answered by one
    /// notice, with the newest id). Nothing arrives for a view that does
    /// not exist.
    pub fn model(&self, plugin: &str, view: &str) -> RequestId {
        let request = self.handle.next_request();
        self.handle.inner.plugin_views.ask(plugin, view, request);
        request
    }

    /// Hands `event` (what the user did in `view` of `plugin`) to the
    /// plugin. Returns at once; the plugin is called on its own worker,
    /// never here. Its answer arrives as [`EngineNotice::PluginView`] (the
    /// new model, if the view changed) and
    /// [`EngineNotice::PluginViewEffects`] (what it asked hexe to do), or
    /// as [`EngineNotice::PluginViewDropped`] with the returned id when
    /// the plugin's queue is full and the event was one the user made on
    /// purpose. A selection that is still waiting when the next one
    /// arrives is replaced by it. Nothing arrives for a view that does
    /// not exist or an action id that is not one.
    pub fn event(&self, plugin: &str, view: &str, event: ViewEvent) -> RequestId {
        let request = self.handle.next_request();
        self.handle
            .inner
            .plugin_views
            .tell(plugin, view, event, request);
        request
    }

    /// Asks for the set of views again ([`EngineNotice::PluginViews`] is
    /// sent only if it changed since the last one).
    pub fn refresh(&self) {
        self.handle.inner.plugin_views.refresh();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    use hexe_core::http::HttpMessage;
    use hexe_core::plugin::view::{
        ActionId, PaneDecl, PaneKind, PaneModel, StyledLine, ViewEffect, ViewResponse, MAX_EFFECTS,
        MAX_ROWS,
    };
    use hexe_core::plugin::{
        Plugin, PluginError, PluginMeta, Registrar, ViewNotifier, ViewProvider, API_VERSION,
    };
    use tokio::sync::mpsc::Receiver;

    use super::*;
    use crate::engine::notice;
    use crate::engine::plugins::spawn_dispatch;

    const REQ: &[u8] = b"GET / HTTP/1.1\r\nHost: shop.test\r\n\r\n";
    use crate::testkit::engine::WAIT;

    /// A test plugin with one view whose model is `rev` rows; it can be
    /// told to panic or to block.
    #[derive(Default)]
    struct Probe {
        rev: AtomicU64,
        panic: AtomicBool,
        block: StdMutex<bool>,
        unblock: Condvar,
        notifier: StdMutex<Option<ViewNotifier>>,
        /// Every event it was handed, in order.
        events: StdMutex<Vec<ViewEvent>>,
        /// Panic in the event handler.
        panic_event: AtomicBool,
        /// Answer events without a model.
        silent: AtomicBool,
    }

    impl Probe {
        fn bump(&self, rev: u64) {
            self.rev.store(rev, Ordering::SeqCst);
            let n = self.notifier.lock().unwrap().clone().unwrap();
            n.invalidate(&ViewId::new("probe").unwrap());
        }

        fn set_blocked(&self, on: bool) {
            *self.block.lock().unwrap() = on;
            self.unblock.notify_all();
        }

        fn seen(&self) -> Vec<ViewEvent> {
            self.events.lock().unwrap().clone()
        }
    }

    struct ProbeView(Arc<Probe>);

    impl ViewProvider for ProbeView {
        fn view_specs(&self) -> Vec<ViewSpec> {
            vec![ViewSpec::new(
                ViewId::new("probe").unwrap(),
                "Probe",
                vec![PaneDecl::new("Rows", PaneKind::List)],
            )]
        }

        fn view_model(&self, _view: &ViewId) -> ViewModel {
            let mut blocked = self.0.block.lock().unwrap();
            while *blocked {
                blocked = self.0.unblock.wait(blocked).unwrap();
            }
            drop(blocked);
            assert!(!self.0.panic.load(Ordering::SeqCst), "probe view exploded");
            let rev = self.0.rev.load(Ordering::SeqCst);
            let rows = usize::try_from(rev).unwrap().min(MAX_ROWS + 5);
            ViewModel::new(
                rev,
                vec![PaneModel::list(vec![StyledLine::plain("r"); rows])],
            )
        }

        /// Every event is recorded and answered with a model one `rev`
        /// further (unless `silent`) and twelve notices naming the event:
        /// core keeps eight, and none for an event that allows none.
        fn on_view_event(&self, view: &ViewId, event: ViewEvent) -> ViewResponse {
            self.0.events.lock().unwrap().push(event.clone());
            {
                let mut blocked = self.0.block.lock().unwrap();
                while *blocked {
                    blocked = self.0.unblock.wait(blocked).unwrap();
                }
            }
            assert!(
                !self.0.panic_event.load(Ordering::SeqCst),
                "probe event exploded"
            );
            let mut response = ViewResponse::default();
            if !self.0.silent.load(Ordering::SeqCst) {
                self.0.rev.fetch_add(1, Ordering::SeqCst);
                response.model = Some(self.view_model(view));
            }
            for n in 0..12 {
                response = response.effect(ViewEffect::Notify(format!("{event:?} #{n}")));
            }
            response
        }
    }

    fn invoke(id: &str) -> ViewEvent {
        ViewEvent::Invoke {
            action: ActionId(id.to_owned()),
        }
    }

    fn select(row: usize) -> ViewEvent {
        ViewEvent::Select { pane: 0, row }
    }

    struct ProbePlugin(Arc<Probe>, &'static str);

    impl Plugin for ProbePlugin {
        fn meta(&self) -> PluginMeta {
            PluginMeta {
                id: self.1.to_owned(),
                name: "Probe".to_owned(),
                version: "1".to_owned(),
                api_version: API_VERSION,
                description: String::new(),
            }
        }

        fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
            let n = registrar.view(Arc::new(ProbeView(self.0.clone())))?;
            *self.0.notifier.lock().unwrap() = Some(n);
            Ok(())
        }
    }

    fn probe(slot: &PluginsSlot) -> Arc<Probe> {
        probe_as(slot, "test.probe")
    }

    /// A probe plugin loaded under `id`.
    fn probe_as(slot: &PluginsSlot, id: &'static str) -> Arc<Probe> {
        let probe = Arc::new(Probe::default());
        slot.host()
            .lock()
            .unwrap()
            .load(Arc::new(ProbePlugin(probe.clone(), id)))
            .unwrap();
        probe
    }

    /// Waits until a provider call is running.
    async fn in_a_call(views: &ViewsSlot) {
        for _ in 0..crate::testkit::engine::polls(2) {
            if views.shared.lock().busy() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        panic!("no provider call started");
    }

    /// Waits until no worker thread is alive.
    async fn no_worker_threads(threads: &AtomicUsize) {
        for _ in 0..crate::testkit::engine::polls(10) {
            if threads.load(Ordering::SeqCst) == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("a worker thread is still alive");
    }

    async fn next(rx: &mut Receiver<EngineNotice>) -> EngineNotice {
        tokio::time::timeout(WAIT, rx.recv())
            .await
            .expect("a notice in time")
            .expect("channel open")
    }

    async fn next_views(rx: &mut Receiver<EngineNotice>) -> ViewsUpdate {
        loop {
            if let EngineNotice::PluginViews(u) = next(rx).await {
                return *u;
            }
        }
    }

    async fn next_view(rx: &mut Receiver<EngineNotice>) -> (String, String, ViewUpdate) {
        loop {
            if let EngineNotice::PluginView {
                plugin,
                view,
                model,
                ..
            } = next(rx).await
            {
                return (plugin, view, model);
            }
        }
    }

    async fn quiet(rx: &mut Receiver<EngineNotice>) {
        let r = tokio::time::timeout(Duration::from_millis(300), rx.recv()).await;
        assert!(r.is_err(), "expected nothing, got {r:?}");
    }

    #[tokio::test]
    async fn the_set_of_views_follows_load_disable_enable_and_unload() {
        let slot = PluginsSlot::new(None);
        let (ui, mut rx) = notice::channel(16);
        let views = spawn(&slot, ui);
        // Nothing loaded: the UI knows of no view, so there is no news.
        views.refresh();
        quiet(&mut rx).await;

        crate::engine::plugins::load_samples_for_test(&slot);
        slot.changed();
        let update = next_views(&mut rx).await;
        assert_eq!(update.views.len(), 1, "{update:?}");
        let row = &update.views[0];
        assert_eq!(
            (row.plugin.as_str(), row.view.as_str(), row.key.as_str()),
            ("hexe.demo", "hosts", "plugin-hexe-demo-hosts")
        );
        assert_eq!(row.spec.title, "Hosts seen");
        assert_eq!(row.fault, None);
        assert!(update.refused.is_empty());

        slot.host().lock().unwrap().disable("hexe.demo");
        slot.changed();
        assert!(next_views(&mut rx).await.views.is_empty());
        slot.host().lock().unwrap().enable("hexe.demo").unwrap();
        slot.changed();
        assert_eq!(next_views(&mut rx).await.views.len(), 1);
        slot.host().lock().unwrap().unload("hexe.demo");
        slot.changed();
        assert!(next_views(&mut rx).await.views.is_empty());
    }

    #[tokio::test]
    async fn a_model_is_pushed_after_the_plugin_invalidates() {
        let slot = PluginsSlot::new(None);
        crate::engine::plugins::load_samples_for_test(&slot);
        let (ui, mut rx) = notice::channel(16);
        let views = spawn(&slot, ui.clone());
        // The UI asks for the first model.
        views.ask("hexe.demo", "hosts", 41);
        let asked = loop {
            if let EngineNotice::PluginView { request, model, .. } = next(&mut rx).await {
                break (request, model);
            }
        };
        assert_eq!(asked.0, Some(41));
        let ViewUpdate::Model(first) = asked.1 else {
            panic!("a model, got {:?}", asked.1);
        };
        assert!(first.panes[0].is_empty());

        // Traffic reaches the demo's HTTP hook, which marks its view dirty:
        // the new model arrives without anyone asking.
        let hooks = spawn_dispatch(&slot, ui);
        hooks.offer(&HttpMessage::request(REQ.to_vec()), None);
        let (plugin, view, model) = next_view(&mut rx).await;
        assert_eq!((plugin.as_str(), view.as_str()), ("hexe.demo", "hosts"));
        let ViewUpdate::Model(pushed) = model else {
            panic!("a model, got {model:?}");
        };
        assert!(pushed.rev > first.rev);
        assert_eq!(pushed.panes[0].len(), 1);
        // A view that does not exist gets no answer.
        views.ask("hexe.demo", "nope", 42);
        views.ask("hexe.demo", "Not An Id", 43);
        quiet(&mut rx).await;
    }

    #[tokio::test]
    async fn models_are_coalesced_per_view_and_the_newest_rev_wins() {
        let slot = PluginsSlot::new(None);
        let probe = probe(&slot);
        // One slot in the channel, and it is taken: nothing can be sent.
        let (ui, mut rx) = notice::channel(1);
        assert!(ui.offer(EngineNotice::JobsResync));
        let views = spawn(&slot, ui);
        for rev in 1..=20 {
            probe.bump(rev);
            // Let the view thread fetch some of them one by one.
            if rev % 5 == 0 {
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        }
        // Wait until the thread has caught up with the last one.
        for _ in 0..crate::testkit::engine::polls(10) {
            let caught_up = {
                let st = views.shared.lock();
                st.queued() == 0
                    && !st.busy()
                    && !st.dirty
                    && st
                        .pending
                        .iter()
                        .any(|p| p.model.as_ref().is_some_and(|m| m.rev == 20))
            };
            if caught_up {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // Twenty invalidations, one model waiting: the newest.
        assert_eq!(views.shared.lock().pending.len(), 1);
        assert!(matches!(next(&mut rx).await, EngineNotice::JobsResync));
        let (_, _, model) = next_view(&mut rx).await;
        let ViewUpdate::Model(model) = model else {
            panic!("a model, got {model:?}");
        };
        assert_eq!(model.rev, 20);
        quiet(&mut rx).await;

        // What leaves the engine is clamped in core.
        probe.bump(u64::try_from(MAX_ROWS).unwrap() + 3);
        let (_, _, model) = next_view(&mut rx).await;
        let ViewUpdate::Model(model) = model else {
            panic!("a model, got {model:?}");
        };
        assert!(model.within_limits());
        assert_eq!(model.panes[0].len(), MAX_ROWS);
    }

    /// QA-2530: a plugin that invalidates all the time (the demo does on
    /// every request) gets at most one model per [`MODEL_GAP`] onto the
    /// shared channel, however fast the UI drains it, and the newest model
    /// still arrives.
    #[tokio::test]
    async fn a_plugin_that_invalidates_all_the_time_does_not_flood_the_ui() {
        let slot = PluginsSlot::new(None);
        let probe = probe(&slot);
        let (ui, mut rx) = notice::channel(1024);
        let _views = spawn(&slot, ui);
        let bumper = {
            let probe = Arc::clone(&probe);
            std::thread::spawn(move || {
                for rev in 1..=400 {
                    probe.bump(rev);
                    std::thread::sleep(Duration::from_millis(1));
                }
            })
        };
        let started = Instant::now();
        let mut models = 0u32;
        let mut newest = 0u64;
        while started.elapsed() < WAIT && newest < 400 {
            match tokio::time::timeout(Duration::from_millis(50), rx.recv()).await {
                Ok(Some(EngineNotice::PluginView {
                    model: ViewUpdate::Model(m),
                    ..
                })) => {
                    models += 1;
                    newest = newest.max(m.rev);
                }
                Ok(Some(_)) | Err(_) => {}
                Ok(None) => break,
            }
        }
        bumper.join().unwrap();
        let elapsed = started.elapsed();
        assert_eq!(newest, 400, "the newest model arrives");
        // One batch per gap, plus the first one that waits for nothing.
        let most = u32::try_from(elapsed.as_millis() / MODEL_GAP.as_millis()).unwrap() + 2;
        assert!(
            models <= most,
            "{models} models in {elapsed:?} (at most {most})"
        );
    }

    #[test]
    fn an_older_rev_never_replaces_a_newer_one_that_waits() {
        let mut st = State::default();
        let p = st.pending("p", "v");
        p.model = Some(Arc::new(ViewModel::new(9, Vec::new())));
        // What the view thread does with an answer.
        let answer = ViewModel::new(4, Vec::new());
        let p = st.pending("p", "v");
        if p.model.as_ref().is_none_or(|old| old.rev <= answer.rev) {
            p.model = Some(Arc::new(answer));
        }
        assert_eq!(st.pending.len(), 1);
        assert_eq!(st.pending[0].model.as_ref().map(|m| m.rev), Some(9));
        // One job per view, the newer request id kept; bounded.
        for i in 0..(MAX_QUEUED + 50) {
            st.enqueue(Job::model(
                "p".to_owned(),
                ViewId::new("v").unwrap(),
                Some(i as u64),
            ));
        }
        assert_eq!(st.queued(), 1);
        assert_eq!(
            st.workers[0].jobs[0].request,
            Some((MAX_QUEUED + 49) as u64)
        );
        for i in 0..(MAX_QUEUED + 50) {
            st.enqueue(Job::model(format!("p{i}"), ViewId::new("v").unwrap(), None));
        }
        assert_eq!(st.queued(), MAX_QUEUED);
    }

    #[tokio::test]
    async fn a_panicking_view_model_is_a_fault_not_a_crash() {
        let slot = PluginsSlot::new(None);
        crate::engine::plugins::load_samples_for_test(&slot);
        let probe = probe(&slot);
        let (ui, mut rx) = notice::channel(32);
        let views = spawn(&slot, ui);
        views.refresh();
        assert_eq!(next_views(&mut rx).await.views.len(), 2);

        probe.panic.store(true, Ordering::SeqCst);
        views.ask("test.probe", "probe", 7);
        // The fault text for the error pane, the Extensions rows, and the
        // set of views with the fault on the faulted plugin's view.
        let mut failed = None;
        let mut rows = None;
        let mut set = None;
        while failed.is_none() || rows.is_none() || set.is_none() {
            match next(&mut rx).await {
                EngineNotice::PluginView {
                    plugin,
                    view,
                    model: ViewUpdate::Failed(msg),
                    ..
                } => failed = Some((plugin, view, msg)),
                EngineNotice::PluginsChanged(r) => rows = Some(r),
                EngineNotice::PluginViews(u) => set = Some(*u),
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(
            failed.unwrap(),
            (
                "test.probe".to_owned(),
                "probe".to_owned(),
                "probe view exploded".to_owned()
            )
        );
        let rows = rows.unwrap();
        let state = |id: &str| rows.iter().find(|r| r.id == id).map(|r| r.state);
        assert_eq!(state("test.probe"), Some("FAULTED"));
        assert_eq!(state("hexe.demo"), Some("ENABLED"));
        let set = set.unwrap();
        let fault = |id: &str| {
            set.views
                .iter()
                .find(|v| v.plugin == id)
                .map(|v| v.fault.clone())
        };
        assert_eq!(
            fault("test.probe"),
            Some(Some("probe view exploded".to_owned()))
        );
        assert_eq!(fault("hexe.demo"), Some(None));

        // The thread is alive and the healthy plugin still answers; the
        // faulted one is not called again.
        views.ask("test.probe", "probe", 8);
        views.ask("hexe.demo", "hosts", 9);
        let (plugin, _, model) = next_view(&mut rx).await;
        assert_eq!(plugin, "hexe.demo");
        assert!(matches!(model, ViewUpdate::Model(_)));
        quiet(&mut rx).await;

        // Reloading clears the fault.
        probe.panic.store(false, Ordering::SeqCst);
        slot.host().lock().unwrap().enable("test.probe").unwrap();
        slot.changed();
        let set = next_views(&mut rx).await;
        assert!(set.views.iter().all(|v| v.fault.is_none()), "{set:?}");
    }

    #[tokio::test]
    async fn a_slow_provider_shows_as_waiting_and_then_answers() {
        let slot = PluginsSlot::new(None);
        let probe = probe(&slot);
        let (ui, mut rx) = notice::channel(16);
        let views = spawn(&slot, ui);
        probe.set_blocked(true);
        views.ask("test.probe", "probe", 1);
        // The call blocks the view thread only: this task stays free.
        in_a_call(&views).await;
        // No answer and no waiting notice before the limit.
        quiet(&mut rx).await;
        // Make the call look two seconds old rather than sleep through it.
        for w in &mut views.shared.lock().workers {
            if let Some(r) = w.running.as_mut() {
                r.started = Instant::now().checked_sub(WAITING_AFTER).unwrap();
            }
        }
        let (plugin, view, model) = next_view(&mut rx).await;
        assert_eq!((plugin.as_str(), view.as_str()), ("test.probe", "probe"));
        assert_eq!(model, ViewUpdate::Waiting);
        // Said once, not on every tick.
        quiet(&mut rx).await;
        quiet(&mut rx).await;

        probe.rev.store(2, Ordering::SeqCst);
        probe.set_blocked(false);
        let (_, _, model) = next_view(&mut rx).await;
        let ViewUpdate::Model(model) = model else {
            panic!("a model, got {model:?}");
        };
        assert_eq!(model.rev, 2);
    }

    #[test]
    fn overdue_calls_flag_the_views_queued_behind_them() {
        let shared = Shared::new(
            PluginRegistry::new(),
            Arc::new(StdMutex::new(PluginHost::new(PluginRegistry::new()))),
        );
        let job = |view: &str| Job::model("p".to_owned(), ViewId::new(view).unwrap(), None);
        let start = Instant::now();
        {
            let mut st = shared.lock();
            // A worker in a call for `a`.
            st.enqueue(job("a"));
            let w = &mut st.workers[0];
            w.running = w.jobs.pop_front().map(|job| Running {
                job,
                started: start,
                flagged: false,
            });
            st.enqueue(job("b"));
        }
        // Not yet.
        watch(&shared, start + WAITING_AFTER - Duration::from_millis(1));
        assert!(shared.lock().pending.is_empty());
        watch(&shared, start + WAITING_AFTER);
        let flagged: Vec<(String, Option<ViewUpdate>)> = shared
            .lock()
            .pending
            .iter()
            .map(|p| (p.view.clone(), p.flag.clone()))
            .collect();
        assert_eq!(
            flagged,
            [
                ("a".to_owned(), Some(ViewUpdate::Waiting)),
                ("b".to_owned(), Some(ViewUpdate::Waiting)),
            ]
        );
        // A view asked for behind an overdue call waits from the start; a
        // second look at the clock adds nothing.
        shared.lock().enqueue(job("c"));
        watch(&shared, start + WAITING_AFTER * 3);
        assert_eq!(shared.lock().pending.len(), 3);
    }

    /// QA-2533 (b): a provider of one plugin that never returns holds its
    /// own worker only; another plugin's views keep updating and answer
    /// when asked.
    #[tokio::test]
    async fn a_stuck_provider_does_not_hold_another_plugins_views() {
        let slot = PluginsSlot::new(None);
        let stuck = probe_as(&slot, "test.stuck");
        let free = probe_as(&slot, "test.free");
        let (ui, mut rx) = notice::channel(64);
        let views = spawn(&slot, ui);
        stuck.set_blocked(true);
        views.ask("test.stuck", "probe", 1);
        in_a_call(&views).await;

        for rev in [3, 4, 5] {
            free.bump(rev);
            let (plugin, _, model) = next_view(&mut rx).await;
            assert_eq!(plugin, "test.free");
            let ViewUpdate::Model(model) = model else {
                panic!("a model, got {model:?}");
            };
            assert_eq!(model.rev, rev);
        }
        // Asked for, too; and a second view of the stuck plugin's queue
        // does not get in the way either.
        views.ask("test.stuck", "probe", 2);
        views.ask("test.free", "probe", 9);
        let asked = loop {
            if let EngineNotice::PluginView {
                plugin,
                request,
                model,
                ..
            } = next(&mut rx).await
            {
                break (plugin, request, model);
            }
        };
        assert_eq!((asked.0.as_str(), asked.1), ("test.free", Some(9)));
        assert!(matches!(asked.2, ViewUpdate::Model(_)));
        // The stuck one is still in its call, and says so once overdue,
        // for itself only.
        assert!(views.shared.lock().busy());
        for w in &mut views.shared.lock().workers {
            if let Some(r) = w.running.as_mut() {
                r.started = Instant::now().checked_sub(WAITING_AFTER).unwrap();
            }
        }
        let (plugin, _, model) = next_view(&mut rx).await;
        assert_eq!(
            (plugin.as_str(), model),
            ("test.stuck", ViewUpdate::Waiting)
        );
        free.bump(6);
        let (plugin, _, model) = next_view(&mut rx).await;
        assert_eq!(plugin, "test.free");
        assert!(matches!(model, ViewUpdate::Model(m) if m.rev == 6));
        stuck.set_blocked(false);
    }

    /// A plugin whose `register` does not return until it is released;
    /// then it registers a probe view.
    struct SlowToRegister {
        probe: Arc<Probe>,
        /// `(entered, released)`.
        gate: Arc<(StdMutex<(bool, bool)>, Condvar)>,
    }

    impl Plugin for SlowToRegister {
        fn meta(&self) -> PluginMeta {
            PluginMeta {
                id: "test.late".to_owned(),
                name: "Late".to_owned(),
                version: "1".to_owned(),
                api_version: API_VERSION,
                description: String::new(),
            }
        }

        fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
            let (lock, cv) = &*self.gate;
            let mut gate = lock.lock().unwrap();
            gate.0 = true;
            cv.notify_all();
            while !gate.1 {
                gate = cv.wait(gate).unwrap();
            }
            drop(gate);
            let n = registrar.view(Arc::new(ProbeView(self.probe.clone())))?;
            *self.probe.notifier.lock().unwrap() = Some(n);
            Ok(())
        }
    }

    /// QA-2553: a load holds the plugin host while the plugin's
    /// `register` runs. A `register` that does not return holds neither
    /// the set of views nor any other plugin's models: the coordinator
    /// announces from the registry and settles with the host once it is
    /// free again, without being asked.
    #[tokio::test]
    async fn a_plugin_stuck_in_register_does_not_stop_the_other_plugins_views() {
        let slot = PluginsSlot::new(None);
        let free = probe_as(&slot, "test.free");
        let (ui, mut rx) = notice::channel(64);
        let views = spawn(&slot, ui);
        views.refresh();
        assert_eq!(next_views(&mut rx).await.views.len(), 1);

        // A load that sits in `register`, under the host's mutex.
        let gate = Arc::new((StdMutex::new((false, false)), Condvar::new()));
        let late = Arc::new(Probe::default());
        let plugin = Arc::new(SlowToRegister {
            probe: late.clone(),
            gate: gate.clone(),
        });
        let host = slot.host();
        let loading = std::thread::spawn(move || host.lock().unwrap().load(plugin).map(|_| ()));
        {
            let (lock, cv) = &*gate;
            let (entered, timeout) = cv
                .wait_timeout_while(lock.lock().unwrap(), WAIT, |g| !g.0)
                .unwrap();
            assert!(!timeout.timed_out() && entered.0, "register never ran");
        }
        assert!(
            matches!(slot.host().try_lock(), Err(TryLockError::WouldBlock)),
            "the load holds the host"
        );

        // An announcement is due while the host is held: the coordinator
        // does not wait there, so the other plugin's models still go out.
        views.refresh();
        for rev in [3, 4] {
            free.bump(rev);
            let (plugin, _, model) = next_view(&mut rx).await;
            assert_eq!(plugin, "test.free");
            assert!(matches!(model, ViewUpdate::Model(m) if m.rev == rev));
        }
        // And the set of views still follows what happens: the other
        // plugin's view fails, and is announced as faulted.
        free.panic.store(true, Ordering::SeqCst);
        free.bump(5);
        let set = next_views(&mut rx).await;
        assert_eq!(set.views.len(), 1, "{set:?}");
        assert_eq!(set.views[0].plugin, "test.free");
        assert!(set.views[0].fault.is_some(), "{set:?}");
        assert!(views.shared.lock().retry, "the host is asked again later");

        // `register` returns: with nobody asking, the coordinator settles
        // with the host and announces the new plugin's view and the
        // fault's own text.
        {
            let (lock, cv) = &*gate;
            lock.lock().unwrap().1 = true;
            cv.notify_all();
        }
        loading.join().unwrap().unwrap();
        let deadline = Instant::now() + WAIT;
        loop {
            let set = next_views(&mut rx).await;
            let late_view = set.views.iter().any(|v| v.plugin == "test.late");
            let settled = set.views.iter().any(|v| {
                v.plugin == "test.free" && v.fault.as_deref() == Some("probe view exploded")
            });
            if late_view && settled {
                break;
            }
            assert!(Instant::now() < deadline, "never settled: {set:?}");
        }
        assert!(!views.shared.lock().retry);
    }

    /// QA-2533 (a): the set of views never waits behind a provider call.
    /// Disabling or unloading a plugin whose provider is stuck removes its
    /// views at once, its worker is abandoned (the late answer is thrown
    /// away), and the plugin gets a new worker when it comes back.
    #[tokio::test]
    async fn disabling_or_unloading_a_stuck_plugin_removes_its_views() {
        let slot = PluginsSlot::new(None);
        let stuck = probe_as(&slot, "test.stuck");
        let _free = probe_as(&slot, "test.free");
        let (ui, mut rx) = notice::channel(64);
        let views = spawn(&slot, ui);
        views.refresh();
        assert_eq!(next_views(&mut rx).await.views.len(), 2);
        stuck.set_blocked(true);
        views.ask("test.stuck", "probe", 1);
        in_a_call(&views).await;

        // Another plugin's change is announced while the call runs.
        slot.host().lock().unwrap().disable("test.free");
        slot.changed();
        let set = next_views(&mut rx).await;
        assert_eq!(set.views.len(), 1, "{set:?}");
        assert_eq!(set.views[0].plugin, "test.stuck");

        // So is the stuck plugin's own.
        slot.host().lock().unwrap().disable("test.stuck");
        slot.changed();
        assert!(next_views(&mut rx).await.views.is_empty());
        // Its worker is gone from the books though its thread is still in
        // the call.
        assert!(!views.shared.lock().busy());
        assert!(views.shared.lock().workers.is_empty());
        assert_eq!(views.shared.threads.load(Ordering::SeqCst), 1);

        // Back again: a new worker answers; the old call's answer, when
        // it comes, is nobody's.
        slot.host().lock().unwrap().enable("test.stuck").unwrap();
        slot.changed();
        assert_eq!(next_views(&mut rx).await.views.len(), 1);
        stuck.rev.store(7, Ordering::SeqCst);
        stuck.set_blocked(false);
        views.ask("test.stuck", "probe", 2);
        let (plugin, _, model) = next_view(&mut rx).await;
        assert_eq!(plugin, "test.stuck");
        assert!(matches!(model, ViewUpdate::Model(m) if m.rev == 7));
        quiet(&mut rx).await;

        // Unloading while stuck: the same.
        stuck.set_blocked(true);
        views.ask("test.stuck", "probe", 3);
        in_a_call(&views).await;
        slot.host().lock().unwrap().unload("test.stuck");
        slot.changed();
        assert!(next_views(&mut rx).await.views.is_empty());
        assert!(views.shared.lock().workers.is_empty());
        stuck.set_blocked(false);
        no_worker_threads(&views.shared.threads).await;
        quiet(&mut rx).await;
    }

    /// A request for a plugin that has no such view costs no thread.
    #[tokio::test]
    async fn a_worker_for_a_plugin_without_views_ends() {
        let slot = PluginsSlot::new(None);
        let (ui, mut rx) = notice::channel(8);
        let views = spawn(&slot, ui);
        for n in 0..40 {
            views.ask(&format!("ghost-{n}"), "v", n);
        }
        // The thread count is also zero before the coordinator has started
        // the first worker, so wait until every worker entry is gone too.
        let mut ended = false;
        for _ in 0..crate::testkit::engine::polls(10) {
            let no_entries = views.shared.lock().workers.is_empty();
            if no_entries && views.shared.threads.load(Ordering::SeqCst) == 0 {
                ended = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(ended, "worker entries or threads are left");
        quiet(&mut rx).await;
    }

    /// QA-2533: shutting down does not wait for a stuck provider. The
    /// service is freed while the call still runs, and a runtime that held
    /// it can be dropped.
    #[test]
    fn shutdown_does_not_wait_for_a_stuck_provider() {
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let stuck = Arc::new(StdMutex::new(None::<Arc<Probe>>));
        let keep = Arc::clone(&stuck);
        let runner = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            let (shared, threads) = rt.block_on(async {
                let slot = PluginsSlot::new(None);
                let probe = probe_as(&slot, "test.stuck");
                *keep.lock().unwrap() = Some(Arc::clone(&probe));
                let (ui, _rx) = notice::channel(8);
                let views = spawn(&slot, ui);
                probe.set_blocked(true);
                views.ask("test.stuck", "probe", 1);
                in_a_call(&views).await;
                let shared = Arc::downgrade(&views.shared);
                let threads = Arc::clone(&views.shared.threads);
                drop(views);
                for _ in 0..crate::testkit::engine::polls(10) {
                    if shared.strong_count() == 0 {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                (shared, threads)
            });
            drop(rt);
            done_tx
                .send((shared.strong_count(), threads.load(Ordering::SeqCst)))
                .unwrap();
        });
        let (strong, threads) = done_rx
            .recv_timeout(Duration::from_secs(20))
            .expect("shutdown finished while the provider was stuck");
        assert_eq!(strong, 0, "the service is freed");
        assert_eq!(threads, 1, "only the stuck thread is left");
        runner.join().unwrap();
        // Let the stuck thread go.
        let probe = stuck.lock().unwrap().take().unwrap();
        probe.set_blocked(false);
    }

    #[tokio::test]
    async fn dropping_the_service_stops_its_thread() {
        let slot = PluginsSlot::new(None);
        let (ui, _rx) = notice::channel(4);
        let views = spawn(&slot, ui);
        let shared = Arc::downgrade(&views.shared);
        drop(views);
        for _ in 0..crate::testkit::engine::polls(10) {
            if shared.strong_count() == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the view thread or its forwarder is still alive");
    }

    // ---- events and effects (TV4) ------------------------------------------

    /// The next notice about an event's answer: effects, a refusal, or a
    /// view's state. Everything else is skipped.
    async fn next_answer(rx: &mut Receiver<EngineNotice>) -> EngineNotice {
        loop {
            let n = next(rx).await;
            if matches!(
                n,
                EngineNotice::PluginViewEffects { .. }
                    | EngineNotice::PluginViewDropped { .. }
                    | EngineNotice::PluginView { .. }
            ) {
                return n;
            }
        }
    }

    /// Waits until the probe was handed `n` events.
    async fn handed(probe: &Probe, n: usize) {
        for _ in 0..crate::testkit::engine::polls(2) {
            if probe.events.lock().unwrap().len() >= n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        panic!("the probe was handed {:?}, not {n} events", probe.seen());
    }

    /// Waits until the plugin's worker has nothing running and nothing
    /// queued.
    async fn settled(views: &ViewsSlot) {
        for _ in 0..crate::testkit::engine::polls(2) {
            let idle = {
                let st = views.shared.lock();
                !st.busy() && st.queued() == 0
            };
            if idle {
                return;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        panic!("the workers did not settle");
    }

    /// A service with the probe plugin loaded and its view announced.
    async fn with_probe(
        capacity: usize,
    ) -> (PluginsSlot, Arc<Probe>, ViewsSlot, Receiver<EngineNotice>) {
        let slot = PluginsSlot::new(None);
        let probe = probe(&slot);
        let (ui, mut rx) = notice::channel(capacity);
        let views = spawn(&slot, ui);
        views.refresh();
        assert_eq!(next_views(&mut rx).await.views.len(), 1);
        (slot, probe, views, rx)
    }

    #[tokio::test]
    async fn an_event_is_answered_with_a_model_and_delivered_effects() {
        let (_slot, probe, views, mut rx) = with_probe(64).await;
        views.tell("test.probe", "probe", invoke("run"), 5);
        let mut effects = None;
        let mut model = None;
        while effects.is_none() || model.is_none() {
            match next_answer(&mut rx).await {
                EngineNotice::PluginViewEffects {
                    plugin,
                    view,
                    request,
                    effects: e,
                } => {
                    assert_eq!((plugin.as_str(), view.as_str()), ("test.probe", "probe"));
                    assert_eq!(request, Some(5));
                    effects = Some(e);
                }
                EngineNotice::PluginView {
                    model: ViewUpdate::Model(m),
                    request,
                    ..
                } => {
                    assert_eq!(request, Some(5));
                    model = Some(m);
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        // Clamped in core before they left the engine: eight of twelve.
        let effects = effects.unwrap();
        assert_eq!(effects.len(), MAX_EFFECTS);
        assert!(matches!(&effects[0], ViewEffect::Notify(t) if t.ends_with("#0")));
        assert_eq!(model.unwrap().rev, 1);
        assert_eq!(probe.seen(), [invoke("run")]);

        // Moving the selection: the model follows, effects never do.
        views.tell("test.probe", "probe", select(3), 6);
        match next_answer(&mut rx).await {
            EngineNotice::PluginView {
                model: ViewUpdate::Model(m),
                ..
            } => assert_eq!(m.rev, 2),
            other => panic!("unexpected {other:?}"),
        }
        // Showing and leaving the tab reach the plugin too.
        views.tell("test.probe", "probe", ViewEvent::Opened, 7);
        views.tell("test.probe", "probe", ViewEvent::Closed, 8);
        handed(&probe, 4).await;
        settled(&views).await;
        // An action id that is not one, a view id that is not one and a
        // view nobody has: the plugin hears nothing.
        views.tell("test.probe", "probe", invoke("app.quit"), 9);
        views.tell("test.probe", "Not An Id", invoke("run"), 10);
        views.tell("test.probe", "nope", invoke("run"), 11);
        settled(&views).await;
        assert_eq!(
            probe.seen(),
            [
                invoke("run"),
                select(3),
                ViewEvent::Opened,
                ViewEvent::Closed
            ]
        );
        // No effect notice came for any of them.
        while let Ok(n) = rx.try_recv() {
            assert!(
                !matches!(n, EngineNotice::PluginViewEffects { .. }),
                "{n:?}"
            );
        }
    }

    #[tokio::test]
    async fn selections_are_coalesced_while_the_plugin_is_busy() {
        let (_slot, probe, views, _rx) = with_probe(64).await;
        probe.set_blocked(true);
        views.tell("test.probe", "probe", select(1), 1);
        // The worker is inside the first call now.
        handed(&probe, 1).await;
        for row in 2..=50 {
            views.tell("test.probe", "probe", select(row), row as u64);
        }
        // Forty-nine selections, one waiting: the newest.
        assert_eq!(views.shared.lock().queued(), 1);
        // A selection never jumps over something the user asked for.
        views.tell("test.probe", "probe", invoke("run"), 60);
        views.tell("test.probe", "probe", select(70), 61);
        views.tell("test.probe", "probe", select(71), 62);
        assert_eq!(views.shared.lock().queued(), 3);
        probe.set_blocked(false);
        handed(&probe, 4).await;
        settled(&views).await;
        assert_eq!(
            probe.seen(),
            [select(1), select(50), invoke("run"), select(71)]
        );
    }

    #[tokio::test]
    async fn a_full_queue_refuses_what_the_user_asked_for_and_says_so() {
        let (_slot, probe, views, mut rx) = with_probe(64).await;
        probe.silent.store(true, Ordering::SeqCst);
        probe.set_blocked(true);
        views.tell("test.probe", "probe", invoke("first"), 1);
        handed(&probe, 1).await;
        for n in 0..MAX_QUEUED_EVENTS {
            views.tell("test.probe", "probe", invoke("queued"), 100 + n as u64);
        }
        assert_eq!(views.shared.lock().queued(), MAX_QUEUED_EVENTS);
        // One more action, and an activation: refused, each with its id.
        views.tell("test.probe", "probe", invoke("late"), 200);
        views.tell(
            "test.probe",
            "probe",
            ViewEvent::Activate { pane: 0, row: 2 },
            201,
        );
        for want in [200, 201] {
            match next_answer(&mut rx).await {
                EngineNotice::PluginViewDropped {
                    plugin,
                    view,
                    request,
                } => {
                    assert_eq!((plugin.as_str(), view.as_str()), ("test.probe", "probe"));
                    assert_eq!(request, want);
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        // A selection and a tab switch that do not fit are dropped without
        // a word: the next selection says where the user is.
        views.tell("test.probe", "probe", select(4), 202);
        views.tell("test.probe", "probe", ViewEvent::Opened, 203);
        assert_eq!(views.shared.lock().queued(), MAX_QUEUED_EVENTS);
        // A model request still fits: the cap is on events.
        views.ask("test.probe", "probe", 204);
        assert_eq!(views.shared.lock().queued(), MAX_QUEUED_EVENTS + 1);

        probe.set_blocked(false);
        handed(&probe, 1 + MAX_QUEUED_EVENTS).await;
        settled(&views).await;
        let seen = probe.seen();
        assert_eq!(seen.len(), 1 + MAX_QUEUED_EVENTS);
        assert!(!seen.contains(&invoke("late")));
        // Nothing else was refused.
        while let Ok(n) = rx.try_recv() {
            assert!(
                !matches!(n, EngineNotice::PluginViewDropped { .. }),
                "{n:?}"
            );
        }
        // There is room again.
        views.tell("test.probe", "probe", invoke("after"), 300);
        handed(&probe, 2 + MAX_QUEUED_EVENTS).await;
    }

    #[tokio::test]
    async fn a_stuck_plugin_does_not_hold_another_plugins_events() {
        let slot = PluginsSlot::new(None);
        let stuck = probe_as(&slot, "test.stuck");
        let free = probe_as(&slot, "test.free");
        let (ui, mut rx) = notice::channel(64);
        let views = spawn(&slot, ui);
        views.refresh();
        assert_eq!(next_views(&mut rx).await.views.len(), 2);
        stuck.set_blocked(true);
        views.tell("test.stuck", "probe", invoke("run"), 1);
        handed(&stuck, 1).await;

        for n in 0..3u64 {
            views.tell("test.free", "probe", invoke("run"), 10 + n);
            let mut got = false;
            while !got {
                match next_answer(&mut rx).await {
                    EngineNotice::PluginViewEffects {
                        plugin, request, ..
                    } => {
                        assert_eq!(plugin, "test.free");
                        assert_eq!(request, Some(10 + n));
                        got = true;
                    }
                    EngineNotice::PluginView { plugin, .. } => assert_eq!(plugin, "test.free"),
                    other => panic!("unexpected {other:?}"),
                }
            }
        }
        assert_eq!(free.seen().len(), 3);
        // The stuck one is still in its call.
        assert_eq!(stuck.seen().len(), 1);
        assert!(views.shared.lock().busy());
        stuck.set_blocked(false);
    }

    #[tokio::test]
    async fn an_answer_for_a_view_that_is_gone_is_dropped() {
        let (slot, probe, views, mut rx) = with_probe(64).await;
        probe.set_blocked(true);
        views.tell("test.probe", "probe", invoke("run"), 1);
        handed(&probe, 1).await;
        // The plugin is disabled while its handler runs.
        slot.host().lock().unwrap().disable("test.probe");
        slot.changed();
        assert!(next_views(&mut rx).await.views.is_empty());
        probe.set_blocked(false);
        no_worker_threads(&views.shared.threads).await;
        // The handler returned twelve notices and a model: none of it
        // reaches the UI.
        quiet(&mut rx).await;

        // Enabled again, it answers again.
        slot.host().lock().unwrap().enable("test.probe").unwrap();
        slot.changed();
        assert_eq!(next_views(&mut rx).await.views.len(), 1);
        views.tell("test.probe", "probe", invoke("again"), 2);
        let mut got = false;
        while !got {
            if let EngineNotice::PluginViewEffects { request, .. } = next_answer(&mut rx).await {
                assert_eq!(request, Some(2));
                got = true;
            }
        }
    }

    /// A worker's answer is checked against the set the UI knows: effects
    /// for a view that is not in it (never announced, or faulted) are not
    /// sent.
    #[tokio::test]
    async fn effects_are_not_sent_for_a_view_the_ui_does_not_know() {
        let slot = PluginsSlot::new(None);
        let probe = probe(&slot);
        let (ui, mut rx) = notice::channel(64);
        let views = spawn(&slot, ui);
        // Nothing was announced yet: the UI has no tab that could have
        // sent this.
        views.tell("test.probe", "probe", invoke("run"), 1);
        handed(&probe, 1).await;
        match next_answer(&mut rx).await {
            EngineNotice::PluginView {
                model: ViewUpdate::Model(_),
                ..
            } => {}
            other => panic!("unexpected {other:?}"),
        }
        quiet(&mut rx).await;
    }

    #[tokio::test]
    async fn a_panic_in_an_event_handler_is_a_fault_not_a_crash() {
        let slot = PluginsSlot::new(None);
        crate::engine::plugins::load_samples_for_test(&slot);
        let probe = probe(&slot);
        let (ui, mut rx) = notice::channel(64);
        let views = spawn(&slot, ui);
        views.refresh();
        assert_eq!(next_views(&mut rx).await.views.len(), 2);
        probe.panic_event.store(true, Ordering::SeqCst);
        views.tell("test.probe", "probe", invoke("run"), 7);
        let mut failed = None;
        let mut set = None;
        while failed.is_none() || set.is_none() {
            match next(&mut rx).await {
                EngineNotice::PluginView {
                    plugin,
                    model: ViewUpdate::Failed(msg),
                    request,
                    ..
                } => failed = Some((plugin, msg, request)),
                EngineNotice::PluginViews(u) => set = Some(*u),
                EngineNotice::PluginsChanged(_) => {}
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(
            failed.unwrap(),
            (
                "test.probe".to_owned(),
                "probe event exploded".to_owned(),
                Some(7)
            )
        );
        let set = set.unwrap();
        let fault = |id: &str| {
            set.views
                .iter()
                .find(|v| v.plugin == id)
                .and_then(|v| v.fault.clone())
        };
        assert_eq!(fault("test.probe").as_deref(), Some("probe event exploded"));
        assert_eq!(fault("hexe.demo"), None);
        // The faulted plugin hears nothing more; the healthy one answers.
        views.tell("test.probe", "probe", invoke("again"), 8);
        views.tell(
            "hexe.demo",
            "hosts",
            ViewEvent::Select { pane: 0, row: 0 },
            9,
        );
        let (plugin, _, model) = next_view(&mut rx).await;
        assert_eq!(plugin, "hexe.demo");
        assert!(matches!(model, ViewUpdate::Model(_)));
        assert_eq!(probe.seen().len(), 1);
    }

    #[tokio::test]
    async fn a_slow_event_shows_as_waiting_and_a_model_ends_it() {
        let (_slot, probe, views, mut rx) = with_probe(64).await;
        // The handler answers without a model: only a model ends the wait
        // on screen, so one is fetched.
        probe.silent.store(true, Ordering::SeqCst);
        probe.set_blocked(true);
        views.tell("test.probe", "probe", invoke("slow"), 1);
        handed(&probe, 1).await;
        in_a_call(&views).await;
        for w in &mut views.shared.lock().workers {
            if let Some(r) = w.running.as_mut() {
                r.started = Instant::now().checked_sub(WAITING_AFTER).unwrap();
            }
        }
        let (plugin, view, model) = next_view(&mut rx).await;
        assert_eq!((plugin.as_str(), view.as_str()), ("test.probe", "probe"));
        assert_eq!(model, ViewUpdate::Waiting);

        probe.rev.store(9, Ordering::SeqCst);
        probe.set_blocked(false);
        let mut effects = false;
        let mut model = None;
        while !effects || model.is_none() {
            match next_answer(&mut rx).await {
                EngineNotice::PluginViewEffects { request, .. } => {
                    assert_eq!(request, Some(1));
                    effects = true;
                }
                EngineNotice::PluginView {
                    model: ViewUpdate::Model(m),
                    ..
                } => model = Some(m),
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(model.unwrap().rev, 9);
        settled(&views).await;
        // The worker is no longer overdue: the next silent answer fetches
        // nothing.
        views.tell("test.probe", "probe", invoke("quick"), 2);
        match next_answer(&mut rx).await {
            EngineNotice::PluginViewEffects { request, .. } => assert_eq!(request, Some(2)),
            other => panic!("unexpected {other:?}"),
        }
        settled(&views).await;
        quiet(&mut rx).await;
    }

    #[test]
    fn the_event_queue_keeps_order_and_its_bound() {
        let event = |e: ViewEvent, view: &str| Job {
            plugin: "p".to_owned(),
            view: ViewId::new(view).unwrap(),
            request: None,
            ask: Ask::Event(e),
        };
        let mut st = State::default();
        // Selections of two views coalesce apart.
        assert!(st.enqueue_event(event(select(1), "a")));
        assert!(st.enqueue_event(event(select(2), "b")));
        assert!(st.enqueue_event(event(select(3), "a")));
        assert!(st.enqueue_event(event(select(4), "b")));
        let asks: Vec<Ask> = st.workers[0].jobs.iter().map(|j| j.ask.clone()).collect();
        assert_eq!(asks, [Ask::Event(select(3)), Ask::Event(select(4))]);
        // A model request of the same view is its own entry, and one
        // model request per view is enough.
        st.enqueue(Job::model("p".to_owned(), ViewId::new("a").unwrap(), None));
        st.enqueue(Job::model("p".to_owned(), ViewId::new("a").unwrap(), None));
        assert_eq!(st.queued(), 3);
        // Up to the bound; then actions are refused, selections dropped.
        let mut accepted = 0;
        for _ in 0..(MAX_QUEUED_EVENTS * 2) {
            accepted += usize::from(st.enqueue_event(event(invoke("x"), "a")));
        }
        assert_eq!(accepted, MAX_QUEUED_EVENTS - 2);
        assert!(!st.enqueue_event(event(ViewEvent::Opened, "a")));
        assert!(st.enqueue_event(event(select(9), "a")));
        assert_eq!(st.queued(), MAX_QUEUED_EVENTS + 1);
        // Another plugin has its own queue.
        let mut other = event(invoke("x"), "a");
        other.plugin = "q".to_owned();
        assert!(st.enqueue_event(other));
    }

    /// A command that counts its runs (PC3 review).
    struct Counting(AtomicU64);

    impl hexe_core::plugin::CommandProvider for Counting {
        fn commands(&self) -> Vec<hexe_core::plugin::CommandDecl> {
            vec![hexe_core::plugin::CommandDecl::new("scan", "Scan")]
        }

        fn run(&self, _id: &str, _cx: &hexe_core::plugin::MenuContext) -> ViewResponse {
            self.0.fetch_add(1, Ordering::SeqCst);
            ViewResponse::default()
        }
    }

    /// PC3 review: a run queued for a registration that was replaced (the
    /// plugin reloaded while the job waited) is never handed to the new
    /// instance; one for the current registration runs.
    #[test]
    fn a_command_asked_of_an_old_registration_never_runs_on_the_new_one() {
        let registry = PluginRegistry::new();
        let provider = Arc::new(Counting(AtomicU64::new(0)));
        let _reg = registry
            .register_command("acme.oast", provider.clone())
            .unwrap();
        let generation = registry.command_generation("acme.oast", "scan").unwrap();
        let ask = |generation| CommandAsk {
            id: "scan".to_owned(),
            cx: hexe_core::plugin::MenuContext {
                surface: hexe_core::plugin::MenuSurface::ListRow,
                selection: None,
            },
            generation,
        };
        let stale = ask(generation + 1000);
        let job = Job::command("acme.oast".to_owned(), stale.clone(), 1).unwrap();
        // No coordinator: the worker ends after the call either way.
        assert!(!run_command_job(&Weak::new(), &registry, 1, &job, &stale));
        assert_eq!(
            provider.0.load(Ordering::SeqCst),
            0,
            "stale run reached the plugin"
        );
        let fresh = ask(generation);
        let job = Job::command("acme.oast".to_owned(), fresh.clone(), 2).unwrap();
        assert!(!run_command_job(&Weak::new(), &registry, 1, &job, &fresh));
        assert_eq!(provider.0.load(Ordering::SeqCst), 1);
    }

    /// QA-2760 (the PC6 flake): a refusal landing between the read of
    /// the counter and the read of the counts is in the counts and moves
    /// the counter after them. The read is taken again, so what is said
    /// holds it and the run loop's next comparison finds nothing new.
    /// Driven by hand, no thread and no clock.
    #[test]
    fn a_refusal_landing_mid_read_is_said_once() {
        let slot = PluginsSlot::new(None);
        let _probe = probe(&slot);
        let mut shared = Shared::new(slot.registry(), slot.host());
        shared.packages = Some(slot.packages());
        let registry = slot.registry();
        let gate = move || {
            registry
                .gate("test.probe", &hexe_core::plugin::Capability::Secrets)
                .is_err()
        };
        assert!(gate());
        // The race: a second refusal after the counts were read.
        let racing = gate.clone();
        *shared.between_reads.lock().unwrap() = Some(Box::new(move || {
            assert!(racing());
        }));
        refusals(&shared);
        let st = shared.lock();
        assert_eq!(st.announce.len(), 1);
        let Some(EngineNotice::PluginRefusals(rows)) = st.announce.back() else {
            panic!("a refusal notice: {:?}", st.announce.back());
        };
        let count: u32 = rows
            .iter()
            .find(|r| r.id == "test.probe")
            .and_then(|r| r.pkg.as_deref())
            .map_or(0, |p| p.refused.iter().map(|r| r.count).sum());
        assert_eq!(count, 2, "the racing refusal is in what was said");
        // The run loop's comparison: nothing new, nothing more to say.
        assert_eq!(
            slot.registry().refusal_epoch(),
            st.refusal_epoch,
            "said twice"
        );
        drop(st);
        // A new refusal is still said.
        assert!(gate());
        assert_ne!(slot.registry().refusal_epoch(), shared.lock().refusal_epoch);
        refusals(&shared);
        assert_eq!(shared.lock().announce.len(), 2);
    }

    /// QA-2763 (ST0 fix round): counts that change twice between two looks
    /// are said once, in their latest state, and the run loop then finds
    /// nothing new.
    #[test]
    fn counts_that_change_twice_between_looks_are_said_once_as_they_are() {
        let slot = PluginsSlot::new(None);
        let _probe = probe(&slot);
        let mut shared = Shared::new(slot.registry(), slot.host());
        shared.packages = Some(slot.packages());
        let gate = || {
            slot.registry()
                .gate("test.probe", &hexe_core::plugin::Capability::Secrets)
                .is_err()
        };
        // Two refusals land before the coordinator looks.
        assert!(gate());
        assert!(gate());
        refusals(&shared);
        let st = shared.lock();
        assert_eq!(st.announce.len(), 1, "said once");
        let Some(EngineNotice::PluginRefusals(rows)) = st.announce.back() else {
            panic!("a refusal notice: {:?}", st.announce.back());
        };
        let count: u32 = rows
            .iter()
            .find(|r| r.id == "test.probe")
            .and_then(|r| r.pkg.as_deref())
            .map_or(0, |p| p.refused.iter().map(|r| r.count).sum());
        assert_eq!(count, 2, "the latest counts");
        assert_eq!(
            slot.registry().refusal_epoch(),
            st.refusal_epoch,
            "the run loop finds nothing new"
        );
    }

    /// QA-2763: a reload clears a plugin's refusals without moving the
    /// counter (and the UI's rows go to 0 with the reload's rows); the same
    /// refusal again after it must still be said, though its counts equal
    /// the ones said before the reload.
    #[test]
    fn a_refusal_after_a_reload_is_said_though_the_counts_repeat() {
        let slot = PluginsSlot::new(None);
        let _probe = probe(&slot);
        let mut shared = Shared::new(slot.registry(), slot.host());
        shared.packages = Some(slot.packages());
        let gate = || {
            slot.registry()
                .gate("test.probe", &hexe_core::plugin::Capability::Secrets)
                .is_err()
        };
        assert!(gate());
        refusals(&shared);
        assert_eq!(shared.lock().announce.len(), 1);
        // The reload: unloaded and loaded again, its refusals start over.
        assert!(slot.host().lock().unwrap().unload("test.probe"));
        let _again = probe(&slot);
        assert!(gate());
        assert_ne!(
            slot.registry().refusal_epoch(),
            shared.lock().refusal_epoch,
            "the run loop looks again"
        );
        refusals(&shared);
        let st = shared.lock();
        assert_eq!(
            st.announce.len(),
            2,
            "the refusal after the reload was not said"
        );
        let Some(EngineNotice::PluginRefusals(rows)) = st.announce.back() else {
            panic!("a refusal notice: {:?}", st.announce.back());
        };
        let count: u32 = rows
            .iter()
            .find(|r| r.id == "test.probe")
            .and_then(|r| r.pkg.as_deref())
            .map_or(0, |p| p.refused.iter().map(|r| r.count).sum());
        assert_eq!(count, 1);
    }

    /// QA-2732: a refusal recorded while a plugin runs (a hook reading a
    /// secret it does not hold) reaches the UI unasked, with the count,
    /// within the poll; no grant, revoke or list request is needed.
    #[tokio::test]
    async fn a_refusal_is_said_without_being_asked() {
        let slot = PluginsSlot::new(None);
        let _probe = probe(&slot);
        let (ui, mut rx) = notice::channel(64);
        let _views = spawn(&slot, ui);
        // As a hook would: the gate refuses and counts, three times.
        for _ in 0..3 {
            assert!(slot
                .registry()
                .gate("test.probe", &hexe_core::plugin::Capability::Secrets)
                .is_err());
        }
        // The poll may land between two of them: the counts only grow,
        // and the last one says all three.
        let total = |rows: &[PluginRow]| -> u32 {
            rows.iter()
                .find(|r| r.id == "test.probe")
                .and_then(|r| r.pkg.as_deref())
                .map_or(0, |p| p.refused.iter().map(|r| r.count).sum())
        };
        let mut last = 0;
        while last < 3 {
            if let EngineNotice::PluginRefusals(rows) = next(&mut rx).await {
                let now = total(&rows);
                assert!(now > last, "a notice with no news: {rows:?}");
                last = now;
            }
        }
        assert_eq!(last, 3);
        // Nothing new: nothing more is said.
        loop {
            match tokio::time::timeout(Duration::from_millis(1200), rx.recv()).await {
                Err(_) | Ok(None) => break,
                Ok(Some(EngineNotice::PluginRefusals(r))) => panic!("said twice: {r:?}"),
                Ok(Some(_)) => {}
            }
        }
    }
}
