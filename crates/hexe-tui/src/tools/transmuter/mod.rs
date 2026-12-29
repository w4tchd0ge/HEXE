//! Transmuter (G2): stacked panels. Spec: `docs/ux/transmuter.md`.
//!
//! The tab has two views (TX-T8): this module's **panels** view and the
//! **recipe** view ([`recipe`], `docs/ux/transmuter-recipe.md`). The view
//! switch is the lens context line (the tool's first row); every
//! [`ToolView`] call goes to the view shown.
//!
//! The tool is a column of **panels**, input first. Each panel is a
//! built-in editor showing its bytes as text (editable) or hex
//! (read-only), or the decoded JWT when it holds one. Its bar offers the
//! view chips, the three pickers (*Decode as*, *Encode as*, *Hash with*)
//! and *Smart decode*. Picking a transform on panel `i` sets panel `i`'s
//! transform and puts the result in panel `i + 1`, replacing the panels
//! below. Editing any panel recomputes every panel below
//! it, so the stack is a live chain.
//!
//! # Off the UI thread (G2-UI)
//!
//! A recompute is a [`TransmuteJob`] from one panel down. Small jobs (input
//! up to [`INLINE_MAX`], no decompression, no buffer growing past it) run
//! right here, so typing updates every panel in the same frame. Anything
//! larger is debounced and handed to the engine
//! ([`TransmuterApi::decode`], the blocking pool); the reply arrives through
//! [`ToolView::on_engine`] tagged with its request id. At most one job is
//! in flight: what is asked for meanwhile waits, and when the reply lands
//! it is applied only to the panels nothing changed above since (stale
//! results are dropped), then the waiting job is sent. Panels being
//! recomputed say `working…` and keep their old bytes.
//!
//! # Input
//!
//! Keyboard (chain `[Editor, Transmuter]`): typing edits the focused panel;
//! `Alt+D` / `Alt+E` / `Alt+H` open the pickers, `Alt+S` smart decodes,
//! `Alt+T` cycles text / hex / JWT; Tab moves between panels. Every
//! transform is also a palette action (`Transmuter: Apply Base64 decode`).
//! Mouse: click a chip or picker; the `✕` in an output's title removes the
//! transform that made it; `▲` / `▼` rows show panels scrolled out of
//! view; right click opens the panel menu; the wheel scrolls the panel
//! under the pointer.

pub mod actions;
mod jwt;
pub mod recipe;
mod render;
#[cfg(test)]
mod tests;
pub(crate) mod tree;
#[cfg(test)]
mod tree_tests;

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hexe_core::http::{HttpMessage, Span};
use hexe_core::transmuter::{JwtParts, Transform};
use ratatui::layout::{Position, Rect};

use self::actions::{PanelCmd, PanelView, Picker, TransmuterCmd};
use super::{AppRequest, FocusedEditor, Handled, Hint, PaneSet, PaneSpec, Split, ToolCx, ToolId};
use super::{RenderCx, ToolView};
use crate::action::{Action, MouseAt};
use crate::config::EditorContext;
use crate::editor::{Editor, EditorOptions, EditorOutcome, EditorView, ViewMode};
use crate::engine::transmute::{Steps, TransmuteJob, TransmuteOutput};
use crate::engine::{EngineHandle, EngineNotice, RequestId};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::menu::{self, Entry, Item, Menu, MenuTarget, Submenu};
use crate::shell::context_line::{
    Badge, BadgeKind, ContextLine, Crumb, Item as LineItem, QuickChip,
};
use crate::toast::ToastLevel;
use crate::tools::tab::TabId;
use crate::ui::roles::message::find::{Meta as FindMeta, Subject as FindSubject};
use crate::ui::roles::message::Find;
use recipe::cmd::RecipeCmd;
use recipe::RecipeView;

/// Most panels in the stack (input plus nine outputs).
pub const MAX_PANELS: usize = 10;
/// Jobs whose buffers stay within this many bytes run on the UI thread.
pub const INLINE_MAX: usize = 16 * 1024;
/// How long typing must pause before a large job is sent.
const DEBOUNCE: Duration = Duration::from_millis(120);
/// Smallest panel: border, bar and three rows of text.
pub const PANEL_MIN: u16 = 6;
/// Layout-note slot of the whole tool area.
const SLOT_BODY: usize = 99;
/// Layout-note slots of the panels' bars (`SLOT_BAR + panel`).
const SLOT_BAR: usize = 100;

const INPUT_EMPTY: &[&str] = &[
    "Nothing to decode yet",
    "Type or paste text here",
    "{transmuter.send_to} sends a selection from any message",
];
const OUTPUT_EMPTY: &[&str] = &["No output yet", "Pick a transform in the panel above"];

const fn spec(title: &'static str, empty: &'static [&'static str]) -> PaneSpec {
    PaneSpec {
        title,
        context: Context::Editor,
        empty,
        hints: &[],
    }
}

/// One pane per possible panel; the pane set holds the first `n`.
const PANES: &[PaneSpec] = &[
    spec("Input", INPUT_EMPTY),
    spec("Output 1", OUTPUT_EMPTY),
    spec("Output 2", OUTPUT_EMPTY),
    spec("Output 3", OUTPUT_EMPTY),
    spec("Output 4", OUTPUT_EMPTY),
    spec("Output 5", OUTPUT_EMPTY),
    spec("Output 6", OUTPUT_EMPTY),
    spec("Output 7", OUTPUT_EMPTY),
    spec("Output 8", OUTPUT_EMPTY),
    spec("Output 9", OUTPUT_EMPTY),
];

const HINT_EXPAND: Hint = Hint::new(Action::ExpandSelection, "expand");
const HINT_SMART: Hint = Hint::new(Action::Transmuter(TransmuterCmd::SmartDecode), "smart");
const HINT_DECODE: Hint = Hint::new(
    Action::Transmuter(TransmuterCmd::Picker(Picker::Decode)),
    "decode",
);
const HINT_ENCODE: Hint = Hint::new(
    Action::Transmuter(TransmuterCmd::Picker(Picker::Encode)),
    "encode",
);
const HINT_HASH: Hint = Hint::new(
    Action::Transmuter(TransmuterCmd::Picker(Picker::Hash)),
    "hash",
);
const HINT_VIEW: Hint = Hint::new(Action::Transmuter(TransmuterCmd::CycleView), "view");

const CONTENT_HINTS: &[Hint] = &[HINT_SMART, HINT_DECODE, HINT_ENCODE, HINT_HASH];
const SELECTION_HINTS: &[Hint] = &[HINT_EXPAND, HINT_SMART, HINT_DECODE, HINT_ENCODE];
const JWT_HINTS: &[Hint] = &[HINT_VIEW, HINT_DECODE, HINT_ENCODE, HINT_HASH];
const EMPTY_HINTS: &[Hint] = &[];

/// Reason on menu rows that need a transform to remove.
const NO_TRANSFORM: &str = "no transform";
/// Reason on the JWT view row without a JWT.
const NO_JWT: &str = "no JWT here";
/// Reason on "Send to the input" in the Input's own menu.
const IS_INPUT: &str = "this is the input";

/// What the Transmuter needs from the engine, as a trait so tests can answer
/// with a fake ([`EngineHandle`] is the real one).
pub trait TransmuterApi {
    /// Runs `job` off the UI thread; the answer arrives as
    /// [`EngineNotice::Transmuted`] with the returned id.
    fn transmute(&self, job: TransmuteJob) -> RequestId;
}

impl TransmuterApi for EngineHandle {
    fn transmute(&self, job: TransmuteJob) -> RequestId {
        EngineHandle::transmute(self, job)
    }
}

/// Where a panel's bytes stand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Up to date.
    Ready,
    /// Being recomputed (the old bytes stay until the result lands).
    Pending,
    /// The transform that makes it failed; the reason.
    Failed(String),
    /// A transform further up failed.
    Blocked,
}

