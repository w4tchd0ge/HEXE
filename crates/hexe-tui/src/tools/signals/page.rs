//! The list of tokens (`docs/ux/signals.md` §3): the view's page on the
//! left bar, and the same rows above the panes where no bar is drawn.
//!
//! ```text
//!  ← Places
//!
//!  / filter
//!  5 hit · 2 waiting
//!
//!  Hits
//! ▸ HTTP DNS  203.0.113.7    22:23:32
//!     ssrf1 · POST /api/import
//!  Waiting
//!   csrf-x     POST /account/em…  35m
//!   Ritual 2   3 of 240 came back
//! ```
//!
//! Every row is a node of the tree with its press; the drawing reads the
//! rows in view from the snapshot.

use std::borrow::Cow;

use hexe_core::signals::{Card, Token};
use hexe_core::tree::{
    ActionKind, ActionName, BarEdge, ContextName, Count, NodeAction, NodeId, NodeKey, NodeSpec,
    NodeState, Role, SlotPos, TreeText,
};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget as _;

use super::actions::SignalsCmd;
use super::text::{self, RowText};
use super::{Row, Signals, LIST_CHAIN, PAGE, SLOT_RAIL};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::line_input::LineInput;
use crate::shell::bars::{def, EntryDef};
use crate::theme::Theme;
use crate::tools::proxy::columns;
use crate::tools::{RenderCx, ToolId};
use crate::tree::{Node, Tree};
use crate::ui::roles::bar::{BarItem, Form, Size};
use crate::ui::roles::{Actions, Part};

/// `← Places`.
const PLACES: &str = "signals-places";
/// The filter, the count and the list (one entry: they read as a block).
const TOKENS: &str = "signals-tokens";

/// The page's entries on the left bar.
pub(crate) const ENTRIES: [EntryDef; 2] = [
    def(PLACES, BarEdge::Left, SlotPos::Start, 10),
    def(TOKENS, BarEdge::Left, SlotPos::Mid, 10),
];

/// Cells the page asks of the left bar: a kind pair, an IPv4 address and a
/// time in one row.
pub(crate) const WIDTH: u16 = 36;
/// Longest filter text.
const MAX_FILTER: usize = 200;

/// The list's state.
#[derive(Debug)]
pub(super) struct Page {
    /// `← Places` was pressed: the bar shows the places.
    pub places: bool,
    /// The list has the keys.
    pub focused: bool,
    /// The filter has them.
    pub typing: bool,
    /// The filter's text.
    pub filter: LineInput,
    /// Rows the list had in the last frame.
    pub height: u16,
    /// It was drawn on the left bar.
    pub on_rail: bool,
    /// The first line shown, of [`lines`].
    top: usize,
    /// The first line shown of a sighting's text.
    pub sighting_top: u16,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            places: false,
            focused: true,
            typing: false,
            filter: LineInput::capped(MAX_FILTER),
            height: 0,
            on_rail: false,
            top: 0,
            sighting_top: 0,
        }
    }
}

