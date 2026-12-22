//! Traffic › sockets drawn from the semantic tree (ST5,
//! `docs/arch/semantic-tree.md` §16 WP-T5, schema in `docs/ux/websockets.md`
//! "Tree schema").
//!
//! A frame is [`model`] then [`draw`]: the model is the one place a frame
//! reads the view's state; it builds the tree (the message list as a
//! `Table` under its region, the message under its own region), lays it
//! out (the peek under the table while open) and derives each node's look
//! (column widths, a row's line, the viewer's caption) and the viewer's
//! paint payload. [`draw`] reads only the model: the header from the
//! visible `ColumnHeader`s, the rows from the `Row` nodes, the message
//! through the rule and the message role. The same builder, without a
//! layout, is the dispatcher's tree ([`lens_tree`]).
//!
//! **Chain.** The focus path's contexts are the view's pane chain exactly
//! (pinned in the tests): the list region adds `websockets`, the table
//! `list`, an open filter `text_input`; the message region
//! `websocket_message`, its viewer `editor`; the lens `proxy`.
//!
//! **Origins (§12).** The URL cell, the message summary and a protocol
//! note are the peer's (`Origin::Target`); nothing here is offered to
//! agents but a sort, which only reorders what the view shows (the header
//! nodes' `websockets.sort.*` are `Read`,
//! [`crate::shell::tree::exposure`]).

use std::collections::HashMap;

use hexe_core::tree::{
    ActionName, AgentExposure, ContextName, Count, NodeId, NodeKey, NodeSpec, NodeState, Role,
    TreeText,
};
use hexe_core::websocket::{Opcode, WsDirection};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::super::actions::{InterceptCmd, WsCol};
use super::super::columns;
use super::super::render::{empty_state, padded};
use super::{
    close_caption, message_title, row_line, widths, WsView, MESSAGE, SLOT_WS_EDITOR, SLOT_WS_LENS,
    SLOT_WS_ROWS, TABLE, VIEW_LIMIT, WS_PANES,
};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::tools::tab::TabId;
use crate::tools::{border, pane_block, Filled, RenderCx};
use crate::tree::{Node, Tree, TreeBuilder};
use crate::ui::roles::{message, Paint, PaintItem, Part};

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

/// Ids the draw needs.
#[derive(Debug, Clone, Copy)]
struct Ids {
    lens: NodeId,
    list: NodeId,
    table: NodeId,
    region: NodeId,
    message: NodeId,
}

impl Ids {
    fn new() -> Self {
        let lens = NodeId::root(&crate::dispatch::root_key()).child(&slot("traffic"));
        let list = lens.child(&slot("list"));
        let region = lens.child(&slot("message"));
        Self {
            lens,
            list,
            table: list.child(&slot("table")),
            region,
            message: region.child(&slot("viewer")),
        }
    }
}

/// A row's cell values, in [`WsCol::ALL`] order.
fn cells(r: &hexe_core::history::WsSummary) -> [String; 8] {
    let dir = match r.direction {
        WsDirection::ToServer => "→ server",
        WsDirection::ToClient => "← client",
    };
    [
        r.id.to_string(),
        r.entry.to_string(),
        dir.to_owned(),
        r.opcode.name().to_string(),
        columns::size(r.length),
        columns::clock(r.time),
        super::flags(r),
        columns::clean(&r.url),
    ]
}

/// The viewer's caption (bottom border): why the message looks odd, or
/// what it replaced.
fn caption(v: &WsView) -> Option<String> {
    let rec = v.selected_record()?;
    let s = &rec.summary;
    if let Some(n) = &s.note {
        Some(format!("! {}", columns::clean(n)))
    } else if let Some(o) = &rec.original {
        Some(format!(
            "edited · original {}",
            columns::size(o.len() as u64)
        ))
    } else if s.opcode == Opcode::Close {
        Some(close_caption(&rec.payload))
    } else if rec.payload.len() > VIEW_LIMIT {
        Some(format!(
            "first {} of {}",
            columns::size(VIEW_LIMIT as u64),
            columns::size(rec.payload.len() as u64)
        ))
    } else {
        None
    }
}