/// One panel of the stack.
#[derive(Debug)]
pub struct Panel {
    /// The bytes, as text or hex.
    text: Editor,
    /// How they are shown.
    view: PanelView,
    /// What turns this panel into the next one.
    transform: Option<Transform>,
    /// Whether the bytes are current.
    state: State,
    /// The JWT these bytes hold, if any.
    jwt: Option<Box<JwtParts>>,
    /// The JWT view's text, read-only.
    jwt_text: Option<Editor>,
    /// Find and replace over the bytes shown (PT042-A P6, the message
    /// role's bar).
    find: Find,
}

/// Editor options for a panel shown as `mode`.
fn panel_options(mode: ViewMode) -> EditorOptions {
    EditorOptions {
        line_numbers: false,
        wrap: true,
        show_status: false,
        mode,
        // No message: vim mode is for those.
        modal: false,
        ..EditorOptions::default()
    }
}

impl Panel {
    fn new(bytes: Vec<u8>, state: State) -> Self {
        Self {
            text: Editor::new(HttpMessage::request(bytes))
                .with_options(panel_options(ViewMode::Text)),
            view: PanelView::Text,
            transform: None,
            state,
            jwt: None,
            jwt_text: None,
            find: Find::default(),
        }
    }

    /// The bar's find state.
    fn find(&self) -> &Find {
        &self.find
    }

    /// The panel has a find bar: there is something to search.
    fn barred(&self) -> bool {
        !self.bytes().is_empty()
    }

    /// A field of the bar has the keys.
    fn typing(&self) -> bool {
        self.barred() && self.find.typing()
    }

    /// The bytes shown can be edited: the bar offers replace. Hex and JWT
    /// are views to read.
    fn editable(&self) -> bool {
        self.view == PanelView::Text
    }

    /// What the bar says beside the field.
    fn meta(&self) -> FindMeta {
        FindMeta {
            size: self.bytes().len(),
            time: None,
        }
    }

    /// The bar and what it acts on.
    fn find_parts(&mut self) -> (&mut Find, FindSubject<'_>) {
        let editable = self.editable();
        let editor = match (&self.view, &mut self.jwt_text) {
            (PanelView::Jwt, Some(j)) => j,
            _ => &mut self.text,
        };
        let subject = FindSubject {
            editable,
            ..FindSubject::of(editor)
        };
        (&mut self.find, subject)
    }

    /// The bytes.
    pub fn bytes(&self) -> &[u8] {
        self.text.message().as_bytes()
    }

    /// The editor on screen (the JWT text in the JWT view).
    fn editor(&self) -> &Editor {
        match (&self.view, &self.jwt_text) {
            (PanelView::Jwt, Some(j)) => j,
            _ => &self.text,
        }
    }

    fn editor_mut(&mut self) -> &mut Editor {
        match (&self.view, &mut self.jwt_text) {
            (PanelView::Jwt, Some(j)) => j,
            _ => &mut self.text,
        }
    }

    /// Replaces the bytes as one undoable edit (Send to Transmuter: typed
    /// input must survive a stray send, UX review 8.2 #1). An empty panel
    /// needs no undo step.
    fn replace_undoably(&mut self, bytes: &[u8]) {
        let len = self.bytes().len();
        if len == 0 || self.bytes() == bytes {
            self.set_bytes(bytes.to_vec());
            return;
        }
        if self.text.apply_edit(Span::new(0, len), bytes).is_err() {
            self.set_bytes(bytes.to_vec());
        }
    }

    /// Replaces the bytes (keeps caret and scroll when they are the same).
    fn set_bytes(&mut self, bytes: Vec<u8>) {
        if self.bytes() != bytes.as_slice() {
            self.text.set_message(HttpMessage::request(bytes));
        }
    }

    fn set_view(&mut self, view: PanelView) {
        let view = if view == PanelView::Jwt && self.jwt_text.is_none() {
            PanelView::Text
        } else {
            view
        };
        self.view = view;
        let mode = if view == PanelView::Hex {
            ViewMode::Hex
        } else {
            ViewMode::Text
        };
        let mut opts = self.text.options();
        if opts.mode != mode {
            opts.mode = mode;
            self.text.set_options(opts);
        }
    }

    fn set_jwt(&mut self, jwt: Option<Box<JwtParts>>, now: i64) {
        let same = match (&self.jwt, &jwt) {
            (Some(a), Some(b)) => a == b,
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.jwt_text = jwt.as_ref().map(|j| {
            Editor::new(HttpMessage::request(jwt::jwt_text(j, now).into_bytes())).with_options(
                EditorOptions {
                    read_only: true,
                    ..panel_options(ViewMode::Text)
                },
            )
        });
        self.jwt = jwt;
        if self.view == PanelView::Jwt && self.jwt_text.is_none() {
            self.set_view(PanelView::Text);
        }
    }

    /// The panel's view.
    pub fn view(&self) -> PanelView {
        self.view
    }

    /// The transform below it.
    pub fn transform(&self) -> Option<Transform> {
        self.transform
    }

    /// Its state.
    pub fn state(&self) -> &State {
        &self.state
    }

    /// Whether it holds a JWT.
    pub fn has_jwt(&self) -> bool {
        self.jwt.is_some()
    }
}

/// A recompute someone asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Want {
    /// The panel it starts from.
    from: usize,
    /// Smart decode (guess the chain) rather than the panels' transforms.
    smart: bool,
}

/// Recompute bookkeeping (module docs).
#[derive(Debug, Default)]
struct Jobs {
    /// The job the engine is running.
    in_flight: Option<(RequestId, Want)>,
    /// The job to send once nothing is in flight and `due` has passed.
    wanted: Option<Want>,
    /// When `wanted` may be sent (debounce).
    due: Option<Instant>,
}

/// Which view the tab shows (TX-T8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TxView {
    /// The panel stack.
    #[default]
    Panels,
    /// The recipe view.
    Recipe,
}

/// The Transmuter tool.
#[derive(Debug)]
pub struct Transmuter {
    /// The view shown.
    view: TxView,
    /// The recipe view's state (session only).
    recipe: RecipeView,
    panes: PaneSet,
    panels: Vec<Panel>,
    /// First panel shown when they do not all fit.
    top: usize,
    /// Height of the tool area at the last frame.
    body_h: u16,
    /// A picker the next menu shows instead of the panel menu.
    picker: Option<Picker>,
    /// Each panel's editor geometry at the last frame.
    views: Vec<Option<EditorView>>,
    /// Each panel's bar at the last frame.
    bars: Vec<Option<Rect>>,
    jobs: Jobs,
}

impl Default for Transmuter {
    fn default() -> Self {
        Self {
            view: TxView::Panels,
            recipe: RecipeView::default(),
            panes: PaneSet::new(pane_specs(1), Split::Rows(&[100])),
            panels: vec![Panel::new(Vec::new(), State::Ready)],
            top: 0,
            body_h: 0,
            picker: None,
            views: Vec::new(),
            bars: Vec::new(),
            jobs: Jobs::default(),
        }
    }
}

/// The first `n` pane specs.
fn pane_specs(n: usize) -> &'static [PaneSpec] {
    PANES.get(..n.clamp(1, MAX_PANELS)).unwrap_or(PANES)
}

/// Seconds since the Unix epoch now (for `exp`).
fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// `12 B`, `4.0 KiB`, `10.0 MiB`.
pub fn size_label(n: usize) -> String {
    const KIB: f64 = 1024.0;
    // Display only: precision loss above 2^52 bytes is irrelevant.
    #[allow(clippy::cast_precision_loss)]
    let f = n as f64;
    if n < 1024 {
        format!("{n} B")
    } else if f < KIB * KIB {
        format!("{:.1} KiB", f / KIB)
    } else {
        format!("{:.1} MiB", f / (KIB * KIB))
    }
}

/// Which panels are on screen in an area `height` rows tall: the first,
/// how many, and whether `▲` / `▼` rows are needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// First panel shown.
    pub start: usize,
    /// Panels shown.
    pub count: usize,
    /// Whether rows for `▲ n above` / `▼ n below` are reserved.
    pub scrolls: bool,
}

