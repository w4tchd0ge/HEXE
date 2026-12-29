//! Ritual (F2 send-to, F3–F5 UI, P10 outline): tabs of attack
//! configurations. An attack is an **outline** (its points, how it runs;
//! once it runs, the kinds of answer it got) beside what the outline's
//! selected row shows.
//!
//! # Layout
//!
//! ```text
//! left bar ([`page`])     │ Ritual ▾  http 127.0.0.1:18147
//!  ← Places               │ ─ Template · 2 ¤ ────────┬─ Point 1 · user ──────
//!  ‹ 1 of 3 ›  POST /log… │ POST /api/login HTTP/1.1 │ Place     JSON · line 7
//!                         │ …                        │ Encode    ‹ JSON ›
//!  Points                 │ {"user":"admin",         │
//! ▸ 1 user        3 items │  "pass":"x"}             │ Payloads  ‹ Simple list ›
//!   2 pass       40 lines │                          │           alice
//!  Run                    │                          │           + Add item …
//!   Attack   Combinations │                          │ Then      + ‹ Add prefix ›
//!  ▶ Start   120 requests │                          │ Goes in as  "alice" → …
//! ```
//!
//! While it runs the outline lists the kinds of answer ([`Pick`]) and the
//! panes are the rows of one of them, its request and its response. Where
//! the left bar is not drawn the outline is a block over the panes, and one
//! setup pane (one message) shows at a time.
//!
//! # State
//!
//! A tab owns its template [`Editor`] (with insertion points drawn as
//! [`OverlayKind::Insertion`] overlays), the validated
//! [`InsertionPoints`], an [`AttackSetup`] (payload sets, processing,
//! options, grep) and, once started, the attack's [`Results`]. Points
//! follow template edits the way overlays do: the edit is recovered by
//! diffing the bytes before and after, every point is shifted with the
//! editor's own rule, and a point whose bytes are gone is dropped (with a
//! toast) rather than left pointing at the wrong bytes.
//!
//! # Attacks
//!
//! Nothing is ever sent implicitly (rule 9): Send to Ritual only opens a
//! preloaded tab (its selection becomes a point). `Start attack` builds a
//! core [`AttackConfig`] and calls [`EngineHandle::ritual_start`]
//! (`crate::engine::EngineHandle`); the engine checks scope first. Out of
//! scope opens a confirmation naming the exact `scheme://host:port`, with
//! Cancel selected, no Start chord or letter answering it and a 1 s input
//! grace (a double tap of Start never skips it); excluded hosts are
//! refused with an error toast. Starting a tab that has results asks to
//! replace them first.
//! Progress returns as [`EngineNotice::Ritual`] batches; attacks keep
//! running while other tools are shown, and quitting asks first while any
//! runs ([`Modal::held`](crate::tools::Modal::held)).
//!
//! # Rendering
//!
//! Pure: [`render`] reads state and records hit regions and layout notes
//! (editor geometry, list row areas) that come back through
//! [`ToolView::on_layout`].

pub mod actions;
mod form;
#[cfg(test)]
mod oracle_tests;
mod page;
#[cfg(test)]
pub(crate) mod qc3_tests;
mod render;
mod results;
#[cfg(test)]
mod sc7_tests;
pub(crate) mod setup;
#[cfg(test)]
mod task_tests;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod tree;
#[cfg(test)]
mod tree_tests;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use hexe_core::history::HistoryId;
use hexe_core::http::{HttpMessage, Span};
use hexe_core::insertion::{
    DiscoverOptions, Encoding, InsertionPoint, InsertionPoints, DEFAULT_URL_ENCODE_CHARS,
};
use hexe_core::net::Target;
use hexe_core::ritual::{AttackConfig, AttackEnd, AttackProgress, ProcessingRule, RecipeRule};

use self::actions::{RitualCmd, RitualView, Section};
use self::form::{Activation, Field, Form, FormState, Row};
use self::page::Page;
use self::results::Results;
use self::setup::{AttackSetup, FileCheck, RuleKind, SetKind, ATTACK_TYPES};
use super::layout::{LayoutTree, Node, SplitNode};
use super::proxy::columns::{clean, fit};
use super::recast::input::{parse_target, target_label, InputOutcome, LineInput};
use super::{
    handle_pane_navigation, AppRequest, FocusedEditor, Handled, Hint, PaneSet, PaneSpec, Split,
    SplitPct, ToolCx, ToolId, ToolView,
};
use crate::action::{Action, MouseAt};
use crate::config::EditorContext;
use crate::dialog::{Dialog, DialogId, Questions};
use crate::editor::{
    shift_span, Editor, EditorOptions, EditorOutcome, EditorView, Overlay, OverlayKind,
};
use crate::engine::{
    oracle_warn, EngineNotice, OastHealth, OracleBlock, RequestId, RitualUpdate, RitualWorked,
};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::{Context, Mods};
use crate::menu::{self, Entry, Item, Menu, MenuTarget};
use crate::scry::marks::{ScryRow, Slot, Toggle};
use crate::toast::ToastLevel;
use crate::tools::peek::MsgView;
use crate::tools::tab::TabId;
use crate::ui::roles::message::find::{Find, Subject as FindSubject};
use crate::ui::roles::message::{Kind, Pane};

/// Setup: the template editor.
const TEMPLATE: usize = 0;
/// Setup: the form of the outline's selected row.
const FORM: usize = 1;
/// Results: the table.
const TABLE: usize = 0;
/// Results: the request viewer.
const REQUEST: usize = 1;
/// Results: the response viewer.
const RESPONSE: usize = 2;

/// Layout-note slots (editors use their pane index in the view).
const SLOT_TEMPLATE: usize = 0;
const SLOT_REQUEST: usize = 1;
const SLOT_RESPONSE: usize = 2;
/// The rows of the shown form or of the results table.
const SLOT_ROWS: usize = 10;
/// One results viewer is shown at a time (the switch is drawn).
const SLOT_ONE: usize = 11;

/// Bytes of a response whose lines are compared with the baseline's on the
/// UI thread; a longer one goes to a blocking thread.
const INLINE_DIFF: usize = 32 * 1024;
/// How often the baseline's record is asked for before giving up.
const BASE_TRIES: u8 = 3;
/// Payloads and bytes the preview line (`Goes in as`) is made of.
const PREVIEW_ITEMS: usize = 3;
const PREVIEW_BYTES: usize = 1024;

/// Toasts stay within 44 cells (shell spec section 5).
const TOAST_CELLS: u16 = 44;
/// Toast for typing, a paste or Edit target with no attack: nothing is
/// created without the create action.
const EMPTY: &str = "Ritual is empty · {ritual.tab_new} new attack";

/// How often deferred editor re-highlighting is checked while pending.
const TICK_EVERY: Duration = Duration::from_millis(100);

/// Wait before loading a result's history row again when it was not
/// written yet, and how often to try.
const RELOAD_AFTER: Duration = Duration::from_millis(300);
const RELOAD_TRIES: u8 = 10;

const HINT_START: Hint = Hint::new(Action::Ritual(RitualCmd::Start), "start");
const HINT_ADD: Hint = Hint::new(Action::Ritual(RitualCmd::AddPoint), "add point");
const HINT_VIEW: Hint = Hint::with_key(Action::Ritual(RitualCmd::ViewNext), "view", "ctrl+shift+.");
const HINT_NEW: Hint = Hint::new(Action::Ritual(RitualCmd::TabNew), "new tab");
const HINT_SORT: Hint = Hint::new(Action::Ritual(RitualCmd::SortNext), "sort");
const HINT_RECAST: Hint = Hint::new(Action::SendToRecast, "Recast");
const HINT_INTERACTIONS: Hint =
    Hint::new(Action::Ritual(RitualCmd::ShowInteractions), "interactions");
// QC3 review U1: they outrank the palette hint, so at 80 columns the pinned
// `^P palette` gives way before them.
const HINT_BASELINE: Hint =
    Hint::new(Action::Ritual(RitualCmd::CompareBaseline), "vs baseline").over_palette();
const HINT_OUTLIER: Hint =
    Hint::new(Action::Ritual(RitualCmd::OutlierNext), "outlier").over_palette();
const HINT_MARK: Hint = Hint::new(Action::Ritual(RitualCmd::Mark), "mark/unmark");
const HINT_COMPARE: Hint = Hint::new(
    Action::ScryOverlay(crate::scry::ScryOverlayCmd::Compare),
    "compare",
);

const HINT_OPEN: Hint = Hint::new(Action::Confirm, "open");
const HINT_OUTLINE: Hint = Hint::new(Action::Ritual(RitualCmd::Outline), "outline");

const TEMPLATE_HINTS: &[Hint] = &[HINT_ADD, HINT_START, HINT_VIEW, HINT_NEW];
const FORM_HINTS: &[Hint] = &[HINT_START, HINT_VIEW, HINT_NEW];
/// The keys are on the outline.
const OUTLINE_HINTS: &[Hint] = &[HINT_OPEN, HINT_START, HINT_ADD, HINT_NEW];
const OUTLINE_LIVE_HINTS: &[Hint] = &[HINT_OPEN, HINT_ADD, HINT_NEW];
const OUTLINE_RUN_HINTS: &[Hint] = &[HINT_OPEN, HINT_OUTLIER, HINT_VIEW, HINT_OUTLINE];
/// The Results view with neither a baseline nor outliers.
const RESULTS_HINTS: &[Hint] = &[HINT_SORT, HINT_RECAST, HINT_VIEW];
/// The Results view of a run with a baseline and outliers (QC3 review U1):
/// the outlier step and the baseline compare lead, ahead of view and Recast.
const RESULTS_BOTH_HINTS: &[Hint] = &[
    HINT_OUTLIER,
    HINT_BASELINE,
    HINT_SORT,
    HINT_RECAST,
    HINT_VIEW,
];
/// A run with a baseline and no outliers.
const RESULTS_BASE_HINTS: &[Hint] = &[HINT_BASELINE, HINT_SORT, HINT_RECAST, HINT_VIEW];
/// A run with outliers and no baseline.
const RESULTS_ODD_HINTS: &[Hint] = &[HINT_OUTLIER, HINT_SORT, HINT_RECAST, HINT_VIEW];
/// The Results table with rows marked for Scry (QC3).
const RESULTS_MARKED_HINTS: &[Hint] = &[HINT_COMPARE, HINT_MARK, HINT_SORT, HINT_RECAST];
/// The Results table of an Oracle attack when the selected row has
/// hits (`ritual.md` §9.1, K6 review request 1).
const RESULTS_HITS_HINTS: &[Hint] = &[HINT_INTERACTIONS, HINT_SORT, HINT_RECAST, HINT_VIEW];
/// While an attack is live each pane keeps its hints, minus Start
/// (`ritual.md` §9.1; pause and cancel are on the view strip).
const TEMPLATE_LIVE_HINTS: &[Hint] = &[HINT_ADD, HINT_VIEW, HINT_NEW];
const FORM_LIVE_HINTS: &[Hint] = &[HINT_VIEW, HINT_NEW];
const NO_TAB_HINTS: &[Hint] = &[HINT_NEW];
const INPUT_HINTS: &[Hint] = &[Hint::new(Action::Cancel, "cancel")];

const SETUP_PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Template",
        context: Context::Editor,
        empty: &[
            "No attack yet",
            "{ritual.send_to} on any message sends it here",
            "The selection becomes a point",
        ],
        hints: TEMPLATE_HINTS,
    },
    PaneSpec {
        title: "Settings",
        context: Context::List,
        empty: &["No attack yet", "{ritual.tab_new} opens a blank tab"],
        hints: FORM_HINTS,
    },
];

const RESULTS_PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Results",
        context: Context::List,
        empty: &[
            "No results yet",
            "Each payload's status, length and time appear here",
        ],
        hints: RESULTS_HINTS,
    },
    PaneSpec {
        title: "Request",
        context: Context::Editor,
        empty: &["Select a result"],
        hints: RESULTS_HINTS,
    },
    PaneSpec {
        title: "Response",
        context: Context::Editor,
        empty: &["Select a result"],
        hints: RESULTS_HINTS,
    },
];

/// Where an attack is, as the tab knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttackState {
    /// Never started.
    Idle,
    /// The engine is preparing it.
    Starting(RequestId),
    /// Out of scope: the confirmation is open (or queued).
    Confirming(RequestId),
    /// Sending.
    Running {
        /// The engine's id.
        id: RequestId,
        /// Requests in the plan.
        total: u64,
        /// Latest counters.
        progress: AttackProgress,
        /// No new requests start.
        paused: bool,
        /// The attack paused itself: the proxy refused the login.
        login_refused: bool,
        /// The refused request may have reached the target, and Resume
        /// sends it once more.
        may_have_arrived: bool,
    },
    /// Over.
    Ended {
        /// Why.
        end: AttackEnd,
        /// Final counters.
        progress: AttackProgress,
    },
    /// Not started, and why.
    Rejected(String),
}

impl AttackState {
    /// The engine id while the engine knows the attack.
    fn id(&self) -> Option<RequestId> {
        match self {
            Self::Starting(id) | Self::Confirming(id) => Some(*id),
            Self::Running { id, .. } => Some(*id),
            _ => None,
        }
    }

    /// True while requests are (or are about to be) sent.
    pub fn is_live(&self) -> bool {
        matches!(
            self,
            Self::Starting(_) | Self::Confirming(_) | Self::Running { .. }
        )
    }
}

/// Whether Oracle payloads can be used (K6), from the engine's
/// Oracle health; every tab keeps a copy for its forms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OracleAvail {
    /// Why they cannot (off, no consent, starting, stopped, no client).
    pub block: Option<OracleBlock>,
    /// A caveat that does not block (server unreachable).
    pub warn: Option<String>,
}

impl OracleAvail {
    fn of(health: &OastHealth) -> Self {
        Self {
            block: OracleBlock::of(health),
            warn: oracle_warn(health),
        }
    }
}

impl Default for OracleAvail {
    fn default() -> Self {
        Self::of(&OastHealth::Off)
    }
}

/// One Ritual tab.
#[derive(Debug)]
pub struct Tab {
    /// Display number (`Ritual #3`); never reused.
    id: u32,
    /// The user's name for the tab.
    name: Option<String>,
    /// Where requests go.
    target: Option<Target>,
    /// The request template (editable; points drawn as overlays).
    template: Editor,
    /// The template's bottom bar (the message role's find and replace; a
    /// replace is an edit the points follow like any other).
    find: Find,
    /// Validated insertion points in the template.
    points: InsertionPoints,
    /// The points before the reveal's last *Add point to Ritual* replaced
    /// a carrier (SC7 §5: one undo step); cleared by any other change.
    points_undo: Option<Vec<InsertionPoint>>,
    /// The outline row whose form is shown.
    section: Section,
    /// What the shown point's first payloads go in as.
    preview: String,
    /// The last problem with a point (overlap, stale point), shown in the
    /// form until the next change.
    pos_error: Option<String>,
    /// BX5: where HEXE's browser got the template (`browser form (POST
    /// multipart)`), named in the Template pane's title.
    from_browser: Option<String>,
    /// Payload sets, options, grep.
    setup: AttackSetup,
    /// The payload set of the shown point.
    set: usize,
    /// Kind `+ Add rule` adds.
    rule_kind: RuleKind,
    /// The library names the open `Saved recipe` menu listed, by row
    /// (TX-T9).
    recipe_rows: Vec<String>,
    /// The library read a `Saved recipe` field asked for, in flight.
    recipe_ask: Option<RequestId>,
    /// The library list as read when the field opened (`None`: no list,
    /// the name is checked when the attack starts).
    recipe_list: Option<Vec<hexe_core::recipe::ShelfRecipe>>,
    /// Where the tab is: the setup, or the run.
    view: RitualView,
    /// Form state: a point, the options, the attack, the checks
    /// ([`Tab::form_index`]).
    forms: [FormState; 4],
    /// When the run started, and how long it took once over.
    started: Option<Instant>,
    took: Option<Duration>,
    /// Requests the running attack may send at once (the options can be
    /// edited meanwhile).
    limit: usize,
    /// The attack.
    attack: AttackState,
    /// Its results.
    results: Results,
    /// The selected result's request (the message role's pane).
    request: Pane,
    /// The selected result's response.
    response: Pane,
    /// History row being loaded for the viewers, and the request id.
    loading: Option<(RequestId, HistoryId)>,
    /// History row the viewers show.
    shown: Option<HistoryId>,
    /// Where that row's request actually went (its record's scheme, host
    /// and port; QA-2416): Send to Recast and the copies use it, not the
    /// tab's target, which may have been edited since the run.
    shown_target: Option<Target>,
    /// Why the viewers are empty (`No response`, a load error).
    viewer_note: Option<String>,
    /// The row the viewers were last loaded for (baseline, number).
    viewed: Option<(bool, u64)>,
    /// Loads of the selected row that found nothing yet (results are
    /// written to history in batches, so a fresh row can be a moment
    /// behind its result).
    load_tries: u8,
    /// Editor geometry of the last frame: template, request, response.
    views: [Option<EditorView>; 3],
    /// The baseline's response, never drawn: the shown response's lines
    /// are compared with it ([`Ritual::pump`]).
    base: Pane,
    /// The record it holds, the request for it, and how often it was asked.
    base_id: Option<HistoryId>,
    base_ask: Option<RequestId>,
    base_tries: u8,
    /// What the line marks were made from: the response shown and how.
    marks_of: Option<(HistoryId, MsgView, bool)>,
    /// The line comparison under way.
    marks_ask: Option<RequestId>,
    /// Whether Oracle payloads can be used now.
    oracle: OracleAvail,
    /// The saved Cast this tab runs (QC1): its toasts and scope question
    /// name it.
    quick_cast: Option<String>,
    /// The toast of the open form field's last refused value (CQ-7),
    /// taken away once a valid value is entered or the field closes.
    field_error: Option<String>,
    /// The view Start was last pressed in (CQ-4: where `Add to scope`
    /// on the out-of-scope question takes the user back to).
    started_from: RitualView,
    /// UX-01-04: a Start whose old results are cleared only once the
    /// attack really starts (every confirm answered yes); a declined or
    /// refused start keeps them.
    reset_on_start: bool,
    /// The grep-match patterns of the attack being started: its results
    /// keep them, whatever Checks says later.
    sent_checks: Vec<String>,
    /// Send to Recast asked for this row before its record loaded (QC3):
    /// the record's arrival finishes it.
    pivot: Option<HistoryId>,
}

/// How Ritual shows its editors (wrapped, status in the border).
fn host_options(read_only: bool) -> EditorOptions {
    EditorOptions {
        read_only,
        wrap: true,
        show_status: false,
        // Only the template has points.
        mark_empty_points: !read_only,
        ..EditorOptions::default()
    }
}

impl Tab {
    /// Clears the results and the viewers for a new attack (UX-01-04: run
    /// when it starts, not when Start is pressed).
    fn reset_results(&mut self) {
        self.reset_on_start = false;
        self.results.clear();
        let oracle = self.setup.uses_oracle(self.points.len());
        self.results.set_oracle(oracle);
        self.shown = None;
        self.shown_target = None;
        self.loading = None;
        self.pivot = None;
        self.viewer_note = None;
        self.viewed = None;
        self.request.set_message(&HttpMessage::request(Vec::new()));
        self.response
            .set_message(&HttpMessage::response(Vec::new()));
        self.response.editor_mut().set_line_marks(None);
        self.base = Pane::new(Kind::Http, host_options(true));
        self.base_id = None;
        self.base_ask = None;
        self.base_tries = 0;
        self.marks_of = None;
        self.marks_ask = None;
        self.took = None;
    }

    fn new(id: u32, request: HttpMessage, target: Option<Target>) -> Self {
        Self {
            from_browser: None,
            id,
            name: None,
            target,
            template: Editor::new(request).with_options(host_options(false)),
            find: Find::default(),
            points: InsertionPoints::empty(),
            points_undo: None,
            section: Section::Point(0),
            preview: String::new(),
            pos_error: None,
            setup: AttackSetup::default(),
            set: 0,
            rule_kind: RuleKind::Prefix,
            recipe_rows: Vec::new(),
            recipe_ask: None,
            recipe_list: None,
            view: RitualView::Positions,
            forms: std::array::from_fn(|_| FormState::default()),
            started: None,
            took: None,
            limit: 0,
            base: Pane::new(Kind::Http, host_options(true)),
            base_id: None,
            base_ask: None,
            base_tries: 0,
            marks_of: None,
            marks_ask: None,
            attack: AttackState::Idle,
            results: Results::default(),
            request: Pane::new(Kind::Http, host_options(true)),
            response: Pane::new(Kind::Http, host_options(true)),
            loading: None,
            shown: None,
            shown_target: None,
            viewer_note: None,
            viewed: None,
            load_tries: 0,
            views: [None, None, None],
            oracle: OracleAvail::default(),
            quick_cast: None,
            field_error: None,
            started_from: RitualView::Positions,
            reset_on_start: false,
            sent_checks: Vec::new(),
            pivot: None,
        }
    }

    /// `POST /login`, or the user's name.
    fn title(&self) -> String {
        if let Some(n) = &self.name {
            return clean(n);
        }
        let msg = self.template.message();
        let line = msg
            .request_line()
            .map(|l| {
                let method = msg.span_text(l.method).into_owned();
                // The label is the method and path (its doc: `POST /login`);
                // the query lives in the template and the request message, so
                // the rail's identity does not read as the request line the
                // message switch shows (the_message_switch_shows_the_other_side).
                let target = l.target.map(|s| {
                    let full = msg.span_text(s).into_owned();
                    match full.split_once('?') {
                        Some((path, _)) => path.to_owned(),
                        None => full,
                    }
                });
                format!("{} {}", method, target.unwrap_or_default())
            })
            .unwrap_or_default();
        let line = clean(line.trim());
        if line.is_empty() {
            "New attack".to_owned()
        } else {
            line
        }
    }

    /// Redraws the point overlays from the points (the shown point stands
    /// out from the others) and keeps the shown form and its set valid.
    fn sync_overlays(&mut self) {
        let last = self.points.len().saturating_sub(1);
        if let Section::Point(i) = self.section {
            self.section = Section::Point(i.min(last));
        }
        let shown = match self.section {
            Section::Point(i) => Some(i),
            _ => None,
        };
        let overlays = self
            .points
            .iter()
            .enumerate()
            .map(|(i, p)| Overlay {
                span: p.span,
                kind: if shown.is_none_or(|s| s == i) {
                    OverlayKind::Insertion
                } else {
                    OverlayKind::Candidate {
                        hot: false,
                        marked: false,
                    }
                },
            })
            .collect();
        self.template.set_overlays(overlays);
        self.setup.ensure_sets(self.points.len());
        self.sync_set();
    }

    /// The grep-match patterns the table's columns and picks are about:
    /// those the shown run was started with, else the ones set up.
    fn checks(&self) -> Vec<&str> {
        match self.results.checks() {
            Some(c) => c.iter().map(String::as_str).collect(),
            None => {
                let rules = self.setup.grep_match.iter();
                rules.map(|m| m.pattern.as_str()).collect()
            }
        }
    }

