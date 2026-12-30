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

#[cfg(test)]
mod a3_bar_tests;
pub mod actions;
pub mod feed;
pub mod form;
mod form_render;
mod render;
pub(crate) use render::sev_upper;
mod rows;
pub(crate) mod strip;
pub(crate) mod tree;
#[cfg(test)]
mod tree_tests;

#[cfg(test)]
pub(crate) mod q5_tests;
#[cfg(test)]
mod sc2_tests;
#[cfg(test)]
mod sc3_depth_tests;
#[cfg(test)]
mod sc3_fix_tests;
#[cfg(test)]
mod sc3_tests;
#[cfg(test)]
mod sc3_ux_tests;
#[cfg(test)]
mod sc5_strip_tests;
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
    Hint::new(
        Action::ScryOverlay(crate::scry::ScryOverlayCmd::Compare),
        "compare",
    ),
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
    /// Sends nothing until the user corrects the proxy login; why.
    Paused(String),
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
            Self::Paused(_) => "paused",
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
        matches!(self.state, TaskState::Running | TaskState::Paused(_))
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

/// What a stored-input surfacing (SC8.c) keeps beside its issue row.
#[derive(Debug, Clone)]
pub(super) struct TracedRow {
    /// The task that planted the marker, by its task-book id.
    pub scan: hexe_core::scanner::ScanId,
    /// How long after the plant the marker surfaced (ms).
    pub late_by_ms: u64,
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
    /// Clear the passive issues (SC2).
    ClearPassive,
    /// Run this task's scan again as it was.
    Rerun(hexe_core::scanner::ScanId),
}

/// The retroactive passive sweep in progress (SC2, `scanner-issues.md` §6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Sweep {
    /// The check(s) it reads with.
    pub check: String,
    /// Rows read.
    pub done: u64,
    /// Rows in the store.
    pub total: u64,
}

impl Sweep {
    /// Its percentage (`42`).
    pub(super) fn percent(&self) -> u64 {
        (self.done.min(self.total) * 100)
            .checked_div(self.total)
            .unwrap_or(0)
    }
}

/// A rerun waiting on its `<host> is out of scope` question (SCOPE-MAN).
struct ScopeAsk {
    /// The dialog.
    dialog: DialogId,
    /// The task it reruns.
    task: hexe_core::scanner::ScanId,
    /// What runs.
    spec: Box<hexe_core::scanner::ScanSpec>,
    /// The Rerun with changes… form it came from, shown again on Cancel.
    form: Option<form::RerunForm>,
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
    /// The pair or step strip of the selected issue (SC5 §4–§5).
    strip: Option<strip::Strip>,
    /// The Issues list's source filter (SC2).
    source: rows::SourceFilter,
    /// The row whose occurrences are shown (one at a time, SC2).
    expanded: Option<rows::RowKey>,
    /// Where each passive occurrence was seen, by [`IssueRow::id`].
    passive_targets: std::collections::HashMap<u64, hexe_core::net::Target>,
    /// Occurrences of a passive key counted beyond the ones kept.
    passive_extra: std::collections::HashMap<rows::RowKey, usize>,
    /// The kept occurrences of each passive key, oldest first, by
    /// [`IssueRow::id`] (plan §19 V4: the key→row index; no prefix scans).
    passive_kept: std::collections::HashMap<rows::RowKey, std::collections::VecDeque<u64>>,
    /// Where the selection stood before a run of passive updates, and the
    /// `sel_issue` it was taken at; put back on the next read or action
    /// (plan §19 V4: one anchor per run, not two list builds per update).
    held: Option<(Option<rows::Anchor>, usize)>,
    /// The passive sweep in progress.
    sweep: Option<Sweep>,
    /// The one-time [`SWEEP_NOTICE`] was shown.
    sweep_noted: bool,
    /// `[scanner] passive`, once the config is known.
    passive_on: Option<bool>,
    /// The project scope has no include rule, once the engine is known.
    scope_empty: Option<bool>,
    /// A tutorial chapter runs: passive rows are held back (SC2).
    pub(super) tutorial_quiet: bool,
    /// The Oracle interactions behind an issue, by [`IssueRow::id`] (SC3).
    oast: std::collections::HashMap<u64, crate::engine::ScanOastView>,
    /// Late issues not opened yet, oldest first, by [`IssueRow::id`] (SC3).
    late_unseen: Vec<u64>,
    /// The stored-input surfacings (SC8.c), by [`IssueRow::id`]: the task
    /// that planted the marker (by its task-book id: a task reopened after
    /// a restart has no request id) and how late it surfaced.
    traced: std::collections::HashMap<u64, TracedRow>,
    /// SCOPE-MAN: the rerun waiting on its `<host> is out of scope`
    /// question.
    scope_ask: Option<ScopeAsk>,
    /// `[scope] manual_enforcement` when there is no engine (tests).
    #[cfg(test)]
    pub(crate) test_enforced: Option<bool>,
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
            scope_ask: None,
            #[cfg(test)]
            test_enforced: None,
            sel_task: 0,
            sel_issue: 0,
            evidence: EvidenceView::default(),
            marks: Marks::default(),
            next_issue: 1,
            form: None,
            strip: None,
            source: rows::SourceFilter::default(),
            expanded: None,
            passive_targets: std::collections::HashMap::new(),
            passive_extra: std::collections::HashMap::new(),
            passive_kept: std::collections::HashMap::new(),
            held: None,
            sweep: None,
            sweep_noted: false,
            passive_on: None,
            scope_empty: None,
            tutorial_quiet: false,
            oast: std::collections::HashMap::new(),
            late_unseen: Vec::new(),
            traced: std::collections::HashMap::new(),
        }
    }
}

impl Scanner {
    /// The open rerun form (tests).
    #[cfg(test)]
    pub(crate) fn rerun_form(&self) -> Option<&form::RerunForm> {
        self.form.as_ref()
    }

    /// Progress of the retroactive passive sweep (`scanner-issues.md` §6):
    /// the Issues pane's top line and the status-line chip.
    pub(crate) fn apply_sweep_progress(&mut self, check: &str, done: u64, total: u64) {
        self.sweep = Some(Sweep {
            check: check.to_owned(),
            done,
            total,
        });
    }

    /// The retroactive passive sweep ended: `new` issues booked, `known`
    /// already in the book (`scanner-issues.md` §6).
    pub(crate) fn apply_sweep_done(&mut self, new: usize, known: usize, cx: &mut ToolCx) {
        self.sweep = None;
        if new == 0 {
            cx.toast("Passive sweep done · nothing new", ToastLevel::Info);
        } else {
            cx.toast_keys(
                format!(
                    "Passive sweep done · {new} new, {known} already known · \
                     {{scanner.source_passive}} shows them"
                ),
                ToastLevel::Success,
            );
        }
    }

    /// The passive sweep in progress (render).
    pub(super) fn sweep(&self) -> Option<&Sweep> {
        self.sweep.as_ref()
    }

    /// The source filter (render).
    pub(in crate::tools::scanner) fn source(&self) -> rows::SourceFilter {
        self.source
    }

    /// True when `[scanner] passive` is off.
    pub(super) fn passive_off(&self) -> bool {
        self.passive_on == Some(false)
    }

    /// True when the scope has no include rule (or, with no engine yet
    /// and nothing scanned, is not known to have one).
    pub(super) fn scope_unset(&self) -> bool {
        self.scope_empty
            .unwrap_or(self.tasks.is_empty() && self.issues.is_empty())
    }

    /// Where a passive occurrence was seen.
    pub(super) fn passive_target(&self, id: u64) -> Option<&hexe_core::net::Target> {
        self.passive_targets.get(&id)
    }