/// Builds the sockets tree. `window` is the rows shown; `shown` the
/// column widths (a 0 is `HIDDEN`; `None`: every column shown); `peek`
/// whether the message is drawn (`None`: no layout, nothing hidden);
/// `resolve` takes the message viewer's node actions.
fn build(
    v: &WsView,
    window: usize,
    w: Option<&[u16; 7]>,
    peek: Option<bool>,
    show_focus: bool,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    let focus = v.panes.focus();
    let on = |pane: usize| show_focus && focus == pane;

    // The header row: a press on a sortable heading sorts by it (again:
    // reverses); the sorted column carries its direction (roles-tables).
    let hidden = |i: usize| w.is_some_and(|w| w.get(i).is_some_and(|x| *x == 0));
    let sort = v.sort;
    let columns: Vec<crate::ui::roles::table::HeaderColumn<'_>> = WsCol::ALL
        .iter()
        .enumerate()
        .map(|(i, col)| crate::ui::roles::table::HeaderColumn {
            key: slot(col.key()),
            label: col.label(),
            action: Some(Action::Intercept(InterceptCmd::WsSortBy(*col))),
            sort: (sort.column == *col).then_some(sort.dir),
            hidden: hidden(i),
        })
        .collect();
    let header = crate::ui::roles::table::sort_header(
        Ids::new()
            .table
            .child(&crate::ui::roles::table::header_key()),
        &columns,
        resolve,
        AgentExposure::Read,
    );
    let mut table = NodeSpec::new(
        slot("table"),
        Role::Table,
        TreeText::hexe("WebSockets history"),
    )
    .context(ContextName::new(Context::List.name()))
    .child(header);
    if v.queried || !v.rows.is_empty() {
        table = table.count(Count {
            total: v.rows.len() as u64,
            first_shown: v.top as u64,
        });
    }
    let selected = v.selected_index();
    let mut row_focused = false;
    let typing = v.input.is_some();
    for i in v.top..v.top.saturating_add(window).min(v.rows.len()) {
        let Some(r) = v.rows.get(i) else { break };
        let mut row = NodeSpec::new(
            NodeKey::WsMessage(r.id),
            Role::Row,
            TreeText::hexe(r.id.to_string()),
        );
        if let Some(n) = &r.note {
            row = row.description(TreeText::target(columns::clean(n)));
        }
        if selected == Some(i) {
            row = row.state(NodeState::SELECTED);
            if on(TABLE) && !typing {
                row = row.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
                row_focused = true;
            }
        }
        for (k, (col, text)) in WsCol::ALL.iter().zip(cells(r)).enumerate() {
            let value = if *col == WsCol::Url {
                TreeText::target(text)
            } else {
                TreeText::hexe(text)
            };
            let mut cell = NodeSpec::new(slot(col.key()), Role::Cell, TreeText::hexe(col.label()))
                .value(value);
            if hidden(k) {
                cell = cell.state(NodeState::HIDDEN);
            }
            row = row.child(cell);
        }
        table = table.child(row);
    }
    let mut state = NodeState::FOCUSABLE;
    if on(TABLE) && !row_focused && !typing {
        state |= NodeState::FOCUSED;
    }
    table = table.state(state);
    if typing {
        let mut input = NodeSpec::new(slot("field"), Role::TextInput, TreeText::hexe("Filter"))
            .context(ContextName::new(Context::TextInput.name()))
            .state(NodeState::FOCUSABLE);
        if on(TABLE) {
            input = input.state(NodeState::FOCUSED);
        }
        table = table.child(input);
    }
    let list = NodeSpec::new(slot("list"), Role::Region, TreeText::hexe("Messages"))
        .context(ContextName::new(Context::WebSockets.name()))
        .child(table);

    let mut viewer = match v.pane() {
        // The loaded message: the message role's node over plain bytes
        // (its `raw | hex` switch; the hex chip in the filter bar draws it).
        Some(p) => message::spec(
            p,
            slot("viewer"),
            &message_title(v),
            Ids::new().message,
            on(MESSAGE),
            &message::Exchange::default(),
            resolve,
        ),
        None => {
            let mut n = NodeSpec::new(
                slot("viewer"),
                Role::Document,
                TreeText::hexe(message_title(v)),
            )
            .context(ContextName::new(Context::Editor.name()))
            .state(NodeState::FOCUSABLE | NodeState::READ_ONLY);
            if on(MESSAGE) {
                n = n.state(NodeState::FOCUSED);
            }
            n
        }
    };
    if let Some(rec) = v.selected_record() {
        viewer = viewer.value(TreeText::target(format!(
            "{} · {}",
            rec.summary.opcode.name(),
            columns::size(rec.payload.len() as u64)
        )));
    }
    if let Some(c) = caption(v) {
        viewer = viewer.description(TreeText::target(c));
    }
    let mut region = NodeSpec::new(slot("message"), Role::Region, TreeText::hexe("Message"))
        .context(ContextName::new(Context::WsMessage.name()))
        .child(viewer);
    if peek == Some(false) && !on(MESSAGE) {
        region = region.state(NodeState::HIDDEN);
    }

    NodeSpec::new(
        slot("traffic"),
        Role::Lens(std::borrow::Cow::Borrowed("traffic")),
        TreeText::hexe("Traffic"),
    )
    .value(TreeText::hexe("sockets"))
    .context(ContextName::new(Context::Proxy.name()))
    .child(list)
    .child(region)
}