    /// The points were `before` (in the same template): every point that is
    /// still there takes its payload set along. A new one gets the set of a
    /// point that went, then the next spare one.
    fn carry_sets(&mut self, before: &[InsertionPoint]) {
        // One set for all points: nothing to carry.
        if self.setup.sets_needed(2) < 2 {
            return;
        }
        let n = self.points.len();
        self.setup.ensure_sets(before.len().max(n));
        let mut old: Vec<Option<setup::SetSetup>> = std::mem::take(&mut self.setup.sets)
            .into_iter()
            .map(Some)
            .collect();
        let kept: Vec<Option<setup::SetSetup>> = self
            .points
            .iter()
            .map(|p| {
                let at = before.iter().position(|b| b.span == p.span)?;
                old.get_mut(at)?.take()
            })
            .collect();
        let mut spare = old.into_iter().flatten();
        let mut sets: Vec<setup::SetSetup> = kept
            .into_iter()
            .map(|s| s.or_else(|| spare.next()).unwrap_or_default())
            .collect();
        sets.extend(spare);
        self.setup.sets = sets;
        self.setup.ensure_sets(n);
    }

    /// The payload set the shown point uses: its own, or the shared one.
    fn sync_set(&mut self) {
        let need = self.setup.sets_needed(self.points.len());
        self.set = match self.section {
            Section::Point(i) if need > 1 => i.min(need - 1),
            _ => 0,
        };
    }

    /// The point whose form is shown (the first one under another form).
    fn point(&self) -> usize {
        match self.section {
            Section::Point(i) => i,
            _ => 0,
        }
    }

    /// Shows point `i`'s form.
    fn select_point(&mut self, i: usize) {
        if self.section != Section::Point(i) {
            if let Some(f) = self.forms.first_mut() {
                *f = FormState::default();
            }
        }
        self.section = Section::Point(i);
        self.sync_overlays();
    }

    /// A point was inserted at `i`: the points after it keep their payload
    /// sets, the new one takes the spare set.
    fn point_added(&mut self, i: usize) {
        let n = self.points.len();
        self.setup.ensure_sets(n);
        if n > 1 && self.setup.sets_needed(n) > 1 {
            if let Some(part) = self.setup.sets.get_mut(i..n) {
                part.rotate_right(1);
            }
        }
    }

    /// Point `i` is gone: its payload set goes behind those in use (it
    /// comes back with the next point), the others stay with their points.
    fn point_removed(&mut self, i: usize) {
        let n = self.points.len() + 1;
        if n > 1 && self.setup.sets_needed(n) > 1 {
            if let Some(part) = self.setup.sets.get_mut(i..n) {
                part.rotate_left(1);
            }
        }
    }

    /// What the shown point's first payloads go in as, after the rules and
    /// the point's encoding (`"alice" → "bob"`); empty where that is not
    /// known without sending (files, generators, plugin rules).
    fn refresh_preview(&mut self) {
        self.preview = self.preview_text().unwrap_or_default();
    }

    fn preview_text(&self) -> Option<String> {
        use hexe_core::ritual::{Processed, Processor};
        let Section::Point(i) = self.section else {
            return None;
        };
        let p = self.points.get(i)?;
        let set = self.setup.sets.get(self.set)?;
        if set.kind != SetKind::SimpleList || set.items.is_empty() {
            return None;
        }
        let known = |r: &ProcessingRule| {
            !matches!(r, ProcessingRule::Extension(_) | ProcessingRule::Recipe(_))
        };
        if !set.rules.iter().all(known) {
            return None;
        }
        let rules = Processor::new(&set.rules).ok()?;
        let mut out = Vec::new();
        for item in set.items.iter().take(PREVIEW_ITEMS) {
            let item = item
                .get(..item.len().min(PREVIEW_BYTES))
                .unwrap_or_default();
            out.push(match rules.process(item, &p.base_value) {
                Ok(Processed::Use(v)) => {
                    let v = p.encode(&v);
                    let text = String::from_utf8_lossy(v.get(..v.len().min(PREVIEW_BYTES))?);
                    format!("\"{}\"", clean(&text.chars().take(48).collect::<String>()))
                }
                Ok(Processed::Skip) => "(skipped)".to_owned(),
                Err(_) => return None,
            });
        }
        if set.items.len() > PREVIEW_ITEMS {
            out.push("…".to_owned());
        }
        Some(out.join(" → "))
    }

    /// Re-anchors the points after the template changed from `before`
    /// (one edit, recovered by diffing); returns how many were dropped.
    fn follow_edit(&mut self, before: &HttpMessage) -> usize {
        self.points_undo = None;
        let after = self.template.message().clone();
        let (old, new_len) = diff(before.as_bytes(), after.as_bytes());
        let mut kept = Vec::with_capacity(self.points.len());
        let mut dropped = 0;
        let mut gone = Vec::new();
        for (i, p) in self.points.iter().enumerate() {
            let was_empty = p.span.is_empty();
            let s = shift_span(p.span, old, new_len);
            let s = if was_empty { Span::empty(s.start) } else { s };
            if !was_empty && s.is_empty() {
                dropped += 1;
                gone.push(i);
                continue;
            }
            match InsertionPoint::new(
                &after,
                s,
                p.context.clone(),
                p.name.clone(),
                p.encoding.clone(),
            ) {
                Ok(np) => kept.push(np),
                Err(_) => {
                    dropped += 1;
                    gone.push(i);
                }
            }
        }
        // The points left keep their payload sets.
        let n = self.points.len();
        if self.setup.sets_needed(n) > 1 {
            for (k, i) in gone.into_iter().enumerate() {
                if let Some(part) = self.setup.sets.get_mut(i - k..n) {
                    part.rotate_left(1);
                }
            }
        }
        self.points = match InsertionPoints::new(&after, kept.clone()) {
            Ok(set) => set,
            // Two points collapsed onto one offset: keep the valid prefix.
            Err(_) => {
                let mut set = InsertionPoints::empty();
                for p in kept {
                    if set.insert(&after, p).is_err() {
                        dropped += 1;
                    }
                }
                set
            }
        };
        self.sync_overlays();
        dropped
    }

    /// The shown form's place in [`Self::forms`].
    fn form_index(&self) -> usize {
        match self.section {
            Section::Point(_) => 0,
            Section::Options => 1,
            Section::Attack => 2,
            Section::Checks => 3,
        }
    }

    /// Form state of the shown form (none while the run is shown).
    fn form_state(&mut self) -> Option<&mut FormState> {
        if self.view == RitualView::Results {
            return None;
        }
        let i = self.form_index();
        self.forms.get_mut(i)
    }

    /// The open field of the shown form.
    fn form_edit(&self) -> Option<&(Field, LineInput)> {
        if self.view == RitualView::Results {
            return None;
        }
        self.forms.get(self.form_index())?.edit.as_ref()
    }

    /// The rows of the shown form.
    fn rows(&self) -> Vec<Row> {
        if self.view == RitualView::Results {
            return Vec::new();
        }
        let cx = form::Ctx {
            points: &self.points,
            template: self.template.message().as_bytes(),
            point: self.point(),
            set: self.set,
            preview: &self.preview,
            error: self.pos_error.as_deref(),
            rule_kind: self.rule_kind,
            oracle_block: self.oracle.block.as_ref(),
            oracle_warn: self.oracle.warn.as_deref(),
        };
        match self.section {
            Section::Point(_) => form::payload_rows(&self.setup, cx),
            Section::Attack => form::attack_rows(&self.setup, cx),
            Section::Checks => form::check_rows(&self.setup),
            Section::Options => form::option_rows(&self.setup),
        }
    }

    fn form(&mut self) -> Form<'_> {
        Form {
            setup: &mut self.setup,
            set: &mut self.set,
            rule_kind: &mut self.rule_kind,
            points: self.points.len(),
        }
    }

    /// Marks the shown response's lines that the baseline's response does
    /// not have (`▎`), in the same view of both.
    fn compare_lines(&mut self, engine: Option<&crate::engine::EngineHandle>) {
        let base = self.results.baseline_row().and_then(|b| b.history_id);
        let of = self
            .shown
            .filter(|id| self.view == RitualView::Results && base.is_some_and(|b| b != *id))
            .filter(|_| self.response.view() == MsgView::Raw)
            .map(|id| (id, self.response.view(), self.response.decoded()));
        let Some(of) = of else {
            // Both, always: a late answer belongs to a response not shown now.
            let had = (self.marks_of.take(), self.marks_ask.take());
            if had != (None, None) {
                self.response.editor_mut().set_line_marks(None);
            }
            return;
        };
        if self.base_id != base {
            if let (Some(e), Some(id), None) = (engine, base, self.base_ask) {
                if self.base_tries < BASE_TRIES {
                    self.base_tries += 1;
                    self.base_ask = Some(e.load_history(id));
                }
            }
            return;
        }
        if self.marks_of == Some(of) {
            return;
        }
        self.marks_of = Some(of);
        self.marks_ask = None;
        self.base.keep_view_of(&self.response);
        self.response.editor_mut().set_line_marks(None);
        let old = self.base.editor().message().clone();
        let new = self.response.editor().message().clone();
        if old.is_empty() || new.is_empty() {
            return;
        }
        let lines = move || hexe_core::recast::marks::changed_lines(old.as_bytes(), new.as_bytes());
        let small = self
            .response
            .editor()
            .message()
            .len()
            .max(self.base.editor().message().len())
            <= INLINE_DIFF;
        match engine {
            Some(e) if !small => {
                self.marks_ask = Some(e.ritual_work(move || RitualWorked::Lines(lines())));
            }
            _ => {
                let marks = lines().map(std::sync::Arc::new);
                self.response.editor_mut().set_line_marks(marks);
            }
        }
    }

    /// The attack configuration, or why it cannot start.
    fn config(&self) -> Result<AttackConfig, String> {
        let Some(target) = self.target.clone() else {
            return Err("Set the target first".to_owned());
        };
        if self.points.is_empty() {
            return Err("Add a point first".to_owned());
        }
        let n = self.points.len();
        for (i, s) in self.setup.used_sets(n).iter().enumerate() {
            if let Some(p) = s.problem() {
                return Err(format!("Set {}: {p}", i + 1));
            }
            if matches!(s.file, FileCheck::Checking(_)) {
                return Err("Still checking the wordlist".to_owned());
            }
            if s.kind == SetKind::Oracle {
                if let Some(why) = &self.oracle.block {
                    return Err(format!("Set {}: {}", i + 1, why.reason()));
                }
            }
        }
        let sets = self
            .setup
            .used_sets(n)
            .iter()
            .map(setup::SetSetup::config)
            .collect();
        let mut config = AttackConfig::new(
            target,
            self.template.message().clone(),
            self.points.clone(),
            self.setup.attack_type,
            sets,
        );
        config.grep_match = self.setup.grep_match.clone();
        config.grep_extract = self.setup.grep_extract.clone();
        config.grep_body_only = self.setup.grep_body_only;
        config.options = self.setup.options();
        config.oracle_note = Some(format!("Ritual #{}", self.id));
        Ok(config)
    }

    /// What blocks Oracle payloads when `error` (from
    /// [`Tab::config`]) is that refusal.
    fn oracle_refusal(&self, error: &str) -> Option<&OracleBlock> {
        self.oracle
            .block
            .as_ref()
            .filter(|b| error.starts_with("Set ") && error.ends_with(&b.reason()))
    }

    /// The Oracle payload of the result shown at view position
    /// `pos`: when a request carries several (two Oracle sets), the
    /// first that has hits, else the first (`ritual.md` §8.1 fold 5).
    fn payload_at(&self, pos: usize) -> Option<hexe_core::oast::PayloadId> {
        let row = self.results.row(pos)?;
        row.oracle
            .iter()
            .find(|p| self.results.payload_has_hits(p))
            .or_else(|| row.oracle.first())
            .cloned()
    }

    /// The results viewer in editor slot `slot`, if it is one.
    fn pane_mut(&mut self, slot: usize) -> Option<&mut Pane> {
        match slot {
            SLOT_REQUEST => Some(&mut self.request),
            SLOT_RESPONSE => Some(&mut self.response),
            _ => None,
        }
    }

    /// What the results viewers' exchange verbs act on (the message
    /// role): the shown request as stored, where it went, its Traffic row.
    pub(crate) fn exchange(&self) -> crate::ui::roles::message::Exchange {
        crate::ui::roles::message::Exchange {
            history: self.shown,
            target: self.shown_target.clone().or_else(|| self.target.clone()),
            request: self.shown.and_then(|_| self.request.wire().cloned()),
            response: self.shown.and_then(|_| self.response.wire().cloned()),
            positions: Vec::new(),
            mark: None,
        }
    }

    fn editor_mut(&mut self, slot: usize) -> &mut Editor {
        match slot {
            SLOT_REQUEST => self.request.editor_mut(),
            SLOT_RESPONSE => self.response.editor_mut(),
            _ => &mut self.template,
        }
    }
}

/// The edit that turned `a` into `b`: the replaced span of `a` and the
/// length of its replacement (common prefix and suffix removed).
fn diff(a: &[u8], b: &[u8]) -> (Span, usize) {
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let max_suffix = a.len().min(b.len()) - prefix;
    let suffix = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take(max_suffix)
        .take_while(|(x, y)| x == y)
        .count();
    (
        Span::new(prefix, a.len() - suffix),
        b.len() - suffix - prefix,
    )
}

/// What confirming one of this tool's dialogs does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// Start the out-of-scope attack with this id.
    Confirm(RequestId),
    /// Close the tab with this display id.
    Close(u32),
    /// Start the tab with this display id again, replacing its results.
    Replace(u32),
}

/// The Ritual tool.
#[derive(Debug)]
pub struct Ritual {
    /// The last single click on a form or points row acted (UX-02-01):
    /// the double click that follows it does not act a second time.
    click_acted: bool,
    /// The panes of the setup and of the run ([`Ritual::set_of`]).
    views: [PaneSet; 2],
    /// The outline: the left bar's page, or a block over the panes.
    page: Page,
    /// Which results viewer stands where only one fits: the response.
    msg_response: bool,
    /// Only one of them fitted in the last frame.
    one_message: bool,
    /// Orders of large tables being computed, by request: the tab.
    jobs: HashMap<RequestId, u32>,
    no_tab: PaneSet,
    /// PL: Results' table share of the view (vs the request and response).
    results_split: SplitPct,
    /// PL: Results' request share of the request │ response split.
    rr_split: SplitPct,
    tabs: Vec<Tab>,
    active: usize,
    next_id: u32,
    /// The target bar while it is being edited.
    target_edit: Option<LineInput>,
    /// The tab name while it is being edited.
    rename: Option<LineInput>,
    /// Dialogs asked for and not answered yet, by dialog id.
    asked: Questions<Asked>,
    /// Rows of the shown form or table in the last frame.
    page_rows: usize,
    /// When the app timer should next run editor ticks.
    tick_due: Option<Instant>,
    /// When to load the selected result again (it was not in history yet).
    reload_due: Option<Instant>,
    /// The engine's Oracle health, as last seen.
    oast: OastHealth,
    /// Store recounts of Oracle hits asked for, by request: the tab
    /// and the generation of its results then.
    recounts: HashMap<RequestId, (u32, u64)>,
    /// Tabs to recount again once their outstanding recount is answered
    /// (a flood asked while one was running).
    recount_again: HashSet<u32>,
    /// After an attack ends, Canary hits of its last rows can still land
    /// (history is written in batches): poll at the first instant until
    /// the second (QC3).
    canary_poll: Option<(Instant, Instant)>,
}

/// How often, and for how long after an attack ends, Canary hits are
/// polled for (QC3).
const CANARY_EVERY: Duration = Duration::from_millis(500);
const CANARY_AFTER_END: Duration = Duration::from_secs(5);

/// Columns the form keeps beside the template, the `│` included: its longest
/// labelled value (`Then  URL-encode payload (rule)`, 25 cells after a
/// 13-cell label gutter) and its widest switch (`[x] Fix Content-Length per
/// payload`) stay whole where 40 % of the view is less (120 columns with the
/// page on the bar). The keep never exceeds half the body, so at 120 it is a
/// near-even split and 60/40 returns once 40 % is the wider.
const FORM_COLS: u16 = 42;

/// The setup: template │ form, 60/40 (`ritual.md` §2).
fn setup_panes() -> PaneSet {
    let split = SplitNode::cols(vec![Node::pane(TEMPLATE), Node::pane(FORM)])
        .pct(&[60, 40])
        .keep_cols(FORM, FORM_COLS);
    PaneSet::with_layout(
        SETUP_PANES,
        LayoutTree::new(Node::split(split)).with_ids(&["template", "settings"]),
    )
}

impl Default for Ritual {
    fn default() -> Self {
        Self {
            views: [
                setup_panes(),
                PaneSet::new(RESULTS_PANES, Split::Rows(&[50, 25, 25])),
            ],
            page: Page::default(),
            msg_response: true,
            one_message: false,
            jobs: HashMap::new(),
            no_tab: setup_panes(),
            results_split: SplitPct::new(50),
            rr_split: SplitPct::new(50),
            tabs: Vec::new(),
            active: 0,
            next_id: 1,
            target_edit: None,
            rename: None,
            asked: Questions::default(),
            page_rows: 10,
            click_acted: false,
            tick_due: None,
            reload_due: None,
            oast: OastHealth::Off,
            recounts: HashMap::new(),
            recount_again: HashSet::new(),
            canary_poll: None,
        }
    }
}

/// Input ignored after the out-of-scope dialog opens: it arrives on its
/// own (an engine round trip, possibly deferred behind another dialog),
/// so a key typed meanwhile must not answer it (`ritual.md` §9).
pub(crate) const SCOPE_GRACE: Duration = Duration::from_secs(1);

/// The out-of-scope confirmations' key line (52 cells: it fits the
/// dialog's 56). `A` presses the extra button even with the letters off.
const SCOPE_KEYS: &str = "Tab, Enter starts it · A adds to scope · Esc cancels";
/// The out-of-scope confirmations' extra button (CQ-4).
const ADD_TO_SCOPE: &str = "Add to scope";
/// What that button does, in the dialog's body.
const ADD_TO_SCOPE_LINE: &str = "Add to scope adds the host · then press Start again";

/// The out-of-scope confirmation (`ritual.md` §9, review request 1).
///
/// Answer safety, as the Oracle privacy dialog: Cancel is selected,
/// no letter answers it, the Start chords do not confirm (no trigger, so
/// `F4 F4` cannot skip it), and input in the first [`SCOPE_GRACE`] is
/// swallowed. Only Tab/←/→ then Enter, or a click on the button after the
/// grace, starts the attack.
fn scope_dialog(target: &str, total: u64) -> Dialog {
    // Uncut: the dialog wraps it, so a long host keeps its end and port.
    let label = clean(target);
    let mut d = Dialog::confirm(
        ToolId::Ritual,
        "Attack a host out of scope?",
        vec![
            format!("{label} is not in scope"),
            format!("{} will be sent there", setup::plural(total, "request")),
            ADD_TO_SCOPE_LINE.to_owned(),
        ],
        SCOPE_KEYS.to_owned(),
        "Start attack",
        true,
    )
    // CQ-4: the dialog names the way out, so it offers it. The button
    // sends nothing (`Modal::on_dialog_extra`).
    .with_extra(ADD_TO_SCOPE, 'a');
    d.selected = crate::dialog::Button::Cancel;
    d.accelerators = false;
    d.grace = SCOPE_GRACE;
    d.paragraphs = true;
    d
}

/// The refusal of an attack above the engine's request cap (CQ-11): the
/// real maximum, within a toast's 44 cells.
fn too_many_toast() -> String {
    format!(
        "Not started · max {} requests",
        setup::thousands(hexe_core::ritual::MAX_REQUESTS)
    )
}

/// Whether the engine's `why` is its request-cap refusal
/// ([`hexe_core::ritual::PlanError::TooLarge`]), compared with the error's
/// own text so the two cannot drift apart.
fn is_size_refusal(why: &str) -> bool {
    why == hexe_core::ritual::PlanError::TooLarge.to_string()
}

/// Longest saved-Cast name in a tab title (`Quick Cast: <name>`), so the
/// tab strip keeps room for its neighbours.
const CAST_TITLE_CHARS: usize = 24;

/// `Quick Cast: <name>`, the name cut to [`CAST_TITLE_CHARS`].
fn cast_tab_title(name: &str) -> String {
    let name = clean(name);
    let cut: String = if name.chars().count() > CAST_TITLE_CHARS {
        let mut s: String = name.chars().take(CAST_TITLE_CHARS - 1).collect();
        s.push('…');
        s
    } else {
        name
    };
    format!("Quick Cast: {cut}")
}

/// The out-of-scope confirmation for a Quick Cast tab: the same answer
/// safety as [`scope_dialog`], its copy naming the saved Cast.
fn cast_scope_dialog(name: &str, target: &str, total: u64) -> Dialog {
    let mut d = scope_dialog(target, total);
    d.title = "Fire a Quick Cast out of scope?".to_owned();
    d.message = vec![
        format!(
            "Quick Cast \"{}\" · {} to {} — out of scope",
            clean(name),
            setup::plural(total, "request"),
            clean(target)
        ),
        ADD_TO_SCOPE_LINE.to_owned(),
    ];
    d.keys = SCOPE_KEYS.to_owned();
    d
}

/// Asks before a new attack replaces `n` results (`ritual.md` §9,
/// review request 2): Cancel selected, no trigger, no letters. It opens
/// synchronously on the user's own Start, so it needs no grace.
fn replace_dialog(n: usize) -> Dialog {
    let mut d = Dialog::confirm(
        ToolId::Ritual,
        format!("Replace {}?", setup::plural(n as u64, "result")),
        vec!["The requests stay in Traffic".to_owned()],
        "Tab, Enter replaces them · Esc keeps them".to_owned(),
        "Start attack",
        true,
    );
    d.selected = crate::dialog::Button::Cancel;
    d.accelerators = false;
    d
}

/// `Sent to Ritual #3 · <Go to Ritual key> shows it` (with a point:
/// `Ritual #3 · 1 ¤ · …`); the key part is dropped while unbound.
fn sent_toast(id: u32, points: usize) -> String {
    let key = ToolId::Ritual.select_placeholder();
    match points {
        0 => format!("Sent to Ritual #{id} · {key} shows it"),
        n => format!("Ritual #{id} · {n} ¤ · {key} shows it"),
    }
}

