//! The findings list (`docs/ux/findings.md` §4): on the left bar as the
//! view's own page (bar slots, `docs/arch/semantic-tree.md` §8.2), or in
//! the body where that bar is not drawn.
//!
//! ```text
//!  ← Places              / filter   the way back, the text filter
//!
//!  High              1 new ·   3    a severity, most severe first
//! ▸  SQL error when code…    new    a finding: bold while it is new
//!    Orders of other acc… 2×  ✓     seen at two places, confirmed
//!
//!  2 not real  show                 what the list leaves out
//! ```
//!
//! The list is virtual: the engine sends a window of rows and how many
//! there are by severity and status ([`Lines`] turns that into headings
//! and row places), so a heading's count is right for rows that are not
//! loaded. Drawing reads the frame's nodes; every press is a node's.

use hexe_core::findings::{FindingId, FindingTally, Severity, SortDir, Status};
use hexe_core::tree::{
    ActionKind, ActionName, BarEdge, Count, NodeId, NodeKey, NodeSpec, NodeState, Role, SlotPos,
    TreeText,
};
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget as _;

use super::actions::{new_word, severity_chip, status_word, FindingColumn, FindingsCmd};
use super::render::severity_style;
use super::tree::{ctx, node, slot, untrusted, B, NEVER, READ};
use super::{Findings, Input, LIST, SLOT_LIST_ROWS, SLOT_SIDE};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::shell::bars::{def, entry_id, EntryDef};
use crate::tools::proxy::columns;
use crate::tools::{fill_marked, Filled, RenderCx, ToolId};
use crate::tree::{Node, Tree};
use crate::ui::roles::bar::{BarItem, Form, Size};
use crate::ui::roles::{Actions, Part};

/// `← Places` (its row also shows the filter field).
pub(crate) const BACK: &str = "findings-back";
/// The list.
pub(crate) const ROWS: &str = "findings-list";
/// `2 not real  show`.
pub(crate) const REST: &str = "findings-rest";

/// The page's entries on the left bar.
pub(crate) const ENTRIES: [EntryDef; 3] = [
    def(BACK, BarEdge::Left, SlotPos::Start, 10),
    def(ROWS, BarEdge::Left, SlotPos::Mid, 10),
    def(REST, BarEdge::Left, SlotPos::End, 5),
];

/// List rows from which the severities are set apart by a blank row.
const AIRY: usize = 30;
/// Rows a tree lists beyond the window's start.
const TREE_ROWS: usize = 256;
/// Narrowest list whose marks stand in columns; under it the title gets the
/// cells a row's own marks leave.
const ALIGNED: u16 = 36;
/// Cells of the state word at a row's end (`retest`).
const STATE: u16 = 6;
/// Cells of the places count before it (`999×`).
const PLACES: u16 = 5;

// ---- geometry ---------------------------------------------------------------

/// One severity of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Group {
    /// The severity.
    pub severity: Severity,
    /// Its findings.
    pub count: usize,
    /// Those nobody decided about yet.
    pub new: usize,
    /// The row number of its first one.
    first: usize,
}

/// What one line of the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ListLine {
    /// The space between two severities.
    Blank,
    /// The heading of group `i`.
    Head(usize),
    /// Finding row `i` (absolute).
    Row(usize),
}

/// The list as lines: headings, blank rows and finding rows, from the
/// counts alone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Lines {
    /// The severities shown, top to bottom.
    pub groups: Vec<Group>,
    rows: usize,
    airy: bool,
}

impl Lines {
    /// The lines of `rows` findings counted by `tally` (`hidden` statuses
    /// are not listed; `turned`: the least severe first), in a list `height`
    /// rows high.
    pub fn new(
        tally: &[FindingTally],
        hidden: &[Status],
        turned: bool,
        rows: usize,
        height: usize,
    ) -> Self {
        let mut groups: Vec<Group> = Vec::new();
        for t in tally
            .iter()
            .filter(|t| t.count > 0 && !hidden.contains(&t.status))
        {
            let n = usize::try_from(t.count).unwrap_or(usize::MAX);
            let new = if t.status == Status::Draft { n } else { 0 };
            match groups.iter_mut().find(|g| g.severity == t.severity) {
                Some(g) => {
                    g.count = g.count.saturating_add(n);
                    g.new = g.new.saturating_add(new);
                }
                None => groups.push(Group {
                    severity: t.severity,
                    count: n,
                    new,
                    first: 0,
                }),
            }
        }
        groups.sort_by_key(|g| std::cmp::Reverse(g.severity.rank()));
        if turned {
            groups.reverse();
        }
        let mut first = 0usize;
        for g in &mut groups {
            g.first = first;
            first = first.saturating_add(g.count);
        }
        Self {
            groups,
            rows,
            airy: height >= AIRY,
        }
    }

