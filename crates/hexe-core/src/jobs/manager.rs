//! [`JobManager`]: queue, limits, process lifecycle and persistence.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use tokio::sync::{broadcast, Notify};
use tokio::time::Instant;

use super::blob;
use super::model::{
    redact_bytes, redact_cut_tail, redact_str, to_micros, JobEvent, JobId, JobImport, JobRecord,
    JobRequest, JobScope, JobState, JobSummary, LiveRecorder, OutputLine, OutputPage,
    RecorderFactory, Redaction, StoredSpec, Stream, OUTPUT_FILE,
};
use super::progress::{parse_progress, JobLive, LIVE_INTERVAL};
use super::scrollback::Scrollback;
use crate::assets::{AssetStore, FinishedJob, StoredBlob};
use crate::net::SendWatch;
use crate::tools::{
    CommandSpec, Decision, Discovery, OutputSource, RunCanceller, SpawnOptions, TargetPolicy,
    ToolEvent, ToolRunner, DEFAULT_CAPTURE_LIMIT, PROXY_ENV_VARS,
};

/// Capacity of the [`JobEvent`] broadcast. A subscriber that falls this
/// far behind gets `Lagged` and should re-list ([`JobManager::list`]).
pub const EVENT_CAPACITY: usize = 4096;
/// Most lines one [`JobEvent::Output`] carries.
const BATCH_LINES: usize = 256;
/// Finished jobs kept in memory (with their scrollback) for the session.
const RECENT_FINISHED: usize = 64;

/// `[jobs]` settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobsConfig {
    /// Jobs running at once, over all hosts (`max_concurrent`, ≥ 1).
    pub max_concurrent: usize,
    /// Jobs running at once against one host (`per_host_concurrent`, ≥ 1).
    pub per_host_concurrent: usize,
    /// Least time between two job starts against one host.
    pub per_host_min_interval: Duration,
    /// Kill a job after this long (`timeout_secs`; `None`: never). A job's
    /// own [`super::JobMeta::timeout`] wins.
    pub timeout: Option<Duration>,
    /// Time between `SIGTERM` and `SIGKILL` on cancel.
    pub kill_grace: Duration,
    /// Output lines kept in memory per job (the live pane's scrollback).
    pub scrollback_lines: usize,
    /// Most raw output stored per job (bytes, before compression).
    pub output_cap: usize,
    /// Most transcript (output lines) stored per job (bytes).
    pub transcript_cap: usize,
    /// Where job directories are created (`None`: the system temp dir).
    pub temp_dir: Option<PathBuf>,
}

impl Default for JobsConfig {
    fn default() -> Self {
        Self {
            max_concurrent: 4,
            per_host_concurrent: 1,
            per_host_min_interval: Duration::ZERO,
            timeout: Some(Duration::from_secs(3600)),
            kill_grace: crate::tools::DEFAULT_KILL_GRACE,
            scrollback_lines: 5000,
            output_cap: DEFAULT_CAPTURE_LIMIT,
            transcript_cap: 8 * 1024 * 1024,
            temp_dir: None,
        }
    }
}

/// Why a jobs call failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum JobError {
    /// The scope verdict does not allow the run (denied, or not confirmed).
    /// Worded for a toast: no verdict names reach the screen (UX jobs §9).
    #[error("{}", not_permitted_text(*.0))]
    NotPermitted(Decision),
    /// Scope changed between the confirmation and the submit.
    #[error("scope changed · review it again")]
    ScopeChanged {
        /// The verdict the user saw.
        vetted: Decision,
        /// The verdict now.
        now: Decision,
    },
    /// The command cannot run as given.
    #[error("invalid command: {0}")]
    InvalidCommand(String),
    /// The project's job store failed.
    #[error("job store: {0}")]
    Store(String),
    /// No such job.
    #[error("no job {0}")]
    NotFound(JobId),
    /// The job's command was not kept (it carried secrets).
    #[error("job {0} cannot be re-run: its command was not kept")]
    NotRerunnable(JobId),
    /// The manager is shutting down.
    #[error("jobs are shutting down")]
    ShuttingDown,
    /// The job ran with a credential (or a session), whose secret HEXE does
    /// not keep after a run (QA-2355): a re-run must read it again through
    /// the action, which refuses a deleted, renamed or unreadable one.
    #[error(
        "job {id} used credential «cred:{label}», whose secret is not kept after a run · run its action again from the Map or Services (HEXE reads the keychain then)"
    )]
    SecretNotKept {
        /// The job.
        id: JobId,
        /// The credential's label (`session` for a session template).
        label: String,
    },
}

/// Plain words for [`JobError::NotPermitted`].
fn not_permitted_text(d: Decision) -> &'static str {
    match d {
        Decision::Denied => "target excluded from scope",
        Decision::NeedsConfirmation => "target not in scope and not confirmed",
        Decision::Allowed => "run not permitted",
    }
}

/// Runs jobs on tokio with global and per-host limits; persists every job
/// to the project's [`AssetStore`]. Cheap to clone.
#[derive(Clone)]
pub struct JobManager {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for JobManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobManager")
            .field("config", &self.inner.config)
            .finish_non_exhaustive()
    }
}

struct Inner {
    config: JobsConfig,
    store: Option<AssetStore>,
    runner: ToolRunner,
    events: broadcast::Sender<JobEvent>,
    state: Mutex<State>,
    next_id: AtomicI64,
    /// Signalled whenever a running job completes (shutdown waits on it).
    idle: Notify,
    /// The live target scope, re-checked just before a queued job starts
    /// (QA-530): a host excluded while the job waited in the queue must not
    /// run. `None` in tests and sessions without a scope (every job runs).
    scope: Mutex<Option<Arc<dyn TargetPolicy>>>,
    /// Starts the private recorder for a live ffuf run (L11b). `None` in
    /// tests and sessions without one: a job that asked for live recording
    /// then fails cleanly before it spawns.
    recorder_factory: Mutex<Option<Arc<dyn RecorderFactory>>>,
    /// Told what each tool was given ([`JobManager::watch_given`]).
    given: Mutex<SendWatch>,
}

#[derive(Default)]
struct State {
    live: HashMap<JobId, Live>,
    queue: VecDeque<JobId>,
    running: usize,
    hosts: HashMap<String, HostSlot>,
    finished: VecDeque<JobId>,
    closed: bool,
    /// A wake-up for the per-host interval is armed for this instant.
    wake_at: Option<Instant>,
    /// Stores of jobs that never started, still writing (shutdown waits).
    stores: Vec<tokio::task::JoinHandle<()>>,
    /// Secret files of this manager's running jobs (S6), for
    /// [`JobManager::wipe_secret_files`].
    secret_files: HashSet<PathBuf>,
}

#[derive(Debug, Default)]
struct HostSlot {
    running: usize,
    last_start: Option<Instant>,
}

struct Live {
    request: JobRequest,
    summary: JobSummary,
    scrollback: Scrollback,
    canceller: Option<RunCanceller>,
    cancel: bool,
    parsed: Vec<Discovery>,
}

/// How a run ended, before it is stored.
struct Outcome {
    state: JobState,
    exit_code: Option<i32>,
    signal: Option<i32>,
    timed_out: bool,
    cancelled: bool,
    error: Option<String>,
    output: Vec<u8>,
    transcript: Vec<u8>,
    parsed: Vec<Discovery>,
    truncated: bool,
}

impl Outcome {
    fn failed(error: String) -> Self {
        Self {
            state: JobState::Failed,
            exit_code: None,
            signal: None,
            timed_out: false,
            cancelled: false,
            error: Some(error),
            output: Vec::new(),
            transcript: Vec::new(),
            parsed: Vec::new(),
            truncated: false,
        }
    }

    fn cancelled() -> Self {
        Self {
            state: JobState::Cancelled,
            cancelled: true,
            error: None,
            ..Self::failed(String::new())
        }
    }
}

