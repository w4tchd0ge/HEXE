//! Stored-input tracer wiring (SC8.c, `docs/design/scanner-checks-plan.md`
//! §31): the project's [`TracerBook`] on the history insert chain.
//!
//! A quick scan of a check that plants `{{canary}}` leaves a watch in the
//! book ([`TracerSlot::attach`]); its plants ride the task
//! ([`TracerSlot::plants_of`]) and the watch is rebuilt from them when the
//! project reopens ([`TracerSlot::rebuild`]). The slot sits **after** Canary
//! on the insert chain: a recorded, in-scope response that carries a
//! scan-owned token is judged there, and a surfacing reopens the task
//! (`late`), books the issue and tells the UI with
//! [`EngineNotice::ScanLate`].
//!
//! That notice is keyed by the **task**, not by a request id: a task
//! reopened after a restart has no live request, and the tracer's listen
//! window is the project's lifetime.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hexe_core::canary::CanaryEngine;
use hexe_core::history::{HistoryId, InsertObserver, ToolSource};
use hexe_core::http::{HttpMessage, MessageKind};
use hexe_core::net::Target;
use hexe_core::scanner::task::{unix_ms, ScanTask, TaskBook};
use hexe_core::scanner::{
    InsertionTarget, Issue, IssueKeyBase, PersistedPlant, ScanId, ScanRunner, Traced, TracerBook,
};
use hexe_core::scope::SharedScope;
use tokio::sync::mpsc;

use super::scanner::{issue_view, TaskSlot};
use super::{EngineNotice, NoticeTx};

/// The project's stored-input watches and what a surfacing needs: the
/// canary matcher, the scope, the task book and the way to the UI. Cheap to
/// clone.
#[derive(Clone)]
pub(super) struct TracerSlot {
    book: Arc<TracerBook>,
    canary: Arc<CanaryEngine>,
    scope: SharedScope,
    tasks: TaskSlot,
    /// Late notices on their way to the UI (delivered by a task of their
    /// own: an insert never waits for the UI). At most one or two per
    /// planted task, so the queue stays small.
    late: mpsc::UnboundedSender<EngineNotice>,
}

/// What a judged surfacing did to its task.
enum Reopened {
    /// The task is gone: its watch goes too.
    Gone,
    /// Nothing new (still running, or already reopened by as strong a hit).
    Known,
    /// The task as it is now: reopened, or raised by a stronger surfacing.
    Task(Box<ScanTask>),
}

