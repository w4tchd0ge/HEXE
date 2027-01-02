//! The behaviour of the `Table` role (P0.6, rule 12): what every table does
//! the same way, so a view only declares its [`Column`]s and hands over the
//! [`Row`]s of the window.
//!
//! [`TableState`] holds the sort (a heading's press; again reverses; the
//! first `pinned` rows stay on top), the selection (by row, so it survives a
//! sort), the window (only its rows are asked for and become nodes), the
//! widths and hidden columns the user set, and which columns give way on a
//! narrow screen. [`super::table`] draws the result.
//!
//! A heading's press, its menu and the menu of `list.column_menu` run a
//! [`TableCmd`]; none has a default key.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, Count, NodeAction, NodeId, NodeKey,
    NodeSpec, NodeState, Role, SortDir, TreeText,
};

use super::table::{self, Align, ColumnLook, HeaderColumn, Look, SortState, Tone};
use crate::action::Action;
use crate::keymap::Context;
use crate::menu::{Entry, Item, Menu};
use crate::theme::Theme;
use crate::tools::proxy::columns::cells;
use crate::tools::COLUMN_BOUNDARY;

/// The narrowest and widest the user can make a column.
const WIDTHS: (u16, u16) = (3, 200);
/// The narrowest a growing column gets while another can still give way.
const GROW_MIN: u16 = 20;

/// What a table's own controls do (mouse and menu; the focused table's).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TableCmd {
    /// Sort by column `n`; again reverses.
    SortBy(u8),
    /// Show or hide column `n`.
    Column(u8),
}

impl TableCmd {
    /// Action id and title.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::SortBy(_) => ("mouse.table_sort", "Sort by this column"),
            Self::Column(_) => ("mouse.table_column", "Show or hide this column"),
        }
    }
}

/// One column a view declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column {
    /// Its key among the columns (also in the saved widths).
    pub key: &'static str,
    /// Its heading.
    pub label: &'static str,
    /// Its default width; for the growing column the least it wants.
    pub width: u16,
    /// Where its text sits.
    pub align: Align,
    /// It takes the cells the others leave (one per table).
    pub grows: bool,
    /// When it gives way: lowest first; `None` never does and cannot be
    /// hidden.
    pub rank: Option<u8>,
}

/// How a cell is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CellTone {
    /// The row's text.
    #[default]
    Text,
    /// Muted.
    Muted,
    /// Bold.
    Strong,
    /// An HTTP status.
    Http(u16),
    /// Look at this (`warn`).
    Warn,
    /// It failed (`danger`).
    Danger,
}

/// One cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// Its value.
    pub text: TreeText,
    /// Shorter forms, longest first, drawn when the value does not fit.
    pub shorter: Vec<String>,
    /// Its colour.
    pub tone: CellTone,
}

impl Cell {
    /// A cell of HEXE's own text.
    pub fn new(text: impl Into<String>, tone: CellTone) -> Self {
        Self {
            text: TreeText::hexe(text),
            shorter: Vec::new(),
            tone,
        }
    }
}

/// One row of the window.
#[derive(Debug, Clone)]
pub struct Row {
    /// Its key among the rows.
    pub key: NodeKey,
    /// What it is.
    pub label: TreeText,
    /// `Some`: it has a tick box, ticked or not.
    pub ticked: Option<bool>,
    /// Its second lead cell (a mark), in the accent colour.
    pub mark: Option<&'static str>,
    /// One per declared column.
    pub cells: Vec<Cell>,
    /// What can be done with it.
    pub actions: Vec<(Action, ActionKind)>,
}

/// A table as this frame lays it out.
#[derive(Debug, Clone, Default)]
pub struct Fitted {
    /// The drawn columns and their widths, in order.
    pub shown: Vec<(usize, u16)>,
}