/// How restrictive a decision is (for "did it get stricter").
fn strictness(d: Decision) -> u8 {
    match d {
        Decision::Allowed => 0,
        Decision::NeedsConfirmation => 1,
        Decision::Denied => 2,
    }
}

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    // Poisoning means a panic mid-update; the bookkeeping is still usable.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl JobManager {
    /// A manager persisting to `store` (none: jobs live for the session
    /// only). Jobs a previous session left queued or running are marked
    /// [`JobState::Interrupted`] first. Needs a tokio runtime.
    pub async fn open(config: JobsConfig, store: Option<AssetStore>) -> Self {
        if let Some(s) = &store {
            match s.interrupt_jobs(to_micros(SystemTime::now())).await {
                Ok(0) => {}
                Ok(n) => tracing::info!(jobs = n, "jobs from the last session marked interrupted"),
                Err(e) => tracing::warn!(error = %e, "could not mark interrupted jobs"),
            }
        }
        // S6: a hexe that was killed (no Drop, no panic hook) can leave a
        // job directory with a credential file behind; sweep those first.
        let root = config.temp_dir.clone();
        let sweep = move || {
            let own = root.as_deref().map_or(0, |r| sweep_stale_job_dirs(Some(r)));
            // The system temp dir too: an older hexe made them there.
            own + sweep_stale_job_dirs(None)
        };
        match tokio::task::spawn_blocking(sweep).await {
            Ok(0) | Err(_) => {}
            Ok(n) => tracing::info!(dirs = n, "removed job directories left by a killed session"),
        }
        let runner = ToolRunner {
            capture_limit: config.output_cap.max(1),
            ..ToolRunner::default()
        };
        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        Self {
            inner: Arc::new(Inner {
                config,
                store,
                runner,
                events,
                state: Mutex::new(State::default()),
                next_id: AtomicI64::new(1),
                idle: Notify::new(),
                scope: Mutex::new(None),
                recorder_factory: Mutex::new(None),
                given: Mutex::default(),
            }),
        }
    }

    /// Installs the factory that starts a private recorder for a live ffuf
    /// run (L11b). The engine passes one holding the CA, history and the
    /// live scope; without it a job that asked for live recording fails.
    pub fn set_recorder_factory(&self, factory: Arc<dyn RecorderFactory>) {
        *self
            .inner
            .recorder_factory
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(factory);
    }

    /// Watches `policy` for the start-time scope re-check (QA-530): every
    /// job's connected hosts are checked against it again the moment it
    /// leaves the queue, so a host excluded (or an include removed) while
    /// the job waited stops it. The engine passes its live `SharedScope`;
    /// without this the manager keeps its queue-time verdict only.
    pub fn watch_scope(&self, policy: Arc<dyn TargetPolicy>) {
        *self
            .inner
            .scope
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(policy);
    }

    /// Shows `watch` the arguments, environment and small input files of
    /// every tool as it starts: what the tool then sends is not HEXE's to
    /// see, so a payload in them may have gone out at any time after.
    pub fn watch_given(&self, watch: SendWatch) {
        *self
            .inner
            .given
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = watch;
    }

    /// The settings in force.
    pub fn config(&self) -> &JobsConfig {
        &self.inner.config
    }

    /// Job events from now on (state changes and output lines).
    pub fn subscribe(&self) -> broadcast::Receiver<JobEvent> {
        self.inner.events.subscribe()
    }

    /// Queues `request`. Refused when its scope verdict does not permit a
    /// run ([`JobScope::permits`]: `Denied`, or `NeedsConfirmation`
    /// without an override) or the command is invalid. The job starts as
    /// soon as the limits allow.
    pub async fn submit(&self, mut request: JobRequest) -> Result<JobId, JobError> {
        if lock(&self.inner.state).closed {
            return Err(JobError::ShuttingDown);
        }
        if !request.meta.scope.permits() {
            return Err(JobError::NotPermitted(request.meta.scope.decision));
        }
        request
            .spec
            .validate()
            .map_err(|e| JobError::InvalidCommand(e.to_string()))?;
        unattached_credential(&request).map_err(JobError::InvalidCommand)?;
        unattached_session(&request).map_err(JobError::InvalidCommand)?;
        unsafe_secret_shape(&request).map_err(JobError::InvalidCommand)?;
        let tool = request.tool_id();
        let secret = request.carries_secrets();
        // QA-152: inline secrets are scrubbed from everything stored.
        request.redact_inline_secrets();
        let meta = &request.meta;
        let mut summary = JobSummary {
            id: JobId(0),
            action_id: meta.action_id.clone(),
            action_version: meta.action_version,
            label: meta.label.clone(),
            tool,
            target: meta.target.clone(),
            hosts: meta.hosts.clone(),
            state: JobState::Queued,
            queued: SystemTime::now(),
            started: None,
            ended: None,
            exit_code: None,
            signal: None,
            timed_out: false,
            display_command: request.display_command(),
            scope_decision: meta.scope.decision,
            scope_override: meta.scope.overridden.clone(),
            results: 0,
            truncated: false,
            error: None,
            lines: 0,
            host_id: meta.host_id,
            service_id: meta.service_id,
            rerunnable: !secret && !meta.browse,
            urls: None,
            import: None,
        };
        // RT9: a stored command knows nothing of the evidence step, the
        // private working directory or the folder listing's parser, so
        // running it again would fetch a file and drop it.
        let spec = (!secret && !meta.browse).then(|| StoredSpec::of(&request.spec));
        if let Some(o) = &meta.scope.overridden {
            // The audit trail of out-of-scope runs (also stored with the job).
            tracing::warn!(
                tool = %summary.tool,
                target = %summary.target,
                hosts = ?summary.hosts,
                by = %o.by,
                reason = %o.reason,
                "scope override: running a job against an out-of-scope target"
            );
        }
        summary.id = match &self.inner.store {
            Some(s) => s
                .insert_job(summary.clone(), request.argv_redacted(), spec)
                .await
                .map_err(|e| JobError::Store(e.to_string()))?,
            None => JobId(self.inner.next_id.fetch_add(1, Ordering::Relaxed)),
        };
        let id = summary.id;
        {
            let mut st = lock(&self.inner.state);
            if st.closed {
                drop(st);
                // Raced with shutdown: record it as cancelled.
                finish_unstarted(&self.inner, id, summary, request, Outcome::cancelled());
                return Err(JobError::ShuttingDown);
            }
            let _ = self
                .inner
                .events
                .send(JobEvent::Changed(Box::new(summary.clone())));
            st.live.insert(
                id,
                Live {
                    request,
                    summary,
                    scrollback: Scrollback::new(self.inner.config.scrollback_lines),
                    canceller: None,
                    cancel: false,
                    parsed: Vec::new(),
                },
            );
            st.queue.push_back(id);
        }
        tracing::info!(job = id.0, "job queued");
        schedule(&self.inner);
        Ok(id)
    }

    /// [`submit`](Self::submit) after checking `request` against the scope
    /// **as it is now** ([`super::vet`]): `Denied` never runs, and a
    /// verdict stricter than the one the user confirmed (an in-scope run
    /// whose host has since left scope) is refused so the user reviews it
    /// again. A verdict that became more lenient is recorded as such.
    pub async fn submit_vetted(
        &self,
        mut request: JobRequest,
        policy: &dyn crate::tools::TargetPolicy,
    ) -> Result<JobId, JobError> {
        let now = super::model::vet(&request, policy);
        let vetted = request.meta.scope.decision;
        if now == Decision::Denied {
            return Err(JobError::NotPermitted(Decision::Denied));
        }
        if strictness(now) > strictness(vetted) {
            return Err(JobError::ScopeChanged { vetted, now });
        }
        request.meta.scope.decision = now;
        if now == Decision::Allowed {
            request.meta.scope.overridden = None;
        }
        self.submit(request).await
    }

    /// Cancels job `id`: a queued job is dropped from the queue, a running
    /// one is stopped (its process group gets `SIGTERM`, then `SIGKILL`
    /// after the grace). False if it had already finished.
    pub fn cancel(&self, id: JobId) -> Result<bool, JobError> {
        let mut st = lock(&self.inner.state);
        let state = st
            .live
            .get(&id)
            .map(|l| l.summary.state)
            .ok_or(JobError::NotFound(id))?;
        match state {
            JobState::Queued => {
                st.queue.retain(|q| *q != id);
                let live = st.live.remove(&id);
                drop(st);
                if let Some(live) = live {
                    finish_unstarted(
                        &self.inner,
                        id,
                        live.summary,
                        live.request,
                        Outcome::cancelled(),
                    );
                }
                Ok(true)
            }
            JobState::Running => {
                if let Some(live) = st.live.get_mut(&id) {
                    live.cancel = true;
                    if let Some(c) = &live.canceller {
                        c.cancel();
                    }
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Jobs of this project, newest first: the `limit` newest stored ones
    /// plus every job of this session.
    pub async fn list(&self, limit: usize) -> Result<Vec<JobSummary>, JobError> {
        let mut rows = match &self.inner.store {
            Some(s) => s
                .jobs(limit)
                .await
                .map_err(|e| JobError::Store(e.to_string()))?,
            None => Vec::new(),
        };
        let st = lock(&self.inner.state);
        for row in &mut rows {
            if let Some(live) = st.live.get(&row.id) {
                *row = live_summary(live);
            }
        }
        for live in st.live.values() {
            if !rows.iter().any(|r| r.id == live.summary.id) {
                rows.push(live_summary(live));
            }
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.id));
        Ok(rows)
    }

    /// The tail of job `id`'s output: the live scrollback, or the stored
    /// transcript's last lines.
    pub async fn output(&self, id: JobId) -> Result<OutputPage, JobError> {
        if let Some(page) = lock(&self.inner.state)
            .live
            .get(&id)
            .map(|l| l.scrollback.page(0))
        {
            return Ok(page);
        }
        let record = self.stored(id).await?;
        let total = record.transcript.len() as u64;
        let keep = self.inner.config.scrollback_lines.max(1);
        let skip = record.transcript.len().saturating_sub(keep);
        Ok(OutputPage {
            lines: record.transcript.into_iter().skip(skip).collect(),
            total,
        })
    }

    /// Job `id` with its stored output and results.
    pub async fn record(&self, id: JobId) -> Result<JobRecord, JobError> {
        let live = {
            let st = lock(&self.inner.state);
            st.live.get(&id).map(|l| {
                (
                    live_summary(l),
                    l.request.argv_redacted(),
                    l.parsed.clone(),
                    l.scrollback.page(0).lines,
                    l.summary
                        .rerunnable
                        .then(|| StoredSpec::of(&l.request.spec)),
                )
            })
        };
        match live {
            // Running (or session-only): what memory holds.
            Some((summary, argv, parsed, transcript, spec))
                if !summary.state.is_finished() || self.inner.store.is_none() =>
            {
                Ok(JobRecord {
                    summary,
                    argv_redacted: argv,
                    output: Vec::new(),
                    parsed,
                    fresh: Vec::new(),
                    transcript,
                    spec,
                })
            }
            _ => self.stored(id).await,
        }
    }

    /// Job `id` with its results only: [`JobRecord::output`] and
    /// [`JobRecord::transcript`] are empty, a stored job's are not even
    /// read (up to megabytes each). For lists that show results.
    pub async fn results(&self, id: JobId) -> Result<JobRecord, JobError> {
        let running = lock(&self.inner.state)
            .live
            .get(&id)
            .is_some_and(|l| !live_summary(l).state.is_finished());
        if let Some(store) = self.inner.store.as_ref().filter(|_| !running) {
            return store
                .job_results(id)
                .await
                .map_err(|e| JobError::Store(e.to_string()))?
                .ok_or(JobError::NotFound(id));
        }
        let mut rec = self.record(id).await?;
        rec.output = Vec::new();
        rec.transcript = Vec::new();
        Ok(rec)
    }

    /// Files finished job `id`'s results into the Map again (playtest F4;
    /// done once when it ends): what is already there is found, never
    /// duplicated. `None` when the job has nothing the Map takes.
    pub async fn file_in_map(&self, id: JobId) -> Result<Option<super::MapFiled>, JobError> {
        let store = self.inner.store.as_ref().ok_or(JobError::NotFound(id))?;
        let filed = store
            .file_job_results(id)
            .await
            .map_err(|e| JobError::Store(e.to_string()))?;
        if let Some(f) = &filed {
            if let Some(live) = lock(&self.inner.state).live.get_mut(&id) {
                live.summary.import = Some(JobImport::Filed(f.clone()));
            }
        }
        Ok(filed)
    }

    async fn stored(&self, id: JobId) -> Result<JobRecord, JobError> {
        let store = self.inner.store.as_ref().ok_or(JobError::NotFound(id))?;
        let cap = self
            .inner
            .config
            .output_cap
            .max(self.inner.config.transcript_cap);
        store
            .job(id, cap)
            .await
            .map_err(|e| JobError::Store(e.to_string()))?
            .ok_or(JobError::NotFound(id))
    }

    /// The request to run job `id` again: the original (this session) or
    /// one rebuilt from the stored command. Its scope verdict is reset to
    /// `NeedsConfirmation` without an override and its parser to `None`
    /// for stored jobs: the caller re-checks scope (and sets the parser)
    /// before submitting.
    pub async fn rerun_request(&self, id: JobId) -> Result<JobRequest, JobError> {
        let unvetted = JobScope {
            decision: Decision::NeedsConfirmation,
            overridden: None,
        };
        if let Some(req) = lock(&self.inner.state)
            .live
            .get(&id)
            .map(|l| l.request.clone())
        {
            // QA-2355: a finished job's secrets were wiped (S6), so a re-run
            // of this copy would hand the tool an empty or stale secret.
            // Never: the action is run again instead, which reads the
            // keychain and refuses a credential that is gone.
            if let Some(s) = req.meta.secrets.first() {
                return Err(JobError::SecretNotKept {
                    id,
                    label: s.label.clone(),
                });
            }
            if req.meta.session.is_some() {
                return Err(JobError::SecretNotKept {
                    id,
                    label: "session".to_owned(),
                });
            }
            // A live browse job still carries its evidence step, private
            // directory and parser, so re-running it in this session is
            // safe: only the command rebuilt from the store loses them
            // (guarded below for stored jobs).
            let mut req = req;
            req.meta.scope = unvetted;
            return Ok(req);
        }
        let record = self.stored(id).await?;
        // A browse listing or download stored by an older version still
        // carries a command; it is not re-runnable either (RT9).
        if crate::rtree::browse::is_browse_action(&record.summary.action_id) {
            return Err(JobError::NotRerunnable(id));
        }
        let spec = record.spec.ok_or(JobError::NotRerunnable(id))?;
        let s = record.summary;
        let mut meta = super::JobMeta::new(s.action_id, s.label, s.target, s.hosts, unvetted);
        meta.action_version = s.action_version;
        meta.host_id = s.host_id;
        meta.service_id = s.service_id;
        Ok(JobRequest::new(spec.to_spec(), meta))
    }

    /// Jobs queued or running now.
    pub fn active(&self) -> usize {
        let st = lock(&self.inner.state);
        st.queue.len() + st.running
    }

    /// Stops taking jobs, cancels the queued and running ones and waits
    /// (at most `bound`) until the running ones are stored. True if every
    /// job finished in time; the rest are marked interrupted on the next
    /// start.
    pub async fn shutdown(&self, bound: Duration) -> bool {
        let deadline = Instant::now() + bound;
        let queued: Vec<Live> = {
            let mut st = lock(&self.inner.state);
            st.closed = true;
            let ids: Vec<JobId> = st.queue.drain(..).collect();
            for live in st.live.values_mut() {
                if live.summary.state == JobState::Running {
                    live.cancel = true;
                    if let Some(c) = &live.canceller {
                        c.cancel();
                    }
                }
            }
            ids.iter().filter_map(|id| st.live.remove(id)).collect()
        };
        for live in queued {
            finish_unstarted(
                &self.inner,
                live.summary.id,
                live.summary,
                live.request,
                Outcome::cancelled(),
            );
        }
        let stores = std::mem::take(&mut lock(&self.inner.state).stores);
        for store in stores {
            // Their rows say cancelled, not interrupted, next start.
            let _ = tokio::time::timeout_at(deadline, store).await;
        }
        // SIGTERM had two thirds of the bound; a job still running then
        // (SIGTERM ignored, a grace longer than the bound) gets SIGKILL so
        // the last third is left for storing it.
        let kill_at = Instant::now() + deadline.saturating_duration_since(Instant::now()) * 2 / 3;
        if !self.wait_idle(kill_at).await {
            let st = lock(&self.inner.state);
            for live in st.live.values() {
                if let Some(c) = &live.canceller {
                    c.kill();
                }
            }
        }
        self.wait_idle(deadline).await
    }

    /// Removes (overwrites, unlinks) the secret files of this manager's
    /// jobs that are still on disk: those of a job cut off by
    /// [`shutdown`](Self::shutdown). Only this manager's files, never
    /// another's in the same process. Returns how many it removed.
    pub fn wipe_secret_files(&self) -> usize {
        let paths = std::mem::take(&mut lock(&self.inner.state).secret_files);
        let mut removed = 0;
        for p in &paths {
            if std::fs::symlink_metadata(p).is_ok() {
                removed += 1;
            }
            crate::creds::remove_file(p);
        }
        removed
    }

    /// Waits until no job runs, or `until`; true if none runs.
    async fn wait_idle(&self, until: Instant) -> bool {
        loop {
            let notified = self.inner.idle.notified();
            if lock(&self.inner.state).running == 0 {
                return true;
            }
            if tokio::time::timeout_at(until, notified).await.is_err() {
                return lock(&self.inner.state).running == 0;
            }
        }
    }
}

/// A live job's row with its current line count.
fn live_summary(live: &Live) -> JobSummary {
    let mut s = live.summary.clone();
    s.lines = live.scrollback.total();
    s
}

/// Records a job that never started (cancelled while queued, or refused
/// at shutdown) and announces it.
fn finish_unstarted(
    inner: &Arc<Inner>,
    id: JobId,
    mut summary: JobSummary,
    request: JobRequest,
    outcome: Outcome,
) {
    summary.state = outcome.state;
    summary.ended = Some(SystemTime::now());
    summary.error.clone_from(&outcome.error);
    let _ = inner
        .events
        .send(JobEvent::Changed(Box::new(summary.clone())));
    {
        let mut st = lock(&inner.state);
        st.live.insert(
            id,
            Live {
                request,
                summary: summary.clone(),
                scrollback: Scrollback::new(1),
                canceller: None,
                cancel: true,
                parsed: Vec::new(),
            },
        );
        remember_finished(&mut st, id);
    }
    let Some(store) = inner.store.clone() else {
        return;
    };
    let ended_us = to_micros(summary.ended.unwrap_or_else(SystemTime::now));
    let task = tokio::spawn(async move {
        let done = finished_row(
            &outcome,
            ended_us,
            StoredBlob::default(),
            StoredBlob::default(),
        );
        if let Err(e) = store.finish_job(id, done).await {
            tracing::warn!(job = id.0, error = %e, "could not store a cancelled job");
        }
    });
    let mut st = lock(&inner.state);
    st.stores.retain(|t| !t.is_finished());
    st.stores.push(task);
}

fn finished_row(
    o: &Outcome,
    ended_us: i64,
    output: StoredBlob,
    transcript: StoredBlob,
) -> FinishedJob {
    FinishedJob {
        state: o.state,
        ended_us,
        exit_code: o.exit_code,
        signal: o.signal,
        timed_out: o.timed_out,
        cancelled: o.cancelled,
        error: o.error.clone(),
        output,
        transcript,
        parsed: o.parsed.clone(),
        truncated: o.truncated,
    }
}

/// Keeps the newest [`RECENT_FINISHED`] finished jobs in memory.
fn remember_finished(st: &mut State, id: JobId) {
    st.finished.push_back(id);
    while st.finished.len() > RECENT_FINISHED {
        if let Some(old) = st.finished.pop_front() {
            st.live.remove(&old);
        }
    }
}

/// Starts every queued job the limits allow now, FIFO but skipping jobs
/// whose hosts are busy; arms one wake-up for the earliest job held back
/// only by the per-host interval.
fn schedule(inner: &Arc<Inner>) {
    let cfg = &inner.config;
    let now = Instant::now();
    let mut start = Vec::new();
    let mut wake: Option<Instant> = None;
    {
        let mut st = lock(&inner.state);
        if st.closed {
            return;
        }
        let mut i = 0;
        while i < st.queue.len() && st.running < cfg.max_concurrent.max(1) {
            let Some(id) = st.queue.get(i).copied() else {
                break;
            };
            let hosts = st
                .live
                .get(&id)
                .map(|l| l.request.meta.hosts.clone())
                .unwrap_or_default();
            let mut ready = true;
            for h in &hosts {
                let Some(slot) = st.hosts.get(h) else {
                    continue;
                };
                if slot.running >= cfg.per_host_concurrent.max(1) {
                    ready = false;
                } else if let Some(last) = slot.last_start {
                    let at = last + cfg.per_host_min_interval;
                    if at > now {
                        ready = false;
                        wake = Some(wake.map_or(at, |w| w.min(at)));
                    }
                }
            }
            if !ready {
                i += 1;
                continue;
            }
            st.queue.remove(i);
            st.running += 1;
            for h in hosts {
                let slot = st.hosts.entry(h).or_default();
                slot.running += 1;
                slot.last_start = Some(now);
            }
            if let Some(l) = st.live.get_mut(&id) {
                // Taken off the queue: from here the job counts as running.
                l.summary.state = JobState::Running;
            }
            start.push(id);
        }
        if let Some(at) = wake {
            if st.wake_at.is_some_and(|w| w <= at) {
                wake = None;
            } else {
                st.wake_at = Some(at);
            }
        }
    }
    for id in start {
        tokio::spawn(run_job(Arc::clone(inner), id));
    }
    if let Some(at) = wake {
        let inner = Arc::clone(inner);
        tokio::spawn(async move {
            tokio::time::sleep_until(at).await;
            lock(&inner.state).wake_at = None;
            schedule(&inner);
        });
    }
}

/// Runs job `id` (already counted as running) to the end and stores it.
async fn run_job(inner: Arc<Inner>, id: JobId) {
    let request = {
        let st = lock(&inner.state);
        st.live.get(&id).map(|l| {
            (
                l.request.clone(),
                l.cancel,
                // QA-204: the program by name, as Tools-form jobs show it.
                l.request.import_command(),
            )
        })
    };
    // L1: an nmap job's XML goes into the project's assets when it ends.
    let mut import = None;
    let mut outcome = match request {
        None => return release(&inner, id, None),
        Some((_, true, _)) => Outcome::cancelled(),
        Some((request, false, command)) => {
            // QA-530: the scope is re-checked the moment the job starts,
            // not only when it was queued. A host excluded (or an include
            // removed) while the job waited in the queue fails it here,
            // before spawn; nothing is run and nothing is imported. No
            // override is asked for at start time: a job already past
            // confirm that has gone out of scope just fails.
            match start_scope_block(&inner, &request) {
                Some(reason) => {
                    tracing::warn!(
                        job = id.0,
                        reason = %reason,
                        "job not started: out of scope at start"
                    );
                    Outcome::failed(reason)
                }
                None => {
                    if feeds_assets(&request) {
                        import = Some(command);
                    }
                    execute(&inner, id, &request).await
                }
            }
        }
    };
    if outcome.state == JobState::Failed && outcome.error.is_none() && !outcome.timed_out {
        outcome.error = last_error_line(&inner, id);
    }
    let ended = SystemTime::now();
    let import = import.filter(|_| outcome.state == JobState::Done && inner.store.is_some());
    // Store, then let go of the slot. The blobs move (up to the output
    // and transcript caps; no copies) to the blocking pool for zstd; an
    // nmap job's output comes back for its import.
    let keep = import.is_some();
    let (output, transcript, raw) = {
        let out = std::mem::take(&mut outcome.output);
        let tr = std::mem::take(&mut outcome.transcript);
        tokio::task::spawn_blocking(move || {
            let packed = (StoredBlob::pack(&out), StoredBlob::pack(&tr));
            (packed.0, packed.1, keep.then_some(out))
        })
        .await
        .unwrap_or_default()
    };
    if let Some(store) = &inner.store {
        let done = finished_row(&outcome, to_micros(ended), output, transcript);
        match store.finish_job(id, done).await {
            Ok(t) if t.found() > 0 => {
                if let Some(live) = lock(&inner.state).live.get_mut(&id) {
                    live.summary.urls = Some(t);
                }
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(job = id.0, error = %e, "could not store a finished job"),
        }
        if let (Some(command), Some(raw)) = (import, raw) {
            let result = import_output(store, id, command, raw, outcome.truncated).await;
            // Kept with the job (Jobs › Results says it after a restart)
            // and on its final row.
            let kept = JobImport::of(&result);
            if let Err(e) = store.set_job_import(id, &kept).await {
                tracing::warn!(job = id.0, error = %e, "could not store a job's import");
            }
            if let Some(live) = lock(&inner.state).live.get_mut(&id) {
                live.summary.import = Some(kept);
            }
            let _ = inner.events.send(JobEvent::Imported { id, result });
        } else if outcome.state == JobState::Done {
            // F4: any other finished job's results go into the Map,
            // wherever it was started; kept with the job and on its row.
            match store.file_job_results(id).await {
                Ok(Some(filed)) => {
                    if let Some(live) = lock(&inner.state).live.get_mut(&id) {
                        live.summary.import = Some(JobImport::Filed(filed));
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!(job = id.0, error = %e, "job results not filed into the Map");
                }
            }
        }
    }
    release(&inner, id, Some((outcome, ended)));
}

/// The last thing job `id`'s tool said on stderr, as the reason it failed:
/// the tool's own words (secrets replaced already), cut to
/// [`MAX_ERROR_LINE`]. nmap ends a fatal error with a line `QUITTING!`
/// after the cause, which says nothing: skipped. Untrusted text: drawn
/// escaped.
fn last_error_line(inner: &Inner, id: JobId) -> Option<String> {
    let st = lock(&inner.state);
    let lines = st.live.get(&id)?.scrollback.page(0).lines;
    let line = lines
        .iter()
        .rev()
        .filter(|l| l.stream == Stream::Stderr)
        .find(|l| !matches!(l.text.trim(), "" | "QUITTING!"))?;
    Some(line.text.trim().chars().take(MAX_ERROR_LINE).collect())
}

/// Re-checks `request` against the live scope at start time (QA-530):
/// `Some(reason)` when the job must not start — a connected host is now
/// excluded, or one that was in scope has left it without an override
/// covering it. `None` when no scope is watched (tests) or the job still
/// passes. The queue-time ([`JobManager::submit_vetted`]) and confirm-time
/// checks stay; this is the last one, the moment before spawn.
fn start_scope_block(inner: &Arc<Inner>, request: &JobRequest) -> Option<String> {
    let policy = inner
        .scope
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()?;
    // The host decision as it is now; the retargeting part of the verdict
    // was settled (and overridden) at confirm time, so only the hosts (and
    // the `FUZZ`-in-authority guard) are re-checked here.
    let decision = super::model::vet_hosts(request, policy.as_ref());
    let now = JobScope {
        decision,
        overridden: request.meta.scope.overridden.clone(),
    };
    if now.permits() {
        return None;
    }
    // Name the host(s) that fail, so the Jobs › Output line is clear.
    let offending: Vec<&str> = request
        .meta
        .hosts
        .iter()
        .filter(|h| policy.check(h) != Decision::Allowed)
        .map(String::as_str)
        .collect();
    let who = match offending.as_slice() {
        [] => request.meta.target.as_str(),
        [one] => one,
        many => many[0],
    };
    let verb = if decision == Decision::Denied {
        "excluded from scope"
    } else {
        "out of scope"
    };
    let more = offending.len().saturating_sub(1);
    let tail = if more > 0 {
        format!(" (and {more} more)")
    } else {
        String::new()
    };
    Some(format!("{who} {verb} before the job started{tail}"))
}

/// Whether a job's output is an nmap XML report for the assets (L1): its
/// parser is the nmap adapter (`output = "nmap-xml"` actions and the
/// Tools form's nmap).
fn feeds_assets(request: &JobRequest) -> bool {
    request
        .meta
        .parser
        .as_ref()
        .is_some_and(|p| p.id() == "nmap")
}

/// Imports a finished nmap job's output (L1): `job #N nmap`, with the
/// job's (redacted) command line as the scan's arguments. The error text
/// is worded for a toast.
async fn import_output(
    store: &AssetStore,
    id: JobId,
    command: String,
    raw: Vec<u8>,
    truncated: bool,
) -> Result<crate::assets::ImportOutcome, String> {
    if raw.iter().all(u8::is_ascii_whitespace) {
        return Err("nmap wrote no XML".to_owned());
    }
    if truncated {
        return Err("the output was cut at the jobs output cap".to_owned());
    }
    match store.import_job_output(id, command, raw).await {
        Ok(o) => {
            let c = o.record().counts;
            tracing::info!(
                job = id.0,
                hosts_new = c.hosts_new,
                services = c.services_seen,
                "nmap job imported into assets"
            );
            Ok(o)
        }
        Err(e) => {
            tracing::warn!(job = id.0, error = %e, "nmap job output not imported");
            Err(e.to_string())
        }
    }
}

/// Frees job `id`'s slots, records how it ended and starts what can run.
fn release(inner: &Arc<Inner>, id: JobId, outcome: Option<(Outcome, SystemTime)>) {
    let changed = {
        let mut st = lock(&inner.state);
        st.running = st.running.saturating_sub(1);
        let hosts = st
            .live
            .get(&id)
            .map(|l| l.request.meta.hosts.clone())
            .unwrap_or_default();
        for h in hosts {
            if let Some(slot) = st.hosts.get_mut(&h) {
                slot.running = slot.running.saturating_sub(1);
            }
        }
        let interval = inner.config.per_host_min_interval;
        st.hosts
            .retain(|_, s| s.running > 0 || s.last_start.is_some_and(|t| t.elapsed() < interval));
        let changed = match (st.live.get_mut(&id), outcome) {
            (Some(live), Some((o, ended))) => {
                live.summary.state = o.state;
                live.summary.ended = Some(ended);
                live.summary.exit_code = o.exit_code;
                live.summary.signal = o.signal;
                live.summary.timed_out = o.timed_out;
                live.summary.error = o.error;
                live.summary.results = o.parsed.iter().filter(|d| d.is_result()).count();
                live.summary.truncated = o.truncated;
                live.parsed = o.parsed;
                live.canceller = None;
                // S6: the job is over; its secrets need not stay in memory
                // (labels and argument positions are kept for the record).
                for s in &mut live.request.meta.secrets {
                    s.secret = crate::creds::Secret::new(String::new());
                }
                // L11: so is the session request (wiped on drop).
                if let Some(s) = live.request.meta.session.as_mut() {
                    s.request = zeroize::Zeroizing::new(Vec::new());
                }
                Some(live_summary(live))
            }
            _ => None,
        };
        if changed.is_some() {
            remember_finished(&mut st, id);
        }
        changed
    };
    if let Some(s) = changed {
        tracing::info!(job = id.0, state = s.state.as_str(), "job finished");
        let _ = inner.events.send(JobEvent::Changed(Box::new(s)));
    }
    inner.idle.notify_waiters();
    schedule(inner);
}

/// What the job sees of its private directory.
struct JobDir {
    dir: tempfile::TempDir,
}

impl JobDir {
    /// Creates the directory 0700 in the `mkdir` itself (no window in
    /// which it is wider; the umask can only narrow it). Removal on drop is
    /// `std::fs::remove_dir_all`, which never follows a symlink planted
    /// inside (it unlinks the link; Rust >= 1.58.1, CVE-2022-21658).
    fn create(root: Option<&Path>) -> std::io::Result<Self> {
        let root = root.map_or_else(std::env::temp_dir, Path::to_path_buf);
        let mut builder = tempfile::Builder::new();
        builder.prefix("hexe-job-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let dir = builder.tempdir_in(root)?;
        // Who owns it, for the sweep after a crash ([`sweep_stale_job_dirs`]).
        std::fs::write(dir.path().join(OWNER_FILE), owner_stamp())?;
        Ok(Self { dir })
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }
}

/// Name prefix of job directories.
const JOB_DIR_PREFIX: &str = "hexe-job-";
/// The file in a job directory naming the hexe process that made it.
const OWNER_FILE: &str = ".hexe-owner";
/// How old a job directory whose owner file cannot be read must be before
/// the sweep removes it, so a directory another live hexe is creating
/// right now (made, owner file not yet written) is never taken.
const STALE_OWNER_AGE: Duration = Duration::from_secs(300);

/// What goes in the owner file: the pid, the boot id and the process
/// start time. The boot id makes a pid reused after a reboot look gone,
/// and the start time makes one reused in the same boot look gone, so
/// [`sweep_stale_job_dirs`] never spares a leftover credential file only
/// because an unrelated process now has the old pid.
fn owner_stamp() -> String {
    let pid = std::process::id();
    format!(
        "{pid} {} {}",
        boot_id().unwrap_or_else(|| "?".to_owned()),
        proc_starttime(pid).unwrap_or(0)
    )
}

/// The system boot id (`/proc/sys/kernel/random/boot_id`), new on every
/// boot. `None` when it cannot be read.
fn boot_id() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Process `pid`'s start time in clock ticks since boot (field 22 of
/// `/proc/<pid>/stat`). `None` when it cannot be read.
fn proc_starttime(pid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The comm field (2) is in parentheses and may hold spaces; the
        // fixed fields start after the last ')'. starttime is field 22,
        // i.e. the 20th token (0-based 19) after the state field (3).
        let rest = stat.rsplit_once(')')?.1;
        rest.split_whitespace().nth(19)?.parse().ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

/// Whether the hexe process recorded in an owner stamp (`pid boot start`)
/// is still running. A different boot id, a dead pid, or a live pid whose
/// start time no longer matches (the pid was reused) all mean it is gone.
/// When a field is unknown ("?", 0, or unreadable `/proc`) the check errs
/// on the side of keeping the directory, never deleting a live one.
fn owner_is_live(pid: u32, boot: &str, start: u64) -> bool {
    // A different boot: whatever pid it had, that process is gone.
    if boot != "?" {
        if let Some(cur) = boot_id() {
            if cur != boot {
                return false;
            }
        }
    }
    if !process_alive(pid) {
        return false;
    }
    // Alive in the same boot: the original only if its start time matches
    // (our own pid too: an earlier hexe may have had it).
    match (start, proc_starttime(pid)) {
        (s, Some(now)) if s != 0 && now != 0 => s == now,
        // Can't compare: do not delete a directory that may be live.
        _ => true,
    }
}

/// How long ago `meta` was last modified, if that can be told.
fn age_of(meta: &std::fs::Metadata) -> Option<Duration> {
    meta.modified().ok().and_then(|m| m.elapsed().ok())
}

/// Removes job directories in `root` (default: the system temp dir) whose
/// owning hexe process is gone: ours by uid, named `hexe-job-*`, with an
/// owner file whose process is no longer live. A directory whose owner
/// file cannot be read or parsed is removed only once it is older than
/// [`STALE_OWNER_AGE`] (an empty, never-fsynced owner file from a crash,
/// or one from an older hexe, so the credential file does not linger).
/// Never follows symlinks. Returns how many it removed.
pub(crate) fn sweep_stale_job_dirs(root: Option<&Path>) -> usize {
    let root = root.map_or_else(std::env::temp_dir, Path::to_path_buf);
    let Ok(entries) = std::fs::read_dir(&root) else {
        return 0;
    };
    let mut removed = 0;
    for e in entries.flatten().take(10_000) {
        if !e.file_name().to_string_lossy().starts_with(JOB_DIR_PREFIX) {
            continue;
        }
        let path = e.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.uid() != rustix::process::geteuid().as_raw() {
                continue;
            }
        }
        // Old enough that a directory being created right now is spared.
        let old_enough = age_of(&meta).is_some_and(|a| a >= STALE_OWNER_AGE);
        // Bounded, regular files only (a FIFO planted there never blocks).
        let stale = match crate::project::fsutil::read_bounded(&path.join(OWNER_FILE), 128) {
            Ok(owner) => {
                let text = String::from_utf8_lossy(&owner);
                let mut it = text.split_whitespace();
                match it.next().and_then(|s| s.parse::<u32>().ok()) {
                    Some(pid) => {
                        let boot = it.next().unwrap_or("?");
                        let start = it.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
                        !owner_is_live(pid, boot, start)
                    }
                    // Empty or unparseable owner file: stale once old.
                    None => old_enough,
                }
            }
            // No owner file, or it could not be read: stale once old.
            Err(_) => old_enough,
        };
        if !stale {
            continue;
        }
        // Secret files first (overwritten, then unlinked), then the rest.
        if let Ok(inner) = std::fs::read_dir(&path) {
            for f in inner.flatten() {
                let name = f.file_name();
                let name = name.to_string_lossy();
                // QA-460: the L11 session request file holds the user's
                // cookie and token: overwritten too, not just unlinked.
                if name.starts_with(crate::creds::FILE_PREFIX) || name == REQUEST_FILE_NAME {
                    crate::creds::remove_file(&f.path());
                }
            }
        }
        if std::fs::remove_dir_all(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Whether process `pid` exists (unix: signal 0; elsewhere: assume yes).
fn process_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        let Some(p) = i32::try_from(pid)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
        else {
            return false;
        };
        match rustix::process::test_kill_process(p) {
            Ok(()) => true,
            // Exists, but not ours to signal.
            Err(e) => e == rustix::io::Errno::PERM,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

/// `spec` with `{output_file}` resolved inside `dir` (see [`JobRequest`]).
fn resolve_spec(spec: &CommandSpec, dir: &Path) -> Result<CommandSpec, String> {
    let out = dir.join("output");
    let out_str = out
        .to_str()
        .ok_or_else(|| "the job directory path is not UTF-8".to_owned())?;
    let mut resolved = spec.clone();
    for a in &mut resolved.args {
        if a.contains(OUTPUT_FILE) {
            *a = a.replace(OUTPUT_FILE, out_str);
        }
    }
    if let OutputSource::File(p) = &spec.output {
        resolved.output = if p.as_os_str() == OUTPUT_FILE {
            OutputSource::File(out.clone())
        } else if p.is_relative() {
            OutputSource::File(dir.join(p))
        } else {
            OutputSource::File(p.clone())
        };
    }
    Ok(resolved)
}

/// Refuses a request whose arguments still hold a credential marker no
/// [`super::JobSecret`] covers (an action prepared with a credential but
/// submitted without its secret would hand the tool the literal text).
fn unattached_credential(request: &JobRequest) -> Result<(), String> {
    for (i, a) in request.spec.args.iter().enumerate() {
        let covered = |f: fn(&super::JobSecret) -> &Vec<usize>| {
            request.meta.secrets.iter().any(|s| f(s).contains(&i))
        };
        if (a.contains(crate::creds::FILE_MARKER) && !covered(|s| &s.file_args))
            || (a.contains(crate::creds::SECRET_MARKER) && !covered(|s| &s.argv_args))
        {
            return Err("the credential's secret was not attached to the job".to_owned());
        }
    }
    Ok(())
}

/// Refuses a request whose arguments hold [`super::REQUEST_FILE`] without
/// a well-formed [`super::JobSession`] (L11), or a session whose arguments
/// are not exactly hexe's `-request {request_file} … -request-proto
/// http|https`: the tool would read the literal text, or `vet` would skip
/// arguments hexe did not add.
fn unattached_session(request: &JobRequest) -> Result<(), String> {
    match &request.meta.session {
        Some(s) if s.well_formed(&request.spec.args) => {
            if s.request.is_empty() {
                return Err("the session request was not attached to the job".to_owned());
            }
            Ok(())
        }
        Some(_) => Err("the session request file arguments are malformed".to_owned()),
        None if request
            .spec
            .args
            .iter()
            .any(|a| a.contains(super::REQUEST_FILE)) =>
        {
            Err("the session request was not attached to the job".to_owned())
        }
        None => Ok(()),
    }?;
    // L11b: likewise the `{recorder}` marker is hexe's own; it must carry a
    // well-formed [`JobRecorder`], and never appear without one (so `vet`
    // cannot be made to skip arguments hexe did not add).
    match &request.meta.recorder {
        Some(r) if r.well_formed(&request.spec.args) => Ok(()),
        Some(_) => Err("the live recorder arguments are malformed".to_owned()),
        None if request
            .spec
            .args
            .iter()
            .any(|a| a.contains(super::RECORDER)) =>
        {
            Err("the live recorder was not attached to the job".to_owned())
        }
        None => Ok(()),
    }
}

/// Owns a running live recorder (L11b) for the duration of a job's run.
/// Dropping it stops the recorder on every exit path — normal end, cancel,
/// a timeout kill, quit, or a panic unwinding `run_in` — so the private
/// loopback listener never outlives its job.
struct RecorderGuard(Option<Box<dyn LiveRecorder>>);

impl Drop for RecorderGuard {
    fn drop(&mut self) {
        if let Some(live) = self.0.take() {
            // Graceful stop when a runtime is here (drains in-flight hits);
            // otherwise dropping the box cancels the listener regardless.
            match tokio::runtime::Handle::try_current() {
                Ok(handle) => {
                    handle.spawn(live.stop());
                }
                Err(_) => drop(live),
            }
        }
    }
}

/// Starts the private recorder for a live ffuf run (L11b) and replaces the
/// [`super::RECORDER`] marker in `spec` with its `http://127.0.0.1:<port>`
/// URL. A run without a recorder yields an empty guard. An error (no
/// factory installed, the recorder could not bind) fails the job cleanly,
/// before anything spawns.
async fn attach_recorder(
    inner: &Arc<Inner>,
    spec: &mut CommandSpec,
    recorder: Option<&super::JobRecorder>,
    id: JobId,
) -> Result<RecorderGuard, String> {
    let Some(r) = recorder else {
        return Ok(RecorderGuard(None));
    };
    let factory = inner
        .recorder_factory
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let Some(factory) = factory else {
        return Err("live recording is unavailable in this session".to_owned());
    };
    let live = factory.start(r, id).await?;
    let url = live.proxy_url().to_owned();
    let a = spec
        .args
        .get_mut(r.arg)
        .ok_or_else(|| "recorder argument out of range".to_owned())?;
    *a = a.replace(super::RECORDER, &url);
    spec.validate()
        .map_err(|e| format!("the recorder cannot be passed to ffuf: {e}"))?;
    tracing::info!(job = id.0, %url, "ffuf live recording through a private recorder");
    Ok(RecorderGuard(Some(live)))
}

/// Name of the session request file in a job directory (L11).
pub const REQUEST_FILE_NAME: &str = "session-request.http";

/// `spec` with the session request (L11) written to a 0600 file in `dir`
/// (created in the `open`, never through an existing path; tracked so a
/// panic or quit wipes it) and its path put at the session's argument.
/// Returns the file written, if any; on an error nothing is left behind.
fn deliver_session(
    mut spec: CommandSpec,
    session: Option<&super::JobSession>,
    dir: &Path,
) -> Result<(CommandSpec, Option<PathBuf>), String> {
    let Some(s) = session else {
        return Ok((spec, None));
    };
    let path = crate::creds::write_bytes_file(dir, REQUEST_FILE_NAME, &s.request).map_err(|e| {
        format!(
            "cannot write the session request file: {}",
            plain_io_error(&e)
        )
    })?;
    // Removed on every early return below.
    let mut written = SecretFiles(vec![path.clone()]);
    let shown = path
        .to_str()
        .ok_or_else(|| "the job directory path is not UTF-8".to_owned())?;
    let a = spec
        .args
        .get_mut(s.file_arg)
        .ok_or_else(|| "session argument out of range".to_owned())?;
    *a = a.replace(super::REQUEST_FILE, shown);
    spec.validate()
        .map_err(|e| format!("the session request cannot be passed: {e}"))?;
    let file = std::mem::take(&mut written.0).into_iter().next();
    Ok((spec, file))
}

/// Refuses a secret the tool would misread (never naming the secret):
///
/// - in a file (`{creds.file}`) with a line break: tools read secret
///   files line by line (nxc reads `-p <file>` as a password *list*), so
///   each line would be tried as its own password;
/// - alone in an argument (`secret_in_argv`) and starting with `-`: the
///   tool could read it as an option. `--password={creds.password}`
///   (one element) is fine.
fn unsafe_secret_shape(request: &JobRequest) -> Result<(), String> {
    for s in &request.meta.secrets {
        let v = s.secret.expose();
        if !s.file_args.is_empty() && v.contains(['\n', '\r']) {
            return Err(format!(
                "credential «cred:{}»: its secret contains a line break, and tools read secret files \
                 line by line (nxc would try each line as a password) · store it without one",
                s.label
            ));
        }
        let bare = s.argv_args.iter().any(|&i| {
            request
                .spec
                .args
                .get(i)
                .is_some_and(|a| a == crate::creds::SECRET_MARKER)
        });
        if bare && v.starts_with('-') {
            return Err(format!(
                "credential «cred:{}»: its secret starts with '-', which the tool could read as an \
                 option · use a template element like --password={{creds.password}}",
                s.label
            ));
        }
    }
    Ok(())
}

/// A job's secret files, removed (overwritten, unlinked) on drop: when
/// the process exits, and on every early return.
struct SecretFiles(Vec<PathBuf>);

impl Drop for SecretFiles {
    fn drop(&mut self) {
        for p in &self.0 {
            crate::creds::remove_file(p);
        }
    }
}

/// A running job's [`SecretFiles`], also listed in its manager's state
/// (for [`JobManager::wipe_secret_files`]) until they are removed.
struct ListedSecretFiles<'a> {
    inner: &'a Inner,
    files: SecretFiles,
}

impl<'a> ListedSecretFiles<'a> {
    fn new(inner: &'a Inner, files: Vec<PathBuf>) -> Self {
        lock(&inner.state)
            .secret_files
            .extend(files.iter().cloned());
        Self {
            inner,
            files: SecretFiles(files),
        }
    }
}

impl Drop for ListedSecretFiles<'_> {
    fn drop(&mut self) {
        let files = std::mem::take(&mut self.files.0);
        for p in &files {
            crate::creds::remove_file(p);
        }
        let mut st = lock(&self.inner.state);
        for p in &files {
            st.secret_files.remove(p);
        }
    }
}

/// `spec` (already resolved in `dir`) with each credential of `secrets`
/// handed over: a 0600 file per credential that has `file_args`
/// (`cred-<n>` in the job directory), its env var, its argv markers.
/// Only the listed argument indices are touched, so a marker-like text
/// anywhere else stays literal. Returns the files written.
/// Name of the private home inside a job directory.
const PRIVATE_HOME: &str = "home";

/// `spec` with `HOME` set to a fresh 0700 `home/` in the job directory
/// and `NXC_PATH` to `home/.nxc` (made too, so nxc never falls back to
/// the real one), replacing any value the spec set. `user_base`, when
/// given, becomes `PYTHONUSERBASE` so a `pip --user` install of the tool
/// still finds its packages under the real home.
fn private_home(
    mut spec: CommandSpec,
    dir: &Path,
    user_base: Option<PathBuf>,
) -> std::io::Result<CommandSpec> {
    let home = dir.join(PRIVATE_HOME);
    let nxc = home.join(".nxc");
    crate::project::fsutil::create_private_dir(&home)?;
    crate::project::fsutil::create_private_dir(&nxc)?;
    let utf8 = |p: &Path| {
        p.to_str().map(str::to_owned).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "the job directory path is not UTF-8",
            )
        })
    };
    let mut set = vec![
        ("HOME".to_owned(), utf8(&home)?),
        ("NXC_PATH".to_owned(), utf8(&nxc)?),
    ];
    if let Some(base) = user_base.as_deref().and_then(Path::to_str) {
        set.push(("PYTHONUSERBASE".to_owned(), base.to_owned()));
    }
    spec.env.retain(|(k, _)| !set.iter().any(|(s, _)| s == k));
    spec.env.extend(set);
    Ok(spec)
}

fn deliver_secrets(
    mut spec: CommandSpec,
    secrets: &[super::model::JobSecret],
    dir: &Path,
) -> Result<(CommandSpec, Vec<PathBuf>), String> {
    let mut files = SecretFiles(Vec::new());
    for (n, s) in secrets.iter().enumerate() {
        if !s.file_args.is_empty() {
            let name = format!("{}{n}", crate::creds::FILE_PREFIX);
            let path = crate::creds::write_file(dir, &name, &s.secret)
                .map_err(|e| format!("cannot write the credential file: {}", plain_io_error(&e)))?;
            files.0.push(path.clone());
            let shown = path
                .to_str()
                .ok_or_else(|| "the job directory path is not UTF-8".to_owned())?;
            for &i in &s.file_args {
                let a = spec
                    .args
                    .get_mut(i)
                    .ok_or_else(|| "credential argument out of range".to_owned())?;
                *a = a.replace(crate::creds::FILE_MARKER, shown);
            }
        }
        for &i in &s.argv_args {
            let a = spec
                .args
                .get_mut(i)
                .ok_or_else(|| "credential argument out of range".to_owned())?;
            *a = a.replace(crate::creds::SECRET_MARKER, s.secret.expose());
        }
        if let Some(var) = &s.env {
            spec.env.retain(|(k, _)| k != var);
            spec.env.push((var.clone(), s.secret.expose().to_owned()));
        }
    }
    if spec.validate().is_err() {
        // Never echo the resolved spec: it holds the secret.
        wipe_secret_args(&mut spec, secrets);
        return Err("the credential cannot be passed to this tool (NUL byte?)".to_owned());
    }
    Ok((spec, std::mem::take(&mut files.0)))
}

/// Wipes (zeroes, then empties) the arguments and environment values of
/// `spec` that [`deliver_secrets`] filled with a secret.
fn wipe_secret_args(spec: &mut CommandSpec, secrets: &[super::model::JobSecret]) {
    use zeroize::Zeroize as _;
    for s in secrets {
        for &i in &s.argv_args {
            if let Some(a) = spec.args.get_mut(i) {
                a.zeroize();
            }
        }
        if let Some(var) = &s.env {
            for (k, v) in &mut spec.env {
                if k == var {
                    v.zeroize();
                }
            }
        }
    }
}

/// Lines collected by [`execute`] for the transcript.
struct Transcript {
    bytes: Vec<u8>,
    cap: usize,
    truncated: bool,
}

impl Transcript {
    /// Room at the end that only HEXE's own notes use: how a run ended and
    /// what was left out must outlast a flood of tool output.
    const NOTE_ROOM: usize = 4096;

    fn push(&mut self, line: &OutputLine) {
        let note = line.stream == Stream::Info;
        if self.truncated && !note {
            return;
        }
        let cap = match note {
            true => self.cap,
            false => self.cap - Self::NOTE_ROOM.min(self.cap / 8),
        };
        let need = line.text.len() + 3;
        if self.bytes.len() + need > cap {
            self.truncated = true;
            return;
        }
        blob::push_line(&mut self.bytes, line);
    }
}

/// Most characters of a tool's last error line kept as why it failed.
const MAX_ERROR_LINE: usize = 300;

/// A running job's line in progress, announced at most every
/// [`LIVE_INTERVAL`] (see [`super::progress`]).
#[derive(Debug, Default)]
struct LiveLine {
    live: Option<JobLive>,
    /// Changed since the last announcement.
    dirty: bool,
    last: Option<Instant>,
}

impl LiveLine {
    /// The line on `stream` shows `text` now.
    fn set(&mut self, stream: Stream, text: &str, redactions: &[Redaction]) {
        let text = crate::tools::term::strip_csi(text);
        let text = if redactions.is_empty() {
            text.into_owned()
        } else {
            // The line is unfinished: a secret still being written ends
            // it half-way (`admin:Canary-P`), so its start is masked too.
            let masked = redact_cut_tail(redact_str(&text, redactions).into_bytes(), redactions);
            String::from_utf8_lossy(&masked).into_owned()
        };
        let text = super::progress::cap_live(text);
        let progress = parse_progress(&text).or(self.live.as_ref().and_then(|l| l.progress));
        self.live = Some(JobLive {
            stream,
            line: Some(text),
            progress,
        });
        self.dirty = true;
    }

    /// A line on `stream` ended: the line in progress is an output line now.
    fn ended(&mut self, stream: Stream) {
        if let Some(l) = self.live.as_mut().filter(|l| l.stream == stream) {
            if l.line.take().is_some() {
                self.dirty = true;
            }
        }
    }

    /// Reads an ended line on `stream`: nmap ends its progress lines
    /// (`--stats-every`), and says when the phase they count is over.
    fn read(&mut self, stream: Stream, line: &str) {
        let progress = parse_progress(line);
        if progress.is_none() && !super::progress::ends_phase(line) {
            return;
        }
        let live = self.live.get_or_insert(JobLive {
            stream,
            line: None,
            progress: None,
        });
        if live.progress != progress {
            live.progress = progress;
            self.dirty = true;
        }
    }

    /// When the next announcement may go out (`None`: now).
    fn due(&self) -> Option<Instant> {
        self.last.map(|t| t + LIVE_INTERVAL)
    }

    fn announce(&mut self, inner: &Inner, id: JobId) {
        self.dirty = false;
        self.last = Some(Instant::now());
        if let Some(live) = &self.live {
            let _ = inner.events.send(JobEvent::Live {
                id,
                live: live.clone(),
            });
        }
    }
}

/// Adds lines to job `id`'s scrollback and transcript and announces them.
fn emit(inner: &Inner, id: JobId, lines: Vec<(Stream, String)>, transcript: &mut Transcript) {
    if lines.is_empty() {
        return;
    }
    let out: Vec<OutputLine> = {
        let mut st = lock(&inner.state);
        let Some(live) = st.live.get_mut(&id) else {
            return;
        };
        let redactions = &live.request.meta.redactions;
        lines
            .into_iter()
            .map(|(stream, text)| {
                // L2: colours and clear-line codes go; the rest is escaped
                // when drawn.
                let text = match crate::tools::term::strip_csi(&text) {
                    std::borrow::Cow::Borrowed(_) => text,
                    std::borrow::Cow::Owned(t) => t,
                };
                let text = if redactions.is_empty() {
                    text
                } else {
                    redact_str(&text, redactions)
                };
                live.scrollback.push(stream, text)
            })
            .collect()
    };
    for l in &out {
        transcript.push(l);
    }
    let _ = inner.events.send(JobEvent::Output { id, lines: out });
}

/// Creates the job directory, runs the process (streaming its output),
/// reads and parses the result, and removes the directory.
async fn execute(inner: &Arc<Inner>, id: JobId, request: &JobRequest) -> Outcome {
    let cfg = &inner.config;
    let mut transcript = Transcript {
        bytes: Vec::new(),
        cap: cfg.transcript_cap,
        truncated: false,
    };
    let root = cfg.temp_dir.clone();
    let shown_root = root.clone().unwrap_or_else(std::env::temp_dir);
    let made = tokio::task::spawn_blocking(move || JobDir::create(root.as_deref())).await;
    let dir = match made {
        Ok(Ok(d)) => d,
        Ok(Err(e)) => {
            // QA-155: the Output tab says why, in plain words.
            let why = plain_io_error(&e);
            let text = format!(
                "Could not create the job directory in {}: {why} · check [jobs] temp_dir",
                shown_root.display()
            );
            let text = redact_str(&text, &request.meta.redactions);
            emit(inner, id, vec![(Stream::Info, text)], &mut transcript);
            let mut o = Outcome::failed(format!("cannot create the job directory: {why}"));
            o.transcript = std::mem::take(&mut transcript.bytes);
            return o;
        }
        Err(e) => return Outcome::failed(format!("cannot create the job directory: {e}")),
    };
    let mut outcome = run_in(inner, id, request, dir.path(), &mut transcript).await;
    outcome.transcript = std::mem::take(&mut transcript.bytes);
    outcome.truncated |= transcript.truncated;
    // The result is read; the directory (and anything the tool left in
    // it) goes now, off the async threads.
    let _ = tokio::task::spawn_blocking(move || drop(dir)).await;
    outcome
}

/// Largest input file [`given_to`] reads, and how many.
const MAX_GIVEN_FILE: u64 = 4 * 1024 * 1024;
const MAX_GIVEN_FILES: usize = 32;

/// What `spec`'s tool gets to read as it starts in `cwd`: its arguments, its
/// environment and the files the arguments name (`list.txt`, `-w=list.txt`,
/// `list.txt:FUZZ`, `@body`). Kept only while it is searched.
fn given_to(spec: &CommandSpec, cwd: Option<&Path>) -> Vec<u8> {
    use std::io::Read as _;
    // A first line no request has.
    let mut out = b"tool\n".to_vec();
    let mut files = 0;
    for arg in &spec.args {
        out.extend_from_slice(arg.as_bytes());
        out.push(b'\n');
        let named = [
            Some(arg.as_str()),
            arg.split_once('=').map(|(_, v)| v),
            arg.rsplit_once(':').map(|(v, _)| v),
            arg.strip_prefix('@'),
        ];
        for name in named.into_iter().flatten().filter(|n| !n.is_empty()) {
            let path = cwd.map_or_else(|| PathBuf::from(name), |d| d.join(name));
            // A regular file only: a pipe would block.
            let small =
                std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= MAX_GIVEN_FILE);
            if !small || files >= MAX_GIVEN_FILES {
                continue;
            }
            files += 1;
            if let Ok(f) = std::fs::File::open(&path) {
                let _ = f.take(MAX_GIVEN_FILE).read_to_end(&mut out);
                out.push(b'\n');
            }
        }
    }
    for (_, value) in &spec.env {
        out.extend_from_slice(value.as_bytes());
        out.push(b'\n');
    }
    out
}

async fn run_in(
    inner: &Arc<Inner>,
    id: JobId,
    request: &JobRequest,
    dir: &Path,
    transcript: &mut Transcript,
) -> Outcome {
    let cfg = &inner.config;
    let meta = &request.meta;
    let spec = match resolve_spec(&request.spec, dir) {
        Ok(s) => s,
        Err(e) => return Outcome::failed(e),
    };
    // S6: credential secrets go into this private copy only (0600 files
    // in the job directory, env, or marked arguments); removed on exit.
    let (spec, secret_files) = match deliver_secrets(spec, &meta.secrets, dir) {
        Ok(v) => v,
        Err(e) => {
            let text = redact_str(&e, &meta.redactions);
            emit(inner, id, vec![(Stream::Info, text.clone())], transcript);
            return Outcome::failed(text);
        }
    };
    // L11: the session request file, 0600, beside them.
    let (spec, secret_files) = match deliver_session(spec, meta.session.as_ref(), dir) {
        Ok((spec, file)) => {
            let mut files = secret_files;
            files.extend(file);
            (spec, files)
        }
        Err(e) => {
            for p in &secret_files {
                crate::creds::remove_file(p);
            }
            let text = redact_str(&e, &meta.redactions);
            emit(inner, id, vec![(Stream::Info, text.clone())], transcript);
            return Outcome::failed(text);
        }
    };
    let secret_files = ListedSecretFiles::new(inner, secret_files);
    // L11b: start the private recorder and point `-replay-proxy` at it.
    // The guard tears it down on every exit (end, cancel, quit, panic).
    let mut spec = spec;
    let _recorder = match attach_recorder(inner, &mut spec, meta.recorder.as_ref(), id).await {
        Ok(g) => g,
        Err(e) => {
            // `secret_files` wipes on drop; nothing is spawned yet.
            drop(secret_files);
            let text = redact_str(&e, &meta.redactions);
            emit(inner, id, vec![(Stream::Info, text.clone())], transcript);
            return Outcome::failed(text);
        }
    };
    // User decision (S7): nxc keeps its workspace, logs and database in
    // the job directory, never in the user's `~/.nxc`.
    let spec = if super::model::isolates_home(meta, &spec.program) {
        let user_base = std::env::var_os("PYTHONUSERBASE")
            .is_none()
            .then(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local")));
        match private_home(spec, dir, user_base.flatten()) {
            Ok(s) => s,
            Err(e) => {
                let text = format!(
                    "Could not create the job's private home: {}",
                    plain_io_error(&e)
                );
                emit(inner, id, vec![(Stream::Info, text.clone())], transcript);
                return Outcome::failed(text);
            }
        }
    } else {
        spec
    };
    // MAP-SRC2: a tool that names the file it writes after the remote one
    // runs in its own new, empty directory inside the job's.
    let cwd = match meta.workdir.as_deref() {
        None => dir.to_path_buf(),
        Some(sub) => {
            let made = if crate::rtree::valid_segment(sub, 64) {
                let d = dir.join(sub);
                std::fs::create_dir(&d).map(|()| d)
            } else {
                Err(std::io::Error::other("not a plain name"))
            };
            match made {
                Ok(d) => d,
                Err(e) => {
                    let text = format!(
                        "Could not create the job's working directory: {}",
                        plain_io_error(&e)
                    );
                    emit(inner, id, vec![(Stream::Info, text.clone())], transcript);
                    return Outcome::failed(text);
                }
            }
        }
    };
    let options = SpawnOptions {
        cwd: Some(cwd),
        own_process_group: true,
        env_remove: if meta.inherit_proxy_env {
            Vec::new()
        } else {
            PROXY_ENV_VARS.iter().map(|s| (*s).to_owned()).collect()
        },
        kill_grace: cfg.kill_grace,
    };
    let watch_given = inner
        .given
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let _given = if watch_given.listens() {
        let (spec, cwd) = (spec.clone(), options.cwd.clone());
        let read = tokio::task::spawn_blocking(move || given_to(&spec, cwd.as_deref()));
        watch_given.begin(&read.await.unwrap_or_default())
    } else {
        Default::default()
    };
    let spawned = inner.runner.spawn_with(&spec, &options);
    // S6: the child has its copy; ours goes now (only the output source
    // is read from `spec` after this).
    let mut spec = spec;
    wipe_secret_args(&mut spec, &meta.secrets);
    let mut handle = match spawned {
        Ok(h) => h,
        Err(e) => {
            let (text, short) = spawn_failure(&e, &request.tool_id());
            let text = redact_str(&text, &meta.redactions);
            emit(inner, id, vec![(Stream::Info, text)], transcript);
            return Outcome::failed(redact_str(&short, &meta.redactions));
        }
    };
    let started = SystemTime::now();
    let changed = {
        let mut st = lock(&inner.state);
        st.live.get_mut(&id).map(|live| {
            live.summary.state = JobState::Running;
            live.summary.started = Some(started);
            live.canceller = Some(handle.canceller());
            if live.cancel {
                handle.cancel();
            }
            live_summary(live)
        })
    };
    if let Some(s) = changed {
        let _ = inner.events.send(JobEvent::Changed(Box::new(s)));
    }
    if let Some(store) = &inner.store {
        if let Err(e) = store.job_started(id, to_micros(started)).await {
            tracing::warn!(job = id.0, error = %e, "could not mark a job running");
        }
    }
    tracing::info!(job = id.0, pid = ?handle.pid(), "job started");

    // RT1: a download is held to its cap while the tool writes, not only
    // once it has exited: the server decides how much it sends.
    let watch = meta
        .collect
        .as_ref()
        .map(|c| DirWatch::start(dir.to_path_buf(), c.max_bytes, handle.canceller()));
    let timeout = meta.timeout.or(cfg.timeout);
    let deadline = timeout.map(|t| Instant::now() + t);
    let mut timed_out = false;
    let mut live = LiveLine::default();
    loop {
        let first = tokio::select! {
            ev = handle.next_event() => ev,
            () = sleep_until_opt(deadline), if !timed_out => {
                timed_out = true;
                handle.cancel();
                continue;
            }
            () = sleep_until_opt(live.due()), if live.dirty => {
                live.announce(inner, id);
                continue;
            }
        };
        let Some(first) = first else { break };
        // Drain what is already there: one announcement per batch.
        let mut batch = Vec::new();
        let mut next = Some(first);
        let mut events = 0;
        while let Some(ev) = next.take() {
            events += 1;
            match ev {
                ToolEvent::Stdout(l) => {
                    live.ended(Stream::Stdout);
                    live.read(Stream::Stdout, &l);
                    batch.push((Stream::Stdout, l));
                }
                ToolEvent::Stderr(l) => {
                    live.ended(Stream::Stderr);
                    batch.push((Stream::Stderr, l));
                }
                ToolEvent::StdoutLive(l) => live.set(Stream::Stdout, &l, &meta.redactions),
                ToolEvent::StderrLive(l) => live.set(Stream::Stderr, &l, &meta.redactions),
                ToolEvent::Error(e) => batch.push((Stream::Info, e)),
                ToolEvent::Exited(_) => {}
            }
            if batch.len() < BATCH_LINES && events < BATCH_LINES * 4 {
                next = handle.events_mut().try_recv().ok();
            }
        }
        emit(inner, id, batch, transcript);
        if live.dirty && live.due().is_none_or(|d| d <= Instant::now()) {
            live.announce(inner, id);
        }
    }
    let run = handle.wait().await;
    let over_cap = watch.is_some_and(|w| w.over());
    // The process is gone: its secret files go now, before the output is
    // read and parsed.
    drop(secret_files);
    let run = match run {
        Ok(run) => run,
        Err(e) => return Outcome::failed(redact_str(&e.to_string(), &meta.redactions)),
    };
    let exit = run.exit;
    let cancelled = exit.cancelled && !timed_out && !over_cap;
    let mut outcome = Outcome {
        state: if timed_out || over_cap {
            JobState::Failed
        } else if cancelled {
            JobState::Cancelled
        } else if exit.success {
            JobState::Done
        } else {
            JobState::Failed
        },
        exit_code: exit.code,
        signal: exit.signal,
        timed_out,
        cancelled,
        error: None,
        output: Vec::new(),
        transcript: Vec::new(),
        parsed: Vec::new(),
        truncated: false,
    };
    let note = if timed_out {
        format!(
            "Timed out after {} s · stopped",
            timeout.map_or(0, |t| t.as_secs())
        )
    } else if cancelled {
        "Cancelled".to_owned()
    } else if over_cap {
        "Stopped: the download passed its size cap".to_owned()
    } else {
        match (exit.code, exit.signal) {
            (Some(c), _) => format!("Exited with code {c}"),
            (None, Some(s)) => format!("Killed by signal {s}"),
            (None, None) => "Exited".to_owned(),
        }
    };
    emit(inner, id, vec![(Stream::Info, note)], transcript);

    // RT8: what the file browser's parser reads (never stored or shown).
    let mut unmasked = None;
    match inner.runner.results(&spec, run).await {
        Ok(captured) => {
            if meta.browse && !meta.redactions.is_empty() {
                unmasked = Some(captured.bytes.clone());
            }
            outcome.truncated = captured.truncated;
            outcome.output = if meta.redactions.is_empty() {
                captured.bytes
            } else {
                // Up to `output_cap` bytes: off the async threads.
                let redactions = meta.redactions.clone();
                let bytes = captured.bytes;
                let cut = captured.truncated;
                tokio::task::spawn_blocking(move || {
                    let out = redact_bytes(&bytes, &redactions);
                    if cut {
                        redact_cut_tail(out, &redactions)
                    } else {
                        out
                    }
                })
                .await
                .unwrap_or_default()
            };
        }
        Err(e) => {
            // No output file: a cancelled or failed run often never wrote it.
            if outcome.state == JobState::Done {
                outcome.error = Some(format!("no output: {e}"));
            }
        }
    }
    if let (Some(parser), false) = (meta.parser.clone(), outcome.output.is_empty()) {
        let mut bytes = unmasked.unwrap_or_else(|| outcome.output.clone());
        // Half a host name is another host: a run that was cut off ends at
        // its last whole line.
        let cut_off =
            outcome.truncated || outcome.timed_out || outcome.cancelled || outcome.signal.is_some();
        if cut_off && parser.line_based() {
            let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
            bytes.truncate(whole);
        }
        let redactions = meta.redactions.clone();
        let parsed = tokio::task::spawn_blocking(move || {
            parser
                .parse(&bytes)
                .map(|r| parser.into_discoveries(&r))
                .map(|d| {
                    if redactions.is_empty() {
                        return (d, 0);
                    }
                    let n = d.len();
                    let kept = redact_discoveries(d, &redactions);
                    let lost = n - kept.len();
                    (kept, lost)
                })
                // A parse error may quote the (decoded) output.
                .map_err(|e| redact_str(&e.to_string(), &redactions))
        })
        .await;
        match parsed {
            Ok(Ok((mut d, lost))) => {
                if lost > 0 {
                    outcome.error = Some(format!(
                        "{lost} results could not be kept: masking the credential's secret broke them"
                    ));
                }
                // RT4: a run that was stopped, failed or cut may have
                // printed half a folder.
                if outcome.state != JobState::Done || outcome.truncated {
                    not_whole(&mut d);
                }
                if let Some(note) = left_out(&d) {
                    emit(inner, id, vec![(Stream::Info, note)], transcript);
                }
                outcome.parsed = d;
            }
            Ok(Err(e)) => {
                if outcome.state == JobState::Done {
                    outcome.error = Some(format!("could not parse the output: {e}"));
                }
            }
            Err(e) => outcome.error = Some(format!("parser failed: {e}")),
        }
    }
    if let (Some(c), true) = (&meta.collect, over_cap) {
        let e = crate::rtree::evidence::EvidenceError::TooLarge(c.max_bytes);
        outcome.error = Some(format!("not kept: {e}"));
    }
    // MAP-SRC: a file the run left for hexe (one download) goes to the
    // evidence folder, hashed, before the job directory is deleted.
    if let (Some(c), JobState::Done) = (meta.collect.clone(), outcome.state) {
        let src = dir.join(&c.file);
        let (host, port, proto) = (c.what.host.clone(), c.what.port, c.proto);
        // RT3: a file is there, but did all of it arrive?
        let broke = crate::tools::nxc_transfer_failure(&outcome.output, proto, &host, port);
        let got = tokio::task::spawn_blocking(move || {
            use crate::rtree::evidence;
            let len = std::fs::symlink_metadata(&src).map_or(0, |m| m.len());
            let short = shortfall(len, c.expect, broke.as_deref());
            if len == 0 && broke.is_some() && short.is_some() {
                // The tool made the file and got nothing for it.
                return Err(evidence::EvidenceError::Missing);
            }
            let rel = match short {
                Some(_) => evidence::incomplete_rel(&c.rel),
                None => c.rel,
            };
            evidence::collect(&src, &c.evidence_root, &rel, c.max_bytes)
                .map(|kept| (kept, c.what, short))
        })
        .await;
        match got {
            // Never recorded as the file's download: what is there is not
            // the file.
            Ok(Ok((kept, _, Some(why)))) => {
                let text = format!("incomplete: {why} · what arrived is in {}", kept.file);
                let note = format!("{text} · sha256 {}", kept.sha256);
                emit(inner, id, vec![(Stream::Info, note)], transcript);
                outcome.error = Some(text);
            }
            Ok(Ok((kept, mut what, None))) => {
                what.sha256 = kept.sha256;
                what.len = kept.len;
                what.file = kept.file;
                let note = format!("Kept as evidence · {} · sha256 {}", what.file, what.sha256);
                emit(inner, id, vec![(Stream::Info, note)], transcript);
                outcome.parsed.push(Discovery::Download(Box::new(what)));
            }
            Ok(Err(e)) => {
                use crate::rtree::evidence::EvidenceError;
                let status = crate::tools::nxc_get_failure(&outcome.output, proto, &host, port);
                let why = match (&e, status) {
                    (EvidenceError::Missing, Some(s)) => format!("not downloaded: {s}"),
                    _ => format!("not kept: {e}"),
                };
                emit(inner, id, vec![(Stream::Info, why.clone())], transcript);
                outcome.error = Some(why);
            }
            Err(e) => outcome.error = Some(format!("keeping the download failed: {e}")),
        }
    }
    outcome
}

/// Why the `len` bytes a download left are not the whole file, if they are
/// not: fewer than the listing said, or the tool reported a failure
/// (`broke`) and the listing's size does not prove it wrong.
fn shortfall(len: u64, expect: Option<u64>, broke: Option<&str>) -> Option<String> {
    match (expect, broke) {
        (Some(e), _) if len < e => Some(match broke {
            Some(b) => format!("{len} of {e} bytes ({b})"),
            None => format!("{len} of {e} bytes"),
        }),
        (Some(e), _) if len == e => None,
        (_, Some(b)) => Some(format!("{len} bytes ({b})")),
        (_, None) => None,
    }
}

/// What the job's output says when its results were cut at a cap.
fn left_out(parsed: &[Discovery]) -> Option<String> {
    parsed.iter().find_map(|d| match d {
        Discovery::Dropped {
            what,
            count,
            reason: crate::tools::DropReason::Capped,
        } if *count > 0 => {
            let kept = parsed.iter().filter(|d| d.is_result()).count();
            Some(format!(
                "Results cut: the first {kept} kept, {count} {what} left out"
            ))
        }
        _ => None,
    })
}

/// Marks every folder listing in `parsed` as not the whole folder.
fn not_whole(parsed: &mut [Discovery]) {
    use crate::rtree::Outcome as Listed;
    for d in parsed {
        if let Discovery::RemoteListing(f) = d {
            if f.listing.outcome == Listed::Complete {
                f.listing.outcome = Listed::Partial;
            }
        }
    }
}

/// How often [`DirWatch`] looks.
const WATCH_INTERVAL: Duration = Duration::from_millis(100);
/// What a download job may write beside its file (nxc's own home, logs).
const WATCH_SLACK: u64 = 16 << 20;
/// Most directory entries one look reads; more is over the cap too.
const WATCH_ENTRIES: usize = 10_000;

/// Watches a download job's directory while the tool runs and kills the
/// run once it holds more than the cap (RT1). Stops when dropped.
struct DirWatch {
    over: Arc<std::sync::atomic::AtomicBool>,
    task: tokio::task::JoinHandle<()>,
}

impl DirWatch {
    fn start(dir: PathBuf, max_bytes: u64, cancel: crate::tools::RunCanceller) -> Self {
        let over = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&over);
        let max = max_bytes.saturating_add(WATCH_SLACK);
        let task = tokio::spawn(async move {
            loop {
                tokio::time::sleep(WATCH_INTERVAL).await;
                let dir = dir.clone();
                let past = tokio::task::spawn_blocking(move || dir_over(&dir, max_bytes, max))
                    .await
                    .unwrap_or(false);
                if past {
                    flag.store(true, Ordering::Release);
                    // No grace: every second of it is written to the disk.
                    cancel.kill();
                    return;
                }
            }
        });
        Self { over, task }
    }

    fn over(&self) -> bool {
        self.over.load(Ordering::Acquire)
    }
}

impl Drop for DirWatch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Whether one file below `dir` is over `file_max` bytes, or all of them
/// together over `total_max`. Links are not followed.
fn dir_over(dir: &Path, file_max: u64, total_max: u64) -> bool {
    let mut total = 0u64;
    let mut seen = 0usize;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            seen += 1;
            // `DirEntry::metadata` does not follow a link.
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                stack.push(e.path());
            } else {
                total = total.saturating_add(m.len());
            }
            if seen > WATCH_ENTRIES || (m.is_file() && m.len() > file_max) || total > total_max {
                return true;
            }
        }
    }
    false
}