    /// Lines above row `row` that are not rows.
    fn extra(&self, row: usize) -> usize {
        let heads = self.groups.iter().filter(|g| g.first <= row).count();
        if self.airy {
            heads.saturating_mul(2).saturating_sub(1)
        } else {
            heads
        }
    }

    /// How many lines there are.
    pub fn len(&self) -> usize {
        match self.rows.checked_sub(1) {
            Some(last) => self.line_of(last).saturating_add(1),
            None => 0,
        }
    }

    /// The line of row `row`.
    pub fn line_of(&self, row: usize) -> usize {
        row.saturating_add(self.extra(row))
    }

    /// The first line to keep in view with row `row`: its severity's
    /// heading when it stands right under it.
    fn lead_of(&self, row: usize) -> usize {
        let line = self.line_of(row);
        let first = self.groups.iter().any(|g| g.first == row && g.count > 0);
        line.saturating_sub(usize::from(first))
    }

    /// What line `line` shows.
    pub fn at(&self, line: usize) -> ListLine {
        for (i, g) in self.groups.iter().enumerate() {
            let head = self.line_of(g.first).saturating_sub(1);
            if line == head {
                return ListLine::Head(i);
            }
            if line < head {
                return ListLine::Blank;
            }
            let into = line - head - 1;
            if into < g.count {
                return ListLine::Row(g.first.saturating_add(into));
            }
        }
        // Rows the counts do not know yet (a change between two replies).
        let known = self
            .groups
            .last()
            .map_or(0, |g| self.line_of(g.first).saturating_add(g.count));
        let base = self
            .groups
            .last()
            .map_or(0, |g| g.first.saturating_add(g.count));
        ListLine::Row(base.saturating_add(line.saturating_sub(known)))
    }

    /// The first finding row at or below line `line`.
    pub fn row_from(&self, line: usize) -> usize {
        // At most a blank and a heading stand before a row.
        (line..line.saturating_add(3))
            .find_map(|l| match self.at(l) {
                ListLine::Row(r) => Some(r),
                _ => None,
            })
            .unwrap_or(0)
    }

    /// Lines that show content in a list `height` rows high (the last one
    /// says how much is below when they do not all fit).
    pub fn fit(&self, height: usize) -> usize {
        if self.len() > height {
            height.saturating_sub(1)
        } else {
            height
        }
    }

    /// `top` moved as little as possible so that `row` is in view.
    pub fn follow(&self, top: usize, row: usize, height: usize) -> usize {
        let fit = self.fit(height).max(1);
        let (lead, line) = (self.lead_of(row), self.line_of(row));
        let top = top.min(lead);
        let top = if line >= top.saturating_add(fit) {
            line.saturating_add(1).saturating_sub(fit)
        } else {
            top
        };
        top.min(self.last_top(height))
    }

    /// The furthest the list scrolls.
    pub fn last_top(&self, height: usize) -> usize {
        self.len().saturating_sub(self.fit(height).max(1))
    }
}

impl Findings {
    /// The statuses the list leaves out: what is not real, unless it was
    /// asked for or a status filter names what to list.
    pub(super) fn hidden_statuses(&self) -> Vec<Status> {
        if self.show_rejected || !self.filter.statuses.is_empty() {
            Vec::new()
        } else {
            vec![Status::FalsePositive]
        }
    }

    /// Findings the list leaves out as not real.
    pub(super) fn rejected(&self) -> u64 {
        self.tally
            .iter()
            .filter(|t| t.status == Status::FalsePositive)
            .map(|t| t.count)
            .sum()
    }

    /// The list's lines in `height` rows.
    pub(super) fn lines_in(&self, height: usize) -> Lines {
        let turned = self.sort == FindingColumn::Severity && self.dir == SortDir::Asc;
        let rows = usize::try_from(self.total.unwrap_or(0)).unwrap_or(usize::MAX);
        Lines::new(
            &self.tally,
            &self.hidden_statuses(),
            turned,
            rows.max(self.start.saturating_add(self.rows.len())),
            height,
        )
    }

    /// The list's lines as last drawn.
    pub(super) fn lines(&self) -> Lines {
        self.lines_in(self.view_rows)
    }

