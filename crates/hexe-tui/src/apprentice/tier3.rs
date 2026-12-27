//! AT9 — the **Tier-3 autonomous-run window / lens views**
//! (`docs/design/apprentice-tier3.md` §5/§7, `docs/ux/apprentice.md`).
//!
//! Tier 3 is the Apprentice's autonomous planner→worker run (AT1–AT8). This
//! module renders its live state **as a mode of the existing Apprentice window
//! / sheet** ([`super::Window::tier3`]): the frame, placement and overlay
//! plumbing are reused (AP-rework), only the body changes to the Tier-3 views —
//! the run state + goals, the planner's plan/intents, the live activity feed,
//! the findings + evidence references, the coverage summary and the fail-closed
//! approval prompts (both the AT7 send approvals and the AT11 tool-run
//! approvals, rendered uniformly from [`ApprovalRequest`]).
//!
//! **Pure render + hit-test (arch rule 4).** Everything is a function of the
//! engine's bytes-free [`Tier3Snapshot`] (the AT8 read seam) plus the UI-local
//! [`Tier3Panel`]; nothing does I/O and nothing blocks the UI thread. Every
//! control records a hit region carrying an [`Action::Apprentice`] (arch rule
//! 3), so keyboard and mouse drive the same paths.
//!
//! **Honesty (AT10).** The upload-disclosure banner's own phrases are built
//! here off [`UploadDisclosure::leaves_box`], which is `true` exactly when the
//! model endpoint is not loopback — so a remote run can never show a "stays on
//! this box" banner. The posture that feeds it is built with
//! [`EndpointPosture::from_endpoint`](hexe_core::apprentice::tier3::EndpointPosture::from_endpoint)
//! from the same [`Endpoint`](hexe_core::apprentice::driver::endpoint::Endpoint)
//! the transport is built from (`EngineHandle::apprentice().tier3_endpoint`).
//! The banner shows the configured endpoint's posture **before** a run starts
//! too (the snapshot's `planned_disclosure`), so the Start offer already says
//! where data would go.
//!
//! **Fail-closed.** Leaving / hiding the approval view, halting and quitting
//! all **deny** what waits (the app denies parked approvals on hide), mirroring
//! the AP-rework confirm-queue contract; this module never auto-approves.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use super::prompt::PromptInput;
use super::render::Placement;
use super::{ApprenticeCmd, ComposeKind, Tier3Tab};
use crate::action::Action;
use crate::app::AppState;
use crate::engine::apprentice::Tier3Snapshot;
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::ui::width;

use hexe_core::apprentice::tier3::{
    ActivityKind, AutonomyPosture, Confidence, GoalStatus, IntentStatus, Provenance,
};

/// The Tier-3 panel's UI-local state (AT9): which sub-view, the selected row of
/// the current list, how far the body is scrolled, and the open compose line
/// (a mid-run message or an injected goal), if any. Parked in the window while
/// it is hidden, like the AP6 [`Window`](super::Window) state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tier3Panel {
    /// The shown sub-view.
    pub tab: Tier3Tab,
    /// The selected row index within the current list (clamped at render /
    /// navigation time; a shrinking list never points past the end).
    pub sel: usize,
    /// Rows the body is scrolled down by.
    pub scroll: u16,
    /// The open compose line (a message to the run, or an injected goal).
    pub compose: Option<Compose>,
    /// The goals typed before a run (`[ Goal ]` while idle), oldest first:
    /// Start seeds the run with them. Kept while the window is hidden; at
    /// most [`MAX_DRAFT_GOALS`], each at most [`MAX_GOAL_BYTES`].
    pub goals: Vec<String>,
    /// The Approvals view shows **this request** (by approval id) in full
    /// (method, URL, headers, body; a check's / tool run's name, target and
    /// argv) instead of the list; [`Self::scroll`] moves through it. Bound
    /// to the one id: when that request leaves the queue the detail closes
    /// ([`Self::observe`]), it never re-points at another request.
    pub detail: Option<u64>,
    /// The waiting rows as the list last showed them, in order, each with
    /// when it settled where it is (the settle guard, [`APPROVE_SETTLE`]).
    /// Empty while the list is not what the panel shows.
    pub shown: Vec<ShownRow>,
    /// A muted line about the last input or about a detail that closed.
    pub note: Option<PanelNote>,
    /// The selected row when [`Self::shown`] was last rebuilt: a selection
    /// that moved moves rows on screen too (the selected row carries two
    /// extra lines), so the settle time starts again.
    pub shown_sel: usize,
    /// Since when the open detail has been on screen ([`Self::observe`]
    /// starts it): an approve from the detail obeys the same settle time as
    /// one from the list (`Enter y` on a row that just slid under the
    /// selection must not approve it).
    pub detail_since: Option<std::time::Instant>,
}

/// How long a waiting row must have been shown where it is before an approve
/// applies to it. When rows move under the selection or the pointer (a
/// request was answered, cancelled or evicted), a repeated key or click
/// would otherwise land on a request the operator has not read.
pub const APPROVE_SETTLE: std::time::Duration = std::time::Duration::from_millis(500);

/// One waiting row of the settle table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShownRow {
    /// The approval id.
    pub id: u64,
    /// Since when the row has been shown where it is.
    pub since: std::time::Instant,
}

/// The panel's muted one-line notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelNote {
    /// An approve arrived before the row under it had settled.
    ApproveIgnored,
    /// The request the open detail showed left the queue.
    DetailGone {
        /// The run is no longer active (it stopped or ended).
        run_over: bool,
    },
}

impl PanelNote {
    /// The note's text.
    pub fn text(self) -> &'static str {
        match self {
            Self::ApproveIgnored => "approve ignored · rows just changed · read the row first",
            Self::DetailGone { run_over: true } => {
                "request you were reading is gone · the run stopped"
            }
            Self::DetailGone { run_over: false } => {
                "request you were reading is gone · answered or cancelled"
            }
        }
    }
}

/// The most goals a run can be seeded with from the panel.
pub const MAX_DRAFT_GOALS: usize = 8;
/// The most bytes of one typed goal that are kept.
pub const MAX_GOAL_BYTES: usize = 500;

/// An open compose line: what it writes and the text typed so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compose {
    /// A mid-run message or an injected goal.
    pub kind: ComposeKind,
    /// The text typed so far.
    pub input: PromptInput,
}

impl Tier3Panel {
    /// A fresh panel on the default sub-view.
    #[cfg(test)]
    pub fn new() -> Self {
        Self::default()
    }

    /// Moves to the next / previous sub-view, clearing the selection (each
    /// view has its own list) but keeping any open compose line.
    pub fn step_tab(&mut self, forward: bool) {
        self.tab = self.tab.step(forward);
        self.sel = 0;
        self.scroll = 0;
        self.detail = None;
        self.unsettle();
        self.note = None;
    }

    /// Shows `tab`, clearing the selection.
    pub fn set_tab(&mut self, tab: Tier3Tab) {
        if self.tab != tab {
            self.tab = tab;
            self.sel = 0;
            self.scroll = 0;
            self.detail = None;
            self.unsettle();
            self.note = None;
        }
    }

    /// Queues `text` as a goal for the next Start. `false` when the list is
    /// full (nothing is dropped silently: the caller says so).
    pub fn queue_goal(&mut self, text: &str) -> bool {
        if self.goals.len() >= MAX_DRAFT_GOALS {
            return false;
        }
        let mut end = text.len().min(MAX_GOAL_BYTES);
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        self.goals
            .push(text.get(..end).unwrap_or_default().to_owned());
        true
    }

    /// How many selectable rows the current sub-view has, given `snap`.
    pub fn row_count(&self, snap: &Tier3Snapshot) -> usize {
        match self.tab {
            Tier3Tab::Run => 0,
            Tier3Tab::Plan => snap.intents.len(),
            Tier3Tab::Activity => snap.activity.len(),
            Tier3Tab::Findings => snap.recent_facts.len(),
            Tier3Tab::Coverage => snap.coverage_markers.len(),
            Tier3Tab::Approvals => snap.approvals.len(),
        }
    }

    /// Moves the selection by one, clamped to the current list.
    pub fn move_sel(&mut self, snap: &Tier3Snapshot, forward: bool) {
        let n = self.row_count(snap);
        if n == 0 {
            self.sel = 0;
            return;
        }
        self.sel = if forward {
            (self.sel + 1).min(n - 1)
        } else {
            self.sel.saturating_sub(1)
        };
    }

    /// Clamps the selection into the current list (a shrinking list never
    /// leaves the cursor past the end).
    pub fn clamp(&mut self, snap: &Tier3Snapshot) {
        let n = self.row_count(snap);
        if n == 0 {
            self.sel = 0;
        } else if self.sel >= n {
            self.sel = n - 1;
        }
        // The detail is of one waiting request: when that request is gone
        // it closes (and says so), it never shows another one.
        if let Some(id) = self.detail {
            let waits = snap.approvals.iter().any(|a| a.id == id);
            if self.tab != Tier3Tab::Approvals || !waits {
                if self.tab == Tier3Tab::Approvals {
                    self.note = Some(PanelNote::DetailGone {
                        run_over: !snap.running,
                    });
                }
                self.detail = None;
                self.scroll = 0;
            }
        }
    }