/// The heading of the tokens that came back.
const HITS: &str = "Hits";
/// What stands at its end, over their times.
const UTC_HEAD: &str = "UTC ";

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ln {
    Blank,
    Head(&'static str),
    /// Line `1` or `2` of row `i`.
    Token(usize, u8),
    /// Attack `i` of the snapshot, folded.
    Attack(usize),
    Note(String),
}

/// The list's lines: two a hit under headings on the bar, one a token
/// above the panes.
fn lines(t: &Signals, rail: bool) -> Vec<Ln> {
    let hits = t.rows.iter().filter(|r| matches!(r, Row::Hit(_))).count();
    let mut out = Vec::with_capacity(t.rows.len() * 2 + 8);
    let attacks: Vec<usize> = if t.filtering() {
        Vec::new()
    } else {
        (0..t.snap.attacks.len()).collect()
    };
    if rail && hits > 0 {
        out.push(Ln::Head(HITS));
    }
    for i in 0..hits {
        out.push(Ln::Token(i, 1));
        if rail {
            out.push(Ln::Token(i, 2));
        }
    }
    if rail && (t.rows.len() > hits || !attacks.is_empty()) {
        if hits > 0 {
            out.push(Ln::Blank);
        }
        out.push(Ln::Head("Waiting"));
    }
    out.extend((hits..t.rows.len()).map(|i| Ln::Token(i, 1)));
    out.extend(attacks.into_iter().map(Ln::Attack));
    let notes = text::notes(t);
    if rail && !notes.is_empty() && !out.is_empty() {
        out.push(Ln::Blank);
    }
    out.extend(notes.into_iter().map(Ln::Note));
    out
}

/// Rows the list takes above the panes of an area `height` rows high.
pub(super) fn rows_above(t: &Signals, height: u16) -> u16 {
    let want = u16::try_from(lines(t, false).len()).unwrap_or(u16::MAX);
    want.clamp(1, (height / 3).max(3))
}

impl Page {
    fn max_top(&self, len: usize) -> usize {
        len.saturating_sub(usize::from(self.height))
    }

    /// Scrolls the selected row into view.
    pub fn follow(&mut self, t: &Signals) {
        let lines = lines(t, self.on_rail);
        let rows = usize::from(self.height);
        if let Some(sel) = t.selected_row() {
            let of = |l: &Ln| matches!(l, Ln::Token(i, _) if *i == sel);
            let first = lines.iter().position(of);
            let last = lines.iter().rposition(of);
            if let (Some(first), Some(last)) = (first, last) {
                // The first row brings its heading.
                let from = if first == 1 { 0 } else { first };
                if from < self.top {
                    self.top = from;
                } else if rows > 0 && last >= self.top + rows {
                    self.top = last + 1 - rows;
                }
            }
        }
        self.top = self.top.min(self.max_top(lines.len()));
    }

    /// Scrolls by `delta` lines (the wheel); the selection stays.
    pub fn scroll_by(&mut self, t: &Signals, delta: i32) {
        let max = self.max_top(lines(t, self.on_rail).len());
        let by = usize::try_from(delta.unsigned_abs()).unwrap_or(usize::MAX);
        self.top = if delta < 0 {
            self.top.saturating_sub(by)
        } else {
            self.top.saturating_add(by).min(max)
        };
    }
}

// ---- the tree ---------------------------------------------------------------

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn ctx(c: Context) -> ContextName {
    ContextName::new(c.name())
}

/// The node action for `action` on node `id`, recorded in `resolve`.
pub(super) fn act(
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
    id: NodeId,
    action: Action,
    kind: ActionKind,
) -> NodeAction {
    let name = action.id();
    let a =
        NodeAction::new(name, action.title(), kind).agent(crate::shell::tree::exposure(&action));
    resolve.push((id, ActionName::new(name), action));
    a
}

/// A token's node key: its id, and a hit burst's first interaction.
fn row_key(card: &Card) -> NodeKey {
    let id = match &card.key.token {
        Token::Payload(p) => p.as_str(),
        Token::Canary(c) => c.as_str(),
    };
    NodeKey::Slot(Cow::Owned(format!("{id}-{}", card.key.first)))
}

/// The groups that give the list its contexts, outermost first; the lens
/// (or the bar's entry) has the last of [`LIST_CHAIN`], the list the first.
fn groups() -> impl DoubleEndedIterator<Item = Context> {
    let inner = LIST_CHAIN.len().saturating_sub(1);
    LIST_CHAIN.into_iter().take(inner).skip(1).rev()
}

/// The list's node id under `parent`.
pub(super) fn list_id(parent: NodeId) -> NodeId {
    groups()
        .fold(parent, |id, c| id.child(&NodeKey::Slot(c.name().into())))
        .child(&slot("tokens"))
}

/// The list under `parent`; `keys`: it is where the focus is.
pub(super) fn list_node(
    t: &Signals,
    parent: NodeId,
    rail: bool,
    keys: bool,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    let lid = list_id(parent);
    let sel = t.selected_row();
    let lines = lines(t, rail);
    let rows = usize::from(t.page.height).max(20);
    let mut list = NodeSpec::new(slot("tokens"), Role::List, TreeText::hexe("Tokens"))
        .context(ctx(Context::List));
    let mut first_shown = None;
    let mut row_focused = false;
    for (n, line) in lines.iter().enumerate() {
        let shown = (t.page.top..t.page.top.saturating_add(rows)).contains(&n);
        match line {
            // The rows in view, and the selected one wherever it is.
            Ln::Token(i, 1) if shown || sel == Some(*i) => {
                let Some(card) = t.rows.get(*i).and_then(|r| t.card_of(*r)) else {
                    continue;
                };
                let Some(r) = t.rows.get(*i).and_then(|r| text::row(t, *r)) else {
                    continue;
                };
                if shown {
                    first_shown.get_or_insert(*i);
                }
                let key = row_key(card);
                let id = lid.child(&key);
                // A caller may choose the custom data, and so the name.
                let mut item = NodeSpec::new(key, Role::ListItem, TreeText::target(r.name.clone()))
                    .value(if r.kinds.is_empty() {
                        TreeText::hexe(format!("waiting {}", r.time))
                    } else {
                        TreeText::hexe(format!("{} {} {}", r.kinds, r.who, r.time))
                    })
                    .description(TreeText::target(text::request_host(card)))
                    .action(act(
                        resolve,
                        id,
                        Action::Signals(SignalsCmd::Pick(*i)),
                        ActionKind::Primary,
                    ));
                if sel == Some(*i) {
                    let mut state = NodeState::SELECTED;
                    if keys {
                        state |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                        row_focused = true;
                    }
                    item = item.state(state);
                }
                list = list.child(item);
            }
            Ln::Attack(i) if shown => {
                if let Some(a) = t.snap.attacks.get(*i) {
                    list = list.child(
                        NodeSpec::new(
                            NodeKey::Slot(Cow::Owned(format!("attack-{i}"))),
                            Role::Status,
                            TreeText::hexe(columns::clean(&a.name)),
                        )
                        .value(TreeText::hexe(format!("{} of {} hit", a.hit, a.total))),
                    );
                }
            }
            Ln::Note(note) if shown => {
                list = list.child(
                    NodeSpec::new(
                        NodeKey::Slot(Cow::Owned(format!("note-{n}"))),
                        Role::Status,
                        TreeText::hexe("Note"),
                    )
                    .value(TreeText::hexe(note.clone())),
                );
            }
            _ => {}
        }
    }
    let mut state = NodeState::FOCUSABLE;
    if keys && !row_focused {
        state |= NodeState::FOCUSED;
    }
    let mut node = list.state(state).count(Count {
        total: t.rows.len() as u64,
        first_shown: first_shown.unwrap_or(0) as u64,
    });
    for c in groups().rev() {
        node = NodeSpec::new(
            NodeKey::Slot(c.name().into()),
            Role::Group,
            TreeText::hexe("Tokens"),
        )
        .context(ctx(c))
        .child(node);
    }
    node
}

/// The filter's node under `parent`.
pub(super) fn filter_node(
    t: &Signals,
    parent: NodeId,
    keys: bool,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    let id = parent.child(&slot("filter"));
    let mut state = NodeState::FOCUSABLE;
    let mut node = NodeSpec::new(slot("filter"), Role::TextInput, TreeText::hexe("Filter"))
        .value(TreeText::hexe(t.page.filter.text().to_owned()))
        .action(act(
            resolve,
            id,
            Action::Signals(SignalsCmd::Search),
            ActionKind::Primary,
        ));
    if keys {
        state |= NodeState::FOCUSED;
        node = node.context(ctx(Context::TextInput));
    }
    node.state(state)
}

/// The left bar's entry `id` as a node, its actions resolved.
pub(crate) fn entry(
    t: &Signals,
    id: &str,
    at: NodeId,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> Option<NodeSpec> {
    // Until the page was drawn here, the list above the panes has the focus.
    let keys = t.page.on_rail && t.on_page() && t.field.is_none();
    match id {
        PLACES => Some(
            NodeSpec::new(slot(PLACES), Role::Button, TreeText::hexe("Places")).action(act(
                resolve,
                at,
                Action::Signals(SignalsCmd::Places),
                ActionKind::Primary,
            )),
        ),
        TOKENS => Some(
            NodeSpec::new(slot(TOKENS), Role::Region, TreeText::hexe("Signals list"))
                .context(ctx(Context::Oracle))
                .child(filter_node(t, at, keys && t.page.typing, resolve))
                .child(
                    NodeSpec::new(slot("count"), Role::Status, TreeText::hexe("Listed"))
                        .value(TreeText::hexe(text::count(t))),
                )
                .child(list_node(t, at, true, keys && !t.page.typing, resolve)),
        ),
        _ => None,
    }
}

// ---- drawing ----------------------------------------------------------------

/// `left` cut to fit before `right`, which stands flush right in `width`.
fn two_ends(left: Vec<Span<'static>>, right: Span<'static>, width: u16) -> Line<'static> {
    let rw = right.width();
    let room = usize::from(width).saturating_sub(rw + 1);
    let mut used = 0usize;
    let mut spans = Vec::with_capacity(left.len() + 2);
    for sp in left {
        let left_room = room.saturating_sub(used);
        if left_room == 0 {
            break;
        }
        let text = columns::fit(&sp.content, u16::try_from(left_room).unwrap_or(u16::MAX));
        used += columns::cells(&text);
        spans.push(Span::styled(text, sp.style));
    }
    let pad = usize::from(width).saturating_sub(used + rw);
    let bg = right
        .style
        .bg
        .map_or(Style::default(), |c| Style::default().bg(c));
    spans.push(Span::styled(" ".repeat(pad), bg));
    spans.push(right);
    Line::from(spans)
}

/// How the left bar's entry `id` draws.
pub(crate) fn item<'a>(
    t: &'a Signals,
    id: &str,
    node: &'a Node,
    view: &'a crate::dispatch::View,
    cx: &'a RenderCx<'a>,
) -> Option<BarItem<'a>> {
    let form = match id {
        PLACES => Form::draw(Size::Rows(1), 0, move |rect, buf, hits| {
            Line::from(vec![
                Span::styled(" ← ", cx.theme.accented()),
                Span::styled("Places", Style::default().fg(cx.theme.text)),
            ])
            .render(rect, buf);
            place(hits, node, view.actions(), rect);
        }),
        TOKENS => Form::draw(Size::Fill { min: 6 }, 0, move |rect, buf, hits| {
            draw_page(t, node, view.tree(), view.actions(), rect, buf, hits, cx);
        }),
        _ => return None,
    };
    Some(BarItem {
        id: node.id,
        forms: vec![form],
    })
}