    /// Scrolls the list by `delta` lines; the selection stays.
    pub(super) fn scroll_list(&mut self, delta: isize) {
        let max = self.lines().last_top(self.view_rows);
        self.top = self.top.saturating_add_signed(delta).min(max);
    }
}

// ---- the tree ---------------------------------------------------------------

/// The list region's node: on the left bar, else in the lens.
pub(super) fn region_id(on_bar: bool) -> NodeId {
    if on_bar {
        entry_id(BarEdge::Left, ROWS)
    } else {
        super::tree::Ids::lens().child(&slot("list"))
    }
}

/// The `N not real  show` button's node.
fn rest_id(on_bar: bool) -> NodeId {
    if on_bar {
        entry_id(BarEdge::Left, REST)
    } else {
        region_id(false).child(&slot("rest"))
    }
}

/// The left bar's entry `id` as a node.
pub(crate) fn entry(
    f: &Findings,
    id: &str,
    at: NodeId,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> Option<NodeSpec> {
    let mut b = B {
        resolve: std::mem::take(resolve),
    };
    let out = match id {
        BACK => Some(node(slot(BACK), Role::Button, "Places").action(b.cmd(
            at,
            FindingsCmd::Places,
            ActionKind::Primary,
            READ,
        ))),
        ROWS => {
            let focused = f.transfer.is_none() && f.panes.focus() == LIST;
            Some(region(f, slot(ROWS), at, focused, &mut b))
        }
        REST => (f.rejected() > 0).then(|| rest(f, slot(REST), at, &mut b)),
        _ => None,
    };
    *resolve = b.resolve;
    out
}

/// `2 not real  show` / `hide`.
pub(super) fn rest(f: &Findings, key: NodeKey, at: NodeId, b: &mut B) -> NodeSpec {
    let label = if f.show_rejected {
        "Hide not real"
    } else {
        "Show not real"
    };
    node(key, Role::Button, label)
        .value(TreeText::hexe(f.rejected().to_string()))
        .action(b.cmd(at, FindingsCmd::ShowRejected, ActionKind::Primary, READ))
}

/// The list region `key` at `at`: what a filter leaves, the filter field,
/// the rows of the loaded window from the first one on screen.
pub(super) fn region(f: &Findings, key: NodeKey, at: NodeId, focused: bool, b: &mut B) -> NodeSpec {
    let mut region = node(key, Role::Region, "List").context(ctx(Context::FindingList));
    if f.filter.is_active() {
        region = region.child(
            node(slot("filtered"), Role::Status, "Filtered")
                .value(TreeText::hexe(filtered_text(f))),
        );
        let id = at.child(&slot("clear"));
        region = region.child(
            node(slot("clear"), Role::Button, "Clear filters").action(b.cmd(
                id,
                FindingsCmd::ClearFilters,
                ActionKind::Primary,
                READ,
            )),
        );
    }
    let lines = f.lines();
    for g in &lines.groups {
        region = region.child(
            NodeSpec::new(
                slot(severity_chip(g.severity)),
                Role::Heading,
                TreeText::hexe(g.severity.label()),
            )
            .value(TreeText::hexe(group_text(g))),
        );
    }
    let rid = at.child(&slot("rows"));
    let first = lines.row_from(f.top);
    let mut rows = node(slot("rows"), Role::List, "Findings")
        .context(ctx(Context::List))
        .count(Count {
            total: f.total.unwrap_or(0).max(f.rows.len() as u64),
            first_shown: first as u64,
        });
    for down in [true, false] {
        rows = rows.action(b.cmd(
            rid,
            FindingsCmd::ListScroll(down),
            ActionKind::Navigation,
            NEVER,
        ));
    }
    let editing = matches!(f.input, Some(Input::Filter(_)));
    let mut filter = node(
        slot("filter"),
        if editing {
            Role::TextInput
        } else {
            Role::Button
        },
        "Filter",
    )
    .action(b.act(
        rid.child(&slot("filter")),
        Action::Search,
        ActionKind::Primary,
        READ,
    ));
    let text = filter_text(f);
    if !text.is_empty() {
        // The user's text, which may quote a target's.
        filter = filter.value(untrusted(text));
    }
    if editing {
        filter = filter.context(ctx(Context::TextInput));
        if focused {
            filter = filter.state(NodeState::FOCUSED);
        }
    }
    rows = rows.child(filter);
    rows = rows.state(if focused && !editing {
        NodeState::FOCUSABLE | NodeState::FOCUSED
    } else {
        NodeState::FOCUSABLE
    });
    // Rows of the view the engine has not sent yet.
    for i in first..f.start.min(first.saturating_add(TREE_ROWS)) {
        rows = rows.child(
            NodeSpec::new(
                NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX)),
                Role::ListItem,
                TreeText::hexe("Loading"),
            )
            .state(NodeState::FOCUSABLE),
        );
    }
    let end = f.start.saturating_add(f.rows.len());
    for i in first.max(f.start)..end {
        let Some(r) = f.row_at(i) else { continue };
        let id = rid.child(&NodeKey::Finding(r.id));
        let mut parts = vec![
            r.severity.label().to_owned(),
            status_word(r.status).to_owned(),
        ];
        if r.exchange_count > 1 {
            parts.push(format!("{} places", r.exchange_count));
        }
        if let Some(h) = &r.host {
            parts.push(h.clone());
        }
        if let Some(s) = r.cvss_score() {
            parts.push(format!("CVSS {s:.1}"));
        }
        let mut item = NodeSpec::new(
            NodeKey::Finding(r.id),
            Role::ListItem,
            TreeText::hexe(r.label()),
        )
        .value(untrusted(&r.title))
        .description(untrusted(&parts.join(" · ")))
        .state(NodeState::FOCUSABLE)
        .action(b.cmd(id, FindingsCmd::Open(r.seq), ActionKind::Primary, READ));
        if f.selected == Some(i) {
            item = item.state(NodeState::FOCUSABLE | NodeState::SELECTED);
        }
        rows = rows.child(item);
    }
    if let Some(text) = empty_text(f) {
        rows =
            rows.child(node(slot("empty"), Role::Paragraph, "Empty").value(TreeText::hexe(text)));
    }
    region.child(rows)
}