    /// Brings the panel in line with `snap` at `now`: the selection stays on
    /// the request it was on when rows before it leave, a detail whose
    /// request left closes, and the settle table is rebuilt. Rows keep their
    /// settle time only when the list merely **grew at its end** (nothing
    /// moved on screen); any other change, and the list coming (back) into
    /// view, starts every row's settle time anew. Returns the note to tell
    /// the operator when the open detail closed under them.
    pub fn observe(&mut self, snap: &Tier3Snapshot, now: std::time::Instant) -> Option<PanelNote> {
        let had_detail = self.detail.is_some();
        // Follow the selected request by id (the selection never moves onto
        // another request by itself while its own still waits).
        if self.tab == Tier3Tab::Approvals && self.detail.is_none() {
            if let Some(at) = self
                .shown
                .get(self.sel)
                .and_then(|row| snap.approvals.iter().position(|a| a.id == row.id))
            {
                self.sel = at;
            }
        }
        self.clamp(snap);
        let closed = (had_detail && self.detail.is_none())
            .then_some(self.note)
            .flatten();
        if self.detail.is_none() {
            self.detail_since = None;
        } else if self.detail_since.is_none() {
            self.detail_since = Some(now);
        }
        if self.tab != Tier3Tab::Approvals || self.detail.is_some() {
            self.shown.clear();
            return closed;
        }
        // A moved selection moved the rows below it on screen.
        let moved = self.sel != self.shown_sel;
        self.shown_sel = self.sel;
        let grew = !moved
            && self.shown.len() <= snap.approvals.len()
            && self
                .shown
                .iter()
                .zip(&snap.approvals)
                .all(|(row, a)| row.id == a.id);
        let old = std::mem::take(&mut self.shown);
        self.shown = snap
            .approvals
            .iter()
            .enumerate()
            .map(|(i, a)| ShownRow {
                id: a.id,
                since: match old.get(i) {
                    Some(row) if grew => row.since,
                    _ => now,
                },
            })
            .collect();
        closed
    }

    /// Whether waiting request `id` has been shown where it is for
    /// [`APPROVE_SETTLE`]: only then does an approve apply to it.
    pub fn settled(&self, id: u64, now: std::time::Instant) -> bool {
        if let Some(open) = self.detail {
            // The open detail is the only request on screen.
            return open == id
                && self
                    .detail_since
                    .is_some_and(|t| now.saturating_duration_since(t) >= APPROVE_SETTLE);
        }
        self.shown
            .iter()
            .any(|row| row.id == id && now.saturating_duration_since(row.since) >= APPROVE_SETTLE)
    }

    /// Forgets every settle time (the rows were not on screen, or moved):
    /// the next [`Self::observe`] starts them anew, and until then no
    /// approve applies.
    pub fn unsettle(&mut self) {
        self.shown.clear();
        self.detail_since = None;
    }

    /// Opens the full detail of the selected waiting request, or closes the
    /// open one (nothing to open without a request). Reading never approves.
    pub fn toggle_detail(&mut self, snap: &Tier3Snapshot) {
        if self.detail.is_some() {
            self.close_detail(snap);
            return;
        }
        self.detail = self.selected_approval(snap);
        self.detail_since = None;
        self.scroll = 0;
    }

    /// Closes the open detail, back to the list with its request selected
    /// when it still waits.
    pub fn close_detail(&mut self, snap: &Tier3Snapshot) {
        if let Some(at) = self
            .detail
            .take()
            .and_then(|id| snap.approvals.iter().position(|a| a.id == id))
        {
            self.sel = at;
        }
        self.detail_since = None;
        self.scroll = 0;
    }

    /// Scrolls the open detail by one row, never past `max` (the furthest
    /// the view scrolls at its drawn size).
    pub fn scroll_detail(&mut self, forward: bool, max: u16) {
        self.scroll = if forward {
            self.scroll.saturating_add(1).min(max)
        } else {
            self.scroll.min(max).saturating_sub(1)
        };
    }

    /// The intent id the selection stands on in the Plan view, if any.
    pub fn selected_intent(&self, snap: &Tier3Snapshot) -> Option<u64> {
        if self.tab == Tier3Tab::Plan {
            snap.intents.get(self.sel).map(|i| i.id)
        } else {
            None
        }
    }

    /// The approval id an answer key applies to in the Approvals view: the
    /// open detail's request, else the selected row's.
    pub fn selected_approval(&self, snap: &Tier3Snapshot) -> Option<u64> {
        if self.tab != Tier3Tab::Approvals {
            return None;
        }
        self.detail
            .or_else(|| snap.approvals.get(self.sel).map(|a| a.id))
    }
}

