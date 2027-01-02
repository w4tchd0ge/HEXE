//! Mouse hit-testing: rendering records clickable regions, input resolves
//! pointer events against them into [`Action`]s.
//!
//! [`HitMap`] is an *output* of rendering (`ui::render` returns it), so
//! rendering stays a pure function of state. Later regions win, mirroring
//! draw order: something drawn on top is also hit on top.
//!
//! [`ClickTracker`] turns raw button presses into click / double-click /
//! triple-click, drag and drag-end. Timing comes from an injected [`Clock`]
//! so tests are deterministic.
//!
//! Button semantics (UX spec section 6): [`HitTarget::Button`] and tabs act
//! on **press**; [`HitTarget::ReleaseButton`] (destructive buttons, dialog
//! buttons) and palette rows act on **release inside the same target**, so
//! dragging off cancels. The press itself is reported as a plain click so
//! the owner can focus or highlight. [`HitTarget::Label`] (sub-tab labels)
//! acts on press too, with its own actions for a double click and a middle
//! press.
//!
//! Hover (E5): pointer motion becomes one [`Action::PointerMoved`] carrying
//! the cell and the hover-highlightable region under it
//! ([`HitMap::hover_at`], against the last frame's map like every other
//! mouse event). Only controls are highlightable
//! ([`HitTarget::hoverable`]): buttons, tabs, labels, list rows, palette and
//! menu rows; panes, backdrops and overlay bodies never are. The app marks
//! the frame dirty only when that region changes, and rendering resolves the
//! highlight again against the frame it draws, so it never lags a layout
//! change. Hover never selects, except in a context menu (see
//! [`crate::menu`]).

use std::fmt;
use std::time::{Duration, Instant};

use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};

use crate::action::{Action, MouseAt, ScrollDir};
use crate::config::MouseConfig;
use crate::editor::EditorView;
use crate::keymap::Mods;
use crate::tools::tab::TabId;

/// Something on screen the pointer can hit.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum HitTarget {
    /// A non-destructive control that fires its action on left press.
    Button(Box<Action>),
    /// A destructive or confirming control: the press is a plain click, the
    /// action fires on left release inside the same target.
    ReleaseButton(Box<Action>),
    /// A sub-tab label (Recast's tab strip): a left press fires `press`,
    /// the second press of a double click fires `double` instead, and a
    /// middle press fires `middle`.
    Label {
        /// Fired by a left press (select the tab).
        press: Box<Action>,
        /// Fired by the second press of a double click (rename it).
        double: Box<Action>,
        /// Fired by a middle press (close it).
        middle: Box<Action>,
    },
    /// A pane of a tool: click focuses it, the wheel scrolls it.
    Pane {
        /// The tool's tab.
        tool: TabId,
        /// Pane index within the tool, in reading order.
        pane: usize,
    },
    /// The thin divider between two panes of a tool (split resize). Dragging
    /// it moves the split; hovering it shows a resize affordance. `boundary`
    /// is the index of the earlier pane of the pair.
    PaneGutter {
        /// The tool's tab.
        tool: TabId,
        /// Boundary index: the split between `pane[boundary]` and
        /// `pane[boundary + 1]`.
        boundary: usize,
    },
    /// A row of a list or table pane (absolute row index, not screen row):
    /// click focuses the pane and selects the row, the wheel scrolls the
    /// pane. Multi-click counts only on the same row.
    Row {
        /// The tool's tab.
        tool: TabId,
        /// Pane index within the tool.
        pane: usize,
        /// Row index in the list.
        row: u64,
    },
    /// A discovered insertion point drawn over request bytes (M6 insertion
    /// mode). `index` is the point's index in the active [`InsertionView`]'s
    /// point list; a wrapped point is recorded as several rects sharing one
    /// index. Clicking selects it and opens the checks∩context dropdown;
    /// hovering marks it hot. Only hoverable while insertion mode is active
    /// (the app records these regions only then).
    Point {
        /// The tool's tab.
        tool: TabId,
        /// Pane index within the tool.
        pane: usize,
        /// Point index in the insertion view.
        index: usize,
    },
    /// A command palette result row (index into the filtered list): press
    /// selects, release on the same row runs that row.
    PaletteRow(usize),
    /// A context menu row: press highlights, release on the same row runs
    /// it (or opens its submenu). Hovering an enabled row of the innermost
    /// level highlights it too (E5).
    MenuRow {
        /// Menu level (0 = root, 1 = a submenu).
        level: usize,
        /// Row within that level.
        row: usize,
    },
    /// A scroll bar (playtest A3): a press on the thumb starts a drag that
    /// keeps following the pointer until release, a press on the track
    /// pages toward it, the wheel scrolls what the bar belongs to. The
    /// region's rectangle is the track.
    ScrollBar(Box<ScrollBar>),
    /// The area behind a modal overlay; swallows clicks meant for panes.
    Backdrop,
    /// The body of a modal overlay outside its controls (border, input
    /// line); swallows clicks, takes the wheel.
    Overlay,
    /// A node of the frame's semantic tree (ST3, `semantic-tree.md` §9):
    /// recorded from the layout map by a role renderer. What the pointer
    /// does on it is the node's gesture ([`crate::dispatch::gesture`]),
    /// resolved from the drawn tree: [`HitMap`]'s readers and the
    /// [`ClickTracker`] see that gesture in its place ([`HitMap::lower`]);
    /// a node with no gesture is inert.
    Node(hexe_core::tree::NodeId),
}

/// Which way a [`ScrollBar`] scrolls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScrollAxis {
    /// Rows: the bar stands in a column.
    Vertical,
    /// Columns: the bar lies in a row. The widget draws and drags it; no
    /// pane records one yet (the editor's sideways scroll is the first
    /// candidate).
    #[allow(dead_code)]
    Horizontal,
}

/// What a [`ScrollBar`] scrolls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScrollOwner {
    /// A pane of a tool, scrolled through
    /// [`crate::tools::ToolView::scroll_pane`] as the wheel does. `at` is a
    /// cell inside the scrolled content, for panes that map the pointer
    /// (several lists, an embedded editor).
    Pane {
        /// The tool's tab.
        tool: TabId,
        /// Pane index within the tool.
        pane: usize,
        /// A cell inside the scrolled content.
        at: (u16, u16),
    },
    /// The overlay on top (help, the palette, a menu level, a dialog),
    /// which takes [`Action::ScrollTo`]. `part` tells an overlay's lists
    /// apart (a menu level).
    Overlay {
        /// Which of the overlay's scrolling parts.
        part: usize,
    },
}

impl ScrollOwner {
    /// True when both name the same scrolling thing (a pane's anchor cell
    /// may move between frames).
    pub fn same(self, other: ScrollOwner) -> bool {
        match (self, other) {
            (
                ScrollOwner::Pane { tool, pane, .. },
                ScrollOwner::Pane {
                    tool: t2, pane: p2, ..
                },
            ) => tool == t2 && pane == p2,
            (a, b) => a == b,
        }
    }
}

/// A scroll bar's model: what it scrolls and where the view stands, in the
/// owner's own unit (rows, lines, bytes). No row is ever walked: the bar
/// is drawn and dragged from these three numbers alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScrollBar {
    /// What it scrolls.
    pub owner: ScrollOwner,
    /// Rows or columns.
    pub axis: ScrollAxis,
    /// Size of the whole content.
    pub total: u64,
    /// Size of the part in view.
    pub view: u64,
    /// Where the view starts.
    pub offset: u64,
    /// Set only on the wheel action a drag sends to a pane: the exact
    /// offset to show (an editor jumps there instead of stepping).
    pub goto: Option<u64>,
    /// A minimap (the lens lists' marked column): a press beside the
    /// thumb brings the view to the pointer and holds it, instead of
    /// paging toward it.
    pub jump: bool,
}

impl HitTarget {
    /// The `(tool, pane)` this target lies in, for pane and row targets.
    pub fn pane(&self) -> Option<(TabId, usize)> {
        match self {
            HitTarget::Pane { tool, pane }
            | HitTarget::Row { tool, pane, .. }
            | HitTarget::Point { tool, pane, .. } => Some((*tool, *pane)),
            // A pane's scroll bar lies in its pane.
            HitTarget::ScrollBar(b) => match &b.owner {
                ScrollOwner::Pane { tool, pane, .. } => Some((*tool, *pane)),
                ScrollOwner::Overlay { .. } => None,
            },
            _ => None,
        }
    }

    /// The insertion-point index this target carries (M6), if it is a
    /// [`HitTarget::Point`].
    pub fn point_index(&self) -> Option<usize> {
        match self {
            HitTarget::Point { index, .. } => Some(*index),
            _ => None,
        }
    }

    /// The `(tool, boundary)` this target carries if it is a
    /// [`HitTarget::PaneGutter`] (split resize).
    pub fn gutter(&self) -> Option<(TabId, usize)> {
        match self {
            HitTarget::PaneGutter { tool, boundary } => Some((*tool, *boundary)),
            _ => None,
        }
    }

    /// The action of a press and release that did not move, on a target
    /// that is also dragged (the left panel's button).
    pub fn tap(&self) -> Option<Action> {
        self.gutter()
            .filter(|(_, b)| *b == crate::shell::panel_edge::BUTTON)
            .map(|_| crate::shell::panel_edge::tap())
    }

    /// True for controls the pointer highlights while over them (E5).
    /// Panes (text and editor surfaces), backdrops and overlay bodies are
    /// not controls and never light up.
    pub fn hoverable(&self) -> bool {
        matches!(
            self,
            HitTarget::Button(_)
                | HitTarget::ReleaseButton(_)
                | HitTarget::Label { .. }
                | HitTarget::Row { .. }
                | HitTarget::PaletteRow(_)
                | HitTarget::MenuRow { .. }
                | HitTarget::Point { .. }
                | HitTarget::PaneGutter { .. }
                | HitTarget::ScrollBar(_)
        )
    }