/// Nothing to list: the store said so, or nobody was asked (no project is
/// open). The page beside the list then says what to do (§10).
pub(super) fn none_listed(f: &Findings) -> bool {
    f.total.map_or(f.list_req.is_none(), |n| n == 0)
}

/// Why the list has no rows, if it has none.
pub(super) fn empty_text(f: &Findings) -> Option<&'static str> {
    if f.total.unwrap_or(0) > 0 || !f.rows.is_empty() {
        return None;
    }
    Some(if f.filter.is_active() {
        "No matching findings"
    } else if f.total.is_none() && f.list_req.is_some() {
        "Loading findings…"
    } else if f.rejected() > 0 {
        "Nothing open: every finding is not real"
    } else {
        "No findings yet"
    })
}

/// The filter as typed.
fn filter_text(f: &Findings) -> &str {
    match &f.input {
        Some(Input::Filter(l)) => l.text(),
        _ => f.filter.text.as_str(),
    }
}

/// `5 of 12`: what the filters leave.
fn filtered_text(f: &Findings) -> String {
    match (f.total, f.everything) {
        (Some(n), Some(all)) => format!("{n} of {all}"),
        (Some(n), None) => format!("{n} shown"),
        _ => "filtering…".to_owned(),
    }
}

/// `1 new · 3`, or `3` when everything is decided.
fn group_text(g: &Group) -> String {
    if g.new > 0 {
        format!("{} {} · {}", g.new, new_word!(lower), g.count)
    } else {
        g.count.to_string()
    }
}

// ---- drawing ----------------------------------------------------------------

/// What the drawing of one frame reads.
#[derive(Clone, Copy)]
pub(super) struct Sheet<'a> {
    pub f: &'a Findings,
    pub tree: &'a Tree,
    pub actions: Actions<'a>,
    pub cx: &'a RenderCx<'a>,
    /// On the left bar (else in the body).
    pub on_bar: bool,
}