/// The status-line hints while the Tier-3 panel has focus: this panel's own
/// keys, read from the live keymap by the status line (`[apprentice_run]`;
/// an unbound action shows no key). `halt` and the way out stay pinned.
pub fn hints(
    snap: &Tier3Snapshot,
    panel: &Tier3Panel,
    server_running: bool,
) -> Vec<(crate::tools::Hint, bool)> {
    use crate::tools::Hint;
    let key =
        |cmd: ApprenticeCmd, verb: &'static str| (Hint::new(Action::Apprentice(cmd), verb), false);
    let mut out = Vec::new();
    if let Some(compose) = &panel.compose {
        let verb = match (compose.kind, snap.running) {
            (ComposeKind::Message, _) => "send to run",
            (ComposeKind::Goal, true) => "add goal",
            (ComposeKind::Goal, false) => "queue goal",
        };
        // The field reads `Enter` itself, so the hint names the key.
        out.push((Hint::typed(Action::Confirm, verb, "enter"), true));
        out.push((Hint::new(Action::Cancel, "cancel"), true));
    } else if panel.tab == Tier3Tab::Approvals && !snap.approvals.is_empty() {
        out.push((
            Hint::new(Action::Apprentice(ApprenticeCmd::Tier3Approve), "approve"),
            true,
        ));
        out.push((
            Hint::new(Action::Apprentice(ApprenticeCmd::Tier3Deny), "deny"),
            true,
        ));
        // Reading the whole request is how an approval is an informed one.
        out.push((
            Hint::new(
                Action::Apprentice(ApprenticeCmd::Tier3Detail),
                if panel.detail.is_some() {
                    "back to list"
                } else {
                    "read all"
                },
            ),
            true,
        ));
        if panel.detail.is_none() {
            out.push(key(ApprenticeCmd::Tier3DenyAll, "deny all"));
            out.push(key(ApprenticeCmd::Tier3AllowAlways, "allow always"));
        }
    } else if !snap.running {
        if !snap.starting {
            out.push((
                Hint::new(Action::Apprentice(ApprenticeCmd::Tier3Start), "start"),
                true,
            ));
        }
        out.push(key(ApprenticeCmd::Tier3Compose(ComposeKind::Goal), "goal"));
        out.push(key(ApprenticeCmd::Tier3TabNext, "view"));
    } else {
        if snap.paused {
            out.push(key(ApprenticeCmd::Tier3Resume, "resume"));
        } else {
            out.push(key(ApprenticeCmd::Tier3Pause, "pause"));
        }
        out.push(key(ApprenticeCmd::Tier3Stop, "stop"));
        out.push(key(
            ApprenticeCmd::Tier3Compose(ComposeKind::Message),
            "message",
        ));
        out.push(key(ApprenticeCmd::Tier3Compose(ComposeKind::Goal), "goal"));
        if panel.tab == Tier3Tab::Plan && !snap.intents.is_empty() {
            out.push(key(ApprenticeCmd::Tier3CancelItem, "cancel item"));
        }
        out.push(key(ApprenticeCmd::Tier3TabNext, "view"));
    }
    // The panic button, whenever there is something to halt.
    if snap.running || snap.starting || server_running {
        out.push((
            Hint::new(Action::Apprentice(ApprenticeCmd::Halt), "halt"),
            true,
        ));
    }
    if panel.compose.is_none() {
        // Leaving for the lens denies what waits, exactly like hiding: the
        // key says so wherever a request waits.
        if !snap.approvals.is_empty() {
            out.push(key(ApprenticeCmd::Zoom, "lens = deny"));
        }
        let hide = if panel.detail.is_some() {
            "back to list"
        } else if snap.approvals.is_empty() {
            "hide"
        } else {
            "hide = deny"
        };
        out.push((Hint::new(Action::Cancel, hide), true));
    }
    out
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

/// A right-aligned per-row mouse control (e.g. a parked request's `[y]`/`[n]`).
struct InlineBtn {
    label: &'static str,
    style: Style,
    target: HitTarget,
}

/// One drawable body row: its spans, the hit target (a selectable row records
/// a `Button` carrying the row-select action), its selectable index, and any
/// right-aligned inline controls (drawn / hit **after** the row, so they win).
struct BodyRow {
    spans: Vec<(String, Style)>,
    target: Option<HitTarget>,
    /// The row's index among the view's selectable rows (`None`: a heading /
    /// filler row that cannot be selected).
    select: Option<usize>,
    inline: Vec<InlineBtn>,
}

impl BodyRow {
    fn text(spans: Vec<(String, Style)>) -> Self {
        Self {
            spans,
            target: None,
            select: None,
            inline: Vec::new(),
        }
    }
}

/// The inner text area inside the window / sheet (matching the AP6 window's
/// padding: 1 cell inside the frame; the sheet has no right padding).
fn inner_rect(place: Placement) -> Rect {
    match place {
        Placement::Window(r) => Rect::new(
            r.x + 2,
            r.y + 1,
            r.width.saturating_sub(4),
            r.height.saturating_sub(2),
        ),
        Placement::Sheet(r) => Rect::new(
            r.x + 1,
            r.y + 1,
            r.width.saturating_sub(1),
            r.height.saturating_sub(1),
        ),
    }
}

/// Draws the Tier-3 panel into the Apprentice window / sheet at `place`,
/// recording hit regions. Pure; no I/O. Reads only the theme and the bytes-free
/// [`Tier3Snapshot`] from `state`; the work is in [`render_panel`] so tests can
/// drive it without a whole [`AppState`].
pub fn render(
    state: &AppState,
    panel: &Tier3Panel,
    place: Placement,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    render_panel(
        &state.theme,
        &state.tier3_snapshot,
        panel,
        place,
        frame,
        hits,
    );
}

/// The pure body of [`render`]: draws the Tier-3 panel from a theme and a
/// snapshot alone.
pub fn render_panel(
    theme: &Theme,
    snap: &Tier3Snapshot,
    panel: &Tier3Panel,
    place: Placement,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let rect = place.rect();
    frame.render_widget(Clear, rect);
    let ground = Style::default().bg(theme.surface).fg(theme.text);
    frame.render_widget(Block::default().style(ground), rect);
    // The body swallows clicks meant for the panes behind it.
    hits.push(rect, HitTarget::Overlay);
    match place {
        Placement::Window(r) => {
            // Titled like the AP6 window's top edge, so the two read as one
            // family and this one says which it is.
            let block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Thick)
                .border_style(Style::default().fg(theme.border_focus))
                .title(Span::styled(
                    FRAME_TITLE,
                    theme.accented().bg(theme.surface),
                ))
                .style(ground);
            frame.render_widget(block, r);
        }
        // The sheet has no frame (it sits above the status line), so a top
        // `─ Apprentice ─` rule separates it from the panes behind it.
        Placement::Sheet(r) => draw_sheet_rule(frame, r, theme),
    }
    let inner = inner_rect(place);
    if inner.width < 10 || inner.height < 4 {
        return;
    }
    let mut y = inner.y;

    // Title: `Tier 3 · <state>`.
    draw_line(
        frame,
        Rect::new(inner.x, y, inner.width, 1),
        title_spans(snap, theme),
    );
    y += 1;

    // AT10 upload-disclosure banner: see [`banner_spans`]. It is drawn for
    // every state (idle, starting, running, ended), so the Start offer
    // already says where a run would upload.
    if let Some(spans) = banner_spans(snap, theme, inner.width) {
        draw_line(frame, Rect::new(inner.x, y, inner.width, 1), spans);
        y += 1;
    }

    // The sub-view switcher (with the Approvals "n waiting" badge).
    draw_switcher(
        frame,
        hits,
        Rect::new(inner.x, y, inner.width, 1),
        panel,
        snap,
        theme,
    );
    y += 1;

    // Reserve the bottom for the controls row, the compose line, and (on the
    // Approvals view with pending sends) the fail-closed footer + the
    // separated "Allow always" line.
    let mut bottom = inner.y + inner.height;
    let controls_y = bottom.saturating_sub(1);
    bottom = controls_y;
    let compose_y = if panel.compose.is_some() {
        let c = bottom.saturating_sub(1);
        bottom = c;
        Some(c)
    } else {
        None
    };
    // The Approvals footer (only when not composing): the "Allow always" line
    // kept apart from Approve / Deny, then the muted fail-closed note.
    let approvals_footer = panel.tab == Tier3Tab::Approvals
        && !snap.approvals.is_empty()
        && panel.compose.is_none()
        && panel.detail.is_none();
    let (allow_y, note_y) = if approvals_footer && bottom.saturating_sub(y) >= 3 {
        let note = bottom.saturating_sub(1);
        bottom = note;
        let allow = bottom.saturating_sub(1);
        bottom = allow;
        (Some(allow), Some(note))
    } else {
        (None, None)
    };

    // The body.
    let body = Rect::new(inner.x, y, inner.width, bottom.saturating_sub(y));
    draw_body(frame, hits, body, panel, snap, theme);

    // The separated "Allow always" line + the fail-closed note.
    if let Some(ay) = allow_y {
        draw_allow_always(
            frame,
            hits,
            Rect::new(inner.x, ay, inner.width, 1),
            snap,
            theme,
        );
    }
    if let Some(ny) = note_y {
        // The panel's own note (an ignored approve, a detail that closed)
        // takes the line while it stands; else the fail-closed reminder.
        let muted = Style::default().fg(theme.text_muted);
        let text = panel.note.map_or(
            "waiting rows are denied if you hide, open the lens, stop or quit",
            PanelNote::text,
        );
        draw_line(
            frame,
            Rect::new(inner.x, ny, inner.width, 1),
            vec![(text.to_owned(), muted)],
        );
    }

    // The compose line (above the controls), with the terminal's caret.
    if let (Some(cy), Some(compose)) = (compose_y, &panel.compose) {
        let caret = draw_compose(
            frame,
            Rect::new(inner.x, cy, inner.width, 1),
            compose,
            theme,
        );
        if let Some(at) = caret {
            frame.set_cursor_position(at);
        }
    }

    // The controls bar (bottom).
    draw_controls(
        frame,
        hits,
        Rect::new(inner.x, controls_y, inner.width, 1),
        panel,
        snap,
        theme,
    );
}

/// The window frame's title (and the sheet rule's label).
const FRAME_TITLE: &str = " Apprentice · Tier 3 run ";

