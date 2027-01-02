//! The `Table` role (§10, ST5): a header row of `ColumnHeader`s over a
//! virtualised window of `Row`s, each a `Cell` per column, drawn from the
//! table node's children.
//!
//! ```text
//!     # Method Path                                  Status  Size      Type  Time
//!     1 GET    /                                        200   481 ▌    html  2 ms
//! ▸  11 POST   /api/v1/cart                             201   193 ▎    json  0 ms
//! ```
//!
//! **Tree.** The table's first child is a `Row` keyed `header` holding one
//! `ColumnHeader` per column, in display order; a column the layout sheds
//! is `HIDDEN` (still in the tree: layout never removes meaning, §18). The
//! sorted column's value is `ascending` or `descending` ([`SORT_ASC`],
//! [`SORT_DESC`]); its `Primary` action sorts by it. Then one `Row` per
//! row of the window (keyed by its domain id; a row not loaded yet by
//! `Ordinal(index)`), `SELECTED` for the selection, `FOCUSED` while the
//! table has the keys; each row holds one `Cell` per column, in the same
//! order as the headers, its text the cell's value. The table's
//! [`Count`](hexe_core::tree::Count) is `{ total, first_shown }`: the
//! window's first row is row `first_shown` of `total`.
//!
//! **Look.** How a column is drawn is a layout hint ([`Look`], never in the
//! tree): its width and alignment, a heading drawn instead of the label
//! (the size bar has none), a [`Tone`] per column or per cell, a fitted
//! text per cell (a host shortened to its column), the row's mark (the
//! second lead cell: a highlight `●`, a comment `*`), the scroll bar or
//! minimap and the empty state. The look of a row is defined here once:
//! the lead cue (`▸` on the selection, accent while the table has focus),
//! the selection bar (reversed in 16 colours and `none`, only while
//! focused), the tones tinted over it.
//!
//! **Hits.** A sortable heading is placed as its node ([`HitTarget::Node`],
//! its gesture the sort) over the drawn label plus one cell each side,
//! never the column's free cells (UX-03-04). A row keeps the lens's own
//! [`HitTarget::Row`] (its press selects, a double press opens, a drag
//! marks: the list's own gestures, as the message views keep theirs) and
//! is recorded in the layout map as its node.

use std::collections::HashMap;

use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, NodeAction, NodeId, NodeKey, NodeSpec, NodeState, Role,
    SortDir, TreeText,
};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::{Actions, Part};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget};
use crate::shell::glyphs;
use crate::theme::Theme;
use crate::tools::proxy::columns::{cells, clean, fit, pad};
use crate::tools::tab::TabId;
use crate::tree::{Node, Tree};

/// A sorted `ColumnHeader`'s value: ascending.
pub const SORT_ASC: &str = "ascending";
/// A sorted `ColumnHeader`'s value: descending.
pub const SORT_DESC: &str = "descending";

/// The key of the header row.
pub fn header_key() -> NodeKey {
    NodeKey::slot("header")
}

/// A table's sort: the column and the direction, with the mechanics every
/// table shares (docs/design/roles/tables.md §2.1). The column type is the
/// view's own (it maps to the store's columns); the state machine is this
/// one, so every table sorts the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortState<C> {
    /// The sorted column.
    pub column: C,
    /// The direction.
    pub dir: SortDir,
}

impl<C: Copy + PartialEq> SortState<C> {
    /// Sorts by `column` ascending, or reverses when it already is the sort
    /// column (a header click; again on the same column reverses).
    pub fn sort_by(&mut self, column: C) {
        if self.column == column {
            self.dir = self.dir.flip();
        } else {
            self.column = column;
            self.dir = SortDir::Asc;
        }
    }
}

/// One column of a sortable header row ([`sort_header`]).
pub struct HeaderColumn<'a> {
    /// The column's key among its siblings.
    pub key: NodeKey,
    /// The heading (the node's label).
    pub label: &'a str,
    /// The action a click on the heading runs (`None`: display only).
    pub action: Option<Action>,
    /// The direction when this column is the sorted one.
    pub sort: Option<SortDir>,
    /// The layout sheds this column (it stays in the tree, §18).
    pub hidden: bool,
}