    /// The scroll bar this target is, if it is one.
    pub fn scroll_bar(&self) -> Option<&ScrollBar> {
        match self {
            HitTarget::ScrollBar(b) => Some(b.as_ref()),
            _ => None,
        }
    }

    /// The exact offset a scroll bar drag asks an embedded view for (see
    /// [`ScrollBar::goto`]) on `axis`, when this is the target of such a
    /// wheel action.
    pub fn scroll_goto(&self, axis: ScrollAxis) -> Option<u64> {
        self.scroll_bar()
            .filter(|b| b.axis == axis)
            .and_then(|b| b.goto)
    }

    /// The action a left press on this target fires directly, if any.
    /// Targets without one produce a generic `Click`.
    fn press_action(&self) -> Option<Action> {
        match self {
            HitTarget::Button(a) => Some((**a).clone()),
            HitTarget::Label { press, .. } => Some((**press).clone()),
            // Clicking a point selects it and opens its dropdown (UX 4.5).
            HitTarget::Point { index, .. } => Some(Action::InsertionOpenAt(*index)),
            _ => None,
        }
    }

    /// The action the press numbered `count` (1..=3) of a multi-click
    /// fires directly, if any: a label's double press is its own action.
    fn press_action_for(&self, count: u8) -> Option<Action> {
        match self {
            HitTarget::Label { double, .. } if count == 2 => Some((**double).clone()),
            other => other.press_action(),
        }
    }

    /// A row of a menu, a palette or a picker: letting the button go on it
    /// runs it.
    fn is_list_row(&self) -> bool {
        matches!(self, HitTarget::MenuRow { .. } | HitTarget::PaletteRow(_))
    }

    /// The action a middle press on this target fires, if any.
    fn middle_action(&self) -> Option<Action> {
        match self {
            HitTarget::Label { middle, .. } => Some((**middle).clone()),
            _ => None,
        }
    }

    /// The action a left release fires when the press began on this same
    /// target, if any.
    fn release_action(&self) -> Option<Action> {
        match self {
            HitTarget::ReleaseButton(a) => Some((**a).clone()),
            // The row index travels with the release, so a wheel scroll
            // during the press cannot change which row runs.
            HitTarget::PaletteRow(i) => Some(Action::ActivateRow(*i)),
            HitTarget::MenuRow { level, row } => Some(Action::ActivateMenuRow {
                level: *level,
                row: *row,
            }),
            _ => None,
        }
    }
}

impl fmt::Display for HitTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HitTarget::Button(a) | HitTarget::ReleaseButton(a) => {
                write!(f, "button \"{}\"", a.title())
            }
            HitTarget::Label { press, .. } => write!(f, "label \"{}\"", press.title()),
            HitTarget::Pane { tool, pane } => write!(f, "pane {}.{pane}", tool.slot()),
            HitTarget::PaneGutter { tool, boundary } => {
                write!(f, "gutter {boundary} of tool {}", tool.slot())
            }
            HitTarget::Row { tool, pane, row } => {
                let tool = tool.slot();
                write!(f, "row {} of pane {tool}.{pane}", row.saturating_add(1))
            }
            HitTarget::Point { tool, pane, index } => {
                let tool = tool.slot();
                write!(f, "point {} of pane {tool}.{pane}", index.saturating_add(1))
            }
            HitTarget::PaletteRow(i) => write!(f, "palette row {}", i.saturating_add(1)),
            HitTarget::MenuRow { level, row } => {
                write!(f, "menu row {} (level {level})", row.saturating_add(1))
            }
            HitTarget::ScrollBar(b) => match b.axis {
                ScrollAxis::Vertical => f.write_str("scroll bar"),
                ScrollAxis::Horizontal => f.write_str("horizontal scroll bar"),
            },
            HitTarget::Backdrop => f.write_str("backdrop"),
            HitTarget::Overlay => f.write_str("overlay"),
            HitTarget::Node(id) => write!(f, "node {:016x}", id.0),
        }
    }
}

/// A hover-highlightable region of one frame: where it is and what it is.
/// Two regions with the same target at different places (twin buttons)
/// are different regions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverRegion {
    /// The region's cells.
    pub rect: Rect,
    /// What a click there hits.
    pub target: HitTarget,
}

/// Where the pointer moved to, and the highlightable region there (if any)
/// in the last frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PointerAt {
    /// Zero-based terminal column.
    pub column: u16,
    /// Zero-based terminal row.
    pub row: u16,
    /// The topmost region at that cell when it is a control; `None` over
    /// a pane, a backdrop, an overlay body or nothing.
    pub region: Option<HoverRegion>,
}

/// Geometry a tool recorded while rendering, handed back to it after the
/// frame ([`crate::tools::ToolView::on_layout`]) so paging and mouse
/// mapping use what is actually on screen while rendering stays `&self`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutNote {
    /// A plain area (a table's row area, say).
    Area(Rect),
    /// An embedded message editor's view.
    Editor(EditorView),
}

/// Clickable regions recorded during one frame, plus layout feedback.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HitMap {
    regions: Vec<(Rect, HitTarget)>,
    notes: Vec<(usize, usize, LayoutNote)>,
    images: Vec<crate::render_view::image::ImagePlacement>,
    /// The focused editor's status for the lens shell's status line (U1,
    /// shell.md L9), recorded by the host pane as it draws.
    editor_status: Option<EditorSegment>,
    /// Characters selected in a Render view this frame (lens shell: the
    /// status line says `N ch sel`, QA-2743).
    render_selection: Option<usize>,
    /// The open overlay lets the wheel through its backdrop to the pane
    /// beneath (the Apprentice window, `apprentice.md` §10).
    wheel_through: bool,
    /// Named regions surfaces noted while drawing (Q6: the tutorial's
    /// anchors, `tour.md` §6.1). Not hit-tested.
    named: Vec<(Rect, crate::tutorial::anchor::Region)>,
    /// Targets drawn under an overlay that must stay clickable over its
    /// backdrop (UX-03-03 #3: a dialog's `Esc close` status hint); pushed
    /// on top by [`HitMap::flush_on_top`] once the overlay is drawn.
    on_top: Vec<(Rect, HitTarget)>,
    /// The layout map (`docs/arch/semantic-tree.md` §9): which tree node
    /// each drawn rect belongs to, in draw order. Recorded by the role
    /// renderers; not hit-tested yet (ST3 resolves the mouse through it).
    layout: Vec<(Rect, hexe_core::tree::NodeId, crate::ui::roles::Part)>,
    /// What the pointer does on each [`HitTarget::Node`] region's node
    /// (ST3): its gesture as the drawn tree resolved it.
    gestures: std::collections::HashMap<hexe_core::tree::NodeId, HitTarget>,
    /// What a wheel notch runs over a node with a wheel of its own (up,
    /// down), [`HitMap::wheel_node`].
    wheels: std::collections::HashMap<hexe_core::tree::NodeId, (Action, Action)>,
    /// The one-line text fields an overlay drew (an overlay is not in the
    /// view's tree, so its fields say so here; a view's are nodes).
    text_fields: Vec<Rect>,
    /// Where the things that open and close with a motion are drawn
    /// ([`crate::eyecandy::motion`]).
    opened: Vec<(Rect, crate::eyecandy::motion::Thing)>,
    /// Where a list row shows its tags, by row node (the eye candy of a new
    /// tag lights them). Not hit-tested.
    tagged: Vec<(Rect, hexe_core::tree::NodeId)>,
    /// What jump mode drew over the frame (`crate::jump`); `Some(None)`
    /// when the screen is no longer the one its labels were given for.
    pub jump: Option<Option<crate::jump::Jump>>,
}

/// The focused editor's status and its host's caveat forms (longest first),
/// handed from the pane that drew it to the status line (lens shell, U1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorSegment {
    /// The editor's status.
    pub status: crate::editor::EditorStatus,
    /// The host's own caveat, longest form first (it replaces the editor's
    /// caveat; see [`crate::tools::border::editor_status_fit`]).
    pub caveats: Vec<String>,
    /// The caveat is advice the status line is the only place for (what to
    /// do about a variable a cast left as typed, QA-2431): it takes its
    /// room before the tool hints, never before the pinned ones.
    pub advice: bool,
    /// A caveat form the status line keeps whole before its tool hints
    /// give way, where the pinned hints leave it room, instead of the shortest one
    /// (QA-2908: the length cue that names its switch): how many leading
    /// forms of `caveats` come before them, and the held forms, longest
    /// first (the shortest is the least the segment is given).
    pub hold: Option<(usize, Vec<String>)>,
}

impl HitMap {
    /// An empty map.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records `target` over `rect` above everything drawn later in the
    /// frame (an overlay's backdrop included), once
    /// [`HitMap::flush_on_top`] runs.
    pub fn push_on_top(&mut self, rect: Rect, target: HitTarget) {
        if !rect.is_empty() {
            self.on_top.push((rect, target));
        }
    }

    /// Pushes the targets [`HitMap::push_on_top`] kept back.
    pub fn flush_on_top(&mut self) {
        let kept = std::mem::take(&mut self.on_top);
        self.regions.extend(kept);
    }

    /// Records `target` over `rect`; later pushes sit on top.
    pub fn push(&mut self, rect: Rect, target: HitTarget) {
        if !rect.is_empty() {
            self.regions.push((rect, target));
        }
    }