/// How the left bar's entry `id` draws.
pub(crate) fn item<'a>(
    f: &'a Findings,
    id: &str,
    node: &'a Node,
    view: &'a crate::dispatch::View,
    cx: &'a RenderCx<'a>,
) -> Option<BarItem<'a>> {
    let sheet = Sheet {
        f,
        tree: view.tree(),
        actions: view.actions(),
        cx,
        on_bar: true,
    };
    let form = match id {
        BACK => Form::draw(Size::Rows(1), 0, move |rect, buf, hits| {
            let theme = cx.theme;
            let back = Rect {
                width: rect.width.min(10),
                ..rect
            };
            Line::from(vec![
                Span::styled(" ← ", theme.accented()),
                Span::styled("Places", Style::default().fg(theme.text)),
            ])
            .render(back, buf);
            place(hits, sheet, node, back);
            // The filter is a node of the list; it is drawn up here.
            let rest = Rect {
                x: back.right().saturating_add(1),
                width: rect.width.saturating_sub(back.width).saturating_sub(1),
                ..rect
            };
            if let Some(at) = draw_filter(sheet, rest, true, buf, hits) {
                hits.note(
                    crate::shell::rail::RAIL_NOTE,
                    crate::shell::rail::CARET_SLOT,
                    LayoutNote::Area(Rect::new(at.x, at.y, 1, 1)),
                );
            }
        }),
        ROWS => Form::draw(Size::Fill { min: 4 }, 0, move |rect, buf, hits| {
            hits.note(ToolId::Findings.tab(), SLOT_SIDE, LayoutNote::Area(rect));
            draw_list(sheet, rect, buf, hits);
        }),
        REST => Form::draw(Size::Rows(1), 0, move |rect, buf, hits| {
            draw_rest(sheet, rect, buf, hits);
        }),
        _ => return None,
    };
    Some(BarItem {
        id: node.id,
        forms: vec![form],
    })
}

/// Draws the list in the body: the filter, the rows, what is left out.
pub(super) fn draw_body(
    sheet: Sheet<'_>,
    area: Rect,
    frame: &mut ratatui::Frame,
    hits: &mut HitMap,
) {
    if area.is_empty() {
        return;
    }
    let head = Rect { height: 1, ..area };
    let caret = draw_filter(sheet, head, false, frame.buffer_mut(), hits);
    if let Some(at) = caret {
        frame.set_cursor_position(at);
    }
    let rest = u16::from(sheet.f.rejected() > 0 && area.height > 4);
    let rows = Rect {
        y: area.y.saturating_add(1),
        height: area.height.saturating_sub(1 + rest),
        ..area
    };
    draw_list(sheet, rows, frame.buffer_mut(), hits);
    if rest > 0 {
        let row = Rect {
            y: rows.bottom(),
            height: 1,
            ..area
        };
        draw_rest(sheet, row, frame.buffer_mut(), hits);
    }
}

/// Records `rect` as node `n` with its press.
fn place(hits: &mut HitMap, sheet: Sheet<'_>, n: &Node, rect: Rect) {
    let press = crate::dispatch::gesture(n, sheet.actions, false).or_else(|| {
        sheet
            .actions
            .of_kind(n, ActionKind::Primary)
            .map(|a| HitTarget::Button(Box::new(a.clone())))
    });
    hits.place_node(rect, n.id, Part::Body, press);
}

/// Cells of `s`.
fn cells(s: &str) -> u16 {
    u16::try_from(columns::cells(s)).unwrap_or(u16::MAX)
}

/// Writes `s` in `st` with its last cell at `right - 1`; returns where it
/// starts. Nothing is written left of `min`.
fn put_right(buf: &mut Buffer, min: u16, right: u16, y: u16, s: &str, st: Style) -> u16 {
    let x = right.saturating_sub(cells(s)).max(min);
    buf.set_stringn(x, y, s, usize::from(right.saturating_sub(x)), st);
    x
}

/// The filter field, at the right end of `area` (`right`) or its start.
/// Returns the caret while it has the keys.
fn draw_filter(
    sheet: Sheet<'_>,
    area: Rect,
    right: bool,
    buf: &mut Buffer,
    hits: &mut HitMap,
) -> Option<Position> {
    let theme = sheet.cx.theme;
    let id = region_id(sheet.on_bar)
        .child(&slot("rows"))
        .child(&slot("filter"));
    let n = sheet.tree.get(id)?;
    if area.width < 4 {
        return None;
    }
    let text = columns::clean(filter_text(sheet.f));
    let editing = matches!(sheet.f.input, Some(Input::Filter(_)));
    let (shown, st) = if text.is_empty() && !editing {
        ("/ filter".to_owned(), theme.muted())
    } else {
        (format!("/ {text}"), Style::default().fg(theme.text))
    };
    let area = Rect {
        x: area.x.saturating_add(u16::from(!right)),
        width: area.width.saturating_sub(1),
        ..area
    };
    let w = if editing {
        cells(&shown).saturating_add(1).max(20)
    } else {
        cells(&shown)
    }
    .min(area.width);
    let field = Rect {
        x: if right { area.right() - w } else { area.x },
        width: w,
        ..area
    };
    place(hits, sheet, n, field);
    let Some(Input::Filter(l)) = sheet.f.input.as_ref() else {
        buf.set_string(field.x, field.y, crate::ui::ellipsize(&shown, w), st);
        return None;
    };
    // The end of a long filter stays in view with the caret.
    let room = w.saturating_sub(2);
    let view = l.view(room);
    buf.set_string(field.x, field.y, "/ ", theme.muted());
    let at = field.x.saturating_add(2);
    buf.set_stringn(at, field.y, &view.shown, usize::from(room), st);
    if view.shown.chars().count() == l.text().chars().count() {
        crate::line_input::paint_selection(l, 0, at, field.y, field.right(), theme, buf);
    }
    hits.text_field(field);
    let focused = sheet.cx.show_focus && sheet.f.panes.focus() == LIST;
    focused.then(|| {
        Position::new(
            at.saturating_add(view.caret)
                .min(field.right().saturating_sub(1)),
            field.y,
        )
    })
}