/// The AT10 upload-disclosure banner, built from the engine's disclosure: the
/// running run's wins, else the configured endpoint's `planned_disclosure`.
///
/// Honesty rules: an endpoint that is **not configured** reads `not
/// configured` (never `local`) and names where it is set; a remote endpoint reads `leaves this box`,
/// plus `unencrypted` over plain http; only a loopback endpoint reads `stays
/// on this box`. The verdict is never truncated: only the endpoint label
/// gives way, cut in the **middle** so its port stays.
fn banner_spans(snap: &Tier3Snapshot, theme: &Theme, room: u16) -> Option<Vec<(String, Style)>> {
    let muted = Style::default().fg(theme.text_muted);
    if !snap.running && !snap.endpoint_configured {
        return Some(vec![(
            // CQ-18: says where to set it (there is no demo model).
            "model endpoint not configured · Settings › Apprentice sets it".to_owned(),
            Style::default().fg(theme.warn),
        )]);
    }
    // A live run's own endpoint; with none running, where the next Start
    // would upload (an ended run's endpoint may no longer be the configured
    // one).
    let d = if snap.running {
        snap.upload_disclosure
            .as_ref()
            .or(snap.planned_disclosure.as_ref())?
    } else {
        snap.planned_disclosure
            .as_ref()
            .or(snap.upload_disclosure.as_ref())?
    };
    let (prefix, st) = if d.leaves_box() {
        let wire = if snap.endpoint_plaintext {
            " · unencrypted"
        } else {
            ""
        };
        (
            format!("⚠ remote · leaves this box{wire} · "),
            Style::default()
                .fg(theme.danger)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        ("local · stays on this box · ".to_owned(), muted)
    };
    let ep = super::render::ellipsize_middle(
        &clamp(d.endpoint_label(), 256),
        room.saturating_sub(width(&prefix)),
    );
    Some(vec![(prefix, st), (ep, muted)])
}

/// Draws the sheet's top separator rule `─ Apprentice ─` so the sheet reads as
/// its own surface above the status line (AP-rework; UX must-fix).
fn draw_sheet_rule(frame: &mut Frame, r: Rect, theme: &Theme) {
    if r.width == 0 {
        return;
    }
    let muted = Style::default().fg(theme.text_muted).bg(theme.surface);
    let label = if usize::from(r.width) >= FRAME_TITLE.chars().count() + 4 {
        FRAME_TITLE
    } else {
        " Apprentice "
    };
    let total = usize::from(r.width);
    let shown: String = label.chars().take(total).collect();
    let dashes = total - shown.chars().count();
    let left = dashes / 2;
    let right = dashes - left;
    let line = format!("{}{shown}{}", "─".repeat(left), "─".repeat(right));
    draw_line(frame, Rect::new(r.x, r.y, r.width, 1), vec![(line, muted)]);
}

/// The separated "Allow always" control (UX must-fix 1): kept off the
/// Approve / Deny bar, drawn on its own line with the scope the rule covers, so
/// it is never a one-key no-confirm primary next to Approve. Acts on release.
/// Once a rule is set the line says so, says that the rows already waiting
/// still need an answer (a rule never releases them), and offers the way back.
fn draw_allow_always(
    frame: &mut Frame,
    hits: &mut HitMap,
    area: Rect,
    snap: &Tier3Snapshot,
    theme: &Theme,
) {
    let muted = Style::default().fg(theme.text_muted);
    let btn = Style::default().fg(theme.warn);
    if snap.rules.is_empty() {
        let label = "[ Allow always ]";
        let scope = "  every send this run · still scope-caged";
        draw_line(
            frame,
            area,
            vec![(label.to_owned(), btn), (scope.to_owned(), muted)],
        );
        let w = width(label);
        hits.push(
            Rect::new(area.x, area.y, w.min(area.width), 1),
            HitTarget::ReleaseButton(Box::new(Action::Apprentice(
                ApprenticeCmd::Tier3AllowAlways,
            ))),
        );
        return;
    }
    let label = "[ Clear rule ]";
    let note = "  allow always ON · these rows still ask you";
    draw_line(
        frame,
        area,
        vec![
            (label.to_owned(), btn),
            (note.to_owned(), btn.add_modifier(Modifier::BOLD)),
        ],
    );
    let w = width(label);
    hits.push(
        Rect::new(area.x, area.y, w.min(area.width), 1),
        HitTarget::ReleaseButton(Box::new(Action::Apprentice(ApprenticeCmd::Tier3ClearRules))),
    );
}

/// `1m 05s` / `42s`: a run's working or paused time.
fn fmt_secs(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}h {:02}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

/// `Tier 3 · running · 42s · safe sends auto · mutations ask you`, `Tier 3 ·
/// paused 12s · worked 42s`, `Tier 3 · last run ended · no further intents ·
/// worked 1m 05s`. An ended run never reads as live, a pause is never
/// counted as work, and an active allow-always rule replaces the posture's
/// words (it is what decides now).
fn title_spans(snap: &Tier3Snapshot, theme: &Theme) -> Vec<(String, Style)> {
    let bold = Style::default().fg(theme.text).add_modifier(Modifier::BOLD);
    let muted = Style::default().fg(theme.text_disabled);
    let mut out = vec![("Tier 3".to_owned(), bold)];
    let (word, st) = if snap.starting && !snap.running {
        (
            "starting…".to_owned(),
            Style::default().fg(theme.info).add_modifier(Modifier::BOLD),
        )
    } else if !snap.running {
        match &snap.last_report {
            Some(r) => (
                format!("last run ended · {}", r.outcome.message()),
                Style::default().fg(theme.warn),
            ),
            None => ("off".to_owned(), muted),
        }
    } else if snap.paused {
        (
            match snap.paused_secs {
                Some(p) => format!("paused {}", fmt_secs(p)),
                None => "paused".to_owned(),
            },
            Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
        )
    } else {
        (
            "running".to_owned(),
            Style::default().fg(theme.ok).add_modifier(Modifier::BOLD),
        )
    };
    out.push((" · ".to_owned(), muted));
    out.push((word, st));
    if let Some(secs) = snap.elapsed_secs {
        let t = fmt_secs(secs);
        out.push((
            if snap.running && !snap.paused {
                format!(" · {t}")
            } else {
                format!(" · worked {t}")
            },
            muted,
        ));
    }
    if !snap.running {
        return out;
    }
    if let Some(rule) = snap.rules.first() {
        out.push((" · ".to_owned(), muted));
        out.push((
            format!("allow always ON · {}", clamp(rule, 80)),
            Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
        ));
    } else if let Some(p) = snap.posture {
        // Plain-language gloss instead of the policy jargon (UX must-fix 10).
        out.push((format!(" · {}", posture_label(p)), muted));
    }
    out
}

/// What decides a request of the run, as one sentence for the surfaces
/// outside the panel (the lens's cage view): the allow-always rule in force,
/// else the posture.
pub fn asks_words(snap: &Tier3Snapshot) -> String {
    if let Some(rule) = snap.rules.first() {
        return format!(
            "Allow always is ON ({}): matching requests go out without asking",
            clamp(rule, 120)
        );
    }
    match snap.posture.unwrap_or_default() {
        AutonomyPosture::FreeSafeConfirmMutations => {
            "Safe requests go out without asking; every state-changing request, check and tool run waits for you"
        }
        AutonomyPosture::ConfirmAll => "Every request waits for you",
        AutonomyPosture::UnattendedMutationBudget(_) => {
            "A limited number of state-changing requests go out without asking, then each waits for you"
        }
    }
    .to_owned()
}

/// Where the run panel draws on a screen of `area`: the Apprentice window's
/// corner and sheet rules, but the window **grows with the terminal** (half
/// its width up to [`PANEL_MAX_WIDTH`], two thirds of its height up to
/// [`PANEL_MAX_HEIGHT`]), so a request can be read on a wide screen instead
/// of through a 68-cell slot. Never smaller than the ordinary window.
pub fn placement(area: Rect) -> Option<Placement> {
    use super::render::{RIGHT_GUTTER, WINDOW_MAX_HEIGHT, WINDOW_WIDTH};
    match super::render::placement(area)? {
        Placement::Window(base) => {
            let w = (area.width / 2).clamp(WINDOW_WIDTH, PANEL_MAX_WIDTH);
            let avail = area.height.saturating_sub(4);
            let h = (area.height.saturating_mul(2) / 3)
                .clamp(WINDOW_MAX_HEIGHT.min(avail), PANEL_MAX_HEIGHT)
                .min(avail)
                .max(base.height);
            let bottom = base.y + base.height;
            Some(Placement::Window(Rect::new(
                area.x + area.width.saturating_sub(w + RIGHT_GUTTER),
                bottom.saturating_sub(h),
                w,
                h,
            )))
        }
        sheet => Some(sheet),
    }
}

/// The run panel's widest window.
pub const PANEL_MAX_WIDTH: u16 = 110;
/// The run panel's tallest window.
pub const PANEL_MAX_HEIGHT: u16 = 32;

/// A plain-language posture label for the title (UX must-fix 10): glosses the
/// `AutonomyPosture` jargon (`free safe · confirm mutations`) into what it does.
fn posture_label(p: AutonomyPosture) -> &'static str {
    match p {
        AutonomyPosture::FreeSafeConfirmMutations => "safe sends auto · mutations ask you",
        AutonomyPosture::ConfirmAll => "every send asks you",
        AutonomyPosture::UnattendedMutationBudget(_) => "limited auto mutations · then ask",
    }
}

/// The six-tab switcher, each clickable; the current one is accented+bold. The
/// Approvals entry carries a `warn` "N" badge when sends wait (UX must-fix 2),
/// so a parked mutation is visible from every other view.
fn draw_switcher(
    frame: &mut Frame,
    hits: &mut HitMap,
    area: Rect,
    panel: &Tier3Panel,
    snap: &Tier3Snapshot,
    theme: &Theme,
) {
    let mut x = area.x;
    let current = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
    let other = Style::default().fg(theme.text_disabled);
    let badge_st = Style::default().fg(theme.warn).add_modifier(Modifier::BOLD);
    for (i, tab) in Tier3Tab::ALL.iter().enumerate() {
        if i > 0 {
            let sep = "  ";
            draw_line(
                frame,
                Rect::new(x, area.y, width(sep), 1),
                vec![(sep.to_owned(), other)],
            );
            x += width(sep);
        }
        let label = tab.label();
        // The Approvals entry shows a `N` waiting badge appended to its name.
        let badge = (*tab == Tier3Tab::Approvals && !snap.approvals.is_empty())
            .then(|| format!(" {}", snap.approvals.len()));
        let w = width(label) + badge.as_deref().map_or(0, width);
        if x + w > area.x + area.width {
            break;
        }
        let st = if *tab == panel.tab { current } else { other };
        let mut spans = vec![(label.to_owned(), st)];
        if let Some(b) = badge {
            spans.push((b, badge_st));
        }
        let r = Rect::new(x, area.y, w, 1);
        draw_line(frame, r, spans);
        hits.push(
            r,
            HitTarget::Button(Box::new(Action::Apprentice(ApprenticeCmd::Tier3Tab(*tab)))),
        );
        x += w;
    }
}