/// The output line and the short error of a job whose process did not
/// start. A missing binary teaches (`nmap is not installed …`, error
/// `not installed`); other errors lose Rust's ` (os error N)` tail.
fn spawn_failure(e: &crate::tools::ToolError, tool: &str) -> (String, String) {
    use crate::tools::ToolError;
    match e {
        ToolError::Spawn { source, .. } if source.kind() == std::io::ErrorKind::NotFound => (
            format!(
                "{tool} is not installed (not found on PATH) · install it, then r runs the job again"
            ),
            "not installed".to_owned(),
        ),
        ToolError::Spawn { program, source } => {
            let why = plain_io_error(source);
            let text = format!("could not start {}: {why}", program.display());
            (text.clone(), text)
        }
        other => (other.to_string(), other.to_string()),
    }
}

/// An I/O error in plain words: the OS text without Rust's
/// ` (os error N)` and anything after it (`tempfile` appends the path,
/// which the caller names itself).
fn plain_io_error(e: &std::io::Error) -> String {
    let why = e.to_string();
    match why.find(" (os error ") {
        Some(at) => why.get(..at).unwrap_or(&why).to_owned(),
        None => why,
    }
}

/// Results with every secret replaced (through their JSON form).
fn redact_discoveries(
    parsed: Vec<Discovery>,
    redactions: &[super::model::Redaction],
) -> Vec<Discovery> {
    // S6: every string of the JSON tree, not its text: a secret holding
    // `"` or `\` is escaped in the text and would not match there, and a
    // label with `"` must not break the document.
    parsed
        .into_iter()
        .filter_map(|d| match d {
            // RT8: the root, the folder, the account and the shape are
            // HEXE's own; only what the tool printed can hold a secret.
            Discovery::RemoteListing(mut f) => {
                for e in &mut f.listing.entries {
                    e.name = redact_str(&e.name, redactions);
                }
                if let Some(e) = &mut f.listing.error {
                    *e = redact_str(e, redactions);
                }
                Some(Discovery::RemoteListing(f))
            }
            d => {
                let mut tree = serde_json::to_value(&d).ok()?;
                redact_json(&mut tree, redactions);
                serde_json::from_value(tree).ok()
            }
        })
        .collect()
}