    /// True when the row `key` shows its occurrences.
    pub(in crate::tools::scanner) fn is_expanded(&self, key: &rows::RowKey) -> bool {
        self.expanded.as_ref() == Some(key)
    }

    /// Reads the scope's state from the engine (the empty-state copy).
    /// Reads the scope and `[scanner] passive` from the engine (sync
    /// accessors; the empty states and the title's `passive off`).
    fn refresh_scope(&mut self, cx: &ToolCx) {
        if let Some(engine) = cx.engine() {
            self.scope_empty = Some(engine.scope().get().is_empty());
            self.passive_on = Some(engine.passive_enabled());
        }
    }

    pub(super) fn tasks(&self) -> &[ScanTask] {
        &self.tasks
    }

    pub(super) fn sel_task(&self) -> usize {
        self.sel_task
    }

    /// The selected line of the Issues list (where a held anchor puts it).
    pub(super) fn sel_issue(&self) -> usize {
        match &self.held {
            Some((anchor, at)) if *at == self.sel_issue => self.anchored_line(anchor.as_ref()),
            _ => self.sel_issue,
        }
    }

    /// Puts a held selection back (before an action or a notice reads or
    /// moves it). A `sel_issue` written since the hold wins.
    pub(super) fn settle_selection(&mut self) {
        if let Some((anchor, at)) = self.held.take() {
            if at == self.sel_issue {
                self.restore_anchor(anchor);
            }
        }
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
    /// Builds the selected issue's strip and fills its rows (tests).
    #[cfg(test)]
    pub(crate) fn strip_with(&mut self, records: Vec<hexe_core::history::HistoryRecord>) {
        let cx = ToolCx::at(None, std::time::Instant::now());
        self.sync_strip(&cx);
        if let Some(s) = self.strip.as_mut() {
            let shown = s.shown().map(|st| st.txn);
            for r in records {
                if Some(r.summary.id.0) == shown {
                    self.evidence.put(r.clone());
                }
                s.put(Box::new(r));
            }
        }
    }

    /// The selected issue's pair or step strip (SC5), if it has one.
    pub(super) fn strip(&self) -> Option<&strip::Strip> {
        let id = self.selected_issue()?.id;
        self.strip.as_ref().filter(|s| s.issue == id)
    }

    /// Builds the selected issue's strip when it has none, and asks for the
    /// stops' rows it still lacks.
    fn sync_strip(&mut self, cx: &ToolCx) {
        let Some(row) = self.selected_issue() else {
            self.strip = None;
            return;
        };
        let id = row.id;
        if self.strip.as_ref().is_none_or(|s| s.issue != id) {
            let check = self
                .task_of(row)
                .and_then(|t| t.record.as_ref())
                .and_then(|r| r.spec.check.clone());
            self.strip = check.and_then(|c| strip::Strip::build(id, &row.view, &c));
        }
        let (Some(s), Some(engine)) = (self.strip.as_mut(), cx.engine()) else {
            return;
        };
        for txn in s.wanted() {
            let request = engine.load_history(HistoryId(txn));
            s.asked(request, txn);
        }
    }

    /// Shows stop `at` of the strip on `side` (the probe walk, a click).
    fn show_stop(&mut self, at: usize, side: Side, cx: &mut ToolCx) {
        let Some(s) = self.strip.as_mut() else {
            return;
        };
        let Some(txn) = s.stops.get(at).map(|st| st.txn) else {
            return;
        };
        s.at = at;
        s.diff = None;
        let primary = self
            .issue_exchange()
            .filter(|(id, ..)| id.0 == txn)
            .and_then(|(_, side, span)| span.map(|sp| (side, sp)));
        self.evidence
            .show(HistoryId(txn), side, primary.into_iter().collect(), cx);
        self.mark_payload();
    }

    /// The probe walk (SC5 §4): baseline, a, b (or the steps), each
    /// request then response. `false` when the issue has no strip.
    fn walk(&mut self, forward: bool, cx: &mut ToolCx) -> bool {
        self.sync_strip(cx);
        let Some(s) = self.strip() else {
            return false;
        };
        let n = s.stops.len().max(1);
        let side = self.evidence.side();
        let (at, side) = match (forward, side) {
            (true, Side::Request) => (s.at, Side::Response),
            (true, Side::Response) => ((s.at + 1) % n, Side::Request),
            (false, Side::Response) => (s.at, Side::Request),
            (false, Side::Request) => ((s.at + n - 1) % n, Side::Response),
        };
        self.show_stop(at, side, cx);
        true
    }

    /// `scanner.evidence_diff`: diff mode on a pair issue, else the reason.
    fn evidence_diff(&mut self, cx: &mut ToolCx) {
        self.sync_strip(cx);
        let id = self.selected_issue().map(|r| r.id);
        match self.strip.as_mut().filter(|s| Some(s.issue) == id) {
            None => cx.toast("Diff b against a · not a pair issue", ToastLevel::Info),
            Some(s) if !s.is_pair() => {
                cx.toast("Diff b against a · not a pair issue", ToastLevel::Info)
            }
            Some(s) => {
                if !s.toggle_diff() {
                    cx.toast("Diff b against a · still loading", ToastLevel::Info);
                }
            }
        }
    }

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
        let compare = Item::new(Action::ScryOverlay(crate::scry::ScryOverlayCmd::Compare)).label(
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
            if rows::is_passive(&row.view) {
                return format!("Passive {}", row.view.name);
            }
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
        let (_, _, occ) = self.selected_line()?;
        self.issues.get(occ)
    }

    /// True when the selected issue is a passive one.
    fn passive_selected(&self) -> bool {
        self.selected_issue()
            .is_some_and(|r| rows::is_passive(&r.view))
    }

    /// True when the selected issue's request went to a host out of scope
    /// (SR8.a).
    fn third_party_selected(&self) -> bool {
        self.selected_issue().is_some_and(|r| r.view.third_party())
    }

    /// The shown exchange for the message node's verbs: a third party's has
    /// no target, so the node offers no send (SR8.a).
    pub(super) fn shown_exchange(&self) -> crate::ui::roles::message::Exchange {
        let mut ex = self.evidence.exchange();
        if self.third_party_selected() {
            ex.target = None;
        }
        ex
    }

    /// An issue's `menu`: both sends are disabled with the reason when its
    /// request went to a third party (SR8.a). The rows must be listed: the
    /// app adds the request's graph pivots to the menu and leaves out only
    /// a send that is already a row (`menu::pivot_entries_for`).
    fn refuse_third_party_sends(&self, mut menu: Menu) -> Menu {
        if self.third_party_selected() {
            for a in [Action::SendToRecast, Action::SendToRitual] {
                menu.disable_action(&a, THIRD_PARTY_ROW);
            }
        }
        menu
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
            ScanUpdate::Paused(why) => {
                if let Some(t) = self.tasks.iter_mut().find(|t| t.id == scan && t.running()) {
                    t.state = TaskState::Paused(why.clone());
                }
            }
            ScanUpdate::Resumed => {
                if let Some(t) = self.tasks.iter_mut().find(|t| t.id == scan && t.running()) {
                    t.state = TaskState::Running;
                }
            }
            ScanUpdate::Issue(view) => {
                // A scan's issue keeps the selected line's index (the scan
                // the user just ran lists its issue where it was looked
                // for); a passive one never moves the selection (§6).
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
            // SC3: the interactions of the issue this scan just reported.
            ScanUpdate::Interactions(view) => {
                if let Some(row) = self.issues.iter().rev().find(|r| r.task == scan) {
                    let id = row.id;
                    if view.late_by_ms.is_some() && !self.late_unseen.contains(&id) {
                        self.late_unseen.push(id);
                    }
                    self.oast.insert(id, (**view).clone());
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

    /// Applies a stored-input surfacing (SC8.c): the task (found by its
    /// task-book id, listed or not) is shown as it is now, `late`, and the
    /// issue joins the Issues list under it. Returns the toast's text.
    pub(super) fn apply_scan_late(
        &mut self,
        task: &CoreTask,
        view: &ScanIssueView,
        late_by_ms: u64,
    ) -> String {
        let at = self
            .tasks
            .iter()
            .position(|t| t.record.as_ref().is_some_and(|r| r.id == task.id));
        // The row keeps the id it has: `0` for a task loaded from the
        // project (the issue is then tied to it by the task-book id).
        let scan = at.and_then(|i| self.tasks.get(i)).map_or(0, |t| t.id);
        let row = Self::row_of(scan, task);
        match at.and_then(|i| self.tasks.get_mut(i)) {
            Some(slot) => *slot = row,
            None => self.tasks.push(row),
        }
        let id = self.next_issue;
        self.next_issue += 1;
        self.issues.push(IssueRow {
            id,
            task: scan,
            view: view.clone(),
        });
        self.traced.insert(
            id,
            TracedRow {
                scan: task.id.clone(),
                late_by_ms,
            },
        );
        self.late_unseen.push(id);
        // A check name and a target are data: no `{action.id}` in them.
        format!(
            "Late hit · {} on {} · surfaced {} after the plant · {{scanner.open_late}}",
            no_placeholders(&view.name),
            no_placeholders(&task.spec.target.authority()),
            late_words(late_by_ms)
        )
    }

    /// The stored-input surfacing behind issue `id`, if it is one (SC8.c).
    pub(super) fn traced_of(&self, id: u64) -> Option<&TracedRow> {
        self.traced.get(&id)
    }

    /// `Some` when issue `id` is a late one (SC3 out-of-band, SC8.c stored
    /// input): how late, in ms.
    pub(super) fn late_ms_of(&self, id: u64) -> Option<u64> {
        self.oast
            .get(&id)
            .and_then(|o| o.late_by_ms)
            .or_else(|| self.traced.get(&id).map(|t| t.late_by_ms))
    }

    /// How late task `scan`'s planted marker surfaced, when this session
    /// saw it (SC8.c; the first surfacing).
    pub(super) fn traced_gap_of(&self, scan: &hexe_core::scanner::ScanId) -> Option<u64> {
        self.issues
            .iter()
            .filter_map(|r| self.traced.get(&r.id))
            .find(|t| &t.scan == scan)
            .map(|t| t.late_by_ms)
    }

    fn move_selection(&mut self, delta: i32, cx: &mut ToolCx) {
        match self.panes.focus() {
            TASKS => self.sel_task = step(self.sel_task, delta, self.tasks.len()),
            ISSUES => {
                self.sel_issue = step(self.sel_issue, delta, self.line_count());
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
                self.feed_all(cx);
                if let Some(engine) = cx.engine() {
                    engine.scan_tasks_clear_finished();
                }
            }
            ScannerCmd::ViewNext => {
                if !self.walk(true, cx) {
                    self.set_view(Side::Response, cx);
                }
            }
            ScannerCmd::ViewPrev => {
                if !self.walk(false, cx) {
                    self.set_view(Side::Request, cx);
                }
            }
            ScannerCmd::StripStop(n) => {
                self.sync_strip(cx);
                self.show_stop(usize::from(n), Side::Response, cx);
            }
            ScannerCmd::Mark => self.mark(cx),
            ScannerCmd::Rerun | ScannerCmd::RerunEdit if !self.issue_task_selected(cx) => {}
            ScannerCmd::Rerun => self.rerun(cx),
            ScannerCmd::RerunEdit => self.open_form(cx),
            ScannerCmd::OpenTraffic => self.open_traffic(cx),
            ScannerCmd::GoParent => self.go_parent(cx),
            // The form's clicks reach it through `form_action`.
            ScannerCmd::FormField(_)
            | ScannerCmd::FormOpen(_)
            | ScannerCmd::FormPick(_)
            | ScannerCmd::FormButton(_) => {}
            ScannerCmd::IssueExpand => self.expand(cx),
            ScannerCmd::IssueCollapse => self.collapse(cx),
            ScannerCmd::SourceNext => self.set_source(self.source.next(), cx),
            ScannerCmd::SourceAll => self.set_source(rows::SourceFilter::All, cx),
            ScannerCmd::SourceActive => self.set_source(rows::SourceFilter::Active, cx),
            ScannerCmd::SourcePassive => self.set_source(rows::SourceFilter::Passive, cx),
            ScannerCmd::ClearPassive => self.ask_clear_passive(cx),
            ScannerCmd::PassiveSweepCancel => self.cancel_sweep(cx),
            // SC5 §4: the pair strip's diff view.
            ScannerCmd::EvidenceDiff => self.evidence_diff(cx),
            // App-level (`forget_scan_params`); never reaches the tool.
            ScannerCmd::ParamsForget => {}
            ScannerCmd::OpenLate => self.open_late(cx),
            ScannerCmd::OpenOracle => self.open_oracle(cx),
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

    /// The toast of a late hit on scan `scan`'s newest issue (SC3 §2.1).
    fn late_toast(&self, scan: RequestId, late_by_ms: u64) -> String {
        let row = self.issues.iter().rev().find(|r| r.task == scan);
        // A check name (and a target) are data: braces in them must not
        // become `{action.id}` placeholders in the keyed toast.
        let check = row.map_or_else(|| "scan".to_owned(), |r| no_placeholders(&r.view.name));
        let target = self
            .tasks
            .iter()
            .find(|t| t.id == scan)
            .and_then(|t| t.record.as_ref())
            .map(|r| no_placeholders(&r.spec.target.authority()))
            .unwrap_or_default();
        let on = if target.is_empty() {
            String::new()
        } else {
            format!(" on {target}")
        };
        format!(
            "Late hit · {check}{on} · {} after the scan ended · {{scanner.open_late}}",
            late_words(late_by_ms)
        )
    }

    /// `scanner.open_late` (SC3 §8): selects the newest late issue not
    /// opened yet (the newest late one when all were opened).
    fn open_late(&mut self, cx: &mut ToolCx) {
        let id = self.late_unseen.pop().or_else(|| {
            self.issues
                .iter()
                .rev()
                .find(|r| self.late_ms_of(r.id).is_some())
                .map(|r| r.id)
        });
        let Some(occ) = id.and_then(|id| self.issues.iter().position(|r| r.id == id)) else {
            cx.toast("No late hits", ToastLevel::Info);
            return;
        };
        if self.source == rows::SourceFilter::Passive {
            self.source = rows::SourceFilter::All;
        }
        if let Some(line) = self.line_of_occurrence(occ) {
            self.sel_issue = line;
        }
        let _ = self.panes.set_focus(ISSUES);
        self.load_detail(cx);
    }

    /// `scanner.open_oracle` (SC3 §8): opens the selected issue's Oracle
    /// interaction in Oracle (its payload's interactions).
    fn open_oracle(&mut self, cx: &mut ToolCx) {
        let label = self
            .selected_issue()
            .and_then(|r| self.oast.get(&r.id))
            .and_then(|o| o.rows.first())
            .map(|r| r.label.clone());
        match label.and_then(|l| hexe_core::oast::PayloadId::parse(&l).ok()) {
            Some(id) => cx.request(crate::tools::AppRequest::ShowOastPayload(id)),
            None => cx.toast("This issue has no Oracle interaction", ToastLevel::Info),
        }
    }

    /// The Oracle interactions of issue `id` (render, SC3).
    pub(super) fn oast_of(&self, id: u64) -> Option<&crate::engine::ScanOastView> {
        self.oast.get(&id)
    }

    /// Late issues not opened yet (tests; the status chip is a follow-up).
    #[cfg(test)]
    pub(crate) fn late_unseen(&self) -> usize {
        self.late_unseen.len()
    }

    /// Rerun from the Issues list (§8): the selected issue's task is
    /// selected first; a passive issue has none (`passive · seen, not
    /// sent`). False when the rerun stops here.
    fn issue_task_selected(&mut self, cx: &mut ToolCx) -> bool {
        if !matches!(self.panes.focus(), ISSUES | DETAIL) {
            return true;
        }
        let Some(row) = self.selected_issue() else {
            return true;
        };
        if rows::is_passive(&row.view) {
            cx.toast(
                format!("Rerun refused · {PASSIVE_NOT_SENT}"),
                ToastLevel::Info,
            );
            return false;
        }
        match self.task_index_of(row) {
            Some(i) => {
                self.sel_task = i;
                true
            }
            None => {
                cx.toast(
                    "Rerun refused · this issue's scan is not listed",
                    ToastLevel::Info,
                );
                false
            }
        }
    }

    /// `scanner.issue_expand`: lists the selected row's occurrences under
    /// it (one row at a time); the selection stays on the row.
    fn expand(&mut self, cx: &mut ToolCx) {
        let Some((row, ..)) = self.selected_line() else {
            cx.toast("No issue selected", ToastLevel::Info);
            return;
        };
        let anchor = self.anchor();
        self.expanded = Some(row.key);
        self.restore_anchor(anchor);
    }

    /// `scanner.issue_collapse`: hides the occurrences; a selected
    /// occurrence hands the selection to its row.
    fn collapse(&mut self, cx: &mut ToolCx) {
        let Some(row) = self.selected_line().map(|(r, ..)| r) else {
            return;
        };
        if self.expanded.take().is_some() {
            let rows = self.rows();
            let lines = self.lines_of(&rows);
            if let Some(i) = lines.iter().position(|l| match l {
                rows::Line::Row(r) => rows.get(*r).is_some_and(|x| x.key == row.key),
                rows::Line::Occurrence(..) => false,
            }) {
                self.sel_issue = i;
            }
            self.sync_detail(cx);
        }
    }

    /// The source filter (§3): hides rows, never deletes them.
    fn set_source(&mut self, source: rows::SourceFilter, cx: &mut ToolCx) {
        let anchor = self.anchor();
        self.source = source;
        self.restore_anchor(anchor);
        if self.panes.focus() != TASKS {
            self.sync_detail(cx);
        }
    }

    /// `scanner.clear_passive`: asks first (Cancel default), then clears
    /// the passive rows here and in the issue book.
    fn ask_clear_passive(&mut self, cx: &mut ToolCx) {
        let (n, _) = self.source_counts();
        if n == 0 {
            cx.toast("No passive issues to clear", ToastLevel::Info);
            return;
        }
        if self.asked.any(|a| *a == Ask::ClearPassive) {
            return;
        }
        let dialog = Dialog::destructive(
            ToolId::Scanner,
            format!("Clear {n} passive issues?"),
            vec!["They return when matching traffic is seen again.".into()],
            ("clears them", "keeps them"),
            "Clear",
            Action::Scanner(ScannerCmd::ClearPassive),
        );
        self.asked.ask(&dialog, Ask::ClearPassive);
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// Clears the passive rows (a confirmed `scanner.clear_passive`).
    fn clear_passive(&mut self, cx: &mut ToolCx) {
        let anchor = self.anchor();
        self.issues.retain(|r| !rows::is_passive(&r.view));
        self.passive_targets.clear();
        self.passive_extra.clear();
        self.passive_kept.clear();
        if matches!(self.expanded, Some(rows::RowKey::Passive { .. })) {
            self.expanded = None;
        }
        self.prune_marks();
        self.restore_anchor(anchor);
        self.sync_detail(cx);
        if let Some(engine) = cx.engine() {
            engine.scan_issues_clear_passive();
        }
        self.feed_all(cx);
        cx.toast("Passive issues cleared", ToastLevel::Info);
    }

    /// `scanner.passive_sweep_cancel`: stops the sweep; what it found stays.
    fn cancel_sweep(&mut self, cx: &mut ToolCx) {
        if self.sweep.take().is_none() {
            cx.toast("No passive sweep is running", ToastLevel::Info);
            return;
        }
        if let Some(engine) = cx.engine() {
            engine.passive_sweep_cancel();
        }
        cx.toast(
            "Passive sweep stopped · what it found stays",
            ToastLevel::Info,
        );
    }

    /// Drops marks on rows that went away (by key: no stale indices).
    fn prune_marks(&mut self) {
        let tasks: std::collections::HashSet<RequestId> = self.tasks.iter().map(|t| t.id).collect();
        let issues: std::collections::HashSet<u64> = self.issues.iter().map(|r| r.id).collect();
        self.marks.retain(|k| match k {
            MarkKey::Task(id) => tasks.contains(id),
            MarkKey::Issue(id) => issues.contains(id),
        });
    }

    /// Why the selected issue's scan cannot be rerun from its row, if it
    /// cannot (the engine-side checks run when it is pressed).
    fn issue_rerun_blocker(&self) -> Option<&'static str> {
        let row = self.selected_issue()?;
        let Some(task) = self.task_of(row) else {
            return Some("this issue's scan is not listed");
        };
        if task.running() {
            return Some("still running");
        }
        let Some(rec) = &task.record else {
            return Some("nothing kept for this scan");
        };
        no_base_blocker(&rec.spec)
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
        // SCOPE-MAN: the scope is settled when it starts (`start_rerun`
        // asks while manual enforcement is on); the runner checks every
        // probe against it again.
        if let Some(engine) = cx.engine() {
            if !engine.active_checks() {
                return Some("active checks are off · Your setup turns them on");
            }
            if check.is_intrusive() && !engine.intrusive_checks() {
                return Some("intrusive checks are off in Settings");
            }
        }
        None
    }

    /// Rerun: the selected task's spec again, as it was, once the user said
    /// yes and the scope check passed; a new task naming its parent (Q5).
    /// Never shows a form. A target out of scope asks its own question
    /// instead ([`Self::start_rerun`]), an excluded one is refused.
    fn rerun(&mut self, cx: &mut ToolCx) {
        let Some(rec) = self.selected_record() else {
            cx.toast("No scan task selected", ToastLevel::Info);
            return;
        };
        if let Some(why) = self.rerun_blocker(cx) {
            cx.toast(format!("Rerun refused · {why}"), ToastLevel::Warn);
            return;
        }
        let Some(engine) = cx.engine() else {
            cx.toast("The engine is still starting · try again", ToastLevel::Info);
            return;
        };
        use crate::scope_gate::ScanScope;
        let scope = crate::scope_gate::scan_scope(
            &engine.scope().get(),
            &rec.spec.target,
            rec.spec.base.as_ref(),
        );
        let asks_itself = match scope {
            ScanScope::In => false,
            ScanScope::Excluded => true,
            ScanScope::Out => self.enforced(cx),
        };
        if asks_itself {
            self.start_rerun(&rec, (*rec.spec).clone(), None, cx);
            return;
        }
        if self.asked.any(|a| *a == Ask::Rerun(rec.id.clone())) {
            return;
        }
        let dialog = rerun_dialog(&rec, matches!(scope, ScanScope::Out));
        self.asked.ask(&dialog, Ask::Rerun(rec.id.clone()));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// Whether `[scope] manual_enforcement` is on (SCOPE-MAN).
    fn enforced(&self, cx: &ToolCx) -> bool {
        #[cfg(test)]
        if let Some(on) = self.test_enforced {
            return on;
        }
        cx.engine().is_none_or(|e| e.manual_enforcement())
    }

    /// Starts `spec` as a rerun of `rec`. SCOPE-MAN: a target out of scope
    /// asks `<host> is out of scope` while manual enforcement is on (unless
    /// `accepted` is that target, the answer), runs widened by exactly
    /// that target when it is off; an excluded target is refused.
    fn start_rerun(
        &mut self,
        rec: &CoreTask,
        mut spec: hexe_core::scanner::ScanSpec,
        accepted: Option<hexe_core::net::Target>,
        cx: &mut ToolCx,
    ) {
        let Some(engine) = cx.engine() else {
            cx.toast("The engine is still starting · try again", ToastLevel::Info);
            return;
        };
        let target = spec.target.clone();
        let accepted = accepted.filter(|a| *a == target);
        let scope = engine.scope().get();
        let accepted = match crate::scope_gate::scan_scope(&scope, &target, spec.base.as_ref()) {
            crate::scope_gate::ScanScope::In => None,
            crate::scope_gate::ScanScope::Excluded => {
                let why = crate::scope_gate::excluded_toast(&target.authority());
                cx.toast(
                    why.replacen("Not scanned", "Rerun refused", 1),
                    ToastLevel::Warn,
                );
                return;
            }
            crate::scope_gate::ScanScope::Out if accepted.is_some() => accepted,
            crate::scope_gate::ScanScope::Out if !self.enforced(cx) => Some(target),
            crate::scope_gate::ScanScope::Out => {
                let dialog = crate::scope_gate::ask(
                    crate::dialog::Purpose::Tool(ToolId::Scanner),
                    &target.authority(),
                    crate::scope_gate::Send::Scan,
                );
                self.scope_ask = Some(ScopeAsk {
                    dialog: dialog.id,
                    task: rec.id.clone(),
                    spec: Box::new(spec),
                    form: None,
                });
                cx.request(AppRequest::Confirm(Box::new(dialog)));
                return;
            }
        };
        let Some(engine) = cx.engine() else {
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
        engine.scan_quick(
            crate::engine::ScanRequest::rerun(spec, rec.id.clone()).accepting(accepted),
        );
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
        // §7: an inconclusive run opens on the field its reason names.
        if let TaskState::Finished {
            verdict: ScanVerdictView::Inconclusive(reason),
            ..
        } = &task.state
        {
            match render::inconclusive_kind(reason) {
                Some(render::Inconclusive::Budget) => f.focus = form::Field::MaxRequests,
                Some(render::Inconclusive::Noisy) => f.focus = form::Field::Calibrate,
                Some(render::Inconclusive::NoReply | render::Inconclusive::NoOracle) | None => {}
            }
        }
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
        f.env.scope_now = Some(engine.scope().get());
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
                self.start_rerun(&rec, (*rec.spec).clone(), None, cx);
                self.keep_form_while_asked(f);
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
                self.start_rerun(&rec, *spec, None, cx);
                self.keep_form_while_asked(f);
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
                        // A filter that hides it gives way.
                        if self.source == rows::SourceFilter::Passive {
                            self.source = rows::SourceFilter::All;
                        }
                        self.sel_issue = self.line_of_occurrence(i).unwrap_or(0);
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

    /// The answer to a rerun's `<host> is out of scope` (SCOPE-MAN): run it
    /// once (`turn_off`: after turning manual enforcement off), or nothing.
    fn scope_answer(&mut self, run: bool, turn_off: bool, cx: &mut ToolCx) {
        let Some(ScopeAsk {
            task, spec, form, ..
        }) = self.scope_ask.take()
        else {
            return;
        };
        if !run {
            // Cancel changes nothing: the form, if it asked, is back.
            if form.is_some() {
                self.form = form;
            }
            cx.toast("Rerun cancelled · nothing was sent", ToastLevel::Info);
            return;
        }
        let Some(rec) = self.record_of(&task) else {
            return;
        };
        let target = spec.target.clone();
        self.start_rerun(&rec, *spec, Some(target), cx);
        if turn_off {
            cx.request(AppRequest::ScopeEnforcementOff);
        }
    }

    /// A form whose Run asked `<host> is out of scope` waits with the
    /// question (shown again if it is cancelled).
    fn keep_form_while_asked(&mut self, f: form::RerunForm) {
        if let Some(a) = self.scope_ask.as_mut().filter(|a| a.form.is_none()) {
            a.form = Some(f);
        }
    }

    /// The answer to a confirm: a cancel stops the scan and remembers it so
    /// its final verdict renders as `cancelled`; Clear passive clears.
    fn on_answer(&mut self, id: DialogId, confirmed: bool, cx: &mut ToolCx) {
        let scan = match self.asked.answer(id) {
            Some(Ask::CancelScan(scan)) => scan,
            Some(Ask::ClearPassive) => {
                if confirmed {
                    self.clear_passive(cx);
                }
                return;
            }
            Some(Ask::Rerun(id)) => {
                if confirmed {
                    match self.record_of(&id) {
                        Some(rec) => self.start_rerun(&rec, (*rec.spec).clone(), None, cx),
                        None => cx.toast("That scan was cleared", ToastLevel::Info),
                    }
                }
                return;
            }
            None => return,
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
        let anchor = self.anchor();
        self.tasks.retain(|t| keep.contains(&t.id));
        // §3: only the active issues of finished tasks; passive rows stay
        // (`scanner.clear_passive` clears them).
        self.issues
            .retain(|r| keep.contains(&r.task) || rows::is_passive(&r.view));
        self.cancelled.retain(|id| keep.contains(id));
        let issues = &self.issues;
        self.oast.retain(|id, _| issues.iter().any(|r| r.id == *id));
        self.traced
            .retain(|id, _| issues.iter().any(|r| r.id == *id));
        self.late_unseen
            .retain(|id| issues.iter().any(|r| r.id == *id));
        if matches!(self.expanded, Some(rows::RowKey::Active { .. })) {
            self.expanded = None;
        }
        // Marks on rows that went away go too (by key: no stale indices).
        self.prune_marks();
        self.sel_task = self.sel_task.min(self.tasks.len().saturating_sub(1));
        self.restore_anchor(anchor);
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
        self.sync_strip(cx);
        // The viewer opens on the evidence's own stop.
        if let Some(s) = self.strip.as_mut() {
            if let Some(at) = s.stops.iter().position(|st| st.txn == id.0) {
                s.at = at;
            }
        }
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
            .and_then(|r| self.task_of(r))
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
        if self.third_party_selected() {
            cx.toast(THIRD_PARTY_NOT_SENT, ToastLevel::Info);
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
            ISSUES if row < self.line_count() => {
                self.sel_issue = row;
                self.load_detail(cx);
            }
            _ => {}
        }
    }
}

/// What the first sweep says, once (§6): what the checks read.
const SWEEP_NOTICE: &str =
    "Passive checks read in-scope traffic and its Referers · nothing is sent";

/// Why a passive issue has no Rerun (§4).
const PASSIVE_NOT_SENT: &str = "passive · seen, not sent";

/// Why an issue's request that went to a third party is not sent to a tool
/// (SR8.a).
pub(crate) const THIRD_PARTY_NOT_SENT: &str = "that request went to a host out of scope";

/// The same on a menu's row: a menu keeps a reason whole and cuts the row's
/// name, so both sends would read `Send to …`.
const THIRD_PARTY_ROW: &str = "went to a host out of scope";

/// Why Rerun with changes… is refused for a task without a kept copy.
const NOT_KEPT_EDIT: &str = "the request was not kept (over 1 MiB) · Rerun reads its history row";

/// The question before a scan runs again: what is sent, and where. The
/// check's name and the point come from files and traffic (escaped).
fn rerun_dialog(rec: &CoreTask, out_of_scope: bool) -> Dialog {
    use crate::ui::escape::escaped_text;
    let requests = match rec.budget {
        1 => "at most 1 request".to_owned(),
        n => format!("at most {n} requests"),
    };
    let target = crate::ui::target_text::fit_target(
        &escaped_text(&rec.spec.target.authority()),
        crate::ui::target_text::WRAPPED,
    );
    let mut lines = vec![format!("Sends {requests} to {target}.")];
    if out_of_scope {
        lines.push(format!("Not in scope: {target}"));
    }
    lines.push("It becomes a new scan. This one and its issues stay.".into());
    Dialog::confirm(
        ToolId::Scanner,
        format!("Run {} again?", escaped_text(&rec.spec.check_name)),
        lines,
        "Enter runs it · Esc cancels".into(),
        "Run",
        false,
    )
    .wrapping()
}

/// Why a task without a kept copy of its request cannot be rerun: only when
/// it has no history row to read instead (QA-1745; a row that is gone is
/// refused by the engine with that reason).
fn no_base_blocker(spec: &hexe_core::scanner::ScanSpec) -> Option<&'static str> {
    (spec.base.is_none() && spec.base_row.is_none())
        .then_some("the request was not kept (over 1 MiB) and has no history row")
}

/// Home/End/page through the shared list navigation (roles-tables §2.2);
/// the selection and its side effects stay `move_selection`'s.
impl super::list_nav::ListNav for Scanner {
    fn nav_len(&self) -> usize {
        match self.panes.focus() {
            TASKS => self.tasks.len(),
            ISSUES => self.line_count(),
            _ => 0,
        }
    }

    fn nav_selected(&self) -> Option<usize> {
        match self.panes.focus() {
            TASKS => Some(self.sel_task),
            ISSUES => Some(self.sel_issue),
            _ => None,
        }
    }

    fn nav_select(&mut self, i: usize, cx: &mut ToolCx) {
        // The view's own stepper carries the side effects; the step is
        // the distance to the row the helper chose.
        let at = self.nav_selected().unwrap_or(0);
        let delta = i32::try_from(i)
            .unwrap_or(i32::MAX)
            .saturating_sub(i32::try_from(at).unwrap_or(i32::MAX));
        self.move_selection(delta, cx);
    }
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
    use crate::tools::descriptor::{
        BenchEntry, Count, GoList, LensPlacement, PaletteEntry, TabDescriptor,
    };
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
        // No action starts a scan from inside the empty tool (a scan needs
        // a request and a point), so the second line carries the way in.
        bench: Some(BenchEntry::new(
            "Scanner is empty",
            "Scans you start from a request ({insertion.toggle}, then pick a check) and the issues passive checks find.",
            &[],
        )),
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
        render::pane_rects(self, area, crate::shell::Geometry::Flush)
    }

    crate::tools::resizable_self!();
    crate::tools::marks_self!();
    crate::tools::lens_data_self!();
    crate::tools::modal_self!();
    crate::tools::tutorial_self!();
    crate::tools::sources_self!();

    fn tree(&self) -> crate::dispatch::LensTree {
        // ST5: the Scans view is drawn from its tree.
        tree::lens_tree(self)
    }

    fn pane_chain(&self, pane: usize) -> Vec<crate::keymap::Context> {
        use crate::keymap::Context::*;
        // The rerun form is a text-entry modal: bare letters type into its
        // Target field and never reach the task list's keys.
        if self.form.is_some() {
            return vec![TextInput];
        }
        match pane {
            // The evidence viewer's find field has the keys.
            DETAIL if self.evidence.pane().typing() => vec![TextInput, Scanner],
            DETAIL => vec![Editor, Scanner],
            _ => vec![List, Scanner],
        }
    }

    fn hint_enabled(&self, action: &Action) -> bool {
        match action {
            // UX-03-03 #3: `Del cancel` only on a task that still runs.
            Action::Scanner(ScannerCmd::Cancel) => {
                self.selected_task().is_some_and(|t| t.running())
            }
            // SR8.a: a third party's request is not sent to a tool.
            Action::SendToRecast => self.panes.focus() == TASKS || !self.third_party_selected(),
            _ => true,
        }
    }

    fn hints(&self) -> &'static [Hint] {
        match self.panes.focus() {
            TASKS | ISSUES if !self.marks.is_empty() => MARKED_HINTS,
            TASKS => TASK_HINTS,
            ISSUES if self.line_count() >= 2 => ISSUE_MARKABLE_HINTS,
            ISSUES => ISSUE_HINTS,
            DETAIL if self.evidence.side() == Side::Response => DETAIL_RESPONSE_HINTS,
            _ => DETAIL_HINTS,
        }
    }

    fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        use crate::ui::roles::field::{help, TextField};
        if let Some(f) = &mut self.form {
            return (f.focus == form::Field::Target && f.params_form.is_none())
                .then(|| TextField::new(&mut f.target, help::TARGET));
        }
        (self.panes.focus() == DETAIL)
            .then(|| self.evidence.text_field())
            .flatten()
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

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, cx: &mut ToolCx) {
        // A3: the lists show the rows that end at their selection, so their
        // scroll bar moves the selection (as the palette's does).
        let bar = crate::ui::kit::scrollbar::asked(wheel);
        match (pane, bar) {
            (DETAIL, _) => {
                self.evidence.handle(wheel, cx);
            }
            (TASKS, Some((to, view))) => {
                self.sel_task = crate::ui::kit::scrollbar::select_for(
                    self.sel_task,
                    to,
                    view,
                    self.tasks.len(),
                );
            }
            (ISSUES, Some((to, view))) => {
                self.settle_selection();
                self.sel_issue = crate::ui::kit::scrollbar::select_for(
                    self.sel_issue,
                    to,
                    view,
                    self.line_count(),
                );
                self.load_detail(cx);
            }
            _ => self.panes.scroll_by(pane, delta),
        }
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        if !matches!(notice, EngineNotice::PassiveIssue { .. }) {
            self.settle_selection();
        }
        match notice {
            EngineNotice::ScanTasks(tasks) => {
                self.apply_loaded(tasks);
                self.refresh_scope(cx);
            }
            EngineNotice::PassiveSwitched { enabled } => self.passive_on = Some(*enabled),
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
                // SC3 §2.1: a late hit is quiet on screen, loud in the status
                // line (not during a tutorial chapter: the chip is enough).
                if let ScanUpdate::Interactions(view) = update {
                    if let (Some(ms), false) = (view.late_by_ms, self.tutorial_quiet) {
                        let text = self.late_toast(*scan, ms);
                        cx.toast_keys(text, ToastLevel::Warn);
                    }
                }
                if let ScanUpdate::Paused(why) = update {
                    let text = format!("Scan paused · {why} · goes on when it is corrected");
                    cx.toast(text, ToastLevel::Warn);
                }
                // A refusal (the common case is out of scope) is otherwise
                // silent: surface the reason at once (QA-1150).
                if let ScanUpdate::Rejected(reason) = update {
                    cx.toast(format!("Scan not sent · {reason}"), ToastLevel::Warn);
                }
            }
            // SC8.c: a planted marker surfaced; the notice names the task
            // (it may have been reopened after a restart), not a request.
            EngineNotice::ScanLate {
                task,
                issue,
                late_by_ms,
            } => {
                let text = self.apply_scan_late(task, issue, *late_by_ms);
                if !self.tutorial_quiet {
                    cx.toast_keys(text, ToastLevel::Warn);
                }
            }
            // SC5: a strip stop's row (status, size, step id, the diff).
            EngineNotice::HistoryRecord { request, result }
                if self.strip.as_ref().is_some_and(|s| s.owns(*request)) =>
            {
                if let Some(s) = self.strip.as_mut() {
                    s.landed(*request, result.clone().ok().flatten());
                }
            }
            EngineNotice::HistoryRecord { .. }
                if self.evidence.on_engine(notice, cx) == Loaded::Shown =>
            {
                self.mark_payload();
            }
            // SC2: a passive issue is another occurrence or a new row; the
            // sweep shows its progress and ends with a result toast.
            EngineNotice::PassiveIssue {
                target,
                issue,
                count,
                ..
            } => {
                self.apply_passive_issues(target.clone(), (**issue).clone(), *count);
            }
            EngineNotice::PassiveSweep { update, .. } => match update {
                crate::engine::PassiveSweepUpdate::Progress { check, done, total } => {
                    if !self.sweep_noted {
                        // §6: once, the first time a sweep reads traffic.
                        self.sweep_noted = true;
                        cx.toast(SWEEP_NOTICE, ToastLevel::Info);
                    }
                    self.apply_sweep_progress(check, *done, *total);
                }
                crate::engine::PassiveSweepUpdate::Done {
                    new,
                    known,
                    cancelled,
                } => {
                    if !*cancelled {
                        self.apply_sweep_done(*new, *known, cx);
                    } else if self.sweep.take().is_some() {
                        // Stopped elsewhere (a newer sweep, passive off).
                        cx.toast(
                            format!("Passive sweep stopped · {new} new kept"),
                            ToastLevel::Info,
                        );
                    }
                }
            },
            EngineNotice::ScopeChanged => self.refresh_scope(cx),
            _ => {}
        }
        // The Jobs view lists the scans too.
        self.feed_notice(notice, cx);
    }

    fn receive(&mut self, request: &AppRequest, cx: &mut ToolCx) -> bool {
        match request {
            AppRequest::ScanTask { number, cmd } => {
                self.on_task(*number, *cmd, cx);
                true
            }
            _ => false,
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
                let mut menu = Menu::new(entries);
                // UX-02-07: titled by the task it acts on (`#3 · <check>`),
                // never by its request.
                menu.title = task.map(|t| {
                    let name = crate::tools::proxy::columns::clean(&t.name);
                    match t.number() {
                        Some(n) => format!("#{n} · {name}"),
                        None => name,
                    }
                });
                return Some(menu);
            }
            ISSUES if self.selected_issue().is_some() => {
                // §8: Open, Expand/Collapse, Open in Traffic, Rerun and
                // Rerun with changes… (disabled on passive), Create finding,
                // Send to Recast / Ritual, then Scry's rows.
                let passive = self.passive_selected();
                let expanded = self
                    .selected_line()
                    .is_some_and(|(row, ..)| self.is_expanded(&row.key));
                let item = |cmd: ScannerCmd| Item::new(Action::Scanner(cmd));
                let rerun_why = if passive {
                    Some(PASSIVE_NOT_SENT)
                } else {
                    self.issue_rerun_blocker()
                };
                let mut entries = vec![
                    Entry::Item(item(ScannerCmd::Open)),
                    Entry::Item(item(if expanded {
                        ScannerCmd::IssueCollapse
                    } else {
                        ScannerCmd::IssueExpand
                    })),
                    Entry::Item(item(ScannerCmd::OpenTraffic)),
                    Entry::Item(
                        item(ScannerCmd::Rerun)
                            .enabled_if(rerun_why.is_none(), rerun_why.unwrap_or_default()),
                    ),
                    Entry::Item(
                        item(ScannerCmd::RerunEdit)
                            .enabled_if(rerun_why.is_none(), rerun_why.unwrap_or_default()),
                    ),
                    Entry::Item(Item::new(Action::Findings(FindingsCmd::CreateFrom))),
                    Entry::Item(Item::new(Action::SendToRecast)),
                    Entry::Item(Item::new(Action::SendToRitual)),
                ];
                // OPENAPI: the finding's natural next step.
                if self
                    .selected_issue()
                    .is_some_and(|r| r.view.check_id == "api-description-exposed")
                {
                    entries.push(Entry::Item(
                        Item::new(Action::Target(crate::action::TargetCmd::ImportApiResponse))
                            .label("Import API description…"),
                    ));
                }
                // SC3 §8: an issue with an Oracle interaction opens it there.
                if self
                    .selected_issue()
                    .is_some_and(|r| self.oast.contains_key(&r.id))
                {
                    entries.push(Entry::Item(item(ScannerCmd::OpenOracle)));
                }
                if passive {
                    entries.push(Entry::Item(item(ScannerCmd::ClearPassive)));
                }
                if let Some(key) = self.selected_issue().map(|r| MarkKey::Issue(r.id)) {
                    entries.extend(self.scry_rows(key));
                }
                return Some(self.refuse_third_party_sends(Menu::new(entries)));
            }
            DETAIL
                if self.selected_issue().is_some()
                    && self.evidence.record().is_some()
                    && !self.strip().is_some_and(|s| s.diff.is_some()) =>
            {
                // The exchange viewer: its side switch and the issue's own
                // rows, then the message role's (send, copy, the view).
                let mut own: Vec<Entry> = vec![
                    Item::new(Action::Scanner(ScannerCmd::ViewPrev)).into(),
                    Item::new(Action::Scanner(ScannerCmd::ViewNext)).into(),
                    Item::new(Action::Scanner(ScannerCmd::OpenTraffic)).into(),
                    Item::new(Action::Findings(FindingsCmd::CreateFrom)).into(),
                ];
                if let Some(r) = self.selected_issue() {
                    if self.oast.contains_key(&r.id) {
                        own.push(Item::new(Action::Scanner(ScannerCmd::OpenOracle)).into());
                    }
                    own.extend(self.scry_rows(MarkKey::Issue(r.id)));
                }
                let menu = crate::ui::roles::message::menu(
                    self.evidence.pane(),
                    &self.evidence.exchange(),
                    own,
                );
                return Some(self.refuse_third_party_sends(menu));
            }
            DETAIL if self.selected_issue().is_some() => {
                actions.push(Action::Scanner(ScannerCmd::ViewPrev));
                actions.push(Action::Scanner(ScannerCmd::ViewNext));
                actions.push(Action::SendToRecast);
                actions.push(Action::SendToRitual);
                actions.push(Action::Scanner(ScannerCmd::OpenTraffic));
                actions.push(Action::Findings(FindingsCmd::CreateFrom));
                if self
                    .selected_issue()
                    .is_some_and(|r| self.oast.contains_key(&r.id))
                {
                    actions.push(Action::Scanner(ScannerCmd::OpenOracle));
                }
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
        Some(self.refuse_third_party_sends(Menu::new(entries)))
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        self.settle_selection();
        // The rerun form is modal: it takes every action but Go to Scanner
        // (clicks outside it land on the backdrop and do nothing).
        if self.form.is_some() && !matches!(action, Action::Scanner(ScannerCmd::Show)) {
            self.form_action(action, cx);
            return Handled::Yes;
        }
        // SC5 §4: Esc leaves the diff and returns to the response.
        if matches!(action, Action::Cancel) && self.panes.focus() == DETAIL {
            if let Some(s) = self.strip.as_mut().filter(|s| s.diff.is_some()) {
                s.diff = None;
                return Handled::Yes;
            }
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
            // The message role's view switch (its items, any focus).
            // A view switch item of the evidence viewer; with no record
            // loaded there is no viewer to take it.
            Action::MessageView { .. } | Action::PaneFind { .. } => {
                if self.evidence.record().is_none() {
                    return Handled::No;
                }
                // A press on the viewer's bottom bar: the keys go there.
                if matches!(action, Action::PaneFind { .. }) {
                    self.panes.set_focus(DETAIL);
                }
                self.evidence.handle(action, cx);
                return Handled::Yes;
            }
            // Its one id for "this exchange in Traffic": the shown probe.
            Action::ShowInTraffic if matches!(self.panes.focus(), ISSUES | DETAIL) => {
                self.sync_detail(cx);
                if !self.evidence.exchange().run(action, cx) {
                    cx.toast("That probe is no longer in history", ToastLevel::Info);
                }
                return Handled::Yes;
            }
            a if self.panes.focus() == DETAIL
                && !matches!(
                    a,
                    Action::Scanner(_)
                        | Action::Findings(_)
                        | Action::SendToRecast
                        | Action::SendToRitual
                )
                && self.evidence.handle(a, cx) =>
            {
                return Handled::Yes;
            }
            Action::ScrollUp
            | Action::ScrollDown
            | Action::PageUp
            | Action::PageDown
            | Action::ScrollTop
            | Action::ScrollBottom => {
                // Home/End/page through the shared list navigation
                // (roles-tables §2.2): Home/End worked nowhere here before
                // (R2.3) — the old arms only moved by rows and pages.
                return super::list_nav::handle_list_nav(self, action, super::PAGE_LINES, cx);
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
    fn save_source(&self) -> Option<crate::app::save_file::SaveSource> {
        // The shown exchange's messages as stored (the message role).
        self.evidence.exchange().save_source()
    }

    /// The selected issue as a finding's source (Q7: the tutorial writes
    /// its third lead down): its primary evidence row, pinned by id.
    fn finding_source(&self) -> Result<super::findings::source::FindingSource, &'static str> {
        use super::findings::source::{FindingSource, SourceExchange};
        use hexe_core::findings::OriginKind;
        let row = self.selected_issue().ok_or("no issue selected")?;
        let txn = row
            .view
            .primary
            .as_ref()
            .map(|p| p.txn)
            .or_else(|| row.view.txns.first().copied())
            .ok_or("the issue has no evidence")?;
        // §4: a passive issue's finding is a scan issue too, its row the
        // one it was seen in.
        let (request, target) = if rows::is_passive(&row.view) {
            let target = self
                .passive_target(row.id)
                .cloned()
                .ok_or("where it was seen is not known")?;
            (Vec::new(), target)
        } else {
            let task = self
                .task_of(row)
                .and_then(|t| t.record.clone())
                .ok_or("the scan's request is not kept")?;
            let request = task
                .spec
                .base
                .as_ref()
                .map(|m| m.as_bytes().to_vec())
                .unwrap_or_default();
            (request, task.spec.target.clone())
        };
        // SR8.a: a third party's exchange is named, not copied: the draft
        // already says what leaked, from where and to whom.
        let third_party = row.view.third_party();
        let exchange = if third_party {
            SourceExchange::Paired {
                row: None,
                extra: vec![hexe_core::findings::NewEvidence::note(format!(
                    "Seen in Traffic #{txn}, a request to a host out of scope. Its bytes are not copied here."
                ))],
            }
        } else {
            SourceExchange::History(HistoryId(txn))
        };
        let mut src = FindingSource::new(
            exchange,
            &request,
            target,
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
        if let Some(loc) = row
            .view
            .primary
            .as_ref()
            .filter(|l| l.txn == txn && !third_party)
        {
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
    fn pair_issue_on_screen(&self) -> bool {
        self.strip().is_some_and(strip::Strip::is_pair)
    }

    fn oob_task_on_screen(&self) -> bool {
        let now = crate::tools::wall_now();
        self.tasks
            .iter()
            .any(|t| render::task_oob_state(t, now).is_some())
    }

    fn tutorial_running(&mut self, on: bool) {
        self.settle_selection();
        let anchor = self.anchor();
        self.tutorial_quiet = on;
        self.restore_anchor(anchor);
    }

    fn tutorial_facts(&self) -> crate::tutorial::check::ToolFacts {
        let task_state = self.tasks.last().map(|t| {
            match t.state {
                TaskState::Running | TaskState::Paused(_) => "running",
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
        // SC2: the selected issue (its source and check), for the practice
        // check `issue source is passive`.
        let selection = self
            .selected_issue()
            .filter(|_| matches!(self.panes.focus(), ISSUES | DETAIL))
            .map(|r| crate::tutorial::check::Selected {
                id: evidence_txn(&r.view).and_then(|t| u64::try_from(t).ok()),
                label: format!(
                    "{} issue {}",
                    if rows::is_passive(&r.view) {
                        "passive"
                    } else {
                        "active"
                    },
                    r.view.check_id
                ),
            });
        crate::tutorial::check::ToolFacts {
            // The Jobs lens's `scans` view (`view is jobs › scans`).
            view: "scans".to_owned(),
            selection,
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
        if self.scope_ask.as_ref().is_some_and(|a| a.dialog == id) {
            self.scope_answer(confirmed, false, cx);
            return;
        }
        self.on_answer(id, confirmed, cx);
    }

    fn on_dialog_extra(&mut self, id: DialogId, n: u8, cx: &mut ToolCx) {
        if self.scope_ask.as_ref().is_some_and(|a| a.dialog == id) {
            let off = n == crate::scope_gate::TURN_OFF_BUTTON;
            self.scope_answer(off, off, cx);
            return;
        }
        self.on_dialog(id, false, cx);
    }
}

impl crate::tools::LensData for Scanner {
    fn menu_count(&self) -> Option<u64> {
        u64::try_from(self.all_rows().len()).ok()
    }

    fn context_line<'a>(&'a self, cx: &RenderCx) -> crate::shell::context_line::ContextLine<'a> {
        use crate::shell::context_line::{ContextLine, Count, Crumb};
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
        // SC2 §3: the source filter is a chip (a click cycles it),
        // once there is an issue to filter.
        if !self.issues.is_empty() {
            line.chips
                .push(crate::shell::context_line::QuickChip::filter(
                    format!("source: {}", self.source.word()),
                    self.source != rows::SourceFilter::All,
                    Action::Scanner(ScannerCmd::SourceNext),
                ));
        }
        // §6: the sweep's status-line chip (the left segment reads the
        // position).
        if let Some(sw) = &self.sweep {
            line.position = Some(format!(
                "passive sweep {}/{}",
                render::thousands(sw.done),
                render::thousands(sw.total)
            ));
        }
        // §9: from 150 cells the passive and active row counts.
        if cx.level == crate::shell::levels::Level::Three {
            let (passive, active) = self.source_counts();
            if passive + active > 0 {
                line.badges.push(crate::shell::context_line::Badge {
                    text: format!("passive {passive} · active {active}"),
                    kind: crate::shell::context_line::BadgeKind::Quiet,
                    action: Some(Action::Scanner(ScannerCmd::SourceNext)),
                });
            }
        }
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
    // The Bench row counts the scan tasks (the tool lists them itself).
    fn bench_count(&self) -> usize {
        self.tasks.len()
    }

    // Passive issues (and the sweep that finds them) show with no task:
    // the tool is empty only with none of the three.
    fn bench_has_content(&self) -> bool {
        !self.tasks.is_empty() || !self.issues.is_empty() || self.sweep.is_some()
    }
}

/// `text` with `{`/`}` shown as `(`/`)`, so data put in a keyed toast
/// ([`ToolCx::toast_keys`]) can never name a placeholder (there is no
/// escape syntax for a literal brace).
pub(super) fn no_placeholders(text: &str) -> String {
    text.replace('{', "(").replace('}', ")")
}

/// `4 min 12 s`, `30 s`, `2 h 5 min`: how late a hit came (SC3).
pub(super) fn late_words(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 if s.is_multiple_of(60) => format!("{} min", s / 60),
        60..=3599 => format!("{} min {} s", s / 60, s % 60),
        _ => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
}

/// `+4m12s`, `+30s`, `+2h5m`: the compact form for rows (SC3).
pub(super) fn late_short(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..=59 => format!("+{s}s"),
        60..=3599 if s.is_multiple_of(60) => format!("+{}m", s / 60),
        60..=3599 => format!("+{}m{}s", s / 60, s % 60),
        _ => format!("+{}h{}m", s / 3600, (s % 3600) / 60),
    }
}