/// The header row of a table: one `ColumnHeader` per column of `columns`.
/// The sorted column carries its direction as value ([`SORT_ASC`]/[`SORT_DESC`])
/// and `SELECTED`; each sortable column offers its action as `Primary`, so a
/// click runs it through the dispatcher's gesture and the role draws its
/// arrow. Every action's resolve entry is pushed to `resolve`. `header_id`
/// is the row's node id (the table node's id child of [`header_key`]).
pub fn sort_header(
    header_id: NodeId,
    columns: &[HeaderColumn<'_>],
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
    agent: AgentExposure,
) -> NodeSpec {
    let mut header = NodeSpec::new(header_key(), Role::Row, TreeText::hexe("Columns"));
    for col in columns {
        let mut h = NodeSpec::new(
            col.key.clone(),
            Role::ColumnHeader,
            TreeText::hexe(col.label),
        );
        if let Some(dir) = col.sort {
            h = h
                .value(TreeText::hexe(match dir {
                    SortDir::Asc => SORT_ASC,
                    SortDir::Desc => SORT_DESC,
                }))
                .state(NodeState::SELECTED);
        }
        if let Some(action) = &col.action {
            resolve.push((
                header_id.child(&col.key),
                ActionName::new(action.id()),
                action.clone(),
            ));
            h = h.action(
                NodeAction::new(action.id(), action.title(), ActionKind::Primary).agent(agent),
            );
        }
        if col.hidden {
            h = h.state(NodeState::HIDDEN);
        }
        header = header.child(h);
    }
    header
}

/// Where a column's text sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    /// From the column's first cell.
    #[default]
    Left,
    /// Ending on its last cell (numbers); a heading longer than the column
    /// reaches left over free cells.
    Right,
}

/// How a cell's text is drawn over its row's base style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    /// The row's text.
    #[default]
    Text,
    /// Bold.
    Strong,
    /// Muted (`selection_fg` on the selection).
    Muted,
    /// Bold in a state colour (a status code), bold text without one.
    Status(Option<Color>),
    /// A path: the query from its first `?` muted; cut with `…`.
    Path,
    /// A bar of `steps` eighths (the size bar), dim.
    Bar(u32),
    /// A state colour without bold (a severity word).
    #[allow(dead_code)] // lane B (Findings, Jobs) is the first user
    Colour(Option<Color>),
    /// A state colour, underlined (Critical).
    #[allow(dead_code)] // lane B (Findings, Jobs) is the first user
    Underlined(Option<Color>),
    /// A glyph then a word: the text up to its first space in the first
    /// colour, the rest in the second (a job's `● running`).
    #[allow(dead_code)] // lane B (Findings, Jobs) is the first user
    Glyph(Option<Color>, Option<Color>),
    /// Muted and struck through: something that is no longer there (an
    /// entry a re-list did not report).
    Gone,
    /// The text up to the first `sep` in the row's style, from `sep` on
    /// muted (a running job's ` · 38 req/s · ETA 1:51`).
    #[allow(dead_code)] // lane B (Findings, Jobs) is the first user
    MutedFrom(&'static str),
}

/// One drawn column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnLook {
    /// Cells.
    pub width: u16,
    /// Alignment of its text and heading.
    pub align: Align,
    /// The heading drawn instead of the node's label (`Some("")`: none).
    pub heading: Option<&'static str>,
    /// The tone of its cells (a cell's own in [`Look::tones`] wins).
    pub tone: Tone,
}

impl ColumnLook {
    /// A column of `width` cells aligned `align`, its heading the node's
    /// label, its cells in the plain tone (a header a view lays out itself,
    /// [`draw_header`]).
    pub fn new(width: u16, align: Align) -> Self {
        Self {
            width,
            align,
            heading: None,
            tone: Tone::default(),
        }
    }
}

/// Where a header row's headings sit ([`draw_header`]): `lead` cells,
/// then one [`ColumnLook`] per visible `ColumnHeader`, `gap` cells apart.
#[derive(Debug, Clone, Copy)]
pub struct HeaderLayout<'a> {
    /// Cells before the first heading.
    pub lead: u16,
    /// Cells between two columns.
    pub gap: u16,
    /// The drawn columns, one per visible `ColumnHeader`, in order.
    pub columns: &'a [ColumnLook],
}