/// Replaces every secret in every string value of `v`. Keys and the
/// `kind` tag are [`Discovery`]'s own names, never tool data: left alone,
/// so a short secret (`ab`) cannot break the shape and lose the results.
fn redact_json(v: &mut serde_json::Value, redactions: &[super::model::Redaction]) {
    use serde_json::Value;
    match v {
        Value::String(s) => {
            let r = redact_str(s, redactions);
            if r != *s {
                *s = r;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| redact_json(x, redactions)),
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                if k != "kind" {
                    redact_json(x, redactions);
                }
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

async fn sleep_until_opt(deadline: Option<Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(d).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// User decision (S7): nxc (by name, or any job asking) gets a private
    /// home; `HOME`/`NXC_PATH` the spec set are replaced, not doubled.
    #[test]
    fn nxc_gets_a_private_home_in_the_job_dir() {
        let meta = |private| {
            let mut m = super::super::JobMeta::new("a", "a", "t", Vec::new(), JobScope::allowed());
            m.private_home = private;
            m
        };
        let iso = super::super::model::isolates_home;
        assert!(iso(&meta(false), Path::new("nxc")));
        assert!(iso(&meta(false), Path::new("/opt/nxc/bin/netexec")));
        assert!(!iso(&meta(false), Path::new("nmap")));
        assert!(!iso(&meta(false), Path::new("/home/u/nxc-wrapper")));
        assert!(iso(&meta(true), Path::new("/home/u/nxc-wrapper")));

        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let mut spec = CommandSpec::new("nxc");
        spec.env.push(("HOME".into(), "/home/real".into()));
        spec.env.push(("KEEP".into(), "1".into()));
        let spec = private_home(spec, dir.path(), Some("/home/real/.local".into()))
            .unwrap_or_else(|e| panic!("{e}"));
        let home = dir.path().join(PRIVATE_HOME);
        let get = |k: &str| {
            let v: Vec<&str> = spec
                .env
                .iter()
                .filter(|(n, _)| n == k)
                .map(|(_, v)| v.as_str())
                .collect();
            v
        };
        assert_eq!(get("HOME"), [home.to_str().unwrap_or_default()]);
        assert_eq!(
            get("NXC_PATH"),
            [home.join(".nxc").to_str().unwrap_or_default()]
        );
        assert_eq!(get("PYTHONUSERBASE"), ["/home/real/.local"]);
        assert_eq!(get("KEEP"), ["1"]);
        assert!(home.join(".nxc").is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&home)
                .map(|m| m.permissions().mode() & 0o777)
                .unwrap_or(0);
            assert_eq!(mode, 0o700);
        }
        // Without a user base nothing is invented.
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let spec = private_home(CommandSpec::new("nxc"), dir.path(), None)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(!spec.env.iter().any(|(k, _)| k == "PYTHONUSERBASE"));
    }

    /// QA S6: a secret holding JSON metacharacters (`"`, `\`) is escaped
    /// in the results' JSON text, so a text-level scrub missed it; and a
    /// label with `"` broke the document (results lost).
    #[test]
    fn a_short_or_broken_transfer_is_not_the_whole_file() {
        assert_eq!(shortfall(10, Some(10), None), None);
        assert_eq!(shortfall(10, Some(10), Some("STATUS_X")), None);
        assert_eq!(shortfall(10, None, None), None);
        // It grew since the listing.
        assert_eq!(shortfall(11, Some(10), None), None);
        assert!(shortfall(4, Some(10), None).is_some_and(|w| w.contains("4 of 10")));
        assert!(shortfall(4, None, Some("STATUS_X")).is_some_and(|w| w.contains("STATUS_X")));
    }

    /// RT8: a password that is also a folder's name, or part of the
    /// account's or of HEXE's own words, changes only what the tool printed.
    #[test]
    fn scrubbing_leaves_the_requests_own_names_alone() {
        use crate::rtree::{Entry, EntryKind, Filed, Listing, RootKind};
        for pw in ["Backups", "backup", "smb", "complete"] {
            let secret = crate::creds::Secret::new(pw);
            let redactions = crate::creds::scrub_list(&secret, "pw", "u", "");
            let filed = Filed {
                host: "127.0.0.3".into(),
                port: 445,
                tree: RootKind::SmbShare,
                root: "Backups".into(),
                listing: Listing {
                    dir: vec!["Backups".into()],
                    identity: Some("corp\\svc_backup".into()),
                    entries: vec![Entry {
                        name: format!("x {pw} y"),
                        kind: EntryKind::File,
                        size: None,
                        mtime: None,
                    }],
                    ..Listing::default()
                },
            };
            let mut want = filed.clone();
            want.listing.entries[0].name = "x «cred:pw» y".into();
            let out =
                redact_discoveries(vec![Discovery::RemoteListing(Box::new(filed))], &redactions);
            assert_eq!(out, [Discovery::RemoteListing(Box::new(want))], "{pw}");
        }
    }

    #[test]
    fn a_run_that_did_not_finish_reports_no_whole_folder() {
        use crate::rtree::{Filed, Listing, Outcome as Listed, RootKind};
        let mut d = vec![Discovery::RemoteListing(Box::new(Filed {
            host: "127.0.0.3".into(),
            port: 445,
            tree: RootKind::SmbShare,
            root: "S".into(),
            listing: Listing::default(),
        }))];
        not_whole(&mut d);
        match d.first() {
            Some(Discovery::RemoteListing(f)) => assert_eq!(f.listing.outcome, Listed::Partial),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn results_are_scrubbed_string_by_string() {
        let secret = crate::creds::Secret::new(r#"p"w\d{1}$&*"#);
        let redactions = crate::creds::scrub_list(&secret, r#"lab "x""#, "u", "");
        let parsed = vec![
            Discovery::Subdomain {
                name: format!("a{}b", secret.expose()),
                source: Some(secret.expose().to_owned()),
            },
            Discovery::Host {
                name: None,
                ip: Some(
                    "192.0.2.1"
                        .parse()
                        .unwrap_or(std::net::Ipv4Addr::LOCALHOST.into()),
                ),
            },
        ];
        // A short secret that is also part of a tag (`subdomain`) or a
        // field name (`name`) keeps the shape; only values change.
        let short = crate::creds::scrub_list(&crate::creds::Secret::new("am"), "s", "", "");
        let kept = redact_discoveries(parsed.clone(), &short);
        assert_eq!(kept.len(), 2, "{kept:?}");
        match kept.first() {
            Some(Discovery::Subdomain { name, source }) => {
                assert!(!name.contains("am"), "{name}");
                assert!(!source.as_deref().unwrap_or_default().contains("am"));
            }
            other => panic!("{other:?}"),
        }
        let out = redact_discoveries(parsed, &redactions);
        assert_eq!(out.len(), 2, "the results survive");
        let shown = format!("{out:?}");
        assert!(
            !shown.contains(r#"p"w"#) && !shown.contains(r#"p\"w"#),
            "{shown}"
        );
        match out.first() {
            Some(Discovery::Subdomain { name, source }) => {
                assert_eq!(name, r#"a«cred:lab "x"»b"#);
                assert_eq!(source.as_deref(), Some(r#"«cred:lab "x"»"#));
            }
            other => panic!("{other:?}"),
        }
    }

    fn cred_request(
        args: &[&str],
        secret: &str,
        argv: Vec<usize>,
        files: Vec<usize>,
        env: Option<&str>,
    ) -> JobRequest {
        let mut req = JobRequest::new(
            CommandSpec::new("nxc").args(args.iter().copied()),
            super::super::JobMeta::new(
                "t",
                "t",
                "192.0.2.1",
                vec!["192.0.2.1".into()],
                super::super::JobScope::allowed(),
            ),
        );
        let s = crate::creds::Secret::new(secret);
        req.meta
            .redactions
            .extend(crate::creds::scrub_list(&s, "alice-pw", "alice", ""));
        req.meta.secrets.push(super::super::model::JobSecret {
            secret: s,
            label: "alice-pw".into(),
            file_args: files,
            argv_args: argv,
            env: env.map(str::to_owned),
        });
        req
    }

    /// QA-178: a `secret_env` credential is stored as `«cred:<label>»`,
    /// like the run dialog shows it, not the generic `«redacted»`; so are
    /// an argv secret after `--password` and a file argument.
    #[test]
    fn secret_env_is_stored_with_its_label() {
        let req = cred_request(
            &[
                "smb",
                "192.0.2.1",
                "--password",
                "{creds.password}",
                "-p",
                "{creds.file}",
            ],
            "CANARY-env-1",
            vec![3],
            vec![5],
            Some("NXC_SECRET"),
        );
        let shown = req.display_command();
        assert!(shown.contains("NXC_SECRET='«cred:alice-pw»'"), "{shown}");
        assert!(shown.contains("--password '«cred:alice-pw»'"), "{shown}");
        assert!(shown.contains("-p '«cred-file:alice-pw»'"), "{shown}");
        assert!(!shown.contains("«redacted»"), "{shown}");
        assert!(!shown.contains("CANARY"), "{shown}");
        let argv = req.argv_redacted().join(" ");
        assert!(argv.contains("«cred:alice-pw»"), "{argv}");
        assert!(!argv.contains("CANARY"), "{argv}");
    }

    /// Tester (S6): a secret starting with `-` alone in an argument is
    /// refused; `--opt=<secret>` is fine. A secret with a line break is
    /// refused for file delivery. The reason never quotes the secret.
    #[test]
    fn secret_shapes_tools_would_misread_are_refused() {
        let bare = cred_request(
            &["smb", "{creds.password}"],
            "-oX-evil",
            vec![1],
            vec![],
            None,
        );
        let why = unsafe_secret_shape(&bare).err().unwrap_or_default();
        assert!(why.contains("starts with '-'"), "{why}");
        assert!(!why.contains("evil"), "{why}");
        let joined = cred_request(
            &["smb", "--password={creds.password}"],
            "-oX-evil",
            vec![1],
            vec![],
            None,
        );
        assert!(unsafe_secret_shape(&joined).is_ok());
        let lines = cred_request(
            &["-p", "{creds.file}"],
            "a-pass\nb-pass",
            vec![],
            vec![1],
            None,
        );
        let why = unsafe_secret_shape(&lines).err().unwrap_or_default();
        assert!(why.contains("line break"), "{why}");
        assert!(!why.contains("b-pass"), "{why}");
        let env = cred_request(&["smb"], "a-pass\nb-pass", vec![], vec![], Some("NXC_X"));
        assert!(
            unsafe_secret_shape(&env).is_ok(),
            "env delivery is one value"
        );
    }

    /// QA S6: delivered secrets are wiped from hexe's copy of the spec.
    #[test]
    fn delivered_secrets_are_wiped_from_the_spec() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let spec = CommandSpec::new("tool").args(["-p", crate::creds::SECRET_MARKER, "x"]);
        let secrets = vec![super::super::model::JobSecret {
            secret: crate::creds::Secret::new("CANARY-wipe"),
            label: "l".into(),
            file_args: Vec::new(),
            argv_args: vec![1],
            env: Some("TOOL_PW".into()),
        }];
        let (mut spec, files) =
            deliver_secrets(spec, &secrets, dir.path()).unwrap_or_else(|e| panic!("{e}"));
        assert!(files.is_empty());
        assert_eq!(spec.args[1], "CANARY-wipe");
        assert!(spec
            .env
            .iter()
            .any(|(k, v)| k == "TOOL_PW" && v == "CANARY-wipe"));
        wipe_secret_args(&mut spec, &secrets);
        assert!(!format!("{spec:?}").contains("CANARY"), "{spec:?}");
        assert_eq!(spec.args[2], "x");
    }

    #[test]
    fn output_file_is_resolved_inside_the_job_dir() {
        let dir = Path::new("/run/job-1");
        let mut spec = CommandSpec::new("ffuf").args(["-o", OUTPUT_FILE, "x={output_file}"]);
        spec.output = OutputSource::File(OUTPUT_FILE.into());
        let r = resolve_spec(&spec, dir).unwrap();
        assert_eq!(r.args, ["-o", "/run/job-1/output", "x=/run/job-1/output"]);
        assert_eq!(r.output, OutputSource::File("/run/job-1/output".into()));
        spec.output = OutputSource::File("report.json".into());
        let r = resolve_spec(&spec, dir).unwrap();
        assert_eq!(
            r.output,
            OutputSource::File("/run/job-1/report.json".into())
        );
        spec.output = OutputSource::File("/abs/x.json".into());
        assert_eq!(
            resolve_spec(&spec, dir).unwrap().output,
            OutputSource::File("/abs/x.json".into())
        );
    }

    /// QA-155: no `(os error N)` and no path tail in the reason.
    #[test]
    fn io_errors_read_as_plain_words() {
        let e = std::io::Error::from_raw_os_error(2);
        assert_eq!(plain_io_error(&e), "No such file or directory");
        let wrapped = std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "No such file or directory (os error 2) at path \"/x/hexe-job-1\"",
        );
        assert_eq!(plain_io_error(&wrapped), "No such file or directory");
        let other = std::io::Error::other("disk on fire");
        assert_eq!(plain_io_error(&other), "disk on fire");
    }

    /// Makes a `hexe-job-*` directory 0700 under `root` holding a stand-in
    /// credential file, and returns its path.
    #[cfg(target_os = "linux")]
    fn seed_job_dir(root: &Path, name: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let job = root.join(format!("hexe-job-{name}"));
        std::fs::create_dir(&job).unwrap_or_else(|e| panic!("{e}"));
        std::fs::set_permissions(&job, std::fs::Permissions::from_mode(0o700))
            .unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(
            job.join(format!("{}0", crate::creds::FILE_PREFIX)),
            b"hunter2",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        job
    }

    /// Sets `path`'s mtime `secs` seconds into the past, so the sweep's
    /// age check treats it as old.
    #[cfg(target_os = "linux")]
    fn backdate(path: &Path, secs: i64) {
        use rustix::fs::{utimensat, AtFlags, Timestamps, CWD};
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let ts = rustix::fs::Timespec {
            tv_sec: now - secs,
            tv_nsec: 0,
        };
        utimensat(
            CWD,
            path,
            &Timestamps {
                last_access: ts,
                last_modification: ts,
            },
            AtFlags::empty(),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    }

    /// Follow-up to the rtree review: a leftover job directory whose owner
    /// file names a pid that a different, still-live process now has (the
    /// pid was reused) is swept, so its credential file does not survive.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_reused_pid_does_not_spare_a_leftover_job_dir() {
        let root = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let job = seed_job_dir(root.path(), "reused");
        // A live process stands in for one that took the crashed hexe's
        // pid; the owner's start time no longer matches it.
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap_or_else(|e| panic!("{e}"));
        let pid = child.id();
        std::fs::write(
            job.join(OWNER_FILE),
            format!("{pid} {} 1", boot_id().unwrap_or_else(|| "?".to_owned())),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(sweep_stale_job_dirs(Some(root.path())), 1);
        assert!(!job.exists(), "the leftover directory is gone");
        let _ = child.kill();
        let _ = child.wait();
        // Our own number, from an earlier process or an earlier boot.
        let me = std::process::id();
        let start = proc_starttime(me).unwrap_or_else(|| panic!("no start time"));
        let boot = boot_id().unwrap_or_else(|| panic!("no boot id"));
        for (name, owner, swept) in [
            ("earlier", format!("{me} {boot} 1"), 1),
            ("reboot", format!("{me} another-boot {start}"), 1),
            ("ours", owner_stamp(), 0),
        ] {
            let job = seed_job_dir(root.path(), name);
            std::fs::write(job.join(OWNER_FILE), owner).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(sweep_stale_job_dirs(Some(root.path())), swept, "{name}");
        }
    }

    /// Follow-up to the rtree review: an owner file that was never written
    /// (empty, from a crash before the fsync) does not keep a leftover job
    /// directory forever; once it is old enough the sweep removes it.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_empty_owner_file_does_not_keep_a_dir_forever() {
        let root = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        // Fresh: an empty owner file could still be a dir being created.
        let fresh = seed_job_dir(root.path(), "fresh");
        std::fs::write(fresh.join(OWNER_FILE), b"").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(sweep_stale_job_dirs(Some(root.path())), 0);
        assert!(fresh.exists(), "a fresh empty-owner dir is spared");
        // Old: the same, backdated well past the age bound, is swept.
        backdate(&fresh, STALE_OWNER_AGE.as_secs() as i64 + 60);
        assert_eq!(sweep_stale_job_dirs(Some(root.path())), 1);
        assert!(!fresh.exists(), "an old empty-owner dir is gone");
    }
}