/// `2 not real  show`.
fn draw_rest(sheet: Sheet<'_>, row: Rect, buf: &mut Buffer, hits: &mut HitMap) {
    let theme = sheet.cx.theme;
    let Some(n) = sheet.tree.get(rest_id(sheet.on_bar)) else {
        return;
    };
    let count = n.value.as_ref().map_or("", |v| v.text.as_str());
    let lead = format!(" {count} not real  ");
    let word = if sheet.f.show_rejected {
        "hide"
    } else {
        "show"
    };
    let w = cells(&lead).saturating_add(4).min(row.width);
    Line::from(vec![
        Span::styled(lead, theme.muted()),
        Span::styled(word, Style::default().fg(theme.text)),
    ])
    .render(row, buf);
    place(hits, sheet, n, Rect { width: w, ..row });
}

/// The headings and rows in `area`, after what a filter leaves.
fn draw_list(sheet: Sheet<'_>, mut area: Rect, buf: &mut Buffer, hits: &mut HitMap) {
    let f = sheet.f;
    let theme = sheet.cx.theme;
    let base = region_id(sheet.on_bar);
    if f.filter.is_active() && area.height > 2 {
        let text = filtered_text(f);
        let x = area.x.saturating_add(1);
        buf.set_stringn(x, area.y, &text, usize::from(area.width), theme.muted());
        let at = x.saturating_add(cells(&text)).saturating_add(2);
        if let Some(n) = sheet.tree.get(base.child(&slot("clear"))) {
            let r = Rect::new(at, area.y, 5, 1).intersection(area);
            if r.width == 5 {
                buf.set_string(at, area.y, "clear", Style::default().fg(theme.text));
                place(hits, sheet, n, r);
            }
        }
        area.y += 1;
        area.height -= 1;
    }
    hits.note(
        ToolId::Findings.tab(),
        SLOT_LIST_ROWS,
        LayoutNote::Area(area),
    );
    let rid = base.child(&slot("rows"));
    let Some(list) = sheet.tree.get(rid) else {
        return;
    };
    hits.place_node(
        area,
        list.id,
        Part::Body,
        Some(HitTarget::Pane {
            tool: ToolId::Findings.tab(),
            pane: LIST,
        }),
    );
    let nav = sheet.actions.all_of_kind(list, ActionKind::Navigation);
    if let [down, up] = nav.as_slice() {
        hits.wheel_node(list.id, (*up).clone(), (*down).clone());
    }
    if empty_text(f).is_some() {
        draw_empty(sheet, area, buf);
        return;
    }
    let height = usize::from(area.height);
    let lines = f.lines_in(height);
    let top = f.top.min(lines.last_top(height));
    let fit = lines.fit(height);
    for i in 0..fit {
        let line = top.saturating_add(i);
        if line >= lines.len() {
            break;
        }
        let row = Rect {
            y: area.y.saturating_add(u16::try_from(i).unwrap_or(u16::MAX)),
            height: 1,
            ..area
        };
        match lines.at(line) {
            ListLine::Blank => {}
            ListLine::Head(g) => {
                if let Some(g) = lines.groups.get(g) {
                    draw_head(sheet, g, row, buf);
                }
            }
            ListLine::Row(r) => draw_row(sheet, r, row, rid, buf, hits),
        }
    }
    let below = lines.len().saturating_sub(top.saturating_add(fit));
    if below > 0 && fit < height {
        let text = format!(
            "{below} more row{} below",
            if below == 1 { "" } else { "s" }
        );
        buf.set_stringn(
            area.x.saturating_add(3),
            area.bottom().saturating_sub(1),
            crate::ui::ellipsize(&text, area.width.saturating_sub(3)),
            usize::from(area.width.saturating_sub(3)),
            theme.muted(),
        );
    }
}

