//! The Scanner tool (M6, `docs/ux/menu-layout.md` §5): the live results of the
//! insertion-mode quick scans.
//!
//! # Layout
//!
//! Three panes: **Scan tasks** (each quick scan, its check, live state and
//! request count), **Issues** (the matched checks with severity, confidence
//! and location) and an **Issue detail** viewer (the triggering request /
//! response with the matched evidence bytes highlighted — the `HitRecord`
//! navigable back to the transaction rows).
//!
//! # Engine
//!
//! The tool is a pure consumer: scans are fired from insertion mode through
//! [`EngineHandle::scan_quick`](crate::engine::EngineHandle::scan_quick), and
//! this tool learns of them through [`EngineNotice::Scan`] (`Started` → optional
//! `Issue` → `Ended`/`Rejected`). It never sends traffic itself; it only
//! cancels (`scan_cancel`) and navigates. Evidence is loaded through
//! `load_history`, exactly like the Canary hit viewer.

pub mod actions;
pub mod form;
mod form_render;
mod render;

#[cfg(test)]
pub(crate) mod q5_tests;
#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod ua2_tests;

use std::sync::Arc;

use hexe_core::findings::{Severity, Side};
use hexe_core::history::HistoryId;
use hexe_core::http::Span;

use ratatui::layout::Rect;
use ratatui::Frame;

pub use self::actions::ScannerCmd;
use super::evidence::{EvidenceView, Loaded, SendTo};
use super::{AppRequest, Handled, Hint, PaneSet, PaneSpec, RenderCx, ToolCx, ToolId, ToolView};
use crate::action::{Action, FindingsCmd, MouseAt};
use crate::dialog::{Dialog, DialogId, Questions};
use crate::engine::{EngineNotice, RequestId, ScanIssueView, ScanUpdate, ScanVerdictView};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::menu::{Entry, Item, Menu, MenuTarget};
use crate::scry::marks::{Marks, ScryMarks, ScryRow, Slot, Toggle};
use crate::toast::ToastLevel;
use crate::tools::tab::TabId;

/// Scan-tasks pane.
pub const TASKS: usize = 0;
/// Issues pane.
pub const ISSUES: usize = 1;
/// Issue-detail viewer.
pub const DETAIL: usize = 2;

const TASK_HINTS: &[Hint] = &[
    Hint::new(Action::Scanner(ScannerCmd::Cancel), "cancel"),
    Hint::new(Action::Scanner(ScannerCmd::ClearFinished), "clear"),
];
const ISSUE_HINTS: &[Hint] = &[
    Hint::new(Action::Scanner(ScannerCmd::Open), "detail"),
    Hint::new(Action::SendToRecast, "recast"),
    Hint::new(Action::Findings(FindingsCmd::CreateFrom), "finding"),
];
/// The Issues list with two rows or more and nothing marked yet (QC3
/// review U11): say that rows can be marked for Scry.
const ISSUE_MARKABLE_HINTS: &[Hint] = &[
    Hint::new(Action::Scanner(ScannerCmd::Open), "detail"),
    Hint::new(Action::Scanner(ScannerCmd::Mark), "mark to compare"),
    Hint::new(Action::SendToRecast, "recast"),
    Hint::new(Action::Findings(FindingsCmd::CreateFrom), "finding"),
];
/// While rows are marked (SCRY2): compare them, (un)mark.
const MARKED_HINTS: &[Hint] = &[
    Hint::new(Action::Scry(crate::scry::ScryCmd::Compare), "compare"),
    Hint::new(Action::Scanner(ScannerCmd::Mark), "mark/unmark"),
];
/// The detail while it shows the request: the key to the response.
const DETAIL_HINTS: &[Hint] = &[
    Hint::with_key(
        Action::Scanner(ScannerCmd::ViewNext),
        "response",
        "ctrl+shift+.",
    ),
    Hint::new(Action::SendToRecast, "recast"),
];
/// The detail while it shows the response (UA2, SCAN-02: the hint names the
/// side it goes to, not the one shown).
const DETAIL_RESPONSE_HINTS: &[Hint] = &[
    Hint::with_key(
        Action::Scanner(ScannerCmd::ViewPrev),
        "request",
        "ctrl+shift+,",
    ),
    Hint::new(Action::SendToRecast, "recast"),
];

/// The rerun form's status-line keys (mock 4), labelled from the keymap.
const FORM_HINTS: &[Hint] = &[
    Hint::new(Action::FocusNext, "next field"),
    // The form reads Enter itself (no `nav.confirm` in text entry).
    Hint::typed(Action::Confirm, "run", "enter"),
    Hint::new(Action::Cancel, "cancel"),
];

const PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Scan tasks",
        context: crate::keymap::Context::Scanner,
        empty: &[
            "No scans yet",
            "Reveal points: {insertion.toggle}",
            "then pick a check",
        ],
        hints: TASK_HINTS,
    },
    PaneSpec {
        title: "Issues",
        context: crate::keymap::Context::Scanner,
        empty: &[
            "No issues yet",
            "Matched checks show here",
            "with severity and evidence",
        ],
        hints: ISSUE_HINTS,
    },
    PaneSpec {
        title: "Issue detail",
        context: crate::keymap::Context::Editor,
        empty: &["No issue selected", "Select a row in Issues"],
        hints: DETAIL_HINTS,
    },
];

/// Where a scan task is.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum TaskState {
    /// Still sending probes.
    Running,
    /// Ended with a three-state verdict and a request count.
    Finished {
        /// The verdict.
        verdict: ScanVerdictView,
        /// Requests sent.
        requests: usize,
    },
    /// The user cancelled it part way; the partial verdict is suppressed so a
    /// half-run scan is never shown as a green `clean` (QA-1151).
    Cancelled {
        /// Requests sent before it was cancelled.
        requests: usize,
    },
    /// Never started (out of scope, no client, transport failure). The string
    /// is the reason, shown to the user (QA-1150).
    Rejected(String),
    /// It was running when HEXE closed (a stored task, Q5).
    Interrupted {
        /// Requests sent before it stopped.
        requests: usize,
    },
}

impl TaskState {
    /// The list's state word.
    pub(super) fn word(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Finished { verdict, .. } => match verdict {
                ScanVerdictView::Matched | ScanVerdictView::NotMatched => "done",
                ScanVerdictView::Inconclusive(_) => "inconclusive",
                ScanVerdictView::NotApplicable(_) => "n/a",
            },
            Self::Cancelled { .. } => "cancelled",
            Self::Rejected(_) => "rejected",
            Self::Interrupted { .. } => "interrupted",
        }
    }

    /// The state of a stored / engine task.
    fn of(task: &CoreTask) -> Self {
        use hexe_core::scanner::TaskState as T;
        let requests = task.requests_sent;
        let finished = |verdict| Self::Finished { verdict, requests };
        match &task.state {
            T::Running => Self::Running,
            T::Matched => finished(ScanVerdictView::Matched),
            T::Clean => finished(ScanVerdictView::NotMatched),
            T::Inconclusive { reason } => finished(ScanVerdictView::Inconclusive(reason.clone())),
            T::NotApplicable { reason } => finished(ScanVerdictView::NotApplicable(reason.clone())),
            T::Cancelled => Self::Cancelled { requests },
            T::Rejected { reason } => Self::Rejected(reason.clone()),
            T::Interrupted => Self::Interrupted { requests },
        }
    }
}

/// The engine's record of a scan task (what it ran, Q5).
type CoreTask = hexe_core::scanner::ScanTask;

/// One quick scan in the tasks list.
#[derive(Debug, Clone)]
pub(super) struct ScanTask {
    /// The id `scan_quick` returned (`0` for a task loaded from the project).
    pub id: RequestId,
    /// The check's display name.
    pub name: String,
    /// The check's severity.
    pub severity: Severity,
    /// The insertion context being probed (taxonomy label).
    pub context: String,
    /// Where it is.
    pub state: TaskState,
    /// What it ran, its number and counts (Q5); `None` only for a scan the
    /// engine reported without a task (a refusal before it was recorded).
    pub record: Option<Arc<CoreTask>>,
}