/// The lens subtree for the dispatcher ([`crate::tools::ToolView::tree`]).
pub(crate) fn lens_tree(v: &WsView) -> crate::dispatch::LensTree {
    let mut resolve = Vec::new();
    let spec = build(
        v,
        usize::from(v.view_rows.max(1)),
        None,
        None,
        true,
        &mut resolve,
    );
    crate::dispatch::LensTree { spec, resolve }
}

/// One sockets frame.
pub(crate) struct Model<'a> {
    tree: Tree,
    ids: Ids,
    index: TabId,
    body: Rect,
    table: Rect,
    peek: Option<Rect>,
    /// The column widths (`None`: too small for a table).
    widths: Option<[u16; 7]>,
    /// A row's line, by node.
    rows: HashMap<NodeId, Line<'static>>,
    /// Lines over the whole list instead of a table (nothing recorded).
    onboarding: Option<Vec<Filled>>,
    /// Lines in the body instead of rows (an error, loading, no match).
    empty: Option<Vec<String>>,
    /// The viewer's empty lines (nothing selected, loading, failed).
    viewer_empty: Vec<String>,
    /// The payload is empty.
    payload_empty: bool,
    paint: Paint<'a>,
    /// What each node action runs (a heading press sorts).
    resolve: Vec<(NodeId, ActionName, Action)>,
}