    /// Records `target` over the cells of the one-row `rect` that no control
    /// recorded so far ([`HitTarget::Button`], [`HitTarget::ReleaseButton`],
    /// [`HitTarget::Label`]) covers, as one region per
    /// free run. For the lens shell's stacked splitter, which is a header
    /// rule that also carries the pane's view switch, deck titles and badges
    /// (U1): the controls keep their clicks, the rest of the rule drags.
    /// Taller rects are pushed whole.
    pub fn push_beneath_controls(&mut self, rect: Rect, target: HitTarget) {
        if rect.height != 1 {
            self.push(rect, target);
            return;
        }
        let mut taken: Vec<(u16, u16)> = self
            .lowered()
            .filter(|(r, t)| {
                matches!(
                    t,
                    HitTarget::Button(_) | HitTarget::ReleaseButton(_) | HitTarget::Label { .. }
                ) && r.y <= rect.y
                    && rect.y < r.bottom()
            })
            .map(|(r, _)| (r.x, r.right()))
            .collect();
        taken.sort_unstable();
        let mut x = rect.x;
        for (start, end) in taken {
            if start > x {
                let run_end = start.min(rect.right());
                if run_end > x {
                    self.push(Rect::new(x, rect.y, run_end - x, 1), target.clone());
                }
            }
            x = x.max(end);
            if x >= rect.right() {
                return;
            }
        }
        if rect.right() > x {
            self.push(Rect::new(x, rect.y, rect.right() - x, 1), target);
        }
    }

    /// Lens shell (U1, shell.md L5): trims every one-row, multi-cell
    /// [`HitTarget::PaneGutter`] (a stacked splitter, which is the lower
    /// pane's header rule) to the cells of `buf` that draw plain rule fill
    /// (`─`/`━`), split into one region per run in place, so z-order holds.
    /// The title, `▸`, the meta, the caveat mark and any rule text or control
    /// fall through to what lies beneath (the pane: a press focuses it). The
    /// vertical `│` splitter (one cell wide) is left alone. Call after the
    /// tool's panes are drawn, under the lens shell only.
    pub fn trim_rule_gutters(&mut self, buf: &ratatui::buffer::Buffer) {
        let is_fill = |x: u16, y: u16| {
            buf.cell(Position::new(x, y)).is_some_and(|c| {
                let s = c.symbol();
                s == crate::shell::RULE || s == crate::shell::RULE_FOCUS
            })
        };
        let old = std::mem::take(&mut self.regions);
        for (rect, target) in old {
            let stacked_gutter = matches!(target, HitTarget::PaneGutter { .. })
                && rect.height == 1
                && rect.width > 1;
            if !stacked_gutter {
                self.regions.push((rect, target));
                continue;
            }
            let mut x = rect.x;
            while x < rect.right() {
                if !is_fill(x, rect.y) {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < rect.right() && is_fill(x, rect.y) {
                    x += 1;
                }
                self.regions
                    .push((Rect::new(start, rect.y, x - start, 1), target.clone()));
            }
        }
    }

    /// Names `rect` as `region` (Q6: a tutorial anchor; a cheap note, not
    /// a hit target).
    pub fn name(&mut self, rect: Rect, region: crate::tutorial::anchor::Region) {
        if !rect.is_empty() {
            self.named.push((rect, region));
        }
    }

    /// `thing`, which opens and closes with a motion, is drawn in `rect`.
    pub fn opens(&mut self, thing: crate::eyecandy::motion::Thing, rect: Rect) {
        if !rect.is_empty() {
            self.opened.push((rect, thing));
        }
    }

    /// The row `id` shows its tags in `rect`.
    pub fn tags_at(&mut self, rect: Rect, id: hexe_core::tree::NodeId) {
        if !rect.is_empty() {
            self.tagged.push((rect, id));
        }
    }

    /// Where this frame's list rows show their tags.
    pub fn tagged(&self) -> &[(Rect, hexe_core::tree::NodeId)] {
        &self.tagged
    }

    /// The things of this frame that open and close with a motion.
    pub fn opened(&self) -> &[(Rect, crate::eyecandy::motion::Thing)] {
        &self.opened
    }

    /// The named regions of this frame, in the order they were noted.
    pub fn named(&self) -> &[(Rect, crate::tutorial::anchor::Region)] {
        &self.named
    }

    /// Records that `rect` draws `part` of tree node `node` (the layout
    /// map, §9). Empty rects are not recorded.
    pub fn place(
        &mut self,
        rect: Rect,
        node: hexe_core::tree::NodeId,
        part: crate::ui::roles::Part,
    ) {
        if !rect.is_empty() {
            self.layout.push((rect, node, part));
        }
    }

    /// Records that `rect` draws `part` of node `node` and is hit-tested
    /// as that node ([`HitTarget::Node`]); `gesture` is what the pointer
    /// does there ([`crate::dispatch::gesture`], or a custom widget's own
    /// pane), `None` for an inert node. Empty rects are not recorded.
    pub fn place_node(
        &mut self,
        rect: Rect,
        node: hexe_core::tree::NodeId,
        part: crate::ui::roles::Part,
        gesture: Option<HitTarget>,
    ) {
        if rect.is_empty() {
            return;
        }
        self.place(rect, node, part);
        match gesture {
            // A node's gesture is never another node (no chains to follow).
            Some(HitTarget::Node(_)) | None => {}
            Some(g) => {
                self.gestures.insert(node, g);
            }
        }
        self.push(rect, HitTarget::Node(node));
    }

    /// Records what a wheel notch over node `node` runs: `up` and `down`
    /// (a role's wheel, rule 12: the `TabList` role steps its tabs). The
    /// node must be placed with [`HitMap::place_node`]; over anything
    /// else the wheel scrolls what is under the pointer, as before.
    pub fn wheel_node(&mut self, node: hexe_core::tree::NodeId, up: Action, down: Action) {
        self.wheels.insert(node, (up, down));
    }

    /// What a wheel notch at a cell runs when the topmost region there is
    /// a node with a wheel of its own ([`HitMap::wheel_node`]).
    pub fn wheel_at(&self, column: u16, row: u16, down: bool) -> Option<&Action> {
        let (up, dn) = self.wheels.get(&self.node_at(column, row)?)?;
        Some(if down { dn } else { up })
    }

    /// How many regions are recorded so far (ST5: the mark a lens adopts
    /// a shared widget's regions from, [`HitMap::adopt_since`]).
    pub fn mark(&self) -> usize {
        self.regions.len()
    }

    /// Re-records each region pushed since `from` that `pick` names a node
    /// for as that node's region (ST5: a shared widget's controls placed as
    /// the lens's nodes): the region becomes [`HitTarget::Node`] at the
    /// same place in push order, and its old target the node's gesture.
    pub fn adopt_since(
        &mut self,
        from: usize,
        mut pick: impl FnMut(&HitTarget) -> Option<hexe_core::tree::NodeId>,
    ) {
        let end = self.regions.len();
        for i in from..end {
            let Some((rect, target)) = self.regions.get_mut(i) else {
                break;
            };
            if matches!(target, HitTarget::Node(_)) {
                continue;
            }
            let Some(node) = pick(target) else {
                continue;
            };
            let rect = *rect;
            let old = std::mem::replace(target, HitTarget::Node(node));
            self.layout.push((rect, node, crate::ui::roles::Part::Body));
            self.gestures.insert(node, old);
        }
    }

    /// Runs `wrap` over the button presses recorded since `from` (a
    /// [`HitMap::mark`]), a node's gesture included; a press it answers
    /// `Some` for is replaced. For a host that draws a shared widget twice
    /// and has to know which of the two was pressed.
    pub fn wrap_presses(&mut self, from: usize, wrap: impl Fn(&Action) -> Option<Action>) {
        for (_, target) in self.regions.iter_mut().skip(from) {
            let press = match target {
                HitTarget::Node(id) => match self.gestures.get_mut(id) {
                    Some(HitTarget::Button(press)) => press,
                    _ => continue,
                },
                HitTarget::Button(press) => press,
                _ => continue,
            };
            if let Some(wrapped) = wrap(press) {
                **press = wrapped;
            }
        }
    }

    /// `target` as the pointer meets it: a [`HitTarget::Node`] becomes its
    /// node's gesture (itself, inert, when it has none); anything else is
    /// itself.
    pub fn lower<'a>(&'a self, target: &'a HitTarget) -> &'a HitTarget {
        match target {
            HitTarget::Node(id) => self.gestures.get(id).unwrap_or(target),
            t => t,
        }
    }

    /// The tree node recorded topmost at a cell, if a node region is the
    /// topmost region there (mouse → node, §9).
    #[allow(dead_code)] // agents (ST4); tests
    pub fn node_at(&self, column: u16, row: u16) -> Option<hexe_core::tree::NodeId> {
        let p = Position::new(column, row);
        match self.regions.iter().rev().find(|(r, _)| r.contains(p)) {
            Some((_, HitTarget::Node(id))) => Some(*id),
            _ => None,
        }
    }

    /// Records a one-line text field drawn in `rect` whose cells are not
    /// (or not all) its node's.
    pub fn text_field(&mut self, rect: Rect) {
        self.text_fields.push(rect);
    }

    /// The rects recorded by [`Self::text_field`].
    #[cfg(test)]
    pub fn text_field_rects(&self) -> &[Rect] {
        &self.text_fields
    }

    /// True for a cell of a field recorded by [`Self::text_field`].
    pub fn text_field_at(&self, column: u16, row: u16) -> bool {
        let p = Position::new(column, row);
        self.text_fields.iter().any(|r| r.contains(p))
    }

    /// The layout map of this frame, in draw order.
    #[allow(dead_code)] // the export adapter (ST4); tests
    pub fn layout(&self) -> &[(Rect, hexe_core::tree::NodeId, crate::ui::roles::Part)] {
        &self.layout
    }

    /// Every recorded `(rect, target)`, in push order (structural tests;
    /// the Q1 modes read the split gutters and list rows a frame drew).
    /// Node regions are [`HitTarget::Node`] here; [`HitMap::lowered`]
    /// gives what the pointer meets.
    pub fn regions(&self) -> &[(Rect, HitTarget)] {
        &self.regions
    }

    /// How many windows lie over the screen: each has its backdrop.
    pub fn windows(&self) -> usize {
        let regions = self.regions.iter();
        regions.filter(|(_, t)| *t == HitTarget::Backdrop).count()
    }

    /// Every recorded `(rect, target)` as the pointer meets it (node
    /// regions lowered to their gestures, [`HitMap::lower`]).
    pub fn lowered(&self) -> impl DoubleEndedIterator<Item = (Rect, &HitTarget)> + Clone + '_ {
        self.regions.iter().map(|(r, t)| (*r, self.lower(t)))
    }