/// The window over `n` panels with `focus` visible, starting near `top`.
pub fn window(n: usize, focus: usize, top: usize, height: u16) -> Window {
    let n = n.max(1);
    let fits = usize::from(height / PANEL_MIN);
    if n <= fits.max(1) {
        return Window {
            start: 0,
            count: n,
            scrolls: false,
        };
    }
    let focus = focus.min(n - 1);
    let place = |cap: usize| {
        let cap = cap.max(1);
        let mut start = top.min(n - cap.min(n));
        if focus < start {
            start = focus;
        } else if focus >= start + cap {
            start = focus + 1 - cap;
        }
        (start, cap.min(n - start))
    };
    // A window at either end needs one arrow row, one in the middle two
    // (UX review 8.2 #2: no blank row for an arrow that is not drawn).
    let (start, count) = place(usize::from(height.saturating_sub(1) / PANEL_MIN));
    let arrows = usize::from(start > 0) + usize::from(start + count < n);
    let (start, count) = if arrows <= 1 {
        (start, count)
    } else {
        place(usize::from(height.saturating_sub(2) / PANEL_MIN))
    };
    Window {
        start,
        count,
        scrolls: true,
    }
}

impl Transmuter {
    /// The panels, input first.
    #[cfg(test)]
    pub fn panels(&self) -> &[Panel] {
        &self.panels
    }

    /// The focused panel's index.
    fn focus(&self) -> usize {
        self.panes.focus().min(self.panels.len().saturating_sub(1))
    }

    /// Rebuilds the pane set after the number of panels changed, keeping
    /// focus (clamped).
    fn sync_panes(&mut self) {
        let focus = self.panes.focus();
        let n = self.panels.len().clamp(1, MAX_PANELS);
        if self.panes.specs().len() != n {
            self.panes = PaneSet::new(pane_specs(n), Split::Rows(&[100]));
        }
        self.panes.set_focus(focus.min(n - 1));
        self.views.truncate(n);
        self.bars.truncate(n);
        self.ensure_top();
    }

    fn set_focus(&mut self, panel: usize) {
        self.panes
            .set_focus(panel.min(self.panels.len().saturating_sub(1)));
        self.ensure_top();
    }

    /// Scrolls the stack so the focused panel is shown.
    fn ensure_top(&mut self) {
        if self.body_h > 0 {
            self.top = window(self.panels.len(), self.focus(), self.top, self.body_h).start;
        }
    }

    /// The panel whose editor last drew at `at`.
    fn panel_at(&self, at: &MouseAt) -> Option<usize> {
        if let Some(HitTarget::Pane { pane, .. }) = at.target {
            return Some(pane);
        }
        let p = Position::new(at.column, at.row);
        self.views
            .iter()
            .position(|v| v.is_some_and(|v| v.area.contains(p)))
    }

    // ---- recomputing ------------------------------------------------------

    /// The job for `w` from the panels as they are now.
    fn job_for(&self, w: Want) -> Option<TransmuteJob> {
        let input = self.panels.get(w.from)?.text.message().clone();
        let steps = if w.smart {
            Steps::Smart
        } else {
            Steps::Fixed(
                self.panels
                    .iter()
                    .skip(w.from)
                    .map_while(|p| p.transform)
                    .collect(),
            )
        };
        Some(TransmuteJob { input, steps })
    }

    /// Recomputes from panel `w.from` down (module docs).
    fn want(&mut self, w: Want, cx: &mut ToolCx) {
        // A smart decode still waiting on this same panel is not given up
        // because the panel changed meanwhile: it runs on the new bytes
        // (QA G2: typing during the debounce used to drop it silently).
        let smart_pending = [self.jobs.wanted, self.jobs.in_flight.map(|(_, f)| f)]
            .into_iter()
            .flatten()
            .any(|p| p.smart && p.from == w.from);
        let w = Want {
            smart: w.smart || smart_pending,
            ..w
        };
        let pending = [self.jobs.wanted, self.jobs.in_flight.map(|(_, f)| f)]
            .into_iter()
            .flatten()
            .map(|p| p.from)
            .min();
        // An earlier recompute is pending: it covers this panel too, so
        // wait for it, then run this one.
        if pending.is_some_and(|p| p < w.from) {
            match self.jobs.wanted {
                // (`w` already carries a same-panel smart request.)
                Some(q) if q.from < w.from => {}
                _ => self.jobs.wanted = Some(w),
            }
            self.mark_pending(w.from);
            self.jobs.due = Some(cx.now() + DEBOUNCE);
            return;
        }
        if self.block_if_stuck(w.from) {
            return;
        }
        // Nothing earlier is pending: this supersedes whatever is.
        let Some(job) = self.job_for(w) else {
            return;
        };
        if let Some(out) = job.run_bounded(INLINE_MAX) {
            // Done here: a reply to the job in flight is now stale.
            self.jobs.wanted = None;
            self.jobs.due = None;
            self.jobs.in_flight = None;
            self.apply_output(w, out, None, cx);
            return;
        }
        // The job in flight (if any) keeps running; its reply is dropped
        // when it lands and this one is sent then (one at a time).
        self.mark_pending(w.from);
        self.jobs.wanted = Some(w);
        self.jobs.due = Some(cx.now() + DEBOUNCE);
    }

    /// A failed or blocked panel has no bytes to work on: everything below
    /// it waits for the step above. True if panel `from` is such a panel.
    fn block_if_stuck(&mut self, from: usize) -> bool {
        let stuck = self
            .panels
            .get(from)
            .is_some_and(|p| matches!(p.state, State::Failed(_) | State::Blocked));
        if stuck {
            for p in self.panels.iter_mut().skip(from + 1) {
                p.set_bytes(Vec::new());
                p.state = State::Blocked;
            }
        }
        stuck
    }

    fn mark_pending(&mut self, from: usize) {
        for p in self.panels.iter_mut().skip(from + 1) {
            p.state = State::Pending;
        }
    }

    /// Sends the wanted job if nothing is in flight.
    fn dispatch(&mut self, api: Option<&dyn TransmuterApi>) {
        if self.jobs.in_flight.is_some() {
            return;
        }
        let Some(w) = self.jobs.wanted else {
            return;
        };
        let Some(api) = api else {
            // No engine yet: `on_attach` sends it (no busy timer meanwhile).
            self.jobs.due = None;
            return;
        };
        self.jobs.wanted = None;
        self.jobs.due = None;
        // The job in flight may have failed the panel this one starts
        // from (QA G2: it used to run on the failed panel's empty bytes and
        // mark the panels below Ready).
        if self.block_if_stuck(w.from) {
            return;
        }
        if let Some(job) = self.job_for(w) {
            let id = api.transmute(job);
            self.jobs.in_flight = Some((id, w));
        }
    }

    /// The engine answered request `id`.
    pub fn on_decoded(
        &mut self,
        id: RequestId,
        result: &Result<Box<TransmuteOutput>, String>,
        api: Option<&dyn TransmuterApi>,
        cx: &mut ToolCx,
    ) {
        let Some((current, w)) = self.jobs.in_flight else {
            return;
        };
        if current != id {
            return; // superseded
        }
        self.jobs.in_flight = None;
        match result {
            Ok(out) => match self.jobs.wanted {
                // Changed at or above where it started: stale.
                Some(q) if q.from <= w.from => {}
                // Changed further down: apply the panels above that point
                // (a smart decode rebuilds the stack, so the later request
                // no longer applies).
                Some(q) => {
                    if w.smart {
                        self.jobs.wanted = None;
                        self.jobs.due = None;
                        self.apply_output(w, (**out).clone(), None, cx);
                    } else {
                        self.apply_output(w, (**out).clone(), Some(q.from), cx);
                    }
                }
                None => self.apply_output(w, (**out).clone(), None, cx),
            },
            Err(e) => {
                for p in self.panels.iter_mut().skip(w.from + 1) {
                    if p.state == State::Pending {
                        p.state = State::Failed(format!("transmuter job failed: {e}"));
                    }
                }
                cx.toast("Transmuter job failed · see the panel", ToastLevel::Error);
            }
        }
        self.dispatch(api);
    }

