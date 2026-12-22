//! The Tools tab: the Jobs panel (S4, subsumes G4-UI). Spec:
//! `docs/ux/jobs.md`.
//!
//! # Model
//!
//! The engine's [`JobManager`](hexe_core::jobs::JobManager) runs every
//! external tool as a job and stores it in the project. This tab mirrors
//! it: the **jobs table** (status, action, target, started, duration,
//! exit) lists the stored jobs plus live ones, kept current by
//! [`EngineNotice::JobChanged`]; the **lower pane** shows the selected
//! job's **output** (the live scrollback, then the stored transcript) or
//! its parsed **results**. Output is the tool's, so it is untrusted and
//! drawn through the escape model (`\xNN`, `\u{…}`): nothing it prints
//! reaches the terminal raw.
//!
//! # Running a tool
//!
//! Until the action registry (S3) and service actions (S5) land, *Run a
//! tool…* opens a form: nmap, ffuf, subfinder or sslscan on a typed target. The
//! adapter builds the command and the scope guard checks every host
//! ([`ToolRunner::prepare`](hexe_core::tools::ToolRunner::prepare)):
//! excluded targets never run; anything else shows the **exact command**
//! in a confirmation first, and an out-of-scope target needs an explicit
//! override (Cancel is the default) that is stored with the job. Re-run
//! checks scope again and shows the command again.
//!
//! # Engine
//!
//! Requests go through [`JobsPort`] (the [`EngineHandle`] in the app, a
//! fake in tests); answers come back as [`EngineNotice::Jobs`] tagged with
//! their request id.

pub mod actions;
pub mod browser;
mod edit;
mod find;
pub mod form;
pub mod notify;
pub(crate) mod render;
#[cfg(test)]
mod tests;
mod text;
pub(crate) mod tree;

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use hexe_core::jobs::{
    JobId, JobLive, JobRecord, JobRequest, JobScope, JobState, JobSummary, OutputLine,
    ScopeOverride, OUTPUT_FILE,
};
use hexe_core::tools::{CidrBlock, Decision, TargetPolicy, ToolOptions, ToolRegistry, ToolTarget};
use hexe_core::tree::SortDir;
use ratatui::layout::Rect;

use self::actions::{JobColumn, JobsCmd};
use self::form::{FormOutcome, FormTool, RunForm};
use super::{
    handle_pane_navigation, AppRequest, Handled, Hint, PaneSet, PaneSpec, RenderCx, Split, ToolCx,
    ToolId, ToolView,
};
use crate::action::{Action, MouseAt};
use crate::dialog::{Button, Dialog, DialogId, Questions};
use crate::engine::jobs::JobsReply;
use crate::engine::{EngineHandle, EngineNotice, RequestId};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::{Context, Mods};
use crate::menu::{Entry, Item as MenuItem, Menu, MenuTarget};
use crate::toast::ToastLevel;
use crate::tools::proxy::columns;
use crate::tools::tab::TabId;
use crate::ui::escape::escaped_text;
use crate::ui::roles::table::SortState;

/// Pane index of the jobs table.
pub const TABLE: usize = 0;
/// Pane index of the output / results pane.
pub const OUTPUT: usize = 1;
/// Layout-note slot of the table's row area.
const SLOT_ROWS: usize = 0;
/// Layout-note slot of the output's text area.
const SLOT_TEXT: usize = 1;
/// Layout-note slot of the Results rows (below their head lines).
const SLOT_BODY: usize = 2;
/// `Edit command…` beside `Add to scope` (PT-G2.3: four buttons fit).
const EDIT_SHORT: &str = "Edit…";
/// Layout-note slot of the typed Edit command's fields (PT-G2.3).
pub(crate) const SLOT_EDIT_FIELDS: usize = 3;

/// Output lines the pane keeps for the shown job (the engine keeps
/// `[jobs] scrollback_lines`; this only bounds the UI's copy).
pub const UI_SCROLLBACK: usize = 5000;

const PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Jobs",
        context: Context::List,
        empty: &[
            "No jobs yet",
            "{jobs.new} runs nmap, ffuf, subfinder or sslscan on a target",
            "You see the exact command before it runs",
            "Out-of-scope targets ask first · excluded never run",
        ],
        hints: &[],
    },
    PaneSpec {
        title: "Output",
        context: Context::Jobs,
        empty: &[
            "No job selected",
            "A job's live output and results show here",
        ],
        hints: &[],
    },
];

const HINT_NEW: Hint = Hint::new(Action::Jobs(JobsCmd::New), "run");
const HINT_CANCEL: Hint = Hint::new(Action::Jobs(JobsCmd::Cancel), "cancel");
const HINT_RERUN: Hint = Hint::new(Action::Jobs(JobsCmd::Rerun), "again");
const HINT_RESULTS: Hint = Hint::with_key(Action::Confirm, "results", "enter");
/// Enter toggles: while Results show, it goes back to the output.
const HINT_OUTPUT: Hint = Hint::with_key(Action::Confirm, "output", "enter");
const HINT_FORM: &[Hint] = &[
    super::hint_field_enter("review"),
    Hint::new(Action::Cancel, "cancel"),
];
const NO_JOB_HINTS: &[Hint] = &[HINT_NEW];
const ACTIVE_HINTS: &[Hint] = &[HINT_CANCEL, HINT_NEW, HINT_RESULTS];
const DONE_HINTS: &[Hint] = &[HINT_RERUN, HINT_RESULTS, HINT_NEW];
const ACTIVE_HINTS_RESULTS: &[Hint] = &[HINT_CANCEL, HINT_NEW, HINT_OUTPUT];
const DONE_HINTS_RESULTS: &[Hint] = &[HINT_RERUN, HINT_OUTPUT, HINT_NEW];
/// L1: a job whose output went into Target › Services.
const HINT_SERVICES: Hint = Hint::new(Action::Jobs(JobsCmd::ShowInServices), "Map");
const IMPORTED_HINTS: &[Hint] = &[HINT_SERVICES, HINT_RERUN, HINT_RESULTS, HINT_NEW];
const IMPORTED_HINTS_RESULTS: &[Hint] = &[HINT_SERVICES, HINT_RERUN, HINT_OUTPUT, HINT_NEW];
/// F1: the Results cursor is on a row that names a URL.
const URL_ROW_HINTS: &[Hint] = &[
    Hint::new(Action::SendToRecast, "recast"),
    Hint::new(Action::SendToRitual, "ritual"),
    Hint::new(Action::Copy, "copy row"),
    HINT_RERUN,
];

/// The Jobs table's empty state in the example project (QA-2326): the
/// truth up front, instead of `{jobs.new} runs nmap…` and a refusal toast.
pub const EXAMPLE_EMPTY: &[&str] = &[
    "No jobs in the example project",
    "External tools (nmap, ffuf, subfinder) are unavailable here: nothing leaves this machine",
    "In your own project {jobs.new} runs one; you see the exact command first",
];

/// The Jobs table's empty state while none of the form's tools is
/// installed (CQ-6): it does not advertise a run that can only fail.
pub const NONE_INSTALLED_EMPTY: &[&str] = &[
    "No jobs yet",
    "No tool is installed yet (nmap, ffuf, subfinder, sslscan)",
    "{jobs.new} shows how to install each one",
    "Once one is installed, {jobs.new} runs it on a target",
];

/// An install hint's first way (`sudo apt install nmap`), without the
/// alternatives in brackets after it: one-line places (the form's help
/// line, a toast) cut the full hint at 80 columns (QA-CQ1-T4).
pub(crate) fn short_hint(hint: &str) -> &str {
    hint.split("  (").next().unwrap_or(hint).trim_end()
}

/// How often, and how many times, the tools' presence is read again after
/// a probe was asked for (CQ-6): the probe runs off the UI thread and has
/// no notice of its own.
const PRESENCE_EVERY: Duration = Duration::from_millis(250);
const PRESENCE_TRIES: u8 = 20;

/// `nmap`, `nmap or ffuf`, `nmap, ffuf or curlhead`.
fn or_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [head @ .., last] => format!("{} or {last}", head.join(", ")),
    }
}

/// Reason on menu rows that need a job.
const NO_JOB: &str = "no job selected";

/// What the Jobs panel needs from the engine, as a trait so tests can
/// answer with a fake ([`EngineHandle`] is the real one).
pub trait JobsPort {
    /// Queues a vetted request; answered by [`EngineNotice::Jobs`].
    fn submit(&self, request: JobRequest) -> RequestId;
    /// Cancels a job now; false if it had already finished.
    fn cancel(&self, id: JobId) -> Result<bool, String>;
    /// Lists the jobs.
    fn list(&self) -> RequestId;
    /// Reads a job's output tail.
    fn output(&self, id: JobId) -> RequestId;
    /// Reads a job with its results.
    fn record(&self, id: JobId) -> RequestId;
    /// Builds the request to run a job again.
    fn rerun_request(&self, id: JobId) -> RequestId;
    /// The scope guard for tool targets.
    fn policy(&self) -> Arc<dyn TargetPolicy>;
    /// Which tools the startup probe found (cached; nothing is probed
    /// here, QA-2357). Empty when unknown.
    fn presence(&self) -> std::collections::BTreeMap<String, hexe_core::actions::Availability> {
        std::collections::BTreeMap::new()
    }
    /// Asks for the tools `ids` to be looked for, off the UI thread
    /// (CQ-6); [`Self::presence`] has the answer once it is done.
    fn probe(&self, _ids: Vec<String>) {}
    /// Asks for the completion of the typed path `typed`, off the UI
    /// thread (the wordlist field's Tab, rule 12); answered by
    /// [`EngineNotice::Assets`]. `None`: nothing can complete it.
    fn complete_path(&self, _typed: String) -> Option<RequestId> {
        None
    }
}

impl JobsPort for EngineHandle {
    fn submit(&self, request: JobRequest) -> RequestId {
        self.jobs().submit(request)
    }

    fn cancel(&self, id: JobId) -> Result<bool, String> {
        self.jobs().cancel(id)
    }

    fn list(&self) -> RequestId {
        self.jobs().list()
    }

    fn output(&self, id: JobId) -> RequestId {
        self.jobs().output(id)
    }

    fn record(&self, id: JobId) -> RequestId {
        self.jobs().record(id)
    }

    fn rerun_request(&self, id: JobId) -> RequestId {
        self.jobs().rerun_request(id)
    }

    fn presence(&self) -> std::collections::BTreeMap<String, hexe_core::actions::Availability> {
        self.actions().cached_presence()
    }

    fn probe(&self, ids: Vec<String>) {
        self.actions().warm(ids);
    }

    fn complete_path(&self, typed: String) -> Option<RequestId> {
        Some(self.assets().complete(typed))
    }

    fn policy(&self) -> Arc<dyn TargetPolicy> {
        Arc::new(self.scope().clone())
    }
}

/// What the lower pane shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lower {
    /// The output lines.
    Output,
    /// The parsed results.
    Results,
}

/// The shown job's output, as far as the UI holds it.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    /// The job.
    pub job: Option<JobId>,
    /// Kept lines, oldest first (seq ascending, at most [`UI_SCROLLBACK`]).
    pub lines: VecDeque<OutputLine>,
    /// Lines the job has produced (the next seq).
    pub total: u64,
    /// Whether the engine's tail has arrived (live lines are buffered
    /// until then, then merged).
    pub loaded: bool,
    /// The pane follows new lines (scrolled to the end).
    pub follow: bool,
    /// First shown line (index into `lines`) while not following.
    pub top: usize,
    /// With wrapping: the first shown row within line `top`.
    pub top_row: usize,
}

/// Where the last `rows` wrapped rows of `lines` start at `cols`: the line
/// and the row within it (`(0, 0)` when everything fits).
pub fn wrapped_tail(lines: &VecDeque<OutputLine>, cols: u16, rows: usize) -> (usize, usize) {
    let mut acc = 0usize;
    for (i, l) in lines.iter().enumerate().rev() {
        let r = crate::ui::escape::wrapped_rows(&l.text, cols);
        if acc + r >= rows {
            return (i, acc + r - rows);
        }
        acc += r;
    }
    (0, 0)
}

