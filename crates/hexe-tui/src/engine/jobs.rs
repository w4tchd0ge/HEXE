//! Jobs (S4): the engine side of [`EngineHandle::jobs`].
//!
//! The engine owns one [`JobManager`] for the open project, persisting to
//! the one engagement DB (the history file). Calls on [`JobsApi`] return a [`RequestId`] at once
//! and answer with one [`EngineNotice::Jobs`] (a [`JobsReply`] or error
//! text worded for a toast); [`JobsApi::cancel`] answers directly.
//!
//! # Live output (G4-UI)
//!
//! The manager's job tasks read every tool's output as it comes and keep
//! a bounded scrollback, so a tool is never stalled by the UI. Their
//! [`JobEvent`]s go to one forwarding task ([`forward_jobs`]) that keeps a
//! bounded buffer of output lines and hands them to the UI as
//! [`EngineNotice::JobOutput`] whenever the channel has room (waiting for
//! room, never dropping into the notice counters). State changes are
//! delivered in order with the lines ([`EngineNotice::JobChanged`]), and so
//! is a finished nmap job's import into the assets
//! ([`EngineNotice::JobImported`], L1; before the job's final row); a
//! job's line in progress ([`EngineNotice::JobLive`], L2) replaces its
//! own notice still waiting, so a slow UI gets the newest one. When
//! the buffer overflows or the broadcast lags, buffered lines are thrown
//! away and one [`EngineNotice::JobsResync`] tells the Jobs panel to
//! re-list and re-read the shown job's output.

use std::collections::VecDeque;

use hexe_core::jobs::{
    JobError, JobEvent, JobId, JobManager, JobRecord, JobRequest, JobSummary, OutputPage,
};
use tokio::sync::broadcast::{self, error::RecvError};

use super::notice::{EngineNotice, NoticeTx, RequestId};
use super::EngineHandle;

/// Stored jobs the panel lists (the newest).
pub const LIST_LIMIT: usize = 500;
/// Output lines the forwarder holds while the UI channel is full.
pub const FORWARD_BUFFER: usize = 20_000;

/// What a jobs request produced.
#[derive(Debug, Clone)]
pub enum JobsReply {
    /// [`JobsApi::list`]: newest first.
    List(Vec<JobSummary>),
    /// [`JobsApi::submit`]: queued with this id.
    Submitted(JobId),
    /// [`JobsApi::output`]: the tail of a job's output.
    Output {
        /// The job.
        id: JobId,
        /// The lines.
        page: OutputPage,
    },
    /// [`JobsApi::record`]: a job with its results.
    Record(Box<JobRecord>),
    /// [`JobsApi::rerun_request`]: the command to run again (scope not
    /// vetted yet).
    Rerun {
        /// The job it repeats.
        from: JobId,
        /// The request.
        request: Box<JobRequest>,
    },
}

/// Request-id access to the jobs manager ([`EngineHandle::jobs`]).
#[derive(Debug, Clone, Copy)]
pub struct JobsApi<'a> {
    handle: &'a EngineHandle,
}

impl<'a> JobsApi<'a> {
    pub(super) fn new(handle: &'a EngineHandle) -> Self {
        Self { handle }
    }

    fn manager(&self) -> &JobManager {
        &self.handle.inner.jobs
    }

    fn spawn<F, Fut>(&self, f: F) -> RequestId
    where
        F: FnOnce(JobManager) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<JobsReply, JobError>> + Send + 'static,
    {
        let request = self.handle.next_request();
        let jobs = self.manager().clone();
        let ui = self.handle.inner.ui.clone();
        tokio::spawn(async move {
            let result = f(jobs).await.map_err(|e| e.to_string());
            ui.deliver(EngineNotice::Jobs { request, result }).await;
        });
        request
    }

    /// Queues `request` after checking it against the scope as it is at
    /// this moment ([`JobManager::submit_vetted`]): `Denied` never runs and
    /// a verdict that got stricter since the confirmation is refused.
    pub fn submit(&self, request: JobRequest) -> RequestId {
        // External tools would leave the machine (Q7).
        if let Err(why) = self.handle.refuse_in_example("External tools are") {
            return self.spawn(move |_| async move { Err(JobError::InvalidCommand(why)) });
        }
        let scope = self.handle.scope().clone();
        self.spawn(move |m| async move {
            m.submit_vetted(request, &scope)
                .await
                .map(JobsReply::Submitted)
        })
    }