/// What draws in the table's last column besides the rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Scroll {
    /// Nothing.
    #[default]
    None,
    /// The plain scroll bar (shown only when the rows are clipped).
    Bar,
    /// The minimap: `(fg, bg)` per row of the body, the upper and lower
    /// half-cell slice; it is the scroll bar too.
    Minimap(Vec<(Color, Color)>),
    /// The plain scroll bar in the table's first column.
    #[allow(dead_code)] // lane B (Findings, Jobs) is the first user
    BarLeft,
}

/// A table's layout hints.
#[derive(Debug, Clone, Default)]
pub struct Look {
    /// Cells before the first column (the cue and the mark).
    pub lead: u16,
    /// The drawn columns, one per visible `ColumnHeader`, in order.
    pub columns: Vec<ColumnLook>,
    /// Columns whose width the user sets: `(index in columns, boundary)`.
    /// The right edge of each is drawn in the header and drags like a
    /// split ([`HitTarget::PaneGutter`] of [`Look::owner`]).
    pub edges: Vec<(usize, usize)>,
    /// A cell's own tone, by cell node.
    pub tones: HashMap<NodeId, Tone>,
    /// A cell's text fitted by the layout, by cell node (else its value).
    pub texts: HashMap<NodeId, String>,
    /// The tags at a path cell's right end, by cell node: in the cells the
    /// path leaves free or its query gives up, never in place of the path
    /// (TAGS).
    pub tails: HashMap<NodeId, Vec<String>>,
    /// A row's mark in its second lead cell, by row node.
    pub marks: HashMap<NodeId, (&'static str, Color)>,
    /// The pane a row's press reaches (`HitTarget::Row`), and the scroll
    /// bar's owner.
    pub owner: Option<(TabId, usize)>,
    /// The scroll bar or minimap.
    pub scroll: Scroll,
    /// Lines drawn in the body instead of rows (loading, nothing matching);
    /// the first bold, the rest muted, centred.
    pub empty: Option<Vec<String>>,
    /// Name the tutorial's anchors (`region:list`, `row:<id>`,
    /// `row:selected`, `tour.md` Q6).
    pub anchors: bool,
}

/// The header row of `table`, if it has one.
pub fn header<'t>(tree: &'t Tree, table: &Node) -> Option<&'t Node> {
    tree.children(table)
        .iter()
        .find(|n| n.role == Role::Row && n.key == header_key())
}

/// The table's rows (the header row left out), in order.
pub fn rows<'t>(tree: &'t Tree, table: &Node) -> impl Iterator<Item = &'t Node> {
    let header = header_key();
    tree.children(table)
        .iter()
        .filter(move |n| n.role == Role::Row && n.key != header)
}

/// True while `table` or one of its rows has the keys.
pub fn focused(tree: &Tree, table: &Node) -> bool {
    table.state.contains(NodeState::FOCUSED)
        || rows(tree, table).any(|r| r.state.contains(NodeState::FOCUSED))
}