/// Builds and draws the current sub-view's body, with selection + scroll.
fn draw_body(
    frame: &mut Frame,
    hits: &mut HitMap,
    area: Rect,
    panel: &Tier3Panel,
    snap: &Tier3Snapshot,
    theme: &Theme,
) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let mut rows = body_rows(panel, snap, theme, area.width);
    let h = usize::from(area.height);
    let first = if panel.detail.is_some() {
        // The detail scrolls by rows; whatever is below the area is named on
        // its last row, so a long request never looks complete.
        let max = rows.len().saturating_sub(h);
        let first = usize::from(panel.scroll).min(max);
        let below = rows.len().saturating_sub(first + h);
        if below > 0 && h > 1 {
            rows.truncate(first + h - 1);
            rows.push(BodyRow::text(vec![(
                format!("↓ {} more rows", below + 1),
                Style::default().fg(theme.warn),
            )]));
        }
        first
    } else {
        // Keep the selected row on screen.
        let sel_line = rows
            .iter()
            .position(|r| r.select == Some(panel.sel))
            .unwrap_or(0);
        if sel_line >= h {
            sel_line + 1 - h
        } else {
            0
        }
    };
    for (i, row) in rows.iter().skip(first).take(h).enumerate() {
        let ry = area.y + u16::try_from(i).unwrap_or(u16::MAX);
        let rect = Rect::new(area.x, ry, area.width, 1);
        let selected = row.select == Some(panel.sel);
        let spans: Vec<(String, Style)> = if selected {
            row.spans
                .iter()
                .map(|(s, st)| (s.clone(), st.add_modifier(Modifier::REVERSED)))
                .collect()
        } else {
            row.spans.clone()
        };
        // Inline controls claim the right edge: clip the row text before them
        // so its ellipsis never lands under a button (UX must-fix 7).
        let inline_total: u16 = row.inline.iter().map(|b| width(b.label) + 1).sum();
        let text_w = rect.width.saturating_sub(inline_total);
        draw_line(frame, Rect::new(rect.x, ry, text_w, 1), spans);
        if let Some(t) = &row.target {
            hits.push(rect, t.clone());
        }
        // Right-aligned inline controls, drawn + hit after the row so they win
        // the cells they cover (HitMap::hit searches newest-first).
        if !row.inline.is_empty() {
            let total = inline_total;
            let mut bx = (rect.x + rect.width).saturating_sub(total);
            for b in &row.inline {
                let w = width(b.label);
                if bx + w > rect.x + rect.width {
                    break;
                }
                let br = Rect::new(bx, ry, w, 1);
                draw_line(frame, br, vec![(b.label.to_owned(), b.style)]);
                hits.push(br, b.target.clone());
                bx += w + 1;
            }
        }
    }
}

/// The current sub-view's rows at `w` cells (the detail wraps to it).
fn body_rows(panel: &Tier3Panel, snap: &Tier3Snapshot, theme: &Theme, w: u16) -> Vec<BodyRow> {
    match panel.tab {
        Tier3Tab::Run => run_rows(snap, panel, theme),
        Tier3Tab::Plan => plan_rows(snap, theme),
        Tier3Tab::Activity => activity_rows(snap, theme),
        Tier3Tab::Findings => findings_rows(snap, theme),
        Tier3Tab::Coverage => coverage_rows(snap, theme),
        Tier3Tab::Approvals => match panel.detail {
            Some(id) => detail_rows(snap, id, theme, w),
            None => approval_rows(snap, panel, theme, w),
        },
    }
}

/// The furthest the open detail scrolls in a panel drawn at `place` (the
/// app's scroll keys stop there; `0`: it fits, or no detail is open).
pub fn detail_scroll_max(
    theme: &Theme,
    snap: &Tier3Snapshot,
    panel: &Tier3Panel,
    place: Placement,
) -> u16 {
    if panel.detail.is_none() {
        return 0;
    }
    let inner = inner_rect(place);
    // Title, banner, switcher above; the controls row below.
    let above = 2 + u16::from(banner_spans(snap, theme, inner.width).is_some());
    let h = inner.height.saturating_sub(above + 1);
    let rows = body_rows(panel, snap, theme, inner.width).len();
    u16::try_from(rows.saturating_sub(usize::from(h))).unwrap_or(u16::MAX)
}

/// The Run view: the goals (status) and the run's counts / terminal outcome.
/// Before a run it lists the goals queued for Start and says what Start
/// still needs (a goal, a configured endpoint, `allow_remote`).
fn run_rows(snap: &Tier3Snapshot, panel: &Tier3Panel, theme: &Theme) -> Vec<BodyRow> {
    let muted = Style::default().fg(theme.text_disabled);
    let text = Style::default().fg(theme.text);
    let warn = Style::default().fg(theme.warn);
    let head = text.add_modifier(Modifier::BOLD);
    let mut out = Vec::new();
    let goal_rows = |out: &mut Vec<BodyRow>| {
        for g in &snap.goals {
            let (word, st) = match g.status {
                GoalStatus::Open if snap.ended => ("not proven", muted),
                GoalStatus::Open => ("open", muted),
                GoalStatus::Proven => ("proven", Style::default().fg(theme.ok)),
                GoalStatus::Abandoned => ("abandoned", Style::default().fg(theme.warn)),
            };
            out.push(BodyRow::text(vec![
                (format!("  [{word}] "), st),
                (clamp(&g.text, 200), text),
            ]));
        }
    };
    let counts = |out: &mut Vec<BodyRow>| {
        let mut spans = vec![
            ("facts ".to_owned(), muted),
            (snap.facts.to_string(), text),
            ("  ·  findings ".to_owned(), muted),
            (snap.findings.to_string(), text),
            ("  ·  coverage ".to_owned(), muted),
            (snap.coverage.to_string(), text),
        ];
        if snap.running {
            spans.push(("  ·  waiting ".to_owned(), muted));
            spans.push((
                snap.approvals.len().to_string(),
                if snap.approvals.is_empty() {
                    text
                } else {
                    warn
                },
            ));
        }
        out.push(BodyRow::text(spans));
    };
    if snap.running {
        out.push(BodyRow::text(vec![("Goals".to_owned(), head)]));
        if snap.goals.is_empty() {
            out.push(BodyRow::text(vec![(
                "  no goals yet · add one with [ Goal ]".to_owned(),
                muted,
            )]));
        }
        goal_rows(&mut out);
        out.push(BodyRow::text(Vec::new()));
        counts(&mut out);
        // What decides a request now: an allow-always rule, with the way back.
        for rule in &snap.rules {
            out.push(BodyRow {
                spans: vec![
                    ("allow always ON · ".to_owned(), warn),
                    (clamp(rule, 120), warn),
                    (" · still scope-caged".to_owned(), muted),
                ],
                target: None,
                select: None,
                inline: vec![InlineBtn {
                    label: "[clear]",
                    style: warn,
                    target: HitTarget::ReleaseButton(Box::new(Action::Apprentice(
                        ApprenticeCmd::Tier3ClearRules,
                    ))),
                }],
            });
        }
        // The model endpoint is not answering: say so, never "thinking".
        if let Some(note) = &snap.planner_note {
            out.push(BodyRow::text(vec![(clamp(note, 240), warn)]));
        }
        return out;
    }
    // The last run, kept readable until the next one starts and labelled as
    // ended (its plan, activity, facts and coverage stay in their views).
    if let Some(r) = snap.last_report.as_ref().filter(|_| snap.ended) {
        out.push(BodyRow::text(vec![
            ("Last run".to_owned(), head),
            (" · ended · ".to_owned(), muted),
            (r.outcome.message().to_owned(), warn),
            (format!(" · {} steps", r.steps), muted),
        ]));
        if snap.goals.is_empty() {
            out.push(BodyRow::text(vec![("  it had no goals".to_owned(), muted)]));
        }
        goal_rows(&mut out);
        counts(&mut out);
        out.push(BodyRow::text(Vec::new()));
        out.push(BodyRow::text(vec![("Next run".to_owned(), head)]));
    } else {
        out.push(BodyRow::text(vec![("Goals".to_owned(), head)]));
    }
    // What Start will seed the run with (typed here, never from a file).
    for g in &panel.goals {
        out.push(BodyRow::text(vec![
            ("  [queued] ".to_owned(), Style::default().fg(theme.info)),
            (clamp(g, 200), text),
        ]));
    }
    if panel.goals.is_empty() {
        out.push(BodyRow::text(vec![(
            "  none queued · add one with [ Goal ], then [ Start ]".to_owned(),
            muted,
        )]));
    }
    if !snap.endpoint_configured {
        out.push(BodyRow::text(vec![(
            "  set Model endpoint and Model in Settings › Apprentice".to_owned(),
            warn,
        )]));
    } else if snap
        .planned_disclosure
        .as_ref()
        .is_some_and(|d| d.leaves_box())
        && !snap.allow_remote
    {
        out.push(BodyRow::text(vec![(
            "  Start is refused · remote endpoint and allow_remote is off".to_owned(),
            warn,
        )]));
    }
    if !snap.ended {
        out.push(BodyRow::text(Vec::new()));
        counts(&mut out);
    }
    out
}