fn place(hits: &mut HitMap, n: &Node, actions: Actions<'_>, rect: Rect) {
    let press = crate::dispatch::gesture(n, actions, false).or_else(|| {
        actions
            .of_kind(n, ActionKind::Primary)
            .map(|a| HitTarget::Button(Box::new(a.clone())))
    });
    hits.place_node(rect, n.id, Part::Body, press);
}

#[allow(clippy::too_many_arguments)] // tree, table, buffer, hit map
fn draw_page(
    t: &Signals,
    entry: &Node,
    tree: &Tree,
    actions: Actions<'_>,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let row = |n: u16| Rect {
        y: area.y.saturating_add(n),
        height: u16::from(n < area.height),
        ..area
    };
    if let Some(n) = tree.get(entry.id.child(&slot("filter"))) {
        let r = row(0);
        let lead = Span::styled(" / ", theme.muted());
        let room = r.width.saturating_sub(4).max(1);
        if t.page.typing || !t.page.filter.text().is_empty() {
            let base = Style::default()
                .fg(theme.text)
                .add_modifier(Modifier::UNDERLINED);
            let (spans, caret) = crate::line_input::spans(&t.page.filter, room, base, theme);
            let mut all = vec![lead];
            all.extend(spans);
            Line::from(all).render(r, buf);
            if n.state.contains(NodeState::FOCUSED) && cx.show_focus && !r.is_empty() {
                let x = r.x.saturating_add(3).saturating_add(caret);
                if x < r.right() {
                    hits.note(
                        crate::shell::rail::RAIL_NOTE,
                        crate::shell::rail::CARET_SLOT,
                        LayoutNote::Area(Rect::new(x, r.y, 1, 1)),
                    );
                }
            }
        } else {
            Line::from(vec![lead, Span::styled("filter", theme.muted())]).render(r, buf);
        }
        place(hits, n, actions, r);
    }
    if let Some(n) = tree.get(entry.id.child(&slot("count"))) {
        let text = n.value.as_ref().map_or("", |v| v.text.as_str());
        let text = columns::fit(text, area.width.saturating_sub(2));
        Line::from(Span::styled(format!(" {text}"), theme.muted())).render(row(1), buf);
        hits.place_node(row(1), n.id, Part::Body, None);
    }
    let list = Rect {
        y: area.y.saturating_add(3),
        height: area.height.saturating_sub(3),
        ..area
    };
    hits.note(ToolId::Oast.tab(), SLOT_RAIL, LayoutNote::Area(list));
    draw_list(t, tree, entry.id, true, list, buf, hits, cx);
}