/// Draws `table` in `rect` (header, then rows or the empty lines, then the
/// scroll bar or minimap), records it, and returns the body (the rows'
/// area); `None` when `rect` is too small to draw a table.
#[allow(clippy::too_many_arguments)] // one draw call per table, all inputs
pub fn draw(
    tree: &Tree,
    table: &Node,
    look: &Look,
    actions: &Actions<'_>,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Option<Rect> {
    if rect.height < 2 || rect.width < 10 {
        return None;
    }
    let header_rect = Rect { height: 1, ..rect };
    let body = Rect {
        y: rect.y + 1,
        height: rect.height - 1,
        ..rect
    };
    hits.place(rect, table.id, Part::Body);
    let shown: Vec<usize> = header(tree, table)
        .map(|h| {
            tree.children(h)
                .iter()
                .enumerate()
                .filter(|(_, c)| !c.state.contains(NodeState::HIDDEN))
                .map(|(i, _)| i)
                .collect()
        })
        .unwrap_or_default();
    if let Some(h) = header(tree, table) {
        let layout = HeaderLayout {
            lead: look.lead,
            gap: 1,
            columns: &look.columns,
        };
        draw_header(tree, h, layout, actions, header_rect, frame, hits, theme);
        draw_edges(look, layout, header_rect, frame, hits, theme);
    }
    if look.anchors {
        hits.name(body, crate::tutorial::anchor::Region::List);
    }
    if let Some(lines) = &look.empty {
        empty(lines, body, frame, theme);
        return Some(body);
    }
    let focus = focused(tree, table);
    let first = table.count.map_or(0, |c| c.first_shown);
    for (k, row) in rows(tree, table).enumerate() {
        let Ok(k) = u16::try_from(k) else { break };
        if k >= body.height {
            break;
        }
        let row_rect = Rect {
            y: body.y + k,
            height: 1,
            ..body
        };
        let index = first + u64::from(k);
        if let Some((tool, pane)) = look.owner {
            hits.push(
                row_rect,
                HitTarget::Row {
                    tool,
                    pane,
                    row: index,
                },
            );
        }
        hits.place(row_rect, row.id, Part::Body);
        let selected = row.state.contains(NodeState::SELECTED);
        if look.anchors {
            if let NodeKey::History(id) = &row.key {
                if let Ok(id) = u64::try_from(id.0) {
                    hits.name(row_rect, crate::tutorial::anchor::Region::Row(id));
                }
            }
            if selected {
                hits.name(row_rect, crate::tutorial::anchor::Region::SelectedRow);
            }
        }
        let line = match row.key {
            NodeKey::Ordinal(_) => Line::styled("  …", theme.muted()),
            _ => row_line(tree, row, &shown, look, selected, focus, theme),
        };
        if let Some(at) = tags_rect(tree, row, &shown, look, row_rect) {
            hits.tags_at(at, row.id);
        }
        frame.render_widget(Paragraph::new(line), row_rect);
    }
    let total = table.count.map(|c| c.total);
    match (&look.scroll, look.owner, total) {
        (Scroll::Minimap(cells), Some(owner), Some(total)) => {
            minimap(cells, body, owner, total, first, frame, hits);
        }
        (Scroll::BarLeft, Some(owner), Some(total)) => {
            crate::ui::kit::scrollbar::pane_left(
                body,
                owner,
                total,
                first,
                frame.buffer_mut(),
                hits,
                theme,
            );
        }
        (Scroll::Bar, Some(owner), Some(total)) => {
            crate::ui::kit::scrollbar::pane(
                body,
                owner,
                total,
                first,
                frame.buffer_mut(),
                hits,
                theme,
            );
        }
        _ => {}
    }
    Some(body)
}

/// `s` split before the first `c` after its leading padding (all of `s`
/// and `""` without one).
fn split_at_char(s: &str, c: char) -> (&str, &str) {
    let lead = s.len() - s.trim_start_matches(c).len();
    let at = s[lead..].find(c).map_or(s.len(), |i| lead + i);
    s.split_at(at)
}

/// The empty state in the body: the first line bold, the rest muted,
/// centred and wrapped.
fn empty(lines: &[String], body: Rect, frame: &mut Frame, theme: &Theme) {
    let styled: Vec<Line<'static>> = lines
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let style = if i == 0 {
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
            } else {
                theme.muted()
            };
            Line::styled(t.clone(), style)
        })
        .collect();
    let styled = crate::tools::wrap_empty_lines(styled, body.width);
    super::notice::centered(styled, body, frame);
}

/// Draws the minimap in the last column of `body` and records it as the
/// list's scroll bar (a press scrolls, the selection stays, QA-1667).
fn minimap(
    slices: &[(Color, Color)],
    body: Rect,
    owner: (TabId, usize),
    total: u64,
    first: u64,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    if body.width == 0 {
        return;
    }
    let x = body.x + body.width - 1;
    let buf = frame.buffer_mut();
    for (k, (fg, bg)) in slices.iter().enumerate() {
        let Ok(k) = u16::try_from(k) else { break };
        if k >= body.height {
            break;
        }
        if let Some(cell) = buf.cell_mut((x, body.y + k)) {
            cell.set_symbol(glyphs::MINIMAP);
            cell.set_style(Style::default().fg(*fg).bg(*bg));
        }
    }
    let track = Rect::new(x, body.y, 1, body.height);
    crate::ui::kit::scrollbar::minimap(track, owner, total, first, hits);
}

/// The sort arrow of a `ColumnHeader` (`▲`/`▼`, `^`/`v` in plain glyphs).
pub(crate) fn arrow(node: &Node, theme: &Theme) -> &'static str {
    match node.value.as_ref().map(|v| v.text.as_str()) {
        Some(SORT_ASC) => theme.glyphs.glyph(glyphs::Glyph::SortAsc),
        Some(SORT_DESC) => theme.glyphs.glyph(glyphs::Glyph::SortDesc),
        _ => "",
    }
}