/// The Plan view: the planner's intents (status + text + result), selectable.
fn plan_rows(snap: &Tier3Snapshot, theme: &Theme) -> Vec<BodyRow> {
    let muted = Style::default().fg(theme.text_disabled);
    let text = Style::default().fg(theme.text);
    let mut out = Vec::new();
    // The model endpoint is not answering: the retry state, never "thinking".
    if let Some(note) = snap.planner_note.as_ref().filter(|_| snap.running) {
        out.push(BodyRow::text(vec![(
            clamp(note, 240),
            Style::default().fg(theme.warn),
        )]));
    }
    if snap.intents.is_empty() {
        let hint = if snap.running && snap.planner_note.is_some() {
            "no intents yet · waiting for the model endpoint"
        } else if snap.running && snap.paused {
            "no intents yet · the run is paused"
        } else if snap.running {
            "no intents yet · the planner is thinking"
        } else if snap.ended {
            "the last run planned nothing"
        } else {
            "no intents yet · Start the run to plan"
        };
        out.push(BodyRow::text(vec![(hint.to_owned(), muted)]));
        return out;
    }
    if snap.ended {
        out.push(BodyRow::text(vec![(
            "last run · ended · its plan as it stood".to_owned(),
            muted,
        )]));
    }
    for (i, it) in snap.intents.iter().enumerate() {
        let (word, st) = match it.status {
            // An ended run works on nothing: what it left is named as that.
            IntentStatus::Pending if snap.ended => ("not run", muted),
            IntentStatus::Claimed if snap.ended => ("stopped", muted),
            IntentStatus::Pending => ("pending", muted),
            IntentStatus::Claimed => ("claimed", Style::default().fg(theme.info)),
            // Every send of it was dropped or denied: not an observation.
            IntentStatus::Observed if it.nothing_sent() => {
                ("not sent", Style::default().fg(theme.warn))
            }
            IntentStatus::Observed => ("observed", Style::default().fg(theme.ok)),
            IntentStatus::Failed => ("failed", Style::default().fg(theme.warn)),
        };
        let mut spans = vec![(format!("[{word}] "), st), (clamp(&it.text, 200), text)];
        if let Some(res) = &it.result {
            spans.push((format!(" · {}", clamp(res, 80)), muted));
        }
        // A pending or claimed intent can be cancelled from its own row.
        let inline =
            if snap.running && matches!(it.status, IntentStatus::Pending | IntentStatus::Claimed) {
                vec![InlineBtn {
                    label: "[cancel]",
                    style: Style::default().fg(theme.warn),
                    target: HitTarget::ReleaseButton(Box::new(Action::Apprentice(
                        ApprenticeCmd::Tier3CancelItemAt(it.id),
                    ))),
                }]
            } else {
                Vec::new()
            };
        out.push(BodyRow {
            spans,
            target: Some(HitTarget::Button(Box::new(Action::Apprentice(
                ApprenticeCmd::Tier3SelectAt(i),
            )))),
            select: Some(i),
            inline,
        });
    }
    out
}

/// The Activity view: the live feed, newest first.
fn activity_rows(snap: &Tier3Snapshot, theme: &Theme) -> Vec<BodyRow> {
    let muted = Style::default().fg(theme.text_disabled);
    let text = Style::default().fg(theme.text);
    let mut out = Vec::new();
    if snap.activity.is_empty() {
        out.push(BodyRow::text(vec![(
            if snap.ended {
                "the last run recorded no activity"
            } else {
                "no activity yet · it fills as the run works"
            }
            .to_owned(),
            muted,
        )]));
        return out;
    }
    for (i, a) in snap.activity.iter().enumerate() {
        // A request that did not go out is the row an operator looks for:
        // it gets its own word, whoever stopped it.
        let not_sent = a.summary.starts_with("not sent") || a.summary.starts_with("not run");
        let tag = match a.kind {
            ActivityKind::Note if not_sent => "drop",
            ActivityKind::Worked if a.summary.starts_with("sent ") => "sent",
            k => activity_tag(k),
        };
        let st = match a.kind {
            ActivityKind::FactWritten | ActivityKind::GoalStatus => Style::default().fg(theme.ok),
            ActivityKind::Operator => Style::default().fg(theme.info),
            ActivityKind::Note if not_sent => Style::default().fg(theme.warn),
            _ => muted,
        };
        // The `sent` tag is the row's first word: the summary's own leading
        // `sent ` is not said twice.
        let summary = match tag {
            "sent" => a.summary.strip_prefix("sent ").unwrap_or(&a.summary),
            _ => a.summary.as_str(),
        };
        out.push(BodyRow {
            spans: vec![(format!("{tag} "), st), (clamp(summary, 240), text)],
            target: Some(HitTarget::Button(Box::new(Action::Apprentice(
                ApprenticeCmd::Tier3SelectAt(i),
            )))),
            select: Some(i),
            inline: Vec::new(),
        });
    }
    out
}

/// A short tag for an activity kind.
fn activity_tag(k: ActivityKind) -> &'static str {
    match k {
        ActivityKind::Planned => "plan",
        ActivityKind::Worked => "work",
        ActivityKind::FactWritten => "fact",
        ActivityKind::GoalStatus => "goal",
        ActivityKind::Operator => "oper",
        ActivityKind::Note => "note",
    }
}

/// The Findings view: the facts the workers wrote, with provenance,
/// confidence, their evidence transaction count and the `hxfi` finding ref.
fn findings_rows(snap: &Tier3Snapshot, theme: &Theme) -> Vec<BodyRow> {
    let muted = Style::default().fg(theme.text_disabled);
    let text = Style::default().fg(theme.text);
    let mut out = Vec::new();
    if snap.recent_facts.is_empty() {
        out.push(BodyRow::text(vec![(
            "no facts yet · workers write one for each thing they observe".to_owned(),
            muted,
        )]));
        return out;
    }
    // The same two numbers the Run view counts, so the list and the
    // counters never disagree about what a "finding" is.
    out.push(BodyRow::text(vec![(
        format!("{} facts · {} became findings", snap.facts, snap.findings),
        muted,
    )]));
    for (i, f) in snap.recent_facts.iter().enumerate() {
        let conf = match f.confidence {
            Confidence::Low => "low",
            Confidence::Medium => "med",
            Confidence::High => "high",
        };
        let (prov, pst) = match f.provenance {
            Provenance::Verified => ("verified", Style::default().fg(theme.ok)),
            Provenance::Unverified => ("unverified", Style::default().fg(theme.warn)),
        };
        let mut spans = vec![(format!("[{prov}] "), pst)];
        // The finding mark leads the text, so a narrow row never cuts it.
        if let Some(fid) = f.finding_ref {
            spans.push((
                format!("finding #{fid} · "),
                Style::default().fg(theme.accent),
            ));
        }
        // What the worker judged, before the text for the same reason.
        if let Some(sev) = f.severity {
            spans.push((
                format!("severity {} · ", sev.tag()),
                crate::tools::findings::render::severity_style(sev, theme),
            ));
        }
        spans.push((clamp(&f.text, 200), text));
        spans.push((format!(" · {conf} · {} evid", f.evidence.len()), muted));
        out.push(BodyRow {
            spans,
            target: Some(HitTarget::Button(Box::new(Action::Apprentice(
                ApprenticeCmd::Tier3SelectAt(i),
            )))),
            select: Some(i),
            inline: Vec::new(),
        });
    }
    out
}

/// The Coverage view: what the run has touched.
fn coverage_rows(snap: &Tier3Snapshot, theme: &Theme) -> Vec<BodyRow> {
    let muted = Style::default().fg(theme.text_disabled);
    let text = Style::default().fg(theme.text);
    let mut out = Vec::new();
    if snap.coverage_markers.is_empty() {
        out.push(BodyRow::text(vec![(
            "no coverage yet · one row per request sent or check run".to_owned(),
            muted,
        )]));
        return out;
    }
    for (i, c) in snap.coverage_markers.iter().enumerate() {
        out.push(BodyRow {
            spans: vec![
                (clamp(&c.key, 240), text),
                (format!("  ×{}", c.hits), muted),
            ],
            target: Some(HitTarget::Button(Box::new(Action::Apprentice(
                ApprenticeCmd::Tier3SelectAt(i),
            )))),
            select: Some(i),
            inline: Vec::new(),
        });
    }
    out
}

/// What a waiting row names: the query-free label (`POST host:port /path`,
/// `check <id> on request #N`, `tool <action> on host:port`), with the
/// target appended when the label does not carry it (a check's comes from
/// the engine's pre-flight). The port is always there, so two rows to
/// different ports never look the same.
///
/// A send is named `METHOD host:port /path?query` **with its query** (and
/// any `;param`), read from the URL as the model gave it: two requests to
/// one path must not look the same to the person approving them. (The
/// activity log and the coverage keys keep the query out; this line is only
/// ever shown beside the request it names.) The line comes back escaped and
/// bounded (the model wrote the request: untrusted text).
fn approval_line(a: &hexe_core::apprentice::tier3::ApprovalRequest) -> String {
    if let (Some(method), Some(target), Some(rest)) = (
        a.method.as_deref(),
        a.target.as_deref(),
        a.url
            .as_deref()
            .and_then(|u| u.split_once("://"))
            .map(|u| u.1),
    ) {
        // After the authority: the path and the query, without a fragment.
        let tail = rest.find(['/', '?', '#']).map_or("", |i| &rest[i..]);
        let tail = tail.split('#').next().unwrap_or_default();
        let (path, query) = match tail.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (tail, None),
        };
        let path = if path.is_empty() { "/" } else { path };
        let mut line = format!(
            "{} {} {}",
            clamp(method.trim(), 32),
            clamp(target, 256),
            clamp(path, 512)
        );
        if let Some(q) = query {
            line.push('?');
            line.push_str(&super::render::ellipsize_middle(&clamp(q, 2048), MAX_QUERY));
        }
        return line;
    }
    let label = if a.label.is_empty() {
        a.summary.as_str()
    } else {
        a.label.as_str()
    };
    clamp(
        &match &a.target {
            Some(t) if !label.contains(t.as_str()) => format!("{label} · {t}"),
            _ => label.to_owned(),
        },
        400,
    )
}