impl Shown {
    fn reset(&mut self, job: Option<JobId>) {
        *self = Self {
            job,
            follow: true,
            ..Self::default()
        };
    }

    /// Appends lines it does not have yet (by seq); returns how many of
    /// the oldest kept lines were dropped to stay in the scrollback.
    fn append(&mut self, lines: &[OutputLine]) -> usize {
        let mut dropped = 0;
        for l in lines {
            let have = self.lines.back().map_or(0, |b| b.seq + 1);
            if !self.lines.is_empty() && l.seq < have {
                continue;
            }
            self.lines.push_back(l.clone());
            self.total = self.total.max(l.seq + 1);
        }
        while self.lines.len() > UI_SCROLLBACK {
            self.lines.pop_front();
            dropped += 1;
            if self.top == 0 {
                self.top_row = 0;
            }
            self.top = self.top.saturating_sub(1);
        }
        dropped
    }
}

/// What a confirmation dialog is about.
#[derive(Debug, Clone)]
enum Pending {
    /// Run this vetted request.
    Run(Box<JobRequest>),
    /// Run this vetted request from the form; its command can be edited
    /// (PT-G2.3).
    RunForm(Box<edit::FormAsk>),
    /// Cancel this running job.
    Cancel(JobId),
    /// Launch HEXE's browser with this plan (Q10).
    BrowserLaunch(u64),
    /// Delete HEXE's browser profile (Q10).
    BrowserReset,
    /// The project's browser extensions wait for consent before this
    /// launch plan (BX-E): Allow plans again with them, Not now goes on
    /// to the plan without them.
    BrowserExtAsk(Box<crate::engine::browser::BrowserPlanView>),
}

/// Requests in flight, by purpose.
#[derive(Debug, Clone, Default)]
struct Waits {
    list: Option<RequestId>,
    output: Option<(RequestId, JobId)>,
    record: Option<(RequestId, JobId)>,
    /// The submit and the request it sent: a refusal re-asks with it.
    submit: Option<(RequestId, Box<JobRequest>)>,
    /// The re-run asked for, and the job it is for.
    rerun: Option<(RequestId, JobId)>,
}

/// The Tools tool.
#[derive(Debug)]
pub struct Jobs {
    panes: PaneSet,
    /// Jobs, newest first.
    pub rows: Vec<JobSummary>,
    /// The table's sort (roles-tables): `#` descending, the order the
    /// table has always opened in.
    pub sort: SortState<JobColumn>,
    /// The selected job.
    pub selected: Option<JobId>,
    /// First visible table row.
    top: usize,
    /// Table rows that fit (from the last layout).
    table_rows: u16,
    /// Output text rows that fit (from the last layout).
    text_rows: u16,
    /// Output text columns (from the last layout; wrapping width).
    text_cols: u16,
    /// The lower pane's text area (from the last layout).
    text_area: Rect,
    /// The Results rows' area, below their head lines (from the last
    /// layout).
    body_area: Rect,
    /// The lower pane's text selection (playtest A5): the Render view's
    /// model over this pane's lines.
    pub sel: crate::render_view::select::TextSelection,
    /// The find field of the lower pane, while open (playtest F2).
    find: Option<find::Find>,
    /// The result under the cursor in Results (playtest F1).
    pub result_cursor: usize,
    /// The first result drawn in Results.
    result_top: usize,
    /// Long output lines wrap (default) instead of being cut.
    pub wrap: bool,
    /// Where the table rows were drawn (menu anchor).
    rows_area: Option<Rect>,
    /// The shown job's output.
    pub shown: Shown,
    /// Output or results.
    pub lower: Lower,
    /// The shown job's record (results), once loaded.
    pub record: Option<Box<JobRecord>>,
    waits: Waits,
    /// The Run a tool form, while open.
    pub form: Option<RunForm>,
    /// The typed Edit command of a form run's confirm, while open
    /// (PT-G2.3).
    pub editing: Option<edit::Editing>,
    questions: Questions<Pending>,
    /// "Now" for durations of running jobs (refreshed every second).
    pub clock: SystemTime,
    next_tick: Option<Instant>,
    /// This session is the example project (Q7): external tools never run
    /// here, and the empty state says so up front (QA-2326).
    pub example: bool,
    /// The first list has arrived.
    loaded: bool,
    /// Recent job ends, so a burst shares one toast (L2).
    ended: notify::Ended,
    /// Batches whose job ends their own summary tells (L10).
    quiet: notify::Quiet,
    /// The job the last end or queued toast named: `jobs.show` goes to
    /// it (L2 UX 1).
    pub told: Option<JobId>,
    /// A job asked for by a Map card's job row (playtest F4) before the
    /// list held it: selected when the list arrives.
    want: Option<JobId>,
    /// Running jobs' lines in progress and progress (L2), by job.
    pub live: HashMap<JobId, JobLive>,
    /// The adapters the form offers: the built-ins and every valid
    /// `[tools.<id>]` of the config in effect (QA-2357).
    registry: ToolRegistry,
    /// The form's tool list, in the registry's order (built-ins first).
    form_tools: Vec<FormTool>,
    /// Every tool of the form is known to be missing (CQ-6): the empty
    /// state says so instead of advertising a run.
    pub none_installed: bool,
    /// The form's tools known to be missing, in form order (QA-CQ1-T4:
    /// with some installed, the empty state names only those).
    pub missing_tools: Vec<String>,
    /// When to read the tools' presence again, and how many more times.
    presence_due: Option<(Instant, u8)>,
    /// Last values typed, for the next form.
    last_target: String,
    last_wordlist: String,
    /// HEXE's managed browser (Q10): its strip and dialogs.
    pub browser: browser::BrowserPanel,
}

/// The table's row order for `sort`: the column's value, reversed when the
/// direction is descending. `clock` is the time a running job's duration is
/// measured against (the Duration cell shows the same value).
fn cmp_rows(
    sort: SortState<JobColumn>,
    clock: SystemTime,
    a: &JobSummary,
    b: &JobSummary,
) -> std::cmp::Ordering {
    let ord = match sort.column {
        JobColumn::Status => {
            // JobState::ALL lists every state, so the rank always exists.
            let rank = |s: JobState| {
                JobState::ALL
                    .iter()
                    .position(|x| *x == s)
                    .unwrap_or(usize::MAX)
            };
            rank(a.state).cmp(&rank(b.state))
        }
        JobColumn::Id => a.id.cmp(&b.id),
        JobColumn::Action => a.label.cmp(&b.label),
        JobColumn::Target => a.target.cmp(&b.target),
        JobColumn::Started => a.started.cmp(&b.started),
        JobColumn::Duration => a.duration(clock).cmp(&b.duration(clock)),
        JobColumn::Exit => a.exit_code.cmp(&b.exit_code),
    };
    match sort.dir {
        SortDir::Asc => ord,
        SortDir::Desc => ord.reverse(),
    }
}

impl Default for Jobs {
    fn default() -> Self {
        Self {
            panes: PaneSet::new(PANES, Split::Rows(&[45, 55])),
            rows: Vec::new(),
            sort: SortState {
                column: JobColumn::Id,
                dir: SortDir::Desc,
            },
            selected: None,
            top: 0,
            table_rows: 0,
            text_rows: 0,
            text_cols: 0,
            text_area: Rect::default(),
            body_area: Rect::default(),
            sel: crate::render_view::select::TextSelection::default(),
            find: None,
            result_cursor: 0,
            result_top: 0,
            wrap: true,
            rows_area: None,
            shown: Shown {
                follow: true,
                ..Shown::default()
            },
            lower: Lower::Output,
            record: None,
            waits: Waits::default(),
            form: None,
            editing: None,
            questions: Questions::default(),
            clock: SystemTime::now(),
            next_tick: None,
            example: false,
            loaded: false,
            ended: notify::Ended::default(),
            quiet: notify::Quiet::default(),
            told: None,
            want: None,
            live: HashMap::new(),
            registry: ToolRegistry::builtin(),
            form_tools: FormTool::builtins(),
            none_installed: false,
            missing_tools: Vec::new(),
            presence_due: None,
            last_target: String::new(),
            last_wordlist: String::new(),
            browser: browser::BrowserPanel::default(),
        }
    }
}

/// The engine as a [`JobsPort`].
fn port_of(cx: &ToolCx) -> Option<EngineHandle> {
    cx.engine().cloned()
}

/// Where `[ Show in Map ]` goes (L1, playtest F4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapTarget {
    /// The hosts of an nmap job's import.
    Import(i64),
    /// The host or service a job's results were filed under.
    Entry(hexe_core::jobs::MapEntry),
}

/// The toast for a job the list does not hold (playtest F4).
fn not_listed(id: JobId) -> String {
    format!("Job #{} is not in the Jobs list", id.0)
}

/// `n job(s)`.
fn jobs_word(n: usize) -> String {
    if n == 1 {
        "1 job".to_owned()
    } else {
        format!("{n} jobs")
    }
}

/// The word and class a row's status shows.
pub fn status_word(s: &JobSummary) -> &'static str {
    match s.state {
        JobState::Queued => "queued",
        JobState::Running => "running",
        JobState::Done => "done",
        JobState::Failed if s.timed_out => "timed out",
        JobState::Failed => "failed",
        JobState::Cancelled => "cancelled",
        JobState::Interrupted => "interrupted",
    }
}

/// The jobs table through the shared list navigation (roles-tables
/// §2.2). The port rides along because selecting a row loads it, and
/// tests hand the port in as a parameter, not through cx.
struct TableNav<'a> {
    jobs: &'a mut Jobs,
    port: Option<&'a dyn JobsPort>,
}

impl super::list_nav::ListNav for TableNav<'_> {
    fn nav_len(&self) -> usize {
        self.jobs.rows.len()
    }

    fn nav_selected(&self) -> Option<usize> {
        self.jobs.selected.and_then(|id| self.jobs.position(id))
    }

    fn nav_select(&mut self, i: usize, _cx: &mut ToolCx) {
        self.jobs.select_row(i, self.port);
    }
}

impl Jobs {
    /// The line the shown job is redrawing (ffuf's progress), whether or
    /// not Output follows.
    fn live_of_shown(&self) -> Option<&JobLive> {
        let id = self.shown.job?;
        let row = self.rows.iter().find(|r| r.id == id)?;
        if row.state != JobState::Running {
            return None;
        }
        self.live.get(&id).filter(|l| l.line.is_some())
    }

    /// The line Output shows as its last row: only while it follows
    /// (L2 UX 4); scrolled back, the kept lines have every row.
    pub fn live_line(&self) -> Option<&JobLive> {
        self.live_of_shown().filter(|_| self.shown.follow)
    }

    /// Output rows the kept lines get while following: one less when the
    /// live line takes the last (as render draws it).
    fn follow_rows(&self) -> usize {
        let rows = usize::from(self.text_rows.max(1));
        let live = self.lower == Lower::Output
            && rows >= 2
            && !self.shown.lines.is_empty()
            && self.live_of_shown().is_some();
        rows - usize::from(live)
    }

    /// The selected row.
    pub fn selected_row(&self) -> Option<&JobSummary> {
        let id = self.selected?;
        self.rows.iter().find(|r| r.id == id)
    }

    fn position(&self, id: JobId) -> Option<usize> {
        self.rows.iter().position(|r| r.id == id)
    }

    /// Jobs queued or running.
    pub fn active(&self) -> usize {
        self.rows.iter().filter(|r| !r.state.is_finished()).count()
    }

    // ---- selection -----------------------------------------------------------

    /// Selects row `i` (clamped) and loads what the lower pane needs.
    fn select_row(&mut self, i: usize, port: Option<&dyn JobsPort>) {
        let Some(id) = self
            .rows
            .get(i.min(self.rows.len().saturating_sub(1)))
            .map(|r| r.id)
        else {
            return;
        };
        self.select(id, port);
    }

    fn select(&mut self, id: JobId, port: Option<&dyn JobsPort>) {
        if self.selected != Some(id) || self.shown.job != Some(id) {
            self.selected = Some(id);
            self.shown.reset(Some(id));
            self.reset_lower();
            self.record = None;
            self.load(port);
        }
        self.reveal();
    }