/// The state of one table.
#[derive(Debug, Clone, Default)]
pub struct TableState {
    /// The sort (`None`: the rows as the view has them).
    sort: Option<SortState<usize>>,
    /// The rows in drawn order.
    order: Vec<usize>,
    /// The selected row (the view's number of it).
    selected: Option<usize>,
    /// First drawn position of the window.
    top: usize,
    /// Rows of the window at the last frame.
    height: usize,
    /// Widths the user set, by column.
    widths: BTreeMap<usize, u16>,
    /// Columns the user hid.
    hidden: BTreeSet<usize>,
}

impl TableState {
    /// Puts `rows` rows in order: the first `pinned` stay on top, the rest
    /// sort by `by(column, a, b)`; equal rows keep the view's order. Call
    /// it when the rows or the sort changed.
    pub fn arrange(
        &mut self,
        rows: usize,
        pinned: usize,
        by: impl Fn(usize, usize, usize) -> Ordering,
    ) {
        self.order = (0..rows).collect();
        if let Some(s) = self.sort {
            if let Some(rest) = self.order.get_mut(pinned.min(rows)..) {
                rest.sort_by(|a, b| {
                    let o = by(s.column, *a, *b);
                    match s.dir {
                        SortDir::Asc => o,
                        SortDir::Desc => o.reverse(),
                    }
                });
            }
        }
        if self.selected.is_none_or(|s| s >= rows) {
            self.selected = rows
                .checked_sub(1)
                .map(|last| self.selected.map_or(0, |s| s.min(last)));
        }
        self.reveal();
    }

    /// Runs a table command over `columns`. True when the rows have to be
    /// arranged again.
    pub fn command(&mut self, cmd: TableCmd, columns: &[Column]) -> bool {
        match cmd {
            TableCmd::SortBy(n) => {
                let n = usize::from(n);
                if n >= columns.len() {
                    return false;
                }
                match &mut self.sort {
                    Some(s) => s.sort_by(n),
                    None => {
                        self.sort = Some(SortState {
                            column: n,
                            dir: SortDir::Asc,
                        });
                    }
                }
                true
            }
            TableCmd::Column(n) => {
                let n = usize::from(n);
                if columns.get(n).is_some_and(|c| c.rank.is_some()) && !self.hidden.remove(&n) {
                    self.hidden.insert(n);
                }
                false
            }
        }
    }

    /// The selected row, as the view numbers it.
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Where the selected row stands.
    pub fn position(&self) -> Option<usize> {
        let s = self.selected?;
        self.order.iter().position(|r| *r == s)
    }

    /// Selects row `row` of the view.
    pub fn select(&mut self, row: usize) {
        if self.order.contains(&row) {
            self.selected = Some(row);
            self.reveal();
        }
    }

    /// Selects what stands at drawn position `at` (a click).
    pub fn select_at(&mut self, at: usize) {
        if let Some(r) = self.order.get(at) {
            self.selected = Some(*r);
            self.reveal();
        }
    }

    /// Moves the selection as `[list]` keys do. False for another action.
    pub fn navigate(&mut self, action: &Action) -> bool {
        let page = self.height.max(1);
        let last = self.order.len().saturating_sub(1);
        let at = self.position().unwrap_or(0);
        let to = match action {
            Action::ScrollUp => at.saturating_sub(1),
            Action::ScrollDown => at.saturating_add(1),
            Action::PageUp => at.saturating_sub(page),
            Action::PageDown => at.saturating_add(page),
            Action::ScrollTop => 0,
            Action::ScrollBottom => last,
            _ => return false,
        };
        self.select_at(to.min(last));
        true
    }

    /// Scrolls the window by `delta` rows (the wheel); the selection stays.
    pub fn scroll(&mut self, delta: i32) {
        let by = usize::try_from(delta.unsigned_abs()).unwrap_or(usize::MAX);
        self.top = if delta < 0 {
            self.top.saturating_sub(by)
        } else {
            self.top.saturating_add(by)
        };
        self.clamp();
    }