    /// Puts a job's results into the panels below `w.from`, up to and
    /// including panel `upto` when given.
    fn apply_output(
        &mut self,
        w: Want,
        mut out: TransmuteOutput,
        upto: Option<usize>,
        cx: &mut ToolCx,
    ) {
        let now = unix_now();
        let from = w.from;
        if from >= self.panels.len() {
            return;
        }
        if w.smart {
            self.panels.truncate(from + 1);
            let room = MAX_PANELS - 1 - from;
            for (i, t) in out.steps.iter().take(room).enumerate() {
                if let Some(p) = self.panels.get_mut(from + i) {
                    p.transform = Some(*t);
                }
                self.panels.push(Panel::new(Vec::new(), State::Pending));
            }
            if let Some(p) = self.panels.last_mut() {
                p.transform = None;
            }
        }
        let mut last = upto.unwrap_or(usize::MAX);
        if !w.smart {
            // Only the steps that are still the panels' transforms apply: a
            // transform picked or removed since the job was sent cuts it
            // there (a pick queued its own recompute from that panel). The
            // panels above the cut are still owed this result (QA G2: they
            // used to stay `working…` for good).
            let ok = out
                .steps
                .iter()
                .enumerate()
                .take_while(|(i, t)| {
                    self.panels.get(from + i).and_then(|p| p.transform) == Some(**t)
                })
                .count();
            last = last.min(from + ok);
        }
        let failed_at = out.error.as_ref().map(|e| from + 1 + e.step);
        for (k, panel) in self.panels.iter_mut().enumerate().skip(from + 1) {
            if k > last {
                break;
            }
            let i = k - from - 1;
            // Moved, not copied: with 64 MiB steps a copy per panel adds up.
            if let Some(bytes) = out.outputs.get_mut(i).map(std::mem::take) {
                panel.set_bytes(bytes);
                panel.state = State::Ready;
            } else if Some(k) == failed_at {
                let reason = out
                    .error
                    .as_ref()
                    .map(|e| format!("{}: {}", e.transform.title(), e.source))
                    .unwrap_or_default();
                panel.set_bytes(Vec::new());
                panel.state = State::Failed(reason);
            } else if failed_at.is_some_and(|f| k > f) {
                panel.set_bytes(Vec::new());
                panel.state = State::Blocked;
            }
        }
        for (i, jwt) in out.jwts.into_iter().enumerate() {
            let k = from + i;
            if k > last {
                break;
            }
            if let Some(p) = self.panels.get_mut(k) {
                p.set_jwt(jwt, now);
            }
        }
        self.sync_panes();
        if w.smart {
            self.after_smart(from, cx);
        }
    }

    /// Focus and say what smart decode found.
    fn after_smart(&mut self, from: usize, cx: &mut ToolCx) {
        let n = self.panels.len() - from - 1;
        if n == 0 {
            let jwt = self.panels.get(from).is_some_and(Panel::has_jwt);
            if jwt {
                if let Some(p) = self.panels.get_mut(from) {
                    p.set_view(PanelView::Jwt);
                }
                cx.toast("Looks like a JWT · showing the JWT view", ToastLevel::Info);
            } else {
                cx.toast("Nothing to decode · no known encoding", ToastLevel::Info);
            }
            return;
        }
        let last = self.panels.len() - 1;
        if self.panels.get(last).is_some_and(Panel::has_jwt) {
            if let Some(p) = self.panels.get_mut(last) {
                p.set_view(PanelView::Jwt);
            }
        }
        self.set_focus(last);
        let steps = if n == 1 { "step" } else { "steps" };
        cx.toast(format!("Smart decode · {n} {steps}"), ToastLevel::Success);
    }

    // ---- commands ---------------------------------------------------------

    /// Applies `t` to panel `i`: the result replaces the panels below.
    fn apply(&mut self, i: usize, t: Transform, cx: &mut ToolCx) {
        if i + 1 >= MAX_PANELS {
            cx.toast(
                format!("Transmuter holds {MAX_PANELS} panels · remove a transform"),
                ToastLevel::Info,
            );
            return;
        }
        let n = self.panels.len();
        let Some(p) = self.panels.get_mut(i) else {
            return;
        };
        if p.transform == Some(t) && n > i + 1 {
            self.set_focus(i + 1);
            return;
        }
        p.transform = Some(t);
        self.panels.truncate(i + 1);
        self.panels.push(Panel::new(Vec::new(), State::Pending));
        self.sync_panes();
        self.set_focus(i + 1);
        self.want(
            Want {
                from: i,
                smart: false,
            },
            cx,
        );
    }

    /// Replaces the stack with `input` and one panel per transform of
    /// `steps` (the Apprentice's Open in Transmuter, AP2), then recomputes
    /// the chain from the input as any edit does. At most
    /// [`MAX_PANELS`] − 1 transforms are taken.
    fn load_chain(&mut self, input: &[u8], steps: &[Transform], cx: &mut ToolCx) {
        let steps = steps
            .get(..steps.len().min(MAX_PANELS - 1))
            .unwrap_or(steps);
        let mut panels = vec![Panel::new(input.to_vec(), State::Ready)];
        for t in steps {
            if let Some(last) = panels.last_mut() {
                last.transform = Some(*t);
            }
            panels.push(Panel::new(Vec::new(), State::Pending));
        }
        self.panels = panels;
        self.jobs.wanted = None;
        self.jobs.due = None;
        self.jobs.in_flight = None;
        self.sync_panes();
        self.set_focus(self.panels.len().saturating_sub(1));
        self.want(
            Want {
                from: 0,
                smart: false,
            },
            cx,
        );
        cx.toast(
            format!(
                "Loaded {} into Transmuter · nothing sent",
                if steps.len() == 1 {
                    "1 step".to_owned()
                } else {
                    format!("{} steps", steps.len())
                }
            ),
            ToastLevel::Success,
        );
    }

    /// Removes the transform that made panel `i` (for the input, its own
    /// transform) and every panel below.
    fn remove_step(&mut self, i: usize, cx: &mut ToolCx) {
        let owner = i.saturating_sub(1);
        let has = self
            .panels
            .get(owner)
            .is_some_and(|p| p.transform.is_some());
        if !has {
            cx.toast("No transform to remove", ToastLevel::Info);
            return;
        }
        if let Some(p) = self.panels.get_mut(owner) {
            p.transform = None;
        }
        self.panels.truncate(owner + 1);
        // Results for the panels just removed are of no use.
        if self.jobs.in_flight.is_some_and(|(_, w)| w.from >= owner) {
            self.jobs.in_flight = None;
        }
        if self.jobs.wanted.is_some_and(|w| w.from >= owner) {
            self.jobs.wanted = None;
            self.jobs.due = None;
        }
        self.sync_panes();
        self.set_focus(owner);
    }

    fn clear(&mut self) {
        let body_h = self.body_h;
        let recipe = std::mem::take(&mut self.recipe);
        *self = Self::default();
        self.body_h = body_h;
        self.recipe = recipe;
    }

    /// The view shown.
    #[cfg(test)]
    pub fn view(&self) -> TxView {
        self.view
    }

    /// The recipe view.
    #[cfg(test)]
    pub fn recipe_view(&self) -> &RecipeView {
        &self.recipe
    }

    /// The recipe view, mutably.
    #[cfg(test)]
    pub fn recipe_view_mut(&mut self) -> &mut RecipeView {
        &mut self.recipe
    }

    /// Shows `view`: the recipe view reads the library the first time; a
    /// view left masks its secrets.
    fn show(&mut self, view: TxView, cx: &mut ToolCx) {
        if self.view == view {
            return;
        }
        if self.view == TxView::Recipe {
            self.recipe.hidden();
        }
        self.view = view;
        if view == TxView::Recipe {
            self.recipe.shown(cx);
        }
    }

    /// The transforms of the panels chain, in order.
    fn chain(&self) -> Vec<Transform> {
        self.panels.iter().map_while(|p| p.transform).collect()
    }