impl ScanTask {
    fn running(&self) -> bool {
        matches!(self.state, TaskState::Running)
    }

    /// The task's number (`#3`), when it has a record.
    pub(super) fn number(&self) -> Option<u32> {
        self.record.as_ref().map(|r| r.number)
    }

    /// The Point column (`param.value q`).
    pub(super) fn point_text(&self) -> String {
        match &self.record {
            Some(r) => {
                let p = &r.spec.point;
                let label = p.context.taxonomy();
                if p.name.is_empty() || label.contains(&p.name) {
                    label
                } else {
                    format!("{label} {}", p.name)
                }
            }
            None => self.context.clone(),
        }
    }

    /// The Requests column (`14/60`).
    pub(super) fn requests_text(&self) -> String {
        let sent = match &self.state {
            TaskState::Finished { requests, .. }
            | TaskState::Cancelled { requests }
            | TaskState::Interrupted { requests } => *requests,
            _ => self.record.as_ref().map_or(0, |r| r.requests_sent),
        };
        match &self.record {
            Some(r) => format!("{sent}/{}", r.budget),
            None => sent.to_string(),
        }
    }
}

/// One issue in the Issues list, tagged with the task that found it.
#[derive(Debug, Clone)]
pub(super) struct IssueRow {
    /// Stable within the session (marks name rows by it, never by index).
    pub id: u64,
    /// The scan it belongs to.
    pub task: RequestId,
    /// The matched check's evidence view.
    pub view: ScanIssueView,
}

/// A row marked to compare in Scry (SCRY2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MarkKey {
    /// A scan task, by its id.
    Task(RequestId),
    /// An issue, by [`IssueRow::id`].
    Issue(u64),
}

/// The transaction an issue's evidence is about: its first `HitRecord`
/// transaction, else the primary highlight's.
fn evidence_txn(view: &ScanIssueView) -> Option<i64> {
    view.txns
        .first()
        .copied()
        .or_else(|| view.primary.as_ref().map(|p| p.txn))
}

/// What a pending confirm dialog asks about.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ask {
    /// Cancel the running scan with this id.
    CancelScan(RequestId),
}

/// The Scanner tool.
pub struct Scanner {
    /// The panes and their layout tree (PL1, [`render::layout`]): the
    /// tasks │ issues row over the detail viewer (boundary 0), Scan tasks │
    /// Issues (boundary 1, following the width until resized).
    panes: PaneSet,
    tasks: Vec<ScanTask>,
    issues: Vec<IssueRow>,
    /// Scans the user chose to cancel, so a half-run verdict is labelled
    /// `cancelled` rather than `clean`/`inconcl` (QA-1151).
    cancelled: std::collections::HashSet<RequestId>,
    /// Open cancel-confirm dialogs (keybindings §3.3: Delete asks first).
    asked: Questions<Ask>,
    sel_task: usize,
    sel_issue: usize,
    /// The detail viewer: the selected issue's exchange, the evidence
    /// highlighted (UA2: it scrolls, selects and sends to Recast).
    evidence: EvidenceView,
    /// Rows marked to compare in Scry (session-only, A first).
    marks: Marks<MarkKey>,
    /// The next [`IssueRow::id`].
    next_issue: u64,
    /// The open Rerun with changes… form (Q5).
    form: Option<form::RerunForm>,
}

impl std::fmt::Debug for Scanner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scanner")
            .field("tasks", &self.tasks.len())
            .field("issues", &self.issues.len())
            .finish_non_exhaustive()
    }
}

impl Default for Scanner {
    fn default() -> Self {
        Self {
            panes: PaneSet::with_layout(PANES, render::layout()),
            tasks: Vec::new(),
            issues: Vec::new(),
            cancelled: std::collections::HashSet::new(),
            asked: Questions::default(),
            sel_task: 0,
            sel_issue: 0,
            evidence: EvidenceView::default(),
            marks: Marks::default(),
            next_issue: 1,
            form: None,
        }
    }
}

impl Scanner {
    /// The open rerun form (tests).
    #[cfg(test)]
    pub(crate) fn rerun_form(&self) -> Option<&form::RerunForm> {
        self.form.as_ref()
    }

    pub(super) fn tasks(&self) -> &[ScanTask] {
        &self.tasks
    }

    pub(super) fn issues(&self) -> &[IssueRow] {
        &self.issues
    }

    pub(super) fn sel_task(&self) -> usize {
        self.sel_task
    }

    pub(super) fn sel_issue(&self) -> usize {
        self.sel_issue
    }

    pub(super) fn view(&self) -> Side {
        self.evidence.side()
    }

    /// The issue's exchange answered its load (tests).
    #[cfg(test)]
    pub(crate) fn put_record(&mut self, rec: hexe_core::history::HistoryRecord) {
        self.evidence.put(rec);
        self.mark_payload();
    }

    /// The detail viewer (render).
    pub(super) fn evidence(&self) -> &EvidenceView {
        &self.evidence
    }

    /// The slot (A / B) a row is marked as, for its badge.
    pub(super) fn mark_slot(&self, key: MarkKey) -> Option<Slot> {
        self.marks.slot(&key)
    }

    /// How many rows are marked.
    #[cfg(test)]
    pub(super) fn marked(&self) -> usize {
        self.marks.len()
    }

    /// The row the selection stands on in the focused list (the issue
    /// while the detail viewer is focused).
    fn selected_key(&self) -> Option<MarkKey> {
        match self.panes.focus() {
            TASKS => self.selected_task().map(|t| MarkKey::Task(t.id)),
            _ => self.selected_issue().map(|r| MarkKey::Issue(r.id)),
        }
    }

    /// The context menu's Scry rows for `key` (SCRY2): mark it as A / B (or
    /// unmark it), and compare.
    fn scry_rows(&self, key: MarkKey) -> Vec<Entry> {
        let mut entries = vec![Entry::Separator];
        let mark = Item::new(Action::Scanner(ScannerCmd::Mark));
        let mark = match self.marks.slot(&key) {
            Some(slot) => mark.label(format!("Unmark {}", slot.label())),
            None => {
                let next = if self.marks.is_empty() { "A" } else { "B" };
                let why = self.row_source(key).err();
                mark.label(format!("Mark as {next} to compare")).enabled_if(
                    self.marks.len() < 2 && why.is_none(),
                    if self.marks.len() >= 2 {
                        "two marked"
                    } else {
                        "nothing recorded"
                    },
                )
            }
        };
        entries.push(mark.into());
        let compare = Item::new(Action::Scry(crate::scry::ScryCmd::Compare)).label(
            if self.marks.len() == 1 {
                "Compare A with this row"
            } else {
                "Compare marked rows"
            },
        );
        let ready =
            self.marks.len() == 2 || (self.marks.len() == 1 && self.marks.slot(&key).is_none());
        entries.push(compare.enabled_if(ready, "mark two rows").into());
        entries
    }

    /// What a marked (or selected) row compares: an issue's evidence
    /// transaction; a scan's first issue's (a scan without one has nothing
    /// recorded to compare, which is said, never invented).
    fn row_source(&self, key: MarkKey) -> Result<ScryRow, String> {
        let issue_label = |row: &IssueRow| {
            let n = self
                .issues
                .iter()
                .filter(|r| r.task == row.task)
                .position(|r| r.id == row.id)
                .map_or(1, |p| p + 1);
            format!("Scan #{} {} · issue {n}", row.task, row.view.name)
        };
        match key {
            MarkKey::Issue(id) => {
                let row = self
                    .issues
                    .iter()
                    .find(|r| r.id == id)
                    .ok_or_else(|| "That issue is gone".to_owned())?;
                let txn = evidence_txn(&row.view)
                    .ok_or_else(|| "nothing recorded for this issue to compare".to_owned())?;
                Ok(ScryRow::history(HistoryId(txn), issue_label(row)))
            }
            MarkKey::Task(id) => {
                let task = self
                    .tasks
                    .iter()
                    .find(|t| t.id == id)
                    .ok_or_else(|| "That scan is gone".to_owned())?;
                let txn = self
                    .issues
                    .iter()
                    .filter(|r| r.task == id)
                    .find_map(|r| evidence_txn(&r.view))
                    .ok_or_else(|| "nothing recorded for this scan to compare".to_owned())?;
                Ok(ScryRow::history(
                    HistoryId(txn),
                    format!("Scan #{} {}", task.id, task.name),
                ))
            }
        }
    }

