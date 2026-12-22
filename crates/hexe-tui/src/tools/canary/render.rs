//! Drawing the Canary tool (menu-layout §6.1) from its semantic tree (ST5,
//! [`super::tree`]). Pure: builds the frame's tree, draws every pane from
//! its nodes and places each click region (token rows, form chips, hit
//! rows, panes, the dialog's buttons) as its node.

use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use hexe_core::canary::CanaryHit;
use hexe_core::tree::{Count, NodeKey, NodeSpec, NodeState, Role, TreeText};

use super::tree::{Ids, Windows};
use super::{Canary, DETAIL, FORMS, HITS, LIST};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::theme::Theme;
use crate::tools::layout::{LayoutTree, LegacyForm, Node, SplitNode};
use crate::tools::lens_tree::Nodes;
use crate::tools::tab::TabId;
use crate::tools::{pane_block, Orientation, RenderCx, ToolView};
use crate::tree::Node as TreeNode;
use crate::ui::roles::message;
use crate::ui::roles::Part;

/// Width of the token list column when side by side.
const LIST_WIDTH: u16 = 30;

/// Layout note: the token rows' area (UA1, CANARY-01).
pub(super) const SLOT_LIST: usize = 0;
/// Layout note: the hit rows' area.
pub(super) const SLOT_HITS: usize = 1;
/// Layout-note slot: the detail viewer's geometry (scroll-into-view).
pub(super) const SLOT_DETAIL: usize = 2;

/// The first of `len` rows drawn in `rows` rows from the tool's `top`:
/// clamped so the window never runs past the last row.
pub(super) fn window_top(top: usize, len: usize, rows: u16) -> usize {
    top.min(len.saturating_sub(usize::from(rows)))
}

/// `↑ N above · ↓ N more` (short `↑N ↓N` when narrow) in the pane's
/// border while rows are off screen (CONV-14).
fn scroll_cue(top: usize, len: usize, rows: u16, rect: Rect, frame: &mut Frame, theme: &Theme) {
    let more = len.saturating_sub(top + usize::from(rows));
    if top == 0 && more == 0 {
        return;
    }
    let (mut full, mut short) = (Vec::new(), Vec::new());
    if top > 0 {
        full.push(format!("↑ {top} above"));
        short.push(format!("↑{top}"));
    }
    if more > 0 {
        full.push(format!("↓ {more} more"));
        short.push(format!("↓{more}"));
    }
    let full = full.join(" · ");
    // QA-2463: the room the rule actually gives as the buffer stands (the
    // title and any badge already drawn on it), not a guess from the pane's
    // width — the guess chose the full cue where the rule then cut it
    // mid-word (`↑ 1 a…`).
    let room = usize::from(crate::tools::border::rule_room(rect, frame.buffer_mut()));
    let text = if crate::tools::proxy::columns::cells(&full) <= room {
        full
    } else {
        short.join(" ")
    };
    let line = Line::from(Span::styled(text, theme.muted()));
    crate::tools::border::draw_line(&line, rect, frame.buffer_mut(), theme);
}

/// The token list beside the forms/hits column: [`LIST_WIDTH`] columns, or
/// 5 rows when stacked.
fn list_fit(_top: Rect, axis: Orientation) -> Vec<Constraint> {
    let first = if axis == Orientation::Rows {
        5
    } else {
        LIST_WIDTH
    };
    vec![Constraint::Length(first), Constraint::Min(0)]
}

/// The forms strip (4 rows) over the hits table.
fn forms_fit(_right: Rect, _axis: Orientation) -> Vec<Constraint> {
    vec![Constraint::Length(4), Constraint::Min(0)]
}

/// The Canary's layout tree (PL1): the list beside forms over hits, that row
/// over the detail viewer (62/38, resizable and turnable).
pub(super) fn layout() -> LayoutTree {
    let right = SplitNode::rows(vec![Node::pane(FORMS), Node::pane(HITS)])
        .fit(forms_fit)
        .fixed();
    let top = SplitNode::cols(vec![Node::pane(LIST), Node::split(right)])
        .fit(list_fit)
        .fixed();
    LayoutTree::new(Node::split(
        SplitNode::rows(vec![Node::split(top), Node::pane(DETAIL)]).pct(&[62, 38]),
    ))
    .with_ids(&["canaries", "forms", "hits", "detail"])
    .with_legacy(LegacyForm::Firsts)
}