    /// Layout feedback: the window is `height` rows. True when that moved
    /// it.
    pub fn laid_out(&mut self, height: u16) -> bool {
        let (height, top) = (usize::from(height), self.top);
        if height == self.height {
            return false;
        }
        self.height = height;
        self.reveal();
        top != self.top
    }

    fn clamp(&mut self) {
        self.top = self.top.min(self.order.len().saturating_sub(self.height));
    }

    fn reveal(&mut self) {
        if let Some(at) = self.position() {
            if at < self.top {
                self.top = at;
            } else if self.height > 0 && at >= self.top + self.height {
                self.top = at + 1 - self.height;
            }
        }
        self.clamp();
    }

    /// The drawn positions a window of `height` rows shows.
    pub fn window(&self, height: usize) -> Range<usize> {
        let n = self.order.len();
        let top = self.top.min(n.saturating_sub(height));
        top..n.min(top.saturating_add(height))
    }

    /// The cell a menu of the selected row opens at, `body` being the rows'
    /// area.
    pub fn menu_cell(&self, body: ratatui::layout::Rect) -> Option<ratatui::layout::Position> {
        let off = u16::try_from(self.position()?.checked_sub(self.top)?).ok()?;
        (off < body.height)
            .then(|| ratatui::layout::Position::new(body.x.saturating_add(2), body.y + off))
    }

    // ---- columns -----------------------------------------------------------

    /// Lays `columns` out in `width` cells after `lead`: hidden ones out,
    /// then the lowest ranks give way until the growing one has room.
    pub fn fit(&self, columns: &[Column], lead: u16, width: u16) -> Fitted {
        let mut keep: Vec<usize> = (0..columns.len())
            .filter(|i| !self.hidden.contains(i))
            .collect();
        let col = |i: usize| columns.get(i);
        let set = |i: usize| {
            self.widths
                .get(&i)
                .copied()
                .unwrap_or_else(|| col(i).map_or(0, |c| c.width))
        };
        loop {
            let gaps = u16::try_from(keep.len().saturating_sub(1)).unwrap_or(u16::MAX);
            let fixed: u16 = keep
                .iter()
                .filter(|i| !col(**i).is_some_and(|c| c.grows))
                .map(|i| set(*i))
                .fold(lead.saturating_add(gaps), u16::saturating_add);
            let left = width.saturating_sub(fixed);
            let grower = keep.iter().find(|i| col(**i).is_some_and(|c| c.grows));
            let need = grower.map_or(0, |i| set(*i).min(GROW_MIN));
            let out = keep
                .iter()
                .copied()
                .filter(|i| !col(*i).is_some_and(|c| c.grows))
                .filter_map(|i| Some((col(i)?.rank?, i)))
                .min();
            match out {
                Some((_, i)) if fixed.saturating_add(need) > width => keep.retain(|k| *k != i),
                _ => {
                    let shown = keep
                        .iter()
                        .map(|i| {
                            let grows = col(*i).is_some_and(|c| c.grows);
                            (*i, if grows { left.max(1) } else { set(*i) })
                        })
                        .collect();
                    return Fitted { shown };
                }
            }
        }
    }

    /// Makes the column at split boundary `boundary` `delta` cells wider.
    /// False when it is no column's edge.
    pub fn resize(&mut self, columns: &[Column], boundary: usize, delta: i32) -> bool {
        let Some((i, c)) = column_at(columns, boundary) else {
            return false;
        };
        let now = i32::from(self.widths.get(&i).copied().unwrap_or(c.width));
        let next = now
            .saturating_add(delta)
            .clamp(i32::from(WIDTHS.0), i32::from(WIDTHS.1));
        self.set_width(columns, i, u16::try_from(next).unwrap_or(c.width));
        true
    }

    /// The column at `boundary` gets its default width back.
    pub fn reset(&mut self, columns: &[Column], boundary: usize) {
        if let Some((i, _)) = column_at(columns, boundary) {
            self.widths.remove(&i);
        }
    }