    /// `scanner.mark`: marks the selected row as A, then B, or unmarks it,
    /// and moves down. A third mark and a row with nothing to compare are
    /// refused with the reason.
    fn mark(&mut self, cx: &mut ToolCx) {
        let Some(key) = self.selected_key() else {
            cx.toast("Select a scan or an issue to mark", ToastLevel::Info);
            return;
        };
        if self.marks.slot(&key).is_none() {
            if self.marks.len() >= 2 {
                cx.toast("Compare takes two · unmark one", ToastLevel::Info);
                return;
            }
            if let Err(why) = self.row_source(key) {
                cx.toast(why, ToastLevel::Info);
                return;
            }
        }
        match self.marks.toggle(key) {
            Toggle::Full => {
                cx.toast("Compare takes two · unmark one", ToastLevel::Info);
                return;
            }
            Toggle::Marked(Slot::A) => cx.toast_keys(
                "Marked A · mark another for B · {scry.compare} compares with the selected row",
                ToastLevel::Success,
            ),
            Toggle::Marked(Slot::B) => cx.toast_keys(
                "Marked B · {scry.compare} compares A and B",
                ToastLevel::Success,
            ),
            Toggle::Unmarked if self.marks.is_empty() => {
                cx.toast("Unmarked", ToastLevel::Info);
            }
            Toggle::Unmarked => cx.toast("Unmarked · the other row is A now", ToastLevel::Info),
        }
        self.move_selection(1, cx);
    }

    fn selected_task(&self) -> Option<&ScanTask> {
        self.tasks.get(self.sel_task)
    }

    fn selected_issue(&self) -> Option<&IssueRow> {
        self.issues.get(self.sel_issue)
    }

    /// The task rows from an engine record (Q5).
    fn row_of(scan: RequestId, task: &CoreTask) -> ScanTask {
        ScanTask {
            id: scan,
            name: task.spec.check_name.clone(),
            severity: task.spec.check_severity,
            context: task.spec.point.context.taxonomy(),
            state: TaskState::of(task),
            record: Some(Arc::new(task.clone())),
        }
    }

    /// Adds the project's stored tasks (engine start, Q5) ahead of this
    /// session's, oldest first; one already listed is kept as is.
    pub(super) fn apply_loaded(&mut self, tasks: &[CoreTask]) {
        let mut rows: Vec<ScanTask> = tasks
            .iter()
            .filter(|t| {
                !self
                    .tasks
                    .iter()
                    .any(|r| r.record.as_ref().is_some_and(|x| x.id == t.id))
            })
            .map(|t| Self::row_of(0, t))
            .collect();
        if rows.is_empty() {
            return;
        }
        let added = rows.len();
        rows.append(&mut self.tasks);
        self.tasks = rows;
        if !self.tasks.is_empty() {
            self.sel_task = (self.sel_task + added).min(self.tasks.len() - 1);
        }
    }

    /// The issues of `task`: its count and worst severity (the live rows
    /// while it runs, the record once it ended or when loaded).
    pub(super) fn issue_summary(&self, task: &ScanTask) -> (u32, Option<Severity>) {
        let live: Vec<&IssueRow> = if task.id == 0 {
            Vec::new()
        } else {
            self.issues.iter().filter(|r| r.task == task.id).collect()
        };
        let n = u32::try_from(live.len()).unwrap_or(u32::MAX);
        let worst = live.iter().map(|r| r.view.severity).max();
        match &task.record {
            Some(r) if r.issues >= n => (r.issues, r.worst.max(worst)),
            _ => (n, worst),
        }
    }

    /// Issues `task` raised whose rows are not in memory: a task reloaded
    /// from the project keeps its counts, not its issue rows (they stay in
    /// Traffic, `scan:<id>`).
    pub(super) fn unlisted_issues(&self, task: &ScanTask) -> u32 {
        let Some(rec) = &task.record else {
            return 0;
        };
        let live = if task.id == 0 {
            0
        } else {
            self.issues.iter().filter(|r| r.task == task.id).count()
        };
        rec.issues
            .saturating_sub(u32::try_from(live).unwrap_or(u32::MAX))
    }

    /// Applies one scan notice (M6). Public for tests and so the app forwards.
    pub(super) fn apply_scan(&mut self, scan: RequestId, update: &ScanUpdate) {
        match update {
            ScanUpdate::Task(task) => {
                let row = Self::row_of(scan, task);
                let at = self.tasks.iter().position(|t| {
                    t.record.as_ref().is_some_and(|r| r.id == task.id)
                        || (t.id == scan && t.record.is_none())
                });
                match at {
                    Some(i) => self.tasks[i] = row,
                    None => self.tasks.push(row),
                }
            }
            // A task with a record is driven by its record; the rest of the
            // updates keep the rows of scans reported without one.
            ScanUpdate::Started { .. } | ScanUpdate::Ended { .. } | ScanUpdate::Rejected(_)
                if self
                    .tasks
                    .iter()
                    .any(|t| t.id == scan && t.record.is_some()) => {}
            ScanUpdate::Started {
                name,
                severity,
                context,
                ..
            } => {
                let task = ScanTask {
                    id: scan,
                    name: name.clone(),
                    severity: *severity,
                    context: context.clone(),
                    state: TaskState::Running,
                    record: None,
                };
                if let Some(slot) = self.tasks.iter_mut().find(|t| t.id == scan) {
                    *slot = task;
                } else {
                    self.tasks.push(task);
                }
            }
            ScanUpdate::Issue(view) => {
                let id = self.next_issue;
                self.next_issue += 1;
                self.issues.push(IssueRow {
                    id,
                    task: scan,
                    view: (**view).clone(),
                });
            }
            ScanUpdate::Ended {
                verdict,
                requests_sent,
            } => {
                // A scan the user cancelled runs to a partial verdict in the
                // engine; show it as `cancelled`, never a false-green `clean`
                // (QA-1151).
                let state = if self.cancelled.contains(&scan) {
                    TaskState::Cancelled {
                        requests: *requests_sent,
                    }
                } else {
                    TaskState::Finished {
                        verdict: verdict.clone(),
                        requests: *requests_sent,
                    }
                };
                if let Some(slot) = self.tasks.iter_mut().find(|t| t.id == scan) {
                    slot.state = state;
                }
            }
            ScanUpdate::Rejected(reason) => {
                let state = TaskState::Rejected(reason.clone());
                if let Some(slot) = self.tasks.iter_mut().find(|t| t.id == scan) {
                    slot.state = state;
                } else {
                    // A rejection before any `Started` (no client): still list it.
                    self.tasks.push(ScanTask {
                        id: scan,
                        name: "scan".to_owned(),
                        severity: Severity::Info,
                        context: String::new(),
                        state,
                        record: None,
                    });
                }
            }
        }
    }

    fn move_selection(&mut self, delta: i32, cx: &mut ToolCx) {
        match self.panes.focus() {
            TASKS => self.sel_task = step(self.sel_task, delta, self.tasks.len()),
            ISSUES => {
                self.sel_issue = step(self.sel_issue, delta, self.issues.len());
                self.load_detail(cx);
            }
            _ => {}
        }
    }