/// Draws the list's lines in view and places each token's row.
#[allow(clippy::too_many_arguments)] // tree, buffer, hit map
pub(super) fn draw_list(
    t: &Signals,
    tree: &Tree,
    parent: NodeId,
    rail: bool,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let lid = list_id(parent);
    if area.is_empty() || tree.get(lid).is_none() {
        return;
    }
    let theme = cx.theme;
    let tool = ToolId::Oast.tab();
    hits.place_node(
        area,
        lid,
        Part::Body,
        Some(HitTarget::Pane { tool, pane: PAGE }),
    );
    let lines = lines(t, rail);
    let fit = usize::from(area.height);
    let top = t.page.top.min(lines.len().saturating_sub(fit));
    let sel = t.selected_row();
    let keys = cx.show_focus && t.on_page() && !t.page.typing && t.field.is_none();
    for (y, line) in (area.y..area.bottom()).zip(lines.iter().skip(top)) {
        let r = Rect {
            y,
            height: 1,
            ..area
        };
        let w = r.width;
        match line {
            Ln::Blank => {}
            Ln::Head(h) => {
                let st = theme.muted().add_modifier(Modifier::BOLD);
                let head = vec![Span::styled(format!(" {h}"), st)];
                // Over the times of the hits; the others show an age.
                let unit = if *h == HITS { UTC_HEAD } else { "" };
                two_ends(head, Span::styled(unit, theme.muted()), w).render(r, buf);
            }
            Ln::Note(n) => {
                let n = columns::fit(n, w.saturating_sub(3));
                Line::from(Span::styled(format!("  {n}"), theme.muted())).render(r, buf);
            }
            Ln::Attack(i) => {
                if let Some(a) = t.snap.attacks.get(*i) {
                    let left = vec![
                        Span::raw("  "),
                        Span::styled(columns::clean(&a.name), Style::default().fg(theme.text)),
                    ];
                    let n = Span::styled(format!("{} of {} hit ", a.hit, a.total), theme.muted());
                    two_ends(left, n, w).render(r, buf);
                }
            }
            Ln::Token(i, n) => {
                let Some(row) = t.rows.get(*i).copied() else {
                    continue;
                };
                let (Some(card), Some(texts)) = (t.card_of(row), text::row(t, row)) else {
                    continue;
                };
                let look = Look {
                    selected: sel == Some(*i),
                    keys,
                    theme,
                };
                let line = match (rail, row, n) {
                    (true, Row::Hit(_), 1) => look.hit_top(texts, w),
                    (true, Row::Hit(_), _) => look.hit_under(texts, w),
                    (true, Row::Wait(_), _) => look.waiting(texts, w),
                    (false, ..) => look.wide(texts, w),
                };
                line.render(r, buf);
                let press = HitTarget::Row {
                    tool,
                    pane: PAGE,
                    row: u64::try_from(*i).unwrap_or(u64::MAX),
                };
                hits.place_node(r, lid.child(&row_key(card)), Part::Body, Some(press));
                if look.selected && *n == 1 {
                    hits.name(r, crate::tutorial::anchor::Region::SelectedRow);
                }
            }
        }
    }
    let as64 = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    if let Some(th) =
        crate::ui::kit::scrollbar::thumb(area.height, as64(lines.len()), as64(fit), as64(top))
    {
        let x = area.right().saturating_sub(1);
        for k in th.pos..th.pos.saturating_add(th.len).min(area.height) {
            if let Some(cell) = buf.cell_mut((x, area.y + k)) {
                cell.set_symbol(theme.glyphs.glyph(crate::shell::glyphs::Glyph::ScrollThumb));
                cell.set_style(Style::default().fg(theme.text_muted));
            }
        }
    }
}