impl Ritual {
    fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    fn tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }

    /// The shown view (Positions with no tab).
    fn view(&self) -> RitualView {
        self.tab().map_or(RitualView::Positions, |t| t.view)
    }

    /// The tab count, the active tab and its shown view (navigation tests).
    #[cfg(test)]
    pub(crate) fn nav_state(&self) -> (usize, usize, RitualView) {
        (self.tabs.len(), self.active, self.view())
    }

    /// Which pane set `view` uses: the setup's or the run's.
    fn set_of(view: RitualView) -> usize {
        usize::from(view == RitualView::Results)
    }

    /// True while a one-line field of the tool (a tab's name, the target, a
    /// form value) has the keys.
    fn editing(&self) -> bool {
        self.rename.is_some()
            || self.target_edit.is_some()
            || self.tab().is_some_and(|t| t.form_edit().is_some())
    }

    /// PL: the template │ form layout (orientation and ratio), shared by
    /// every tab and the no-tab placeholder.
    fn positions_panes(&self) -> &PaneSet {
        &self.views[0]
    }

    /// Opens a tab and activates it.
    fn open(&mut self, request: HttpMessage, target: Option<Target>) -> usize {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let mut tab = Tab::new(id, request, target);
        tab.oracle = OracleAvail::of(&self.oast);
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.target_edit = None;
        self.rename = None;
        self.page.keys = false;
        self.page.at = None;
        self.page.scroll = 0;
        if let Some(p) = self.views.get_mut(0) {
            p.set_focus(TEMPLATE);
        }
        self.active
    }

    /// Goes to `view` with the keys in it: the template, the shown point's
    /// payloads, the options, or the results.
    fn set_view(&mut self, view: RitualView) {
        self.target_edit = None;
        self.page.keys = false;
        self.page.at = None;
        self.page.scroll = 0;
        let point = self.tab().map_or(0, Tab::point);
        let pane = match view {
            RitualView::Positions => TEMPLATE,
            RitualView::Payloads => {
                if let Some(t) = self.tab_mut() {
                    t.select_point(point);
                }
                FORM
            }
            RitualView::Options => {
                if let Some(t) = self.tab_mut() {
                    t.section = Section::Options;
                    t.sync_overlays();
                }
                FORM
            }
            RitualView::Results => self.panes_of(view),
        };
        if let Some(t) = self.tab_mut() {
            t.view = view;
        }
        if let Some(p) = self.views.get_mut(Self::set_of(view)) {
            p.set_focus(pane);
        }
    }

    /// The focused pane of `view`'s pane set.
    fn panes_of(&self, view: RitualView) -> usize {
        self.views.get(Self::set_of(view)).map_or(0, PaneSet::focus)
    }

    fn toast_err(cx: &mut ToolCx, text: &str) {
        cx.toast(fit(&clean(text), TOAST_CELLS), ToastLevel::Error);
    }

    // ---- positions --------------------------------------------------------

    /// Adds the template selection (or an empty point at the caret).
    fn add_point(&mut self, cx: &mut ToolCx) {
        let Some(t) = self.tab_mut() else {
            cx.toast("No Ritual tab", ToastLevel::Info);
            return;
        };
        let msg = t.template.message().clone();
        let span = t
            .template
            .selection()
            .unwrap_or_else(|| Span::empty(t.template.cursor()));
        let point = InsertionPoint::from_selection(&msg, span);
        let result = point.and_then(|p| t.points.insert(&msg, p));
        match result {
            Ok(i) => {
                t.points_undo = None;
                t.pos_error = None;
                t.point_added(i);
                t.select_point(i);
                t.template.set_cursor(span.end);
            }
            Err(e) => {
                t.pos_error = Some(format!("Not added · {e}"));
                Self::toast_err(cx, &format!("Not added · {}", short_error(&e)));
            }
        }
    }

    /// SC7 §5: a point from the insertion reveal. Added to the tab
    /// holding `request` (the active one first) unless `new_tab`, else a
    /// new tab. Overlapped ordinary points (the carrier Auto placed) are
    /// replaced as one undo step; an overlapped layered point refuses it
    /// (Ritual's points never overlap). Never sends.
    fn add_revealed_point(
        &mut self,
        request: &HttpMessage,
        target: &Target,
        point: &InsertionPoint,
        new_tab: bool,
        cx: &mut ToolCx,
    ) {
        let holds = |t: &Tab| t.template.message().as_bytes() == request.as_bytes();
        let existing = if new_tab {
            None
        } else {
            self.tabs
                .get(self.active)
                .filter(|t| holds(t))
                .map(|_| self.active)
                .or_else(|| self.tabs.iter().rposition(holds))
        };
        let i = match existing {
            Some(i) => {
                self.active = i;
                i
            }
            None => self.open(request.clone(), Some(target.clone())),
        };
        let Some(t) = self.tabs.get_mut(i) else {
            return;
        };
        let msg = t.template.message().clone();
        let overlaps = |p: &InsertionPoint| {
            p.span.start < point.span.end && point.span.start < p.span.end || (p.span == point.span)
        };
        let hit: Vec<&InsertionPoint> = t.points.iter().filter(|p| overlaps(p)).collect();
        if hit
            .iter()
            .any(|p| crate::tools::insertion::inside::is_layered(p))
        {
            let text = "Not added · overlaps another point";
            t.pos_error = Some(text.to_owned());
            Self::toast_err(cx, text);
            return;
        }
        let replaced: Vec<String> = hit
            .iter()
            .map(|p| crate::tools::insertion::inside::described(p))
            .collect();
        let before = t.points.as_slice().to_vec();
        let mut kept: Vec<InsertionPoint> =
            before.iter().filter(|p| !overlaps(p)).cloned().collect();
        kept.push(point.clone());
        match InsertionPoints::new(&msg, kept) {
            Ok(set) => {
                t.points = set;
                t.carry_sets(&before);
                t.points_undo = (!replaced.is_empty()).then_some(before);
                t.pos_error = None;
                t.sync_overlays();
                if let Some(at) = t.points.iter().position(|p| p == point) {
                    t.select_point(at);
                }
                let name = clean(&point.name);
                let text = match replaced.first() {
                    Some(old) => format!("Ritual #{} · replaced {} with {name}", t.id, clean(old)),
                    None => format!("Ritual #{} · added {name}", t.id),
                };
                cx.toast(text, ToastLevel::Success);
            }
            Err(e) => {
                let text = format!("Not added · {}", short_error(&e));
                t.pos_error = Some(text.clone());
                Self::toast_err(cx, &text);
            }
        }
    }

    /// SC7 §5: undoes the reveal's last carrier replacement (one step).
    fn undo_points(&mut self, cx: &mut ToolCx) -> bool {
        let Some(t) = self.tab_mut() else {
            return false;
        };
        let Some(before) = t.points_undo.take() else {
            return false;
        };
        let msg = t.template.message().clone();
        match InsertionPoints::new(&msg, before) {
            Ok(set) => {
                let now = std::mem::replace(&mut t.points, set);
                t.carry_sets(now.as_slice());
                t.pos_error = None;
                t.sync_overlays();
                cx.toast("Positions restored", ToastLevel::Info);
                true
            }
            Err(_) => false,
        }
    }

    fn clear_points(&mut self, cx: &mut ToolCx) {
        let Some(t) = self.tab_mut() else {
            cx.toast("No Ritual tab", ToastLevel::Info);
            return;
        };
        let n = t.points.len();
        t.points.clear();
        t.points_undo = None;
        t.pos_error = None;
        t.sync_overlays();
        // Say what went (`ritual.md` §5): Alt+X sits next to Alt+C/Alt+Z.
        if n == 0 {
            cx.toast("No positions to clear", ToastLevel::Info);
        } else {
            cx.toast(
                format!("Cleared {}", setup::plural(n as u64, "position")),
                ToastLevel::Info,
            );
        }
    }

    /// Marks every discovered point (replacing the current ones):
    /// parameters, cookies and path segments, header values too when
    /// `headers` (never hop-by-hop, `Host` or `Content-Length`).
    fn auto_points(&mut self, headers: bool, cx: &mut ToolCx) {
        let Some(t) = self.tab_mut() else {
            cx.toast("No Ritual tab", ToastLevel::Info);
            return;
        };
        let msg = t.template.message().clone();
        // hexe's detectors and the plugins' (SC7 review M1): plain points
        // are placed, layered ones (they overlap their carrier) counted.
        let found = hexe_core::plugin::discover_all_points_with_builtins(
            cx.plugins(),
            &msg,
            DiscoverOptions {
                headers,
                host: false,
                structural: false,
            },
        );
        let n = found.points.len();
        if n == 0 {
            // Nothing found: the hand-placed points stay.
            cx.toast("Nothing to mark · select text, add point", ToastLevel::Info);
            return;
        }
        // SC7 §5: layered points overlap their carrier, so Auto never
        // places them (rule 7); it counts them.
        let layered = found.layered.len();
        match InsertionPoints::new(&msg, found.points) {
            Ok(points) => {
                let before = std::mem::replace(&mut t.points, points);
                let replaced = before.len();
                t.carry_sets(before.as_slice());
                t.points_undo = None;
                t.pos_error = None;
                t.sync_overlays();
                let mut text = format!("Marked {}", setup::plural(n as u64, "position"));
                if replaced > 0 {
                    text.push_str(&format!(" · replaced {replaced}"));
                }
                if layered > 0 {
                    text.push_str(&format!(
                        " · {layered} inside encoded values (send from the reveal)"
                    ));
                }
                cx.toast(text, ToastLevel::Success);
            }
            Err(e) => {
                let text = format!("Auto points failed · {e}");
                t.pos_error = Some(text.clone());
                Self::toast_err(cx, &text);
            }
        }
    }

    fn cycle_attack_type(&mut self, delta: i32) {
        if let Some(t) = self.tab_mut() {
            t.setup.attack_type = setup::cycle(&ATTACK_TYPES, t.setup.attack_type, delta);
            t.setup.ensure_sets(t.points.len());
            t.sync_set();
        }
    }

    /// Cycles the encoding of point `i`.
    fn cycle_encoding(&mut self, i: usize, delta: i32) {
        let Some(p) = self.tab().and_then(|t| t.points.get(i)) else {
            return;
        };
        let choices = encoding_choices(p);
        let cur = choices.iter().position(|e| *e == p.encoding).unwrap_or(0);
        let n = i64::try_from(choices.len()).unwrap_or(1).max(1);
        let next = (i64::try_from(cur).unwrap_or(0) + i64::from(delta)).rem_euclid(n);
        if let Ok(c) = usize::try_from(next) {
            self.set_encoding(i, c);
        }
    }

    /// Sets point `i`'s encoding to choice `c` of [`encoding_choices`].
    fn set_encoding(&mut self, i: usize, c: usize) {
        let Some(t) = self.tab_mut() else {
            return;
        };
        let Some(enc) = t
            .points
            .get(i)
            .and_then(|p| encoding_choices(p).into_iter().nth(c))
        else {
            return;
        };
        t.points_undo = None;
        let mut points = t.points.as_slice().to_vec();
        if let Some(p) = points.get_mut(i) {
            p.encoding = enc;
        }
        if let Ok(set) = InsertionPoints::new(t.template.message(), points) {
            t.points = set;
        }
    }

    /// K2, the whole-attack switch: every point takes its own default
    /// encoding, or none (`none`). Layered points keep their layers. The
    /// toast says what is in effect afterwards, also when nothing changed
    /// (every point's default may be raw already) and when layered points
    /// stayed as they were (QA-2915).
    fn set_encode_all(&mut self, none: bool, cx: &mut ToolCx) {
        let Some(t) = self.tab_mut() else {
            cx.toast("No Ritual tab", ToastLevel::Info);
            return;
        };
        let before = encode_all(&t.points);
        if let Some(why) = before.fixed_why() {
            cx.toast(why, ToastLevel::Info);
            return;
        }
        let mut points = t.points.as_slice().to_vec();
        let mut layered = 0usize;
        let mut plain = 0usize;
        let mut changed = false;
        for p in &mut points {
            if matches!(p.encoding, Encoding::Chain(_)) {
                layered += 1;
                continue;
            }
            plain += 1;
            let next = if none {
                Encoding::None
            } else {
                p.context.default_encoding()
            };
            changed |= p.encoding != next;
            p.encoding = next;
        }
        let Ok(set) = InsertionPoints::new(t.template.message(), points) else {
            return;
        };
        if changed {
            t.points = set;
            t.points_undo = None;
        }
        // "every point" is said only when it is every point.
        let kept = match layered {
            0 => String::new(),
            1 => " · 1 layered point keeps its layers".to_owned(),
            n => format!(" · {n} layered points keep their layers"),
        };
        let at = |verb: &str| match (layered, plain) {
            (0, _) => format!("{verb} at every point"),
            (_, 1) => format!("{verb} at 1 point{kept}"),
            (_, n) => format!("{verb} at {n} points{kept}"),
        };
        let text = match (none, changed) {
            (true, true) => at("Payloads go in raw"),
            (true, false) => at("Payloads already go in raw"),
            (false, true) => format!("Payloads are encoded for each point's place{kept}"),
            (false, false) => format!("Every point already has its default encoding{kept}"),
        };
        cx.toast(text, ToastLevel::Info);
    }

    /// Steps the whole-attack switch: `default` and `none` swap; from
    /// `mixed` forward is `none`, back is `default`. A step always
    /// changes something: where it could not (no points, only layered
    /// points, or raw is every point's default) the switch is drawn
    /// without its marks and a step says why (QA-2915).
    fn step_encode_all(&mut self, forward: bool, cx: &mut ToolCx) {
        let Some(now) = self.tab().map(|t| encode_all(&t.points)) else {
            return;
        };
        let none = match now {
            EncodeAll::Default => true,
            EncodeAll::None => false,
            EncodeAll::Mixed => forward,
            EncodeAll::Empty | EncodeAll::Raw | EncodeAll::Layers => {
                if let Some(why) = now.fixed_why() {
                    cx.toast(why, ToastLevel::Info);
                }
                return;
            }
        };
        self.set_encode_all(none, cx);
    }

    fn remove_point(&mut self, i: usize) {
        if let Some(t) = self.tab_mut() {
            if i >= t.points.len() {
                return;
            }
            t.points.remove(i);
            t.point_removed(i);
            t.points_undo = None;
            t.pos_error = None;
            t.sync_overlays();
        }
    }

    /// The setup outline's menu (K2): the shown point's encoding choices
    /// (the current one ticked), then the whole-attack switch.
    fn points_menu(&self, t: &Tab) -> Vec<Entry> {
        let mut entries = Vec::new();
        let point = match t.section {
            Section::Point(i) => t.points.get(i).map(|p| (i, p)),
            _ => None,
        };
        if let Some((i, p)) = point {
            if matches!(p.encoding, Encoding::Chain(_)) {
                entries.push(Entry::Header(
                    "Encoding: the point's layers (fixed)".to_owned(),
                ));
            } else {
                entries.push(Entry::Header(format!(
                    "Encode payloads at {}",
                    clean(&p.name.chars().take(32).collect::<String>())
                )));
                for (c, e) in encoding_choices(p).iter().enumerate() {
                    entries.push(
                        Item::new(Action::Ritual(RitualCmd::SetEncoding(i, c)))
                            .label(encoding_word(e, p))
                            .checked(*e == p.encoding)
                            .into(),
                    );
                }
            }
            entries.push(Entry::Separator);
            entries.push(Item::new(Action::Ritual(RitualCmd::RemovePoint(i))).into());
            entries.push(Entry::Separator);
        }
        let all = encode_all(&t.points);
        // Greyed with the reason where the switch has nothing to change;
        // where raw is every point's default both rows are what is on.
        let why = all.fixed_menu_why();
        entries.extend([
            Item::new(Action::Ritual(RitualCmd::EncodeDefault))
                .label("Every point: its default encoding")
                .checked(matches!(all, EncodeAll::Default | EncodeAll::Raw))
                .enabled_if(why.is_none(), why.unwrap_or_default())
                .into(),
            Item::new(Action::Ritual(RitualCmd::EncodeNone))
                .label("Every point: no encoding (raw)")
                .checked(matches!(all, EncodeAll::None | EncodeAll::Raw))
                .enabled_if(why.is_none(), why.unwrap_or_default())
                .into(),
            Entry::Separator,
            Item::new(Action::Ritual(RitualCmd::AddPoint)).into(),
            Item::new(Action::Ritual(RitualCmd::AutoPoints)).into(),
            Item::new(Action::Ritual(RitualCmd::AutoPointsHeaders)).into(),
            Item::new(Action::Ritual(RitualCmd::ClearPoints))
                .enabled_if(!t.points.is_empty(), "no points")
                .into(),
            Entry::Separator,
            Item::new(Action::Ritual(RitualCmd::AttackType)).into(),
            Item::new(Action::Ritual(RitualCmd::Start)).into(),
        ]);
        entries
    }

    /// The run outline's menu: what can be done with the run.
    fn run_menu(t: &Tab) -> Vec<Entry> {
        let live = t.attack.is_live();
        vec![
            Item::new(Action::Ritual(RitualCmd::Start))
                .enabled_if(!live, "running")
                .into(),
            Item::new(Action::Ritual(RitualCmd::PauseResume))
                .enabled_if(live, "not running")
                .into(),
            Item::new(Action::Ritual(RitualCmd::Cancel))
                .enabled_if(live, "not running")
                .into(),
            Entry::Separator,
            Item::new(Action::Ritual(RitualCmd::Show(RitualView::Positions))).into(),
            filter_submenu(&t.results).into(),
        ]
    }

    /// The attacks, and what can be done with the shown one.
    fn tab_menu(&self) -> Vec<Entry> {
        let mut entries: Vec<Entry> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                Item::new(Action::Ritual(RitualCmd::SelectTab(i)))
                    .label(format!("{} {}", t.id, fit(&t.title(), 40)))
                    .checked(i == self.active)
                    .into()
            })
            .collect();
        entries.extend([
            Entry::Separator,
            Item::new(Action::Ritual(RitualCmd::TabRename)).into(),
            Item::new(Action::Ritual(RitualCmd::TabClose)).into(),
            Item::new(Action::Ritual(RitualCmd::TabNew)).into(),
        ]);
        entries
    }

    // ---- attack -----------------------------------------------------------

    /// Start: checks the tab, asks before replacing results (`replace_ok`
    /// once that was answered), then asks the engine (which checks scope).
    fn start(&mut self, replace_ok: bool, cx: &mut ToolCx) {
        let Some(t) = self.tab() else {
            cx.toast_keys(
                "No attack yet · {ritual.send_to} sends one here",
                ToastLevel::Info,
            );
            return;
        };
        if t.attack.is_live() {
            cx.toast_keys("Attack running · {ritual.cancel} cancels", ToastLevel::Info);
            return;
        }
        // SC7 §5: a layered point whose carrier changed would send a
        // half-built carrier; refused like an out-of-range point.
        let stale = t
            .points
            .iter()
            .filter(|p| crate::tools::insertion::inside::is_stale(p))
            .count();
        if stale > 0 {
            let text = if stale == 1 {
                "1 position is stale · re-add it from the reveal".to_owned()
            } else {
                format!("{stale} positions are stale · re-add them from the reveal")
            };
            cx.toast(text, ToastLevel::Warn);
            return;
        }
        let config = match t.config() {
            Ok(c) => c,
            Err(e) => {
                let no_target = t.target.is_none();
                let set_problem = e.starts_with("Set ") || e.starts_with("Still");
                // The point whose payloads are the problem (one shared list
                // is every point's).
                let own = t.setup.sets_needed(t.points.len()) > 1;
                let whose = e
                    .strip_prefix("Set ")
                    .and_then(|r| r.split(':').next()?.parse::<usize>().ok())
                    .filter(|_| own)
                    .map(|n| n.saturating_sub(1));
                if no_target {
                    self.set_view(RitualView::Positions);
                    self.start_target_edit(cx);
                    cx.toast("Set the target first · Enter sets it", ToastLevel::Info);
                } else if let Some(b) = t.oracle_refusal(&e) {
                    // `what · next step`, no set prefix (`ritual.md` §6.1).
                    let toast = b.toast();
                    self.show_payloads(whose);
                    cx.toast_keys(toast, ToastLevel::Warn);
                } else if set_problem {
                    self.show_payloads(whose);
                    let text = if own {
                        e.replacen("Set ", "Point ", 1)
                    } else {
                        e.trim_start_matches("Set 1: ").to_owned()
                    };
                    cx.toast(fit(&clean(&text), TOAST_CELLS), ToastLevel::Warn);
                } else {
                    cx.toast_keys(
                        "Add a point first · {ritual.add_point} adds one",
                        ToastLevel::Info,
                    );
                }
                return;
            }
        };
        // CQ-11/CQ-7: a count no run can finish is refused here, before any
        // question and before the engine is asked, naming the real maximum.
        // The Payloads view (where the count is set) takes the user; an open
        // field and the focus stay as they are.
        if t.setup.estimate(t.points.len()) == setup::Estimate::TooMany {
            self.set_view(RitualView::Payloads);
            cx.toast(too_many_toast(), ToastLevel::Warn);
            return;
        }
        let results = t.results.requests();
        if t.results.total() > 0 && !replace_ok {
            // Asked before the scope question, which the engine asks.
            let dialog = replace_dialog(results);
            self.asked.ask(&dialog, Asked::Replace(t.id));
            cx.request(AppRequest::Confirm(Box::new(dialog)));
            return;
        }
        let Some(engine) = cx.engine().cloned() else {
            cx.toast("The engine is still starting · try again", ToastLevel::Info);
            return;
        };
        let limit = config.options.concurrency;
        let checks = config.grep_match.iter().map(|m| m.pattern.clone());
        let checks: Vec<String> = checks.collect();
        let id = engine.ritual_start(config);
        if let Some(t) = self.tab_mut() {
            t.limit = limit;
            t.sent_checks = checks;
            t.attack = AttackState::Starting(id);
            t.started_from = t.view;
            // UX-01-04 (F-KC-07): the old results go only when the attack
            // starts (after the engine's scope question), never before.
            t.reset_on_start = true;
            if t.results.total() == 0 {
                t.reset_results();
            }
            t.view = RitualView::Results;
        }
        self.page.at = None;
        self.page.scroll = 0;
        if let Some(p) = self.views.get_mut(Self::set_of(RitualView::Results)) {
            p.set_focus(TABLE);
        }
    }

    /// Goes to point `i`'s payloads (`None`: the shown point's).
    fn show_payloads(&mut self, i: Option<usize>) {
        if let (Some(i), Some(t)) = (i, self.tab_mut()) {
            t.select_point(i);
        }
        self.set_view(RitualView::Payloads);
    }

    /// Quick Cast (QC1): opens a tab named `title` preloaded from `config`
    /// (template, target, points, payload set and rules, options) and
    /// starts it through the ordinary [`Self::start`], so the engine's scope
    /// check and the out-of-scope confirmation behave exactly as for a
    /// typed attack.
    ///
    /// Auto-start is a deliberate, user-approved exception to rule 9
    /// ("send-to-tool never auto-sends"): the operator explicitly chose
    /// "launch this Cast now" from the Quick Cast menu.
    fn run_cast(&mut self, config: &AttackConfig, name: &str, cx: &mut ToolCx) {
        let Some(sets) = config
            .payload_sets
            .iter()
            .map(setup::SetSetup::from_config)
            .collect::<Option<Vec<_>>>()
        else {
            Self::toast_err(
                cx,
                &super::quick_cast_toast("not started — its payloads cannot be shown here"),
            );
            return;
        };
        let i = self.open(config.template.clone(), Some(config.target.clone()));
        let Some(t) = self.tabs.get_mut(i) else {
            return;
        };
        t.name = Some(cast_tab_title(name));
        t.quick_cast = Some(name.to_owned());
        t.points = config.points.clone();
        t.setup.attack_type = config.attack_type;
        t.setup.sets = sets;
        t.setup.options = config.options.clone();
        t.setup.grep_match = config.grep_match.clone();
        t.setup.grep_extract = config.grep_extract.clone();
        t.setup.grep_body_only = config.grep_body_only;
        t.sync_overlays();
        if let Some(first) = t.points.get(0).map(|p| p.span) {
            t.template.set_cursor(first.end);
        }
        self.start(false, cx);
    }

    fn pause_resume(&mut self, cx: &mut ToolCx) {
        let Some(t) = self.tab() else {
            return;
        };
        let AttackState::Running { id, paused, .. } = t.attack else {
            cx.toast("No attack running", ToastLevel::Info);
            return;
        };
        if let Some(engine) = cx.engine() {
            if paused {
                engine.ritual_resume(id);
            } else {
                engine.ritual_pause(id);
            }
        }
    }

    fn cancel_attack(&mut self, cx: &mut ToolCx) -> bool {
        let Some(id) = self.tab().and_then(|t| t.attack.id()) else {
            return false;
        };
        if let Some(engine) = cx.engine() {
            engine.ritual_cancel(id);
        }
        true
    }

    fn on_update(&mut self, attack: RequestId, update: &RitualUpdate, cx: &mut ToolCx) {
        let Some(ti) = self.tabs.iter().position(|t| t.attack.id() == Some(attack)) else {
            return;
        };
        let shown = ti == self.active;
        let Some(t) = self.tabs.get_mut(ti) else {
            return;
        };
        let tab_id = t.id;
        match update {
            RitualUpdate::Rejected(why) => {
                t.attack = AttackState::Rejected(why.clone());
                t.reset_on_start = false;
                if is_size_refusal(why) {
                    // CQ-7: a count only the engine could know (a
                    // wordlist counted at start) was too large. Nothing
                    // ran, so Results has nothing to show: back to the
                    // view that needs fixing.
                    t.view = RitualView::Payloads;
                    let point = t.point();
                    t.select_point(point);
                    cx.toast(too_many_toast(), ToastLevel::Warn);
                } else {
                    Self::toast_err(cx, &format!("Not started · {why}"));
                }
            }
            RitualUpdate::NeedsConfirmation { target, total } => {
                t.attack = AttackState::Confirming(attack);
                let dialog = match &t.quick_cast {
                    Some(name) => cast_scope_dialog(name, &target_label(target), *total),
                    None => scope_dialog(&target_label(target), *total),
                };
                self.asked.ask(&dialog, Asked::Confirm(attack));
                cx.request(AppRequest::ConfirmWhenFree(Box::new(dialog)));
            }
            RitualUpdate::Started { total } => {
                if t.reset_on_start {
                    t.reset_results();
                }
                let checks = std::mem::take(&mut t.sent_checks);
                t.results.set_checks(checks);
                if let Some(name) = &t.quick_cast {
                    // QC1: say it fired (the tab may be behind an overlay).
                    let text = format!(
                        "Quick Cast: {} · started · {}",
                        fit(&clean(name), 40),
                        setup::plural(*total, "request")
                    );
                    cx.toast(fit(&text, 80), ToastLevel::Success);
                }
                t.started = Some(cx.now());
                t.took = None;
                t.attack = AttackState::Running {
                    id: attack,
                    total: *total,
                    progress: AttackProgress {
                        total: *total,
                        ..AttackProgress::default()
                    },
                    paused: false,
                    login_refused: false,
                    may_have_arrived: false,
                };
            }
            RitualUpdate::Batch {
                results,
                skipped,
                progress,
            } => {
                let full = t.results.unkept() > 0;
                let before = t.results.selected_row().map(|r| (r.baseline, r.index));
                for r in results {
                    t.results.push(r.clone());
                }
                if !full && t.results.unkept() > 0 {
                    cx.toast(
                        format!("Ritual #{tab_id} table full · later results are only in history"),
                        ToastLevel::Warn,
                    );
                }
                t.results
                    .add_skipped(u64::try_from(skipped.len()).unwrap_or(u64::MAX));
                // QC3: outliers once per batch, Canary hits of the new rows.
                t.results.settle_rows();
                let canary = cx.engine().map(|e| e.canary());
                t.results.poll_canary(canary.as_deref());
                if let (Some(p), AttackState::Running { progress: cur, .. }) =
                    (progress, &mut t.attack)
                {
                    *cur = *p;
                }
                // The first result selects the top row of the current sort
                // (when Results is shown); while that automatic choice
                // stands, a new top row replaces it in the viewers, as does
                // the row after one that left the list.
                let on_results = t.view == RitualView::Results;
                let first = t.results.selected().is_none() && t.results.shown() > 0;
                let now = t.results.selected_row().map(|r| (r.baseline, r.index));
                let moved = now.is_some() && now != before;
                if first && shown && on_results {
                    t.results.select_top(self.page_rows);
                }
                if shown && ((first && on_results) || moved) {
                    t.load_tries = 0;
                    self.load_selected(cx);
                }
            }
            RitualUpdate::Paused {
                progress,
                reason,
                may_have_arrived: arrived,
                ..
            } => {
                if let AttackState::Running {
                    progress: p,
                    paused,
                    login_refused,
                    may_have_arrived,
                    ..
                } = &mut t.attack
                {
                    *p = *progress;
                    *paused = true;
                    // Said again when a request still out adds that it may
                    // have arrived: one toast is enough.
                    let told = std::mem::replace(login_refused, reason.is_some());
                    *may_have_arrived = *arrived;
                    if let Some(why) = reason.as_ref().filter(|_| !told) {
                        let text = format!("Attack paused · {why} · Resume when it is corrected");
                        cx.toast(text, ToastLevel::Warn);
                    }
                }
            }
            RitualUpdate::Resumed => {
                if let AttackState::Running {
                    paused,
                    login_refused,
                    may_have_arrived,
                    ..
                } = &mut t.attack
                {
                    *paused = false;
                    *login_refused = false;
                    *may_have_arrived = false;
                }
            }
            RitualUpdate::Ended { end, progress } => {
                t.attack = AttackState::Ended {
                    end: end.clone(),
                    progress: *progress,
                };
                // Hits that came before their row's result and fell out
                // of the early buffer are counted from the store; no row
                // comes any more, so unknown payloads stop being buffered.
                t.results.rows_done();
                let now = cx.now();
                t.took = t.started.take().map(|s| now.saturating_duration_since(s));
                self.canary_poll = Some((now + CANARY_EVERY, now + CANARY_AFTER_END));
                if t.results.oracle() {
                    self.recount(ti, cx);
                }
                let errors = progress.errors;
                let Some(t) = self.tabs.get_mut(ti) else {
                    return;
                };
                // QC3 (UX U2): a run with outliers leads to the first one,
                // unless the operator already moved the selection or the
                // sort; the toast says how to step and compare either way.
                t.results.settle_rows();
                let outliers = t.results.outlier_count();
                let mut lead = false;
                if outliers > 0 && t.results.untouched() {
                    lead = t.results.select_first_outlier(self.page_rows);
                }
                let on_results = t.view == RitualView::Results;
                let has_baseline = t.results.baseline_row().is_some();
                match end {
                    AttackEnd::Finished => {
                        let e = match errors {
                            0 => String::new(),
                            1 => " · 1 error".to_owned(),
                            n => format!(" · {n} errors"),
                        };
                        if outliers > 0 {
                            let n = setup::plural(outliers as u64, "outlier");
                            let vs = if has_baseline {
                                " · {ritual.compare_baseline} vs baseline"
                            } else {
                                ""
                            };
                            cx.toast_keys(
                                format!("{n}{e} · {{ritual.outlier_next}} next{vs}"),
                                ToastLevel::Success,
                            );
                        } else {
                            cx.toast(format!("Attack #{tab_id} finished{e}"), ToastLevel::Success);
                        }
                        if lead && shown && on_results {
                            if let Some(t) = self.tabs.get_mut(ti) {
                                t.load_tries = 0;
                            }
                            self.load_selected(cx);
                        }
                    }
                    AttackEnd::Cancelled => {
                        cx.toast(format!("Attack #{tab_id} cancelled"), ToastLevel::Info);
                    }
                    AttackEnd::Failed(why) => {
                        Self::toast_err(cx, &format!("Attack #{tab_id} failed · {why}"));
                    }
                }
            }
        }
    }

    // ---- Oracle correlation (K6) -------------------------------------

    /// Follows the engine's Oracle health into every tab's forms.
    fn sync_oast(&mut self, cx: &ToolCx) {
        let Some(health) = cx.engine().map(|e| e.oast_status()) else {
            return;
        };
        self.set_oast(health);
    }

    fn set_oast(&mut self, health: OastHealth) {
        if self.oast == health {
            return;
        }
        let avail = OracleAvail::of(&health);
        self.oast = health;
        for t in &mut self.tabs {
            t.oracle = avail.clone();
        }
    }

    /// Asks the store for every hit on tab `ti`'s Oracle payloads
    /// (in chunks the store accepts). While a recount of the tab is still
    /// out, another one waits for it (QA K6: repeated floods stacked a
    /// full recount, 400 queries at 200,000 rows, per `OastResync`).
    fn recount(&mut self, ti: usize, cx: &mut ToolCx) {
        let Some(t) = self.tabs.get(ti) else {
            return;
        };
        let tab = t.id;
        let generation = t.results.generation();
        if self
            .recounts
            .values()
            .any(|&(id, g)| id == tab && g == generation)
        {
            self.recount_again.insert(tab);
            return;
        }
        let Some(engine) = cx.engine().cloned() else {
            return;
        };
        for chunk in t
            .results
            .payload_ids()
            .chunks(hexe_core::oast::store::MAX_HIT_IDS)
        {
            let request = engine.oast_hits_for(chunk.to_vec());
            self.recounts.insert(request, (tab, generation));
        }
    }

    /// Counts Oracle hits from a notice into the tabs they belong to.
    fn on_oast(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        match notice {
            EngineNotice::OastInteraction(s) => {
                for t in self.tabs.iter_mut().filter(|t| t.results.oracle()) {
                    t.results.record_hit(&s.payload_id, s.seq, s.kind);
                    t.results.settle();
                }
            }
            EngineNotice::OastResync { .. } => {
                let tabs: Vec<usize> = (0..self.tabs.len())
                    .filter(|&i| self.tabs.get(i).is_some_and(|t| t.results.oracle()))
                    .collect();
                for ti in tabs {
                    self.recount(ti, cx);
                }
            }
            EngineNotice::OastHits { request, result } => {
                let Some((tab, generation)) = self.recounts.remove(request) else {
                    return;
                };
                let Some(ti) = self.tabs.iter().position(|t| t.id == tab) else {
                    return;
                };
                let last = !self
                    .recounts
                    .values()
                    .any(|&(id, g)| id == tab && g == generation);
                if last && self.recount_again.remove(&tab) {
                    self.recount(ti, cx);
                }
                let Some(t) = self.tabs.get_mut(ti) else {
                    return;
                };
                // A recount for the tab's previous attack: its ids are
                // not this attack's rows.
                if t.results.generation() != generation {
                    return;
                }
                match result {
                    Ok(hits) => {
                        for (id, hit) in hits {
                            t.results.record_hit(id, hit.seq, hit.kind);
                        }
                        t.results.settle();
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "Ritual: Oracle hits not recounted");
                    }
                }
            }
            EngineNotice::OastStatus(health) => self.set_oast(health.clone()),
            _ => {}
        }
    }

    /// Opens the Oracle tab on the interactions of the result at
    /// view position `pos` (the selected one when `None`).
    fn show_interactions(&mut self, pos: Option<usize>, cx: &mut ToolCx) {
        let page = self.page_rows;
        let Some(t) = self.tab_mut() else {
            return;
        };
        if let Some(p) = pos {
            if t.results.selected() != Some(p) {
                t.results.select(p, page);
                t.load_tries = 0;
                self.load_selected(cx);
            }
        }
        let Some(t) = self.tab() else {
            return;
        };
        let Some(pos) = t.results.selected() else {
            cx.toast("Select a result first", ToastLevel::Info);
            return;
        };
        match t.payload_at(pos) {
            Some(id) => cx.request(AppRequest::ShowOastPayload(id)),
            None => cx.toast("No Oracle payload in this result", ToastLevel::Info),
        }
    }

    /// Loads the selected result's history row into the viewers.
    fn load_selected(&mut self, cx: &mut ToolCx) {
        let engine = cx.engine().cloned();
        let Some(t) = self.tab_mut() else {
            return;
        };
        let Some(row) = t.results.selected_row() else {
            return;
        };
        t.viewed = Some((row.baseline, row.index));
        if t.pivot.is_some() && t.pivot != row.history_id {
            // The selection moved on: the earlier Send to Recast is dropped.
            t.pivot = None;
        }
        let Some(hid) = row.history_id else {
            t.shown = None;
            t.shown_target = None;
            t.loading = None;
            t.viewer_note = Some(match &row.error {
                Some(e) => format!("✗ {e}"),
                None => "Not recorded (history is off)".to_owned(),
            });
            t.request.set_message(&HttpMessage::request(Vec::new()));
            t.response.set_message(&HttpMessage::response(Vec::new()));
            return;
        };
        if t.shown == Some(hid) {
            // Back on it before another row's record came: that one is not
            // shown any more.
            t.loading = None;
            return;
        }
        if t.loading.is_some_and(|(_, h)| h == hid) {
            return;
        }
        let Some(engine) = engine else {
            return;
        };
        let req = engine.load_history(hid);
        t.loading = Some((req, hid));
    }

    fn on_record(
        &mut self,
        request: RequestId,
        result: &Result<Option<Box<hexe_core::history::HistoryRecord>>, String>,
        cx: &mut ToolCx,
    ) {
        let now = cx.now();
        for t in &mut self.tabs {
            if t.base_ask == Some(request) {
                t.base_ask = None;
                if let Ok(Some(rec)) = result {
                    t.base_id = Some(rec.summary.id);
                    t.base.set_message(
                        rec.response
                            .as_ref()
                            .unwrap_or(&HttpMessage::response(Vec::new())),
                    );
                    t.marks_of = None;
                }
                continue;
            }
            let Some((req, hid)) = t.loading else {
                continue;
            };
            if req != request {
                continue;
            }
            t.loading = None;
            // QC3: a Send to Recast that waited for this record (a row not
            // written yet is retried below and keeps waiting).
            let retry = matches!(result, Ok(None)) && t.load_tries < RELOAD_TRIES;
            if t.pivot == Some(hid) && !retry {
                t.pivot = None;
                match result {
                    Ok(Some(rec)) => {
                        let target = record_target(t.target.as_ref(), &rec.summary);
                        cx.request(AppRequest::SendToRecast {
                            request: rec.request.clone(),
                            target,
                        });
                    }
                    Ok(None) => cx.toast("This row is not in history", ToastLevel::Warn),
                    Err(e) => Self::toast_err(cx, &format!("Could not load it · {e}")),
                }
            }
            match result {
                Ok(Some(rec)) => {
                    t.shown = Some(hid);
                    t.shown_target = Some(record_target(t.target.as_ref(), &rec.summary));
                    t.viewer_note = None;
                    t.request.set_message(&rec.request);
                    match &rec.response {
                        Some(r) => {
                            t.response.set_message(r);
                            // The bottom bar's time.
                            t.response
                                .set_time(crate::tools::peek::response_took(&rec.summary, true));
                        }
                        None => {
                            t.response.set_message(&HttpMessage::response(Vec::new()));
                            t.viewer_note = Some("No response".to_owned());
                        }
                    }
                }
                Ok(None) if t.load_tries < RELOAD_TRIES => {
                    // Not written yet: try again shortly.
                    t.load_tries += 1;
                    self.reload_due = Some(now + RELOAD_AFTER);
                }
                Ok(None) => t.viewer_note = Some("This row is not in history".to_owned()),
                Err(e) => t.viewer_note = Some(format!("Could not load it · {e}")),
            }
        }
    }

    fn on_file(&mut self, request: RequestId, result: &Result<u64, String>) {
        for t in &mut self.tabs {
            for s in &mut t.setup.sets {
                if s.file == FileCheck::Checking(request) {
                    s.file = match result {
                        Ok(n) => FileCheck::Ok(*n),
                        Err(e) => FileCheck::Bad(e.clone()),
                    };
                }
            }
        }
    }

    // ---- tabs ---------------------------------------------------------------

    /// The next (`forward`) or previous attack, around the ends; it never
    /// leaves the view (as Recast's tabs, shell spec R6, PT042-A).
    fn step_tab(&mut self, forward: bool, cx: &mut ToolCx) {
        let n = self.tabs.len();
        if n < 2 {
            cx.toast("No other Ritual tab", ToastLevel::Info);
            return;
        }
        self.active = (self.active + if forward { 1 } else { n - 1 }) % n;
        self.page.at = None;
        self.page.scroll = 0;
        self.target_edit = None;
        self.rename = None;
    }

    fn close_or_confirm(&mut self, index: Option<usize>, cx: &mut ToolCx) {
        let i = index.unwrap_or(self.active);
        let Some(t) = self.tabs.get(i) else {
            cx.toast("No Ritual tab to close", ToastLevel::Info);
            return;
        };
        let live = t.attack.is_live();
        if !live && t.results.total() == 0 {
            self.close(i, cx);
            return;
        }
        let id = t.id;
        let first = if live {
            format!("Ritual #{id} is attacking · closing cancels it")
        } else {
            format!(
                "Ritual #{id} has {} · they are lost",
                setup::plural(t.results.total() as u64, "result")
            )
        };
        let dialog = Dialog::destructive(
            ToolId::Ritual,
            "Close tab?",
            vec![first, fit(&t.title(), 48)],
            ("closes it", "keeps it"),
            "Close tab",
            Action::Ritual(RitualCmd::TabClose),
        );
        self.asked.ask(&dialog, Asked::Close(id));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    fn close(&mut self, i: usize, cx: &mut ToolCx) {
        if i >= self.tabs.len() {
            return;
        }
        let t = self.tabs.remove(i);
        if let Some(id) = t.attack.id() {
            if let Some(engine) = cx.engine() {
                engine.ritual_cancel(id);
            }
            // Its scope question, if still open or queued, now does nothing.
            self.asked.retain(|a| *a != Asked::Confirm(id));
        }
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len().saturating_sub(1);
        } else if i < self.active {
            self.active -= 1;
        }
        self.target_edit = None;
        self.rename = None;
        cx.toast(format!("Closed Ritual #{}", t.id), ToastLevel::Info);
    }

    /// Edits the shown attack's target. With no attack it says how to make
    /// one: creating stays an explicit action.
    fn start_target_edit(&mut self, cx: &mut ToolCx) {
        if self.tabs.is_empty() {
            cx.toast_keys(EMPTY, ToastLevel::Info);
            return;
        }
        self.page.keys = false;
        self.target_edit = Some(match self.tab().and_then(|t| t.target.as_ref()) {
            Some(t) => LineInput::selected(&target_label(t)),
            None => LineInput::new("https://"),
        });
    }

    fn commit_target(&mut self, keep: bool, cx: &mut ToolCx) {
        let Some(input) = &self.target_edit else {
            return;
        };
        match parse_target(input.text()) {
            Ok(target) => {
                if let Some(t) = self.tab_mut() {
                    t.target = Some(target);
                }
                self.target_edit = None;
            }
            Err(e) if keep => cx.toast(fit(&clean(&e), TOAST_CELLS), ToastLevel::Warn),
            Err(e) => {
                self.target_edit = None;
                cx.toast(
                    fit(&clean(&format!("Target unchanged · {e}")), TOAST_CELLS),
                    ToastLevel::Warn,
                );
            }
        }
    }

    /// A one-line input (target, rename, form field): `Some` if it took
    /// the action.
    fn handle_inputs(&mut self, action: &Action, cx: &mut ToolCx) -> Option<Handled> {
        let close_word = |input: &mut LineInput, a: &Action| {
            if *a == Action::Ritual(RitualCmd::TabClose) {
                input.delete_word_back();
                true
            } else {
                false
            }
        };
        if let Some(input) = self.rename.as_mut() {
            if matches!(action, Action::Quit | Action::CommandPalette) {
                return Some(Handled::No);
            }
            if close_word(input, action) {
                return Some(Handled::Yes);
            }
            match input.handle(action) {
                InputOutcome::Commit => {
                    let name = input.text().trim().to_owned();
                    self.rename = None;
                    if let Some(t) = self.tab_mut() {
                        t.name = (!name.is_empty()).then_some(name);
                    }
                }
                InputOutcome::Cancel => self.rename = None,
                InputOutcome::Edited | InputOutcome::Ignored => {}
            }
            return Some(Handled::Yes);
        }
        if let Some(input) = self.target_edit.as_mut() {
            if close_word(input, action) {
                return Some(Handled::Yes);
            }
            let outcome = match action {
                Action::Ritual(RitualCmd::EditTarget) => {
                    input.select_all();
                    return Some(Handled::Yes);
                }
                Action::Key(_)
                | Action::Paste(_)
                | Action::Confirm
                | Action::Cancel
                | Action::SelectAll => input.handle(action),
                _ => InputOutcome::Ignored,
            };
            match outcome {
                InputOutcome::Commit => self.commit_target(true, cx),
                InputOutcome::Cancel => self.target_edit = None,
                InputOutcome::Edited => {}
                InputOutcome::Ignored => {
                    self.commit_target(false, cx);
                    return None;
                }
            }
            return Some(Handled::Yes);
        }
        let page = self.page_rows;
        let t = self.tabs.get_mut(self.active)?;
        if t.view == RitualView::Results {
            return None;
        }
        let fi = t.form_index();
        let (field, mut input) = t.forms.get_mut(fi)?.edit.take()?;
        if close_word(&mut input, action) {
            if let Some(f) = t.forms.get_mut(fi) {
                f.edit = Some((field, input));
            }
            return Some(Handled::Yes);
        }
        // Playtest A4: a paste of several lines into an open item field
        // is a list, one item per line; the line input would drop the
        // line breaks and glue them into one item. One line still goes
        // into the field.
        if let (Action::Paste(pasted), Field::ItemAdd | Field::Item(_)) = (action, field) {
            let lines = form::paste_lines(pasted);
            if lines.len() > 1 {
                Self::paste_item_lines(t, fi, field, input, &lines, page, cx);
                return Some(Handled::Yes);
            }
        }
        let outcome = match action {
            Action::Key(_)
            | Action::Paste(_)
            | Action::Confirm
            | Action::Cancel
            | Action::SelectAll => input.handle(action),
            _ => InputOutcome::Ignored,
        };
        let text = input.text().to_owned();
        let keep = |t: &mut Tab, input: LineInput| {
            if let Some(f) = t.forms.get_mut(fi) {
                f.edit = Some((field, input));
            }
        };
        match outcome {
            // Enter on an empty `+ Add item` field ends adding.
            InputOutcome::Commit if field == Field::ItemAdd && text.is_empty() => {}
            InputOutcome::Commit => match Self::commit_field(t, field, &text, cx) {
                Ok(()) => {
                    // CQ-7: a valid value takes the field's error away.
                    if let Some(shown) = t.field_error.take() {
                        cx.request(AppRequest::DismissToast(shown));
                    }
                    if field == Field::Path {
                        Self::check_path(t, cx);
                    }
                    let rows = t.rows();
                    if let Some(f) = t.forms.get_mut(fi) {
                        if matches!(field, Field::ItemAdd) {
                            // Keep adding: the field opens again.
                            f.edit = Some((Field::ItemAdd, LineInput::new("")));
                        }
                        f.clamp(&rows, page);
                    }
                }
                Err(e) => {
                    // QA-CQ1-T2: the rejected text stays, selected, so
                    // typing replaces it instead of appending to it.
                    keep(t, LineInput::selected(&text));
                    let shown = fit(&clean(&e), TOAST_CELLS);
                    t.field_error = Some(shown.clone());
                    cx.toast(shown, ToastLevel::Warn);
                }
            },
            InputOutcome::Cancel => {
                // The field closed unchanged: its error is about nothing.
                if let Some(shown) = t.field_error.take() {
                    cx.request(AppRequest::DismissToast(shown));
                }
            }
            InputOutcome::Edited => keep(t, input),
            // F-KC-14 (ux-loop iter 2): the empty `+ Add item` field that
            // reopens after each item is no item; another action (Start)
            // closes it and adds nothing (it added an empty payload, so
            // `6 requests` ran 12).
            InputOutcome::Ignored if field == Field::ItemAdd && text.is_empty() => return None,
            InputOutcome::Ignored => {
                // Anything else commits first, then runs.
                match Self::commit_field(t, field, &text, cx) {
                    Err(e) => cx.toast(fit(&clean(&e), TOAST_CELLS), ToastLevel::Warn),
                    Ok(()) => {
                        if let Some(shown) = t.field_error.take() {
                            cx.request(AppRequest::DismissToast(shown));
                        }
                        if field == Field::Path {
                            Self::check_path(t, cx);
                        }
                    }
                }
                return None;
            }
        }
        Some(Handled::Yes)
    }

    /// Asks the engine to check the shown set's wordlist path.
    fn check_path(t: &mut Tab, cx: &mut ToolCx) {
        let Some(engine) = cx.engine() else {
            return;
        };
        let Some(set) = t.setup.sets.get_mut(t.set) else {
            return;
        };
        if set.kind != SetKind::Wordlist || set.path.trim().is_empty() {
            return;
        }
        let req = engine.ritual_check_file(std::path::PathBuf::from(set.path.trim()));
        set.file = FileCheck::Checking(req);
    }

    // ---- forms --------------------------------------------------------------

    /// Commits a typed value; a `Saved recipe` name is checked against the
    /// library list first (TX-T9 U2: a typo is said at once, and a recipe's
    /// shown name is taken for its library name).
    /// A paste of several `lines` while the item field `field` is open
    /// (playtest A4): the first line joins what the field holds and is
    /// committed as that item, the others follow it as items of their
    /// own. `+ Add item` opens again, empty; an edited item closes.
    fn paste_item_lines(
        t: &mut Tab,
        fi: usize,
        field: Field,
        mut input: LineInput,
        lines: &[&str],
        page: usize,
        cx: &mut ToolCx,
    ) {
        let (first, rest) = match lines.split_first() {
            Some((first, rest)) => (*first, rest),
            None => return,
        };
        input.insert(first);
        let text = input.text().to_owned();
        if let Err(e) = Self::commit_field(t, field, &text, cx) {
            // The list is full: nothing was added, the field stays.
            if let Some(f) = t.forms.get_mut(fi) {
                f.edit = Some((field, LineInput::selected(&text)));
            }
            cx.toast(fit(&clean(&e), TOAST_CELLS), ToastLevel::Warn);
            return;
        }
        let (at, mut added) = match field {
            Field::Item(i) => (i.saturating_add(1), 0),
            _ => (usize::MAX, 1),
        };
        added += t.form().insert_items(at, rest);
        if let Some(shown) = t.field_error.take() {
            cx.request(AppRequest::DismissToast(shown));
        }
        let rows = t.rows();
        if let Some(f) = t.forms.get_mut(fi) {
            if field == Field::ItemAdd {
                f.edit = Some((Field::ItemAdd, LineInput::new("")));
            }
            f.clamp(&rows, page);
        }
        let skipped = rest.len().saturating_add(1).saturating_sub(match field {
            Field::Item(_) => added.saturating_add(1),
            _ => added,
        });
        if skipped == 0 {
            cx.toast(
                format!("Added {}", setup::plural(added as u64, "item")),
                ToastLevel::Success,
            );
        } else {
            cx.toast(
                format!(
                    "Added {} · the list is full, {} left out",
                    setup::plural(added as u64, "item"),
                    setup::plural(skipped as u64, "line")
                ),
                ToastLevel::Warn,
            );
        }
    }

    fn commit_field(t: &mut Tab, field: Field, text: &str, _cx: &ToolCx) -> Result<(), String> {
        if field == Field::RuleAdd && t.rule_kind == RuleKind::Recipe {
            // QA-TX9-T2: checked against the list read when the field
            // opened, never an older one.
            let stem = setup::recipe_stem(text, t.recipe_list.as_deref())?;
            return t.form().commit(field, &stem);
        }
        t.form().commit(field, text)
    }

    /// The library list a `Saved recipe` field asked for landed
    /// (QA-TX9-T2): the menu of recipes opens, or (none, or unreadable)
    /// the typed-name field, checked against this list.
    fn recipe_list_landed(
        &mut self,
        request: RequestId,
        reply: &crate::engine::recipe_run::LibraryReply,
        cx: &mut ToolCx,
    ) {
        let crate::engine::recipe_run::LibraryReply::Shelf(list) = reply else {
            return;
        };
        let active = self.active;
        let Some((i, t)) = self
            .tabs
            .iter_mut()
            .enumerate()
            .find(|(_, t)| t.recipe_ask == Some(request))
        else {
            return;
        };
        t.recipe_ask = None;
        if i != active {
            return;
        }
        match list {
            Ok(list) if !list.is_empty() => {
                t.recipe_list = Some(list.clone());
                let (stems, entries) = setup::recipe_menu(list);
                t.recipe_rows = stems;
                cx.request(AppRequest::OpenMenu(entries));
                return;
            }
            Ok(list) => t.recipe_list = Some(list.clone()),
            Err(e) => {
                t.recipe_list = None;
                cx.toast(
                    fit(&format!("Recipe library · {}", clean(e)), TOAST_CELLS),
                    ToastLevel::Warn,
                );
            }
        }
        if let Some(s) = t.form_state() {
            s.edit = Some((Field::RuleAdd, LineInput::new("")));
        }
    }

    fn handle_form(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        let page = self.page_rows;
        let Some(t) = self.tabs.get_mut(self.active) else {
            return Handled::No;
        };
        let rows = t.rows();
        let Some(state) = t.form_state() else {
            return Handled::No;
        };
        state.clamp(&rows, page);
        let field = state.field(&rows);
        // The attack's and the point's own rows are not the setup's.
        let press = match action {
            Action::Confirm => Some(None),
            Action::Key(c) if c.mods == Mods::NONE => match c.key {
                Key::Char(' ') | Key::Enter => Some(None),
                Key::Left => Some(Some(-1)),
                Key::Right => Some(Some(1)),
                _ => None,
            },
            _ => None,
        };
        if press.is_some_and(|step| self.own_field(field, step, cx)) {
            return Handled::Yes;
        }
        let Some(t) = self.tabs.get_mut(self.active) else {
            return Handled::No;
        };
        let step = |t: &mut Tab, d: i64| {
            let rows = t.rows();
            if let Some(s) = t.form_state() {
                s.step(&rows, d, page);
            }
        };
        let activate = |t: &mut Tab, field: Field, cx: &mut ToolCx| {
            // TX-T9 (U2): `Saved recipe` offers the library's recipes as a
            // menu when the list is there; the typed name stays the way in
            // otherwise.
            // QA-TX9-T2: the list is read now, off the UI thread; the menu
            // (or the typed-name field) opens when it lands.
            if field == Field::RuleAdd && t.rule_kind == RuleKind::Recipe {
                if let Some(engine) = cx.engine() {
                    t.recipe_ask =
                        Some(engine.recipe_library(crate::engine::recipe_run::LibraryOp::Shelf));
                    return;
                }
                t.recipe_list = None;
            }
            match t.form().activate(field) {
                Activation::Edit(text) => {
                    if let Some(s) = t.form_state() {
                        s.edit = Some((field, LineInput::selected(&text)));
                    }
                }
                Activation::Done => {
                    if field == Field::Type {
                        Self::check_path(t, cx);
                    }
                }
                Activation::Nothing => {}
            }
        };
        let page_i = i64::try_from(page).unwrap_or(10);
        match action {
            Action::ScrollUp => step(t, -1),
            Action::ScrollDown => step(t, 1),
            Action::PageUp => step(t, -page_i),
            Action::PageDown => step(t, page_i),
            Action::ScrollTop => step(t, i64::MIN / 2),
            Action::ScrollBottom => step(t, i64::MAX / 2),
            Action::Confirm => activate(t, field, cx),
            Action::Paste(text) => {
                let n = t.form().paste_items(text);
                if n == 0 {
                    cx.toast("Paste list items on a list row", ToastLevel::Info);
                } else {
                    cx.toast(
                        format!("Added {}", setup::plural(n as u64, "item")),
                        ToastLevel::Success,
                    );
                }
            }
            Action::Key(chord) => {
                let plain = chord.mods == Mods::NONE;
                let shift =
                    chord.mods.shift && !chord.mods.ctrl && !chord.mods.alt && !chord.mods.super_;
                match chord.key {
                    Key::Char(' ') if plain => activate(t, field, cx),
                    Key::Enter if plain => activate(t, field, cx),
                    Key::Left | Key::Right if plain => {
                        let d = if chord.key == Key::Left { -1 } else { 1 };
                        t.form().cycle(field, d);
                        if field == Field::Type {
                            Self::check_path(t, cx);
                        }
                    }
                    Key::Delete | Key::Backspace if plain => {
                        t.form().delete(field);
                    }
                    Key::Up | Key::Down if shift => {
                        let d = if chord.key == Key::Up { -1 } else { 1 };
                        if let Some(Field::Rule(j)) = t.form().reorder(field, d) {
                            let rows = t.rows();
                            if let (Some(pos), Some(s)) = (
                                rows.iter().position(|r| r.field == Field::Rule(j)),
                                t.form_state(),
                            ) {
                                s.selected = pos;
                            }
                        }
                    }
                    _ => return Handled::No,
                }
            }
            Action::Click(at) | Action::DoubleClick(at) => {
                let Some(HitTarget::Row { row, .. }) = &at.target else {
                    return Handled::Yes;
                };
                let i = usize::try_from(*row).unwrap_or(usize::MAX);
                let Some(r) = rows.get(i) else {
                    return Handled::Yes;
                };
                if !r.selectable() {
                    return Handled::Yes;
                }
                let f = r.field;
                // UX-02-01: a click on the row already selected acts as
                // Enter does (no action is double-click only).
                let again = field == f && t.form_state().is_some_and(|s| s.selected == i);
                if let Some(s) = t.form_state() {
                    s.selected = i;
                }
                let double = matches!(action, Action::DoubleClick(_));
                let act = if double { !self.click_acted } else { again };
                self.click_acted = !double && again;
                if act {
                    if self.own_field(f, None, cx) {
                        return Handled::Yes;
                    }
                    let Some(t) = self.tabs.get_mut(self.active) else {
                        return Handled::Yes;
                    };
                    activate(t, f, cx);
                }
            }
            // Out of the form, back to the row it belongs to.
            Action::Cancel => {
                self.outline_focus();
                if let Some(p) = self.views.get_mut(0) {
                    p.set_focus(TEMPLATE);
                }
                return Handled::Yes;
            }
            _ => return Handled::No,
        }
        let Some(t) = self.tabs.get_mut(self.active) else {
            return Handled::Yes;
        };
        let rows = t.rows();
        if let Some(s) = t.form_state() {
            s.clamp(&rows, page);
        }
        Handled::Yes
    }

    /// The form rows that change the points or the attack type rather than
    /// a value of the setup; `step`: `←`/`→`, `None`: pressed. False: not
    /// one of them.
    fn own_field(&mut self, field: Field, step: Option<i32>, cx: &mut ToolCx) -> bool {
        match (field, step) {
            (Field::Attack, d) => self.cycle_attack_type(d.unwrap_or(1)),
            (Field::EncodeAll, d) => self.step_encode_all(d != Some(-1), cx),
            (Field::Encode, d) => {
                let i = self.tab().map_or(0, Tab::point);
                self.cycle_encoding(i, d.unwrap_or(1));
            }
            (Field::Auto, None) => self.auto_points(false, cx),
            (Field::AutoHeaders, None) => self.auto_points(true, cx),
            (Field::PointsClear, None) => self.clear_points(cx),
            (Field::ScopeRules, None) => cx.request(AppRequest::Run(Box::new(Action::Target(
                crate::tools::target::actions::TargetCmd::ShowScope,
            )))),
            (
                Field::Auto | Field::AutoHeaders | Field::PointsClear | Field::ScopeRules,
                Some(_),
            ) => {}
            _ => return false,
        }
        true
    }

    // ---- results ------------------------------------------------------------

    fn handle_results(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        let page = self.page_rows.max(1);
        let Some(t) = self.tab_mut() else {
            return Handled::No;
        };
        let page_i = i64::try_from(page).unwrap_or(10);
        let before = t.results.selected();
        match action {
            Action::ScrollUp => t.results.step(-1, page),
            Action::ScrollDown => t.results.step(1, page),
            Action::PageUp => t.results.step(-page_i, page),
            Action::PageDown => t.results.step(page_i, page),
            Action::ScrollTop => t.results.select(0, page),
            Action::ScrollBottom => t.results.select(usize::MAX, page),
            Action::Key(chord) if chord.mods == Mods::NONE => match chord.key {
                Key::Up => t.results.step(-1, page),
                Key::Down => t.results.step(1, page),
                _ => return Handled::No,
            },
            // Enter on a result reads its response (`ritual.md` §8).
            Action::Confirm if before.is_some() => {
                self.focus_response();
                return Handled::Yes;
            }
            Action::Click(at) | Action::DoubleClick(at) => match &at.target {
                Some(HitTarget::Row { row, .. }) => {
                    t.results
                        .select(usize::try_from(*row).unwrap_or(usize::MAX), page);
                }
                _ => return Handled::Yes,
            },
            _ => return Handled::No,
        }
        if t.results.selected() != before {
            t.load_tries = 0;
            self.load_selected(cx);
        }
        // A double click on a result reads its response, as Enter does.
        let selected = self.tab().is_some_and(|t| t.results.selected().is_some());
        if matches!(action, Action::DoubleClick(_)) && selected {
            self.focus_response();
        }
        Handled::Yes
    }

    /// Focuses the Results view's response viewer.
    fn focus_response(&mut self) {
        if let Some(p) = self.views.get_mut(Self::set_of(RitualView::Results)) {
            p.set_focus(RESPONSE);
        }
        self.page.keys = false;
        self.msg_response = true;
    }

    /// Focuses results viewer `response` (the only one shown where one
    /// fits).
    fn show_message(&mut self, response: bool) {
        self.page.keys = false;
        self.msg_response = response;
        if let Some(p) = self.views.get_mut(Self::set_of(RitualView::Results)) {
            p.set_focus(if response { RESPONSE } else { REQUEST });
        }
    }

    /// The selected result's request, once loaded.
    fn shown_request(&self) -> Option<(HttpMessage, Target)> {
        let t = self.tab()?;
        let hid = t.results.selected_row()?.history_id?;
        (t.shown == Some(hid)).then_some(())?;
        let target = t.shown_target.clone().or_else(|| t.target.clone())?;
        // The request as stored, whole (the viewer may show it cut).
        Some((t.request.wire()?.clone(), target))
    }

    /// True when the request and response editors show the selected
    /// result (its record has loaded).
    fn shown_result(&self) -> bool {
        self.tab().is_some_and(|t| {
            t.results
                .selected_row()
                .and_then(|r| r.history_id)
                .is_some_and(|hid| t.shown == Some(hid))
        })
    }

    /// Send to Recast from a result row (QC3): at once when its record is
    /// shown, else the record is loaded and the send finishes when it
    /// arrives. Always the row's exact request as sent (payload applied),
    /// in a preloaded Recast tab that is never cast (rule 9).
    fn send_result_to_recast(&mut self, cx: &mut ToolCx) {
        if let Some((request, target)) = self.shown_request() {
            cx.request(AppRequest::SendToRecast { request, target });
            return;
        }
        let Some(t) = self.tab_mut() else {
            return;
        };
        let Some(row) = t.results.selected_row() else {
            cx.toast("Select a result first", ToastLevel::Info);
            return;
        };
        let Some(hid) = row.history_id else {
            cx.toast("No stored exchange for this row", ToastLevel::Info);
            return;
        };
        t.pivot = Some(hid);
        if t.loading.is_none_or(|(_, h)| h != hid) {
            t.load_tries = 0;
        }
        self.load_selected(cx);
    }

    fn result_message_action(&mut self, action: &Action, cx: &mut ToolCx) {
        if matches!(action, Action::SendToRecast) {
            self.send_result_to_recast(cx);
            return;
        }
        let Some((request, target)) = self.shown_request() else {
            let what = if self
                .tab()
                .is_some_and(|t| t.results.selected_row().is_some())
            {
                "Request still loading · try again"
            } else {
                "Select a result first"
            };
            cx.toast(what, ToastLevel::Info);
            return;
        };
        match action {
            Action::SendToRecast => cx.request(AppRequest::SendToRecast { request, target }),
            Action::SendToRitual => {
                let positions = self
                    .tab()
                    .and_then(|t| t.request.editor().selection())
                    .filter(|_| self.panes().focus() == REQUEST)
                    .map(|s| std::iter::once(s.start..s.end).collect())
                    .unwrap_or_default();
                cx.request(AppRequest::SendToRitual {
                    request,
                    target,
                    positions,
                });
            }
            Action::CopyAsHttp => cx.request(AppRequest::Copy {
                text: String::from_utf8_lossy(request.as_bytes()).into_owned(),
                what: "HTTP request",
            }),
            Action::CopyAsCurl => cx.request(AppRequest::Copy {
                text: hexe_core::recast::to_curl(&request, &target),
                what: "curl command",
            }),
            _ => {
                let path = request
                    .request_line()
                    .and_then(|l| l.target)
                    .map(|s| request.span_text(s).into_owned())
                    .filter(|p| p.starts_with('/'))
                    .unwrap_or_else(|| "/".to_owned());
                cx.request(AppRequest::Copy {
                    text: format!("{}{path}", target_label(&target)),
                    what: "URL",
                });
            }
        }
    }

    // ---- QC3: marks, the baseline, outliers ----------------------------------

    /// Shows Results and the table (the marks and jumps act on its rows).
    fn on_table(&mut self) {
        if let Some(t) = self.tab_mut() {
            t.view = RitualView::Results;
        }
        if let Some(p) = self.views.get_mut(Self::set_of(RitualView::Results)) {
            p.set_focus(TABLE);
        }
        self.page.keys = false;
    }

    /// `ritual.mark`: marks the selected result A, then B (again unmarks;
    /// a third is refused), and moves down, as Scanner's rows do.
    fn mark(&mut self, cx: &mut ToolCx) {
        let page = self.page_rows;
        let Some(t) = self.tab_mut() else {
            cx.toast("No attack yet", ToastLevel::Info);
            return;
        };
        let Some(row) = t.results.selected_row() else {
            cx.toast("Select a result to mark", ToastLevel::Info);
            return;
        };
        if t.results.selected_marked().is_none() {
            if t.results.marked() >= 2 {
                cx.toast("Compare takes two · unmark one", ToastLevel::Info);
                return;
            }
            if let Err(why) = scry_row(t.id, row) {
                cx.toast(why, ToastLevel::Info);
                return;
            }
        }
        match t.results.toggle_mark() {
            None => return,
            Some(Toggle::Full) => {
                cx.toast("Compare takes two · unmark one", ToastLevel::Info);
                return;
            }
            Some(Toggle::Marked(Slot::A)) => cx.toast_keys(
                "Marked A · mark another for B · {scry.compare} compares with the selected row",
                ToastLevel::Success,
            ),
            Some(Toggle::Marked(Slot::B)) => cx.toast_keys(
                "Marked B · {scry.compare} compares A and B",
                ToastLevel::Success,
            ),
            Some(Toggle::Unmarked) if t.results.marked() == 0 => {
                cx.toast("Unmarked", ToastLevel::Info);
            }
            Some(Toggle::Unmarked) => {
                cx.toast("Unmarked · the other row is A now", ToastLevel::Info);
            }
        }
        t.results.step(1, page);
        t.load_tries = 0;
        self.load_selected(cx);
    }

    /// `ritual.compare_baseline`: marks the baseline A and the selected
    /// result B, then opens Scry on them (one step).
    fn compare_baseline(&mut self, cx: &mut ToolCx) -> Handled {
        let Some(t) = self.tab_mut() else {
            cx.toast("No attack yet", ToastLevel::Info);
            return Handled::Yes;
        };
        let id = t.id;
        let Some(base) = t.results.baseline_row() else {
            cx.toast(
                "No baseline in this attack · Options › Send the unmodified request first",
                ToastLevel::Info,
            );
            return Handled::Yes;
        };
        if let Err(why) = scry_row(id, base) {
            cx.toast(why, ToastLevel::Info);
            return Handled::Yes;
        }
        match t.results.selected_row() {
            None => {
                cx.toast("Select a result to compare", ToastLevel::Info);
                return Handled::Yes;
            }
            Some(r) if r.baseline => {
                cx.toast(
                    "This is the baseline · select another result",
                    ToastLevel::Info,
                );
                return Handled::Yes;
            }
            Some(r) => {
                if let Err(why) = scry_row(id, r) {
                    cx.toast(why, ToastLevel::Info);
                    return Handled::Yes;
                }
            }
        }
        if !t.results.mark_with_baseline() {
            return Handled::Yes;
        }
        Handled::Instead(Action::ScryOverlay(crate::scry::ScryOverlayCmd::Compare))
    }

    /// Selects the next / previous outlier (wrapping).
    fn jump_outlier(&mut self, forward: bool, cx: &mut ToolCx) {
        self.on_table();
        let page = self.page_rows;
        let Some(t) = self.tab_mut() else {
            return;
        };
        let before = t.results.selected();
        if !t.results.jump_outlier(forward, page) {
            let what = if t.results.outlier_count() == 0 {
                "No outliers in these results"
            } else {
                "No outlier among the rows shown"
            };
            cx.toast(what, ToastLevel::Info);
            return;
        }
        let moved = t.results.selected() != before;
        if moved {
            t.load_tries = 0;
        }
        // The jump lands on what stands out, so show the request that was
        // sent — the payload a byte cast is read by — without a switch;
        // Enter still focuses the response (ritual.md §8,
        // a_finished_byte_cast_shows_the_run_shape).
        self.msg_response = false;
        if moved {
            self.load_selected(cx);
        }
    }

    /// Polls every tab's results for new Canary hits (cheap: the engine
    /// answers from its by-transaction index since a cursor).
    fn poll_canary(&mut self, cx: &ToolCx) {
        let Some(engine) = cx.engine().map(|e| e.canary()) else {
            return;
        };
        for t in &mut self.tabs {
            if t.results.total() > 0 {
                t.results.poll_canary(Some(&engine));
            }
        }
    }

    /// Copy the selected result's payload(s).
    fn copy_payload(&self, cx: &mut ToolCx) {
        let Some(r) = self.tab().and_then(|t| t.results.selected_row()) else {
            cx.toast("Select a result first", ToastLevel::Info);
            return;
        };
        let text: Vec<String> = r
            .payloads
            .iter()
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect();
        cx.request(AppRequest::Copy {
            text: text.join("\n"),
            what: "payload",
        });
    }

    /// Send to Ritual from inside Ritual: the template (or the shown
    /// result request) goes to a new tab, its points and the selection with
    /// it.
    fn send_to_new_tab(&mut self, cx: &mut ToolCx) {
        if self.view() == RitualView::Results {
            self.result_message_action(&Action::SendToRitual, cx);
            return;
        }
        let Some(t) = self.tab() else {
            cx.toast_keys(
                "Nothing to send · {ritual.send_to} on any message",
                ToastLevel::Info,
            );
            return;
        };
        let (request, target) = (t.template.message().clone(), t.target.clone());
        let mut points: Vec<InsertionPoint> = t.points.as_slice().to_vec();
        let selection = t.template.selection();
        let setup = t.setup.clone();
        let i = self.open(request.clone(), target);
        if let Some(sel) = selection {
            if let Ok(p) = InsertionPoint::from_selection(&request, sel) {
                if !points
                    .iter()
                    .any(|q| q.span.start < sel.end && sel.start < q.span.end)
                {
                    points.push(p);
                }
            }
        }
        if let Some(t) = self.tabs.get_mut(i) {
            t.setup = setup;
            if let Ok(set) = InsertionPoints::new(&request, points) {
                t.points = set;
            }
            t.sync_overlays();
            let (id, n) = (t.id, t.points.len());
            cx.toast(format!("Sent to Ritual #{id} · {n} ¤"), ToastLevel::Success);
        }
    }

    /// The pane whose editor last drew at the cell of `at`.
    fn editor_at(&self, at: &MouseAt) -> Option<usize> {
        let t = self.tab()?;
        let p = ratatui::layout::Position::new(at.column, at.row);
        let slots: &[usize] = match t.view {
            RitualView::Results => &[SLOT_REQUEST, SLOT_RESPONSE],
            _ => &[SLOT_TEMPLATE],
        };
        slots.iter().copied().find(|s| {
            t.views
                .get(*s)
                .and_then(|v| *v)
                .is_some_and(|v| v.area.contains(p))
        })
    }

    /// Routes an action to editor `slot` of the active tab.
    fn route_editor(&mut self, slot: usize, action: &Action, cx: &mut ToolCx) -> Handled {
        let Some(t) = self.tab_mut() else {
            return Handled::No;
        };
        // A results viewer: the message role's pane takes it (caret,
        // selection, scrolling, the view).
        if let Some(pane) = t.pane_mut(slot) {
            return if pane.handle(action, cx) {
                Handled::Yes
            } else {
                Handled::No
            };
        }
        let before = (slot == SLOT_TEMPLATE).then(|| t.template.message().clone());
        match t.editor_mut(slot).handle(action) {
            EditorOutcome::Edited => {
                if let Some(before) = before {
                    let dropped = t.follow_edit(&before);
                    if dropped > 0 {
                        let s = if dropped == 1 { "" } else { "s" };
                        let text = format!("Edit removed {dropped} position{s}");
                        t.pos_error = Some(text.clone());
                        cx.toast(text, ToastLevel::Warn);
                    }
                }
                Handled::Yes
            }
            EditorOutcome::Handled => {
                // A click on a point in the template shows its form.
                if slot == SLOT_TEMPLATE && matches!(action, Action::Click(_)) {
                    let at = t.template.cursor();
                    let hit = t
                        .points
                        .iter()
                        .position(|p| p.span.start <= at && at <= p.span.end);
                    if let Some(i) = hit {
                        t.select_point(i);
                    }
                }
                Handled::Yes
            }
            EditorOutcome::Rejected(r) => {
                cx.toast(r.message(), ToastLevel::Info);
                Handled::Yes
            }
            EditorOutcome::Ignored => Handled::No,
        }
    }

    /// The template's bottom bar (F5): a press on it, a `find.*` command
    /// or a menu row while the template has the focus (`focused`), and
    /// typing while one of its fields has the keys. A replace edits the
    /// template, so the points follow it as they follow typing. False
    /// when the action is not the bar's.
    fn template_find(&mut self, action: &Action, focused: bool, cx: &mut ToolCx) -> bool {
        let Some(t) = self.tab_mut() else {
            return false;
        };
        let mine = match action {
            Action::PaneFind { response, .. } => !*response,
            Action::Find(_) | Action::FindPick(_) => focused,
            _ => focused && t.find.typing(),
        };
        if !mine {
            return false;
        }
        let before = t.template.message().clone();
        let revision = t.template.revision();
        let took = t
            .find
            .handle(action, &mut FindSubject::of(&mut t.template), cx);
        if t.template.revision() != revision {
            let dropped = t.follow_edit(&before);
            if dropped > 0 {
                let s = if dropped == 1 { "" } else { "s" };
                let text = format!("Edit removed {dropped} position{s}");
                t.pos_error = Some(text.clone());
                cx.toast(text, ToastLevel::Warn);
            }
        }
        if took && matches!(action, Action::PaneFind { .. }) {
            self.panes_mut().set_focus(TEMPLATE);
        }
        took
    }

    /// The focused pane's editor slot, if it is an editor.
    fn focused_slot(&self) -> Option<usize> {
        if self.page.keys {
            return None;
        }
        let focus = self.panes().focus();
        match (self.view() == RitualView::Results, focus) {
            (false, TEMPLATE) => Some(SLOT_TEMPLATE),
            (true, REQUEST) => Some(SLOT_REQUEST),
            (true, RESPONSE) => Some(SLOT_RESPONSE),
            _ => None,
        }
    }

    /// Work that follows any change: orders of large tables go to a
    /// blocking thread, the baseline's record is read once a response is
    /// shown, and the shown response's lines are compared with it.
    fn pump(&mut self, cx: &mut ToolCx) {
        let engine = cx.engine().cloned();
        let mut moved = false;
        for (i, t) in self.tabs.iter_mut().enumerate() {
            let Some(job) = t.results.take_job() else {
                continue;
            };
            match &engine {
                Some(e) => {
                    let id = e.ritual_work(move || {
                        let (order, shapes) = job.run();
                        RitualWorked::Table { order, shapes }
                    });
                    self.jobs.insert(id, t.id);
                }
                None => {
                    let (order, shapes) = job.run();
                    t.results.land(order, shapes);
                    moved |= i == self.active;
                }
            }
        }
        // The selection also moves without a key: a row that left the list
        // (a Canary reset) hands it on, and the viewers follow.
        if let Some(t) = self.tab_mut() {
            let row = t.results.selected_row().map(|r| (r.baseline, r.index));
            if t.view == RitualView::Results
                && t.viewed.is_some()
                && row.is_some()
                && row != t.viewed
            {
                t.load_tries = 0;
                moved = true;
            }
        }
        if moved {
            self.load_selected(cx);
        }
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.refresh_preview();
            t.compare_lines(engine.as_ref());
        }
    }

    /// What a blocking thread worked out for the view.
    fn on_worked(&mut self, request: RequestId, done: &RitualWorked, cx: &mut ToolCx) {
        match done {
            RitualWorked::Table { order, shapes } => {
                let Some(tab) = self.jobs.remove(&request) else {
                    return;
                };
                let shown = self.tab().map(|t| t.id) == Some(tab);
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) {
                    let row = |t: &Tab| t.results.selected_row().map(|r| (r.baseline, r.index));
                    let before = row(t);
                    t.results.land(order.clone(), shapes.clone());
                    if row(t) != before {
                        t.load_tries = 0;
                    }
                    if shown && t.view == RitualView::Results {
                        self.load_selected(cx);
                    }
                }
            }
            RitualWorked::Lines(lines) => {
                for t in &mut self.tabs {
                    if t.marks_ask == Some(request) {
                        t.marks_ask = None;
                        let marks = lines.clone().map(std::sync::Arc::new);
                        t.response.editor_mut().set_line_marks(marks);
                    }
                }
            }
        }
    }

    fn arm_tick(&mut self, now: Instant) {
        let pending = self.tabs.iter().any(|t| {
            t.template.highlight_pending()
                || t.request.editor().highlight_pending()
                || t.response.editor().highlight_pending()
        });
        if !pending {
            self.tick_due = None;
        } else if self.tick_due.is_none() {
            self.tick_due = Some(now + TICK_EVERY);
        }
    }

    fn handle_cmd(&mut self, cmd: RitualCmd, cx: &mut ToolCx) -> Handled {
        match cmd {
            RitualCmd::TabNew => {
                self.open(HttpMessage::request(Vec::new()), None);
            }
            RitualCmd::TabClose => self.close_or_confirm(None, cx),
            RitualCmd::CloseTabAt(i) => self.close_or_confirm(Some(i), cx),
            RitualCmd::SetEncoding(i, c) => self.set_encoding(i, c),
            RitualCmd::EncodeDefault | RitualCmd::EncodeNone => {
                self.show_section(Section::Attack);
                self.set_encode_all(cmd == RitualCmd::EncodeNone, cx);
            }
            RitualCmd::FormStep(row, fwd) => {
                let Some(t) = self.tabs.get_mut(self.active) else {
                    return Handled::Yes;
                };
                let rows = t.rows();
                let Some(field) = rows.get(row).filter(|r| r.selectable()).map(|r| r.field) else {
                    return Handled::Yes;
                };
                if let Some(s) = t.form_state() {
                    s.selected = row;
                    s.edit = None;
                }
                if let Some(p) = self.views.get_mut(0) {
                    p.set_focus(FORM);
                }
                self.page.keys = false;
                if self.own_field(field, Some(if fwd { 1 } else { -1 }), cx) {
                    return Handled::Yes;
                }
                let Some(t) = self.tabs.get_mut(self.active) else {
                    return Handled::Yes;
                };
                t.form().cycle(field, if fwd { 1 } else { -1 });
                if field == Field::Type {
                    Self::check_path(t, cx);
                }
            }
            RitualCmd::SelectTab(i) => {
                if i < self.tabs.len() {
                    self.active = i;
                    self.target_edit = None;
                    self.page.at = None;
                    self.page.scroll = 0;
                }
            }
            RitualCmd::TabRename => match self.tab() {
                Some(t) => self.rename = Some(LineInput::selected(&t.title())),
                None => cx.toast("No Ritual tab to rename", ToastLevel::Info),
            },
            RitualCmd::TabNext | RitualCmd::TabPrev => {
                self.step_tab(cmd == RitualCmd::TabNext, cx);
            }
            RitualCmd::EditTarget => self.start_target_edit(cx),
            RitualCmd::ViewNext | RitualCmd::ViewPrev => {
                let v = self.view().step(cmd == RitualCmd::ViewNext);
                self.set_view(v);
            }
            RitualCmd::Show(v) => self.set_view(v),
            RitualCmd::AddPoint => {
                self.set_view(RitualView::Positions);
                self.add_point(cx);
            }
            RitualCmd::ClearPoints => self.clear_points(cx),
            RitualCmd::AutoPoints | RitualCmd::AutoPointsHeaders => {
                self.set_view(RitualView::Positions);
                self.auto_points(cmd == RitualCmd::AutoPointsHeaders, cx);
            }
            RitualCmd::AttackType => {
                self.show_section(Section::Attack);
                self.cycle_attack_type(1);
            }
            RitualCmd::Section(s) => self.outline_press(page::Item::Section(s), cx),
            RitualCmd::Pick(p) => self.outline_press(page::Item::Pick(p), cx),
            RitualCmd::RemovePoint(i) => self.remove_point(i),
            RitualCmd::OutlineScroll(down) => {
                let at = self.page.scroll;
                self.page.scroll = if down {
                    at.saturating_add(1)
                } else {
                    at.saturating_sub(1)
                };
            }
            RitualCmd::Outline => {
                self.page.places = false;
                if self.tabs.is_empty() {
                    cx.toast_keys(EMPTY, ToastLevel::Info);
                } else {
                    self.outline_focus();
                }
            }
            RitualCmd::Places => {
                self.page.places = true;
                self.page.keys = false;
            }
            RitualCmd::TabMenu => cx.request(AppRequest::OpenMenu(self.tab_menu())),
            RitualCmd::FilterMenu => match self.tab() {
                Some(t) => {
                    let entries = filter_entries(&t.results);
                    cx.request(AppRequest::OpenMenu(entries));
                }
                None => cx.toast("No attack yet", ToastLevel::Info),
            },
            RitualCmd::Start => self.start(false, cx),
            RitualCmd::PauseResume => self.pause_resume(cx),
            RitualCmd::Cancel => {
                if !self.cancel_attack(cx) {
                    cx.toast("No attack running", ToastLevel::Info);
                }
            }
            RitualCmd::Mark => self.mark(cx),
            RitualCmd::CompareBaseline => return self.compare_baseline(cx),
            RitualCmd::OutlierNext | RitualCmd::OutlierPrev => {
                self.jump_outlier(cmd == RitualCmd::OutlierNext, cx);
            }
            RitualCmd::ShowInteractions => self.show_interactions(None, cx),
            RitualCmd::ShowInteractionsAt(pos) => self.show_interactions(Some(pos), cx),
            RitualCmd::AddRecipeRule(n) => {
                let Some(t) = self.tab_mut() else {
                    return Handled::Yes;
                };
                if let Some(stem) = t.recipe_rows.get(n).cloned() {
                    t.form()
                        .add_rule(ProcessingRule::Recipe(RecipeRule::named(stem.clone())));
                    cx.toast(format!("Added rule Recipe {stem}"), ToastLevel::Success);
                }
            }
            RitualCmd::ShowInteractionsOf(k) => {
                let id = self.tab().and_then(|t| {
                    let row = t.results.selected_row()?;
                    row.oracle.get(k).cloned()
                });
                match id {
                    Some(id) => cx.request(AppRequest::ShowOastPayload(id)),
                    None => cx.toast("No Oracle payload in this result", ToastLevel::Info),
                }
            }
            RitualCmd::SortNext
            | RitualCmd::SortDir
            | RitualCmd::SortBy(_)
            | RitualCmd::Filter(_)
            | RitualCmd::FilterClear => {
                let page = self.page_rows;
                let Some(t) = self.tab_mut() else {
                    return Handled::Yes;
                };
                let before = t.results.selected_row().map(|r| r.index);
                match cmd {
                    RitualCmd::SortNext => t.results.sort_next(),
                    RitualCmd::SortDir => t.results.reverse(),
                    RitualCmd::SortBy(c) => t.results.sort_by(c),
                    RitualCmd::Filter(f) => t.results.toggle(f),
                    _ => t.results.clear_filters(),
                }
                t.results.reveal(page);
                t.view = RitualView::Results;
                // The automatic top-row choice can change with the sort.
                let after = t.results.selected_row().map(|r| r.index);
                if after.is_some() && after != before {
                    t.load_tries = 0;
                    self.load_selected(cx);
                }
            }
        }
        Handled::Yes
    }

    /// [`ToolView::receive`] proper.
    fn take_request(&mut self, request: &AppRequest, cx: &mut ToolCx) -> bool {
        if let AppRequest::RunCast { config, name } = request {
            self.run_cast(config, name, cx);
            self.arm_tick(cx.now());
            return true;
        }
        if let AppRequest::AddPointToRitual {
            request,
            target,
            point,
            new_tab,
        } = request
        {
            self.add_revealed_point(request, target, point, *new_tab, cx);
            self.arm_tick(cx.now());
            return true;
        }
        if let AppRequest::SendFromBrowser { tool, prepared } = request {
            if *tool != crate::engine::bridge::SendTool::Ritual {
                return false;
            }
            let i = self.open(prepared.request.clone(), Some(prepared.target.clone()));
            if let Some(t) = self.tabs.get_mut(i) {
                t.from_browser = Some(format!("browser {}", prepared.provenance.what()));
                cx.toast(
                    format!("Ritual #{} · from the browser · not sent", t.id),
                    ToastLevel::Info,
                );
            }
            self.arm_tick(cx.now());
            return true;
        }
        let AppRequest::SendToRitual {
            request,
            target,
            positions,
        } = request
        else {
            return false;
        };
        let i = self.open(request.clone(), Some(target.clone()));
        let mut problem = None;
        if let Some(t) = self.tabs.get_mut(i) {
            for r in positions {
                let span = Span::new(r.start, r.end);
                let added = InsertionPoint::from_selection(request, span)
                    .and_then(|p| t.points.insert(request, p));
                if let Err(e) = added {
                    problem = Some(e.to_string());
                }
            }
            if let Some(e) = &problem {
                t.pos_error = Some(format!("Selection not added · {e}"));
            }
            t.sync_overlays();
            if let Some(first) = t.points.get(0).map(|p| p.span) {
                t.template.set_cursor(first.end);
            }
            let (id, n) = (t.id, t.points.len());
            match problem {
                Some(_) => cx.toast(
                    format!("Ritual #{id} · selection is not a point"),
                    ToastLevel::Warn,
                ),
                None => cx.toast_keys(sent_toast(id, n), ToastLevel::Success),
            }
        }
        self.arm_tick(cx.now());
        true
    }

    /// [`ToolView::handle`] proper.
    fn handle_action(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        if let Some(h) = self.handle_inputs(action, cx) {
            return h;
        }
        if let Action::Ritual(cmd) = action {
            return self.handle_cmd(*cmd, cx);
        }
        if self.page.keys {
            if let Some(h) = self.outline_keys(action, cx) {
                return h;
            }
        }
        let view = self.view();
        let setup = view != RitualView::Results;
        // The outline's keys: no pane is focused.
        let focus = if self.page.keys {
            usize::MAX
        } else {
            self.panes().focus()
        };
        if setup && self.template_find(action, focus == TEMPLATE, cx) {
            return Handled::Yes;
        }
        if matches!(action, Action::Undo) && setup && self.undo_points(cx) {
            return Handled::Yes;
        }
        match action {
            // A results viewer's exchange verbs act on the exchange it
            // shows (the message role), whatever row the table is on.
            Action::SendToRecast | Action::SendToRitual
                if view == RitualView::Results
                    && matches!(self.focused_slot(), Some(SLOT_REQUEST | SLOT_RESPONSE))
                    && self.tab().is_some_and(|t| t.exchange().run(action, cx)) =>
            {
                return Handled::Yes;
            }
            Action::SendToRitual => {
                self.send_to_new_tab(cx);
                return Handled::Yes;
            }
            Action::Cancel
                if self.tab().is_some_and(|t| t.attack.is_live())
                    && view == RitualView::Results =>
            {
                // Esc does not cancel an attack (too easy to hit); say how.
                cx.toast_keys("Attack running · {ritual.cancel} cancels", ToastLevel::Info);
                return Handled::Yes;
            }
            Action::SendToRecast | Action::CopyAsCurl | Action::CopyAsHttp | Action::CopyUrl
                if view == RitualView::Results =>
            {
                self.result_message_action(action, cx);
                return Handled::Yes;
            }
            Action::SendToRecast => {
                let Some(t) = self.tab() else {
                    cx.toast_keys(
                        "Nothing to send · {ritual.send_to} on any message",
                        ToastLevel::Info,
                    );
                    return Handled::Yes;
                };
                match t.target.clone() {
                    Some(target) => cx.request(AppRequest::SendToRecast {
                        request: t.template.message().clone(),
                        target,
                    }),
                    None => cx.toast("Set the target first", ToastLevel::Info),
                }
                return Handled::Yes;
            }
            Action::Copy if view == RitualView::Results && focus == TABLE => {
                self.copy_payload(cx);
                return Handled::Yes;
            }
            Action::FocusNext | Action::FocusPrev => {
                let forward = matches!(action, Action::FocusNext);
                if !self.tabs.is_empty() && self.outline_tab(forward) {
                    return Handled::Yes;
                }
                return handle_pane_navigation(self.panes_mut(), action);
            }
            Action::Message(cmd) if !setup => {
                self.show_message(cmd.response(self.shown_message()));
                return Handled::Yes;
            }
            _ => {}
        }
        // Mouse on editors: route by geometry.
        match action {
            // The message role's view switch, to its side's results viewer.
            Action::MessageView { response, .. } | Action::PaneFind { response, .. }
                if self.view() == RitualView::Results =>
            {
                let (slot, pane) = if *response {
                    (SLOT_RESPONSE, RESPONSE)
                } else {
                    (SLOT_REQUEST, REQUEST)
                };
                // A press on a viewer's bottom bar: the keys go there.
                if matches!(action, Action::PaneFind { .. }) {
                    self.panes_mut().set_focus(pane);
                    self.page.keys = false;
                }
                return self.route_editor(slot, action, cx);
            }
            Action::ShowInTraffic
                if self.view() == RitualView::Results && self.focused_slot().is_some() =>
            {
                if self.tab().is_some_and(|t| t.exchange().run(action, cx)) {
                    return Handled::Yes;
                }
            }
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                if let Some(slot) = self.editor_at(at) {
                    return self.route_editor(slot, action, cx);
                }
            }
            Action::Drag { from, .. } | Action::DragEnd { from, .. } => {
                return match self.editor_at(from) {
                    Some(slot) => self.route_editor(slot, action, cx),
                    None => Handled::No,
                };
            }
            _ => {}
        }
        if self.tabs.is_empty() {
            return match action {
                // Typing or pasting into the empty tool creates nothing.
                Action::Paste(_) | Action::Key(_) => {
                    if matches!(action, Action::Key(c) if c.text().is_none()) {
                        return Handled::No;
                    }
                    cx.toast_keys(EMPTY, ToastLevel::Info);
                    Handled::Yes
                }
                _ => handle_pane_navigation(self.panes_mut(), action),
            };
        }
        match (setup, focus) {
            // A row's press names its pane, whatever has the keys.
            (true, _) if on_row(action) => self.handle_form(action, cx),
            (false, _) if on_row(action) => self.handle_results(action, cx),
            (true, TEMPLATE) => self.route_editor(SLOT_TEMPLATE, action, cx),
            (true, FORM) => self.handle_form(action, cx),
            (false, TABLE) => self.handle_results(action, cx),
            (false, REQUEST) => self.route_editor(SLOT_REQUEST, action, cx),
            (false, RESPONSE) => self.route_editor(SLOT_RESPONSE, action, cx),
            _ => Handled::No,
        }
    }

    /// True while the response is the results viewer to show (where one
    /// fits): the focused one, else the last one looked at.
    fn shown_message(&self) -> bool {
        match self.panes_of(RitualView::Results) {
            REQUEST => false,
            RESPONSE => true,
            _ => self.msg_response,
        }
    }

    /// Running attacks (for the quit dialog).
    fn running(&self) -> usize {
        self.tabs.iter().filter(|t| t.attack.is_live()).count()
    }

    /// The results table's context menu.
    fn results_menu(&self) -> Menu {
        let t = self.tab();
        let has = t.is_some_and(|t| t.results.selected_row().is_some());
        let loaded = self.shown_request().is_some();
        let why = if has { "loading" } else { "no result" };
        // QC3: Send to Recast loads the record itself when it is not shown.
        let stored = t
            .and_then(|t| t.results.selected_row())
            .is_some_and(|r| r.history_id.is_some());
        let mut entries = vec![
            Item::new(Action::SendToRecast)
                .enabled_if(stored, if has { "not recorded" } else { "no result" })
                .into(),
            Item::new(Action::SendToRitual)
                .enabled_if(loaded, why)
                .into(),
        ];
        // H3: the shown result's request and response.
        let request = (!self.shown_result()).then_some(why);
        let response = request.or(t
            .filter(|t| t.response.editor().message().is_empty())
            .map(|_| "no response"));
        entries.extend(menu::scry_row_entries(request, response));
        entries.extend([
            Entry::Separator,
            Item::new(Action::Copy)
                .label("Copy payload")
                .enabled_if(has, "no result")
                .into(),
        ]);
        // K6: only for attacks with Oracle payloads.
        if let Some(t) = t.filter(|t| t.results.oracle()) {
            let payload = t.results.selected().and_then(|p| t.payload_at(p));
            let ids = t.results.selected_row().map_or(0, |r| r.oracle.len());
            if ids > 1 {
                // Two Oracle sets: a row per set (fold 5), numbered
                // as the Payloads view numbers them.
                let sets: Vec<usize> = t
                    .setup
                    .used_sets(t.points.len())
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.kind == SetKind::Oracle)
                    .map(|(i, _)| i + 1)
                    .collect();
                for k in 0..ids {
                    let label = match sets.get(k) {
                        Some(n) => format!("Show Oracle interactions · set {n}"),
                        None => format!("Show Oracle interactions · payload {}", k + 1),
                    };
                    entries.push(
                        Item::new(Action::Ritual(RitualCmd::ShowInteractionsOf(k)))
                            .label(label)
                            .into(),
                    );
                }
            } else {
                entries.push(
                    Item::new(Action::Ritual(RitualCmd::ShowInteractions))
                        .label("Show Oracle interactions")
                        .enabled_if(payload.is_some(), why_no_payload(has))
                        .into(),
                );
            }
        }
        entries.extend(menu::copy_as_entries((!loaded).then_some(why)));
        if let Some(t) = t {
            entries.extend(scry_entries(t));
            entries.push(filter_submenu(&t.results).into());
        }
        entries.push(Entry::Separator);
        let live = t.is_some_and(|t| t.attack.is_live());
        let paused =
            t.is_some_and(|t| matches!(t.attack, AttackState::Running { paused: true, .. }));
        entries.push(
            Item::new(Action::Ritual(RitualCmd::PauseResume))
                .label(if paused {
                    "Resume attack"
                } else {
                    "Pause attack"
                })
                .enabled_if(live, "not running")
                .into(),
        );
        entries.push(
            Item::new(Action::Ritual(RitualCmd::Cancel))
                .enabled_if(live, "not running")
                .into(),
        );
        Menu::new(entries)
    }
}