/// Pane rectangles in order `[LIST, FORMS, HITS, DETAIL]` (the layout
/// tree's).
pub(super) fn pane_rects(tool: &Canary, area: Rect, geo: crate::shell::Geometry) -> Vec<Rect> {
    tool.panes().rects_in(area, geo)
}

/// The pane's drawn title: its region's value, else its label.
fn title(node: Option<&TreeNode>, fallback: &str) -> String {
    node.map_or_else(
        || fallback.to_owned(),
        |n| {
            n.value
                .as_ref()
                .map_or_else(|| n.label.text.clone(), |v| v.text.clone())
        },
    )
}

/// The hits table's column widths for the rows of the window `rows` of
/// `pane` (the hits pane's rect).
fn hit_cols(tool: &Canary, pane: Rect, theme: &Theme) -> (HitCols, usize, u16) {
    let inner = pane_block("", false, theme).inner(pane);
    if tool.dom() {
        let rows_h = inner.height.saturating_sub(u16::from(inner.height > 1));
        let top = window_top(tool.hits_top, tool.hit_rows(), rows_h);
        return (HitCols::new(&[], 0), top, rows_h);
    }
    let shown = tool.filtered_hits();
    let rows_h = inner.height.saturating_sub(u16::from(inner.height > 1));
    let bar = u16::from(crate::ui::kit::scrollbar::needed(
        shown.len() as u64,
        u64::from(rows_h),
    ));
    let c = HitCols::new(&shown, inner.width.saturating_sub(bar));
    (c, window_top(tool.hits_top, shown.len(), rows_h), rows_h)
}

/// Draws the whole tool: the frame's tree ([`super::tree::build`]) with
/// the windows this frame shows, then every pane from its nodes.
pub(super) fn render(
    tool: &Canary,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let geo = cx.theme.shell.geometry();
    let rects = pane_rects(tool, area, geo);
    let list_h = rects
        .get(LIST)
        .map_or(0, |r| pane_block("", false, cx.theme).inner(*r).height);
    let (cols, hits_first, hits_h) = rects.get(HITS).map_or((HitCols::new(&[], 0), 0, 0), |r| {
        hit_cols(tool, *r, cx.theme)
    });
    let windows = Windows {
        list: (
            window_top(tool.list_top, tool.canaries.len(), list_h),
            usize::from(list_h),
        ),
        hits: (hits_first, usize::from(hits_h)),
        time: cols.time > 0,
    };
    let built = super::tree::build(tool, windows, cx.show_focus);
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(built.spec);
    let nodes = Nodes::new(root, built.resolve);
    // Pane hits first, then the resize gutter, then the pane controls.
    for (pane, rect) in rects.iter().enumerate() {
        nodes.place_as(
            hits,
            *rect,
            Ids::pane(pane),
            HitTarget::Pane { tool: index, pane },
        );
    }
    let fitted = tool.panes().fit(area, geo);
    crate::tools::note_gutters(hits, index, area, &fitted.gutter_rects());
    let focus = tool.panes().focus();
    for (pane, rect) in rects.iter().enumerate() {
        let focused = cx.show_focus && pane == focus;
        if pane_empty(tool, pane) {
            let chain = super::pane_keys(pane);
            crate::tools::render_placeholder_pane(tool.panes(), pane, &chain, *rect, frame, cx);
            continue;
        }
        match pane {
            LIST => draw_list(&nodes, index, *rect, frame, hits, cx, focused),
            FORMS => draw_forms(&nodes, *rect, frame, hits, cx, focused),
            HITS if tool.dom() => draw_sightings(&nodes, index, *rect, frame, hits, cx, focused),
            HITS => draw_hits(&nodes, &cols, index, *rect, frame, hits, cx, focused),
            DETAIL if tool.dom() => draw_sighting(tool, &nodes, *rect, frame, hits, cx, focused),
            DETAIL => draw_detail(tool, &nodes, index, *rect, frame, hits, cx, focused),
            _ => {}
        }
    }
    // Lens: the `│` between the token list and the forms/hits column (every
    // side-by-side boundary).
    fitted.draw_separators(frame.buffer_mut(), cx.theme);
    draw_field(tool, &nodes, area, frame, hits, cx);
}