    fn command(&mut self, cmd: ScannerCmd, cx: &mut ToolCx) -> Handled {
        match cmd {
            ScannerCmd::Show => return Handled::No,
            ScannerCmd::Open => self.open(cx),
            ScannerCmd::Cancel => self.cancel(cx),
            ScannerCmd::ClearFinished => {
                self.clear_finished();
                // The rows under the selection may have changed.
                self.sync_detail(cx);
                if let Some(engine) = cx.engine() {
                    engine.scan_tasks_clear_finished();
                }
            }
            ScannerCmd::ViewNext => self.set_view(Side::Response, cx),
            ScannerCmd::ViewPrev => self.set_view(Side::Request, cx),
            ScannerCmd::Mark => self.mark(cx),
            ScannerCmd::Rerun => self.rerun(cx),
            ScannerCmd::RerunEdit => self.open_form(cx),
            ScannerCmd::OpenTraffic => self.open_traffic(cx),
            ScannerCmd::GoParent => self.go_parent(cx),
            // The form's clicks reach it through `form_action`.
            ScannerCmd::FormField(_)
            | ScannerCmd::FormOpen(_)
            | ScannerCmd::FormPick(_)
            | ScannerCmd::FormButton(_) => {}
            // U5: a bench item opens its task (the tasks list, that row).
            ScannerCmd::SelectTask(n) => {
                let n = usize::from(n);
                if n < self.tasks.len() {
                    self.sel_task = n;
                    let _ = self.panes.set_focus(TASKS);
                }
            }
            ScannerCmd::SelectTaskNumber(n) => {
                match self
                    .tasks
                    .iter()
                    .position(|t| t.record.as_ref().is_some_and(|r| r.number == n))
                {
                    Some(i) => {
                        self.sel_task = i;
                        let _ = self.panes.set_focus(TASKS);
                    }
                    None => cx.toast(
                        format!("Scan task #{n} is not in the list (cleared?)"),
                        ToastLevel::Info,
                    ),
                }
            }
        }
        Handled::Yes
    }

    /// The selected task's record, if it is a task with one.
    fn selected_record(&self) -> Option<Arc<CoreTask>> {
        self.selected_task().and_then(|t| t.record.clone())
    }