    fn set_width(&mut self, columns: &[Column], i: usize, w: u16) {
        if columns.get(i).is_none_or(|c| c.width == w) {
            self.widths.remove(&i);
        } else {
            self.widths.insert(i, w.clamp(WIDTHS.0, WIDTHS.1));
        }
    }

    /// The set widths for `[layout.<tool>] columns` (`None`: all default).
    pub fn to_text(&self, columns: &[Column]) -> Option<String> {
        let parts: Vec<String> = self
            .widths
            .iter()
            .filter_map(|(i, w)| Some(format!("{} {w}", columns.get(*i)?.key)))
            .collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    /// Takes the widths of a [`Self::to_text`]; what names no sizable
    /// column or no number is left out.
    pub fn apply_text(&mut self, columns: &[Column], text: &str) {
        self.widths.clear();
        for part in text.split(',') {
            let mut words = part.split_whitespace();
            let (Some(name), Some(w), None) = (words.next(), words.next(), words.next()) else {
                continue;
            };
            let at = columns.iter().position(|c| c.key == name && !c.grows);
            if let (Some(i), Ok(w)) = (at, w.parse::<u16>()) {
                self.set_width(columns, i, w);
            }
        }
    }

    /// The column menu: sort by each column, then show or hide the ones
    /// that can go.
    pub fn menu(&self, columns: &[Column]) -> Menu {
        let id = |i: usize| u8::try_from(i).unwrap_or(u8::MAX);
        let mut entries: Vec<Entry> = columns
            .iter()
            .enumerate()
            .map(|(i, c)| {
                Item::new(Action::Table(TableCmd::SortBy(id(i))))
                    .label(format!("Sort by {}", c.label))
                    .checked(self.sort.is_some_and(|s| s.column == i))
                    .into()
            })
            .collect();
        entries.push(Entry::Separator);
        for (i, c) in columns.iter().enumerate().filter(|(_, c)| c.rank.is_some()) {
            entries.push(
                Item::new(Action::Table(TableCmd::Column(id(i))))
                    .label(format!("Show {}", c.label))
                    .checked(!self.hidden.contains(&i))
                    .into(),
            );
        }
        Menu::new(entries)
    }

    // ---- the node and its look ---------------------------------------------

    /// The table's node: its header, then `height` rows from `row(n)`, `n`
    /// being the view's number of the row.
    #[allow(clippy::too_many_arguments)] // the parts of one node
    pub fn node(
        &self,
        id: NodeId,
        key: NodeKey,
        label: &str,
        columns: &[Column],
        fitted: Option<&Fitted>,
        height: usize,
        focused: bool,
        row: impl Fn(usize) -> Row,
        resolve: &mut Vec<(NodeId, ActionName, Action)>,
    ) -> NodeSpec {
        let window = self.window(height);
        let gone = |i: usize| {
            self.hidden.contains(&i) || fitted.is_some_and(|f| !f.shown.iter().any(|s| s.0 == i))
        };
        let header: Vec<HeaderColumn<'_>> = columns
            .iter()
            .enumerate()
            .map(|(i, c)| HeaderColumn {
                key: NodeKey::slot(c.key),
                label: c.label,
                action: u8::try_from(i)
                    .ok()
                    .map(|i| Action::Table(TableCmd::SortBy(i))),
                sort: self.sort.filter(|s| s.column == i).map(|s| s.dir),
                hidden: gone(i),
            })
            .collect();
        let mut node = NodeSpec::new(key, Role::Table, TreeText::hexe(label))
            .context(ContextName::new(Context::List.name()))
            .count(Count {
                total: self.order.len() as u64,
                first_shown: window.start as u64,
            })
            .child(table::sort_header(
                id.child(&table::header_key()),
                &header,
                resolve,
                AgentExposure::Never,
            ));
        let mut row_focused = false;
        for n in self.order.get(window).unwrap_or_default() {
            let r = row(*n);
            let row_id = id.child(&r.key);
            let mut spec = NodeSpec::new(r.key, Role::Row, r.label);
            if self.selected == Some(*n) {
                spec = spec.state(if focused {
                    row_focused = true;
                    NodeState::SELECTED | NodeState::FOCUSABLE | NodeState::FOCUSED
                } else {
                    NodeState::SELECTED
                });
            }
            if let Some(on) = r.ticked {
                spec = spec.value(TreeText::hexe(if on { "ticked" } else { "not ticked" }));
            }
            for (c, cell) in columns.iter().zip(r.cells) {
                spec = spec.child(
                    NodeSpec::new(NodeKey::slot(c.key), Role::Cell, TreeText::hexe(c.label))
                        .value(cell.text),
                );
            }
            for (action, kind) in r.actions {
                let name = action.id();
                spec = spec.action(
                    NodeAction::new(name, action.title(), kind).agent(AgentExposure::Never),
                );
                resolve.push((row_id, ActionName::new(name), action));
            }
            node = node.child(spec);
        }
        node.state(if focused && !row_focused {
            NodeState::FOCUSABLE | NodeState::FOCUSED
        } else {
            NodeState::FOCUSABLE
        })
    }

    /// How [`Self::node`] is drawn: `row` as given there, its tick box and
    /// texts fitted.
    #[allow(clippy::too_many_arguments)] // the parts of one layout
    pub fn look(
        &self,
        id: NodeId,
        columns: &[Column],
        fitted: &Fitted,
        lead: u16,
        height: usize,
        row: impl Fn(usize) -> Row,
        theme: &Theme,
    ) -> Look {
        let mut look = Look {
            lead,
            columns: fitted
                .shown
                .iter()
                .filter_map(|(i, w)| Some(ColumnLook::new(*w, columns.get(*i)?.align)))
                .collect(),
            edges: fitted
                .shown
                .iter()
                .enumerate()
                .filter(|(_, (i, _))| columns.get(*i).is_some_and(|c| !c.grows))
                .map(|(at, (i, _))| (at, COLUMN_BOUNDARY + i))
                .collect(),
            scroll: table::Scroll::Bar,
            ..Look::default()
        };
        for n in self.order.get(self.window(height)).unwrap_or_default() {
            let r = row(*n);
            let row_id = id.child(&r.key);
            if let Some(m) = r.mark {
                look.marks.insert(row_id, (m, theme.accent));
            }
            for (at, (i, w)) in fitted.shown.iter().enumerate() {
                let (Some(c), Some(cell)) = (columns.get(*i), r.cells.get(*i)) else {
                    continue;
                };
                let cell_id = row_id.child(&NodeKey::slot(c.key));
                look.tones.insert(cell_id, tone(cell.tone, theme));
                let fits = |t: &str| cells(t) <= usize::from(*w);
                let full = &cell.text.text;
                let mut text = if fits(full) {
                    None
                } else {
                    cell.shorter.iter().find(|s| fits(s)).cloned()
                };
                if let (0, Some(on)) = (at, r.ticked) {
                    let box_ = if on { "[x]" } else { "[ ]" };
                    text = Some(format!("{box_} {full}"));
                }
                if let Some(t) = text {
                    look.texts.insert(cell_id, t);
                }
            }
        }
        look
    }
}

/// The sizable column whose right edge is split boundary `boundary`.
fn column_at(columns: &[Column], boundary: usize) -> Option<(usize, &Column)> {
    let i = boundary.checked_sub(COLUMN_BOUNDARY)?;
    columns.get(i).filter(|c| !c.grows).map(|c| (i, c))
}

fn tone(t: CellTone, theme: &Theme) -> Tone {
    match t {
        CellTone::Text => Tone::Text,
        CellTone::Muted => Tone::Muted,
        CellTone::Strong => Tone::Strong,
        CellTone::Http(code) => Tone::Status(theme.http_status(Some(code)).fg),
        CellTone::Warn => Tone::Colour(Some(theme.warn)),
        CellTone::Danger => Tone::Colour(Some(theme.danger)),
    }
}

#[cfg(test)]
#[path = "table_state_tests.rs"]
mod tests;