    /// The tool-level commands: the view switch and the recipe commands
    /// that need the panels (`from_panels`) or the app (`on_selection`).
    fn tool_cmd(&mut self, cmd: TransmuterCmd, cx: &mut ToolCx) -> Option<Handled> {
        match cmd {
            TransmuterCmd::ShowRecipe => self.show(TxView::Recipe, cx),
            TransmuterCmd::ShowPanels => self.show(TxView::Panels, cx),
            TransmuterCmd::Recipe(RecipeCmd::FromPanels) => {
                let chain = self.chain();
                if chain.is_empty() {
                    cx.toast("No panel steps to make a recipe from", ToastLevel::Info);
                    return Some(Handled::Yes);
                }
                let input = self
                    .panels
                    .first()
                    .map(|p| p.bytes().to_vec())
                    .unwrap_or_default();
                self.show(TxView::Recipe, cx);
                self.recipe.load_chain(&input, &chain, cx);
            }
            _ => return None,
        }
        Some(Handled::Yes)
    }

    fn set_view(&mut self, i: usize, view: PanelView, cx: &mut ToolCx) {
        let Some(p) = self.panels.get_mut(i) else {
            return;
        };
        if view == PanelView::Jwt && !p.has_jwt() {
            cx.toast("No JWT in this panel", ToastLevel::Info);
            return;
        }
        p.set_view(view);
    }

    fn cycle_view(&mut self, i: usize) {
        let Some(p) = self.panels.get_mut(i) else {
            return;
        };
        let next = match p.view {
            PanelView::Text => PanelView::Hex,
            PanelView::Hex if p.has_jwt() => PanelView::Jwt,
            PanelView::Hex | PanelView::Jwt => PanelView::Text,
        };
        p.set_view(next);
    }

    /// Runs `cmd` on panel `i`.
    fn panel_cmd(&mut self, i: usize, cmd: PanelCmd, cx: &mut ToolCx) -> Handled {
        match cmd {
            PanelCmd::Picker(p) => {
                self.set_focus(i);
                self.picker = Some(p);
                return Handled::Instead(Action::ContextMenu);
            }
            PanelCmd::Smart => {
                self.set_focus(i);
                self.want(
                    Want {
                        from: i,
                        smart: true,
                    },
                    cx,
                );
            }
            PanelCmd::View(v) => {
                self.set_focus(i);
                self.set_view(i, v, cx);
            }
            PanelCmd::Remove => self.remove_step(i, cx),
            PanelCmd::Focus => self.set_focus(i),
            PanelCmd::Find(c) => {
                self.set_focus(i);
                self.find_action(&Action::Find(c), cx);
            }
        }
        Handled::Yes
    }

    /// The focused panel's find bar (the message role's): a `find.*`
    /// command, a row of its menus and, while a field of it has the keys,
    /// typing. A replace is an edit of the panel like a typed one.
    fn find_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        let i = self.focus();
        let Some(p) = self.panels.get_mut(i).filter(|p| p.barred()) else {
            return false;
        };
        if !p.find.typing() && !matches!(action, Action::Find(_) | Action::FindPick(_)) {
            return false;
        }
        let before = p.text.revision();
        let (find, mut subject) = p.find_parts();
        let took = find.handle(action, &mut subject, cx);
        self.find_edited(i, before, cx);
        took
    }

    /// Runs the chain again when a replace changed panel `i`.
    fn find_edited(&mut self, i: usize, before: u64, cx: &mut ToolCx) {
        let Some(p) = self.panels.get_mut(i) else {
            return;
        };
        if p.text.revision() != before {
            p.state = State::Ready;
            self.want(
                Want {
                    from: i,
                    smart: false,
                },
                cx,
            );
        }
    }

    /// Routes `action` to panel `i`'s editor.
    fn route_editor(&mut self, i: usize, action: &Action, cx: &mut ToolCx) -> Handled {
        let Some(p) = self.panels.get_mut(i) else {
            return Handled::No;
        };
        let jwt = p.view == PanelView::Jwt && p.jwt_text.is_some();
        match p.editor_mut().handle(action) {
            EditorOutcome::Edited if !jwt => {
                p.state = State::Ready;
                self.want(
                    Want {
                        from: i,
                        smart: false,
                    },
                    cx,
                );
                Handled::Yes
            }
            EditorOutcome::Edited | EditorOutcome::Handled => Handled::Yes,
            EditorOutcome::Rejected(r) => {
                match (p.view, r) {
                    (PanelView::Hex, crate::editor::Rejection::BinaryBody) => cx.toast_keys(
                        "Hex view is read-only · {transmuter.view_cycle} shows text",
                        ToastLevel::Info,
                    ),
                    (PanelView::Jwt, crate::editor::Rejection::ReadOnly) => {
                        cx.toast("The JWT view is read-only", ToastLevel::Info);
                    }
                    _ => cx.toast(r.message(), ToastLevel::Info),
                }
                Handled::Yes
            }
            EditorOutcome::Ignored => Handled::No,
        }
    }

    /// [`ToolView::handle`] proper.
    pub fn handle_with(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        if let Action::Transmuter(cmd) = action {
            if let Some(h) = self.tool_cmd(*cmd, cx) {
                return h;
            }
        }
        if self.view == TxView::Recipe {
            return if self.recipe.handle(action, cx) {
                Handled::Yes
            } else {
                Handled::No
            };
        }
        // Any action ends a pending picker request (module docs).
        self.picker = None;
        if self.find_action(action, cx) {
            return Handled::Yes;
        }
        let focus = self.focus();
        match action {
            Action::Transmuter(cmd) => match *cmd {
                TransmuterCmd::Picker(p) => self.panel_cmd(focus, PanelCmd::Picker(p), cx),
                TransmuterCmd::SmartDecode => self.panel_cmd(focus, PanelCmd::Smart, cx),
                TransmuterCmd::View(v) => self.panel_cmd(focus, PanelCmd::View(v), cx),
                TransmuterCmd::CycleView => {
                    self.cycle_view(focus);
                    Handled::Yes
                }
                TransmuterCmd::Apply(t) => {
                    self.apply(focus, t, cx);
                    Handled::Yes
                }
                TransmuterCmd::RemoveStep => {
                    self.remove_step(focus, cx);
                    Handled::Yes
                }
                TransmuterCmd::Clear => {
                    self.clear();
                    cx.toast("Transmuter cleared", ToastLevel::Info);
                    Handled::Yes
                }
                TransmuterCmd::On { panel, cmd } => self.panel_cmd(usize::from(panel), cmd, cx),
                // Recipe commands while the panels view shows: the view
                // switches and the command runs there.
                TransmuterCmd::Recipe(c) => {
                    self.show(TxView::Recipe, cx);
                    self.recipe.command(c, cx);
                    Handled::Yes
                }
                TransmuterCmd::ShowRecipe | TransmuterCmd::ShowPanels => Handled::Yes,
            },
            Action::FocusNext => {
                self.panes.focus_next();
                self.ensure_top();
                Handled::Yes
            }
            Action::FocusPrev => {
                self.panes.focus_prev();
                self.ensure_top();
                Handled::Yes
            }
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                match self.panel_at(at) {
                    Some(i) => {
                        // The app focused the pane; the editor acts on the
                        // same click (a click on the bar or border moves
                        // nothing).
                        self.set_focus(i);
                        self.route_editor(i, action, cx);
                        Handled::Yes
                    }
                    None => Handled::No,
                }
            }
            Action::Drag { from, .. } | Action::DragEnd { from, .. } => match self.panel_at(from) {
                Some(i) => self.route_editor(i, action, cx),
                None => Handled::No,
            },
            _ => self.route_editor(focus, action, cx),
        }
    }

    /// The picker menu for panel `i`, anchored under its button.
    fn picker_menu(&self, picker: Picker, i: usize) -> Menu {
        let current = self.panels.get(i).and_then(|p| p.transform);
        // Families (`url`, `base64`, …) with two or more rows get a rule
        // either side; single rows run together.
        let family = |t: &Transform| t.id().split('-').next().unwrap_or_default();
        let size = |f: &str| picker.transforms().filter(|t| family(t) == f).count();
        let mut entries = Vec::new();
        let mut last = "";
        for t in picker.transforms() {
            let fam = family(&t);
            if !last.is_empty() && fam != last && (size(fam) > 1 || size(last) > 1) {
                entries.push(Entry::Separator);
            }
            last = fam;
            let mut item = Item::new(Action::Transmuter(TransmuterCmd::Apply(t))).label(t.title());
            if current == Some(t) {
                item = item.checked(true);
            }
            entries.push(item.into());
        }
        let menu = Menu::new(entries);
        match self.picker_anchor(picker, i) {
            Some(p) => menu.at(p),
            None => menu,
        }
    }

    /// Below picker `picker`'s button on panel `i`, from the last frame.
    fn picker_anchor(&self, picker: Picker, i: usize) -> Option<Position> {
        let bar = (*self.bars.get(i)?)?;
        let panel = self.panels.get(i)?;
        render::bar_items(panel, bar.width)
            .into_iter()
            .find(|b| b.action == PanelCmd::Picker(picker))
            .map(|b| Position::new(bar.x.saturating_add(b.x), bar.y.saturating_add(1)))
    }

    /// The panel menu (right click, `Alt+M`).
    fn panel_menu(&self, i: usize) -> Option<Menu> {
        let p = self.panels.get(i)?;
        let ed = p.editor();
        let opts = ed.options();
        let editable = !opts.read_only && p.view == PanelView::Text;
        let selected = ed.selection().is_some();
        let pickers = Picker::ALL.into_iter().map(|k| {
            let items = k
                .transforms()
                .map(|t| {
                    Item::new(Action::Transmuter(TransmuterCmd::Apply(t)))
                        .label(t.title())
                        .into()
                })
                .collect();
            Submenu::new(k.label(), items).into()
        });
        let mut entries: Vec<Entry> = pickers.collect();
        entries.push(Item::new(Action::Transmuter(TransmuterCmd::SmartDecode)).into());
        entries.push(Entry::Separator);
        let views = PanelView::ALL
            .into_iter()
            .map(|v| {
                let mut item = Item::new(Action::Transmuter(TransmuterCmd::View(v)))
                    .label(v.label())
                    .checked(p.view == v);
                if v == PanelView::Jwt {
                    item = item.enabled_if(p.has_jwt(), NO_JWT);
                }
                item.into()
            })
            .collect();
        entries.push(Submenu::new("View", views).into());
        let owner = i.saturating_sub(1);
        let removable = self
            .panels
            .get(owner)
            .is_some_and(|o| o.transform.is_some());
        entries.push(
            Item::new(Action::Transmuter(TransmuterCmd::RemoveStep))
                .enabled_if(removable, NO_TRANSFORM)
                .into(),
        );
        // Alt+Shift+D from a panel, for the mouse (UX review 8.2 #4).
        entries.push(
            Item::new(Action::SendToTransmuter)
                .label("Send to the input")
                .enabled_if(i > 0, IS_INPUT)
                .enabled_if(!p.bytes().is_empty(), "empty")
                .into(),
        );
        entries.push(Entry::Separator);
        entries.extend([
            Item::new(Action::Cut)
                .label("Cut")
                .enabled_if(editable, menu::READ_ONLY)
                .enabled_if(selected, menu::NO_SELECTION)
                .into(),
            Item::new(Action::Copy)
                .label("Copy")
                .enabled_if(selected, menu::NO_SELECTION)
                .into(),
            Item::new(Action::PasteClipboard)
                .label("Paste")
                .enabled_if(editable, menu::READ_ONLY)
                .into(),
            Item::new(Action::SelectAll).into(),
            Entry::Separator,
            Item::new(Action::ToggleWrap)
                .label("Line wrap")
                .checked(opts.wrap)
                .into(),
            Item::new(Action::Transmuter(TransmuterCmd::Clear)).into(),
        ]);
        let menu = Menu::new(entries);
        Some(match ed.caret_cell() {
            Some(c) => menu.at(c),
            None => menu,
        })
    }

    /// [`crate::tools::Lifecycle::on_tick`] with the engine as a
    /// [`TransmuterApi`]: editor timers, then the debounced job.
    pub fn tick_with(&mut self, now: Instant, api: Option<&dyn TransmuterApi>) {
        for p in &mut self.panels {
            p.editor_mut().tick();
        }
        if self.jobs.due.is_some_and(|d| d <= now) {
            self.dispatch(api);
        }
    }

    /// When the tool wants a tick: an editor timer, the debounced job, or
    /// the recipe view's bake.
    fn next_deadline(&self) -> Option<Instant> {
        let recipe = self.recipe.deadline();
        self.panels_deadline().into_iter().chain(recipe).min()
    }

    fn panels_deadline(&self) -> Option<Instant> {
        let editors = self
            .panels
            .iter()
            .filter_map(|p| p.editor().next_deadline());
        let due = self.jobs.due.filter(|_| self.jobs.in_flight.is_none());
        editors.chain(due).min()
    }
}