    /// Why the selected task cannot be rerun as it was, if it cannot.
    fn rerun_blocker(&self, cx: &ToolCx) -> Option<&'static str> {
        let task = self.selected_task()?;
        if task.running() {
            return Some("still running");
        }
        let Some(rec) = &task.record else {
            return Some("nothing kept for this scan");
        };
        if let Some(why) = no_base_blocker(&rec.spec) {
            return Some(why);
        }
        let current = cx
            .engine()
            .and_then(|e| e.scanner_registry().get(&rec.spec.check_id).cloned());
        let check = rec.spec.check.as_ref().or(current.as_ref());
        let Some(check) = check else {
            return Some("check not found");
        };
        if let Some(engine) = cx.engine() {
            // Without a kept copy the request comes from its history row at
            // run time; the runner checks every probe against the scope.
            if rec.spec.base.is_some() && !rec.spec.in_scope(&engine.scope().get()) {
                return Some("out of scope · add it in Map › scope");
            }
            if check.is_intrusive() && !engine.intrusive_checks() {
                return Some("intrusive checks are off in Settings");
            }
        }
        None
    }

    /// Rerun: the selected task's spec again, as it was, after the scope
    /// check; a new task naming its parent (Q5). Never shows a form.
    fn rerun(&mut self, cx: &mut ToolCx) {
        let Some(rec) = self.selected_record() else {
            cx.toast("No scan task selected", ToastLevel::Info);
            return;
        };
        if let Some(why) = self.rerun_blocker(cx) {
            cx.toast(format!("Rerun refused · {why}"), ToastLevel::Warn);
            return;
        }
        self.start_rerun(&rec, (*rec.spec).clone(), cx);
    }

    /// Starts `spec` as a rerun of `rec`.
    fn start_rerun(
        &mut self,
        rec: &CoreTask,
        mut spec: hexe_core::scanner::ScanSpec,
        cx: &mut ToolCx,
    ) {
        let Some(engine) = cx.engine() else {
            cx.toast("The engine is still starting · try again", ToastLevel::Info);
            return;
        };
        // A task whose check could not be kept runs the registry's check of
        // the same id (the as-run copy is gone after a restart).
        let mut substituted = false;
        if spec.check.is_none() {
            if let Some(c) = engine.scanner_registry().get(&spec.check_id).cloned() {
                substituted = c.source_digest() != spec.check_digest;
                spec.set_check(c);
            }
        }
        let from_row = spec.base.is_none().then_some(spec.base_row).flatten();
        engine.scan_quick(crate::engine::ScanRequest::rerun(spec, rec.id.clone()));
        // QA-1744: say so when the check that runs is not the one it ran.
        let text = if let Some(row) = from_row {
            format!(
                "Rerunning #{} from history row #{row} · its request was not kept",
                rec.number
            )
        } else if substituted {
            format!(
                "Rerunning #{} with the current check · the one it ran was not kept",
                rec.number
            )
        } else {
            format!("Rerunning #{} · a new task follows it", rec.number)
        };
        cx.toast(text, ToastLevel::Info);
        self.panes.set_focus(TASKS);
    }

    /// Opens the Rerun with changes… form for the selected task and asks
    /// the engine for its choices (off the UI thread).
    fn open_form(&mut self, cx: &mut ToolCx) {
        let Some(task) = self.selected_task() else {
            cx.toast("No scan task selected", ToastLevel::Info);
            return;
        };
        if task.running() {
            cx.toast("Rerun refused · still running", ToastLevel::Warn);
            return;
        }
        let Some(rec) = task.record.clone() else {
            cx.toast(
                "Rerun refused · nothing kept for this scan",
                ToastLevel::Warn,
            );
            return;
        };
        if rec.spec.base.is_none() {
            let why = no_base_blocker(&rec.spec).unwrap_or(NOT_KEPT_EDIT);
            cx.toast(format!("Rerun refused · {why}"), ToastLevel::Warn);
            return;
        }
        let (issues, _) = self.issue_summary(task);
        let mut f = form::RerunForm::new(
            rec.id.clone(),
            (rec.requests_sent, rec.budget, issues),
            rec.spec.clone(),
        );
        if let Some(engine) = cx.engine() {
            f.request = Some(engine.scan_form_options(rec.spec.clone()));
        }
        self.form = Some(f);
        self.refresh_form_env(cx);
    }

    /// Recomputes what the open form needs from the engine: the checks that
    /// join its point, the registry's current check, the target's scope.
    fn refresh_form_env(&mut self, cx: &ToolCx) {
        let Some(f) = self.form.as_mut() else {
            return;
        };
        let Some(engine) = cx.engine() else {
            f.env.scope = match hexe_core::scanner::task::parse_target(f.target.text()) {
                Ok(_) => form::ScopeState::Unknown,
                Err(e) => form::ScopeState::Bad(e),
            };
            return;
        };
        f.env.offered = engine.scanner_checks(&f.point);
        f.env.current = engine.scanner_registry().get(&f.orig.check_id).cloned();
        f.env.intrusive_on = engine.intrusive_checks();
        f.env.scope = match hexe_core::scanner::task::parse_target(f.target.text()) {
            Ok(target) => {
                let scope = engine.scope().get();
                let ok = f
                    .orig
                    .base
                    .as_ref()
                    .is_some_and(|b| scope.request_in_scope(&target, b));
                if ok {
                    form::ScopeState::In
                } else {
                    form::ScopeState::Out
                }
            }
            Err(e) => form::ScopeState::Bad(e),
        };
    }

    /// Feeds the open form an action.
    fn form_action(&mut self, action: &Action, cx: &mut ToolCx) {
        let Some(f) = self.form.as_mut() else {
            return;
        };
        let outcome = f.handle(action);
        match outcome {
            form::FormOutcome::Stay => self.refresh_form_env(cx),
            form::FormOutcome::Close => self.form = None,
            form::FormOutcome::Blocked(why) => {
                cx.toast(format!("Rerun refused · {why}"), ToastLevel::Warn);
            }
            form::FormOutcome::RunAsWas => {
                let Some(f) = self.form.take() else {
                    return;
                };
                let Some(rec) = self.record_of(&f.task) else {
                    return;
                };
                self.sel_task = self.task_index(&f.task).unwrap_or(self.sel_task);
                if let Some(why) = self.rerun_blocker(cx) {
                    cx.toast(format!("Rerun refused · {why}"), ToastLevel::Warn);
                    self.form = Some(f);
                    return;
                }
                self.start_rerun(&rec, (*rec.spec).clone(), cx);
            }
            form::FormOutcome::Run(spec) => {
                let Some(f) = self.form.take() else {
                    return;
                };
                let Some(rec) = self.record_of(&f.task) else {
                    return;
                };
                if !f.any_changed() {
                    cx.toast("No field changed · same as Run as it was", ToastLevel::Info);
                }
                self.start_rerun(&rec, *spec, cx);
            }
        }
    }

    fn record_of(&self, id: &hexe_core::scanner::ScanId) -> Option<Arc<CoreTask>> {
        self.tasks
            .iter()
            .filter_map(|t| t.record.clone())
            .find(|r| &r.id == id)
    }

    fn task_index(&self, id: &hexe_core::scanner::ScanId) -> Option<usize> {
        self.tasks
            .iter()
            .position(|t| t.record.as_ref().is_some_and(|r| &r.id == id))
    }

    /// Open its requests in Traffic: the Logger filtered to the task's own
    /// rows (`scan:<id>`, its `session_id`).
    /// UA2 (SCAN-03): from an issue it lands on the issue's evidence row,
    /// from a task on its first probe, selected and shown.
    fn open_traffic(&mut self, cx: &mut ToolCx) {
        let on_issue = matches!(self.panes.focus(), ISSUES | DETAIL);
        let (rec, row) = match self.selected_issue().filter(|_| on_issue) {
            Some(issue) => {
                let rec = self
                    .tasks
                    .iter()
                    .find(|t| t.id == issue.task && t.id != 0)
                    .and_then(|t| t.record.clone());
                (rec, self.issue_exchange().map(|(id, ..)| id))
            }
            None => {
                let rec = self.selected_record();
                let first = rec
                    .as_ref()
                    .and_then(|r| r.txns.first().copied())
                    .filter(|id| *id > 0)
                    .map(HistoryId);
                (rec, first)
            }
        };
        let filter = rec.as_ref().map(|r| format!("scan:{}", r.id));
        match (row, filter) {
            (Some(id), filter) => cx.request(AppRequest::ShowInTraffic {
                id,
                filter,
                mark: None,
            }),
            (None, Some(filter)) => cx.request(AppRequest::ShowLoggerFilter(filter)),
            (None, None) => cx.toast("No scan task selected", ToastLevel::Info),
        }
    }

    /// Selects the task a rerun came from.
    fn go_parent(&mut self, cx: &mut ToolCx) {
        let Some(parent) = self.selected_record().and_then(|r| r.parent.clone()) else {
            cx.toast("This scan is not a rerun", ToastLevel::Info);
            return;
        };
        match self.task_index(&parent.id) {
            Some(i) => {
                self.sel_task = i;
                self.panes.set_focus(TASKS);
            }
            None => cx.toast(format!("#{} was cleared", parent.number), ToastLevel::Info),
        }
    }

    fn open(&mut self, cx: &mut ToolCx) {
        match self.panes.focus() {
            ISSUES => self.load_detail(cx),
            TASKS => {
                // Jump to the issue this task produced, if any.
                if let Some(task) = self.selected_task() {
                    let id = task.id;
                    let unlisted = self.unlisted_issues(task);
                    if let Some(i) = self.issues.iter().position(|r| r.task == id && id != 0) {
                        self.sel_issue = i;
                        self.panes.set_focus(ISSUES);
                        self.load_detail(cx);
                    } else if unlisted > 0 {
                        cx.toast(
                            format!(
                                "{} · Open its requests in Traffic",
                                render::unlisted_text(unlisted)
                            ),
                            ToastLevel::Info,
                        );
                    } else {
                        cx.toast("No issue for this scan", ToastLevel::Info);
                    }
                }
            }
            _ => {}
        }
    }

    /// Asks before cancelling the selected running scan (keybindings §3.3:
    /// Delete asks, Cancel default). The engine stops it in [`Self::on_dialog`].
    fn cancel(&mut self, cx: &mut ToolCx) {
        let Some(task) = self.selected_task() else {
            return;
        };
        if !task.running() {
            cx.toast("That scan has finished", ToastLevel::Info);
            return;
        }
        // A second Delete on the open dialog confirms it; do not re-ask.
        if self.asked.any(|a| *a == Ask::CancelScan(task.id)) {
            return;
        }
        let id = task.id;
        let name = task.name.clone();
        let dialog = Dialog::destructive(
            ToolId::Scanner,
            format!("Cancel scan “{name}”?"),
            vec![
                "It stops where it is; probes already sent stay in history.".into(),
                "The partial run is marked cancelled, not clean.".into(),
            ],
            ("cancels", "keeps scanning"),
            "Cancel scan",
            Action::Scanner(ScannerCmd::Cancel),
        );
        self.asked.ask(&dialog, Ask::CancelScan(id));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// The answer to a cancel-confirm: stop the scan and remember it so its
    /// final verdict renders as `cancelled`.
    fn on_cancel_answer(&mut self, id: DialogId, confirmed: bool, cx: &mut ToolCx) {
        let Some(Ask::CancelScan(scan)) = self.asked.answer(id) else {
            return;
        };
        if !confirmed {
            return;
        }
        // Only if it is still running; it may have ended while the dialog sat.
        if !self.tasks.iter().any(|t| t.id == scan && t.running()) {
            cx.toast("That scan has finished", ToastLevel::Info);
            return;
        }
        self.cancelled.insert(scan);
        if let Some(engine) = cx.engine() {
            engine.scan_cancel(scan);
        }
        cx.toast("Cancelling scan", ToastLevel::Info);
    }

    fn clear_finished(&mut self) {
        let keep: std::collections::HashSet<RequestId> = self
            .tasks
            .iter()
            .filter(|t| t.running())
            .map(|t| t.id)
            .collect();
        self.tasks.retain(|t| keep.contains(&t.id));
        self.issues.retain(|r| keep.contains(&r.task));
        self.cancelled.retain(|id| keep.contains(id));
        // Marks on rows that went away go too (by key: no stale indices).
        let issues: std::collections::HashSet<u64> = self.issues.iter().map(|r| r.id).collect();
        self.marks.retain(|k| match k {
            MarkKey::Task(id) => keep.contains(id),
            MarkKey::Issue(id) => issues.contains(id),
        });
        self.sel_task = self.sel_task.min(self.tasks.len().saturating_sub(1));
        self.sel_issue = self.sel_issue.min(self.issues.len().saturating_sub(1));
    }

    /// Shows `side` of the issue's exchange (the probe request or its
    /// response), whatever side the evidence is on (UA2, SCAN-02).
    fn set_view(&mut self, side: Side, cx: &mut ToolCx) {
        self.sync_detail(cx);
        self.evidence.set_side(side);
    }

    /// Points the viewer at the selected issue's exchange unless it already
    /// shows or loads that one: a load or a queued send for an issue that
    /// is no longer selected must not answer for this one.
    fn sync_detail(&mut self, cx: &mut ToolCx) {
        let id = self.issue_exchange().map(|(id, ..)| id);
        let current = id.is_some()
            && self.evidence.wants() == id
            && (self.evidence.loaded().is_some() || self.evidence.loading());
        if !current {
            self.load_detail(cx);
        }
    }

    /// The selected issue's exchange: the evidence transaction, the side and
    /// bytes it matched on.
    fn issue_exchange(&self) -> Option<(HistoryId, Side, Option<Span>)> {
        let v = &self.selected_issue()?.view;
        match &v.primary {
            Some(loc) => Some((
                HistoryId(loc.txn),
                loc.side,
                Some(Span::new(loc.range.start as usize, loc.range.end as usize)),
            )),
            None => v
                .txns
                .first()
                .map(|t| (HistoryId(*t), Side::Response, None)),
        }
    }

    /// Shows the selected issue's exchange in the detail viewer on the side
    /// the evidence is in, the matched bytes highlighted and in view.
    fn load_detail(&mut self, cx: &mut ToolCx) {
        let Some((id, side, span)) = self.issue_exchange() else {
            self.evidence.clear();
            return;
        };
        let marks = span.map(|s| (side, s)).into_iter().collect();
        self.evidence.show(id, side, marks, cx);
        self.mark_payload();
    }

    /// Marks the payload in the shown probe request: the bytes that differ
    /// from the task's template around its insertion point.
    fn mark_payload(&mut self) {
        if self.evidence.mark(Side::Request).is_some() {
            return;
        }
        let Some(probe) = self.evidence.record().map(|r| r.request.clone()) else {
            return;
        };
        let Some(spec) = self
            .selected_issue()
            .and_then(|r| self.tasks.iter().find(|t| t.id == r.task))
            .and_then(|t| t.record.as_ref())
            .map(|r| r.spec.clone())
        else {
            return;
        };
        let Some(base) = spec.base.as_ref() else {
            return;
        };
        if let Some(span) =
            super::evidence::payload_span(base.as_bytes(), spec.point.span, probe.as_bytes())
        {
            self.evidence.set_mark(Side::Request, span);
        }
    }

    /// Send to Recast / Ritual (UA2, SCAN-01): an issue's probe (the request
    /// that matched, its payload in place), a task's base request. Opens a
    /// preloaded tab; nothing is sent.
    fn send_to(&mut self, to: SendTo, cx: &mut ToolCx) {
        if self.panes.focus() == TASKS {
            let Some(rec) = self.selected_record() else {
                cx.toast("No scan task selected", ToastLevel::Info);
                return;
            };
            let Some(request) = rec.spec.base.clone() else {
                cx.toast(
                    "Its request was not kept · Open its requests in Traffic",
                    ToastLevel::Info,
                );
                return;
            };
            let target = rec.spec.target.clone();
            let p = rec.spec.point.span;
            cx.request(match to {
                SendTo::Recast => AppRequest::SendToRecast { request, target },
                SendTo::Ritual => AppRequest::SendToRitual {
                    positions: (p.start < p.end && p.end <= request.len())
                        .then_some(p.start..p.end)
                        .into_iter()
                        .collect(),
                    request,
                    target,
                },
            });
            return;
        }
        if self.issue_exchange().is_none() {
            cx.toast("No issue selected", ToastLevel::Info);
            return;
        }
        self.sync_detail(cx);
        if !self.evidence.send(to, cx) {
            cx.toast("That probe is no longer in history", ToastLevel::Info);
        }
    }

    fn row_click(&mut self, pane: usize, row: u64, cx: &mut ToolCx) {
        self.panes.set_focus(pane);
        let row = usize::try_from(row).unwrap_or(0);
        match pane {
            TASKS if row < self.tasks.len() => self.sel_task = row,
            ISSUES if row < self.issues.len() => {
                self.sel_issue = row;
                self.load_detail(cx);
            }
            _ => {}
        }
    }
}