    /// Asks for the shown job's output (and results, when shown).
    fn load(&mut self, port: Option<&dyn JobsPort>) {
        let (Some(id), Some(port)) = (self.shown.job, port) else {
            return;
        };
        self.waits.output = Some((port.output(id), id));
        if self.lower == Lower::Results {
            self.waits.record = Some((port.record(id), id));
        }
    }

    fn move_selection(&mut self, delta: isize, port: Option<&dyn JobsPort>) {
        if self.rows.is_empty() {
            return;
        }
        let at = self
            .selected
            .and_then(|id| self.position(id))
            .map_or(0, |i| {
                i.saturating_add_signed(delta)
                    .min(self.rows.len().saturating_sub(1))
            });
        self.select_row(at, port);
    }

    /// Scrolls the table so the selection is visible.
    fn reveal(&mut self) {
        let rows = usize::from(self.table_rows);
        let Some(at) = self.selected.and_then(|id| self.position(id)) else {
            self.top = 0;
            return;
        };
        if rows == 0 {
            return;
        }
        if at < self.top {
            self.top = at;
        } else if at >= self.top + rows {
            self.top = at + 1 - rows;
        }
        self.top = self.top.min(self.rows.len().saturating_sub(rows));
    }

    /// First visible table row.
    pub fn top(&self) -> usize {
        self.top
    }

    // ---- engine answers ------------------------------------------------------

    /// Re-orders the rows by the current sort (stable; the selection is by
    /// id, so it survives the re-order).
    fn sort_rows(&mut self) {
        let (sort, clock) = (self.sort, self.clock);
        self.rows.sort_by(|a, b| cmp_rows(sort, clock, a, b));
    }

    /// Puts `s` into the table (newest first), replacing its old row.
    fn upsert(&mut self, s: &JobSummary) {
        match self.position(s.id) {
            Some(i) => {
                if let Some(r) = self.rows.get_mut(i) {
                    let lines = r.lines.max(s.lines);
                    *r = s.clone();
                    r.lines = lines;
                }
                // A changed state, exit or end can move the row under a
                // sort by that column (the selection is an id: it stays).
                self.sort_rows();
            }
            None => {
                // Insert at the sorted position (newest first while the
                // sort is the default `#` descending).
                let (sort, clock) = (self.sort, self.clock);
                let at = self
                    .rows
                    .iter()
                    .position(|r| cmp_rows(sort, clock, s, r) == std::cmp::Ordering::Less)
                    .unwrap_or(self.rows.len());
                self.rows.insert(at, s.clone());
                if at < self.top + usize::from(self.table_rows) && self.top > 0 {
                    self.top += 1;
                }
                // A new job above must not push the selection off screen
                // (seen at 60x16: the selected row was hidden).
                self.reveal();
            }
        }
    }

    fn on_reply(
        &mut self,
        request: RequestId,
        result: &Result<JobsReply, String>,
        port: Option<&dyn JobsPort>,
        cx: &mut ToolCx,
    ) {
        if self.waits.list == Some(request) {
            self.waits.list = None;
            match result {
                Ok(JobsReply::List(rows)) => {
                    self.loaded = true;
                    self.rows.clone_from(rows);
                    // The store answers newest first; re-apply the sort in
                    // case the user changed it since (a no-op while it is
                    // the default `#` descending).
                    self.sort_rows();
                    let running: Vec<JobId> = rows
                        .iter()
                        .filter(|r| !r.state.is_finished())
                        .map(|r| r.id)
                        .collect();
                    self.live.retain(|id, _| running.contains(id));
                    // Playtest F4: a job a Map card asked for comes first.
                    if let Some(want) = self.want.take() {
                        if self.position(want).is_some() {
                            self.selected = Some(want);
                            self.lower = Lower::Output;
                            self.panes.set_focus(TABLE);
                        } else {
                            cx.toast(not_listed(want), ToastLevel::Info);
                        }
                    }
                    let keep = self.selected.filter(|id| self.position(*id).is_some());
                    match keep {
                        Some(id) => {
                            // Re-read the output too: a resync may have
                            // lost lines.
                            self.shown.reset(Some(id));
                            self.sel.clear();
                            self.load(port);
                            self.reveal();
                        }
                        None if !self.rows.is_empty() => self.select_row(0, port),
                        None => {
                            self.selected = None;
                            self.shown.reset(None);
                            self.reset_lower();
                        }
                    }
                }
                Ok(_) => {}
                Err(e) => cx.toast(format!("Jobs not listed · {e}"), ToastLevel::Error),
            }
            return;
        }
        if let Some((r, id)) = self.waits.output {
            if r == request {
                self.waits.output = None;
                if let Ok(JobsReply::Output { id: of, page }) = result {
                    if *of != id || self.shown.job != Some(id) {
                        return;
                    }
                    // The tail, then any live lines that came meanwhile.
                    let live: Vec<OutputLine> = self.shown.lines.drain(..).collect();
                    self.shown.lines.clear();
                    self.shown.total = 0;
                    self.shown.append(&page.lines);
                    self.shown.total = self.shown.total.max(page.total);
                    self.shown.append(&live);
                    self.shown.loaded = true;
                }
                return;
            }
        }
        if let Some((r, id)) = self.waits.record {
            if r == request {
                self.waits.record = None;
                match result {
                    Ok(JobsReply::Record(rec)) if self.shown.job == Some(id) => {
                        self.record = Some(rec.clone());
                    }
                    Ok(_) => {}
                    Err(e) => cx.toast(format!("No results · {e}"), ToastLevel::Warn),
                }
                return;
            }
        }
        if let Some(sent) = self
            .waits
            .submit
            .take_if(|(r, _)| *r == request)
            .map(|(_, sent)| sent)
        {
            match result {
                Ok(JobsReply::Submitted(id)) => {
                    cx.toast(format!("Job {id} queued"), ToastLevel::Success);
                    if self.position(*id).is_some() {
                        self.select(*id, port);
                    } else {
                        // The row arrives with its JobChanged notice.
                        self.selected = Some(*id);
                        self.shown.reset(Some(*id));
                        self.reset_lower();
                        self.load(port);
                    }
                }
                Ok(_) => {}
                Err(e) => self.refused(*sent, e, port, cx),
            }
            return;
        }
        if let Some((_, job)) = self.waits.rerun.take_if(|(r, _)| *r == request) {
            match result {
                Ok(JobsReply::Rerun { from, request }) => {
                    let mut req = request.as_ref().clone();
                    if req.meta.parser.is_none() {
                        // Stored jobs keep the parser's tool id only.
                        let tool = self
                            .rows
                            .iter()
                            .find(|r| r.id == *from)
                            .map(|r| r.tool.clone())
                            .unwrap_or_else(|| req.meta.action_id.clone());
                        req.meta.parser = self.registry.get(&tool).cloned();
                    }
                    // CQ-6: a tool the probe did not find is said now, as
                    // in the form, not after the review and a failed job.
                    let tool = req.tool_id();
                    if let Some(hexe_core::actions::Availability::Missing { hint }) =
                        port.and_then(|p| p.presence().remove(&tool))
                    {
                        // Short enough for a toast at 80 columns.
                        cx.toast(
                            format!(
                                "{} is not installed · {}",
                                escaped_text(&tool),
                                escaped_text(short_hint(&hint))
                            ),
                            ToastLevel::Warn,
                        );
                        return;
                    }
                    self.vet_and_ask(req, port, true, cx);
                }
                Ok(_) => {}
                Err(e) => match self.rows.iter().find(|r| r.id == job) {
                    // QA-158: its command was not kept (it held a secret):
                    // offer to retype it instead of a dead end.
                    Some(row) if !row.rerunnable => {
                        let row = row.clone();
                        self.open_retype_form(&row);
                    }
                    _ => cx.toast(format!("Not run again · {e}"), ToastLevel::Warn),
                },
            }
        }
    }

    /// The Run a tool form for a job whose command was not kept: its tool
    /// (when the form has it) and target prefilled, and a note with the
    /// command as stored (secrets masked) to retype from.
    fn open_retype_form(&mut self, row: &JobSummary) {
        let tool = self.form_tools.iter().position(|t| t.id == row.tool);
        let mut form = RunForm::with_tools(
            self.form_tools.clone(),
            tool.unwrap_or(0),
            &row.target,
            &self.last_wordlist,
        );
        let tail = if tool.is_some() {
            "retype what it needs"
        } else {
            "run its action again from Map › surface"
        };
        form.note = Some(format!(
            "Job {} held a secret, so its command was not kept · {tail}. It ran as: {}",
            row.id, row.display_command
        ));
        self.form = Some(form);
    }

    fn on_changed(&mut self, s: &JobSummary, port: Option<&dyn JobsPort>, cx: &mut ToolCx) {
        let was = self.rows.iter().find(|r| r.id == s.id).map(|r| r.state);
        self.upsert(s);
        // A new job: Target's queued toast names it.
        if was.is_none() && !s.state.is_finished() {
            self.told = Some(s.id);
        }
        if self.selected.is_none() || self.selected == Some(s.id) && self.shown.job.is_none() {
            self.select(s.id, port);
        }
        if s.state.is_finished() && was.is_some_and(|w| !w.is_finished()) {
            if self.shown.job == Some(s.id) && self.lower == Lower::Results {
                if let Some(port) = port {
                    self.waits.record = Some((port.record(s.id), s.id));
                }
            }
            // L2 (QA-188): every job's end is told, whichever tab is
            // shown and whoever started it; bursts share one toast.
            self.live.remove(&s.id);
            // L10: a batch's jobs are told by its own summary.
            if self.quiet.claim(s) {
                self.arm_clock();
                return;
            }
            // L1: a job whose output went into Services says what it
            // added instead of the generic `done` (one toast, not two).
            let toast = self.ended.record(s, cx.now());
            self.told = self.ended.named();
            cx.request(toast);
        }
        self.arm_clock();
    }

    fn on_output(&mut self, id: JobId, lines: &[OutputLine]) {
        if let (Some(r), Some(last)) = (self.rows.iter_mut().find(|r| r.id == id), lines.last()) {
            r.lines = r.lines.max(last.seq + 1);
        }
        if self.shown.job == Some(id) {
            let dropped = self.shown.append(lines);
            // The selection keeps naming the same lines.
            if dropped > 0 && self.lower == Lower::Output {
                self.sel.shift_up(dropped);
            }
        }
    }

    // ---- commands ------------------------------------------------------------

    fn command(&mut self, cmd: JobsCmd, port: Option<&dyn JobsPort>, cx: &mut ToolCx) {
        match cmd {
            JobsCmd::New => self.open_form(port),
            // The app switches to this tool; the job the last toast named
            // is selected, its Output shown (L2 UX 1).
            JobsCmd::Show => {
                if let Some(id) = self.told.filter(|id| self.position(*id).is_some()) {
                    self.lower = Lower::Output;
                    self.select(id, port);
                    self.panes.set_focus(TABLE);
                }
            }
            JobsCmd::Cancel => self.cancel(port, cx),
            JobsCmd::Rerun => self.rerun(port, cx),
            JobsCmd::Results => {
                if self.lower != Lower::Results {
                    self.sel.clear();
                }
                self.lower = Lower::Results;
                if self.record.as_ref().map(|r| r.summary.id) != self.shown.job {
                    if let (Some(id), Some(port)) = (self.shown.job, port) {
                        self.waits.record = Some((port.record(id), id));
                    }
                }
            }
            JobsCmd::Output => {
                if self.lower != Lower::Output {
                    self.sel.clear();
                }
                self.lower = Lower::Output;
            }
            JobsCmd::ShowInServices => self.show_in_services(cx),
            JobsCmd::RunFromHere => match self.run_from_here_target() {
                Ok(edit::FromHere::Service(from)) => {
                    cx.request(AppRequest::RunFromHere(Box::new(from)));
                }
                // A Run a tool job: the form again, on the folder.
                Ok(edit::FromHere::Form(target)) => {
                    cx.request(AppRequest::RunToolForm {
                        tool: "ffuf",
                        target,
                    });
                }
                Err(why) => cx.toast(format!("Not here · {why}"), ToastLevel::Info),
            },
            JobsCmd::FindNext | JobsCmd::FindPrev | JobsCmd::FindClose => self.find_command(cmd),
            JobsCmd::ToggleWrap => {
                self.wrap = !self.wrap;
                self.shown.top_row = 0;
                cx.toast(
                    if self.wrap {
                        "Output wraps"
                    } else {
                        "Output lines are cut at the edge · alt+z wraps"
                    },
                    ToastLevel::Info,
                );
            }
            JobsCmd::CopyCommand => match self.selected_row() {
                Some(r) => cx.request(AppRequest::Copy {
                    text: r.display_command.clone(),
                    what: "command",
                }),
                None => cx.toast("No job selected", ToastLevel::Info),
            },
            JobsCmd::SortBy(col) => {
                self.sort.sort_by(col);
                self.sort_rows();
                // The selection is by id, so it survives the re-order;
                // keep it visible.
                self.reveal();
            }
            JobsCmd::FormField(n) => {
                if let Some(f) = self.form.as_mut() {
                    f.focus_field(n);
                }
            }
            JobsCmd::FormTool(n) => {
                if let Some(f) = self.form.as_mut() {
                    f.pick_tool(usize::from(n));
                    f.focus = form::FormFocus::Tool;
                }
            }
            JobsCmd::FormCheck => {
                if let Some(f) = self.form.as_mut().filter(|f| f.wants_all_sources()) {
                    f.focus = form::FormFocus::AllSources;
                    f.toggle_all_sources();
                }
            }
        }
    }