/// What the app knows about the Ritual tab: its title, keymap context,
/// `[layout.ritual]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    // What creates the first attack from inside the empty tool.
    const BENCH_HINTS: &[Hint] = &[Hint::new(Action::Ritual(RitualCmd::TabNew), "new attack")];
    use crate::action::Action;
    use crate::action::Category;
    use crate::config::schema::SectionId;
    use crate::keymap::Context;
    use crate::tools::descriptor::{BenchEntry, GoList, PaletteEntry, TabDescriptor};
    use crate::tools::ToolId;
    use std::borrow::Cow;

    const PALETTE: &[PaletteEntry] = &[
        // Pure navigation (user decision 2026-11-27): the tabs, the active
        // one and its view stay; a blank attack is `ritual.tab_new`.
        PaletteEntry::new(
            GoList::Pages,
            1,
            "Ritual",
            Action::SelectTab(ToolId::Ritual.tab()),
        ),
        PaletteEntry::new(
            GoList::Place,
            1,
            "Ritual",
            Action::SelectTab(ToolId::Ritual.tab()),
        ),
    ];
    TabDescriptor {
        title: Cow::Borrowed("Ritual"),
        keymap_context: Some(Context::Ritual),
        layout_key: Cow::Borrowed("ritual"),
        category: Some(Category::Ritual),
        settings_section: Some(SectionId::Editors),
        lens: Cow::Borrowed(&[]),
        bench: Some(BenchEntry::new(
            "Ritual is empty",
            "Attacks built from a request you send here with {ritual.send_to}.",
            BENCH_HINTS,
        )),
        palette: Cow::Borrowed(PALETTE),
    }
};