/// Why Rerun with changes… is refused for a task without a kept copy.
const NOT_KEPT_EDIT: &str = "the request was not kept (over 1 MiB) · Rerun reads its history row";

/// Why a task without a kept copy of its request cannot be rerun: only when
/// it has no history row to read instead (QA-1745; a row that is gone is
/// refused by the engine with that reason).
fn no_base_blocker(spec: &hexe_core::scanner::ScanSpec) -> Option<&'static str> {
    (spec.base.is_none() && spec.base_row.is_none())
        .then_some("the request was not kept (over 1 MiB) and has no history row")
}

/// Clamped index step over `len` items.
fn step(current: usize, delta: i32, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let max = (len - 1) as i64;
    let next = i64::from(i32::try_from(current).unwrap_or(i32::MAX)) + i64::from(delta);
    next.clamp(0, max) as usize
}

/// What the app knows about the Scanner tab: its title, keymap context,
/// `[layout.scanner]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::action::Action;
    use crate::action::ScannerCmd;
    use crate::keymap::Context;
    use crate::shell::lens::Lens;
    use crate::shell::lens::LensView;
    use crate::tools::descriptor::{Count, GoList, LensPlacement, PaletteEntry, TabDescriptor};
    use std::borrow::Cow;

    const LENS: &[LensPlacement] = &[LensPlacement::view(
        Lens::Jobs,
        LensView::Scans,
        "scans",
        Action::Scanner(ScannerCmd::Show),
    )];
    const PALETTE: &[PaletteEntry] = &[PaletteEntry::counted(
        GoList::Tabs,
        4,
        "Scanner",
        Action::Scanner(ScannerCmd::Show),
        Count::Tool,
    )];
    TabDescriptor {
        title: Cow::Borrowed("Scanner"),
        keymap_context: Some(Context::Scanner),
        layout_key: Cow::Borrowed("scanner"),
        category: None,
        settings_section: None,
        lens: Cow::Borrowed(LENS),
        bench: true,
        palette: Cow::Borrowed(PALETTE),
    }
};

impl ToolView for Scanner {
    #[cfg(test)]
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn id(&self) -> ToolId {
        ToolId::Scanner
    }

    fn tool_context(&self) -> Option<crate::keymap::Context> {
        DESCRIPTOR.keymap_context
    }

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    fn pane_rects(&self, area: Rect) -> Vec<Rect> {
        render::pane_rects(self, area, crate::shell::Shell::Classic)
    }

    crate::tools::resizable_self!();
    crate::tools::marks_self!();
    crate::tools::lens_data_self!();
    crate::tools::modal_self!();
    crate::tools::tutorial_self!();
    crate::tools::sources_self!();

    fn pane_chain(&self, pane: usize) -> Vec<crate::keymap::Context> {
        use crate::keymap::Context::*;
        // The rerun form is a text-entry modal: bare letters type into its
        // Target field and never reach the task list's keys.
        if self.form.is_some() {
            return vec![TextInput];
        }
        match pane {
            DETAIL => vec![Editor, Scanner],
            _ => vec![List, Scanner],
        }
    }