    /// Cancels job `id` (see [`JobManager::cancel`]); false if it had
    /// already finished.
    pub fn cancel(&self, id: JobId) -> Result<bool, String> {
        self.manager().cancel(id).map_err(|e| e.to_string())
    }

    /// The jobs to list.
    pub fn list(&self) -> RequestId {
        self.spawn(|m| async move { m.list(LIST_LIMIT).await.map(JobsReply::List) })
    }

    /// The tail of job `id`'s output.
    pub fn output(&self, id: JobId) -> RequestId {
        self.spawn(move |m| async move {
            m.output(id)
                .await
                .map(|page| JobsReply::Output { id, page })
        })
    }

    /// Job `id` with its results.
    pub fn record(&self, id: JobId) -> RequestId {
        self.spawn(
            move |m| async move { m.record(id).await.map(|r| JobsReply::Record(Box::new(r))) },
        )
    }

    /// Job `id` with its results, without its output (answered by
    /// [`JobsReply::Record`]).
    pub fn results(&self, id: JobId) -> RequestId {
        self.spawn(
            move |m| async move { m.results(id).await.map(|r| JobsReply::Record(Box::new(r))) },
        )
    }

    /// The command to run job `id` again.
    pub fn rerun_request(&self, id: JobId) -> RequestId {
        self.spawn(move |m| async move {
            m.rerun_request(id).await.map(|r| JobsReply::Rerun {
                from: id,
                request: Box::new(r),
            })
        })
    }
}

/// Forwards the manager's events to the UI (see the module docs).
pub(super) async fn forward_jobs(mut events: broadcast::Receiver<JobEvent>, ui: NoticeTx) {
    let mut pending: VecDeque<EngineNotice> = VecDeque::new();
    let mut buffered = 0usize;
    loop {
        tokio::select! {
            biased;
            ev = events.recv() => match ev {
                Ok(JobEvent::Output { id, lines }) => {
                    buffered += lines.len();
                    // Consecutive batches of one job travel as one notice.
                    match pending.back_mut() {
                        Some(EngineNotice::JobOutput { id: last, lines: l }) if *last == id => {
                            l.extend(lines);
                        }
                        _ => pending.push_back(EngineNotice::JobOutput { id, lines }),
                    }
                    if buffered > FORWARD_BUFFER {
                        // The UI is far behind: start over from the manager.
                        pending.retain(|p| {
                            matches!(
                                p,
                                EngineNotice::JobChanged(_)
                                    | EngineNotice::JobImported { .. }
                                    | EngineNotice::JobLive { .. }
                            )
                        });
                        pending.push_back(EngineNotice::JobsResync);
                        buffered = 0;
                    }
                }
                Ok(JobEvent::Changed(s)) => pending.push_back(EngineNotice::JobChanged(s)),
                Ok(JobEvent::Imported { id, result }) => {
                    pending.push_back(EngineNotice::JobImported { id, result: result.map(Box::new) });
                }
                Ok(JobEvent::Live { id, live }) => {
                    // Only the newest line of a job matters: replace one
                    // still waiting.
                    let waiting = pending.iter_mut().find_map(|p| match p {
                        EngineNotice::JobLive { id: j, live: l } if *j == id => Some(l),
                        _ => None,
                    });
                    match waiting {
                        Some(l) => *l = live,
                        None => pending.push_back(EngineNotice::JobLive { id, live }),
                    }
                }
                Err(RecvError::Lagged(n)) => {
                    tracing::debug!(missed = n, "jobs forwarder lagged; resync");
                    pending.retain(|p| {
                            matches!(
                                p,
                                EngineNotice::JobChanged(_)
                                    | EngineNotice::JobImported { .. }
                                    | EngineNotice::JobLive { .. }
                            )
                        });
                    pending.push_back(EngineNotice::JobsResync);
                    buffered = 0;
                }
                Err(RecvError::Closed) => break,
            },
            permit = ui.reserve(), if !pending.is_empty() => {
                let Some(permit) = permit else { return };
                if let Some(notice) = pending.pop_front() {
                    if let EngineNotice::JobOutput { lines, .. } = &notice {
                        buffered = buffered.saturating_sub(lines.len());
                    }
                    permit.send(notice);
                    ui.note_delivered();
                }
            }
        }
    }
    // The manager is gone: hand over what is left.
    while let Some(n) = pending.pop_front() {
        if !ui.deliver(n).await {
            return;
        }
    }
}