impl ToolView for Ritual {
    fn id(&self) -> ToolId {
        ToolId::Ritual
    }

    #[cfg(test)]
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    #[cfg(test)]
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn tool_context(&self) -> Option<Context> {
        DESCRIPTOR.keymap_context
    }

    fn tree(&self) -> crate::dispatch::LensTree {
        // ST5: Ritual is dispatched from its tree and drawn from it.
        tree::lens_tree(self)
    }

    fn panes(&self) -> &PaneSet {
        if self.tabs.is_empty() {
            return &self.no_tab;
        }
        self.views
            .get(Self::set_of(self.view()))
            .unwrap_or(&self.no_tab)
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        if self.tabs.is_empty() {
            return &mut self.no_tab;
        }
        let i = Self::set_of(self.view());
        match self.views.get_mut(i) {
            Some(p) => p,
            None => &mut self.no_tab,
        }
    }

    fn side_page(&self) -> Option<crate::shell::bars::SidePage> {
        // P10: the attack's outline stands on the left bar. An empty Ritual
        // has none: the places stay.
        (!self.page.places && !self.tabs.is_empty()).then(|| crate::shell::bars::SidePage {
            entries: page::ENTRIES.to_vec(),
        })
    }

    fn side_entry(
        &self,
        id: &str,
        at: hexe_core::tree::NodeId,
        resolve: &mut Vec<(hexe_core::tree::NodeId, hexe_core::tree::ActionName, Action)>,
    ) -> Option<hexe_core::tree::NodeSpec> {
        page::entry(self, id, at, resolve)
    }