/// The engine as a [`TransmuterApi`].
fn api_of(cx: &ToolCx) -> Option<EngineHandle> {
    cx.engine().cloned()
}

/// What the app knows about the Transmuter tab: its title, keymap context,
/// `[layout.transmuter]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::action::Action;
    use crate::action::Category;
    use crate::keymap::Context;
    use crate::tools::descriptor::{GoList, PaletteEntry, TabDescriptor};
    use crate::tools::ToolId;
    use std::borrow::Cow;

    const PALETTE: &[PaletteEntry] = &[
        PaletteEntry::new(
            GoList::Pages,
            2,
            "Transmuter",
            Action::SelectTab(ToolId::Transmuter.tab()),
        ),
        PaletteEntry::new(
            GoList::Place,
            2,
            "Transmuter",
            Action::SelectTab(ToolId::Transmuter.tab()),
        ),
    ];
    TabDescriptor {
        title: Cow::Borrowed("Transmuter"),
        keymap_context: Some(Context::Transmuter),
        layout_key: Cow::Borrowed("transmuter"),
        category: Some(Category::Transmuter),
        settings_section: None,
        lens: Cow::Borrowed(&[]),
        bench: None,
        palette: Cow::Borrowed(PALETTE),
    }
};

impl ToolView for Transmuter {
    fn id(&self) -> ToolId {
        ToolId::Transmuter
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
        match self.view {
            TxView::Recipe => Some(Context::TransmuterRecipe),
            TxView::Panels => DESCRIPTOR.keymap_context,
        }
    }

    fn panes(&self) -> &PaneSet {
        match self.view {
            TxView::Recipe => self.recipe.panes(),
            TxView::Panels => &self.panes,
        }
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        match self.view {
            TxView::Recipe => self.recipe.panes_mut(),
            TxView::Panels => &mut self.panes,
        }
    }

    crate::tools::lifecycle_self!();
    crate::tools::resizable_self!();
    crate::tools::lens_data_self!();
    crate::tools::modal_self!();
    crate::tools::tutorial_self!();

    fn tree(&self) -> crate::dispatch::LensTree {
        // ST5: both views are drawn from the tree.
        tree::lens_tree(self)
    }

    fn side_page(&self) -> Option<crate::shell::bars::SidePage> {
        // The recipe view's Operations; the panels keep the places.
        (self.view == TxView::Recipe)
            .then(|| recipe::shelf::side_page(&self.recipe))
            .flatten()
    }

    fn side_entry(
        &self,
        id: &str,
        at: hexe_core::tree::NodeId,
        resolve: &mut Vec<(hexe_core::tree::NodeId, hexe_core::tree::ActionName, Action)>,
    ) -> Option<hexe_core::tree::NodeSpec> {
        recipe::shelf::side_entry(&self.recipe, id, at, resolve)
    }

    fn side_focus(&mut self) -> bool {
        self.view == TxView::Recipe
            && !self.recipe.modal_open()
            && self.recipe.focus_pane(recipe::CATALOG)
    }