    /// Records a picture the frame drew or wants (R3): the event loop
    /// encodes what is missing and the terminal layer draws the pixels.
    pub fn push_image(&mut self, placement: crate::render_view::image::ImagePlacement) {
        if !placement.rect.is_empty() {
            self.images.push(placement);
        }
    }

    /// Records the focused editor's status for the status line (lens shell;
    /// the last one drawn wins, and only the focused editor records one).
    pub fn set_editor_status(&mut self, segment: EditorSegment) {
        self.editor_status = Some(segment);
    }

    /// Marks the editor status recorded this frame as advice
    /// ([`EditorSegment::advice`]); nothing to mark without one.
    pub fn editor_status_is_advice(&mut self) {
        if let Some(seg) = &mut self.editor_status {
            seg.advice = true;
        }
    }

    /// Records a Render view's selection size for the status line (lens
    /// shell, QA-2743; the last one drawn wins).
    pub fn set_render_selection(&mut self, chars: usize) {
        self.render_selection = Some(chars);
    }

    /// The Render-view selection size recorded this frame, if any.
    pub fn render_selection(&self) -> Option<usize> {
        self.render_selection
    }

    /// Gives the status line caveat forms to keep whole
    /// ([`EditorSegment::hold`]): `forms` (longest first), after the first
    /// `lead` forms; nothing to mark without a status or without a form.
    pub fn editor_status_holds(&mut self, lead: usize, forms: Vec<String>) {
        if let Some(seg) = &mut self.editor_status {
            if !forms.is_empty() {
                seg.hold = Some((lead, forms));
            }
        }
    }

    /// The focused editor's status recorded this frame, if any.
    pub fn editor_status(&self) -> Option<&EditorSegment> {
        self.editor_status.as_ref()
    }

    /// The frame's pictures.
    pub fn images(&self) -> &[crate::render_view::image::ImagePlacement] {
        &self.images
    }

    /// The frame's pictures, to mark the covered ones after the frame is
    /// finished.
    pub fn images_mut(&mut self) -> &mut [crate::render_view::image::ImagePlacement] {
        &mut self.images
    }

    /// Records layout feedback for tool `tool`, under the tool's own `slot`
    /// number. `tool` is a tab ([`TabId`]) or one of the app's own note
    /// keys (`SCREEN_NOTE` and the like, plain numbers no tab can have).
    pub fn note(&mut self, tool: impl Into<usize>, slot: usize, note: LayoutNote) {
        self.notes.push((tool.into(), slot, note));
    }

    /// Layout feedback recorded for `tool`, as `(slot, note)`.
    pub fn notes_for(
        &self,
        tool: impl Into<usize>,
    ) -> impl Iterator<Item = (usize, LayoutNote)> + '_ {
        let tool = tool.into();
        self.notes
            .iter()
            .filter(move |(t, _, _)| *t == tool)
            .map(|(_, slot, n)| (*slot, *n))
    }

    /// Topmost target containing the cell, if any.
    pub fn hit(&self, column: u16, row: u16) -> Option<&HitTarget> {
        let p = Position::new(column, row);
        self.lowered()
            .rev()
            .find(|(r, _)| r.contains(p))
            .map(|(_, t)| t)
    }

    /// Topmost region containing the cell, with its rectangle.
    pub fn region_at(&self, column: u16, row: u16) -> Option<(Rect, &HitTarget)> {
        let p = Position::new(column, row);
        self.lowered().rev().find(|(r, _)| r.contains(p))
    }

    /// What the wheel acts on at a cell: under an overlay's backdrop that
    /// lets the wheel through, the pane beneath; the pane beneath a button
    /// drawn straight onto it (the wheel scrolls what is under the
    /// pointer); otherwise the topmost target, as for clicks.
    pub fn wheel_target(&self, column: u16, row: u16) -> Option<&HitTarget> {
        let p = Position::new(column, row);
        let mut above = self.lowered().rev().filter(|(r, _)| r.contains(p));
        let top = above.clone().next().map(|(_, t)| t);
        let bar = above
            .find(|(_, t)| matches!(t, HitTarget::Backdrop))
            .map(|(_, t)| t);
        match bar {
            // An overlay that lets the wheel through: a pane beneath its
            // backdrop scrolls (the wheel moves no focus).
            _ if self.wheel_through && top == Some(&HitTarget::Backdrop) => self
                .hit_beneath_backdrop(column, row)
                .filter(|t| t.pane().is_some())
                .or(top),
            // A button drawn straight onto a pane (the Traffic minimap
            // cell, QA-1685): the wheel scrolls the pane it sits in; the
            // click is still the button's.
            _ if matches!(
                top,
                Some(HitTarget::Button(_) | HitTarget::ReleaseButton(_))
            ) =>
            {
                let mut beneath = self.lowered().rev().filter(|(r, _)| r.contains(p));
                beneath
                    .nth(1)
                    .map(|(_, t)| t)
                    .filter(|t| t.pane().is_some())
                    .or(top)
            }
            // A scroll bar: the wheel scrolls what it is drawn on (A3).
            _ if matches!(top, Some(HitTarget::ScrollBar(_))) => self
                .lowered()
                .rev()
                .filter(|(r, t)| r.contains(p) && !matches!(t, HitTarget::ScrollBar(_)))
                .map(|(_, t)| t)
                .next()
                .or(top),
            _ => top,
        }
    }

    /// Records the scroll bars the frame's editors drew (A3): an editor
    /// has no hit map, so its bar rides on its [`LayoutNote::Editor`] and
    /// is recorded here, on top of the pane it lies in. A bar that
    /// something covers (an overlay, a dropdown) is left out. Call once,
    /// after everything is drawn.
    pub fn place_editor_bars(&mut self) {
        let bars: Vec<(Rect, ScrollBar)> = self
            .notes
            .iter()
            .filter_map(|(_, _, n)| match n {
                LayoutNote::Editor(v) => v.vbar.map(|b| (v, b)),
                LayoutNote::Area(_) => None,
            })
            .filter_map(|(v, b)| {
                let t = b.track;
                let owner = |y: u16| self.hit(t.x, y).and_then(HitTarget::pane);
                let (tool, pane) = owner(t.y)?;
                let free = (t.y..t.bottom()).all(|y| owner(y) == Some((tool, pane)));
                free.then(|| {
                    let bar = ScrollBar {
                        owner: ScrollOwner::Pane {
                            tool,
                            pane,
                            at: (v.text.x, v.text.y),
                        },
                        ..b.model()
                    };
                    (t, bar)
                })
            })
            .collect();
        for (track, bar) in bars {
            self.push(track, HitTarget::ScrollBar(Box::new(bar)));
        }
    }

    /// Lets the wheel through the topmost overlay's backdrop to the pane
    /// beneath (see [`HitMap::wheel_target`]); clicks still hit the backdrop.
    pub fn wheel_through_backdrop(&mut self) {
        self.wheel_through = true;
    }

    /// The region the pointer highlights at a cell: the topmost one, when
    /// it is a control ([`HitTarget::hoverable`]). Something drawn on top
    /// (a backdrop) hides the controls beneath it.
    pub fn hover_at(&self, column: u16, row: u16) -> Option<HoverRegion> {
        let (rect, target) = self.region_at(column, row)?;
        target.hoverable().then(|| HoverRegion {
            rect,
            target: target.clone(),
        })
    }

    /// The topmost target at a cell *under* the overlay backdrop there, if
    /// one covers it: what lies beneath an open overlay.
    pub fn hit_beneath_backdrop(&self, column: u16, row: u16) -> Option<&HitTarget> {
        let p = Position::new(column, row);
        let backdrop = self
            .regions
            .iter()
            .rposition(|(r, t)| *t == HitTarget::Backdrop && r.contains(p))?;
        self.regions
            .get(..backdrop)?
            .iter()
            .rev()
            .find(|(r, _)| r.contains(p))
            .map(|(_, t)| self.lower(t))
    }

    /// Number of recorded regions.
    #[allow(dead_code)] // diagnostics / tests
    pub fn len(&self) -> usize {
        self.regions.len()
    }

    /// True if nothing is clickable.
    #[allow(dead_code)] // diagnostics / tests
    pub fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }
}

/// Source of the current time for multi-click detection.
pub trait Clock {
    /// Now.
    fn now(&self) -> Instant;
}

/// The real monotonic clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// Multi-click thresholds for the `[mouse]` settings.
pub fn click_config(mouse: &MouseConfig) -> ClickConfig {
    ClickConfig {
        interval: Duration::from_millis(mouse.double_click_ms),
        ..ClickConfig::default()
    }
}

/// Multi-click thresholds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClickConfig {
    /// Max time between presses of a double/triple click.
    pub interval: Duration,
    /// Max distance (cells, per axis) between presses; 0 = same cell.
    pub max_distance: u16,
}

impl Default for ClickConfig {
    fn default() -> Self {
        Self {
            interval: Duration::from_millis(400),
            max_distance: 0,
        }
    }
}

#[derive(Debug, Clone)]
struct LastPress {
    at: Instant,
    column: u16,
    row: u16,
    /// What the press landed on: a click sequence never spans targets, so
    /// a quick press after an overlay closed is not a double-click on
    /// whatever was underneath.
    target: Option<HitTarget>,
    /// [`HitMap::windows`] then.
    windows: usize,
    count: u8,
}

/// Turns mouse events into click-count-aware [`Action`]s.
#[derive(Debug)]
pub struct ClickTracker<C: Clock = SystemClock> {
    clock: C,
    config: ClickConfig,
    last: Option<LastPress>,
    /// Where the left button went down, while it is held.
    pressed: Option<MouseAt>,
    dragging: bool,
}