    fn side_focus(&mut self) -> bool {
        if self.tabs.is_empty() || self.editing() {
            return false;
        }
        self.outline_focus();
        true
    }

    fn side_item<'a>(
        &'a self,
        id: &str,
        node: &'a crate::tree::Node,
        view: &'a crate::dispatch::View,
        cx: &'a super::RenderCx<'a>,
    ) -> Option<crate::ui::roles::bar::BarItem<'a>> {
        page::item(self, id, node, view, cx)
    }

    // The places stand on the left bar (the outline is the first thing in
    // the view then): Tab goes places → outline → panes.
    fn focus_at_edge(&self, forward: bool) -> bool {
        let panes = self.panes();
        if self.tabs.is_empty() {
            return if forward {
                panes.focus() + 1 >= panes.specs().len()
            } else {
                panes.focus() == 0
            };
        }
        if forward {
            !self.page.keys && panes.focus() + 1 >= panes.specs().len()
        } else {
            self.page.keys
        }
    }

    fn focus_edge(&mut self, first: bool) {
        if first && !self.tabs.is_empty() {
            self.outline_focus();
            return;
        }
        let n = self.panes().specs().len();
        let pane = if first { 0 } else { n.saturating_sub(1) };
        let _ = self.focus_pane(pane);
    }

    fn pane_rects(&self, area: ratatui::layout::Rect) -> Vec<ratatui::layout::Rect> {
        render::pane_rects(self, area)
    }

    // ---- PL: resizable split panes -------------------------------------
    //
    // Two layouts resize: the setup's template │ form (`views[0]`, also
    // drawn with no tab, shared by every tab) and the run's: boundary 0
    // between the table and what is under it (`results_split`), boundary 1
    // the response's column where there is room for one (`rr_split`).
    // Persisted as `[setup…, table %, left %]`; an old two-number ratio is
    // the setup split's.

    crate::tools::resizable_self!();
    crate::tools::marks_self!();
    crate::tools::lens_data_self!();
    crate::tools::lifecycle_self!();
    crate::tools::modal_self!();
    crate::tools::sources_self!();

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        let mut chain = Vec::with_capacity(3);
        let template = self
            .tab()
            .filter(|t| t.view != RitualView::Results && pane == TEMPLATE);
        if let Some(t) = template {
            chain.extend(crate::ui::roles::message::vim::contexts(&t.template));
        } else if let Some(spec) = self.panes().specs().get(pane) {
            chain.push(spec.context);
        }
        if self.view() == RitualView::Results && pane == TABLE && !self.tabs.is_empty() {
            chain.push(Context::Results);
        }
        chain.push(Context::Ritual);
        chain
    }

    fn focus_chain(&self) -> Vec<Context> {
        // A find field has the keys: a results viewer's or the
        // template's.
        let finding = self.tab().is_some_and(|t| match self.focused_slot() {
            Some(SLOT_REQUEST) => t.request.typing(),
            Some(SLOT_RESPONSE) => t.response.typing(),
            Some(_) => t.find.typing(),
            None => false,
        });
        if self.editing() || finding {
            return vec![Context::TextInput, Context::Ritual];
        }
        if self.page.keys {
            let mut chain = vec![Context::List];
            if self.view() == RitualView::Results {
                chain.push(Context::Results);
            }
            chain.push(Context::Ritual);
            return chain;
        }
        self.pane_chain(self.panes().focus())
    }

    fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        use crate::ui::roles::field::{help, TextField};
        let slot = self.focused_slot();
        if let Some(input) = &mut self.rename {
            return Some(input.into());
        }
        if let Some(input) = &mut self.target_edit {
            return Some(TextField::new(input, help::TARGET));
        }
        let t = self.tabs.get_mut(self.active)?;
        if t.form_edit().is_some() {
            let i = t.form_index();
            let (field, input) = t.forms.get_mut(i)?.edit.as_mut()?;
            let path = matches!(field, Field::Path);
            // Playtest A4: lines pasted into an item are items.
            let items = matches!(field, Field::ItemAdd | Field::Item(_));
            let help = if path { help::PATH } else { help::LINE };
            return Some(TextField::new(input, help).own_paste(items));
        }
        match slot? {
            SLOT_REQUEST => t.request.text_field(),
            SLOT_RESPONSE => t.response.text_field(),
            _ => t.find.text_field(),
        }
    }

    fn focused_title(&self) -> &'static str {
        if self.rename.is_some() {
            return "Rename tab";
        }
        if self.target_edit.is_some() {
            return "Target";
        }
        if self.page.keys {
            return "Attack";
        }
        let panes = self.panes();
        let title = panes.specs().get(panes.focus()).map_or("", |s| s.title);
        match self.tab() {
            Some(t) if title == "Settings" => t.section.title(),
            _ => title,
        }
    }

    fn focused_editor(&self) -> Option<FocusedEditor<'_>> {
        if self.rename.is_some() || self.target_edit.is_some() {
            return None;
        }
        let t = self.tab()?;
        let (editor, context, stem) = match self.focused_slot()? {
            SLOT_TEMPLATE => (&t.template, EditorContext::Ritual, "ritual-template"),
            SLOT_REQUEST => (t.request.editor(), EditorContext::Other, "ritual-request"),
            _ => (t.response.editor(), EditorContext::Other, "ritual-response"),
        };
        Some(FocusedEditor {
            editor,
            context,
            stem,
        })
    }

    fn hints(&self) -> &'static [Hint] {
        if self.rename.is_some() || self.target_edit.is_some() {
            return INPUT_HINTS;
        }
        let Some(t) = self.tab() else {
            return NO_TAB_HINTS;
        };
        if t.form_edit().is_some() {
            return INPUT_HINTS;
        }
        if self.page.keys {
            return match (t.view, t.attack.is_live()) {
                (RitualView::Results, _) => OUTLINE_RUN_HINTS,
                (_, true) => OUTLINE_LIVE_HINTS,
                (_, false) => OUTLINE_HINTS,
            };
        }
        let panes = self.panes();
        if t.view == RitualView::Results && panes.focus() == TABLE && t.results.marked() > 0 {
            return RESULTS_MARKED_HINTS;
        }
        if t.view == RitualView::Results
            && panes.focus() == TABLE
            && t.results.oracle()
            && t.results
                .selected()
                .is_some_and(|p| !t.results.hits_at(p).is_empty())
        {
            return RESULTS_HITS_HINTS;
        }
        let mut hints = panes
            .specs()
            .get(panes.focus())
            .map_or(&[][..], |s| s.hints);
        if t.view == RitualView::Results && hints == RESULTS_HINTS {
            hints = match (
                t.results.baseline_row().is_some(),
                t.results.outlier_count() > 0,
            ) {
                (true, true) => RESULTS_BOTH_HINTS,
                (true, false) => RESULTS_BASE_HINTS,
                (false, true) => RESULTS_ODD_HINTS,
                (false, false) => RESULTS_HINTS,
            };
        }
        if !t.attack.is_live() {
            return hints;
        }
        match (t.view, panes.focus()) {
            (RitualView::Results, _) => hints,
            (_, TEMPLATE) => TEMPLATE_LIVE_HINTS,
            _ => FORM_LIVE_HINTS,
        }
    }

    fn focus_pane(&mut self, pane: usize) -> bool {
        self.target_edit = None;
        self.page.keys = false;
        if self.view() == RitualView::Results && matches!(pane, REQUEST | RESPONSE) {
            self.msg_response = pane == RESPONSE;
        }
        self.panes_mut().set_focus(pane)
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, cx: &mut ToolCx) {
        let page = self.page_rows;
        let view = self.view();
        let Some(t) = self.tab_mut() else {
            return;
        };
        match (view, pane) {
            (RitualView::Results, REQUEST) => {
                t.request.handle(wheel, cx);
            }
            (RitualView::Results, RESPONSE) => {
                t.response.handle(wheel, cx);
            }
            (RitualView::Results, _) => t.results.scroll(i64::from(delta), page),
            (_, TEMPLATE) => {
                t.template.handle(wheel);
            }
            _ => {
                let rows = t.rows();
                if let Some(s) = t.form_state() {
                    let max = rows.len().saturating_sub(page.max(1));
                    let off = i64::try_from(s.offset).unwrap_or(0) + i64::from(delta);
                    s.offset = usize::try_from(off.max(0)).unwrap_or(0).min(max);
                }
            }
        }
    }

    fn point_at(&mut self, at: &MouseAt, cx: &mut ToolCx) {
        if let Some(HitTarget::Label { press, .. }) = &at.target {
            if let Action::Ritual(RitualCmd::SelectTab(i)) = **press {
                if i < self.tabs.len() {
                    self.active = i;
                }
            }
            return;
        }
        if let Some(HitTarget::Row { .. }) = &at.target {
            if self.view() == RitualView::Results {
                self.handle_results(&Action::Click(at.clone()), cx);
            }
            return;
        }
        if let Some(slot) = self.editor_at(at) {
            if let Some(t) = self.tab_mut() {
                t.editor_mut(slot).point_at(at.column, at.row);
            }
        }
    }

    fn context_menu(&self, at: &MenuTarget) -> Option<Menu> {
        if self.rename.is_some() || self.target_edit.is_some() {
            return None;
        }
        if let MenuTarget::Pointer(MouseAt {
            target: Some(HitTarget::Label { .. }),
            ..
        }) = at
        {
            return Some(Menu::new(vec![
                Item::new(Action::Ritual(RitualCmd::TabRename)).into(),
                Item::new(Action::Ritual(RitualCmd::TabClose)).into(),
                Entry::Separator,
                Item::new(Action::Ritual(RitualCmd::TabNew)).into(),
            ]));
        }
        let t = self.tab()?;
        let focus = self.panes().focus();
        if self.page.keys {
            return Some(Menu::new(if t.view == RitualView::Results {
                Self::run_menu(t)
            } else {
                self.points_menu(t)
            }));
        }
        match (t.view, focus) {
            (RitualView::Results, TABLE) => Some(self.results_menu()),
            (v, TEMPLATE) if v != RitualView::Results => {
                let mut entries = vec![
                    Item::new(Action::Ritual(RitualCmd::AddPoint)).into(),
                    Item::new(Action::Ritual(RitualCmd::ClearPoints))
                        .enabled_if(!t.points.is_empty(), "no positions")
                        .into(),
                    Item::new(Action::Ritual(RitualCmd::AutoPoints)).into(),
                    Item::new(Action::Ritual(RitualCmd::AutoPointsHeaders)).into(),
                    Item::new(Action::Ritual(RitualCmd::Start)).into(),
                    Entry::Separator,
                ];
                entries.extend(menu::editor_entries(&t.template, None));
                let m = Menu::new(entries);
                Some(match t.template.caret_cell() {
                    Some(p) => m.at(p),
                    None => m,
                })
            }
            (RitualView::Results, _) => {
                // A results viewer: the message role's rows.
                let pane = if focus == REQUEST {
                    &t.request
                } else {
                    &t.response
                };
                Some(crate::ui::roles::message::menu(
                    pane,
                    &t.exchange(),
                    Vec::new(),
                ))
            }
            // K2: a form's menu names the encoding choices of its point and
            // the whole-attack switch.
            _ => Some(Menu::new(self.points_menu(t))),
        }
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        let mut changed = false;
        let mut page = None;
        let notes = |slot: usize| {
            hits.notes_for(index).find_map(|(s, note)| match note {
                LayoutNote::Area(r) if s == slot => Some(r),
                _ => None,
            })
        };
        let on_rail = notes(page::NOTE_RAIL).is_some();
        changed |= std::mem::replace(&mut self.page.on_rail, on_rail) != on_rail;
        if let Some(r) = notes(page::NOTE_ROWS) {
            self.page.rows = usize::from(r.height);
        }
        self.one_message = notes(SLOT_ONE).is_some();
        let Some(t) = self.tabs.get_mut(self.active) else {
            self.page.keys = false;
            return changed;
        };
        // A pane not drawn has no geometry to route a press by.
        t.views = [None, None, None];
        let lines = page::lines(t, !on_rail).len();
        self.page.scroll = self.page.scroll.min(lines.saturating_sub(self.page.rows));
        for (slot, note) in hits.notes_for(index) {
            match note {
                LayoutNote::Editor(view) => {
                    match t.pane_mut(slot) {
                        Some(p) => {
                            p.set_layout(view);
                        }
                        None => {
                            t.editor_mut(slot).set_view(view);
                        }
                    }
                    if let Some(v) = t.views.get_mut(slot) {
                        *v = Some(view);
                    }
                }
                LayoutNote::Area(rect) if slot == SLOT_ROWS => {
                    page = Some(usize::from(rect.height).max(1));
                }
                LayoutNote::Area(_) => {}
            }
        }
        // The template bar's hits follow the template's bytes.
        changed |= t.find.sync(&mut FindSubject::of(&mut t.template));
        if let Some(p) = page {
            if p != self.page_rows {
                self.page_rows = p;
                changed = true;
            }
        }
        changed
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        match notice {
            // What a results viewer's bottom bar asked for.
            EngineNotice::Find { .. } => {
                for t in &mut self.tabs {
                    t.request.on_engine(notice);
                    t.response.on_engine(notice);
                    t.find
                        .on_engine(notice, &mut FindSubject::of(&mut t.template));
                }
            }
            EngineNotice::Ritual { attack, update, .. } => self.on_update(*attack, update, cx),
            EngineNotice::HistoryRecord { request, result } => {
                self.on_record(*request, result, cx);
            }
            EngineNotice::RitualFile { request, result } => self.on_file(*request, result),
            EngineNotice::RitualWorked { request, done } => self.on_worked(*request, done, cx),
            EngineNotice::RecipeLibrary { request, reply } => {
                self.recipe_list_landed(*request, reply, cx);
            }
            EngineNotice::OastInteraction(_)
            | EngineNotice::OastResync { .. }
            | EngineNotice::OastHits { .. }
            | EngineNotice::OastStatus(_) => {
                self.on_oast(notice, cx);
                self.pump(cx);
                return;
            }
            _ => return,
        }
        self.pump(cx);
        self.arm_tick(cx.now());
    }

    fn receive(&mut self, request: &AppRequest, cx: &mut ToolCx) -> bool {
        let taken = self.take_request(request, cx);
        if taken {
            self.pump(cx);
        }
        taken
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        self.sync_oast(cx);
        self.poll_canary(cx);
        let handled = self.handle_action(action, cx);
        self.pump(cx);
        self.arm_tick(cx.now());
        handled
    }

    fn render(
        &self,
        index: TabId,
        area: ratatui::layout::Rect,
        frame: &mut ratatui::Frame,
        hits: &mut HitMap,
        cx: &super::RenderCx,
    ) {
        render::render(self, index, area, frame, hits, cx);
    }
}