impl TracerSlot {
    /// A slot over the project's canary matcher, scope and task book,
    /// reporting to `ui`. Must be called inside the runtime.
    pub(super) fn new(
        canary: Arc<CanaryEngine>,
        scope: SharedScope,
        tasks: TaskSlot,
        ui: NoticeTx,
    ) -> Self {
        let (late, mut rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some(notice) = rx.recv().await {
                if !ui.deliver(notice).await {
                    break;
                }
            }
        });
        Self {
            book: Arc::new(TracerBook::new()),
            canary,
            scope,
            tasks,
            late,
        }
    }

    /// Lets `runner` run checks that plant `{{canary}}`: the run leaves its
    /// watch here.
    pub(super) fn attach(&self, runner: ScanRunner) -> ScanRunner {
        runner.with_tracer(Arc::clone(&self.book), Arc::clone(&self.canary))
    }

    /// What task `scan`'s run planted, as the task book keeps it.
    pub(super) fn plants_of(&self, scan: &ScanId) -> Vec<PersistedPlant> {
        self.book.plants_of(scan)
    }

    /// Drops the watch (and the scan-owned canaries) of every task that is
    /// no longer in the task book.
    pub(super) fn prune(&self) {
        for scan in self.book.scans() {
            if self.tasks.lock().get(&scan).is_none() {
                self.book.remove(&scan, &self.canary);
            }
        }
    }

    /// Restores the watches of the stored tasks (project open), once the
    /// task book has loaded. A task whose marker already surfaced whole is
    /// not watched again. Returns how many watches were rebuilt.
    pub(super) async fn rebuild(&self) -> usize {
        self.tasks.wait_loaded().await;
        let tasks: Vec<ScanTask> = self
            .tasks
            .lock()
            .tasks()
            .iter()
            .filter(|t| still_watched(t))
            .cloned()
            .collect();
        if tasks.is_empty() {
            return 0;
        }
        let book = Arc::clone(&self.book);
        let canary = Arc::clone(&self.canary);
        // Rebuilding recompiles the automaton: off the async workers.
        tokio::task::spawn_blocking(move || book.rebuild(tasks.iter(), &canary))
            .await
            .unwrap_or(0)
    }

    /// Applies the surfacings the book judged on one row.
    fn judged(&self, traced: Vec<Traced>) {
        for t in traced {
            let task = match self.reopen(&t.scan, &t.issue) {
                Reopened::Gone => {
                    self.book.remove(&t.scan, &self.canary);
                    continue;
                }
                Reopened::Known => continue,
                Reopened::Task(task) => task,
            };
            // The whole marker came back: nothing stronger can follow, so
            // the watch (and its canaries) ends here. A token-only lead
            // keeps listening for the unencoded surfacing.
            if !still_watched(&task) {
                self.book.remove(&t.scan, &self.canary);
            }
            if let Some(key) = key_base(&task) {
                self.tasks.record_late_issue(&key, &t.issue);
            }
            let late_by_ms = u64::try_from(t.late_by.as_millis()).unwrap_or(u64::MAX);
            let _ = self.late.send(EngineNotice::ScanLate {
                task,
                issue: Box::new(issue_view(&t.issue)),
                late_by_ms,
            });
        }
    }

    /// Reopens task `scan` with the late `issue` (SC3's
    /// [`TaskBook::record_late`]), or raises a task a weaker surfacing
    /// already reopened. The book is written only when something changed.
    fn reopen(&self, scan: &ScanId, issue: &Issue) -> Reopened {
        let stronger = |t: &ScanTask| {
            t.late > 0 && t.spec.check_id == issue.check_id && t.worst < Some(issue.severity)
        };
        {
            let book = self.tasks.lock();
            let Some(task) = book.get(scan) else {
                return Reopened::Gone;
            };
            let first =
                task.state.finished() && task.late == 0 && task.spec.check_id == issue.check_id;
            if !first && !stronger(task) {
                return Reopened::Known;
            }
        }
        let now = unix_ms();
        let task = self.tasks.change(|book: &mut TaskBook| {
            if book.record_late(scan, issue, now) {
                return book.get(scan).cloned();
            }
            if !book.get(scan).is_some_and(stronger) {
                return None;
            }
            book.update(scan, |t| {
                t.issues = t.issues.saturating_add(1);
                t.worst = Some(issue.severity);
                t.late = t.late.saturating_add(1);
                t.late_ms = Some(now);
            })
        });
        task.map_or(Reopened::Known, |t| Reopened::Task(Box::new(t)))
    }

    fn observe(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        at: SystemTime,
        request: &[u8],
        response: Option<&[u8]>,
    ) {
        if self.book.is_empty() {
            return;
        }
        let scope = self.scope.get();
        let traced = self.book.observe(
            &self.canary,
            &scope,
            id,
            source,
            target,
            at,
            request,
            response,
        );
        if !traced.is_empty() {
            self.judged(traced);
        }
    }
}

/// True while `task`'s planted markers are worth watching: it planted, and
/// no surfacing as severe as the check itself was recorded yet.
fn still_watched(task: &ScanTask) -> bool {
    !task.plants.is_empty() && !(task.late > 0 && task.worst >= Some(task.spec.check_severity))
}

/// The issue key's parts for a late issue of `task`, from what the task
/// kept. A task that kept no request (over the stored cap) is keyed by its
/// target, point and check alone. `None` only for a task without its check
/// (such a task has no watch, so no surfacing reaches here).
fn key_base(task: &ScanTask) -> Option<IssueKeyBase> {
    let spec = &task.spec;
    let check = spec.check.as_ref()?;
    let template = spec
        .base
        .clone()
        .unwrap_or_else(|| HttpMessage::new(MessageKind::Request, bytes::Bytes::new()));
    let insertion = InsertionTarget::at_point(spec.target.clone(), template, spec.point.clone());
    Some(IssueKeyBase::new(check, &insertion))
}

/// The insert chain's entry, after Canary: a row without a scan-owned
/// token costs one index lookup.
impl InsertObserver for TracerSlot {
    fn observe_insert(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        request: &[u8],
        response: Option<&[u8]>,
    ) {
        self.observe(id, source, target, SystemTime::now(), request, response);
    }

    fn observe_insert_at(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        started_ms: i64,
        request: &[u8],
        response: Option<&[u8]>,
    ) {
        let at = UNIX_EPOCH + Duration::from_millis(u64::try_from(started_ms).unwrap_or(0));
        self.observe(id, source, target, at, request, response);
    }
}