/// Whether pane `pane` has nothing but its empty state to show.
fn pane_empty(tool: &Canary, pane: usize) -> bool {
    match pane {
        LIST => tool.canaries.is_empty(),
        FORMS => tool.form_chips().is_empty(),
        // The browser DOM view says itself why it is empty (BX7).
        HITS => !tool.dom() && tool.filtered_hits().is_empty(),
        DETAIL if tool.dom() => tool.selected_sighting().is_none(),
        DETAIL => tool.detail_txn.is_none(),
        _ => true,
    }
}

fn draw_list(
    nodes: &Nodes,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let tree = nodes.tree();
    let title = title(tree.get(Ids::pane(LIST)), "Canaries");
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.note(index, SLOT_LIST, LayoutNote::Area(inner));
    let Some(list) = tree.get(Ids::list()) else {
        return;
    };
    let count = list.count.unwrap_or(Count {
        total: 0,
        first_shown: 0,
    });
    let (len, top) = (count.total as usize, count.first_shown as usize);
    scroll_cue(top, len, inner.height, rect, frame, theme);
    for (k, item) in tree.children(list).iter().enumerate() {
        let Ok(k16) = u16::try_from(k) else { break };
        if k16 >= inner.height {
            break;
        }
        let y = inner.y + k16;
        let selected = item.state.contains(NodeState::SELECTED);
        let state = item.description.as_ref().map_or("", |d| d.text.as_str());
        let active = state.split(" · ").next() == Some("active");
        let dot = if active { "●" } else { "○" };
        // BX7: `⇄` marks a canary paired with an Oracle payload.
        let paired = if state.ends_with(" · paired") {
            "⇄"
        } else {
            " "
        };
        let dot_style = if active {
            Style::default().fg(theme.ok)
        } else {
            theme.muted()
        };
        let base = if selected {
            theme.selected()
        } else {
            theme.base()
        };
        let label = item.value.as_ref().map_or("", |v| v.text.as_str());
        let line = Line::from(vec![
            Span::styled(format!(" {dot}{paired}"), dot_style.patch(base)),
            Span::styled(fit(&item.label.text, 16), base),
            Span::styled(
                format!(" {}", fit(label, 10)),
                theme.tint(base, theme.accent, selected),
            ),
        ]);
        let row = Rect::new(inner.x, y, inner.width, 1);
        frame.render_widget(Paragraph::new(line).style(base), row);
        nodes.place_as(
            hits,
            row,
            item.id,
            HitTarget::Row {
                tool: index,
                pane: LIST,
                row: (top + k) as u64,
            },
        );
    }
    // A3: the list's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane_left(
        inner,
        (index, LIST),
        len as u64,
        top as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

fn draw_forms(
    nodes: &Nodes,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let tree = nodes.tree();
    let Some(forms) = tree.get(Ids::pane(FORMS)) else {
        return;
    };
    let block = pane_block(&forms.label.text, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let mut x = inner.x;
    let mut y = inner.y;
    for chip in tree.children(forms) {
        let on = chip.state.contains(NodeState::SELECTED);
        let count = chip.value.as_ref().map_or("0", |v| v.text.as_str());
        let mark = if on { "x" } else { " " };
        let text = format!("[{mark}]{}·{count} ", chip.label.text);
        let w = u16::try_from(text.chars().count()).unwrap_or(u16::MAX);
        if x + w > inner.x + inner.width {
            x = inner.x;
            y += 1;
        }
        if y >= inner.y + inner.height {
            break;
        }
        let style = if on {
            theme.base().add_modifier(Modifier::BOLD)
        } else {
            theme.muted()
        };
        let r = Rect::new(x, y, w.min(inner.x + inner.width - x), 1);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), r);
        // Only the first nine forms have a toggle (and a digit chord); the
        // rest leave the press to the pane.
        if chip.actions.is_empty() {
            hits.place(r, chip.id, Part::Body);
        } else {
            nodes.place(hits, r, chip.id);
        }
        x += w;
    }
}