    fn hints(&self) -> &'static [Hint] {
        match self.panes.focus() {
            TASKS | ISSUES if !self.marks.is_empty() => MARKED_HINTS,
            TASKS => TASK_HINTS,
            ISSUES if self.issues.len() >= 2 => ISSUE_MARKABLE_HINTS,
            ISSUES => ISSUE_HINTS,
            DETAIL if self.evidence.side() == Side::Response => DETAIL_RESPONSE_HINTS,
            _ => DETAIL_HINTS,
        }
    }

    fn tab_warn(&self) -> bool {
        self.tasks.iter().any(ScanTask::running)
    }

    fn focused_title(&self) -> &'static str {
        if self.form.is_some() {
            return "Rerun scan";
        }
        let panes = self.panes();
        panes.specs().get(panes.focus()).map_or("", |s| s.title)
    }

    fn focused_editor(&self) -> Option<super::FocusedEditor<'_>> {
        if self.panes.focus() != DETAIL || self.evidence.record().is_none() {
            return None;
        }
        Some(super::FocusedEditor {
            editor: self.evidence.editor(),
            context: crate::config::EditorContext::Other,
            stem: "scan-evidence",
        })
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        let mut changed = false;
        for (slot, note) in hits.notes_for(index) {
            if let (DETAIL, LayoutNote::Editor(view)) = (slot, note) {
                changed |= self.evidence.set_layout(view);
            }
        }
        changed
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, _cx: &mut ToolCx) {
        match pane {
            DETAIL => self.evidence.scroll(wheel),
            _ => self.panes.scroll_by(pane, delta),
        }
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        match notice {
            EngineNotice::ScanTasks(tasks) => self.apply_loaded(tasks),
            EngineNotice::ScanForm { request, options } => {
                if let Some(f) = self.form.as_mut() {
                    if f.request == Some(*request) {
                        f.request = None;
                        f.options = Some((**options).clone());
                        self.refresh_form_env(cx);
                    }
                }
            }
            EngineNotice::Scan { scan, update } => {
                self.apply_scan(*scan, update);
                // A refusal (the common case is out of scope) is otherwise
                // silent: surface the reason at once (QA-1150).
                if let ScanUpdate::Rejected(reason) = update {
                    cx.toast(format!("Scan not sent · {reason}"), ToastLevel::Warn);
                }
            }
            EngineNotice::HistoryRecord { .. }
                if self.evidence.on_engine(notice, cx) == Loaded::Shown =>
            {
                self.mark_payload();
            }
            _ => {}
        }
    }

    fn point_at(&mut self, at: &MouseAt, cx: &mut ToolCx) {
        match &at.target {
            Some(HitTarget::Row { pane, row, .. }) => self.row_click(*pane, *row, cx),
            Some(HitTarget::Pane { pane: DETAIL, .. }) => {
                self.evidence.point_at(at.column, at.row);
            }
            _ => {}
        }
    }

    fn context_menu(&self, at: &MenuTarget) -> Option<Menu> {
        let focus = match at {
            MenuTarget::Keyboard => self.panes.focus(),
            MenuTarget::Pointer(p) => p
                .target
                .as_ref()
                .and_then(HitTarget::pane)
                .map(|(_, p)| p)?,
        };
        if self.form.is_some() {
            return None;
        }
        let mut actions: Vec<Action> = Vec::new();
        let row = match focus {
            TASKS => {
                // Q5 (menu-layout §5.1): every task action, in this order;
                // a disabled row says why.
                let task = self.selected_task();
                let running = task.is_some_and(ScanTask::running);
                let rec = task.and_then(|t| t.record.as_ref());
                let none = task.is_none();
                let rerun_why: Option<&'static str> = if none {
                    Some("no task selected")
                } else if running {
                    Some("still running")
                } else if rec.is_none() {
                    Some("nothing kept for this scan")
                } else if let Some(why) = rec.and_then(|r| no_base_blocker(&r.spec)) {
                    Some(why)
                } else {
                    None
                };
                // The form edits the kept copy; without one only Rerun (which
                // reads the history row) is offered.
                let edit_why = rerun_why.or_else(|| {
                    rec.is_some_and(|r| r.spec.base.is_none())
                        .then_some(NOT_KEPT_EDIT)
                });
                let item = |cmd: ScannerCmd| Item::new(Action::Scanner(cmd));
                let mut entries = vec![
                    Entry::Item(item(ScannerCmd::Open).enabled_if(!none, "no task selected")),
                    Entry::Item(
                        item(ScannerCmd::Rerun)
                            .enabled_if(rerun_why.is_none(), rerun_why.unwrap_or_default()),
                    ),
                    Entry::Item(
                        item(ScannerCmd::RerunEdit)
                            .enabled_if(edit_why.is_none(), edit_why.unwrap_or_default()),
                    ),
                    Entry::Item(item(ScannerCmd::Cancel).enabled_if(running, "not running")),
                    Entry::Item(item(ScannerCmd::ClearFinished)),
                    Entry::Item(
                        item(ScannerCmd::OpenTraffic)
                            .enabled_if(rec.is_some(), "nothing kept for this scan"),
                    ),
                    Entry::Item(Item::new(Action::SendToRecast).enabled_if(
                        rec.is_some_and(|r| r.spec.base.is_some()),
                        "its request was not kept",
                    )),
                    Entry::Item(Item::new(Action::SendToRitual).enabled_if(
                        rec.is_some_and(|r| r.spec.base.is_some()),
                        "its request was not kept",
                    )),
                ];
                if rec.is_some_and(|r| r.parent.is_some()) {
                    entries.push(Entry::Item(item(ScannerCmd::GoParent)));
                }
                // Scry (SCRY2): mark this task as A / B, and compare.
                if let Some(key) = self.selected_task().map(|t| MarkKey::Task(t.id)) {
                    entries.extend(self.scry_rows(key));
                }
                return Some(Menu::new(entries));
            }
            ISSUES | DETAIL if self.selected_issue().is_some() => {
                if focus == ISSUES {
                    actions.push(Action::Scanner(ScannerCmd::Open));
                } else {
                    actions.push(Action::Scanner(ScannerCmd::ViewPrev));
                    actions.push(Action::Scanner(ScannerCmd::ViewNext));
                }
                actions.push(Action::SendToRecast);
                actions.push(Action::SendToRitual);
                actions.push(Action::Scanner(ScannerCmd::OpenTraffic));
                actions.push(Action::Findings(FindingsCmd::CreateFrom));
                self.selected_issue().map(|r| MarkKey::Issue(r.id))
            }
            _ => None,
        };
        if actions.is_empty() {
            return None;
        }
        let mut entries: Vec<Entry> = actions
            .into_iter()
            .map(|a| Entry::Item(Item::new(a)))
            .collect();
        // Scry (SCRY2): mark this row as A / B for the mouse, and compare.
        if let Some(key) = row {
            entries.extend(self.scry_rows(key));
        }
        Some(Menu::new(entries))
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        // The rerun form is modal: it takes every action but Go to Scanner
        // (clicks outside it land on the backdrop and do nothing).
        if self.form.is_some() && !matches!(action, Action::Scanner(ScannerCmd::Show)) {
            self.form_action(action, cx);
            return Handled::Yes;
        }
        match action {
            Action::SendToRecast => {
                self.send_to(SendTo::Recast, cx);
                return Handled::Yes;
            }
            Action::SendToRitual => {
                self.send_to(SendTo::Ritual, cx);
                return Handled::Yes;
            }
            Action::FocusNext | Action::FocusPrev => {
                if *action == Action::FocusNext {
                    self.panes.focus_next();
                } else {
                    self.panes.focus_prev();
                }
                // UA2 (SCAN-02): arriving in Issues shows the selected
                // issue's evidence at once.
                if self.panes.focus() == ISSUES {
                    self.sync_detail(cx);
                }
                return Handled::Yes;
            }
            // UA2 (SCAN-02): the focused detail is a message viewer: arrows,
            // pages, the wheel, clicks and drags move its caret and selection.
            Action::Drag { from, .. } | Action::DragEnd { from, .. }
                if matches!(from.target, Some(HitTarget::Pane { pane: DETAIL, .. })) =>
            {
                self.evidence.handle(action, cx);
                return Handled::Yes;
            }
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at)
                if matches!(at.target, Some(HitTarget::Pane { pane: DETAIL, .. })) =>
            {
                self.panes.set_focus(DETAIL);
                self.evidence.handle(action, cx);
                return Handled::Yes;
            }
            a if self.panes.focus() == DETAIL
                && !matches!(a, Action::Scanner(_) | Action::Findings(_))
                && self.evidence.handle(a, cx) =>
            {
                return Handled::Yes;
            }
            Action::ScrollUp => {
                self.move_selection(-1, cx);
                return Handled::Yes;
            }
            Action::ScrollDown => {
                self.move_selection(1, cx);
                return Handled::Yes;
            }
            Action::PageUp => {
                self.move_selection(-super::PAGE_LINES, cx);
                return Handled::Yes;
            }
            Action::PageDown => {
                self.move_selection(super::PAGE_LINES, cx);
                return Handled::Yes;
            }
            Action::Confirm => {
                self.open(cx);
                return Handled::Yes;
            }
            Action::Click(at) => {
                if let Some(HitTarget::Row { pane, row, .. }) = &at.target {
                    self.row_click(*pane, *row, cx);
                    return Handled::Yes;
                }
            }
            // A double-click on a row is Open (menu-layout §5.1).
            Action::DoubleClick(at) => {
                if let Some(HitTarget::Row { pane, row, .. }) = &at.target {
                    self.row_click(*pane, *row, cx);
                    self.open(cx);
                    return Handled::Yes;
                }
            }
            Action::Scanner(cmd) => return self.command(*cmd, cx),
            _ => {}
        }
        super::handle_pane_navigation(self.panes_mut(), action)
    }

    fn render(
        &self,
        index: TabId,
        area: Rect,
        frame: &mut Frame,
        hits: &mut HitMap,
        cx: &RenderCx,
    ) {
        render::render(self, index, area, frame, hits, cx);
    }
}