    fn side_item<'a>(
        &'a self,
        id: &str,
        node: &'a crate::tree::Node,
        view: &'a crate::dispatch::View,
        cx: &'a RenderCx<'a>,
    ) -> Option<crate::ui::roles::bar::BarItem<'a>> {
        recipe::shelf::side_item(&self.recipe, id, node, view, cx)
    }

    fn side_wheel(&self) -> bool {
        true
    }

    fn selected_row(&self) -> Option<hexe_core::tree::NodeId> {
        // Not every selection: only the step a drop just put down.
        self.recipe
            .landed()
            .filter(|_| self.view == TxView::Recipe)
            .map(recipe::tree::Ids::step)
    }

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        match self.view {
            TxView::Recipe => self.recipe.pane_chain(pane),
            TxView::Panels if self.panels.get(pane).is_some_and(Panel::typing) => {
                vec![Context::TextInput, Context::Transmuter]
            }
            TxView::Panels => vec![Context::Editor, Context::Transmuter],
        }
    }

    fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        match self.view {
            TxView::Recipe => self.recipe.text_field(),
            TxView::Panels => {
                let i = self.focus();
                self.panels
                    .get_mut(i)
                    .filter(|p| p.typing())?
                    .find
                    .text_field()
            }
        }
    }

    fn focused_title(&self) -> &str {
        match self.view {
            TxView::Recipe => self.recipe.focused_title(),
            TxView::Panels => {
                let panes = &self.panes;
                panes.specs().get(panes.focus()).map_or("", |s| s.title)
            }
        }
    }

    fn focus_at_edge(&self, forward: bool) -> bool {
        match self.view {
            TxView::Recipe => self.recipe.focus_at_edge(forward),
            TxView::Panels => {
                let n = self.panes.specs().len();
                if forward {
                    self.panes.focus() + 1 >= n
                } else {
                    self.panes.focus() == 0
                }
            }
        }
    }

    fn pane_rects(&self, area: Rect) -> Vec<Rect> {
        let area = render::body(area);
        if self.view == TxView::Recipe {
            return self.recipe.pane_rects(area, crate::shell::Geometry::Flush);
        }
        let layout = render::layout(self, area);
        (0..self.panels.len())
            .map(|i| {
                layout
                    .panels
                    .iter()
                    .find(|(k, _)| *k == i)
                    .map_or_else(Rect::default, |(_, r)| *r)
            })
            .collect()
    }

    fn focused_editor(&self) -> Option<FocusedEditor<'_>> {
        if self.view == TxView::Recipe {
            return self.recipe.focused_editor().map(|editor| FocusedEditor {
                editor,
                context: EditorContext::Other,
                stem: "transmuter",
            });
        }
        let p = self.panels.get(self.focus())?;
        Some(FocusedEditor {
            editor: p.editor(),
            context: EditorContext::Other,
            stem: "transmuter",
        })
    }

    fn hints(&self) -> &'static [Hint] {
        if self.view == TxView::Recipe {
            return self.recipe.hints();
        }
        let Some(p) = self.panels.get(self.focus()) else {
            return EMPTY_HINTS;
        };
        if p.editor().selection().is_some() {
            SELECTION_HINTS
        } else if p.has_jwt() {
            JWT_HINTS
        } else if p.bytes().is_empty() {
            EMPTY_HINTS
        } else {
            CONTENT_HINTS
        }
    }

    fn focus_next(&mut self) {
        if self.view == TxView::Recipe {
            let mut cx = ToolCx::default();
            self.recipe.handle(&Action::FocusNext, &mut cx);
            return;
        }
        self.panes.focus_next();
        self.ensure_top();
    }

    fn focus_prev(&mut self) {
        if self.view == TxView::Recipe {
            let mut cx = ToolCx::default();
            self.recipe.handle(&Action::FocusPrev, &mut cx);
            return;
        }
        self.panes.focus_prev();
        self.ensure_top();
    }

    fn focus_pane(&mut self, pane: usize) -> bool {
        if self.view == TxView::Recipe {
            return self.recipe.focus_pane(pane);
        }
        if pane < self.panels.len() {
            self.set_focus(pane);
            true
        } else {
            false
        }
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, _cx: &mut ToolCx) {
        if self.view == TxView::Recipe {
            self.recipe.scroll(pane, delta, wheel);
            return;
        }
        if let Some(p) = self.panels.get_mut(pane) {
            p.editor_mut().handle(wheel);
        }
    }

    fn point_at(&mut self, at: &MouseAt, _cx: &mut ToolCx) {
        if self.view == TxView::Recipe {
            self.recipe.point_at(at);
            return;
        }
        self.picker = None;
        if let Some(i) = self.panel_at(at) {
            if let Some(p) = self.panels.get_mut(i) {
                p.editor_mut().point_at(at.column, at.row);
            }
        }
    }

    fn context_menu(&self, at: &MenuTarget) -> Option<Menu> {
        if self.view == TxView::Recipe {
            return self.recipe.context_menu(at);
        }
        let focus = self.focus();
        if let Some(k) = self.picker {
            return Some(self.picker_menu(k, focus));
        }
        if let MenuTarget::Pointer(p) = at {
            p.target.as_ref().and_then(HitTarget::pane)?;
        }
        self.panel_menu(focus)
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        if self.view == TxView::Recipe {
            return self.recipe.on_layout(hits, index);
        }
        let n = self.panels.len();
        self.views = vec![None; n];
        self.bars = vec![None; n];
        for (slot, note) in hits.notes_for(index) {
            match note {
                LayoutNote::Editor(view) => {
                    if let Some(p) = self.panels.get_mut(slot) {
                        p.editor_mut().set_view(view);
                    }
                    if let Some(v) = self.views.get_mut(slot) {
                        *v = Some(view);
                    }
                }
                LayoutNote::Area(rect) if slot == SLOT_BODY => self.body_h = rect.height,
                LayoutNote::Area(rect) => {
                    if let Some(b) = slot
                        .checked_sub(SLOT_BAR)
                        .and_then(|i| self.bars.get_mut(i))
                    {
                        *b = Some(rect);
                    }
                }
            }
        }
        let mut moved = false;
        for p in &mut self.panels {
            let (find, mut subject) = p.find_parts();
            moved |= find.sync(&mut subject);
        }
        let before = self.top;
        self.ensure_top();
        moved || before != self.top
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        self.recipe.on_engine(notice, cx);
        if let EngineNotice::Find { .. } = notice {
            for i in 0..self.panels.len() {
                let Some(p) = self.panels.get_mut(i) else {
                    break;
                };
                let before = p.text.revision();
                let (find, mut subject) = p.find_parts();
                find.on_engine(notice, &mut subject);
                self.find_edited(i, before, cx);
            }
        }
        if let EngineNotice::Transmuted { request, result } = notice {
            let api = api_of(cx);
            self.on_decoded(
                *request,
                result,
                api.as_ref().map(|a| a as &dyn TransmuterApi),
                cx,
            );
        }
    }

    fn receive(&mut self, request: &AppRequest, cx: &mut ToolCx) -> bool {
        if let AppRequest::OpenRecipe { recipe, input } = request {
            self.show(TxView::Recipe, cx);
            self.recipe.open_with(recipe.as_deref().cloned(), input, cx);
            cx.toast(
                format!(
                    "Opened in Transmuter › recipe · {}",
                    size_label(input.len())
                ),
                ToastLevel::Success,
            );
            return true;
        }
        if let AppRequest::LoadTransmuterChain { input, steps } = request {
            self.show(TxView::Panels, cx);
            self.load_chain(input, steps, cx);
            return true;
        }
        let AppRequest::SendToTransmuter {
            bytes,
            from_transmuter,
        } = request
        else {
            return false;
        };
        // Sent to the view shown last (§9.1): each view keeps its own input.
        if self.view == TxView::Recipe {
            self.recipe.receive_input(bytes, cx);
            cx.toast(
                format!("Sent {} to Transmuter › recipe", size_label(bytes.len())),
                ToastLevel::Success,
            );
            return true;
        }
        if let Some(input) = self.panels.first_mut() {
            if input.view == PanelView::Jwt {
                input.set_view(PanelView::Text);
            }
            input.replace_undoably(bytes);
            input.state = State::Ready;
        }
        self.set_focus(0);
        self.want(
            Want {
                from: 0,
                smart: false,
            },
            cx,
        );
        let size = size_label(bytes.len());
        if *from_transmuter {
            cx.toast(format!("Sent {size} to the input"), ToastLevel::Success);
        } else {
            cx.toast_keys(
                format!(
                    "Sent {size} to Transmuter · {} goes there",
                    ToolId::Transmuter.select_placeholder()
                ),
                ToastLevel::Success,
            );
        }
        true
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        self.handle_with(action, cx)
    }

    fn working_recipe(&self) -> Option<&hexe_core::recipe::Recipe> {
        Some(self.recipe.recipe())
    }

    fn render(
        &self,
        index: TabId,
        area: Rect,
        frame: &mut ratatui::Frame,
        hits: &mut HitMap,
        cx: &RenderCx,
    ) {
        render::render_tool(self, index, area, frame, hits, cx);
    }
}

