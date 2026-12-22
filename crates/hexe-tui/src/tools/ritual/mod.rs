//! Ritual (F2 send-to, F3–F5 UI): tabs of attack configurations, each
//! with four sub-views, Positions, Payloads, Options and Results.
//!
//! # Layout
//!
//! ```text
//! tab strip    │ 1 POST /login ↻ │ 2 GET /a │ +
//! view strip    Positions  Payloads  Options  Results     37/300 ⏸ Pause ■ Cancel
//! Positions    Target https://a.test:443            ^L edit
//!              ┏ ▸ Template · 2 ¤ ━━━━━━━━━┓┌ Positions ────────────────┐
//!              ┃ POST /login HTTP/1.1      ┃│ Attack ‹ Single ›         │
//!              ┃ user=¤admin¤&pass=¤x¤     ┃│ [Add point] [Clear points]│
//!              ┃                           ┃│ [Auto points]             │
//!              ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━┛│ 1 user  body param …      │
//! Payloads     one form: set, type, items/fields, processing rules, count
//! Options      one form: concurrency, delay, timeout, retries, redirects,
//!              Content-Length, grep match / extract
//! Results      table (progress, filter chips, sortable header) above the
//!              selected row's request and response (read-only editors)
//! ```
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
#[cfg(test)]
mod qc3_tests;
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

use self::actions::{RitualCmd, RitualView};
use self::form::{Activation, Field, Form, FormState, Row};
use self::results::Results;
use self::setup::{AttackSetup, FileCheck, RuleKind, SetKind, ATTACK_TYPES};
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
use crate::engine::{oracle_warn, EngineNotice, OastHealth, OracleBlock, RequestId, RitualUpdate};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::{Context, Mods};
use crate::menu::{self, Entry, Item, Menu, MenuTarget};
use crate::scry::marks::{ScryRow, Slot, Toggle};
use crate::toast::ToastLevel;
use crate::tools::tab::TabId;
use crate::ui::roles::message::find::{Find, Subject as FindSubject};
use crate::ui::roles::message::{Kind, Pane};

/// Positions: the template editor.
const TEMPLATE: usize = 0;
/// Positions: the point list.
const POINTS: usize = 1;
/// Payloads / Options: the form.
const FORM: usize = 0;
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
/// The list rows of the focused list pane.
const SLOT_ROWS: usize = 10;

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

const TEMPLATE_HINTS: &[Hint] = &[HINT_ADD, HINT_START, HINT_VIEW, HINT_NEW];
const FORM_HINTS: &[Hint] = &[HINT_START, HINT_VIEW, HINT_NEW];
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

const POSITIONS_PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Template",
        context: Context::Editor,
        empty: &[
            "No attack yet",
            "{ritual.send_to} on any message sends it here",
            "The selection becomes a payload position",
        ],
        hints: TEMPLATE_HINTS,
    },
    PaneSpec {
        title: "Positions",
        context: Context::List,
        empty: &["No positions yet", "{ritual.tab_new} opens a blank tab"],
        hints: TEMPLATE_HINTS,
    },
];

const PAYLOADS_PANES: &[PaneSpec] = &[PaneSpec {
    title: "Payloads",
    context: Context::List,
    empty: &[
        "No attack yet",
        "{ritual.send_to} on any message sends it here",
        "{ritual.tab_new} opens a blank tab",
    ],
    hints: FORM_HINTS,
}];