impl crate::tools::Sources for Scanner {
    /// The selected issue as a finding's source (Q7: the tutorial writes
    /// its third lead down): its primary evidence row, pinned by id.
    fn finding_source(&self) -> Result<super::findings::source::FindingSource, &'static str> {
        use super::findings::source::{FindingSource, SourceExchange};
        use hexe_core::findings::OriginKind;
        let row = self.issues.get(self.sel_issue).ok_or("no issue selected")?;
        let txn = row
            .view
            .primary
            .as_ref()
            .map(|p| p.txn)
            .or_else(|| row.view.txns.first().copied())
            .ok_or("the issue has no evidence")?;
        let task = self
            .tasks
            .iter()
            .find(|t| t.id == row.task)
            .and_then(|t| t.record.clone())
            .ok_or("the scan's request is not kept")?;
        let request = task
            .spec
            .base
            .as_ref()
            .map(|m| m.as_bytes().to_vec())
            .unwrap_or_default();
        let mut src = FindingSource::new(
            SourceExchange::History(HistoryId(txn)),
            &request,
            task.spec.target.clone(),
            OriginKind::ScanIssue,
            row.view.origin_ref.clone(),
        );
        src.title = row.view.name.clone();
        // UA2 (FINDINGS-04): the check's own text, severity and tags, and the
        // matched bytes as the first highlight.
        let mut draft = src.draft("");
        let f = &row.view.finding;
        draft.title = f.title.clone();
        draft.severity = f.severity;
        draft.tags = f.tags.clone();
        draft.description = f.description.clone();
        draft.remediation = f.remediation.clone();
        src.prefill = Some(Box::new(draft));
        if let Some(loc) = row.view.primary.as_ref().filter(|l| l.txn == txn) {
            src.highlight = Some(hexe_core::findings::Highlight::new(
                loc.side,
                loc.range.clone(),
            ));
        }
        Ok(src)
    }

    fn scry_marks(&self) -> Option<ScryMarks> {
        Some(ScryMarks {
            marked: self
                .marks
                .keys()
                .iter()
                .map(|k| self.row_source(*k))
                .collect(),
            selected: self.selected_key().map(|k| self.row_source(k)),
            mark: Action::Scanner(ScannerCmd::Mark),
        })
    }

    fn graph_node(&self) -> Option<hexe_core::graph::view::EntityRef> {
        // A task stands on its request: the history row it came from, else
        // its first probe; an issue on its first transaction.
        let node = match self.panes.focus() {
            ISSUES | DETAIL => self
                .issue_exchange()
                .map(|(id, ..)| hexe_core::graph::NodeId::Request(id)),
            _ => self.selected_record().and_then(|r| {
                r.spec
                    .base_row
                    .or_else(|| r.txns.first().copied())
                    .filter(|id| *id > 0)
                    .map(|id| hexe_core::graph::NodeId::Request(HistoryId(id)))
            }),
        };
        node.map(hexe_core::graph::view::EntityRef::Node)
    }
}

impl crate::tools::TutorialFacts for Scanner {
    fn tutorial_facts(&self) -> crate::tutorial::check::ToolFacts {
        let task_state = self.tasks.last().map(|t| {
            match t.state {
                TaskState::Running => "running",
                TaskState::Finished { .. } => "done",
                TaskState::Cancelled { .. } => "cancelled",
                TaskState::Rejected(_) => "rejected",
                _ => "stopped",
            }
            .to_owned()
        });
        let recipe_tasks = self
            .tasks
            .iter()
            .filter(|t| {
                t.record.as_ref().is_some_and(|r| {
                    matches!(
                        r.spec.recipe,
                        hexe_core::scanner::task::RecipeChoice::Named { .. }
                    )
                })
            })
            .count();
        crate::tutorial::check::ToolFacts {
            // The Jobs lens's `scans` view (`view is jobs › scans`).
            view: "scans".to_owned(),
            task_state,
            tasks: Some(self.tasks.len()),
            recipe_tasks: Some(recipe_tasks),
            // The check id, once the task record is in (QA-2083: the row's
            // name follows the issue title).
            task_check: self
                .tasks
                .last()
                .and_then(|t| t.record.as_ref())
                .map(|r| r.spec.check_id.clone()),
            ..crate::tutorial::check::ToolFacts::default()
        }
    }
}

impl crate::tools::Modal for Scanner {
    fn modal_open(&self) -> bool {
        self.form.is_some()
    }

    fn modal_window(&self) -> Option<(&'static str, &'static [Hint])> {
        // Mock 4: `Rerun scan │ Intercept off   Tab next field · Enter run ·
        // Esc cancel`, the keys read from the live keymap.
        self.form.as_ref().map(|_| ("Rerun scan", FORM_HINTS))
    }

    fn on_dialog(&mut self, id: DialogId, confirmed: bool, cx: &mut ToolCx) {
        self.on_cancel_answer(id, confirmed, cx);
    }
}

impl crate::tools::LensData for Scanner {
    fn menu_count(&self) -> Option<u64> {
        u64::try_from(self.issues.len()).ok()
    }

    fn context_line<'a>(&'a self, cx: &RenderCx) -> crate::shell::context_line::ContextLine<'a> {
        use crate::shell::context_line::{ContextLine, Count, Crumb};
        if cx.theme.shell.is_lens() {
            // Under the lens shell scans are a Jobs view (menu-layout §5.1,
            // user decision; shell.md L25 item 3): ` Jobs  tools  scans
            // 3 tasks`, `1 running` right (QA-2101: the switcher leads back).
            use crate::shell::lens::{Lens, LensView};
            let mut line = ContextLine::lens(Lens::Jobs, Some(LensView::Scans));
            let n = self.tasks.len();
            let noun = if n == 1 { "task" } else { "tasks" };
            line.crumbs.push(Crumb {
                text: format!("{n} {noun}"),
                action: None,
            });
            let running = self.tasks.iter().filter(|t| t.running()).count();
            if running > 0 {
                line.count = Some(Count::of(running as u64, "running"));
            }
            if self.form.is_none() && n > 0 {
                line.position = Some(format!("{}/{n}", self.sel_task + 1));
            }
            return line;
        }
        let mut line = ContextLine::chip(self.id().title());
        line.count = Some(Count::of(self.issues.len() as u64, "issues"));
        line
    }
}

impl crate::tools::Resizable for Scanner {
    fn split_panes(&self) -> &crate::tools::PaneSet {
        ToolView::panes(self)
    }

    fn split_panes_mut(&mut self) -> &mut crate::tools::PaneSet {
        ToolView::panes_mut(self)
    }

    // Resizable split panes: the layout tree's (boundary 0 tasks/issues
    // over detail, 1 Scan tasks │ Issues). Persisted `[top %, tasks %]`.
    fn toggle_split_at(&mut self, boundary: usize) {
        let _ = self.panes.layout_mut().turn(boundary);
    }
}

impl crate::tools::Marks for Scanner {
    // U5 (L10): scan tasks are bench items: `#4 check name`, then (kept
    // whole, right-aligned) a rerun's parent reference and the state glyph
    // of the task list (`↻1 ✓`; menu-layout §5.1).
    fn bench_items(&self) -> Vec<super::BenchItem> {
        self.tasks
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let glyph = render::state_symbol(&t.state, false);
                let parent = t
                    .record
                    .as_ref()
                    .and_then(|r| r.parent.as_ref())
                    .map(|p| format!("{} ", render::parent_ref(p.number, false)));
                let state = Some(format!("{}{glyph}", parent.unwrap_or_default()));
                let title = match t.number() {
                    Some(n) => format!("#{n} {}", t.name),
                    None => t.name.clone(),
                };
                super::BenchItem {
                    title,
                    state,
                    open: Action::Scanner(ScannerCmd::SelectTask(
                        u16::try_from(i).unwrap_or(u16::MAX),
                    )),
                    heading: None,
                    member: false,
                    marked: false,
                }
            })
            .collect()
    }

    fn bench_active(&self) -> Option<usize> {
        (self.panes.focus() == TASKS && !self.tasks.is_empty()).then_some(self.sel_task)
    }
}