/// Draws the header row: each visible heading (the sorted one with its
/// arrow, in `text`; the rest muted, all bold) and a hit spot per
/// sortable heading (QA-2755: the sort is always named on screen; a
/// press runs the heading's Primary, its sort). [`draw`] calls it for a
/// role-drawn table; a view that lays its rows out itself calls it with
/// its own `layout`, so every header sorts and names its sort the same.
#[allow(clippy::too_many_arguments)] // the header's inputs
pub fn draw_header(
    tree: &Tree,
    header: &Node,
    layout: HeaderLayout<'_>,
    actions: &Actions<'_>,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let width = usize::from(rect.width);
    let mut cell: Vec<char> = vec![' '; width];
    let mut sorted_cells: Vec<bool> = vec![false; width];
    let mut x = usize::from(layout.lead);
    let gap = usize::from(layout.gap);
    let mut targets: Vec<(usize, usize, &Node)> = Vec::new();
    let visible = tree
        .children(header)
        .iter()
        .filter(|c| !c.state.contains(NodeState::HIDDEN));
    for (i, (node, col)) in visible.zip(layout.columns.iter()).enumerate() {
        if i > 0 {
            x += gap;
        }
        let w = usize::from(col.width);
        let sort = arrow(node, theme);
        let is_sorted = !sort.is_empty();
        let heading = col.heading.unwrap_or(node.label.text.as_str());
        let label: Vec<char> = format!("{heading}{sort}").chars().collect();
        let n = label.len();
        let right = col.align == Align::Right;
        let start = if right {
            // Reach left over free cells only.
            let mut s = (x + w).saturating_sub(n);
            while s < x && cell.get(s).is_some_and(|ch| *ch != ' ') {
                s += 1;
            }
            s
        } else {
            x
        };
        // The arrow of a heading as wide as its column (`Type`) stands in
        // the gap after it: the sort is always named (QA-2755).
        let room = if right {
            x + w - start
        } else if is_sorted && n == w + 1 {
            n
        } else {
            w
        };
        for (k, ch) in label.iter().take(room.min(n)).enumerate() {
            if let Some(slot) = cell.get_mut(start + k) {
                *slot = *ch;
                if let Some(s) = sorted_cells.get_mut(start + k) {
                    *s = is_sorted;
                }
            }
        }
        // UX-03-04: the drawn label plus one cell of padding each side.
        if !node.actions.is_empty() {
            let drawn = room.min(n);
            let prev = targets.last().map_or(0, |t| t.1);
            let from = start.saturating_sub(1).max(prev);
            let to = (start + drawn + 1).min(x + w + 1);
            if drawn > 0 && to > from {
                targets.push((from, to, node));
            }
        }
        x += w;
    }
    let muted = Style::default()
        .fg(theme.text_muted)
        .add_modifier(Modifier::BOLD);
    let sorted = muted.fg(theme.text);
    let mut spans: Vec<Span> = Vec::new();
    let mut run = String::new();
    let mut run_sorted = false;
    for (ch, s) in cell.iter().zip(sorted_cells.iter()) {
        if *s != run_sorted && !run.is_empty() {
            spans.push(Span::styled(
                std::mem::take(&mut run),
                if run_sorted { sorted } else { muted },
            ));
        }
        run_sorted = *s;
        run.push(*ch);
    }
    if !run.is_empty() {
        spans.push(Span::styled(run, if run_sorted { sorted } else { muted }));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), rect);
    hits.place(rect, header.id, Part::Header);
    for (from, to, node) in targets {
        let (Ok(from), Ok(to)) = (u16::try_from(from), u16::try_from(to)) else {
            continue;
        };
        let to = to.min(rect.width);
        if to <= from {
            continue;
        }
        let spot = Rect::new(rect.x + from, rect.y, to - from, 1);
        let gesture = crate::dispatch::gesture(node, *actions, false);
        hits.place_node(spot, node.id, Part::Header, gesture);
    }
}