/// The frame's model of `v` in `body` (under the context line).
pub(crate) fn model<'a>(v: &'a WsView, index: TabId, body: Rect, cx: &RenderCx) -> Model<'a> {
    let theme = cx.theme;
    // Lens (U4): the table takes the body; the message is a peek under it
    // while open (`v`, Enter).
    let (table, peek) = v.lens_rects(body);
    let content = padded(table, theme);
    let rows_h = content.height.saturating_sub(1);
    let onboarding =
        (v.rows.is_empty() && !v.filter.is_active() && v.input.is_none() && v.error.is_none())
            .then(|| {
                let chain = v.pane_chain(TABLE);
                WS_PANES[TABLE]
                    .empty
                    .iter()
                    .map(|l| crate::tools::fill_marked(l, &chain, &cx.labels, &cx.values))
                    .collect()
            });
    let fits = content.height >= 2 && content.width >= 10;
    // A3 (QA-2957): a list that scrolls keeps its last cell for the bar,
    // so a cut last column keeps its `…`.
    let bar = u16::from(v.rows.len() > usize::from(rows_h));
    let w = (fits && onboarding.is_none()).then(|| widths(v, content.width.saturating_sub(bar)));
    let window = if w.is_some() { usize::from(rows_h) } else { 0 };
    let mut resolve = Vec::new();
    let spec = build(
        v,
        window,
        w.as_ref(),
        Some(peek.is_some()),
        cx.show_focus,
        &mut resolve,
    );
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(spec);
    let tree = TreeBuilder::new().build(root);
    let ids = Ids::new();

    let empty = match (&v.error, v.rows.is_empty()) {
        (Some(e), _) => Some(vec![
            "WebSockets history unavailable".to_owned(),
            columns::clean(e),
        ]),
        (None, true) if v.query.is_some() => Some(vec!["Loading…".to_owned()]),
        (None, true) => Some(vec!["No matching messages".to_owned()]),
        _ => None,
    };
    let mut rows = HashMap::new();
    if let (Some(w), Some(t)) = (&w, tree.get(ids.table)) {
        // The list's focus cue (shell.md L6) holds while its filter is
        // typed too.
        let focused = crate::ui::roles::table::focused(&tree, t)
            || tree
                .children(t)
                .iter()
                .any(|n| n.role == Role::TextInput && n.state.contains(NodeState::FOCUSED));
        let width = content.width.saturating_sub(bar);
        for row in crate::ui::roles::table::rows(&tree, t) {
            let NodeKey::WsMessage(id) = row.key else {
                continue;
            };
            let Some(r) = v.rows.iter().find(|r| r.id == id) else {
                continue;
            };
            let line = row_line(
                r,
                row.state.contains(NodeState::SELECTED),
                focused,
                w,
                width,
                theme,
            );
            rows.insert(row.id, line);
        }
    }
    let mut paint = Paint::new();
    if let Some(ed) = v.editor() {
        paint.put(ids.message, PaintItem::Editor(ed));
    }
    let viewer_empty = match (v.selected, &v.load_error) {
        (Some(id), Some((e, why))) if *e == id => {
            vec![format!("Cannot show {id}"), columns::clean(why)]
        }
        (Some(id), _) => vec![format!("Loading {id}…")],
        (None, _) => WS_PANES[MESSAGE]
            .empty
            .iter()
            .map(|s| (*s).to_owned())
            .collect(),
    };
    Model {
        tree,
        ids,
        index,
        body,
        table,
        peek,
        widths: w,
        rows,
        onboarding,
        empty,
        viewer_empty,
        payload_empty: v.selected_record().is_some_and(|r| r.payload.is_empty()),
        paint,
        resolve,
    }
}

/// Draws the view from `m`.
pub(crate) fn draw(m: &Model, frame: &mut Frame, hits: &mut HitMap, cx: &RenderCx) {
    let index = m.index;
    hits.note(index, SLOT_WS_LENS, LayoutNote::Area(m.body));
    hits.push(
        m.table,
        HitTarget::Pane {
            tool: index,
            pane: TABLE,
        },
    );
    if let Some(lens) = m.tree.get(m.ids.lens) {
        hits.place(m.body, lens.id, Part::Body);
    }
    if let Some(list) = m.tree.get(m.ids.list) {
        hits.place(m.table, list.id, Part::Body);
    }
    draw_table(m, frame, hits, cx);
    if let Some(peek) = m.peek {
        hits.push(
            peek,
            HitTarget::Pane {
                tool: index,
                pane: MESSAGE,
            },
        );
        if let (Some(region), Some(node)) = (m.tree.get(m.ids.region), m.tree.get(m.ids.message)) {
            hits.place(peek, region.id, Part::Body);
            draw_message(m, node, peek, frame, hits, cx);
        }
    }
}