/// Hits table widths (UA2, CANARY-04): ` #id`, source, side and form are
/// sized to the rows shown (capped), the exchange (`METHOD host/path`)
/// takes the rest, the time the last [`HIT_TIME`] cells once the pane is
/// wide enough.
#[derive(Debug, Clone, Copy)]
struct HitCols {
    id: u16,
    source: u16,
    form: u16,
    exchange: u16,
    time: u16,
}

/// The side column: `resp `.
const HIT_SIDE: u16 = 5;
/// The time column: ` 05:01:01`.
const HIT_TIME: u16 = 9;
/// Narrowest pane that still shows the time (a 120-column screen's).
const HIT_TIME_FROM: u16 = 72;
/// The widest source (`Apprentice `) and form label columns.
const HIT_SOURCE_MAX: u16 = 11;
const HIT_FORM_MAX: u16 = 15;
/// Below this pane width the form column is capped tighter, so the
/// exchange keeps room.
const HIT_NARROW: u16 = 60;

impl HitCols {
    fn new(shown: &[&CanaryHit], width: u16) -> Self {
        use crate::tools::proxy::columns::cells;
        let w = |s: &str| u16::try_from(cells(s)).unwrap_or(u16::MAX);
        let id = shown
            .iter()
            .map(|h| w(&h.txn.0.to_string()))
            .max()
            .unwrap_or(1)
            .saturating_add(3);
        let source = shown
            .iter()
            .map(|h| w(&h.source.to_string()))
            .chain([w("Source")])
            .max()
            .unwrap_or(0)
            .saturating_add(1)
            .min(HIT_SOURCE_MAX);
        let form_max = if width < HIT_NARROW { 9 } else { HIT_FORM_MAX };
        let form = shown
            .iter()
            .map(|h| w(&h.form_label))
            .chain([w("Form")])
            .max()
            .unwrap_or(0)
            .saturating_add(1)
            .min(form_max);
        let time = if width >= HIT_TIME_FROM { HIT_TIME } else { 0 };
        let lead = id + source + HIT_SIDE + form + time;
        Self {
            id,
            source,
            form,
            exchange: width.saturating_sub(lead),
            time,
        }
    }

    /// Column `k`'s width and whether it is right-aligned (in [`HitCol::ALL`]
    /// order).
    fn of(&self, k: usize) -> (u16, bool) {
        match k {
            0 => (self.id, false),
            1 => (self.source, false),
            2 => (HIT_SIDE, false),
            3 => (self.form, false),
            4 => (self.exchange, false),
            _ => (self.time, true),
        }
    }
}

/// A hit-table column (roles-tables): the sort key and the heading, in
/// display order. Every column sorts; the default (Id, descending)
/// reproduces the order the table has always shown. `pub` as Oracle's
/// `Col` is: `CanaryCmd::SortBy` carries it into the crate-wide `Action`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HitCol {
    /// The transaction number (`#`).
    Id,
    /// The surface that produced the transaction.
    Source,
    /// Request or response.
    Side,
    /// The matching form's label.
    Form,
    /// Where the exchange went (method, host, path).
    Request,
    /// When the transaction was recorded.
    Time,
}

impl HitCol {
    /// Every column, in display order.
    pub(super) const ALL: [HitCol; 6] = [
        HitCol::Id,
        HitCol::Source,
        HitCol::Side,
        HitCol::Form,
        HitCol::Request,
        HitCol::Time,
    ];