/// Why there are no rows. On the left bar the page says the rest.
fn draw_empty(sheet: Sheet<'_>, area: Rect, buf: &mut Buffer) {
    let f = sheet.f;
    let theme = sheet.cx.theme;
    if sheet.on_bar && none_listed(f) && !f.filter.is_active() {
        return;
    }
    let mut lines: Vec<Filled> = vec![empty_text(f).unwrap_or_default().into()];
    if f.filter.is_active() {
        lines.push(fill_marked(
            "{findings.filter.clear} clears",
            &[Context::List, Context::FindingList, Context::Findings],
            &sheet.cx.labels,
            &sheet.cx.values,
        ));
    } else if empty_text(f) == Some("No findings yet") {
        lines.push("Right-click a request › Create finding".into());
        lines.push(fill_marked(
            "{findings.new} starts a blank one",
            &[Context::List, Context::FindingList, Context::Findings],
            &sheet.cx.labels,
            &sheet.cx.values,
        ));
    }
    for (i, l) in lines.iter().enumerate() {
        let y = area
            .y
            .saturating_add(1)
            .saturating_add(u16::try_from(i).unwrap_or(u16::MAX));
        if y >= area.bottom() {
            break;
        }
        let st = if i == 0 {
            Style::default().fg(theme.text)
        } else {
            theme.muted()
        };
        buf.set_stringn(
            area.x.saturating_add(1),
            y,
            crate::ui::ellipsize(&l.text, area.width.saturating_sub(1)),
            usize::from(area.width.saturating_sub(1)),
            st,
        );
    }
}

fn draw_head(sheet: Sheet<'_>, g: &Group, row: Rect, buf: &mut Buffer) {
    let theme = sheet.cx.theme;
    let right = row.right().saturating_sub(1);
    let count = format!("{:>3}", g.count);
    let mut x = put_right(buf, row.x, right, row.y, &count, theme.muted());
    if g.new > 0 {
        let st = Style::default().fg(theme.warn).add_modifier(Modifier::BOLD);
        let new = format!("{} {} · ", g.new, new_word!(lower));
        x = put_right(buf, row.x, x, row.y, &new, st);
    }
    buf.set_stringn(
        row.x.saturating_add(1),
        row.y,
        g.severity.label(),
        usize::from(x.saturating_sub(row.x).saturating_sub(2)),
        severity_style(g.severity, theme).add_modifier(Modifier::BOLD),
    );
}

/// The state word at a row's end: the sign of a decision, not a colour
/// alone.
fn state_mark(s: Status) -> &'static str {
    match s {
        Status::Draft => new_word!(lower),
        Status::Confirmed => "✓",
        Status::FalsePositive => "✗",
        Status::Fixed => "fixed",
        Status::Retest => "retest",
    }
}