    /// Reads what the probe found (cached, nothing is looked up here):
    /// the open form's chips and the empty state follow it (CQ-6). True
    /// when every tool has an answer.
    fn sync_presence(&mut self, port: Option<&dyn JobsPort>) -> bool {
        let Some(port) = port else {
            return false;
        };
        use hexe_core::actions::Availability;
        let presence = port.presence();
        self.missing_tools = self
            .form_tools
            .iter()
            .filter(|t| matches!(presence.get(&t.id), Some(Availability::Missing { .. })))
            .map(|t| t.id.clone())
            .collect();
        self.none_installed =
            !self.form_tools.is_empty() && self.missing_tools.len() == self.form_tools.len();
        if let Some(form) = self.form.as_mut() {
            for t in &mut form.tools {
                // Only a definite answer changes a chip: a tool not
                // looked for yet keeps what the form last knew.
                match presence.get(&t.id) {
                    Some(Availability::Missing { hint }) => {
                        t.missing = Some(escaped_text(hint));
                    }
                    Some(Availability::Present { .. }) => t.missing = None,
                    _ => {}
                }
            }
        }
        // A tool the registry does not list (no config installed yet, or
        // an id it never recorded) gets no answer: it is not waited for.
        self.form_tools
            .iter()
            .all(|t| !matches!(presence.get(&t.id), Some(Availability::Unknown)))
    }

    /// Asks for the tools to be looked for (off the UI thread) and reads
    /// the answer now and, until every tool has one, a few more times.
    fn probe_presence(&mut self, port: Option<&dyn JobsPort>) {
        let Some(port) = port else {
            return;
        };
        port.probe(self.form_tools.iter().map(|t| t.id.clone()).collect());
        self.presence_due = if self.sync_presence(Some(port)) {
            None
        } else {
            Some((Instant::now() + PRESENCE_EVERY, PRESENCE_TRIES))
        };
    }

    /// The table's empty state while some of the form's tools are missing
    /// (QA-CQ1-T4): it names the ones that run and the ones that do not.
    /// `None` while none or all are missing (the fixed copy serves).
    pub fn partial_empty(&self) -> Option<Vec<String>> {
        if self.missing_tools.is_empty() || self.none_installed {
            return None;
        }
        let have: Vec<String> = self
            .form_tools
            .iter()
            .filter(|t| !self.missing_tools.contains(&t.id))
            .map(|t| escaped_text(&t.id))
            .collect();
        let missing: Vec<String> = self.missing_tools.iter().map(|t| escaped_text(t)).collect();
        Some(vec![
            "No jobs yet".to_owned(),
            format!("{{jobs.new}} runs {} on a target", or_list(&have)),
            format!("Not installed: {}", missing.join(", ")),
            "You see the exact command before it runs".to_owned(),
            "Out-of-scope targets ask first · excluded never run".to_owned(),
        ])
    }

    /// The open form's tool id and target text (tests).
    #[cfg(test)]
    pub(crate) fn form_for_test(&self) -> Option<(String, String)> {
        self.form
            .as_ref()
            .map(|f| (f.tool_id().to_owned(), f.target.text().to_owned()))
    }

    fn open_form(&mut self, port: Option<&dyn JobsPort>) {
        // CQ-6: a tool installed (or removed) since the last look is
        // noticed while the form is open.
        self.probe_presence(port);
        let tool = self.form.as_ref().map_or(0, |f| f.tool);
        self.form = Some(RunForm::with_tools(
            self.tools_with_presence(port),
            tool,
            &self.last_target,
            &self.last_wordlist,
        ));
    }

    /// The form's tools with what the startup probe found (QA-2357): a
    /// missing one is marked on its chip before anything is typed.
    fn tools_with_presence(&self, port: Option<&dyn JobsPort>) -> Vec<FormTool> {
        let presence = port.map(|p| p.presence()).unwrap_or_default();
        self.form_tools
            .iter()
            .cloned()
            .map(|mut t| {
                t.missing = match presence.get(&t.id) {
                    Some(hexe_core::actions::Availability::Missing { hint }) => {
                        Some(escaped_text(hint))
                    }
                    _ => None,
                };
                t
            })
            .collect()
    }

    /// Takes the `[tools.<id>]` entries of the config in effect (QA-2357):
    /// ad-hoc Tools-tab tools (S3), offered in Run a tool after the
    /// built-ins. Invalid entries were already reported by the loader.
    fn set_custom_tools(
        &mut self,
        entries: &std::collections::BTreeMap<String, hexe_core::tools::GenericToolConfig>,
    ) {
        let mut registry = ToolRegistry::builtin();
        let _ = registry.extend_from_config(entries);
        let mut tools = FormTool::builtins();
        for t in registry.iter() {
            if tools.iter().any(|f| f.id == t.id()) {
                continue;
            }
            let binary = entries
                .get(t.id())
                .map(|c| c.binary.clone())
                .unwrap_or_default();
            tools.push(FormTool {
                id: t.id().to_owned(),
                hint: format!(
                    "Runs {} · {{target}} is what you type",
                    escaped_text(&binary)
                ),
                custom: true,
                missing: None,
            });
        }
        self.registry = registry;
        self.form_tools = tools;
    }

    fn cancel(&mut self, port: Option<&dyn JobsPort>, cx: &mut ToolCx) {
        let Some(row) = self.selected_row().cloned() else {
            cx.toast("No job selected", ToastLevel::Info);
            return;
        };
        match row.state {
            JobState::Queued => match port.map(|p| p.cancel(row.id)) {
                Some(Ok(_)) => cx.toast(format!("Cancelled job {}", row.id), ToastLevel::Info),
                Some(Err(e)) => cx.toast(format!("Not cancelled · {e}"), ToastLevel::Error),
                None => cx.toast("The engine is still starting", ToastLevel::Info),
            },
            JobState::Running => {
                let d = Dialog::destructive(
                    ToolId::Tools,
                    format!("Cancel job {}?", row.id),
                    vec![
                        format!(
                            "{} on {} is running",
                            escaped_text(&row.label),
                            escaped_text(&row.target)
                        ),
                        "Its processes are stopped; output so far is kept".to_owned(),
                    ],
                    ("cancels", "keeps it running"),
                    "Cancel job",
                    Action::Jobs(JobsCmd::Cancel),
                );
                self.questions.ask(&d, Pending::Cancel(row.id));
                cx.request(AppRequest::Confirm(Box::new(d)));
            }
            _ => cx.toast(format!("Job {} already ended", row.id), ToastLevel::Info),
        }
    }

    fn rerun(&mut self, port: Option<&dyn JobsPort>, cx: &mut ToolCx) {
        let Some(row) = self.selected_row() else {
            cx.toast("No job selected", ToastLevel::Info);
            return;
        };
        let Some(port) = port else {
            cx.toast("The engine is still starting", ToastLevel::Info);
            return;
        };
        self.waits.rerun = Some((port.rerun_request(row.id), row.id));
    }

    /// Builds the command from the form and asks (or says why not).
    fn review(&mut self, port: Option<&dyn JobsPort>, cx: &mut ToolCx) {
        let Some(form) = self.form.as_mut() else {
            return;
        };
        let target_text = form.target.text().trim().to_owned();
        let wordlist_text = form.wordlist.text().trim().to_owned();
        self.last_target.clone_from(&target_text);
        self.last_wordlist.clone_from(&wordlist_text);
        if target_text.is_empty() {
            form.error = Some("Type a target".to_owned());
            return;
        }
        let Some(tool) = self.registry.get(form.tool_id()).cloned() else {
            form.error = Some("Unknown tool".to_owned());
            return;
        };
        // QA-2357: a tool the probe did not find is said now, not after
        // the scope confirm and a failed job.
        if let Some(hint) = form.chosen().and_then(|t| t.missing.clone()) {
            form.error = Some(format!(
                "{} is not installed (not found on PATH) · {}",
                form.tool_id(),
                short_hint(&hint)
            ));
            return;
        }
        // QA-2361: a target is one value; a sentence is not a target.
        if target_text.chars().any(char::is_whitespace) {
            form.error = Some("One target, no spaces (a host, IP, CIDR or URL)".to_owned());
            return;
        }
        // Playtest I1: a tool with a narrower target says so by name.
        if let Some(why) = form::target_problem(form.tool_id(), &target_text) {
            form.error = Some(why.to_owned());
            return;
        }
        let target = match ToolTarget::parse(&target_text) {
            Ok(t) => t,
            Err(e) => {
                form.error = Some(capitalised(&e.to_string()));
                return;
            }
        };
        let mut opts = ToolOptions {
            // PT-G2.2: subfinder's `All sources` cleared leaves `-all` out.
            args: form.tool_args(),
            ..ToolOptions::default()
        };
        if form.wants_wordlist() {
            if wordlist_text.is_empty() {
                form.error = Some("Type a wordlist path".to_owned());
                return;
            }
            opts.wordlist = Some(crate::engine::scope_file::expand_home(&wordlist_text));
            opts.output_file = Some(OUTPUT_FILE.into());
        }
        let Some(port) = port else {
            form.error = Some("The engine is still starting".to_owned());
            return;
        };
        let run = edit::FormEdit {
            tool,
            target,
            opts,
            edited: false,
        };
        match run.request(port.policy().as_ref()) {
            Ok((request, own)) => self.ask_form_run(request, own, run, cx),
            Err(why) => form.error = Some(why),
        }
    }

    /// Checks a re-run's target against the current scope, then asks.
    fn vet_and_ask(
        &mut self,
        mut request: JobRequest,
        port: Option<&dyn JobsPort>,
        again: bool,
        cx: &mut ToolCx,
    ) {
        let Some(port) = port else {
            return;
        };
        let policy = port.policy();
        // Every host the job names, plus any its target names (a stored
        // row could disagree): all are checked against the scope now.
        if let Ok(t) = ToolTarget::parse(&request.meta.target) {
            for h in t.hosts() {
                if !request.meta.hosts.contains(h) {
                    request.meta.hosts.push(h.clone());
                }
            }
        }
        request.meta.scope = JobScope {
            decision: Decision::NeedsConfirmation,
            overridden: None,
        };
        let decision = hexe_core::jobs::vet(&request, policy.as_ref());
        if decision == Decision::Denied {
            cx.toast(
                format!("Not run again · {}", denied_text(&request.meta.target)),
                ToastLevel::Warn,
            );
            return;
        }
        let own = hexe_core::jobs::vet_hosts(&request, policy.as_ref());
        request.meta.scope = JobScope {
            decision,
            overridden: None,
        };
        let ask = if again { Ask::Again } else { Ask::First };
        self.ask_run(request, own, ask, cx);
    }