const OPTIONS_PANES: &[PaneSpec] = &[PaneSpec {
    title: "Options",
    context: Context::List,
    empty: &[
        "No attack yet",
        "{ritual.send_to} on any message sends it here",
        "{ritual.tab_new} opens a blank tab",
    ],
    hints: FORM_HINTS,
}];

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
    /// Selected row of the point list ([`ROW_ATTACK`], [`ROW_ENCODE`],
    /// then the points from [`FIRST_POINT`]).
    point_row: usize,
    /// The last positions problem (overlap, stale point), shown in the
    /// Positions pane until the next change.
    pos_error: Option<String>,
    /// BX5: where HEXE's browser got the template (`browser form (POST
    /// multipart)`), named in the Template pane's title.
    from_browser: Option<String>,
    /// Payload sets, options, grep.
    setup: AttackSetup,
    /// Payload set shown in Payloads.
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
    /// The sub-view shown.
    view: RitualView,
    /// Payloads and Options form state.
    forms: [FormState; 2],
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
    /// Loads of the selected row that found nothing yet (results are
    /// written to history in batches, so a fresh row can be a moment
    /// behind its result).
    load_tries: u8,
    /// Editor geometry of the last frame: template, request, response.
    views: [Option<EditorView>; 3],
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
        self.request.set_message(&HttpMessage::request(Vec::new()));
        self.response
            .set_message(&HttpMessage::response(Vec::new()));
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
            point_row: 0,
            pos_error: None,
            setup: AttackSetup::default(),
            set: 0,
            rule_kind: RuleKind::Prefix,
            recipe_rows: Vec::new(),
            recipe_ask: None,
            recipe_list: None,
            view: RitualView::Positions,
            forms: [FormState::default(), FormState::default()],
            attack: AttackState::Idle,
            results: Results::default(),
            request: Pane::new(Kind::Http, host_options(true)),
            response: Pane::new(Kind::Http, host_options(true)),
            loading: None,
            shown: None,
            shown_target: None,
            viewer_note: None,
            load_tries: 0,
            views: [None, None, None],
            oracle: OracleAvail::default(),
            quick_cast: None,
            field_error: None,
            started_from: RitualView::Positions,
            reset_on_start: false,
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
                let target = l.target.map(|s| msg.span_text(s).into_owned());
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

    /// Redraws the point overlays from the points.
    fn sync_overlays(&mut self) {
        let overlays = self
            .points
            .iter()
            .map(|p| Overlay {
                span: p.span,
                kind: OverlayKind::Insertion,
            })
            .collect();
        self.template.set_overlays(overlays);
        self.setup.ensure_sets(self.points.len());
        let need = self.setup.sets_needed(self.points.len());
        self.set = self.set.min(need.saturating_sub(1));
        self.point_row = self.point_row.min(self.points.len() + ROW_ENCODE);
    }

    /// Re-anchors the points after the template changed from `before`
    /// (one edit, recovered by diffing); returns how many were dropped.
    fn follow_edit(&mut self, before: &HttpMessage) -> usize {
        self.points_undo = None;
        let after = self.template.message().clone();
        let (old, new_len) = diff(before.as_bytes(), after.as_bytes());
        let mut kept = Vec::with_capacity(self.points.len());
        let mut dropped = 0;
        for p in self.points.iter() {
            let was_empty = p.span.is_empty();
            let s = shift_span(p.span, old, new_len);
            let s = if was_empty { Span::empty(s.start) } else { s };
            if !was_empty && s.is_empty() {
                dropped += 1;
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
                Err(_) => dropped += 1,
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

    /// Form state of the shown form view.
    fn form_state(&mut self) -> Option<&mut FormState> {
        match self.view {
            RitualView::Payloads => self.forms.get_mut(0),
            RitualView::Options => self.forms.get_mut(1),
            _ => None,
        }
    }

    /// The rows of the shown form view.
    fn rows(&self) -> Vec<Row> {
        match self.view {
            RitualView::Payloads => form::payload_rows(
                &self.setup,
                form::Ctx {
                    points: &self.points,
                    set: self.set,
                    rule_kind: self.rule_kind,
                    oracle_block: self.oracle.block.as_ref(),
                    oracle_warn: self.oracle.warn.as_deref(),
                },
            ),
            RitualView::Options => form::option_rows(&self.setup),
            _ => Vec::new(),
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
    views: [PaneSet; 4],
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
    /// Visible list rows of the last frame (form, points or results).
    page: usize,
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

impl Default for Ritual {
    fn default() -> Self {
        Self {
            views: [
                PaneSet::new(POSITIONS_PANES, Split::Cols(&[60, 40])),
                PaneSet::new(PAYLOADS_PANES, Split::Rows(&[100])),
                PaneSet::new(OPTIONS_PANES, Split::Rows(&[100])),
                PaneSet::new(RESULTS_PANES, Split::Rows(&[50, 25, 25])),
            ],
            no_tab: PaneSet::new(POSITIONS_PANES, Split::Cols(&[60, 40])),
            results_split: SplitPct::new(50),
            rr_split: SplitPct::new(50),
            tabs: Vec::new(),
            active: 0,
            next_id: 1,
            target_edit: None,
            rename: None,
            asked: Questions::default(),
            page: 10,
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

    /// PL: the template │ positions layout (orientation and ratio), drawn
    /// for every tab's Positions view and the no-tab placeholder alike.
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
        if let Some(p) = self.views.get_mut(0) {
            p.set_focus(TEMPLATE);
        }
        self.active
    }

    fn set_view(&mut self, view: RitualView) {
        if let Some(t) = self.tab_mut() {
            t.view = view;
        }
        self.target_edit = None;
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
                t.point_row = i + FIRST_POINT;
                t.sync_overlays();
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
                t.points_undo = (!replaced.is_empty()).then_some(before);
                t.pos_error = None;
                t.sync_overlays();
                if let Some(at) = t.points.iter().position(|p| p == point) {
                    t.point_row = at + FIRST_POINT;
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
                t.points = set;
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
                let replaced = t.points.len();
                t.points = points;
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
            let need = t.setup.sets_needed(t.points.len());
            t.set = t.set.min(need.saturating_sub(1));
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
            t.points.remove(i);
            t.points_undo = None;
            t.pos_error = None;
            t.sync_overlays();
        }
    }

    /// The Positions list's menu (K2): the selected point's encoding
    /// choices (the current one ticked), then the whole-attack switch.
    fn points_menu(&self, t: &Tab) -> Vec<Entry> {
        let mut entries = Vec::new();
        let point = t
            .point_row
            .checked_sub(FIRST_POINT)
            .and_then(|i| t.points.get(i).map(|p| (i, p)));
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
            Item::new(Action::Ritual(RitualCmd::Start)).into(),
        ]);
        entries
    }

    /// Selects point `i`'s bytes in the template and focuses it.
    fn reveal_point(&mut self, i: usize) {
        let Some(t) = self.tab_mut() else {
            return;
        };
        let Some(span) = t.points.get(i).map(|p| p.span) else {
            return;
        };
        if span.is_empty() {
            t.template.set_cursor(span.start);
        } else {
            t.template.set_selection(span);
        }
        if let Some(p) = self.views.get_mut(0) {
            p.set_focus(TEMPLATE);
        }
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
                if no_target {
                    self.set_view(RitualView::Positions);
                    self.start_target_edit(cx);
                    cx.toast("Set the target first · Enter sets it", ToastLevel::Info);
                } else if let Some(b) = t.oracle_refusal(&e) {
                    // `what · next step`, no set prefix (`ritual.md` §6.1).
                    let toast = b.toast();
                    self.set_view(RitualView::Payloads);
                    cx.toast_keys(toast, ToastLevel::Warn);
                } else if set_problem {
                    self.set_view(RitualView::Payloads);
                    cx.toast(fit(&clean(&e), TOAST_CELLS), ToastLevel::Warn);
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
        let id = engine.ritual_start(config);
        if let Some(t) = self.tab_mut() {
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
        if let Some(p) = self.views.get_mut(3) {
            p.set_focus(TABLE);
        }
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
                if let Some(name) = &t.quick_cast {
                    // QC1: say it fired (the tab may be behind an overlay).
                    let text = format!(
                        "Quick Cast: {} · started · {}",
                        fit(&clean(name), 40),
                        setup::plural(*total, "request")
                    );
                    cx.toast(fit(&text, 80), ToastLevel::Success);
                }
                t.attack = AttackState::Running {
                    id: attack,
                    total: *total,
                    progress: AttackProgress {
                        total: *total,
                        ..AttackProgress::default()
                    },
                    paused: false,
                };
            }
            RitualUpdate::Batch {
                results,
                skipped,
                progress,
            } => {
                let full = t.results.unkept() > 0;
                let top_before = t.results.row(0).map(|r| r.index);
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
                // stands, a new top row replaces it in the viewers.
                let on_results = t.view == RitualView::Results;
                let first = t.results.selected().is_none() && t.results.shown() > 0;
                let moved =
                    t.results.auto_selected() && t.results.row(0).map(|r| r.index) != top_before;
                if first && shown && on_results {
                    t.results.select_top(self.page);
                }
                if shown && ((first && on_results) || moved) {
                    t.load_tries = 0;
                    self.load_selected(cx);
                }
            }
            RitualUpdate::Paused { progress, .. } => {
                if let AttackState::Running {
                    progress: p,
                    paused,
                    ..
                } = &mut t.attack
                {
                    *p = *progress;
                    *paused = true;
                }
            }
            RitualUpdate::Resumed => {
                if let AttackState::Running { paused, .. } = &mut t.attack {
                    *paused = false;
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
                    lead = t.results.select_first_outlier(self.page);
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
        let page = self.page;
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
        if t.shown == Some(hid) || t.loading.is_some_and(|(_, h)| h == hid) {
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

    fn step_tab(&mut self, forward: bool) -> bool {
        let n = self.tabs.len();
        let next = if forward {
            self.active + 1
        } else {
            match self.active.checked_sub(1) {
                Some(i) => i,
                None => return false,
            }
        };
        if next >= n {
            return false;
        }
        self.active = next;
        self.target_edit = None;
        self.rename = None;
        true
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
        self.set_view(RitualView::Positions);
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
        let page = self.page;
        let t = self.tabs.get_mut(self.active)?;
        let fi = match t.view {
            RitualView::Payloads => 0,
            RitualView::Options => 1,
            _ => return None,
        };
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
        let page = self.page;
        let Some(t) = self.tabs.get_mut(self.active) else {
            return Handled::No;
        };
        let rows = t.rows();
        let Some(state) = t.form_state() else {
            return Handled::No;
        };
        state.clamp(&rows, page);
        let field = state.field(&rows);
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
                    activate(t, f, cx);
                }
            }
            _ => return Handled::No,
        }
        let rows = t.rows();
        if let Some(s) = t.form_state() {
            s.clamp(&rows, page);
        }
        Handled::Yes
    }

    // ---- points list ----------------------------------------------------------

    fn handle_points(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        let page = self.page.max(1);
        let Some(t) = self.tab_mut() else {
            return Handled::No;
        };
        // The last row: the two fixed rows, then one per point.
        let n = t.points.len() + ROW_ENCODE;
        let row = t.point_row.min(n);
        let page_i = page;
        match action {
            Action::ScrollUp => t.point_row = row.saturating_sub(1),
            Action::ScrollDown => t.point_row = (row + 1).min(n),
            Action::PageUp => t.point_row = row.saturating_sub(page_i),
            Action::PageDown => t.point_row = (row + page_i).min(n),
            Action::ScrollTop => t.point_row = 0,
            Action::ScrollBottom => t.point_row = n,
            Action::Confirm => match row {
                ROW_ATTACK => self.cycle_attack_type(1),
                ROW_ENCODE => self.step_encode_all(true, cx),
                r => self.reveal_point(r - FIRST_POINT),
            },
            Action::Key(chord) if chord.mods == Mods::NONE => match (chord.key, row) {
                (Key::Left, ROW_ATTACK) => self.cycle_attack_type(-1),
                (Key::Right, ROW_ATTACK) => self.cycle_attack_type(1),
                (Key::Left, ROW_ENCODE) => self.step_encode_all(false, cx),
                (Key::Right, ROW_ENCODE) => self.step_encode_all(true, cx),
                (Key::Left, r) => self.cycle_encoding(r - FIRST_POINT, -1),
                (Key::Right, r) => self.cycle_encoding(r - FIRST_POINT, 1),
                (Key::Char(' ') | Key::Enter, ROW_ATTACK) => self.cycle_attack_type(1),
                (Key::Char(' ') | Key::Enter, ROW_ENCODE) => self.step_encode_all(true, cx),
                (Key::Char(' ') | Key::Enter, r) => self.reveal_point(r - FIRST_POINT),
                (Key::Delete | Key::Backspace, r) if r >= FIRST_POINT => {
                    self.remove_point(r - FIRST_POINT);
                }
                _ => return Handled::No,
            },
            Action::Click(at) | Action::DoubleClick(at) => {
                if let Some(HitTarget::Row { row: r, .. }) = &at.target {
                    let r = usize::try_from(*r).unwrap_or(0).min(n);
                    let again = t.point_row == r;
                    t.point_row = r;
                    let double = matches!(action, Action::DoubleClick(_));
                    let act = if double { !self.click_acted } else { again };
                    self.click_acted = !double && again;
                    if act {
                        match r {
                            ROW_ATTACK => self.cycle_attack_type(1),
                            ROW_ENCODE => self.step_encode_all(true, cx),
                            r => self.reveal_point(r - FIRST_POINT),
                        }
                    }
                }
            }
            _ => {
                let _ = cx;
                return Handled::No;
            }
        }
        Handled::Yes
    }

    // ---- results ------------------------------------------------------------

    fn handle_results(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        let page = self.page.max(1);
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
        if let Some(p) = self.views.get_mut(RitualView::Results.index()) {
            p.set_focus(RESPONSE);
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
        if let Some(p) = self.views.get_mut(RitualView::Results.index()) {
            p.set_focus(TABLE);
        }
    }

    /// `ritual.mark`: marks the selected result A, then B (again unmarks;
    /// a third is refused), and moves down, as Scanner's rows do.
    fn mark(&mut self, cx: &mut ToolCx) {
        let page = self.page;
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
        let page = self.page;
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
        if t.results.selected() != before {
            t.load_tries = 0;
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
            RitualView::Positions => &[SLOT_TEMPLATE],
            RitualView::Results => &[SLOT_REQUEST, SLOT_RESPONSE],
            _ => &[],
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
            EditorOutcome::Handled => Handled::Yes,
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
        let focus = self.panes().focus();
        match (self.view(), focus) {
            (RitualView::Positions, TEMPLATE) => Some(SLOT_TEMPLATE),
            (RitualView::Results, REQUEST) => Some(SLOT_REQUEST),
            (RitualView::Results, RESPONSE) => Some(SLOT_RESPONSE),
            _ => None,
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
            RitualCmd::AttackStep(fwd) => {
                if let Some(t) = self.tab_mut() {
                    t.point_row = 0;
                }
                self.cycle_attack_type(if fwd { 1 } else { -1 });
            }
            RitualCmd::EncodeAllStep(fwd) => {
                if let Some(t) = self.tab_mut() {
                    t.point_row = ROW_ENCODE;
                }
                self.step_encode_all(fwd, cx);
            }
            RitualCmd::EncodingStep(i, fwd) => {
                if let Some(t) = self.tab_mut() {
                    t.point_row = (i + FIRST_POINT).min(t.points.len() + ROW_ENCODE);
                }
                self.cycle_encoding(i, if fwd { 1 } else { -1 });
            }
            RitualCmd::SetEncoding(i, c) => self.set_encoding(i, c),
            RitualCmd::EncodeDefault | RitualCmd::EncodeNone => {
                self.set_view(RitualView::Positions);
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
                t.form().cycle(field, if fwd { 1 } else { -1 });
                if field == Field::Type {
                    Self::check_path(t, cx);
                }
            }
            RitualCmd::SelectTab(i) => {
                if i < self.tabs.len() {
                    self.active = i;
                    self.target_edit = None;
                }
            }
            RitualCmd::TabRename => match self.tab() {
                Some(t) => self.rename = Some(LineInput::selected(&t.title())),
                None => cx.toast("No Ritual tab to rename", ToastLevel::Info),
            },
            RitualCmd::TabNext if !self.step_tab(true) => return Handled::Instead(Action::TabNext),
            RitualCmd::TabPrev if !self.step_tab(false) => {
                return Handled::Instead(Action::TabPrev)
            }
            RitualCmd::TabNext | RitualCmd::TabPrev => {}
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
            RitualCmd::AttackType => self.cycle_attack_type(1),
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
                let page = self.page;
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

    /// [`ToolView::handle`] proper.
    fn handle_action(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        if let Some(h) = self.handle_inputs(action, cx) {
            return h;
        }
        if let Action::Ritual(cmd) = action {
            return self.handle_cmd(*cmd, cx);
        }
        let view = self.view();
        let focus = self.panes().focus();
        if view == RitualView::Positions && self.template_find(action, focus == TEMPLATE, cx) {
            return Handled::Yes;
        }
        if matches!(action, Action::Undo) && view == RitualView::Positions && self.undo_points(cx) {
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
                let panes = self.panes_mut();
                return handle_pane_navigation(panes, action);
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
        match (view, focus) {
            (RitualView::Positions, TEMPLATE) => self.route_editor(SLOT_TEMPLATE, action, cx),
            (RitualView::Positions, _) => self.handle_points(action, cx),
            (RitualView::Payloads | RitualView::Options, _) => self.handle_form(action, cx),
            (RitualView::Results, TABLE) => self.handle_results(action, cx),
            (RitualView::Results, REQUEST) => self.route_editor(SLOT_REQUEST, action, cx),
            (RitualView::Results, _) => self.route_editor(SLOT_RESPONSE, action, cx),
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
        let i = self.view().index();
        self.views.get(i).unwrap_or(&self.no_tab)
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        if self.tabs.is_empty() {
            return &mut self.no_tab;
        }
        let i = self.view().index();
        match self.views.get_mut(i) {
            Some(p) => p,
            None => &mut self.no_tab,
        }
    }

    fn pane_rects(&self, area: ratatui::layout::Rect) -> Vec<ratatui::layout::Rect> {
        render::pane_rects(self, area)
    }

    // ---- PL: resizable split panes -------------------------------------
    //
    // Two layouts resize: Positions' template │ positions (`views[0]`, also
    // drawn with no tab, shared by every tab) and Results' table over
    // request │ response (`results_split`, `rr_split`). Persisted as
    // `[positions…, results%, request%]`; an old two-number ratio is the
    // Positions split's.

    crate::tools::resizable_self!();
    crate::tools::marks_self!();
    crate::tools::lens_data_self!();
    crate::tools::lifecycle_self!();
    crate::tools::modal_self!();
    crate::tools::sources_self!();

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        let mut chain = Vec::with_capacity(3);
        if let Some(spec) = self.panes().specs().get(pane) {
            chain.push(spec.context);
        }
        if self.view() == RitualView::Results && pane == TABLE && !self.tabs.is_empty() {
            chain.push(Context::Results);
        }
        chain.push(Context::Ritual);
        chain
    }

    fn focus_chain(&self) -> Vec<Context> {
        let editing = self.rename.is_some()
            || self.target_edit.is_some()
            || self.tab().is_some_and(|t| {
                t.forms.iter().any(|f| f.edit.is_some())
                    && matches!(t.view, RitualView::Payloads | RitualView::Options)
            });
        // A find field has the keys: a results viewer's or the
        // template's.
        let finding = self
            .tab()
            .is_some_and(|t| match (self.view(), self.panes().focus()) {
                (RitualView::Results, REQUEST) => t.request.typing(),
                (RitualView::Results, RESPONSE) => t.response.typing(),
                (RitualView::Positions, TEMPLATE) => t.find.typing(),
                _ => false,
            });
        if editing || finding {
            return vec![Context::TextInput, Context::Ritual];
        }
        self.pane_chain(self.panes().focus())
    }

    fn focused_title(&self) -> &'static str {
        if self.rename.is_some() {
            return "Rename tab";
        }
        if self.target_edit.is_some() {
            return "Target";
        }
        let panes = self.panes();
        panes.specs().get(panes.focus()).map_or("", |s| s.title)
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
        if t.forms.iter().any(|f| f.edit.is_some())
            && matches!(t.view, RitualView::Payloads | RitualView::Options)
        {
            return INPUT_HINTS;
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
        match t.view {
            RitualView::Positions => TEMPLATE_LIVE_HINTS,
            RitualView::Payloads | RitualView::Options => FORM_LIVE_HINTS,
            RitualView::Results => hints,
        }
    }

    fn focus_pane(&mut self, pane: usize) -> bool {
        self.target_edit = None;
        self.panes_mut().set_focus(pane)
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, cx: &mut ToolCx) {
        let page = self.page;
        let view = self.view();
        let Some(t) = self.tab_mut() else {
            return;
        };
        match (view, pane) {
            (RitualView::Positions, TEMPLATE) => {
                t.template.handle(wheel);
            }
            (RitualView::Results, REQUEST) => {
                t.request.handle(wheel, cx);
            }
            (RitualView::Results, RESPONSE) => {
                t.response.handle(wheel, cx);
            }
            (RitualView::Results, _) => t.results.scroll(i64::from(delta), page),
            (RitualView::Payloads | RitualView::Options, _) => {
                let rows = t.rows();
                if let Some(s) = t.form_state() {
                    let max = rows.len().saturating_sub(page.max(1));
                    let off = i64::try_from(s.offset).unwrap_or(0) + i64::from(delta);
                    s.offset = usize::try_from(off.max(0)).unwrap_or(0).min(max);
                }
            }
            (RitualView::Positions, _) => {}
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
        match (t.view, focus) {
            (RitualView::Results, TABLE) => Some(self.results_menu()),
            (RitualView::Positions, TEMPLATE) => {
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
            // K2: the point list's menu names the encoding choices of the
            // selected point and the whole-attack switch.
            (RitualView::Positions, POINTS) => Some(Menu::new(self.points_menu(t))),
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
            _ => Some(Menu::new(vec![
                Item::new(Action::Ritual(RitualCmd::Start)).into(),
                Item::new(Action::Ritual(RitualCmd::ViewNext)).into(),
            ])),
        }
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        let mut changed = false;
        let mut page = None;
        let Some(t) = self.tabs.get_mut(self.active) else {
            return false;
        };
        for (slot, note) in hits.notes_for(index) {
            match note {
                LayoutNote::Editor(view) => {
                    match t.pane_mut(slot) {
                        Some(p) => {
                            p.set_layout(view);
                        }
                        None => t.editor_mut(slot).set_view(view),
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
            if p != self.page {
                self.page = p;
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
            EngineNotice::RecipeLibrary { request, reply } => {
                self.recipe_list_landed(*request, reply, cx);
            }
            EngineNotice::OastInteraction(_)
            | EngineNotice::OastResync { .. }
            | EngineNotice::OastHits { .. }
            | EngineNotice::OastStatus(_) => {
                self.on_oast(notice, cx);
                return;
            }
            _ => return,
        }
        self.arm_tick(cx.now());
    }

    fn receive(&mut self, request: &AppRequest, cx: &mut ToolCx) -> bool {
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

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        self.sync_oast(cx);
        self.poll_canary(cx);
        let handled = self.handle_action(action, cx);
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
        _cx: &super::RenderCx,
    ) -> crate::shell::context_line::ContextLine<'a> {
        render::context_line(self)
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
            RitualView::Results if boundary == 1 => render::results_rr_stacked(area),
            RitualView::Results => true,
            _ => self.positions_panes().stacked_at(area),
        }
    }

    fn resize_split(&mut self, boundary: usize, delta_cells: i32, area: ratatui::layout::Rect) {
        use super::{MIN_PANE_COLS, MIN_PANE_ROWS};
        match self.view() {
            RitualView::Positions => self.views[0].resize_boundary(boundary, delta_cells, area),
            RitualView::Results if boundary == 0 => {
                self.results_split
                    .resize(delta_cells, area.height, MIN_PANE_ROWS);
            }
            RitualView::Results if boundary == 1 => {
                // The span the percentage is laid out over: the messages'
                // row (the classic, uncarved width when side by side).
                let rows = area.height.saturating_sub(
                    u16::try_from(
                        u32::from(area.height) * u32::from(self.results_split.pct()) / 100,
                    )
                    .unwrap_or(area.height),
                );
                if render::results_rr_stacked(area) {
                    self.rr_split.resize(delta_cells, rows, MIN_PANE_ROWS);
                } else {
                    self.rr_split.resize(delta_cells, area.width, MIN_PANE_COLS);
                }
            }
            _ => {}
        }
    }

    fn resize_focused_split(&mut self, delta_cells: i32, area: ratatui::layout::Rect) {
        let focus = self.panes().focus();
        match self.view() {
            RitualView::Positions => {
                let d = if focus == TEMPLATE {
                    delta_cells
                } else {
                    -delta_cells
                };
                self.resize_split(0, d, area);
            }
            RitualView::Results => match focus {
                TABLE => self.resize_split(0, delta_cells, area),
                REQUEST => self.resize_split(1, delta_cells, area),
                _ => self.resize_split(1, -delta_cells, area),
            },
            _ => {}
        }
    }

    fn toggle_split(&mut self) {
        // Only Positions turns; Results' messages follow the width.
        if self.view() == RitualView::Positions {
            self.views[0].toggle_orientation();
        }
    }

    fn reset_split(&mut self, boundary: usize) {
        match self.view() {
            RitualView::Positions => self.views[0].reset_boundary(boundary),
            RitualView::Results if boundary == 0 => self.results_split.reset(),
            RitualView::Results if boundary == 1 => self.rr_split.reset(),
            _ => {}
        }
    }

    // PL2: two saved views — Positions (a layout tree, every tab's) and
    // Results (`[table %, request %]`). An old `[layout.ritual]` with four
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

/// `Filter ▸`: the results filters as toggles (QC3: the run-shape ones
/// first).
fn filter_submenu(res: &Results) -> menu::Submenu {
    use self::actions::ResultFilter;
    let mut entries: Vec<Entry> = [
        (ResultFilter::Differs, "Differs from baseline"),
        (ResultFilter::Reflected, "Reflected / Canary hit"),
        (ResultFilter::Outliers, "Outliers only"),
        (ResultFilter::Errors, "Errors"),
        (ResultFilter::Matched, "Grep match"),
    ]
    .into_iter()
    .map(|(f, label)| {
        Item::new(Action::Ritual(RitualCmd::Filter(f)))
            .label(label)
            .checked(res.is_on(f))
            .into()
    })
    .collect();
    entries.push(
        Item::new(Action::Ritual(RitualCmd::FilterClear))
            .enabled_if(res.filtered(), "no filter on")
            .into(),
    );
    menu::Submenu::new("Filter", entries)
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

/// Labels for an insertion point in the list: `name`, `context · encoding`.
/// The first row of the Positions list: the attack type.
pub(super) const ROW_ATTACK: usize = 0;
/// The second row (K2): the encoding of every point at once.
pub(super) const ROW_ENCODE: usize = 1;
/// The row of the first point.
pub(super) const FIRST_POINT: usize = 2;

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

    /// [`Self::fixed_why`] as the hint under the list while the switch
    /// row is selected.
    pub(super) fn fixed_hint(self) -> Option<&'static str> {
        match self {
            Self::Default | Self::None | Self::Mixed => None,
            Self::Empty => Some("no positions yet"),
            Self::Raw => Some("raw is every point's default here"),
            Self::Layers => Some("every point has fixed layers"),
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