/// The Approvals view: the parked sends / checks / tool-runs (uniform from
/// [`ApprovalRequest`]), selectable, with inline approve / deny controls. Every
/// row names its `host:port` (UX must-fix 4); the selected row adds the full
/// URL (or the first detail line) and how to read the whole request. `sel` is
/// the selected row index. A row too long for `w` cells is cut in the
/// **middle**, so the query at its end stays readable.
fn approval_rows(snap: &Tier3Snapshot, panel: &Tier3Panel, theme: &Theme, w: u16) -> Vec<BodyRow> {
    let sel = panel.sel;
    let muted = Style::default().fg(theme.text_disabled);
    let text = Style::default().fg(theme.text);
    let warn = Style::default().fg(theme.warn);
    let mut out = Vec::new();
    if snap.approvals.is_empty() {
        // Why the request that was being read is no longer shown.
        if let Some(note) = panel.note {
            out.push(BodyRow::text(vec![(
                note.text().to_owned(),
                Style::default().fg(theme.text_muted),
            )]));
        }
        out.push(BodyRow::text(vec![(
            if snap.ended {
                "nothing waiting · the last run ended"
            } else {
                "nothing waiting · sends that need you appear here"
            }
            .to_owned(),
            muted,
        )]));
        // A rule in force is why nothing asks: say it, with the way back.
        for rule in snap.rules.iter().filter(|_| snap.running) {
            out.push(BodyRow {
                spans: vec![
                    ("allow always ON · ".to_owned(), warn),
                    (clamp(rule, 120), warn),
                ],
                target: None,
                select: None,
                inline: vec![InlineBtn {
                    label: "[clear]",
                    style: warn,
                    target: HitTarget::ReleaseButton(Box::new(Action::Apprentice(
                        ApprenticeCmd::Tier3ClearRules,
                    ))),
                }],
            });
            out.push(BodyRow::text(vec![(
                "  matching requests go out without asking · still scope-caged".to_owned(),
                muted,
            )]));
        }
        return out;
    }
    for (i, a) in snap.approvals.iter().enumerate() {
        let (tag, tst) = if a.mutating {
            (
                "mutating",
                Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
            )
        } else {
            ("safe", muted)
        };
        let lead = format!("[{tag}] ");
        // The room left of the `[y] [n]` controls.
        let room = w.saturating_sub(width(&lead) + ROW_BUTTONS);
        let spans = vec![
            (lead, tst),
            (
                super::render::ellipsize_middle(&approval_line(a), room),
                text,
            ),
        ];
        out.push(BodyRow {
            spans,
            target: Some(HitTarget::Button(Box::new(Action::Apprentice(
                ApprenticeCmd::Tier3SelectAt(i),
            )))),
            select: Some(i),
            // Per-row approve (`y`, press, ok) / deny (`n`, release, danger —
            // fail-closed).
            inline: vec![
                InlineBtn {
                    label: "[y]",
                    style: Style::default().fg(theme.ok),
                    target: HitTarget::Button(Box::new(Action::Apprentice(
                        ApprenticeCmd::Tier3ApproveAt(a.id),
                    ))),
                },
                InlineBtn {
                    label: "[n]",
                    style: Style::default().fg(theme.danger),
                    target: HitTarget::ReleaseButton(Box::new(Action::Apprentice(
                        ApprenticeCmd::Tier3DenyAt(a.id),
                    ))),
                },
            ],
        });
        // The selected row: the full URL (the query the label leaves out),
        // and the way into the whole request.
        if i == sel {
            let first = a
                .url
                .clone()
                .or_else(|| a.detail.first().map(|l| format!("{} {}", l.label, l.value)))
                .unwrap_or_else(|| a.summary.clone());
            out.push(BodyRow::text(vec![
                ("  → ".to_owned(), muted),
                (clamp(&first, 400), muted),
            ]));
            out.push(BodyRow {
                spans: vec![(
                    format!(
                        "  [ Read all ] {} lines{}",
                        a.detail.len(),
                        if a.truncated { " · truncated" } else { "" }
                    ),
                    Style::default().fg(theme.accent),
                )],
                target: Some(HitTarget::Button(Box::new(Action::Apprentice(
                    ApprenticeCmd::Tier3Detail,
                )))),
                select: None,
                inline: Vec::new(),
            });
        }
    }
    out
}

/// The label column of the detail view.
const DETAIL_LABEL: usize = 8;
/// The most cells of a query a waiting row's name shows (cut in the middle).
const MAX_QUERY: u16 = 120;
/// The cells a waiting row's `[y] [n]` controls take at its right edge.
const ROW_BUTTONS: u16 = 8;

/// Waiting request `id` **in full**: what it is, then every detail line
/// (`label   value`), each value wrapped to the panel (never cut) and
/// escaped (the model wrote it: untrusted, like traffic), then a visible
/// mark when HEXE holds only the first part. Nothing when `id` no longer
/// waits (the panel closes the detail then; it never shows another request).
fn detail_rows(snap: &Tier3Snapshot, id: u64, theme: &Theme, w: u16) -> Vec<BodyRow> {
    let muted = Style::default().fg(theme.text_disabled);
    let text = Style::default().fg(theme.text);
    let warn = Style::default().fg(theme.warn);
    let mut out = Vec::new();
    let Some((sel, a)) = snap.approvals.iter().enumerate().find(|(_, a)| a.id == id) else {
        return out;
    };
    let (tag, tst) = if a.mutating {
        ("mutating", warn.add_modifier(Modifier::BOLD))
    } else {
        ("safe", muted)
    };
    out.push(BodyRow::text(vec![
        (
            format!("Request {} of {} · ", sel + 1, snap.approvals.len()),
            muted,
        ),
        (format!("[{tag}]"), tst),
    ]));
    out.push(BodyRow::text(vec![(
        super::render::ellipsize_middle(&approval_line(a), w),
        text.add_modifier(Modifier::BOLD),
    )]));
    let room = usize::from(w).saturating_sub(DETAIL_LABEL).max(8);
    for line in &a.detail {
        let safe = crate::ui::escape::escaped_text(&line.value);
        let mut label = clamp(&line.label, DETAIL_LABEL - 1);
        let chunks = wrap_cells(&safe, room);
        for chunk in chunks {
            out.push(BodyRow::text(vec![
                (format!("{label:<DETAIL_LABEL$}"), muted),
                (chunk, text),
            ]));
            label = String::new();
        }
    }
    if a.detail.is_empty() {
        out.push(BodyRow::text(vec![(clamp(&a.summary, 400), text)]));
    }
    if a.truncated {
        // How much of the body is shown is on its own `body` line
        // (`N bytes · first M shown`), written where it was cut.
        out.push(BodyRow::text(vec![(
            "… truncated · HEXE shows the first part only".to_owned(),
            warn,
        )]));
    }
    out
}

/// `text` cut into rows of at most `room` cells (by cells, not words: a URL
/// or a body has no spaces to break at). An empty text is one empty row.
fn wrap_cells(text: &str, room: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut row = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let cw = usize::from(width(ch.encode_utf8(&mut [0; 4])));
        if used + cw > room && !row.is_empty() {
            out.push(std::mem::take(&mut row));
            used = 0;
        }
        row.push(ch);
        used += cw;
    }
    out.push(row);
    out
}

/// The compose line (`message> …` / `goal> …`): one row that scrolls
/// sideways so the caret is always in view (a long line shows `…` at the cut
/// edge, never a clipped tail). Returns where the terminal caret goes.
fn draw_compose(
    frame: &mut Frame,
    area: Rect,
    compose: &Compose,
    theme: &Theme,
) -> Option<ratatui::layout::Position> {
    let lead = match compose.kind {
        ComposeKind::Message => "message> ",
        ComposeKind::Goal => "goal> ",
    };
    let accent = Style::default().fg(theme.accent);
    let text_st = Style::default().fg(theme.text);
    let muted = Style::default().fg(theme.text_muted);
    let room = usize::from(area.width.saturating_sub(width(lead)));
    if room < 4 {
        return None;
    }
    let view = compose_window(compose.input.text(), compose.input.cursor(), room);
    let mut spans = vec![Span::styled(lead, accent)];
    if view.cut_left {
        spans.push(Span::styled("…", muted));
    }
    spans.push(Span::styled(view.shown, text_st));
    if view.cut_right {
        spans.push(Span::styled("…", muted));
    }
    // Drawn without `draw_line`'s own clipping: the window already fits.
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
    let x = area.x + width(lead) + u16::try_from(view.caret).unwrap_or(u16::MAX);
    Some(ratatui::layout::Position::new(
        x.min(area.x + area.width.saturating_sub(1)),
        area.y,
    ))
}

/// What a compose field shows of its text (see [`compose_window`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ComposeView {
    /// The visible part of the text (escaped).
    pub shown: String,
    /// The caret's column within the field (counting a left `…`).
    pub caret: usize,
    /// Text is cut off on the left (a `…` is drawn there).
    pub cut_left: bool,
    /// Text is cut off on the right.
    pub cut_right: bool,
}