/// The edges of the columns the user can size ([`Look::edges`]): a `│` in
/// the gap after each, in the header row alone, on top of the headings'
/// own targets. A gap a heading reaches into keeps the heading.
fn draw_edges(
    look: &Look,
    layout: HeaderLayout<'_>,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let Some((tool, _)) = look.owner else { return };
    let mut x = layout.lead;
    for (i, col) in layout.columns.iter().enumerate() {
        x = x.saturating_add(col.width);
        let edge = look.edges.iter().find(|(c, _)| *c == i);
        if let Some((_, boundary)) = edge.filter(|_| x < rect.width) {
            let at = Rect::new(rect.x + x, rect.y, 1, 1);
            let cell = frame.buffer_mut().cell_mut((at.x, at.y));
            if let Some(cell) = cell.filter(|c| c.symbol() == " ") {
                cell.set_symbol("│");
                cell.set_style(Style::default().fg(theme.border));
                let boundary = *boundary;
                hits.push(at, HitTarget::PaneGutter { tool, boundary });
            }
        }
        x = x.saturating_add(layout.gap);
    }
}

/// One row: the lead cue (`▸` on the selection, accent while focused),
/// the mark, then each shown cell in its tone over the row's base (the
/// selection bar while selected; in 16 colours and `none` only while the
/// table is focused, so one cue is on screen, U0).
fn row_line<'a>(
    tree: &Tree,
    row: &Node,
    shown: &[usize],
    look: &Look,
    marked: bool,
    focused: bool,
    theme: &Theme,
) -> Line<'a> {
    let selected = marked && (focused || !theme.reverse_states());
    let base = if selected {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    let tint = |c: Color| theme.tint(base, c, selected);
    let muted = tint(if selected {
        theme.selection_fg
    } else {
        theme.text_muted
    });
    let cells_of = tree.children(row);
    let mut spans: Vec<Span> = Vec::with_capacity(look.columns.len() * 2 + 3);
    if look.lead > 0 {
        let cue = if focused {
            tint(theme.accent).add_modifier(Modifier::BOLD)
        } else {
            tint(theme.text_muted)
        };
        spans.push(Span::styled(if marked { "▸" } else { " " }, cue));
    }
    if look.lead > 1 {
        match look.marks.get(&row.id) {
            Some((glyph, colour)) => spans.push(Span::styled(*glyph, tint(*colour))),
            None => spans.push(Span::styled(" ", base)),
        }
    }
    for (i, (at, col)) in shown.iter().zip(look.columns.iter()).enumerate() {
        if i > 0 {
            spans.push(Span::styled(" ", base));
        }
        let cell = cells_of.get(*at);
        let tone = cell
            .and_then(|c| look.tones.get(&c.id))
            .copied()
            .unwrap_or(col.tone);
        let text = cell.map_or(String::new(), |c| {
            look.texts
                .get(&c.id)
                .cloned()
                .unwrap_or_else(|| c.value.as_ref().map(|v| v.text.clone()).unwrap_or_default())
        });
        let right = col.align == Align::Right;
        match tone {
            Tone::Bar(steps) => {
                let st = tint(if selected {
                    theme.text_muted
                } else {
                    theme.text_disabled
                });
                spans.push(Span::styled(theme.glyphs.bar(steps, col.width), st));
            }
            Tone::Path => {
                let tags = cell.and_then(|c| look.tails.get(&c.id));
                path_spans(
                    &text,
                    col.width,
                    tags.map_or(&[][..], Vec::as_slice),
                    (base, tint(theme.text_muted), muted),
                    &mut spans,
                );
            }
            Tone::Status(fg) => {
                let style = match fg {
                    Some(fg) => tint(fg).add_modifier(Modifier::BOLD),
                    None => base.add_modifier(Modifier::BOLD),
                };
                spans.push(Span::styled(pad(&text, col.width, right), style));
            }
            Tone::Strong => spans.push(Span::styled(
                pad(&text, col.width, right),
                base.add_modifier(Modifier::BOLD),
            )),
            Tone::Muted => spans.push(Span::styled(pad(&text, col.width, right), muted)),
            Tone::Gone => {
                // Only the text is struck, not the column's padding.
                let cell = pad(&text, col.width, right);
                let body = cell.trim();
                let lead = cell.len() - cell.trim_start().len();
                let (a, rest) = cell.split_at(lead);
                let (b, c) = rest.split_at(body.len());
                spans.push(Span::styled(a.to_owned(), muted));
                spans.push(Span::styled(
                    b.to_owned(),
                    muted.add_modifier(Modifier::CROSSED_OUT),
                ));
                spans.push(Span::styled(c.to_owned(), muted));
            }
            Tone::Colour(fg) => spans.push(Span::styled(
                pad(&text, col.width, right),
                fg.map_or(base, &tint),
            )),
            Tone::Underlined(fg) => spans.push(Span::styled(
                pad(&text, col.width, right),
                fg.map_or(base, &tint).add_modifier(Modifier::UNDERLINED),
            )),
            Tone::Glyph(first, rest) => {
                let cell = pad(&text, col.width, right);
                let (a, b) = split_at_char(&cell, ' ');
                spans.push(Span::styled(a.to_owned(), first.map_or(base, &tint)));
                spans.push(Span::styled(b.to_owned(), rest.map_or(base, &tint)));
            }
            Tone::MutedFrom(sep) => {
                let cell = pad(&text, col.width, right);
                let at = cell.find(sep).unwrap_or(cell.len());
                let (a, b) = cell.split_at(at);
                spans.push(Span::styled(a.to_owned(), base));
                spans.push(Span::styled(b.to_owned(), muted));
            }
            Tone::Text => spans.push(Span::styled(pad(&text, col.width, right), base)),
        }
    }
    Line::from(spans)
}