    /// The engine refused a confirmed run (nothing ran). Scope is checked
    /// again here: a target now excluded says so in plain words; one whose
    /// verdict got stricter than the user confirmed gets the confirmation
    /// again with the new verdict (never run without it, UX jobs §9 #2–3);
    /// anything else toasts the engine's reason.
    fn refused(
        &mut self,
        mut request: JobRequest,
        error: &str,
        port: Option<&dyn JobsPort>,
        cx: &mut ToolCx,
    ) {
        let Some(port) = port else {
            cx.toast(format!("Not run · {error}"), ToastLevel::Error);
            return;
        };
        let policy = port.policy();
        let vetted = request.meta.scope.decision;
        let now = hexe_core::jobs::vet(&request, policy.as_ref());
        if now == Decision::Denied {
            cx.toast(excluded_now_text(&request.meta.target), ToastLevel::Warn);
        } else if now != vetted && now.combine(vetted) == now {
            let own = hexe_core::jobs::vet_hosts(&request, policy.as_ref());
            request.meta.scope = JobScope {
                decision: now,
                overridden: None,
            };
            // "No longer in scope" only when the target itself left it;
            // a verdict that missed retargeting arguments just asks.
            let ask = if own == Decision::Allowed {
                Ask::First
            } else {
                Ask::ScopeChanged
            };
            self.ask_run(request, own, ask, cx);
        } else {
            cx.toast(format!("Not run · {error}"), ToastLevel::Error);
        }
    }

    /// The exact-command confirmation ([`run_dialog`]).
    fn ask_run(&mut self, request: JobRequest, own: Decision, ask: Ask, cx: &mut ToolCx) {
        self.ask_run_with(request, own, ask, None, cx);
    }

    /// The confirmation of a run from the form (PT-G2.3): `Edit command…`
    /// opens the typed dialog when the tool has a form definition.
    fn ask_form_run(
        &mut self,
        request: JobRequest,
        own: Decision,
        run: edit::FormEdit,
        cx: &mut ToolCx,
    ) {
        self.ask_run_with(request, own, Ask::First, Some(run), cx);
    }

    fn ask_run_with(
        &mut self,
        request: JobRequest,
        own: Decision,
        ask: Ask,
        run: Option<edit::FormEdit>,
        cx: &mut ToolCx,
    ) {
        // Escaped, not `·` (QA-157).
        let label = escaped_text(&request.meta.label);
        let title = match ask {
            Ask::Again => format!("Run {label} again?"),
            Ask::First | Ask::ScopeChanged => format!("Run {label}?"),
        };
        let mut notes = Vec::new();
        if ask == Ask::ScopeChanged {
            // The target is untrusted text: drawn exactly (escaped).
            notes.push(format!(
                "Not run · scope changed: {} is no longer in scope · review it again",
                request.meta.target
            ));
        }
        // PT-G2.3: an edited command says so (as a service action's does).
        let editable = run.as_ref().is_some_and(edit::FormEdit::editable);
        if run.as_ref().is_some_and(|r| r.edited) {
            notes.push(crate::tools::target::run::ONCE_NOTE.to_owned());
        }
        let mut d = run_dialog(ToolId::Tools, &request, own, title, notes, None, None);
        // CQ-2: a CIDR target says what it covers; a wide one is called
        // out, and in scope or not it is never one Enter away.
        cidr_lines(&mut d, &request);
        guard_wide_range(&mut d, &request);
        // CQ-4: an out-of-scope host can be added from the question. It
        // runs nothing: the form stays, and its next review is in scope.
        let add = own != Decision::Allowed && scope_host(&request).is_some();
        // PT-G2.3: the typed Edit command, first of the extras (`E`);
        // `Edit…` beside `Add to scope`, so the four buttons fit the
        // dialog at 60 columns (a review dialog that does not fit cannot
        // be confirmed).
        if editable {
            let label = if add {
                EDIT_SHORT
            } else {
                crate::tools::target::run::EDIT_COMMAND
            };
            d = d.with_extra(label, 'e');
        }
        if add {
            // 50 cells: it fits the dialog at 60 columns too.
            d = d.with_extra(ADD_TO_SCOPE, 'a');
            d.keys = "Tab, Enter runs it · A adds to scope · Esc cancels".to_owned();
            d.message.push(ADD_TO_SCOPE_LINE.to_owned());
        }
        let pending = match run {
            Some(run) => Pending::RunForm(Box::new(edit::FormAsk { request, own, run })),
            None => Pending::Run(Box::new(request)),
        };
        self.questions.ask(&d, pending);
        cx.request(AppRequest::Confirm(Box::new(d)));
    }

    // ---- input ---------------------------------------------------------------

    fn form_action(&mut self, action: &Action, port: Option<&dyn JobsPort>, cx: &mut ToolCx) {
        // Clicks on the form's own controls arrive as commands.
        if let Action::Jobs(
            cmd @ (JobsCmd::FormField(_) | JobsCmd::FormTool(_) | JobsCmd::FormCheck),
        ) = action
        {
            self.command(*cmd, port, cx);
            return;
        }
        let Some(form) = self.form.as_mut() else {
            return;
        };
        // Rule 12: the wordlist is a `Field(Path)`, so Tab completes it;
        // with nothing to complete Tab moves on as in any field.
        let tab;
        let mut action = action;
        if form.focus == form::FormFocus::Wordlist
            && crate::dispatch::completes(&crate::ui::roles::field::PATH, action)
        {
            let text = form.wordlist.text().to_owned();
            if form
                .wordlist_complete
                .ask(&text, |t| port.and_then(|p| p.complete_path(t)))
            {
                return;
            }
            tab = Action::FocusNext;
            action = &tab;
        }
        match form.handle(action) {
            FormOutcome::Review => self.review(port, cx),
            FormOutcome::Cancel => {
                if let Some(f) = self.form.take() {
                    self.last_target = f.target.text().to_owned();
                    self.last_wordlist = f.wordlist.text().to_owned();
                }
            }
            FormOutcome::Edited | FormOutcome::Ignored => {}
        }
    }

    fn table_action(
        &mut self,
        action: &Action,
        port: Option<&dyn JobsPort>,
        cx: &mut ToolCx,
    ) -> Handled {
        let page = i32::from(self.table_rows.max(1));
        let plain = |k: &crate::keymap::KeyChord| k.mods == Mods::NONE;
        match action {
            Action::ScrollUp
            | Action::ScrollDown
            | Action::PageUp
            | Action::PageDown
            | Action::ScrollTop
            | Action::ScrollBottom => {
                // Home/End/page through the shared list navigation
                // (roles-tables §2.2); the plain arrow keys below keep
                // their own arms.
                return super::list_nav::handle_list_nav(
                    &mut TableNav { jobs: self, port },
                    action,
                    page,
                    cx,
                );
            }
            Action::Key(k) if plain(k) && k.key == Key::Up => self.move_selection(-1, port),
            Action::Key(k) if plain(k) && k.key == Key::Down => self.move_selection(1, port),
            // Enter toggles the lower pane (a double-click opens Results).
            Action::Confirm => {
                let cmd = match self.lower {
                    Lower::Output => JobsCmd::Results,
                    Lower::Results => JobsCmd::Output,
                };
                self.command(cmd, port, cx);
            }
            _ => return handle_pane_navigation(&mut self.panes, action),
        }
        Handled::Yes
    }

    /// Lines in the output pane (for scrolling bounds).
    fn output_len(&self) -> usize {
        match self.lower {
            Lower::Output => self.shown.lines.len(),
            Lower::Results => self.record.as_ref().map_or(0, |r| r.parsed.len() + 2),
        }
    }

    /// Scrolls the output by `delta` lines; reaching the end follows again.
    fn scroll_output(&mut self, delta: i32) {
        if self.lower == Lower::Results {
            self.scroll_results(delta);
            return;
        }
        if self.wrap && self.lower == Lower::Output && !self.shown.lines.is_empty() {
            self.scroll_wrapped(delta);
            return;
        }
        // Following, the kept lines may have a row less (the live line
        // is the last): the first step up is one line from there.
        let len = self.output_len();
        let tail = len.saturating_sub(self.follow_rows());
        let from = if self.shown.follow {
            tail
        } else {
            self.shown.top
        };
        let next = if delta < 0 {
            from.saturating_sub(delta.unsigned_abs() as usize)
        } else {
            from.saturating_add(delta.unsigned_abs() as usize).min(tail)
        };
        self.shown.top = next;
        self.shown.follow = next >= tail;
    }

    /// A3: shows line (wrapped output) or result (Results) `to` at the
    /// top, as the bar asks; false for the unwrapped output, whose bar
    /// steps by lines like the wheel.
    fn bar_to(&mut self, to: usize) -> bool {
        match self.lower {
            Lower::Results => {
                let Some(last) = self.results().len().checked_sub(1) else {
                    return true;
                };
                self.result_top = to.min(self.result_top_for(last, self.body_area));
                true
            }
            Lower::Output if self.wrap => {
                let cols = self.text_cols.max(1);
                let end = wrapped_tail(&self.shown.lines, cols, self.follow_rows()).0;
                let top = to.min(end);
                self.shown.top = top;
                self.shown.top_row = 0;
                self.shown.follow = top >= end;
                true
            }
            Lower::Output => false,
        }
    }

    /// [`Self::scroll_output`] over wrapped rows: the position is a line
    /// and a row within it; reaching the last screenful follows again.
    fn scroll_wrapped(&mut self, delta: i32) {
        let cols = self.text_cols.max(1);
        let rows = self.follow_rows();
        let lines = &self.shown.lines;
        let len = lines.len();
        let rows_of = |i: usize| {
            lines
                .get(i)
                .map_or(1, |l| crate::ui::escape::wrapped_rows(&l.text, cols))
        };
        let tail = wrapped_tail(lines, cols, rows);
        let (mut top, mut off) = if self.shown.follow {
            tail
        } else {
            let top = self.shown.top.min(len.saturating_sub(1));
            (top, self.shown.top_row.min(rows_of(top).saturating_sub(1)))
        };
        for _ in 0..delta.unsigned_abs() {
            if delta < 0 {
                if off > 0 {
                    off -= 1;
                } else if top > 0 {
                    top -= 1;
                    off = rows_of(top).saturating_sub(1);
                } else {
                    break;
                }
            } else if (top, off) >= tail {
                break;
            } else if off + 1 < rows_of(top) {
                off += 1;
            } else {
                top += 1;
                off = 0;
            }
        }
        self.shown.follow = (top, off) >= tail;
        self.shown.top = top;
        self.shown.top_row = off;
    }

    fn output_action(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        // A5/F1: the selection, copy and the result rows come first.
        if self.lower_action(action, cx).is_some() {
            return Handled::Yes;
        }
        let page = i32::from(self.text_rows.max(2)) - 1;
        let plain = |k: &crate::keymap::KeyChord| k.mods == Mods::NONE;
        match action {
            // L1: Enter on Results is the `[ Show in Map ]` button.
            Action::Confirm if self.lower == Lower::Results && self.map_target().is_some() => {
                self.show_in_services(cx);
            }
            Action::ScrollUp => self.scroll_output(-1),
            Action::ScrollDown => self.scroll_output(1),
            Action::PageUp => self.scroll_output(-page),
            Action::PageDown => self.scroll_output(page),
            Action::Key(k) if plain(k) => match k.key {
                Key::Up | Key::Char('k') => self.scroll_output(-1),
                Key::Down | Key::Char('j') => self.scroll_output(1),
                Key::PageUp => self.scroll_output(-page),
                Key::PageDown => self.scroll_output(page),
                Key::Home | Key::Char('g') => {
                    self.shown.follow = false;
                    self.shown.top = 0;
                    self.shown.top_row = 0;
                }
                Key::End => self.shown.follow = true,
                _ => return Handled::No,
            },
            Action::ScrollTop => {
                self.shown.follow = false;
                self.shown.top = 0;
                self.shown.top_row = 0;
            }
            Action::ScrollBottom => self.shown.follow = true,
            _ => return handle_pane_navigation(&mut self.panes, action),
        }
        Handled::Yes
    }

    /// [`ToolView::handle`] with the engine as a [`JobsPort`].
    pub fn handle_with(
        &mut self,
        action: &Action,
        port: Option<&dyn JobsPort>,
        cx: &mut ToolCx,
    ) -> Handled {
        let handled = self.handle_inner(action, port, cx);
        // Playtest F2: the matches follow whatever the action changed.
        self.find_refresh();
        handled
    }