impl crate::tools::Sources for Ritual {
    fn save_source(&self) -> Option<crate::app::save_file::SaveSource> {
        // The shown exchange's messages as stored (the message role).
        self.tab()?.exchange().save_source()
    }

    fn quick_cast_source(&self) -> Result<super::QuickCastSource, &'static str> {
        // QC1: the template pane only (the result viewers are read-only
        // copies of what was sent).
        if self.rename.is_some() || self.target_edit.is_some() {
            return Err(super::QUICK_CAST_NO_REQUEST);
        }
        let t = self.tab().ok_or(super::QUICK_CAST_NO_REQUEST)?;
        if self.focused_slot() != Some(SLOT_TEMPLATE) {
            return Err(super::QUICK_CAST_NO_REQUEST);
        }
        super::QuickCastSource::from_editor(&t.template, t.target.clone()).map_err(|why| {
            if why == super::QUICK_CAST_NO_TARGET {
                super::QUICK_CAST_NO_TARGET_RITUAL
            } else {
                why
            }
        })
    }

    fn payload_note(&self) -> Option<String> {
        self.tab().map(|t| format!("Ritual #{}", t.id))
    }

    fn scry_marks(&self) -> Option<crate::scry::marks::ScryMarks> {
        // QC3: the Results table's rows (a `history_id` each).
        let t = self.tab()?;
        if t.view != RitualView::Results {
            return None;
        }
        Some(crate::scry::marks::ScryMarks {
            marked: t
                .results
                .marked_rows()
                .into_iter()
                .map(|r| scry_row(t.id, r))
                .collect(),
            selected: t.results.selected_row().map(|r| scry_row(t.id, r)),
            mark: Action::Ritual(RitualCmd::Mark),
        })
    }

    fn compare_source(&self, part: super::ComparePart) -> Option<super::CompareSource> {
        let t = self.tab()?;
        let on_table = t.view == RitualView::Results && self.panes().focus() == TABLE;
        if !on_table || !self.shown_result() {
            return None;
        }
        // 1-based, as the table's first column numbers rows (QA-92); the
        // baseline is row 0.
        let row = t.results.selected_row()?;
        let n = if row.baseline {
            0
        } else {
            row.index.saturating_add(1)
        };
        let (ed, what) = match part {
            super::ComparePart::Request => (&t.request, "request"),
            super::ComparePart::Response => (&t.response, "response"),
        };
        // The message as stored, whole (the viewer may show it cut).
        let bytes = ed
            .wire()
            .cloned()
            .unwrap_or_else(|| ed.editor().message().clone());
        (!bytes.is_empty()).then(|| super::CompareSource {
            bytes,
            label: format!("Ritual #{} · {n} {what}", t.id),
            origin: None,
            pasted: false,
        })
    }

    fn finding_source(&self) -> Result<super::findings::source::FindingSource, &'static str> {
        use super::findings::source::{self, FindingSource, SourceExchange};
        use hexe_core::findings::{OriginKind, Side};
        // V3: an attack result, pinned from history by id.
        let t = self.tab().ok_or(source::NO_SOURCE)?;
        if t.view != RitualView::Results {
            return Err("results only");
        }
        let r = t.results.selected_row().ok_or("no result selected")?;
        let hid = r.history_id.ok_or("not recorded")?;
        let target = t.target.clone().ok_or("no target")?;
        if !self.shown_result() {
            return Err(source::LOADING);
        }
        let highlight = match self.panes().focus() {
            REQUEST => source::selection_highlight(
                t.request.editor(),
                Side::Request,
                t.request.editor().message().as_bytes(),
            ),
            RESPONSE => source::selection_highlight(
                t.response.editor(),
                Side::Response,
                t.response.editor().message().as_bytes(),
            ),
            _ => None,
        };
        let src = FindingSource::new(
            SourceExchange::History(hid),
            t.request.editor().message().as_bytes(),
            target,
            OriginKind::Ritual,
            format!("Ritual #{} · {}", t.id, r.index),
        );
        Ok(src.with_highlight(highlight))
    }
}