/// The header row from the table's visible `ColumnHeader`s, drawn by
/// the table role at the rows' widths (the URL takes the rest): the
/// sorted column's arrow, and a press on a heading sorts.
fn draw_header(
    m: &Model,
    table: &Node,
    w: &[u16; 7],
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &crate::theme::Theme,
) {
    use crate::ui::roles::table::{Align, ColumnLook, HeaderLayout};
    // Per-column alignment, as the rows are drawn.
    const RIGHT: [bool; 7] = [true, true, false, false, true, false, false];
    let Some(h) = crate::ui::roles::table::header(&m.tree, table) else {
        return;
    };
    let align = |right: bool| if right { Align::Right } else { Align::Left };
    let mut looks: Vec<ColumnLook> = w
        .iter()
        .zip(RIGHT)
        .filter(|(w, _)| **w > 0)
        .map(|(w, right)| ColumnLook::new(*w, align(right)))
        .collect();
    let used: u16 = looks.iter().map(|c| c.width.saturating_add(1)).sum();
    looks.push(ColumnLook::new(
        rect.width.saturating_sub(2).saturating_sub(used),
        Align::Left,
    ));
    let layout = HeaderLayout {
        lead: 2,
        gap: 1,
        columns: &looks,
    };
    crate::ui::roles::table::draw_header(
        &m.tree,
        h,
        layout,
        &crate::ui::roles::Actions(&m.resolve),
        rect,
        frame,
        hits,
        theme,
    );
}

fn draw_table(m: &Model, frame: &mut Frame, hits: &mut HitMap, cx: &RenderCx) {
    let theme = cx.theme;
    let inner = m.table;
    if let Some(lines) = &m.onboarding {
        empty_state(lines, inner, frame, theme);
        return;
    }
    let (Some(w), Some(table)) = (&m.widths, m.tree.get(m.ids.table)) else {
        return;
    };
    let content = padded(inner, theme);
    let header_rect = Rect {
        height: 1,
        ..content
    };
    let body = Rect {
        y: content.y + 1,
        height: content.height - 1,
        ..content
    };
    hits.note(m.index, SLOT_WS_ROWS, LayoutNote::Area(body));
    hits.place(content, table.id, Part::Body);
    draw_header(m, table, w, header_rect, frame, hits, theme);
    if let Some(lines) = &m.empty {
        empty_state(lines, body, frame, theme);
        return;
    }
    let count = table.count.unwrap_or(Count {
        total: 0,
        first_shown: 0,
    });
    for (k, row) in crate::ui::roles::table::rows(&m.tree, table).enumerate() {
        let Ok(k) = u16::try_from(k) else { break };
        if k >= body.height {
            break;
        }
        let r = Rect {
            y: body.y + k,
            height: 1,
            ..body
        };
        hits.push(
            r,
            HitTarget::Row {
                tool: m.index,
                pane: TABLE,
                row: count.first_shown + u64::from(k),
            },
        );
        hits.place(r, row.id, Part::Body);
        if let Some(line) = m.rows.get(&row.id) {
            frame.render_widget(Paragraph::new(line.clone()), r);
        }
    }
    // A3: the list's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        body,
        (m.index, TABLE),
        count.total,
        count.first_shown,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

fn draw_message(
    m: &Model,
    node: &Node,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let focused = node.state.contains(NodeState::FOCUSED);
    let block = pane_block(&node.label.text, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.place(Rect { height: 1, ..rect }, node.id, Part::Header);
    if node.value.is_none() {
        empty_state(&m.viewer_empty, inner, frame, theme);
        return;
    }
    let content = Rect {
        x: inner.x.saturating_add(1),
        width: inner.width.saturating_sub(1),
        ..inner
    };
    if m.payload_empty {
        empty_state(&["Empty message".to_owned()], content, frame, theme);
    } else if let Some(view) = message::draw(node, content, &m.paint, frame.buffer_mut(), theme) {
        hits.place(content, node.id, Part::Body);
        if focused {
            if let Some(pos) = view.cursor {
                frame.set_cursor_position(pos);
            }
        }
        hits.note(m.index, SLOT_WS_EDITOR, LayoutNote::Editor(view));
    }
    // Bottom border: why it looks odd, or what it replaced.
    if let Some(c) = &node.description {
        let room = rect.width.saturating_sub(6);
        if room >= 8 {
            let line = Line::from(Span::styled(
                columns::fit(&c.text, room),
                Style::default().fg(theme.warn),
            ));
            border::draw_line(&line, rect, frame.buffer_mut(), theme);
        }
    }
}