/// The part of `text` a `room`-cell compose field shows with the caret (a
/// byte offset) in view. Each char is shown through the escape model (a
/// control or spoofing char is its visible escape), so the columns are what
/// is drawn. The field keeps one cell free for a caret past the end.
pub(crate) fn compose_window(text: &str, cursor: usize, room: usize) -> ComposeView {
    let w = |s: &str| usize::from(width(s));
    // Every char as drawn, and whether it starts before the caret.
    let cells: Vec<(String, bool)> = text
        .char_indices()
        .map(|(i, c)| {
            (
                crate::ui::escape::escaped_text(c.encode_utf8(&mut [0; 4])),
                i < cursor,
            )
        })
        .collect();
    let before: usize = cells.iter().filter(|c| c.1).map(|c| w(&c.0)).sum();
    let total: usize = cells.iter().map(|c| w(&c.0)).sum();
    if total < room {
        return ComposeView {
            shown: cells.iter().map(|c| c.0.as_str()).collect(),
            caret: before,
            cut_left: false,
            cut_right: false,
        };
    }
    // Skip whole chars from the left until what is before the caret fits
    // in three quarters of the field (after the left `…`).
    let keep = (room - room / 4).saturating_sub(2).max(1);
    let mut skipped = 0usize;
    let mut first = 0usize;
    while before.saturating_sub(skipped) > keep {
        let Some(c) = cells.get(first) else { break };
        skipped += w(&c.0);
        first += 1;
    }
    let cut_left = first > 0;
    // Room for the text itself: less the left `…` and one cell kept for the
    // right `…` (or the caret past the end).
    let budget = room.saturating_sub(usize::from(cut_left) + 1);
    let mut shown = String::new();
    let mut used = 0usize;
    let mut last = first;
    for c in cells.iter().skip(first) {
        if used + w(&c.0) > budget {
            break;
        }
        shown.push_str(&c.0);
        used += w(&c.0);
        last += 1;
    }
    ComposeView {
        shown,
        caret: usize::from(cut_left) + before.saturating_sub(skipped).min(used),
        cut_left,
        cut_right: last < cells.len(),
    }
}

/// The bottom controls bar, context-dependent. Press-to-act buttons use
/// [`HitTarget::Button`]; destructive ones (Deny, DenyAll, Stop) act on
/// release.
fn draw_controls(
    frame: &mut Frame,
    hits: &mut HitMap,
    area: Rect,
    panel: &Tier3Panel,
    snap: &Tier3Snapshot,
    theme: &Theme,
) {
    let mut buttons: Vec<(String, ApprenticeCmd, bool)> = Vec::new();
    // If a compose line is open, its controls own the bar.
    if panel.compose.is_some() {
        buttons.push(("Submit".to_owned(), ApprenticeCmd::Tier3Submit, false));
        buttons.push(("Cancel".to_owned(), ApprenticeCmd::Tier3ComposeCancel, true));
    } else if panel.tab == Tier3Tab::Approvals && !snap.approvals.is_empty() {
        // Approve / Deny / Deny-all only. "Allow always" is kept off this bar
        // (UX must-fix 1): it is drawn apart on its own line with its scope, so
        // it is never a one-key no-confirm primary next to Approve.
        //
        // The two answers carry the **request id** they were drawn for (the
        // open detail's, else the selected row's), never "whatever is
        // selected when the click arrives".
        if let Some(id) = panel.selected_approval(snap) {
            buttons.push((
                "Approve".to_owned(),
                ApprenticeCmd::Tier3ApproveAt(id),
                true,
            ));
            buttons.push(("Deny".to_owned(), ApprenticeCmd::Tier3DenyAt(id), true));
        }
        if panel.detail.is_some() {
            // The detail is of one request: only its own answers, and back.
            buttons.push(("Back".to_owned(), ApprenticeCmd::Tier3Detail, false));
        } else {
            buttons.push(("Deny all".to_owned(), ApprenticeCmd::Tier3DenyAll, true));
            buttons.push(("Read all".to_owned(), ApprenticeCmd::Tier3Detail, false));
        }
    } else if !snap.running {
        // Before a run: Start (never while one is being brought up), the goal
        // entry that seeds it, and a way to drop what was queued.
        if !snap.starting {
            buttons.push(("Start".to_owned(), ApprenticeCmd::Tier3Start, false));
        }
        buttons.push((
            "Goal".to_owned(),
            ApprenticeCmd::Tier3Compose(ComposeKind::Goal),
            false,
        ));
        if !panel.goals.is_empty() {
            buttons.push((
                "Clear goals".to_owned(),
                ApprenticeCmd::Tier3ClearGoals,
                true,
            ));
        }
    } else {
        if snap.paused {
            buttons.push(("Resume".to_owned(), ApprenticeCmd::Tier3Resume, false));
        } else {
            buttons.push(("Pause".to_owned(), ApprenticeCmd::Tier3Pause, false));
        }
        buttons.push(("Stop".to_owned(), ApprenticeCmd::Tier3Stop, true));
        buttons.push((
            "Message".to_owned(),
            ApprenticeCmd::Tier3Compose(ComposeKind::Message),
            false,
        ));
        buttons.push((
            "Goal".to_owned(),
            ApprenticeCmd::Tier3Compose(ComposeKind::Goal),
            false,
        ));
        if panel.tab == Tier3Tab::Plan && !snap.intents.is_empty() {
            buttons.push((
                "Cancel item".to_owned(),
                ApprenticeCmd::Tier3CancelItem,
                true,
            ));
        }
    }
    draw_buttons(frame, hits, area, &buttons, theme);
}

/// Draws a left-to-right button strip, recording a hit per button that fits.
fn draw_buttons(
    frame: &mut Frame,
    hits: &mut HitMap,
    area: Rect,
    buttons: &[(String, ApprenticeCmd, bool)],
    theme: &Theme,
) {
    let mut x = area.x;
    let gap: u16 = 2;
    for (label, cmd, release) in buttons {
        let text = format!("[ {label} ]");
        let w = width(&text);
        if x + w > area.x + area.width {
            break;
        }
        // Colour by meaning (UX must-fix 5): Approve reads `ok`, the
        // destructive ones (Deny, Deny-all, Stop) read `danger`; the rest keep
        // the armed-release `warn` or the primary `accent`.
        let st = match cmd {
            ApprenticeCmd::Tier3Approve | ApprenticeCmd::Tier3ApproveAt(_) => {
                Style::default().fg(theme.ok)
            }
            ApprenticeCmd::Tier3Deny
            | ApprenticeCmd::Tier3DenyAt(_)
            | ApprenticeCmd::Tier3DenyAll
            | ApprenticeCmd::Tier3Stop => Style::default().fg(theme.danger),
            _ if *release => Style::default().fg(theme.warn),
            _ => Style::default().fg(theme.accent),
        };
        let r = Rect::new(x, area.y, w, 1);
        draw_line(frame, r, vec![(text, st)]);
        let action = Box::new(Action::Apprentice(*cmd));
        let target = if *release {
            HitTarget::ReleaseButton(action)
        } else {
            HitTarget::Button(action)
        };
        hits.push(r, target);
        x += w + gap;
    }
}

/// Draws one row of `(text, style)` spans, truncating with a trailing `…` when
/// they overrun `area.width` (UX must-fix 7: a clipped row shows the ellipsis,
/// never a hard cut).
fn draw_line(frame: &mut Frame, area: Rect, spans: Vec<(String, Style)>) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let line = Line::from(
        clip_spans(spans, area.width)
            .into_iter()
            .map(|(s, st)| Span::styled(s, st))
            .collect::<Vec<_>>(),
    );
    frame.render_widget(Paragraph::new(line), area);
}

/// Truncates `spans` to `max` display columns, appending `…` to the last kept
/// span when anything was dropped. Char-boundary safe; keeps each span's style.
fn clip_spans(spans: Vec<(String, Style)>, max: u16) -> Vec<(String, Style)> {
    let max = usize::from(max);
    let total: usize = spans.iter().map(|(s, _)| usize::from(width(s))).sum();
    if total <= max {
        return spans;
    }
    // Room for the ellipsis itself.
    let budget = max.saturating_sub(1);
    let mut out: Vec<(String, Style)> = Vec::new();
    let mut used = 0usize;
    for (s, st) in spans {
        let w = usize::from(width(&s));
        if used + w <= budget {
            used += w;
            out.push((s, st));
            continue;
        }
        // This span overflows: keep as many leading chars as fit the budget.
        let room = budget.saturating_sub(used);
        let mut kept = String::new();
        let mut kw = 0usize;
        for ch in s.chars() {
            let cw = usize::from(width(&ch.to_string()));
            if kw + cw > room {
                break;
            }
            kept.push(ch);
            kw += cw;
        }
        kept.push('…');
        out.push((kept, st));
        return out;
    }
    // Everything fit under the budget but total exceeded max only by rounding:
    // append an ellipsis to the last span to signal the cut.
    if let Some((s, _)) = out.last_mut() {
        s.push('…');
    }
    out
}

/// Clamps `s` to `max` bytes on a char boundary and escapes control / spoofing
/// characters (model and target text is untrusted, like traffic).
fn clamp(s: &str, max: usize) -> String {
    let safe = crate::ui::escape::escaped_text(s);
    let mut end = safe.len().min(max);
    while end > 0 && !safe.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = safe[..end].to_owned();
    if end < safe.len() {
        out.push('…');
    }
    out
}

#[cfg(test)]
#[path = "tier3_tests.rs"]
mod tier3_tests;