    fn handle_inner(
        &mut self,
        action: &Action,
        port: Option<&dyn JobsPort>,
        cx: &mut ToolCx,
    ) -> Handled {
        // HEXE's browser (Q10) is reached from anywhere, form open or not.
        if let Action::Browser(cmd) = action {
            self.browser_command(*cmd, cx);
            return Handled::Yes;
        }
        // A5: any input other than a drag ends a held drag's auto-scroll (a
        // lost release must not leave the pane scrolling).
        if !matches!(action, Action::Drag { .. }) {
            self.sel.stop_autoscroll();
        }
        // CQ-6: what the probe found since the last action (a cached read).
        self.sync_presence(port);
        // PT-G2.3: the typed Edit command of a confirm takes every key.
        if self.editing.is_some() {
            self.edit_action(action, port, cx);
            return Handled::Yes;
        }
        // Show goes to a job even under the form (it stays open).
        if self.form.is_some() && !matches!(action, Action::Jobs(JobsCmd::Show)) {
            self.form_action(action, port, cx);
            return Handled::Yes;
        }
        // Playtest F2: the find field of the lower pane.
        if self.find_action(action) {
            return Handled::Yes;
        }
        match action {
            Action::Jobs(cmd) => {
                self.command(*cmd, port, cx);
                Handled::Yes
            }
            Action::FocusNext | Action::FocusPrev => {
                handle_pane_navigation(&mut self.panes, action)
            }
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                match at.target {
                    Some(HitTarget::Row {
                        pane: TABLE, row, ..
                    }) => {
                        self.panes.set_focus(TABLE);
                        self.select_row(usize::try_from(row).unwrap_or(usize::MAX), port);
                        if matches!(action, Action::DoubleClick(_)) {
                            self.command(JobsCmd::Results, port, cx);
                        }
                        Handled::Yes
                    }
                    // A5/F1: a press in the lower pane's text or on a
                    // result row.
                    Some(ref t) if t.pane().is_some_and(|(_, p)| p == OUTPUT) => {
                        self.panes.set_focus(OUTPUT);
                        self.lower_click(action, cx);
                        Handled::Yes
                    }
                    _ => handle_pane_navigation(&mut self.panes, action),
                }
            }
            Action::Drag { from, .. } | Action::DragEnd { from, .. }
                if from
                    .target
                    .as_ref()
                    .and_then(HitTarget::pane)
                    .is_some_and(|(_, p)| p == OUTPUT) =>
            {
                self.lower_pointer(action, cx.now());
                Handled::Yes
            }
            _ if self.panes.focus() == TABLE => self.table_action(action, port, cx),
            _ => self.output_action(action, cx),
        }
    }

    /// Where the selected job's results are in the Map: an nmap job's
    /// import (L1), or the host or service another job's results were
    /// filed under (playtest F4).
    pub fn map_target(&self) -> Option<MapTarget> {
        let import = self.selected_row()?.import.as_ref()?;
        if let Some(id) = import.import_id() {
            return Some(MapTarget::Import(id));
        }
        let entry = import.filed()?.entry.as_ref()?;
        Some(MapTarget::Entry(entry.clone()))
    }

    /// `[ Show in Map ]` (L1, playtest F4): the Map, on the hosts of the
    /// selected job's import or on the row its results went under.
    fn show_in_services(&mut self, cx: &mut ToolCx) {
        match self.map_target() {
            Some(MapTarget::Import(id)) => cx.request(AppRequest::Run(Box::new(Action::Target(
                crate::tools::target::actions::TargetCmd::ServicesShowImport(id),
            )))),
            Some(MapTarget::Entry(e)) => {
                let node = match e.port {
                    Some(port) => hexe_core::graph::NodeId::Service { host: e.host, port },
                    None => hexe_core::graph::NodeId::Host(e.host),
                };
                cx.request(AppRequest::ShowGraphNode(Box::new(node)));
            }
            None => cx.toast("This job put nothing in the Map", ToastLevel::Info),
        }
    }

    /// Selects job `id` with its output shown (playtest F4: a Map card's
    /// job row); before the list has come, once it does.
    fn show_job(&mut self, id: JobId, port: Option<&dyn JobsPort>, cx: &mut ToolCx) {
        self.form = None;
        if self.position(id).is_some() {
            self.lower = Lower::Output;
            self.select(id, port);
            self.panes.set_focus(TABLE);
            return;
        }
        if self.loaded {
            cx.toast(not_listed(id), ToastLevel::Info);
            return;
        }
        self.want = Some(id);
        if self.waits.list.is_none() {
            if let Some(port) = port {
                self.waits.list = Some(port.list());
            }
        }
    }

    /// The menu of the selected job; with `lower`, the lower pane's own
    /// rows (the result row, the text selection) lead it.
    fn row_menu(&self, lower: bool) -> Menu {
        let row = self.selected_row();
        let has = row.is_some();
        let active = row.is_some_and(|r| !r.state.is_finished());
        let mut entries: Vec<Entry> = if lower && has {
            self.lower_entries()
        } else {
            Vec::new()
        };
        entries.extend([
            MenuItem::new(Action::Jobs(JobsCmd::New)).into(),
            Entry::Separator,
            MenuItem::new(Action::Jobs(JobsCmd::Cancel))
                .enabled_if(active, if has { "job ended" } else { NO_JOB })
                .into(),
            MenuItem::new(Action::Jobs(JobsCmd::Rerun))
                .enabled_if(
                    row.is_some_and(|r| r.rerunnable),
                    if has { "command not kept" } else { NO_JOB },
                )
                .into(),
            Entry::Separator,
            MenuItem::new(Action::Jobs(JobsCmd::Results))
                .checked(self.lower == Lower::Results)
                .enabled_if(has, NO_JOB)
                .into(),
            MenuItem::new(Action::Jobs(JobsCmd::Output))
                .checked(self.lower == Lower::Output)
                .enabled_if(has, NO_JOB)
                .into(),
            MenuItem::new(Action::Jobs(JobsCmd::CopyCommand))
                .enabled_if(has, NO_JOB)
                .into(),
            // Playtest F4: back to where its results are in the Map.
            MenuItem::new(Action::Jobs(JobsCmd::ShowInServices))
                .enabled_if(
                    self.map_target().is_some(),
                    if has { "nothing in the Map" } else { NO_JOB },
                )
                .into(),
            MenuItem::new(Action::Jobs(JobsCmd::ToggleWrap))
                .checked(self.wrap)
                .into(),
        ]);
        let menu = Menu::new(entries);
        let cell = if lower {
            self.result_cell()
        } else {
            render::row_cell(self)
        };
        match cell {
            Some(p) => menu.at(p),
            None => menu,
        }
    }

    /// Asks for a clock tick in a second while something runs.
    fn arm_clock(&mut self) {
        self.next_tick = (self.active() > 0).then(|| Instant::now() + Duration::from_secs(1));
    }
}

/// Why an excluded target never runs.
/// The exact-command confirmation of a job: the Tools form's (and, L9,
/// Target's "Scan with nmap…"). `own` is the verdict on the target's own
/// hosts ([`hexe_core::jobs::vet_hosts`]): the scope line tells the truth
/// about the target even when only the arguments need the confirmation
/// (UX jobs §9 #1). `exact_notes` are drawn exactly after the command
/// (untrusted text); `warn` is a warn-styled paragraph before the scope
/// line; `scope_override_line` replaces the scope line (Target's scans
/// name only the targets out of scope, UX §15.26 #4).
///
/// The command is message 0 and drawn exactly ([`Dialog::exact`]:
/// escaped, wrapped by cells, no character changed). Arguments that send
/// the run somewhere else ([`hexe_core::tools::retargeting_args`]) are
/// named on a line of their own, also exact; such a run is never plainly
/// in scope ([`hexe_core::jobs::vet`]). Out of scope: Cancel is the
/// default and no letter runs it.
pub(crate) fn run_dialog(
    tool: ToolId,
    request: &JobRequest,
    own: Decision,
    title: String,
    exact_notes: Vec<String>,
    warn: Option<String>,
    scope_override_line: Option<String>,
) -> Dialog {
    // The one place an inline secret is shown (QA-152): the user must
    // see what runs. Stored and logged forms are masked.
    let command = request.confirm_command();
    let target = columns::clean(&request.meta.target);
    let in_scope = request.meta.scope.decision == Decision::Allowed;
    let retarget = hexe_core::tools::retargeting_args(&request.tool_id(), &request.user_args());
    let scope_line = match scope_override_line {
        // Escaped: it names targets (untrusted text).
        Some(l) => columns::clean(&l),
        None => scope_line(&target, in_scope, own, !retarget.is_empty()),
    };
    let mut message = vec![command];
    let mut exact = vec![0];
    if !retarget.is_empty() {
        exact.push(message.len());
        message.push(format!(
            "Also points the run elsewhere: {}",
            hexe_core::jobs::redact_str(&retarget.join(" · "), &request.meta.redactions)
        ));
    }
    for note in exact_notes {
        exact.push(message.len());
        message.push(note);
    }
    let warn_at = warn.map(|w| {
        message.push(w);
        u16::try_from(message.len() - 1).unwrap_or(u16::MAX)
    });
    message.push(scope_line);
    let mut d = Dialog::confirm(tool, title, message, String::new(), "Run", !in_scope);
    d.paragraphs = true;
    d.exact = exact;
    d.warn = warn_at;
    // Confirmable only while shown in full (QA-154).
    d.review = true;
    if in_scope {
        d.keys = "Enter runs it · Esc cancels".to_owned();
    } else {
        // A scope override: Cancel is the default and no letter runs it.
        d.selected = Button::Cancel;
        d.accelerators = false;
        d.keys = "Tab then Enter runs it · Esc cancels".to_owned();
    }
    d
}

/// The CIDR blocks a run names (CQ-2): its target's and its stored
/// hosts', each once.
fn cidr_blocks(request: &JobRequest) -> Vec<CidrBlock> {
    let mut hosts: Vec<String> = ToolTarget::parse(&request.meta.target)
        .map(|t| t.hosts().to_vec())
        .unwrap_or_default();
    for h in &request.meta.hosts {
        if !hosts.contains(h) {
            hosts.push(h.clone());
        }
    }
    hosts.iter().filter_map(|h| CidrBlock::parse(h)).collect()
}

/// A block's size with its digit groups held together by no-break spaces,
/// so the dialog's word wrap never breaks a number between groups.
fn cidr_count(b: &CidrBlock) -> String {
    let label = b.count_label();
    match label.find(" address") {
        Some(i) => {
            let (digits, rest) = label.split_at(i);
            format!("{}{rest}", digits.replace(' ', "\u{a0}"))
        }
        None => label,
    }
}

/// `10.0.0.0/24 covers 256 addresses`.
fn cidr_covers(b: &CidrBlock) -> String {
    format!("{} covers {}", columns::clean(b.effective()), cidr_count(b))
}

/// `127.0.0.1/0 has host bits set · it means 0.0.0.0/0`, for a block typed
/// with host bits set.
fn cidr_means(b: &CidrBlock) -> Option<String> {
    b.network.as_ref().map(|n| {
        format!(
            "{} has host bits set · it means {}",
            columns::clean(&b.given),
            columns::clean(n)
        )
    })
}

/// Adds what the run's CIDR targets cover to its review, before the scope
/// line (CQ-2). A wide block (more than 65,536 addresses): the warn
/// paragraph `! Wide range: 0.0.0.0/0 covers 4 294 967 296 addresses`,
/// then what its prefix means if it was typed with host bits set. Any
/// other block: the same two facts as plain lines.
fn cidr_lines(d: &mut Dialog, request: &JobRequest) {
    let blocks = cidr_blocks(request);
    let (wide, small): (Vec<&CidrBlock>, Vec<&CidrBlock>) =
        blocks.iter().partition(|b| b.is_wide());
    let mut lines: Vec<String> = Vec::new();
    let mut warn = None;
    if !wide.is_empty() {
        let all: Vec<String> = wide.iter().map(|b| cidr_covers(b)).collect();
        warn = Some(lines.len());
        lines.push(format!("! Wide range: {}", all.join(" · ")));
        lines.extend(wide.iter().filter_map(|b| cidr_means(b)));
    }
    for b in small {
        lines.extend(cidr_means(b));
        lines.push(cidr_covers(b));
    }
    // The scope line stays last; the exact rows are all before it.
    let at = d.message.len().saturating_sub(1);
    if d.warn.is_none() {
        d.warn = warn.and_then(|w| u16::try_from(at + w).ok());
    }
    drop(d.message.splice(at..at, lines));
}