fn draw_row(
    sheet: Sheet<'_>,
    i: usize,
    row: Rect,
    list: NodeId,
    buf: &mut Buffer,
    hits: &mut HitMap,
) {
    let f = sheet.f;
    let theme = sheet.cx.theme;
    let press = HitTarget::Row {
        tool: ToolId::Findings.tab(),
        pane: LIST,
        row: i as u64,
    };
    let Some(r) = f.row_at(i) else {
        buf.set_stringn(
            row.x.saturating_add(3),
            row.y,
            "…",
            usize::from(row.width.saturating_sub(3)),
            theme.muted(),
        );
        hits.push(row, press);
        return;
    };
    let selected = f.selected == Some(i);
    let base = if selected {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    if selected {
        buf.set_style(row, base);
        let keys = sheet.cx.show_focus && f.panes.focus() == LIST && f.transfer.is_none();
        let mark = if keys {
            theme.tint(base, theme.accent, true)
        } else {
            theme.tint(base, theme.text_muted, true)
        };
        buf.set_string(row.x, row.y, "▸", mark);
    }
    let right = row.right().saturating_sub(1);
    let new = r.status == Status::Draft;
    let state = match r.status {
        Status::Draft => theme
            .tint(base, theme.warn, selected)
            .add_modifier(Modifier::BOLD),
        Status::Confirmed => theme.tint(base, theme.ok, selected),
        _ => theme.tint(base, theme.text_muted, selected),
    };
    put_right(buf, row.x, right, row.y, state_mark(r.status), state);
    // On a narrow bar the marks take only the cells this row's own need.
    let narrow = row.width < ALIGNED;
    let state_w = if narrow {
        cells(state_mark(r.status))
    } else {
        STATE
    };
    let places_end = right.saturating_sub(state_w).saturating_sub(1);
    if r.exchange_count > 1 {
        let n = if r.exchange_count > 999 {
            "999+×".to_owned()
        } else {
            format!("{}×", r.exchange_count)
        };
        let st = theme.tint(base, theme.text_muted, selected);
        put_right(buf, row.x, places_end, row.y, &n, st);
    }
    let x = row.x.saturating_add(3);
    let places_w = if narrow && r.exchange_count <= 1 {
        0
    } else {
        PLACES + 1
    };
    let room = places_end.saturating_sub(places_w).saturating_sub(x);
    let title = if new {
        base.add_modifier(Modifier::BOLD)
    } else {
        base
    };
    buf.set_string(x, row.y, super::page::fit_line(&r.title, room), title);
    let id: FindingId = r.id;
    hits.place_node(
        row,
        list.child(&NodeKey::Finding(id)),
        Part::Body,
        Some(press),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn tally(severity: Severity, status: Status, count: u64) -> FindingTally {
        FindingTally {
            severity,
            status,
            count,
        }
    }

    #[test]
    fn severities_head_their_rows() {
        let t = [
            tally(Severity::High, Status::Draft, 1),
            tally(Severity::High, Status::Confirmed, 1),
            tally(Severity::Low, Status::FalsePositive, 4),
            tally(Severity::Low, Status::Fixed, 2),
        ];
        let l = Lines::new(&t, &[Status::FalsePositive], false, 4, 10);
        let all: Vec<ListLine> = (0..l.len()).map(|i| l.at(i)).collect();
        assert_eq!(
            all,
            [
                ListLine::Head(0),
                ListLine::Row(0),
                ListLine::Row(1),
                ListLine::Head(1),
                ListLine::Row(2),
                ListLine::Row(3),
            ]
        );
        assert_eq!(
            l.groups.first().map(group_text).as_deref(),
            Some("1 new · 2")
        );
        assert_eq!(l.groups.last().map(group_text).as_deref(), Some("2"));
        // A tall list sets them apart.
        let l = Lines::new(&t, &[Status::FalsePositive], false, 4, 60);
        assert_eq!(l.at(3), ListLine::Blank);
        assert_eq!(l.at(4), ListLine::Head(1));
        assert_eq!(l.len(), 7);
        // Least severe first.
        let l = Lines::new(&t, &[], true, 8, 10);
        assert_eq!(l.groups.first().map(|g| g.severity), Some(Severity::Low));
    }

    #[test]
    fn without_counts_the_rows_stand_alone() {
        let l = Lines::new(&[], &[], false, 3, 10);
        assert_eq!((l.len(), l.at(2), l.line_of(2)), (3, ListLine::Row(2), 2));
        assert_eq!(Lines::default().len(), 0);
        assert_eq!(Lines::default().row_from(0), 0);
    }

    #[test]
    fn a_first_row_brings_its_heading_into_view() {
        let t = [
            tally(Severity::High, Status::Draft, 5),
            tally(Severity::Low, Status::Draft, 5),
        ];
        let l = Lines::new(&t, &[], false, 10, 5);
        assert_eq!(l.follow(9, 5, 5), 6, "the heading above row 5");
        assert_eq!(l.follow(0, 9, 5), l.last_top(5), "the end");
        assert_eq!(l.follow(3, 0, 5), 0);
    }

    proptest! {
        /// Every row has one line, and that line shows it.
        #[test]
        fn lines_and_rows_agree(
            counts in prop::collection::vec((0usize..6, 0usize..5, 0u64..40), 0..12),
            height in 0usize..60,
            turned: bool,
        ) {
            let t: Vec<FindingTally> = counts
                .iter()
                .filter(|(_, _, n)| *n > 0)
                .map(|(s, st, n)| tally(Severity::ALL[*s], Status::ALL[*st], *n))
                .collect();
            let rows = usize::try_from(t.iter().map(|t| t.count).sum::<u64>()).unwrap_or(0);
            let l = Lines::new(&t, &[], turned, rows, height);
            for r in 0..rows {
                prop_assert_eq!(l.at(l.line_of(r)), ListLine::Row(r));
                let top = l.follow(0, r, height);
                prop_assert!(l.line_of(r) >= top);
                prop_assert!(l.line_of(r) < top + l.fit(height).max(1));
            }
            let shown = (0..l.len())
                .filter(|i| matches!(l.at(*i), ListLine::Row(_)))
                .count();
            prop_assert_eq!(shown, rows);
        }
    }
}