impl crate::tools::Modal for Ritual {
    fn held(&self) -> Vec<String> {
        match self.running() {
            0 => Vec::new(),
            1 => vec!["1 Ritual attack will stop".to_owned()],
            n => vec![format!("{n} Ritual attacks will stop")],
        }
    }

    /// `[ Add to scope ]` on an out-of-scope confirmation (CQ-4): the
    /// waiting attack is dropped (nothing is sent, and nothing starts by
    /// itself), and the host goes into scope through Target's scope path
    /// (the first include asks, the change is undoable there). The tab is
    /// back where Start was pressed; Start then runs without the question.
    fn on_dialog_extra(&mut self, id: DialogId, _n: u8, cx: &mut ToolCx) {
        let Some(asked) = self.asked.answer(id) else {
            return;
        };
        let Asked::Confirm(attack) = asked else {
            // No other dialog of this tool has an extra button.
            return;
        };
        if let Some(engine) = cx.engine() {
            engine.ritual_discard(attack);
        }
        let Some(t) = self.tabs.iter_mut().find(|t| t.attack.id() == Some(attack)) else {
            return;
        };
        t.attack = AttackState::Idle;
        t.reset_on_start = false;
        t.view = t.started_from;
        match t.target.as_ref().map(|t| t.host.clone()) {
            Some(host) => cx.request(AppRequest::IncludeHost(host)),
            None => cx.toast("Attack not started · nothing sent", ToastLevel::Info),
        }
    }

    fn on_dialog(&mut self, id: DialogId, confirmed: bool, cx: &mut ToolCx) {
        let Some(asked) = self.asked.answer(id) else {
            return;
        };
        match asked {
            Asked::Confirm(id) => {
                if let Some(engine) = cx.engine() {
                    if confirmed {
                        engine.ritual_confirm(id);
                    } else {
                        engine.ritual_discard(id);
                    }
                }
                if !confirmed {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.attack.id() == Some(id)) {
                        t.attack = AttackState::Idle;
                        // UX-01-04: the old results stay.
                        t.reset_on_start = false;
                    }
                    cx.toast("Attack not started · nothing sent", ToastLevel::Info);
                }
            }
            Asked::Close(tab) => {
                if confirmed {
                    if let Some(i) = self.tabs.iter().position(|t| t.id == tab) {
                        self.close(i, cx);
                    }
                }
            }
            Asked::Replace(tab) => {
                if !confirmed {
                    cx.toast("Attack not started · results kept", ToastLevel::Info);
                    return;
                }
                if let Some(i) = self.tabs.iter().position(|t| t.id == tab) {
                    self.active = i;
                    self.start(true, cx);
                }
            }
        }
    }
}

impl crate::tools::Lifecycle for Ritual {
    fn on_show(&mut self, _cx: &mut ToolCx) {
        // Ritual comes back with its outline.
        self.page.places = false;
    }

    fn deadline(&self) -> Option<Instant> {
        [
            self.tick_due,
            self.reload_due,
            self.canary_poll.map(|(at, _)| at),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn on_tick(&mut self, now: Instant, cx: &mut ToolCx) {
        if self.reload_due.is_some_and(|d| d <= now) {
            self.reload_due = None;
            self.load_selected(cx);
        }
        if let Some((at, until)) = self.canary_poll {
            if at <= now {
                self.poll_canary(cx);
                self.pump(cx);
                let next = now + CANARY_EVERY;
                self.canary_poll = (next <= until).then_some((next, until));
            }
        }
        for t in &mut self.tabs {
            t.template.tick();
            t.request.editor_mut().tick();
            t.response.editor_mut().tick();
        }
        self.tick_due = None;
        self.arm_tick(now);
    }
}

impl crate::tools::LensData for Ritual {
    fn context_line<'a>(
        &'a self,
        cx: &super::RenderCx,
    ) -> crate::shell::context_line::ContextLine<'a> {
        render::context_line(self, cx.side_page, cx.show_focus)
    }

    fn strip_row(&self) -> bool {
        true
    }
}

impl crate::tools::Resizable for Ritual {
    fn split_panes(&self) -> &crate::tools::PaneSet {
        ToolView::panes(self)
    }

    fn split_panes_mut(&mut self) -> &mut crate::tools::PaneSet {
        ToolView::panes_mut(self)
    }

    fn split_ratio(&self) -> Vec<u16> {
        let mut v = self.positions_panes().current_ratio();
        v.push(self.results_split.pct());
        v.push(self.rr_split.pct());
        v
    }

    fn restore_split_ratio(&mut self, ratio: &[u16]) {
        if let [a, b, top, rr] = ratio {
            let _ = self.views[0].set_ratio(&[*a, *b]);
            self.results_split.apply(Some(*top));
            self.rr_split.apply(Some(*rr));
        }
    }

    fn split_boundary_horizontal(&self, boundary: usize, area: ratatui::layout::Rect) -> bool {
        match self.view() {
            RitualView::Results => boundary == 0,
            _ => self.positions_panes().stacked_at(area),
        }
    }

    fn resize_split(&mut self, boundary: usize, delta_cells: i32, area: ratatui::layout::Rect) {
        use super::{MIN_PANE_COLS, MIN_PANE_ROWS};
        match self.view() {
            RitualView::Results if boundary == 0 => {
                self.results_split
                    .resize(delta_cells, area.height, MIN_PANE_ROWS);
            }
            RitualView::Results => self.rr_split.resize(delta_cells, area.width, MIN_PANE_COLS),
            _ => self.views[0].resize_boundary(boundary, delta_cells, area),
        }
    }

    fn resize_focused_split(&mut self, delta_cells: i32, area: ratatui::layout::Rect) {
        let focus = self.panes().focus();
        match (self.view(), focus) {
            (RitualView::Results, TABLE) => self.resize_split(0, delta_cells, area),
            (RitualView::Results, RESPONSE) if render::results_wide(area) => {
                self.resize_split(1, -delta_cells, area);
            }
            (RitualView::Results, _) => self.resize_split(0, -delta_cells, area),
            (_, TEMPLATE) => self.resize_split(0, delta_cells, area),
            _ => self.resize_split(0, -delta_cells, area),
        }
    }

    fn toggle_split(&mut self) {
        // Only the setup turns; the run's messages follow the width.
        if self.view() != RitualView::Results {
            self.views[0].toggle_orientation();
        }
    }

    fn reset_split(&mut self, boundary: usize) {
        match self.view() {
            RitualView::Results if boundary == 0 => self.results_split.reset(),
            RitualView::Results => self.rr_split.reset(),
            _ => self.views[0].reset_boundary(boundary),
        }
    }

    // PL2: two saved views — `positions`, the setup (a layout tree, every
    // tab's), and `results` (`[table %, left column %]`). An old `[layout.ritual]` with four
    // numbers holds both and still loads.
    fn layout_views(&self) -> &'static [&'static str] {
        &["positions", "results"]
    }

    fn view_tree(&self, view: usize) -> Option<&super::layout::LayoutTree> {
        if view == 0 {
            self.views.first().map(PaneSet::layout)
        } else {
            None
        }
    }

    fn view_tree_mut(&mut self, view: usize) -> Option<&mut super::layout::LayoutTree> {
        if view == 0 {
            self.views.first_mut().map(PaneSet::layout_mut)
        } else {
            None
        }
    }

    fn view_pair(&self, view: usize) -> (Option<super::Orientation>, Option<Vec<u16>>) {
        let touched = self.results_split.value().is_some() || self.rr_split.value().is_some();
        match view {
            1 if touched => (
                None,
                Some(vec![self.results_split.pct(), self.rr_split.pct()]),
            ),
            _ => (None, None),
        }
    }

    fn apply_view_pair(
        &mut self,
        view: usize,
        orientation: Option<super::Orientation>,
        ratio: Option<&[u16]>,
    ) {
        match (view, ratio) {
            (0, _) => self.apply_split(orientation, ratio),
            (1, Some([top, rr])) => {
                self.results_split.apply(Some(*top));
                self.rr_split.apply(Some(*rr));
            }
            _ => {}
        }
    }

    fn split_persist(&self) -> (Option<super::Orientation>, Option<Vec<u16>>) {
        let p = self.positions_panes();
        let ratio = (p.ratio().is_some()
            || self.results_split.value().is_some()
            || self.rr_split.value().is_some())
        .then(|| self.split_ratio());
        (p.orientation(), ratio)
    }

    fn apply_split(&mut self, orientation: Option<super::Orientation>, ratio: Option<&[u16]>) {
        if let Some(o) = orientation {
            self.views[0].set_orientation(o);
        }
        match ratio {
            // Before PL: the Positions split alone.
            Some([a, b]) => {
                let _ = self.views[0].set_ratio(&[*a, *b]);
            }
            Some([a, b, top, rr]) => {
                let _ = self.views[0].set_ratio(&[*a, *b]);
                self.results_split.apply(Some(*top));
                self.rr_split.apply(Some(*rr));
            }
            // A stale arity is ignored (the defaults stay).
            _ => {}
        }
    }
}

impl crate::tools::Marks for Ritual {
    fn bench_count(&self) -> usize {
        self.tabs.len()
    }
}

/// A positions error short enough for a toast (the pane shows it all).
/// A result row as Scry compares it (QC3): its history transaction,
/// labelled `Ritual #<tab> · <row> <payload>` (the app appends the status
/// once it loads).
fn scry_row(tab: u32, r: &hexe_core::ritual::AttackResult) -> Result<ScryRow, String> {
    let Some(id) = r.history_id else {
        return Err(match &r.error {
            Some(_) => "Nothing recorded for this row · it failed before history".to_owned(),
            None => "Nothing recorded for this row · history is off".to_owned(),
        });
    };
    let what = if r.baseline {
        "0 baseline".to_owned()
    } else {
        format!(
            "{} {}",
            r.index.saturating_add(1),
            results::payloads_text(r, 24)
        )
    };
    Ok(ScryRow::history(id, format!("Ritual #{tab} · {what}")))
}

/// The results menu's Scry rows (QC3): compare with the baseline, mark the
/// row A / B (or unmark it) and compare the marked rows.
fn scry_entries(t: &Tab) -> Vec<Entry> {
    let res = &t.results;
    let row = res.selected_row();
    let recorded = row.is_some_and(|r| r.history_id.is_some());
    let base_ok = res.baseline_row().is_some_and(|b| b.history_id.is_some());
    let mut entries = vec![Entry::Separator];
    let why = if res.baseline_row().is_none() {
        "no baseline"
    } else if row.is_none_or(|r| r.baseline) {
        "select a result"
    } else {
        "not recorded"
    };
    entries.push(
        Item::new(Action::Ritual(RitualCmd::CompareBaseline))
            .label("Compare with baseline")
            .enabled_if(base_ok && recorded && row.is_some_and(|r| !r.baseline), why)
            .into(),
    );
    let mark = Item::new(Action::Ritual(RitualCmd::Mark));
    let mark = match res.selected_marked() {
        Some(slot) => mark.label(format!("Unmark {}", slot.label())),
        None => {
            let next = if res.marked() == 0 { "A" } else { "B" };
            mark.label(format!("Mark as {next} for compare"))
                .enabled_if(
                    res.marked() < 2 && recorded,
                    if res.marked() >= 2 {
                        "two marked"
                    } else {
                        "nothing recorded"
                    },
                )
        }
    };
    entries.push(mark.into());
    let ready = res.marked() == 2 || (res.marked() == 1 && res.selected_marked().is_none());
    entries.push(
        Item::new(Action::ScryOverlay(crate::scry::ScryOverlayCmd::Compare))
            .label(if res.marked() == 1 {
                "Compare A with this row"
            } else {
                "Compare marked rows"
            })
            .enabled_if(ready, "mark two rows")
            .into(),
    );
    entries
}

/// `Filter ▸`: the results filters as toggles.
fn filter_submenu(res: &Results) -> menu::Submenu {
    menu::Submenu::new("Filter", filter_entries(res))
}

/// Every results filter as a toggle (QC3: the run-shape ones first), then
/// the way to clear them.
fn filter_entries(res: &Results) -> Vec<Entry> {
    use self::actions::ResultFilter as F;
    let name = |f: F| match f {
        F::Differs => "Differs from baseline".to_owned(),
        F::Reflected => "Reflected / Canary hit".to_owned(),
        F::Outliers => "Outliers only".to_owned(),
        F::Errors => "Errors".to_owned(),
        F::Matched => "Grep match".to_owned(),
        F::Interactions => "Oracle interactions".to_owned(),
        F::Status(c) => format!("Status {}", c.label()),
    };
    let mut entries: Vec<Entry> = F::CHIPS
        .into_iter()
        .filter(|f| *f != F::Interactions || res.oracle())
        .map(|f| {
            Item::new(Action::Ritual(RitualCmd::Filter(f)))
                .label(name(f))
                .checked(res.is_on(f))
                .into()
        })
        .collect();
    entries.push(Entry::Separator);
    entries.push(
        Item::new(Action::Ritual(RitualCmd::FilterClear))
            .enabled_if(res.filtered(), "no filter on")
            .into(),
    );
    entries
}

/// True for a press on a row of a form or of the table.
fn on_row(action: &Action) -> bool {
    matches!(
        action,
        Action::Click(at) | Action::DoubleClick(at)
            if matches!(at.target, Some(HitTarget::Row { .. }))
    )
}

/// Why the results menu's interactions row is off.
fn why_no_payload(has_row: bool) -> &'static str {
    if has_row {
        "no Oracle payload"
    } else {
        "no result"
    }
}

fn short_error(e: &hexe_core::insertion::InsertionError) -> String {
    use hexe_core::insertion::InsertionError as E;
    match e {
        E::Overlap { .. } => "overlaps another point".to_owned(),
        E::NotOnBoundary { .. } => "splits a character or line break".to_owned(),
        E::OutOfBounds { .. } => "outside the request".to_owned(),
        E::StaleTemplate { .. } => "does not match the template".to_owned(),
        other => other.to_string(),
    }
}

/// What the whole-attack encoding switch shows (K2). The first three are
/// states it steps between; in the last three a step could change
/// nothing, so the row says what is in effect and why it is fixed
/// (QA-2915).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EncodeAll {
    /// Every point has its own default encoding (and for at least one
    /// that is not raw).
    Default,
    /// No point encodes: payloads go in raw (and at least one point's
    /// default would encode).
    None,
    /// Some points were set by hand.
    Mixed,
    /// No points yet: a new point gets its default.
    Empty,
    /// Raw is every point's default, and every point has it (a header
    /// value, a JWT claim, a GraphQL field, a multipart name, raw JSON):
    /// `default` and `none` are the same thing here.
    Raw,
    /// Every point is layered: its layers are its encoding, fixed.
    Layers,
}

impl EncodeAll {
    /// The switch's word.
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Default | Self::Empty => "default",
            Self::None => "none",
            Self::Mixed => "mixed",
            Self::Raw => "raw (the default here)",
            Self::Layers => "fixed layers",
        }
    }

    /// Why a step would change nothing (the toast); `None` when the
    /// switch steps.
    pub(super) fn fixed_why(self) -> Option<&'static str> {
        match self {
            Self::Default | Self::None | Self::Mixed => None,
            Self::Empty => Some("No positions yet · nothing to set"),
            Self::Raw => Some(
                "Payloads go in raw at every point · it is each point's default here · \
                 a point's own row sets another encoding",
            ),
            Self::Layers => Some("Every point has fixed layers · nothing to switch"),
        }
    }

    /// [`Self::fixed_why`] as a menu row's reason (short: the menu cuts
    /// the label to make room for it).
    pub(super) fn fixed_menu_why(self) -> Option<&'static str> {
        match self {
            Self::Default | Self::None | Self::Mixed => None,
            Self::Empty => Some("no positions"),
            Self::Raw => Some("raw by default"),
            Self::Layers => Some("fixed layers"),
        }
    }
}

/// The state of the whole-attack switch for `points` (layered points have
/// fixed layers and do not count).
pub(super) fn encode_all(points: &InsertionPoints) -> EncodeAll {
    if points.is_empty() {
        return EncodeAll::Empty;
    }
    let plain: Vec<&InsertionPoint> = points
        .iter()
        .filter(|p| !matches!(p.encoding, Encoding::Chain(_)))
        .collect();
    if plain.is_empty() {
        return EncodeAll::Layers;
    }
    let at_default = plain
        .iter()
        .all(|p| p.encoding == p.context.default_encoding());
    let raw = plain.iter().all(|p| p.encoding == Encoding::None);
    match (at_default, raw) {
        (true, true) => EncodeAll::Raw,
        (true, false) => EncodeAll::Default,
        (false, true) => EncodeAll::None,
        (false, false) => EncodeAll::Mixed,
    }
}

/// The encodings point `p` can take, its default first (K2: the order
/// `←`/`→`, a click on `‹` `›` and the point's menu share). Empty for a
/// layered point, whose layers are fixed (SC7 §5).
pub(super) fn encoding_choices(p: &InsertionPoint) -> Vec<Encoding> {
    if matches!(p.encoding, Encoding::Chain(_)) {
        return Vec::new();
    }
    let all = [
        p.context.default_encoding(),
        Encoding::None,
        Encoding::UrlForm,
        Encoding::UrlPath,
        Encoding::JsonString,
        Encoding::Cookie,
        Encoding::url_chars(DEFAULT_URL_ENCODE_CHARS),
    ];
    let mut unique: Vec<Encoding> = Vec::new();
    for e in all {
        if !unique.contains(&e) {
            unique.push(e);
        }
    }
    unique
}

/// An encoding as the point's menu names it: the label, `(default)` on the
/// one a new point of this kind gets.
fn encoding_word(e: &Encoding, p: &InsertionPoint) -> String {
    if *e == p.context.default_encoding() {
        format!("{} (default)", e.label())
    } else {
        e.label().to_owned()
    }
}

/// A point's row (K2): its name, where it is, and the encoding to draw in
/// the row's `‹ … ›` control (`None`: the second text already says it all
/// and nothing can be stepped).
pub(super) fn point_parts(p: &InsertionPoint) -> (String, String, Option<&'static str>) {
    let (name, kind) = point_label(p);
    if matches!(p.encoding, Encoding::Chain(_)) || crate::tools::insertion::inside::is_stale(p) {
        return (name, kind, None);
    }
    (
        name,
        p.context.display_label().to_owned(),
        Some(p.encoding.label()),
    )
}

fn point_label(p: &InsertionPoint) -> (String, String) {
    use crate::tools::insertion::inside;
    let name = clean(&p.name.chars().take(64).collect::<String>());
    if inside::is_stale(p) {
        // SC7 §5: the carrier changed under a layered point.
        return (name, "! carrier changed · re-add".to_owned());
    }
    if inside::is_layered(p) {
        // SC7 §5: the chain is the encoding, `cookie.value · base64›json`.
        return (
            name,
            format!(
                "{} · {}",
                p.context.taxonomy(),
                inside::layer_words(p).join("›")
            ),
        );
    }
    (
        name,
        format!("{} · {}", p.context.display_label(), p.encoding.label()),
    )
}

/// Where a result row's request went (QA-2416): its history record's
/// scheme, host and port. The tab's target when it still names that place
/// (keeping its SNI override), else a target built from the record — the
/// tab's target bar may have been edited since the run.
fn record_target(tab: Option<&Target>, s: &hexe_core::history::HistorySummary) -> Target {
    match tab {
        Some(t)
            if t.scheme == s.scheme && t.port == s.port && t.host.eq_ignore_ascii_case(&s.host) =>
        {
            t.clone()
        }
        _ => Target::new(s.scheme, s.host.clone(), s.port),
    }
}