    /// The column's key among the header's and cells' siblings.
    pub(super) const fn key(self) -> &'static str {
        match self {
            HitCol::Id => "id",
            HitCol::Source => "source",
            HitCol::Side => "side",
            HitCol::Form => "form",
            HitCol::Request => "request",
            HitCol::Time => "time",
        }
    }

    /// The column's heading.
    pub(super) const fn header(self) -> &'static str {
        match self {
            HitCol::Id => "#",
            HitCol::Source => "Source",
            HitCol::Side => "Side",
            HitCol::Form => "Form",
            HitCol::Request => "Request",
            HitCol::Time => "Time",
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_hits(
    nodes: &Nodes,
    c: &HitCols,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    focused: bool,
) {
    use crate::tools::proxy::columns::pad;
    let theme = cx.theme;
    let tree = nodes.tree();
    let title = title(tree.get(Ids::pane(HITS)), "Hits");
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let Some(table) = tree.get(Ids::table()) else {
        return;
    };
    let count = table.count.unwrap_or(Count {
        total: 0,
        first_shown: 0,
    });
    // The header names the visible columns (UA2, CANARY-04); the rows go
    // under. The table role draws it: the sorted column's arrow, and a
    // press on a heading sorts (again: reverses). The columns abut; the
    // id column's lead cell is the layout's lead, as its rows have.
    let header = crate::ui::roles::table::header(tree, table);
    if let (true, Some(h)) = (inner.height > 1, header) {
        use crate::ui::roles::table::{Align, ColumnLook, HeaderLayout};
        let looks: Vec<ColumnLook> = tree
            .children(h)
            .iter()
            .enumerate()
            .filter(|(_, n)| !n.state.contains(NodeState::HIDDEN))
            .map(|(k, _)| {
                let (w, right) = c.of(k);
                let w = if k == 0 { w.saturating_sub(1) } else { w };
                ColumnLook::new(w, if right { Align::Right } else { Align::Left })
            })
            .collect();
        let layout = HeaderLayout {
            lead: 1,
            gap: 0,
            columns: &looks,
        };
        crate::ui::roles::table::draw_header(
            tree,
            h,
            layout,
            &nodes.actions(),
            Rect::new(inner.x, inner.y, inner.width, 1),
            frame,
            hits,
            theme,
        );
    }
    let skip = u16::from(inner.height > 1);
    let rows = Rect::new(
        inner.x,
        inner.y + skip,
        inner.width,
        inner.height.saturating_sub(skip),
    );
    hits.note(index, SLOT_HITS, LayoutNote::Area(rows));
    let (len, top) = (count.total as usize, count.first_shown as usize);
    scroll_cue(top, len, rows.height, rect, frame, theme);
    for (k, row) in crate::ui::roles::table::rows(tree, table).enumerate() {
        let Ok(k16) = u16::try_from(k) else { break };
        if k16 >= rows.height {
            break;
        }
        let selected = row.state.contains(NodeState::SELECTED);
        let base = if selected {
            theme.selected()
        } else {
            theme.base()
        };
        let mut spans = Vec::new();
        for (k, cell) in tree.children(row).iter().enumerate() {
            if cell.state.contains(NodeState::HIDDEN) {
                continue;
            }
            let (w, right) = c.of(k);
            let value = cell.value.as_ref().map_or("", |v| v.text.as_str());
            let style = match k {
                1 => theme.tint(base, theme.info, selected),
                3 => theme.tint(base, theme.accent, selected),
                5 => theme.tint(base, theme.text_muted, selected),
                _ => base,
            };
            let value = if k == 0 {
                format!(" {value}")
            } else {
                value.to_owned()
            };
            spans.push(Span::styled(pad(&value, w, right), style));
        }
        let r = Rect::new(rows.x, rows.y + k16, rows.width, 1);
        frame.render_widget(Paragraph::new(Line::from(spans)).style(base), r);
        nodes.place_as(
            hits,
            r,
            row.id,
            HitTarget::Row {
                tool: index,
                pane: HITS,
                row: (top + k) as u64,
            },
        );
    }
    // A3: the list's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        rows,
        (index, HITS),
        len as u64,
        top as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// The sightings table's fixed widths (§10.6): when, the link, the count.
const SIGHT_WHEN: u16 = 11;
/// The widest `where` cell (`createContextualFragment` is cut).
const SIGHT_WHERE_MAX: u16 = 20;
const SIGHT_LINK: u16 = 5;
const SIGHT_COUNT: u16 = 5;

/// The hits pane in the browser DOM view (BX7, `docs/ux/hexglass.md`
/// §10.6), drawn from the tree's sightings table: the selected canary's
/// sightings, newest first. The page cell is page-reported (cleaned in
/// the tree) and cut here.
fn draw_sightings(
    nodes: &Nodes,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    focused: bool,
) {
    use crate::tools::proxy::columns::{fit, pad};
    let theme = cx.theme;
    let tree = nodes.tree();
    let title = title(tree.get(Ids::pane(HITS)), "Hits");
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let Some(table) = tree.get(Ids::table()) else {
        return;
    };
    let count = table.count.unwrap_or(Count {
        total: 0,
        first_shown: 0,
    });
    let (len, top) = (count.total as usize, count.first_shown as usize);
    if len == 0 {
        let lines = vec![
            Line::from(Span::styled("No sightings yet", theme.base())),
            Line::from(Span::styled(
                "In-scope pages in HEXE's browser are watched by default",
                theme.muted(),
            )),
        ];
        frame.render_widget(
            Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false }),
            inner,
        );
        hits.note(index, SLOT_HITS, LayoutNote::Area(Rect::default()));
        return;
    }
    let rows_nodes: Vec<&TreeNode> = crate::ui::roles::table::rows(tree, table).collect();
    let cell = |row: &TreeNode, k: usize| -> String {
        tree.children(row)
            .get(k)
            .and_then(|c| c.value.as_ref())
            .map_or_else(String::new, |v| v.text.clone())
    };
    let bar = u16::from(crate::ui::kit::scrollbar::needed(
        len as u64,
        u64::from(inner.height.saturating_sub(1)),
    ));
    let width = inner.width.saturating_sub(bar);
    // The `where` column is as wide as the longest shown (capped).
    let where_w = rows_nodes
        .iter()
        .map(|r| u16::try_from(cell(r, 1).chars().count()).unwrap_or(u16::MAX))
        .chain([5])
        .max()
        .unwrap_or(5)
        .saturating_add(1)
        .min(SIGHT_WHERE_MAX);
    let page_w = width.saturating_sub(SIGHT_WHEN + where_w + SIGHT_LINK + SIGHT_COUNT);
    let widths = [SIGHT_WHEN, where_w, page_w, SIGHT_LINK, SIGHT_COUNT];
    let header = crate::ui::roles::table::header(tree, table);
    if inner.height > 1 {
        let head: String = header
            .map(|h| {
                tree.children(h)
                    .iter()
                    .enumerate()
                    .map(|(k, n)| {
                        let w = widths.get(k).copied().unwrap_or(0);
                        let lead = if k == 0 { "  " } else { "" };
                        let tail = if k == 4 { " " } else { "" };
                        // The link column has no drawn heading (its cells say `page`).
                        let label = if k == 3 { "" } else { n.label.text.as_str() };
                        pad(&format!("{lead}{label}{tail}"), w, k == 4)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let row = Rect::new(inner.x, inner.y, inner.width, 1);
        frame.render_widget(Paragraph::new(Span::styled(head, theme.muted())), row);
        if let Some(h) = header {
            hits.place(row, h.id, Part::Header);
        }
    }
    let skip = u16::from(inner.height > 1);
    let rows = Rect::new(
        inner.x,
        inner.y + skip,
        inner.width,
        inner.height.saturating_sub(skip),
    );
    hits.note(index, SLOT_HITS, LayoutNote::Area(rows));
    scroll_cue(top, len, rows.height, rect, frame, theme);
    for (k, row) in rows_nodes.iter().enumerate() {
        let Ok(k16) = u16::try_from(k) else { break };
        if k16 >= rows.height {
            break;
        }
        let selected = row.state.contains(NodeState::SELECTED);
        let base = if selected {
            theme.selected()
        } else {
            theme.base()
        };
        let mark = if selected { "▸ " } else { "  " };
        let spans = vec![
            Span::styled(
                pad(&format!("{mark}{}", cell(row, 0)), SIGHT_WHEN, false),
                base,
            ),
            Span::styled(
                pad(
                    &fit(&cell(row, 1), where_w.saturating_sub(1)),
                    where_w,
                    false,
                ),
                theme.tint(base, theme.accent, selected),
            ),
            Span::styled(
                pad(&fit(&cell(row, 2), page_w.saturating_sub(1)), page_w, false),
                base,
            ),
            Span::styled(
                pad(&cell(row, 3), SIGHT_LINK, false),
                theme.tint(base, theme.info, selected),
            ),
            Span::styled(
                pad(&format!("{} ", cell(row, 4)), SIGHT_COUNT, true),
                theme.tint(base, theme.text_muted, selected),
            ),
        ];
        let r = Rect::new(rows.x, rows.y + k16, rows.width, 1);
        frame.render_widget(Paragraph::new(Line::from(spans)).style(base), r);
        nodes.place_as(
            hits,
            r,
            row.id,
            HitTarget::Row {
                tool: index,
                pane: HITS,
                row: (top + k) as u64,
            },
        );
    }
    crate::ui::kit::scrollbar::pane(
        rows,
        (index, HITS),
        len as u64,
        top as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// The selected sighting as text (BX7, §10.6): what the page reported,
/// every line of it cleaned (target-controlled), then HEXE's `Oracle` line.
pub(super) fn sighting_lines(tool: &Canary, cx: &RenderCx) -> Vec<Line<'static>> {
    use crate::tools::proxy::columns::clean;
    let theme = cx.theme;
    let Some(s) = tool.selected_sighting() else {
        return Vec::new();
    };
    let label = |k: &str| Span::styled(format!("{k:<9}"), theme.muted());
    let mut out = vec![
        Line::from(Span::styled(
            "DOM sighting · page-reported",
            theme.base().add_modifier(Modifier::BOLD),
        )),
        Line::from(vec![label("Where"), Span::raw(s.sink.as_str())]),
    ];
    let page = match s.page {
        Some(id) => format!("{} · page #{id}", clean(&s.url)),
        None => format!("{} · page not recorded", clean(&s.url)),
    };
    out.push(Line::from(vec![label("Page"), Span::raw(page)]));
    out.push(Line::from(vec![
        label("Frame"),
        Span::raw(clean(&s.frame_url)),
    ]));
    let times = if s.count == 1 {
        "once".to_owned()
    } else {
        format!("{} times", s.count)
    };
    out.push(Line::from(vec![
        label("Seen"),
        Span::raw(format!(
            "{} · {times}",
            hexe_core::canary::pairing::ms_text(s.last_ms)
        )),
    ]));
    let mut block = |name: &str, text: &str| {
        for (n, l) in text.lines().enumerate() {
            let head = if n == 0 { label(name) } else { label("") };
            out.push(Line::from(vec![head, Span::raw(clean(l))]));
        }
    };
    block("Snippet", &s.snippet);
    if !s.stack.is_empty() {
        block("Stack", &s.stack);
    }
    let chain = super::pane_keys(DETAIL);
    let oracle = match tool.pair_report() {
        Some(Ok(r)) => {
            let text = crate::tools::fill_toast(&r.line(), &chain, &cx.labels, &cx.values);
            if r.payload.is_none() && !text.contains(" · ") {
                format!("{text} · row menu › Pair with Oracle payload")
            } else {
                text
            }
        }
        Some(Err(e)) => format!("unreadable · {}", clean(e)),
        None => "reading…".to_owned(),
    };
    out.push(Line::from(vec![label("Oracle"), Span::raw(oracle)]));
    out
}

/// The detail pane in the browser DOM view (BX7): the tree's viewer node
/// titles it; the sighting's text is a paint payload of the tool's state.
fn draw_sighting(
    tool: &Canary,
    nodes: &Nodes,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    focused: bool,
) {
    let viewer = nodes.tree().get(Ids::viewer());
    let title = title(viewer, "Sighting");
    let block = pane_block(&title, focused, cx.theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let scroll = tool.panes().scroll(DETAIL);
    frame.render_widget(
        Paragraph::new(sighting_lines(tool, cx))
            .wrap(ratatui::widgets::Wrap { trim: false })
            .scroll((scroll, 0)),
        inner,
    );
    if let Some(v) = viewer {
        hits.place(inner, v.id, Part::Body);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_detail(
    tool: &Canary,
    nodes: &Nodes,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let viewer = nodes.tree().get(Ids::viewer());
    let title = title(viewer, "Hit detail");
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    // The viewer is the editor widget over the hit's bytes (a custom
    // widget: its gestures stay the pane's).
    let Some(v) = viewer else {
        return;
    };
    // The message role draws it: the view switch in the pane's rule, the
    // bytes with the caret, and the layout it was drawn in.
    message::draw_switch(nodes.tree(), v, &nodes.actions(), rect, frame, hits, theme);
    if let Some(view) = message::draw_pane(nodes.tree(), v, &tool.detail, inner, frame, hits, theme)
    {
        hits.note(index, SLOT_DETAIL, LayoutNote::Editor(view));
    }
}

/// UX-03-08 #3: the new / rename / add-form field as a framed dialog
/// (`┏ New canary`), its field, `[ Create ]` `[ Cancel ]` and its keys; a
/// click outside cancels visibly (`Canary::field_action`). Drawn from the
/// tree's `Dialog` node, when there is one.
fn draw_field(
    tool: &Canary,
    nodes: &Nodes,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    use ratatui::widgets::{Block, BorderType, Borders, Clear};
    let tree = nodes.tree();
    let Some(dialog) = tree.get(Ids::dialog()) else {
        return;
    };
    let kids = tree.children(dialog);
    let Some(input) = kids.iter().find(|n| n.role == Role::TextInput) else {
        return;
    };
    let theme = cx.theme;
    let w = area.width.min(56);
    let h = area.height.min(6);
    if w < 20 || h < 5 {
        return;
    }
    let x = area.x + (area.width - w) / 2;
    let y = area.y + (area.height - h) / 2;
    let rect = Rect::new(x, y, w, h);
    frame.render_widget(Clear, rect);
    let base = theme.base().bg(theme.surface);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus).bg(theme.surface))
        .title(Span::styled(
            format!(" {} ", dialog.label.text),
            theme
                .accented()
                .bg(theme.surface)
                .add_modifier(Modifier::BOLD),
        ))
        .style(base);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    // The whole dialog swallows a click (only outside cancels).
    nodes.place_as(hits, rect, dialog.id, HitTarget::Overlay);
    // The field: the text with a caret, the tail kept when it is long.
    let line = Line::from(vec![Span::styled(
        format!(" {}: ", input.label.text),
        theme.muted().bg(theme.surface),
    )]);
    frame.render_widget(
        Paragraph::new(line),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
    // The caret and selection are the field's own (a paint payload).
    if let Some(field) = tool.field.as_ref().map(|f| &f.text) {
        crate::line_input::render_row(
            field,
            Span::styled(" ", base),
            "",
            Rect::new(inner.x, inner.y + 1, inner.width.saturating_sub(1), 1),
            base.add_modifier(Modifier::UNDERLINED),
            true,
            theme,
            frame,
        );
    }
    // Buttons and keys on the last inner row.
    let by = inner.y + inner.height.saturating_sub(1);
    let mut bx = inner.x + 1;
    let mut verb = String::new();
    for b in kids.iter().filter(|n| n.role == Role::Button) {
        let confirm = b.key == NodeKey::slot("confirm");
        if confirm {
            verb = b.label.text.to_lowercase();
        }
        let label = format!("[ {} ]", b.label.text);
        let bw = u16::try_from(label.chars().count()).unwrap_or(u16::MAX);
        if bx.saturating_add(bw) > inner.right() {
            break;
        }
        let r = Rect::new(bx, by, bw, 1);
        let style = if confirm {
            theme
                .accented()
                .bg(theme.surface)
                .add_modifier(Modifier::BOLD)
        } else {
            base
        };
        frame.render_widget(Paragraph::new(Span::styled(label, style)), r);
        nodes.place(hits, r, b.id);
        bx = bx.saturating_add(bw).saturating_add(2);
    }
    let keys = format!("Enter {verb} · Esc cancel");
    let kw = u16::try_from(keys.chars().count()).unwrap_or(u16::MAX);
    if bx.saturating_add(kw) < inner.right() {
        let kx = inner.right().saturating_sub(kw + 1);
        frame.render_widget(
            Paragraph::new(Span::styled(keys, theme.muted().bg(theme.surface))),
            Rect::new(kx, by, kw, 1),
        );
    }
}

/// Per-form hit counts for the selected canary (index → count).
pub(super) fn form_counts(hits: &[CanaryHit], tool: &Canary) -> Vec<usize> {
    let Some(canary) = tool.selected() else {
        return Vec::new();
    };
    let mut counts = vec![0usize; canary.forms.len()];
    for h in hits {
        if h.canary == canary.id {
            if let Some(c) = counts.get_mut(h.form_index) {
                *c += 1;
            }
        }
    }
    counts
}

/// Truncates `s` to `width` display columns (ASCII-ish), padding with spaces.
fn fit(s: &str, width: usize) -> String {
    let mut out: String = s.chars().take(width).collect();
    let len = out.chars().count();
    if len < width {
        out.extend(std::iter::repeat_n(' ', width - len));
    }
    out
}