impl crate::tools::LensData for Transmuter {
    fn space_tool_rows(&self) -> Vec<(Action, &'static str)> {
        use crate::tools::transmuter::recipe::cmd::RecipeCmd as R;
        if self.view != TxView::Recipe {
            return Vec::new();
        }
        let r = |c| Action::Transmuter(TransmuterCmd::Recipe(c));
        vec![
            (r(R::PreviewStep), "whole step value"),
            (r(R::Details), "recipe details…"),
            (r(R::Share), "share string…"),
            (r(R::Import), "import recipe…"),
            (r(R::Export), "export recipe…"),
        ]
    }

    fn context_line<'a>(&'a self, _cx: &RenderCx) -> ContextLine<'a> {
        let mut line = ContextLine::chip("Transmuter");
        // The views are the inner group: on a narrow line the command chips
        // and crumbs give way before them (UX TX-T8 U6, §1.1).
        line.inner = vec![
            LineItem::view(
                "panels",
                self.view == TxView::Panels,
                Action::Transmuter(TransmuterCmd::ShowPanels),
            ),
            LineItem::view(
                "recipe",
                self.view == TxView::Recipe,
                Action::Transmuter(TransmuterCmd::ShowRecipe),
            ),
        ];
        if self.view != TxView::Recipe {
            return line;
        }
        let bar = render::recipe_bar(&self.recipe);
        // The recipe's name outlasts the command chips (§1); one that has
        // none yet is no news and gives way first.
        let name = &self.recipe.recipe().name;
        if !name.is_empty() && name != hexe_core::recipe::UNTITLED {
            line.crumb_forms = vec![crate::ui::ellipsize(&bar.name, 14)];
        }
        line.crumbs.push(Crumb {
            text: bar.name,
            action: Some(Action::Transmuter(TransmuterCmd::Recipe(
                RecipeCmd::Details,
            ))),
        });
        for (text, warn, action) in bar.states {
            line.badges.push(Badge {
                text,
                kind: if warn {
                    BadgeKind::Warn
                } else {
                    BadgeKind::Quiet
                },
                action: Some(action),
            });
        }
        for (label, c) in [
            ("open", RecipeCmd::Open),
            ("save", RecipeCmd::Save),
            ("share", RecipeCmd::Share),
        ] {
            line.chips.push(QuickChip::command(
                label,
                Action::Transmuter(TransmuterCmd::Recipe(c)),
            ));
        }
        line
    }

    fn strip_row(&self) -> bool {
        true
    }
}

/// The recipe view's gutters resize its layout tree in the session (each
/// form keeps its own); nothing is saved yet (the panels view does not
/// resize at all, PL4), so no `[layout.transmuter.*]` is written.
impl crate::tools::Resizable for Transmuter {
    fn split_panes(&self) -> &PaneSet {
        ToolView::panes(self)
    }

    fn split_panes_mut(&mut self) -> &mut PaneSet {
        ToolView::panes_mut(self)
    }

    // TX-T9: the panels view, then the recipe view's wide forms, each in
    // its own `[layout.transmuter.<view>]` table. (`recipe` and
    // `recipe_two_ops` held the forms with Operations as a pane; they are
    // no longer read.)
    fn layout_views(&self) -> &'static [&'static str] {
        &[
            crate::tools::layout::MAIN_VIEW,
            "recipe_shelf",
            "recipe_two",
        ]
    }

    fn view_tree(&self, view: usize) -> Option<&crate::tools::layout::LayoutTree> {
        match view {
            0 => Some(self.panes.layout()),
            v => recipe::SAVED_FORMS
                .get(v - 1)
                .and_then(|f| self.recipe.form_tree(*f)),
        }
    }

    fn view_tree_mut(&mut self, view: usize) -> Option<&mut crate::tools::layout::LayoutTree> {
        match view {
            0 => Some(self.panes.layout_mut()),
            v => recipe::SAVED_FORMS
                .get(v - 1)
                .and_then(|f| self.recipe.form_tree_mut(*f)),
        }
    }
}

impl crate::tools::Modal for Transmuter {
    /// A recipe dialog's own keys (UX TX-T8 U10).
    fn modal_keys(&self, _wide: bool) -> Option<&'static str> {
        (self.view == TxView::Recipe)
            .then(|| self.recipe.dialog_keys())
            .flatten()
    }

    /// A recipe dialog (it prints its own buttons); the picker overlay keeps
    /// the status hints (`add · describe`, §11).
    fn modal_open(&self) -> bool {
        self.view == TxView::Recipe
            && (self.recipe.dialog().is_some() || self.recipe.suggest().is_some())
    }

    fn held(&self) -> Vec<String> {
        self.recipe.held().into_iter().collect()
    }

    fn on_dialog(&mut self, id: crate::dialog::DialogId, confirmed: bool, cx: &mut ToolCx) {
        self.recipe.on_dialog(id, confirmed, cx);
    }
}

impl crate::tools::TutorialFacts for Transmuter {
    fn tutorial_facts(&self) -> crate::tutorial::check::ToolFacts {
        crate::tutorial::check::ToolFacts {
            view: match self.view {
                TxView::Recipe => "recipe".to_owned(),
                TxView::Panels => String::new(),
            },
            recipe_output: self.recipe.final_digest(),
            panel_steps: Some(self.chain().len()).filter(|n| *n > 0),
            ..crate::tutorial::check::ToolFacts::default()
        }
    }

    fn empty_recipe_over_input(&self) -> bool {
        self.view == TxView::Recipe
            && self.recipe.recipe().operations.is_empty()
            && !self.recipe.input_bytes().is_empty()
    }
}

impl crate::tools::Lifecycle for Transmuter {
    fn deadline(&self) -> Option<Instant> {
        self.next_deadline()
    }

    fn on_tick(&mut self, now: Instant, cx: &mut ToolCx) {
        let api = api_of(cx);
        self.tick_with(now, api.as_ref().map(|a| a as &dyn TransmuterApi));
        self.recipe
            .tick(now, api.as_ref().map(|a| a as &dyn recipe::RecipeApi));
    }

    fn on_hide(&mut self, _cx: &mut ToolCx) {
        self.recipe.hidden();
    }

    fn config_applied(&mut self, config: &std::sync::Arc<crate::config::Config>, _cx: &mut ToolCx) {
        self.recipe
            .set_favourites(&config.settings.transmutations.favourites);
    }

    fn on_show(&mut self, cx: &mut ToolCx) {
        if self.view == TxView::Recipe {
            self.recipe.shown(cx);
        }
    }

    fn on_attach(&mut self, cx: &mut ToolCx) {
        // TX-T10: the recipe view lists and builds with the engine's live
        // registry (plugin operations included).
        if let Some(engine) = cx.engine() {
            self.recipe.set_ops(engine.ops());
        }
        let api = api_of(cx);
        self.dispatch(api.as_ref().map(|a| a as &dyn TransmuterApi));
        if self.view == TxView::Recipe {
            self.recipe.shown(cx);
        }
    }
}