impl Default for ClickTracker<SystemClock> {
    fn default() -> Self {
        Self::new(SystemClock, ClickConfig::default())
    }
}

impl<C: Clock> ClickTracker<C> {
    /// True while the left button is held down (a press not yet released
    /// or forgotten): live views hold their updates then (EG5, P6 rule 4).
    pub fn button_held(&self) -> bool {
        self.pressed.is_some()
    }

    /// A tracker with an explicit clock and thresholds.
    pub fn new(clock: C, config: ClickConfig) -> Self {
        Self {
            clock,
            config,
            last: None,
            pressed: None,
            dragging: false,
        }
    }

    /// Replaces the thresholds (config reload); an in-progress sequence
    /// continues under the new ones.
    pub fn set_config(&mut self, config: ClickConfig) {
        self.config = config;
    }

    /// How many presses the last one completed (1, 2 or 3).
    pub fn presses(&self) -> u8 {
        self.last.as_ref().map_or(0, |l| l.count)
    }

    /// Forgets the held press: its release fires no button and ends no
    /// drag (a dialog swallowed it in its input grace, QA-37).
    pub fn forget_press(&mut self) {
        self.pressed = None;
        self.dragging = false;
    }

    /// Forgets a press held on a list row after a `key`, the wheel or a
    /// resize, where letting the button go could run another row than the
    /// pressed one (QA-MENU-3). In a menu that is the row on the cell by
    /// then. A palette's or a picker's row is known by its entry, which only
    /// typing changes.
    pub fn forget_row_press(&mut self, key: bool) {
        let other = match self.pressed.as_ref().and_then(|p| p.target.as_ref()) {
            Some(HitTarget::MenuRow { .. }) => true,
            Some(HitTarget::PaletteRow(_)) => key,
            _ => false,
        };
        if other {
            self.forget_press();
        }
    }

    /// Resolves a mouse event against `hits`. `None` for events hexe
    /// ignores (middle button, releases that end no drag and fire no
    /// button). Pointer motion is a [`Action::PointerMoved`].
    pub fn translate(&mut self, ev: &MouseEvent, hits: &HitMap) -> Option<Action> {
        if ev.kind == MouseEventKind::Moved {
            return Some(Action::PointerMoved(PointerAt {
                column: ev.column,
                row: ev.row,
                region: hits.hover_at(ev.column, ev.row),
            }));
        }
        let wheel = matches!(
            ev.kind,
            MouseEventKind::ScrollUp
                | MouseEventKind::ScrollDown
                | MouseEventKind::ScrollLeft
                | MouseEventKind::ScrollRight
        );
        // A node with a wheel of its own (a tab list steps its tabs).
        let notch = match ev.kind {
            MouseEventKind::ScrollUp => Some(false),
            MouseEventKind::ScrollDown => Some(true),
            _ => None,
        };
        if let Some(a) = notch.and_then(|down| hits.wheel_at(ev.column, ev.row, down)) {
            return Some(a.clone());
        }
        let target = if wheel {
            hits.wheel_target(ev.column, ev.row)
        } else {
            hits.hit(ev.column, ev.row)
        };
        let at = MouseAt {
            column: ev.column,
            row: ev.row,
            target: target.cloned(),
            mods: Mods::from_crossterm(ev.modifiers),
        };
        match ev.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let windows = hits.windows();
                if self.stray(&at, windows) {
                    self.forget_press();
                    return None;
                }
                let count = self.press(&at, windows);
                self.pressed = Some(at.clone());
                self.dragging = false;
                if let Some(a) = at.target.as_ref().and_then(|t| t.press_action_for(count)) {
                    return Some(a);
                }
                Some(match count {
                    1 => Action::Click(at),
                    2 => Action::DoubleClick(at),
                    _ => Action::TripleClick(at),
                })
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                let from = self.pressed.clone()?;
                // A hand that slips a row along the panel's button still
                // clicks it: only a sideways move resizes.
                let slip = !self.dragging && from.column == at.column;
                if slip && from.target.as_ref().is_some_and(|t| t.tap().is_some()) {
                    return None;
                }
                self.dragging = true;
                // A drag ends any multi-click sequence; where it began is
                // still the first press of a gesture ([`Self::stray`]).
                if let Some(last) = &mut self.last {
                    last.count = 0;
                }
                Some(Action::Drag { from, to: at })
            }
            MouseEventKind::Up(MouseButton::Left) => {
                let from = self.pressed.take()?;
                let was_dragging = std::mem::take(&mut self.dragging);
                if let Some(tap) = from.target.as_ref().and_then(HitTarget::tap) {
                    if !was_dragging {
                        return Some(tap);
                    }
                }
                // Release inside the target the press began on fires it,
                // even after wandering off and back.
                if let Some(target) = &from.target {
                    if at.target.as_ref() == Some(target) {
                        if let Some(a) = target.release_action() {
                            return Some(a);
                        }
                    }
                }
                // UX-03-05 #1 (F-MB3-07): a menu refresh that moved the rows
                // between press and release (pivots landing) left the click
                // only highlighting. A release on the very cell of the press
                // runs the row there; the menu's own unseen-row guard
                // (QA-2262) still stops a row the user never saw.
                if let (
                    Some(HitTarget::MenuRow { level: a, .. }),
                    Some(t @ HitTarget::MenuRow { level: b, .. }),
                ) = (&from.target, &at.target)
                {
                    if a == b && from.column == at.column && from.row == at.row {
                        return t.release_action();
                    }
                }
                // A button for a set that grew under the pointer (`Forward
                // these 44`, one more came): the press meant the set it was
                // drawn for, and that is what the release sends.
                if let (Some(HitTarget::ReleaseButton(a)), Some(HitTarget::ReleaseButton(b))) =
                    (&from.target, &at.target)
                {
                    if a.same_button(b) {
                        return Some((**a).clone());
                    }
                }
                was_dragging.then_some(Action::DragEnd { from, to: at })
            }
            MouseEventKind::Down(MouseButton::Right) => {
                // Another button breaks a left multi-click sequence.
                self.last = None;
                // Outside an open overlay the press is about what lies
                // beneath it: an open menu reopens there, on that pane
                // (QA-33). Palettes and dialogs ignore right presses.
                let mut at = at;
                if at.target == Some(HitTarget::Backdrop) {
                    at.target = hits.hit_beneath_backdrop(at.column, at.row).cloned();
                }
                Some(Action::ContextMenuAt(at))
            }
            MouseEventKind::Down(MouseButton::Middle) => {
                self.last = None;
                at.target.as_ref().and_then(HitTarget::middle_action)
            }
            MouseEventKind::ScrollUp => Some(Action::Scroll {
                at,
                dir: ScrollDir::Up,
            }),
            MouseEventKind::ScrollDown => Some(Action::Scroll {
                at,
                dir: ScrollDir::Down,
            }),
            MouseEventKind::ScrollLeft => Some(Action::Scroll {
                at,
                dir: ScrollDir::Left,
            }),
            MouseEventKind::ScrollRight => Some(Action::Scroll {
                at,
                dir: ScrollDir::Right,
            }),
            MouseEventKind::Moved | MouseEventKind::Up(_) | MouseEventKind::Drag(_) => None,
        }
    }

    /// True for the second press of a double click that lost what it was
    /// aimed at (interaction.md §6.1, QA-MENU-3): the first one opened a
    /// window over the pointer or beside it, or closed the one it was on. It
    /// would run a row nobody saw, press what the window uncovered, or close
    /// it again. After a press outside a window the next one is another aim.
    /// A hand slips by a cell between the two, but a press on the next row of
    /// an open list is meant. The presses that follow count from this one: a
    /// burst of clicks is one gesture.
    fn stray(&mut self, at: &MouseAt, windows: usize) -> bool {
        let now = self.clock.now();
        let interval = self.config.interval;
        let Some(last) = &mut self.last else {
            return false;
        };
        let row = |t: &Option<HitTarget>| t.as_ref().is_some_and(HitTarget::is_list_row);
        let outside = |t: &Option<HitTarget>| matches!(t, None | Some(HitTarget::Backdrop));
        let (was, is) = (row(&last.target), row(&at.target));
        let turned = windows != last.windows || outside(&at.target);
        let lost = was || is || (turned && !outside(&last.target));
        let slip = u16::from(!(was && is));
        let stray = lost
            && last.column.abs_diff(at.column) <= 1
            && last.row.abs_diff(at.row) <= slip
            && now.saturating_duration_since(last.at) <= interval;
        if stray {
            last.at = now;
        }
        stray
    }

    /// Registers a left press and returns its click count (1..=3, cycling).
    fn press(&mut self, at: &MouseAt, windows: usize) -> u8 {
        let now = self.clock.now();
        let d = self.config.max_distance;
        let count = match &self.last {
            Some(l)
                if now.saturating_duration_since(l.at) <= self.config.interval
                    && l.column.abs_diff(at.column) <= d
                    && l.row.abs_diff(at.row) <= d
                    && same_spot(l.target.as_ref(), at.target.as_ref()) =>
            {
                l.count % 3 + 1
            }
            _ => 1,
        };
        self.last = Some(LastPress {
            at: now,
            column: at.column,
            row: at.row,
            target: at.target.clone(),
            windows,
            count,
        });
        count
    }
}