/// Cells of the time above the panes (`10-30 22:23 UTC`).
const TIME_CELLS: u16 = 16;

/// How a token's row is drawn.
#[derive(Clone, Copy)]
struct Look<'a> {
    selected: bool,
    /// The list has the keys.
    keys: bool,
    theme: &'a Theme,
}

impl Look<'_> {
    fn band(self) -> bool {
        self.selected && self.keys
    }

    fn base(self) -> Style {
        if self.band() {
            self.theme.selected()
        } else {
            Style::default().fg(self.theme.text)
        }
    }

    fn muted(self) -> Style {
        let c = if self.band() {
            self.theme.selection_fg
        } else {
            self.theme.text_muted
        };
        self.theme.tint(self.base(), c, self.band())
    }

    fn marker(self) -> Span<'static> {
        let c = if self.keys {
            self.theme.accent
        } else {
            self.theme.text_muted
        };
        Span::styled(
            if self.selected { "▸ " } else { "  " },
            self.theme.tint(self.base(), c, self.band()),
        )
    }

    /// `▸ HTTP DNS  203.0.113.7    22:23:32`; the heading says `UTC`.
    fn hit_top(self, r: RowText, w: u16) -> Line<'static> {
        let time = r.time.strip_suffix(text::UTC).unwrap_or(&r.time);
        two_ends(
            vec![
                self.marker(),
                Span::styled(r.kinds, self.base().add_modifier(Modifier::BOLD)),
                Span::styled(format!("  {}", r.who), self.base()),
            ],
            Span::styled(format!("{time} "), self.muted()),
            w,
        )
    }

    /// `    ssrf1 · POST /api/import`
    fn hit_under(self, r: RowText, w: u16) -> Line<'static> {
        two_ends(
            vec![
                Span::styled("    ", self.base()),
                Span::styled(r.name, self.base()),
                Span::styled(format!(" · {}", r.request), self.muted()),
            ],
            Span::styled(" ", self.muted()),
            w,
        )
    }

    /// `  csrf-x  POST /account/em… 35m`
    fn waiting(self, r: RowText, w: u16) -> Line<'static> {
        two_ends(
            vec![
                self.marker(),
                Span::styled(columns::pad(&r.name, (w / 3).max(8), false), self.base()),
                Span::styled(format!(" {}", r.request), self.muted()),
            ],
            Span::styled(format!("{} ", r.time), self.muted()),
            w,
        )
    }

    /// One row above the panes: the time, what came back (or the waiting
    /// token's name), and the request flush right.
    fn wide(self, r: RowText, w: u16) -> Line<'static> {
        let time = |s: String| Span::styled(columns::pad(&s, TIME_CELLS, false), self.muted());
        let bold = self.base().add_modifier(Modifier::BOLD);
        let (left, right) = if r.kinds.is_empty() {
            (
                vec![
                    self.marker(),
                    time(format!("wait {}", r.time)),
                    Span::styled(r.name, self.base()),
                ],
                r.request,
            )
        } else {
            (
                vec![
                    self.marker(),
                    time(r.time),
                    Span::styled(r.kinds, bold),
                    Span::styled(format!("  {}", r.who), self.base()),
                ],
                format!("{} · {}", r.name, r.request),
            )
        };
        let right = columns::fit(&right, w / 2);
        two_ends(left, Span::styled(format!("{right} "), self.muted()), w)
    }
}