/// A run at a wide block (more than 65,536 addresses) is never one Enter
/// away, in scope or not (CQ-2, QA-CQ1-2): Cancel is the default and no
/// letter runs it. Shared by the Tools review and the Map's `Scan with
/// nmap…` confirm; true if the run names such a block.
pub(crate) fn guard_wide_range(d: &mut Dialog, request: &JobRequest) -> bool {
    if !cidr_blocks(request).iter().any(CidrBlock::is_wide) {
        return false;
    }
    d.destructive = true;
    d.selected = Button::Cancel;
    d.accelerators = false;
    d.keys = "Tab then Enter runs it · Esc cancels".to_owned();
    true
}

fn denied_text(target: &str) -> String {
    let t = crate::tools::proxy::columns::fit(&crate::tools::proxy::columns::clean(target), 32);
    format!("{t} is excluded from scope · will not run")
}

/// Cells a toast may take (`docs/ux/shell.md` rule 7).
const TOAST_CELLS: usize = 48;

/// The toast for a confirmed run refused because its target is now
/// excluded: `Not run · <target> is now excluded from scope`, the target
/// (escaped) cut from the left to keep the toast within 48 cells (the end
/// of a host or URL is what identifies it).
fn excluded_now_text(target: &str) -> String {
    const HEAD: &str = "Not run · ";
    const TAIL: &str = " is now excluded from scope";
    let room = TOAST_CELLS.saturating_sub(columns::cells(HEAD) + columns::cells(TAIL));
    let t = crate::tools::oracle::text::fit_left(&escaped_text(target), room);
    format!("{HEAD}{t}{TAIL}")
}

/// The confirmation's scope line. `in_scope` is the run's verdict; `own`
/// the target's own hosts'. When the target is in scope and only the
/// extra arguments need the confirmation, it says so instead of calling
/// the target out of scope.
fn scope_line(target: &str, in_scope: bool, own: Decision, retargets: bool) -> String {
    if in_scope {
        format!("In scope: {target}")
    } else if own == Decision::Allowed && retargets {
        format!(
            "In scope: {target} · hexe cannot check where those arguments go · \
             runs only if you confirm (recorded)"
        )
    } else {
        format!("Not in scope: {target} · runs only if you confirm (recorded)")
    }
}

/// The run confirmation's extra button on an out-of-scope host (CQ-4).
const ADD_TO_SCOPE: &str = "Add to scope";
/// What that button does, the last line of the dialog's body.
const ADD_TO_SCOPE_LINE: &str = "Add to scope adds the host · nothing runs";

/// The one plain host a run targets, if `Add to scope` can add it: not a
/// CIDR block (a scope rule names a host) and not several hosts.
fn scope_host(request: &JobRequest) -> Option<String> {
    match request.meta.hosts.as_slice() {
        [host] if !host.contains('/') => Some(host.clone()),
        _ => None,
    }
}

/// Why the run confirmation is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// A new run from the form.
    First,
    /// *Run job again…*.
    Again,
    /// A confirmed run refused at submit because scope got stricter.
    ScopeChanged,
}

fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// What the app knows about the Tools tab: its title, keymap context,
/// `[layout.tools]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::action::Action;
    use crate::action::Category;
    use crate::action::JobsCmd;
    use crate::config::schema::SectionId;
    use crate::keymap::Context;
    use crate::shell::lens::Lens;
    use crate::shell::lens::LensView;
    use crate::tools::descriptor::{Count, GoList, LensPlacement, PaletteEntry, TabDescriptor};
    use std::borrow::Cow;

    const LENS: &[LensPlacement] = &[
        LensPlacement::home(Lens::Jobs, Action::Jobs(JobsCmd::Show), Count::Tool),
        LensPlacement::view(
            Lens::Jobs,
            LensView::Tools,
            "tools",
            Action::Jobs(JobsCmd::Show),
        ),
    ];
    const PALETTE: &[PaletteEntry] = &[PaletteEntry::counted(
        GoList::Tabs,
        8,
        "Tools",
        Action::Jobs(JobsCmd::Show),
        Count::Tool,
    )];
    TabDescriptor {
        title: Cow::Borrowed("Tools"),
        keymap_context: Some(Context::Jobs),
        layout_key: Cow::Borrowed("tools"),
        category: Some(Category::Tools),
        settings_section: Some(SectionId::Jobs),
        lens: Cow::Borrowed(LENS),
        bench: None,
        palette: Cow::Borrowed(PALETTE),
    }
};

impl ToolView for Jobs {
    fn id(&self) -> ToolId {
        ToolId::Tools
    }

    crate::tools::lens_data_self!();
    crate::tools::lifecycle_self!();
    crate::tools::modal_self!();