/// True when two presses land on the same control: the same target, or a
/// [`HitTarget::Label`] that kept its double and middle actions while its
/// press changed — a toggle that flipped under the pointer on the first
/// press (Recast's `[ Cast ]` → `[ Cancel ]`, QA-1843), so the second press
/// of a double click counts as one and fires the label's `double`.
fn same_spot(a: Option<&HitTarget>, b: Option<&HitTarget>) -> bool {
    match (a, b) {
        (
            Some(HitTarget::Label {
                double: d1,
                middle: m1,
                ..
            }),
            Some(HitTarget::Label {
                double: d2,
                middle: m2,
                ..
            }),
        ) => d1 == d2 && m1 == m2,
        (a, b) => a == b,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;
    use std::cell::Cell;
    use std::rc::Rc;

    /// A manually advanced clock shared between test and tracker.
    #[derive(Debug, Clone)]
    pub(crate) struct FakeClock(Rc<Cell<Instant>>);

    impl FakeClock {
        pub(crate) fn new() -> Self {
            Self(Rc::new(Cell::new(Instant::now())))
        }
        pub(crate) fn advance(&self, ms: u64) {
            self.0.set(self.0.get() + Duration::from_millis(ms));
        }
    }

    impl Clock for FakeClock {
        fn now(&self) -> Instant {
            self.0.get()
        }
    }

    fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn left(column: u16, row: u16) -> MouseEvent {
        mouse(MouseEventKind::Down(MouseButton::Left), column, row)
    }

    fn kind_of(a: Option<Action>) -> &'static str {
        match a {
            Some(Action::Click(_)) => "click",
            Some(Action::DoubleClick(_)) => "double",
            Some(Action::TripleClick(_)) => "triple",
            Some(Action::Drag { .. }) => "drag",
            Some(Action::DragEnd { .. }) => "drag_end",
            Some(_) => "other",
            None => "none",
        }
    }

    fn tracker() -> (FakeClock, ClickTracker<FakeClock>) {
        let clock = FakeClock::new();
        (
            clock.clone(),
            ClickTracker::new(clock, ClickConfig::default()),
        )
    }

    #[test]
    fn single_double_triple_then_cycle() {
        let (clock, mut t) = tracker();
        let hits = HitMap::new();
        let mut seq = Vec::new();
        for _ in 0..4 {
            seq.push(kind_of(t.translate(&left(5, 5), &hits)));
            t.translate(&mouse(MouseEventKind::Up(MouseButton::Left), 5, 5), &hits);
            clock.advance(100);
        }
        assert_eq!(seq, ["click", "double", "triple", "click"]);
    }

    #[test]
    fn slow_or_moved_presses_restart_the_count() {
        let (clock, mut t) = tracker();
        let hits = HitMap::new();
        assert_eq!(kind_of(t.translate(&left(1, 1), &hits)), "click");
        clock.advance(401);
        assert_eq!(kind_of(t.translate(&left(1, 1), &hits)), "click");
        clock.advance(400);
        assert_eq!(kind_of(t.translate(&left(1, 1), &hits)), "double");
        clock.advance(10);
        assert_eq!(kind_of(t.translate(&left(2, 1), &hits)), "click");
    }

    #[test]
    fn distance_threshold_is_configurable() {
        let clock = FakeClock::new();
        let mut t = ClickTracker::new(
            clock.clone(),
            ClickConfig {
                interval: Duration::from_millis(200),
                max_distance: 1,
            },
        );
        let hits = HitMap::new();
        assert_eq!(kind_of(t.translate(&left(4, 4), &hits)), "click");
        clock.advance(50);
        assert_eq!(kind_of(t.translate(&left(5, 3), &hits)), "double");
        clock.advance(50);
        assert_eq!(kind_of(t.translate(&left(7, 3), &hits)), "click");
    }

    #[test]
    fn drag_and_drag_end_carry_origin() {
        let (_clock, mut t) = tracker();
        let hits = HitMap::new();
        t.translate(&left(2, 3), &hits);
        let drag = t.translate(&mouse(MouseEventKind::Drag(MouseButton::Left), 6, 3), &hits);
        match drag {
            Some(Action::Drag { from, to }) => {
                assert_eq!((from.column, from.row, to.column, to.row), (2, 3, 6, 3));
            }
            other => panic!("expected drag, got {other:?}"),
        }
        let end = t.translate(&mouse(MouseEventKind::Up(MouseButton::Left), 7, 4), &hits);
        assert_eq!(kind_of(end), "drag_end");
        // The drag reset multi-click: the next press is a fresh click.
        assert_eq!(kind_of(t.translate(&left(7, 4), &hits)), "click");
        // Up without a drag yields nothing; drag without press too.
        assert!(t
            .translate(&mouse(MouseEventKind::Up(MouseButton::Left), 7, 4), &hits)
            .is_none());
        assert!(t
            .translate(&mouse(MouseEventKind::Drag(MouseButton::Left), 8, 4), &hits)
            .is_none());
    }

    #[test]
    fn mouse_keeps_modifiers_when_hyper_or_meta_held() {
        let (_clock, mut t) = tracker();
        let hits = HitMap::new();
        let ev = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 1,
            row: 1,
            modifiers: KeyModifiers::SHIFT | KeyModifiers::META | KeyModifiers::HYPER,
        };
        match t.translate(&ev, &hits) {
            Some(Action::Click(at)) => assert_eq!(
                at.mods,
                Mods {
                    shift: true,
                    ..Mods::NONE
                }
            ),
            other => panic!("expected click, got {other:?}"),
        }
    }

    /// QA-33: a right press outside an open overlay names what lies
    /// beneath the backdrop; a left press still hits the backdrop.
    #[test]
    fn right_press_on_a_backdrop_targets_what_is_beneath() {
        let (_clock, mut t) = tracker();
        let mut hits = HitMap::new();
        let pane = HitTarget::Pane {
            tool: TabId(1),
            pane: 2,
        };
        hits.push(Rect::new(0, 0, 20, 10), pane.clone());
        hits.push(Rect::new(0, 0, 40, 20), HitTarget::Backdrop);
        hits.push(Rect::new(5, 5, 4, 2), HitTarget::Overlay);
        assert_eq!(hits.hit_beneath_backdrop(3, 3), Some(&pane));
        assert_eq!(hits.hit_beneath_backdrop(30, 3), None, "nothing beneath");
        assert_eq!(
            HitMap::new().hit_beneath_backdrop(3, 3),
            None,
            "no backdrop"
        );
        let right = |t: &mut ClickTracker<FakeClock>, x, y| match t.translate(
            &mouse(MouseEventKind::Down(MouseButton::Right), x, y),
            &hits,
        ) {
            Some(Action::ContextMenuAt(at)) => at.target,
            other => panic!("{other:?}"),
        };
        assert_eq!(right(&mut t, 3, 3), Some(pane.clone()));
        assert_eq!(right(&mut t, 30, 3), None);
        // The overlay's own body is not looked through.
        assert_eq!(right(&mut t, 6, 6), Some(HitTarget::Overlay));
        match t.translate(&mouse(MouseEventKind::Down(MouseButton::Left), 3, 3), &hits) {
            Some(Action::Click(at)) => assert_eq!(at.target, Some(HitTarget::Backdrop)),
            other => panic!("{other:?}"),
        }
    }

    /// QoL: a backdrop on top takes the wheel; an overlay over it keeps it.
    #[test]
    fn the_wheel_under_a_backdrop_or_an_overlay_targets_it() {
        let mut hits = HitMap::new();
        hits.push(
            Rect::new(0, 1, 40, 10),
            HitTarget::Pane {
                tool: TabId(0),
                pane: 0,
            },
        );
        hits.push(Rect::new(0, 0, 40, 11), HitTarget::Backdrop);
        assert_eq!(hits.wheel_target(2, 0), Some(&HitTarget::Backdrop));
        hits.push(Rect::new(10, 0, 5, 1), HitTarget::Overlay);
        assert_eq!(hits.wheel_target(12, 0), Some(&HitTarget::Overlay));
    }

    /// QA-1685: a button drawn straight onto a pane row (the minimap cell)
    /// keeps the click, but the wheel scrolls the pane; a button on an
    /// overlay body keeps the wheel (nothing beneath it scrolls).
    #[test]
    fn the_wheel_over_a_button_on_a_pane_scrolls_the_pane() {
        let mut hits = HitMap::new();
        let row = HitTarget::Row {
            tool: TabId(1),
            pane: 0,
            row: 4,
        };
        hits.push(Rect::new(0, 5, 20, 1), row.clone());
        let button = HitTarget::Button(Box::new(Action::Cancel));
        hits.push(Rect::new(19, 5, 1, 1), button.clone());
        assert_eq!(hits.hit(19, 5), Some(&button));
        assert_eq!(hits.wheel_target(19, 5), Some(&row));
        hits.push(Rect::new(30, 0, 10, 10), HitTarget::Overlay);
        hits.push(Rect::new(31, 2, 4, 1), button.clone());
        assert_eq!(hits.wheel_target(32, 2), Some(&button));
    }

    #[test]
    fn right_click_scroll_and_moves() {
        let (_clock, mut t) = tracker();
        let mut hits = HitMap::new();
        hits.push(
            Rect::new(0, 0, 10, 1),
            HitTarget::Button(Box::new(Action::SelectTab(TabId(0)))),
        );
        assert!(matches!(
            t.translate(
                &mouse(MouseEventKind::Down(MouseButton::Right), 3, 0),
                &hits
            ),
            Some(Action::ContextMenuAt(MouseAt {
                target: Some(HitTarget::Button(_)),
                ..
            }))
        ));
        assert!(matches!(
            t.translate(&mouse(MouseEventKind::ScrollDown, 3, 9), &hits),
            Some(Action::Scroll {
                dir: ScrollDir::Down,
                at: MouseAt { target: None, .. }
            })
        ));
        // Motion over nothing is a pointer move with no region.
        assert_eq!(
            t.translate(&mouse(MouseEventKind::Moved, 3, 9), &hits),
            Some(Action::PointerMoved(PointerAt {
                column: 3,
                row: 9,
                region: None
            }))
        );
        assert!(t
            .translate(
                &mouse(MouseEventKind::Down(MouseButton::Middle), 3, 9),
                &hits
            )
            .is_none());
    }

    /// A sub-tab label selects on press, fires its own action on the second
    /// press of a double click (Recast: rename) and on a middle press
    /// (Recast: close); a third press selects again.
    #[test]
    fn labels_have_double_and_middle_actions() {
        let (clock, mut t) = tracker();
        let mut hits = HitMap::new();
        hits.push(
            Rect::new(0, 0, 10, 1),
            HitTarget::Label {
                press: Box::new(Action::RecastSelectTab(1)),
                double: Box::new(Action::RecastRenameTab),
                middle: Box::new(Action::RecastCloseTabAt(1)),
            },
        );
        let press = |t: &mut ClickTracker<FakeClock>| t.translate(&left(3, 0), &hits);
        assert_eq!(press(&mut t), Some(Action::RecastSelectTab(1)));
        clock.advance(50);
        assert_eq!(press(&mut t), Some(Action::RecastRenameTab));
        clock.advance(50);
        assert_eq!(press(&mut t), Some(Action::RecastSelectTab(1)));
        clock.advance(1000);
        assert_eq!(press(&mut t), Some(Action::RecastSelectTab(1)));
        assert_eq!(
            t.translate(
                &mouse(MouseEventKind::Down(MouseButton::Middle), 3, 0),
                &hits
            ),
            Some(Action::RecastCloseTabAt(1))
        );
        // A middle press breaks the multi-click: the next press selects.
        clock.advance(50);
        assert_eq!(press(&mut t), Some(Action::RecastSelectTab(1)));
        // Releases and middle presses elsewhere do nothing.
        assert_eq!(
            t.translate(&mouse(MouseEventKind::Up(MouseButton::Left), 3, 0), &hits),
            None
        );
        assert_eq!(
            t.translate(
                &mouse(MouseEventKind::Down(MouseButton::Middle), 30, 0),
                &hits
            ),
            None
        );
    }

    #[test]
    fn other_buttons_break_a_multi_click() {
        let (clock, mut t) = tracker();
        let hits = HitMap::new();
        for other in [MouseButton::Right, MouseButton::Middle] {
            assert_eq!(kind_of(t.translate(&left(3, 3), &hits)), "click");
            clock.advance(50);
            t.translate(&mouse(MouseEventKind::Down(other), 3, 3), &hits);
            clock.advance(50);
            assert_eq!(
                kind_of(t.translate(&left(3, 3), &hits)),
                "click",
                "{other:?}"
            );
            clock.advance(1000);
        }
    }

    #[test]
    fn backwards_clock_and_extreme_coordinates_do_not_panic() {
        // `Instant` is monotonic, but a fake/adjusted clock going backwards
        // saturates to zero elapsed rather than panicking.
        let clock = FakeClock::new();
        clock.advance(1000);
        let mut t = ClickTracker::new(clock.clone(), ClickConfig::default());
        let hits = HitMap::new();
        assert_eq!(
            kind_of(t.translate(&left(u16::MAX, u16::MAX), &hits)),
            "click"
        );
        clock.0.set(clock.0.get() - Duration::from_millis(900));
        assert_eq!(
            kind_of(t.translate(&left(u16::MAX, u16::MAX), &hits)),
            "double"
        );
        assert_eq!(kind_of(t.translate(&left(0, 0), &hits)), "click");
    }

    #[test]
    fn topmost_region_wins() {
        let mut hits = HitMap::new();
        hits.push(
            Rect::new(0, 0, 20, 10),
            HitTarget::Button(Box::new(Action::SelectTab(TabId(0)))),
        );
        hits.push(
            Rect::new(5, 5, 4, 2),
            HitTarget::Button(Box::new(Action::Quit)),
        );
        hits.push(
            Rect::new(3, 3, 0, 5),
            HitTarget::Button(Box::new(Action::SelectTab(TabId(9)))),
        ); // empty: ignored
        assert_eq!(hits.len(), 2);
        assert_eq!(
            hits.hit(6, 6),
            Some(&HitTarget::Button(Box::new(Action::Quit)))
        );
        assert_eq!(
            hits.hit(4, 6),
            Some(&HitTarget::Button(Box::new(Action::SelectTab(TabId(0)))))
        );
        assert_eq!(
            hits.hit(3, 3),
            Some(&HitTarget::Button(Box::new(Action::SelectTab(TabId(0)))))
        );
        assert_eq!(hits.hit(20, 0), None);
        assert_eq!(hits.hit(u16::MAX, u16::MAX), None);
    }

    #[test]
    fn release_buttons_fire_on_release_inside_only() {
        let (clock, mut t) = tracker();
        let mut hits = HitMap::new();
        let drop = HitTarget::ReleaseButton(Box::new(Action::Drop));
        hits.push(Rect::new(0, 0, 6, 1), drop.clone());
        hits.push(
            Rect::new(0, 2, 6, 1),
            HitTarget::Button(Box::new(Action::SelectTab(TabId(0)))),
        );
        let up = |c, r| mouse(MouseEventKind::Up(MouseButton::Left), c, r);
        let drag = |c, r| mouse(MouseEventKind::Drag(MouseButton::Left), c, r);

        // Press is only a click (so the owner can arm/focus), release fires.
        match t.translate(&left(1, 0), &hits) {
            Some(Action::Click(at)) => assert_eq!(at.target, Some(drop.clone())),
            other => panic!("expected click, got {other:?}"),
        }
        assert_eq!(t.translate(&up(5, 0), &hits), Some(Action::Drop));
        clock.advance(1000);

        // Drag off and release elsewhere: no fire, just a drag end.
        t.translate(&left(1, 0), &hits);
        t.translate(&drag(1, 1), &hits);
        assert_eq!(kind_of(t.translate(&up(1, 1), &hits)), "drag_end");
        clock.advance(1000);

        // Drag off and back in: fires.
        t.translate(&left(1, 0), &hits);
        t.translate(&drag(1, 4), &hits);
        t.translate(&drag(2, 0), &hits);
        assert_eq!(t.translate(&up(2, 0), &hits), Some(Action::Drop));
        clock.advance(1000);

        // Press elsewhere, release on the button: no fire.
        assert_eq!(
            t.translate(&left(1, 2), &hits),
            Some(Action::SelectTab(TabId(0)))
        );
        assert_eq!(t.translate(&up(1, 0), &hits), None);
        // Release with no press: nothing.
        assert_eq!(t.translate(&up(1, 0), &hits), None);
    }

    #[test]
    fn palette_rows_select_on_press_and_run_the_pressed_row_on_release() {
        let (_clock, mut t) = tracker();
        let mut hits = HitMap::new();
        hits.push(Rect::new(0, 0, 10, 1), HitTarget::PaletteRow(0));
        hits.push(Rect::new(0, 1, 10, 1), HitTarget::PaletteRow(1));
        assert!(matches!(
            t.translate(&left(2, 1), &hits),
            Some(Action::Click(MouseAt {
                target: Some(HitTarget::PaletteRow(1)),
                ..
            }))
        ));
        assert_eq!(
            t.translate(&mouse(MouseEventKind::Up(MouseButton::Left), 3, 1), &hits),
            Some(Action::ActivateRow(1))
        );
        // Pointer motion only reports the row under it (E5); it never
        // activates or selects anything here.
        assert_eq!(
            t.translate(&mouse(MouseEventKind::Moved, 2, 0), &hits),
            Some(Action::PointerMoved(PointerAt {
                column: 2,
                row: 0,
                region: Some(HoverRegion {
                    rect: Rect::new(0, 0, 10, 1),
                    target: HitTarget::PaletteRow(0)
                })
            }))
        );
        assert!(matches!(
            t.translate(&mouse(MouseEventKind::Moved, 2, 5), &hits),
            Some(Action::PointerMoved(PointerAt { region: None, .. }))
        ));
        // Press on row 0, release on row 1: nothing runs.
        t.translate(&left(2, 0), &hits);
        assert_eq!(
            t.translate(&mouse(MouseEventKind::Up(MouseButton::Left), 3, 1), &hits),
            None
        );
    }

    /// UX-03-05 #1 (F-MB3-07): rows that moved under the pointer between
    /// press and release (a refresh) run the row released on when the cell
    /// is the press's own; a release elsewhere still runs nothing.
    #[test]
    fn a_menu_row_moved_under_a_still_pointer_runs_on_release() {
        let (clock, mut t) = tracker();
        let mut before = HitMap::new();
        before.push(
            Rect::new(0, 1, 10, 1),
            HitTarget::MenuRow { level: 0, row: 5 },
        );
        let mut after = HitMap::new();
        after.push(
            Rect::new(0, 1, 10, 1),
            HitTarget::MenuRow { level: 0, row: 3 },
        );
        after.push(
            Rect::new(0, 2, 10, 1),
            HitTarget::MenuRow { level: 0, row: 4 },
        );
        t.translate(&left(3, 1), &before);
        assert_eq!(
            t.translate(&mouse(MouseEventKind::Up(MouseButton::Left), 3, 1), &after),
            Some(Action::ActivateMenuRow { level: 0, row: 3 })
        );
        clock.advance(1000);
        t.translate(&left(3, 1), &before);
        assert_eq!(
            t.translate(&mouse(MouseEventKind::Up(MouseButton::Left), 3, 2), &after),
            None
        );
    }

    /// QA-MENU-3: a menu, a palette or a picker that the first press of a
    /// double click opened gets nothing from the second one, nor from the
    /// rest of a burst. A press after a pause runs the row, and so does a
    /// left press right after the right press that opened the menu.
    #[test]
    fn the_second_press_of_a_double_click_starts_on_no_list_row() {
        let up = mouse(MouseEventKind::Up(MouseButton::Left), 3, 1);
        let map = |target: HitTarget| {
            let mut hits = HitMap::new();
            hits.push(Rect::new(0, 1, 10, 1), target);
            hits
        };
        let point = map(HitTarget::Point {
            tool: TabId(1),
            pane: 0,
            index: 0,
        });
        let row = HitTarget::MenuRow { level: 0, row: 5 };
        for (row, runs) in [
            (row, Action::ActivateMenuRow { level: 0, row: 5 }),
            (HitTarget::PaletteRow(2), Action::ActivateRow(2)),
        ] {
            // The first press lands on something else, or on such a row.
            for first in [&point, &map(row.clone())] {
                let (clock, mut t) = tracker();
                let list = map(row.clone());
                t.translate(&left(3, 1), first);
                t.translate(&up, first);
                for _ in 0..4 {
                    clock.advance(200);
                    assert_eq!(t.translate(&left(3, 1), &list), None, "{row}");
                    assert!(!t.button_held());
                    assert_eq!(t.translate(&up, &list), None, "{row}");
                }
                clock.advance(401);
                assert_eq!(kind_of(t.translate(&left(3, 1), &list)), "click");
                assert_eq!(t.translate(&up, &list), Some(runs.clone()));
            }
            let (clock, mut t) = tracker();
            let list = map(row.clone());
            let right = mouse(MouseEventKind::Down(MouseButton::Right), 3, 1);
            t.translate(&left(3, 1), &point);
            t.translate(&up, &point);
            t.translate(&right, &point);
            clock.advance(100);
            assert_eq!(kind_of(t.translate(&left(3, 1), &list)), "click");
            assert_eq!(t.translate(&up, &list), Some(runs));
        }
    }

    /// QA-MENU-3: the hand slips by a cell between the two presses, or while
    /// the button is down. The second press still gets nothing from a list
    /// that opened over the pointer, nor from what a closing one uncovered,
    /// and it does not close one that opened beside the pointer, not even on
    /// the button that opened it or on an empty cell of the status line. The
    /// next row of an open list is another aim, and so is what lies under a
    /// menu that a press outside closed.
    #[test]
    fn a_double_click_that_slips_gets_nothing_from_a_list() {
        let map = |target: HitTarget| {
            let mut hits = HitMap::new();
            hits.push(Rect::new(0, 0, 20, 10), target);
            hits
        };
        let point = map(HitTarget::Point {
            tool: TabId(1),
            pane: 0,
            index: 0,
        });
        let cast = map(HitTarget::Button(Box::new(Action::CastRequest)));
        let row = map(HitTarget::MenuRow { level: 0, row: 5 });
        let beside = map(HitTarget::Backdrop);
        // A window below that leaves these cells as they were.
        let window = |mut hits: HitMap| {
            hits.push(Rect::new(0, 12, 20, 10), HitTarget::Backdrop);
            hits
        };
        let open = window(map(HitTarget::Button(Box::new(Action::CastRequest))));
        let empty = window(HitMap::new());
        for (first, second, dx, dy, lost) in [
            (&point, &row, 1, 1, true),
            (&point, &row, 2, 0, false),
            (&row, &cast, 0, 0, true),
            (&row, &cast, 1, 1, true),
            (&row, &row, 1, 0, true),
            (&row, &row, 0, 1, false),
            (&point, &beside, 0, 0, true),
            (&beside, &cast, 0, 0, false),
            (&cast, &cast, 0, 0, false),
            (&cast, &open, 0, 0, true),
            (&open, &cast, 0, 0, true),
            (&cast, &empty, 1, 0, true),
            (&empty, &cast, 0, 0, false),
        ] {
            for slips in [false, true] {
                let (clock, mut t) = tracker();
                t.translate(&left(5, 5), first);
                if slips {
                    let drag = mouse(MouseEventKind::Drag(MouseButton::Left), 6, 5);
                    t.translate(&drag, first);
                }
                t.translate(&mouse(MouseEventKind::Up(MouseButton::Left), 5, 5), first);
                clock.advance(150);
                let got = t.translate(&left(5 + dx, 5 + dy), second);
                let case = format!("{:?} → {:?}", first.regions(), second.regions());
                assert_eq!(got.is_none(), lost, "{case} {dx} {dy} {slips}: {got:?}");
            }
        }
    }

    /// Regression (QA A4 review #2): closing an overlay on release and
    /// pressing again at once must not double-click what is now underneath.
    #[test]
    fn a_click_sequence_never_spans_targets() {
        let (clock, mut t) = tracker();
        let up = mouse(MouseEventKind::Up(MouseButton::Left), 3, 1);
        let mut dialog = HitMap::new();
        dialog.push(
            Rect::new(0, 1, 10, 1),
            HitTarget::ReleaseButton(Box::new(Action::Cancel)),
        );
        let mut pane = HitMap::new();
        pane.push(
            Rect::new(0, 0, 10, 5),
            HitTarget::Pane {
                tool: TabId(1),
                pane: 0,
            },
        );
        assert_eq!(kind_of(t.translate(&left(3, 1), &dialog)), "click");
        assert_eq!(t.translate(&up, &dialog), Some(Action::Cancel));
        clock.advance(50);
        // The dialog closed; the same cell is now a pane.
        assert_eq!(kind_of(t.translate(&left(3, 1), &pane)), "click");
        clock.advance(50);
        assert_eq!(kind_of(t.translate(&left(3, 1), &pane)), "double");
    }

    #[test]
    fn click_interval_follows_mouse_config() {
        let m = MouseConfig::default();
        assert_eq!(click_config(&m), ClickConfig::default());
        let slow = MouseConfig {
            double_click_ms: 900,
            ..m
        };
        assert_eq!(click_config(&slow).interval, Duration::from_millis(900));
    }

    /// E5: controls are highlightable, surfaces are not, and whatever is
    /// drawn on top decides.
    #[test]
    fn hover_regions_are_the_topmost_control() {
        let mut hits = HitMap::new();
        let pane = HitTarget::Pane {
            tool: TabId(1),
            pane: 0,
        };
        hits.push(Rect::new(0, 0, 40, 20), pane.clone());
        let row = HitTarget::Row {
            tool: TabId(1),
            pane: 0,
            row: 7,
        };
        hits.push(Rect::new(1, 3, 38, 1), row.clone());
        let quit = HitTarget::Button(Box::new(Action::Quit));
        hits.push(Rect::new(30, 0, 4, 1), quit.clone());
        hits.push(Rect::new(34, 0, 4, 1), quit.clone());
        assert_eq!(hits.hover_at(5, 10), None, "a pane is not a control");
        assert_eq!(
            hits.region_at(5, 10),
            Some((Rect::new(0, 0, 40, 20), &pane))
        );
        assert_eq!(
            hits.hover_at(5, 3),
            Some(HoverRegion {
                rect: Rect::new(1, 3, 38, 1),
                target: row.clone()
            })
        );
        // Twin buttons are different regions.
        assert_ne!(hits.hover_at(31, 0), hits.hover_at(35, 0));
        assert_eq!(hits.hover_at(99, 99), None);
        // A backdrop on top hides every control beneath it.
        hits.push(Rect::new(0, 0, 40, 20), HitTarget::Backdrop);
        assert_eq!(hits.hover_at(5, 3), None);
        hits.push(
            Rect::new(10, 3, 5, 1),
            HitTarget::MenuRow { level: 0, row: 2 },
        );
        assert!(hits.hover_at(11, 3).is_some());
        for t in [
            HitTarget::Button(Box::new(Action::SelectTab(TabId(0)))),
            HitTarget::ReleaseButton(Box::new(Action::Quit)),
            HitTarget::PaletteRow(0),
            HitTarget::Label {
                press: Box::new(Action::Quit),
                double: Box::new(Action::Quit),
                middle: Box::new(Action::Quit),
            },
        ] {
            assert!(t.hoverable(), "{t}");
        }
        assert!(!HitTarget::Overlay.hoverable());
    }

    /// M6: a click on an insertion point maps to the point under the cell and
    /// opens that point's dropdown; pointer motion reports it as a hoverable
    /// region so the app can mark it hot; stacked points pick the topmost.
    #[test]
    fn a_click_maps_to_the_point_under_the_cursor() {
        let (_clock, mut t) = tracker();
        let mut hits = HitMap::new();
        // Two points on one request pane; point 1 drawn after point 0.
        hits.push(
            Rect::new(0, 0, 40, 10),
            HitTarget::Pane {
                tool: TabId(5),
                pane: 0,
            },
        );
        hits.push(
            Rect::new(10, 2, 4, 1),
            HitTarget::Point {
                tool: TabId(5),
                pane: 0,
                index: 0,
            },
        );
        hits.push(
            Rect::new(20, 2, 3, 1),
            HitTarget::Point {
                tool: TabId(5),
                pane: 0,
                index: 1,
            },
        );
        // Clicking inside point 1's rect opens point 1, not point 0.
        assert_eq!(
            t.translate(&left(21, 2), &hits),
            Some(Action::InsertionOpenAt(1))
        );
        // Clicking inside point 0's rect opens point 0.
        assert_eq!(
            t.translate(&left(11, 2), &hits),
            Some(Action::InsertionOpenAt(0))
        );
        // The pointer highlights a point (it is a control), carrying its index.
        match t.translate(&mouse(MouseEventKind::Moved, 11, 2), &hits) {
            Some(Action::PointerMoved(PointerAt {
                region: Some(HoverRegion { target, .. }),
                ..
            })) => assert_eq!(target.point_index(), Some(0)),
            other => panic!("{other:?}"),
        }
        // Off the points, the pane itself is not hoverable.
        assert_eq!(hits.hover_at(2, 5), None);
    }

    #[test]
    fn press_on_targets_fires_their_action() {
        let (_clock, mut t) = tracker();
        let mut hits = HitMap::new();
        hits.push(
            Rect::new(0, 0, 10, 1),
            HitTarget::Button(Box::new(Action::SelectTab(TabId(2)))),
        );
        hits.push(
            Rect::new(0, 1, 10, 1),
            HitTarget::Button(Box::new(Action::Quit)),
        );
        assert_eq!(
            t.translate(&left(1, 0), &hits),
            Some(Action::SelectTab(TabId(2)))
        );
        assert_eq!(t.translate(&left(1, 1), &hits), Some(Action::Quit));
    }
}