/// Where `row`, drawn in `rect`, shows its tags: at the end of its path
/// cell, or its `#` mark where the path leaves no room.
fn tags_rect(tree: &Tree, row: &Node, shown: &[usize], look: &Look, rect: Rect) -> Option<Rect> {
    if look.tails.is_empty() {
        return None;
    }
    let cells_of = tree.children(row);
    let mut x = look.lead;
    for (col, i) in look.columns.iter().zip(shown) {
        let cell = cells_of.get(*i);
        if let Some(tags) = cell.and_then(|c| look.tails.get(&c.id)) {
            let url = cell.and_then(|c| c.value.as_ref()).map(|v| clean(&v.text));
            let tail = shown_tags(&url.unwrap_or_default(), col.width, tags);
            let (from, w) = match crate::ui::width(&tail) {
                0 => (1, 1),
                w => ((x + col.width).saturating_sub(w), w),
            };
            let at = Rect::new(rect.x.saturating_add(from), rect.y, w, 1);
            return Some(at.intersection(rect));
        }
        x = x.saturating_add(col.width).saturating_add(1);
    }
    None
}

/// What a path cell of `w` cells shows of `tags` beside `url`: they may
/// take cells of its query, never of the path before it.
fn shown_tags(url: &str, w: u16, tags: &[String]) -> String {
    let own = u16::try_from(cells(url.split('?').next().unwrap_or_default())).unwrap_or(u16::MAX);
    let room = w.saturating_sub(own).saturating_sub(TAIL_GAP);
    crate::tags::brief(tags, room.min(TAIL_CELLS))
}

/// Free cells kept between a path and its tags.
const TAIL_GAP: u16 = 2;
/// Most cells the tags take at a path's end.
const TAIL_CELLS: u16 = 20;

/// A path cell: the path in `path`, the query (from the first `?`) in
/// `query`, cut with `…` to `w` cells and padded; `tags` at the right end
/// when the path leaves them room.
fn path_spans<'a>(
    url: &str,
    w: u16,
    tags: &[String],
    (path, query, tail): (Style, Style, Style),
    out: &mut Vec<Span<'a>>,
) {
    let url = clean(url);
    let tags = shown_tags(&url, w, tags);
    let shown = if tags.is_empty() {
        fit(&url, w)
    } else {
        let taken = crate::ui::width(&tags).saturating_add(TAIL_GAP);
        fit(&url, w.saturating_sub(taken))
    };
    let gap = usize::from(w).saturating_sub(cells(&shown));
    match shown.find('?') {
        Some(q) => {
            let (p, rest) = shown.split_at(q);
            out.push(Span::styled(p.to_owned(), path));
            out.push(Span::styled(rest.to_owned(), query));
        }
        None => out.push(Span::styled(shown, path)),
    }
    let gap = gap.saturating_sub(cells(&tags));
    if gap > 0 {
        out.push(Span::styled(" ".repeat(gap), path));
    }
    if !tags.is_empty() {
        out.push(Span::styled(tags, tail));
    }
}

#[cfg(test)]
#[path = "table_tests.rs"]
mod tests;