    #[cfg(test)]
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    #[cfg(test)]
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn tool_context(&self) -> Option<Context> {
        DESCRIPTOR.keymap_context
    }

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    fn tree(&self) -> crate::dispatch::LensTree {
        // ST5: focus as logic, not as drawn (an overlay of the app hides
        // the focus mark, never the keys' place).
        let built = tree::build(self, true);
        crate::dispatch::LensTree::from_window(built.spec, built.resolve)
    }

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        if self.form.is_some() || self.editing.is_some() || self.find_editing() {
            return vec![Context::TextInput, Context::Jobs];
        }
        if pane == TABLE {
            vec![Context::List, Context::Jobs]
        } else {
            vec![Context::Jobs]
        }
    }

    fn focused_title(&self) -> &'static str {
        if self.editing.is_some() {
            return crate::tools::target::edit_command::TITLE;
        }
        if self.form.is_some() {
            return "Run a tool";
        }
        match (self.panes.focus(), self.lower) {
            (TABLE, _) => "Jobs",
            (_, Lower::Output) => "Output",
            (_, Lower::Results) => "Results",
        }
    }

    fn hints(&self) -> &'static [Hint] {
        // PT-G2.3: the dialog's own help line says its keys.
        if self.editing.is_some() {
            return &[];
        }
        if self.form.is_some() {
            return HINT_FORM;
        }
        let results = self.lower == Lower::Results;
        match self.selected_row() {
            None => NO_JOB_HINTS,
            Some(_) if self.panes.focus() == OUTPUT && self.cursor_url().is_some() => URL_ROW_HINTS,
            Some(r) if !r.state.is_finished() && results => ACTIVE_HINTS_RESULTS,
            Some(r) if !r.state.is_finished() => ACTIVE_HINTS,
            Some(_) if results && self.map_target().is_some() => IMPORTED_HINTS_RESULTS,
            Some(_) if self.map_target().is_some() => IMPORTED_HINTS,
            Some(_) if results => DONE_HINTS_RESULTS,
            Some(_) => DONE_HINTS,
        }
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, _cx: &mut ToolCx) {
        // PT-G2.3: the wheel scrolls the typed Edit command's fields.
        if let Some(e) = self.editing.as_mut() {
            e.dialog.scroll_by(delta);
            return;
        }
        // A3: the wrapped output's bar is in lines and the Results bar in
        // results, not rows: a drag says where to go.
        if let (OUTPUT, Some((to, _))) = (pane, crate::ui::kit::scrollbar::asked(wheel)) {
            if self.bar_to(usize::try_from(to).unwrap_or(usize::MAX)) {
                return;
            }
        }
        if pane == TABLE {
            let rows = usize::from(self.table_rows.max(1));
            let max = self.rows.len().saturating_sub(rows);
            let d = isize::try_from(delta).unwrap_or(0);
            self.top = self.top.saturating_add_signed(d).min(max);
        } else {
            self.scroll_output(delta);
        }
    }

    fn point_at(&mut self, at: &MouseAt, cx: &mut ToolCx) {
        if let Some(HitTarget::Row {
            pane: TABLE, row, ..
        }) = at.target
        {
            let port = port_of(cx);
            self.select_row(
                usize::try_from(row).unwrap_or(usize::MAX),
                port.as_ref().map(|p| p as &dyn JobsPort),
            );
        }
        // F1: a right press on a result row moves the cursor there.
        if let Some(HitTarget::Row {
            pane: OUTPUT, row, ..
        }) = at.target
        {
            self.set_result_cursor(usize::try_from(row).unwrap_or(usize::MAX));
        }
    }

    fn context_menu(&self, at: &MenuTarget) -> Option<Menu> {
        if self.form.is_some() || self.editing.is_some() {
            return None;
        }
        let lower = match at {
            MenuTarget::Pointer(p) => p.target.as_ref().and_then(HitTarget::pane)?.1 == OUTPUT,
            MenuTarget::Keyboard => self.panes.focus() == OUTPUT,
        };
        Some(self.row_menu(lower))
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        let before = (self.table_rows, self.text_rows, self.top);
        let cols = self.text_cols;
        for (slot, note) in hits.notes_for(index) {
            if let LayoutNote::Area(rect) = note {
                match slot {
                    SLOT_ROWS => {
                        self.table_rows = rect.height;
                        self.rows_area = Some(rect);
                    }
                    SLOT_TEXT => {
                        self.text_rows = rect.height;
                        self.text_cols = rect.width;
                        self.text_area = rect;
                    }
                    SLOT_BODY => self.body_area = rect,
                    SLOT_EDIT_FIELDS => {
                        if let Some(e) = self.editing.as_mut() {
                            if e.dialog.set_view(rect.width, rect.height) {
                                return true;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if before.0 != self.table_rows {
            self.reveal();
        }
        before != (self.table_rows, self.text_rows, self.top) || cols != self.text_cols
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        let port = port_of(cx);
        let port = port.as_ref().map(|p| p as &dyn JobsPort);
        self.notice(notice, port, cx);
    }

    fn receive(&mut self, request: &AppRequest, cx: &mut ToolCx) -> bool {
        match request {
            // Playtest I4: the form, preloaded; nothing runs.
            AppRequest::RunToolForm { tool, target } => {
                let port = port_of(cx);
                let port = port.as_ref().map(|p| p as &dyn JobsPort);
                self.probe_presence(port);
                let tools = self.tools_with_presence(port);
                let Some(at) = tools.iter().position(|t| t.id == *tool) else {
                    cx.toast(
                        format!("{tool} is not a tool of the Run a tool form"),
                        ToastLevel::Warn,
                    );
                    return true;
                };
                self.form = Some(RunForm::with_tools(tools, at, target, &self.last_wordlist));
                true
            }
            AppRequest::QuietJobEnds(q) => {
                self.quiet.apply(q);
                true
            }
            AppRequest::ShowJob(id) => {
                let port = port_of(cx);
                let port = port.as_ref().map(|p| p as &dyn JobsPort);
                self.show_job(*id, port, cx);
                true
            }
            _ => false,
        }
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        let port = port_of(cx);
        self.handle_with(action, port.as_ref().map(|p| p as &dyn JobsPort), cx)
    }

    fn render(
        &self,
        index: TabId,
        area: Rect,
        frame: &mut ratatui::Frame,
        hits: &mut HitMap,
        cx: &RenderCx,
    ) {
        render::render(self, index, area, frame, hits, cx);
    }
}

impl crate::tools::Modal for Jobs {
    fn modal_open(&self) -> bool {
        self.form.is_some() || self.editing.is_some()
    }

    /// PT-G2.3: the typed Edit command's tour and tip show over it, as
    /// over the Map's (playtest G2).
    fn modal_hosts_cards(&self) -> bool {
        self.editing.is_some()
    }

    fn held(&self) -> Vec<String> {
        let mut held = match self.active() {
            0 => Vec::new(),
            n => vec![format!("{} will stop", jobs_word(n))],
        };
        if self.browser.running() {
            held.push("HEXE's browser will close".to_owned());
        }
        held
    }

    /// `[ Add to scope ]` on an out-of-scope run confirmation (CQ-4): the
    /// host goes into scope through Target's scope path (the first include
    /// asks, the change is undoable there). Nothing runs; the form stays
    /// open, and reviewing it again finds the host in scope.
    fn on_dialog_extra(&mut self, id: DialogId, n: u8, cx: &mut ToolCx) {
        let Some(what) = self.questions.answer(id) else {
            return;
        };
        match what {
            Pending::Run(request) => match scope_host(&request) {
                Some(host) => cx.request(AppRequest::IncludeHost(host)),
                None => cx.toast("Not run", ToastLevel::Info),
            },
            // PT-G2.3: `Edit command…` is the first extra when shown.
            Pending::RunForm(ask) if n == 0 && ask.run.editable() => self.open_edit(*ask, cx),
            Pending::RunForm(ask) => match scope_host(&ask.request) {
                Some(host) => cx.request(AppRequest::IncludeHost(host)),
                None => cx.toast("Not run", ToastLevel::Info),
            },
            // A cancelled browser plan closes its listener (Q10).
            Pending::BrowserLaunch(plan) => {
                if let Some(e) = cx.engine() {
                    e.browser_cancel(plan);
                }
            }
            Pending::Cancel(_) | Pending::BrowserReset | Pending::BrowserExtAsk(_) => {}
        }
    }

    fn on_dialog(&mut self, id: DialogId, confirmed: bool, cx: &mut ToolCx) {
        let Some(what) = self.questions.answer(id) else {
            return;
        };
        if !confirmed {
            // A cancelled browser plan closes its listener (Q10).
            if let (Pending::BrowserLaunch(plan), Some(e)) = (&what, cx.engine()) {
                e.browser_cancel(*plan);
            }
            // BX-E: Not now goes on to the plan, without the extensions.
            if let Pending::BrowserExtAsk(plan) = what {
                self.ask_browser_launch(&plan, cx);
            }
            return;
        }
        let port = port_of(cx);
        let port = port.as_ref().map(|p| p as &dyn JobsPort);
        self.answered(what, port, cx);
    }
}

impl crate::tools::Lifecycle for Jobs {
    fn example_project(&mut self) {
        self.example = true;
    }

    fn deadline(&self) -> Option<Instant> {
        let presence = self.presence_due.map(|(at, _)| at);
        // A5: a drag held past the pane's edge keeps scrolling.
        [self.next_tick, presence, self.sel.deadline()]
            .into_iter()
            .flatten()
            .min()
    }

    fn on_tick(&mut self, now: Instant, cx: &mut ToolCx) {
        self.autoscroll(now);
        if let Some((at, left)) = self.presence_due {
            if now >= at {
                let port = port_of(cx);
                let known = self.sync_presence(port.as_ref().map(|p| p as &dyn JobsPort));
                self.presence_due = (!known && left > 1).then(|| (now + PRESENCE_EVERY, left - 1));
            }
        }
        self.clock = SystemTime::now();
        self.arm_clock();
    }

    fn on_attach(&mut self, cx: &mut ToolCx) {
        if let Some(port) = port_of(cx) {
            self.waits.list = Some(JobsPort::list(&port));
            self.probe_presence(Some(&port));
        }
    }

    fn on_show(&mut self, cx: &mut ToolCx) {
        if let Some(port) = port_of(cx) {
            self.probe_presence(Some(&port));
        }
        if !self.loaded && self.waits.list.is_none() {
            if let Some(port) = port_of(cx) {
                self.waits.list = Some(JobsPort::list(&port));
            }
        }
    }

    fn config_applied(&mut self, config: &Arc<crate::config::Config>, _cx: &mut ToolCx) {
        self.set_custom_tools(&config.settings.tools);
        // Playtest B1: only a `false` the user wrote is a warning on the
        // browser strip; the default is a note.
        self.browser.upstream_explicit = config
            .sources
            .config
            .as_deref()
            .and_then(|text| {
                crate::config::edit::raw_value(text, &["proxy"], "upstream_tls_verify")
            })
            .is_some();
    }
}

impl crate::tools::LensData for Jobs {
    fn menu_count(&self) -> Option<u64> {
        // Q1: the Jobs lens counts what is still queued or running.
        u64::try_from(self.active()).ok()
    }

    fn context_line<'a>(&'a self, _cx: &RenderCx) -> crate::shell::context_line::ContextLine<'a> {
        use crate::shell::context_line::{ContextLine, Count};
        use crate::shell::lens::{Lens, LensView};
        // QA-2101: `tools  scans`, this tool the `tools` view.
        let mut line = ContextLine::lens(Lens::Jobs, Some(LensView::Tools));
        let n = self.rows.len() as u64;
        line.count = Some(Count::of(n, "jobs"));
        let at = self
            .selected
            .and_then(|id| self.rows.iter().position(|r| r.id == id))
            .map_or(0, |i| i.saturating_add(1));
        line.position = Some(crate::ui::position(at as u64, n));
        line
    }
}

impl Jobs {
    /// [`ToolView::on_engine`] with an explicit port (tests).
    pub fn notice(&mut self, notice: &EngineNotice, port: Option<&dyn JobsPort>, cx: &mut ToolCx) {
        self.notice_inner(notice, port, cx);
        // Playtest F2: new lines are searched as they arrive.
        self.find_refresh();
        // QA-473: a batch that ended with this notice is forgotten now.
        self.quiet.sweep();
    }

    fn notice_inner(
        &mut self,
        notice: &EngineNotice,
        port: Option<&dyn JobsPort>,
        cx: &mut ToolCx,
    ) {
        match notice {
            EngineNotice::Jobs { request, result } => self.on_reply(*request, result, port, cx),
            EngineNotice::JobChanged(s) => self.on_changed(s, port, cx),
            EngineNotice::JobOutput { id, lines } => self.on_output(*id, lines),
            EngineNotice::JobLive { id, live } => {
                // Only for jobs still running (a late notice after the end
                // is dropped).
                if self
                    .rows
                    .iter()
                    .find(|r| r.id == *id)
                    .is_none_or(|r| !r.state.is_finished())
                {
                    self.live.insert(*id, live.clone());
                }
            }
            // The wordlist's Tab completion (a stale answer is dropped).
            EngineNotice::Assets { request, result } => {
                if let Some(f) = self.form.as_mut() {
                    f.wordlist_complete
                        .on_notice(*request, result, &mut f.wordlist);
                }
            }
            EngineNotice::JobsResync => {
                if let Some(port) = port {
                    self.waits.list = Some(port.list());
                }
            }
            EngineNotice::Browser(n) => match self.browser.on_notice(n) {
                browser::Reaction::None => {}
                browser::Reaction::Toast(text, level) => cx.toast(text, level),
                browser::Reaction::Confirm(plan) if !plan.waiting.is_empty() => {
                    // BX-E: extensions changed or new on this machine are
                    // asked about before the plan.
                    let d = crate::tools::settings::browser_ext::consent_dialog(
                        ToolId::Tools,
                        &plan.waiting,
                        true,
                    );
                    self.questions.ask(&d, Pending::BrowserExtAsk(plan));
                    cx.request(AppRequest::Confirm(Box::new(d)));
                }
                browser::Reaction::Confirm(plan) => self.ask_browser_launch(&plan, cx),
            },
            _ => {}
        }
    }

    /// Asks to launch HEXE's browser with `plan` (Q10).
    fn ask_browser_launch(
        &mut self,
        plan: &crate::engine::browser::BrowserPlanView,
        cx: &mut ToolCx,
    ) {
        let d = browser::plan_dialog(plan);
        self.questions.ask(&d, Pending::BrowserLaunch(plan.id));
        cx.request(AppRequest::Confirm(Box::new(d)));
    }

    /// `browser.*` (Q10), from anywhere.
    fn browser_command(&mut self, cmd: browser::BrowserCmd, cx: &mut ToolCx) {
        use browser::BrowserCmd as B;
        // The refused-hosts list is the panel's own (no engine needed).
        match cmd {
            B::RefusedHosts | B::SortRefused | B::AddRefused(_) | B::Show => {
                return self.refused_command(cmd, cx);
            }
            B::Launch | B::Close | B::ResetProfile => {}
        }
        let Some(engine) = cx.engine().cloned() else {
            cx.toast("The engine is still starting", ToastLevel::Info);
            return;
        };
        match cmd {
            B::Launch if self.browser.running() => {
                cx.toast("HEXE's browser is already open", ToastLevel::Info);
            }
            B::Launch => {
                self.browser.planning = true;
                engine.browser_plan();
                cx.toast("Preparing HEXE's browser…", ToastLevel::Info);
            }
            B::Close if self.browser.running() => {
                engine.browser_close();
                cx.toast("Closing HEXE's browser…", ToastLevel::Info);
            }
            B::Close => cx.toast("HEXE's browser is not open", ToastLevel::Info),
            B::ResetProfile if self.browser.running() => {
                cx.toast("Close HEXE's browser first", ToastLevel::Info);
            }
            B::ResetProfile => {
                let d = browser::reset_dialog();
                self.questions.ask(&d, Pending::BrowserReset);
                cx.request(AppRequest::Confirm(Box::new(d)));
            }
            B::Show | B::RefusedHosts | B::SortRefused | B::AddRefused(_) => {}
        }
    }

    /// The refused-hosts list's commands (Q10 item 8).
    fn refused_command(&mut self, cmd: browser::BrowserCmd, cx: &mut ToolCx) {
        use browser::BrowserCmd as B;
        match cmd {
            B::RefusedHosts => match self.browser.refused_menu() {
                Some(rows) => cx.request(AppRequest::OpenMenu(rows)),
                None => cx.toast("HEXE's browser is not open", ToastLevel::Info),
            },
            B::SortRefused => {
                self.browser.sort = match self.browser.sort {
                    browser::RefusedSort::Count => browser::RefusedSort::Name,
                    browser::RefusedSort::Name => browser::RefusedSort::Count,
                };
                if let Some(rows) = self.browser.refused_menu() {
                    cx.request(AppRequest::OpenMenu(rows));
                }
            }
            // Through Target's scope path (first include asks; undo).
            B::AddRefused(i) => match self.browser.refused_to_add(i) {
                Ok(host) => cx.request(AppRequest::IncludeHost(host)),
                Err(why) => cx.toast(why, ToastLevel::Info),
            },
            B::Show | B::Launch | B::Close | B::ResetProfile => {}
        }
    }

    /// Carries out a confirmed dialog.
    fn answered(&mut self, what: Pending, port: Option<&dyn JobsPort>, cx: &mut ToolCx) {
        match what {
            Pending::Run(_) | Pending::RunForm(_) => {
                let mut request = match what {
                    Pending::RunForm(ask) => ask.request,
                    Pending::Run(request) => *request,
                    _ => return,
                };
                if request.meta.scope.decision == Decision::NeedsConfirmation {
                    request.meta.scope.overridden =
                        Some(ScopeOverride::now("confirmed in the run dialog"));
                }
                match port {
                    Some(port) => {
                        let sent = Box::new(request.clone());
                        self.waits.submit = Some((port.submit(request), sent));
                        self.form = None;
                    }
                    None => cx.toast("The engine is still starting", ToastLevel::Info),
                }
            }
            Pending::Cancel(id) => match port.map(|p| p.cancel(id)) {
                Some(Ok(true)) => cx.toast(format!("Cancelling job {id}…"), ToastLevel::Info),
                Some(Ok(false)) => cx.toast(format!("Job {id} already ended"), ToastLevel::Info),
                Some(Err(e)) => cx.toast(format!("Not cancelled · {e}"), ToastLevel::Error),
                None => {}
            },
            Pending::BrowserLaunch(plan) => {
                if let Some(e) = cx.engine() {
                    e.browser_launch(plan);
                }
            }
            Pending::BrowserReset => {
                if let Some(e) = cx.engine() {
                    e.browser_reset_profile();
                }
            }
            // BX-E: allowed; the plan is made again with them (a new
            // plan replaces the waiting one and closes its listener).
            Pending::BrowserExtAsk(plan) => {
                if let Some(e) = cx.engine() {
                    e.browser_ext_allow_and_plan(
                        plan.waiting
                            .iter()
                            .map(|v| (v.name.clone(), v.fingerprint.clone()))
                            .collect(),
                    );
                }
            }
        }
    }
}
