//! Held (the intercept view, B3) drawn from the semantic tree (ST5,
//! `docs/arch/semantic-tree.md` §16 WP-T5, schema in
//! `docs/ux/intercept.md` "Tree schema").
//!
//! A frame is [`model`] then [`draw`]: the model is the one place a frame
//! reads the view's state; it builds the tree (the bar's buttons, the
//! message being edited, the Pending list), lays it out and derives the
//! look of each node (a button's colour and its id-carrying target, a
//! Pending row's line, the info line, the framing caveat) and the editor's
//! paint payload. [`draw`] reads only the model: the bar from the
//! `Toolbar` node's children, the message through the rule and the
//! message role, the list from the `List` node's rows. The same builder,
//! without a layout, is the dispatcher's tree ([`lens_tree`]).
//!
//! **Chain.** The focus path's contexts are the view's pane chain exactly
//! (pinned in the tests): the message adds `editor` once a message is
//! loaded, the Pending list `list`, the lens `proxy`.
//!
//! **Mouse.** Buttons that send or drop traffic fire on **release** inside
//! the same button ([`HitTarget::ReleaseButton`] as the node's gesture),
//! so dragging off cancels. Forward and Drop carry the id of the item
//! they were drawn for: if the queue moves on between press and release,
//! the button under the pointer is a different target and nothing fires.
//! Forward all carries the queue generation and the intercept switch the
//! state it sets, for the same reason. The nodes offer the bindable
//! actions (`proxy.forward`, …), so help, the palette and keys are
//! unchanged; nothing here is offered to agents.
//!
//! **Origins (§12).** The message summary, the info line and the Pending
//! rows' text are what a client or server wrote (`Origin::Target`).

use std::collections::HashMap;

use hexe_core::intercept::{InterceptKind, InterceptSummary};
use hexe_core::tree::{
    ActionKind, ActionName, ContextName, Count, NodeAction, NodeId, NodeKey, NodeSpec, NodeState,
    Role, TreeText,
};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::actions::InterceptCmd;
use super::columns;
use super::intercept::{
    target_note, InterceptView, Loaded, MESSAGE, QUEUE, SLOT_EDITOR, SLOT_QUEUE, WILL_CLOSE,
};
use super::render::empty_state;
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::theme::Theme;
use crate::tools::tab::TabId;
use crate::tools::{border, fill_marked, pane_block, pane_block_marked, Filled, RenderCx};
use crate::tree::{Node, Tree, TreeBuilder};
use crate::ui::roles::{message, Paint, PaintItem, Part};

/// Toolbar, message pane and Pending pane inside the view's `area`. The
/// Pending pane is as tall as its rows (at least one) up to a third of the
/// area.
pub fn rects(area: Rect, pending: usize) -> [Rect; 3] {
    let [toolbar, rest] =
        Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    let want = u16::try_from(pending.max(1))
        .unwrap_or(u16::MAX)
        .saturating_add(2);
    let cap = (rest.height / 3).max(3);
    let [message, queue] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(want.min(cap))]).areas(rest);
    [toolbar, message, queue]
}

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

/// The lens node's key (`root/held`).
const LENS: &str = "held";

/// Ids the draw needs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ids {
    /// The lens.
    pub lens: NodeId,
    /// The bar.
    pub bar: NodeId,
    /// The message view.
    pub message: NodeId,
    /// The Pending list.
    pub pending: NodeId,
}

impl Ids {
    fn new() -> Self {
        let lens = crate::dispatch::root_key();
        let lens = NodeId::root(&lens).child(&slot(LENS));
        Self {
            lens,
            bar: lens.child(&slot("bar")),
            message: lens.child(&slot("message")),
            pending: lens.child(&slot("pending")),
        }
    }
}

/// One bar button as the view has it now: its key, its label, the
/// bindable action it stands for, whether it can run, and the target a
/// press (or release) fires (it carries what it was drawn for).
struct BarItem {
    key: &'static str,
    label: &'static str,
    action: Action,
    live: bool,
    target: HitTarget,
    style: fn(&Theme) -> Style,
}

/// The bar's buttons in drawing order (left group, then the two right
/// switches).
fn bar_items(v: &InterceptView) -> Vec<BarItem> {
    let current = v.current();
    let release = |a: Action| HitTarget::ReleaseButton(Box::new(a));
    // Forward all and the switch carry what they were drawn for (the queue
    // generation, the state they change), like Forward and Drop carry the
    // id: a release after the queue or state changed hits another target.
    let all_live = v.enabled() || !v.queue().is_empty();
    let on = v.enabled();
    let responses = v.responses();
    vec![
        BarItem {
            key: "forward",
            label: "Forward",
            action: Action::Forward,
            live: current.is_some(),
            target: release(Action::Intercept(InterceptCmd::ForwardItem(
                current.unwrap_or(hexe_core::intercept::InterceptId(0)),
            ))),
            style: |t| Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
        },
        BarItem {
            key: "drop",
            label: "Drop",
            action: Action::Drop,
            live: current.is_some(),
            target: release(Action::Intercept(InterceptCmd::DropItem(
                current.unwrap_or(hexe_core::intercept::InterceptId(0)),
            ))),
            style: |t| Style::default().fg(t.danger).add_modifier(Modifier::BOLD),
        },
        BarItem {
            key: "forward-all",
            label: "Forward all",
            action: Action::Intercept(InterceptCmd::ForwardAll),
            live: all_live,
            target: release(Action::Intercept(InterceptCmd::ForwardAllAt(
                v.generation(),
            ))),
            style: |t| Style::default().fg(t.text),
        },
        BarItem {
            key: "switch",
            label: if on {
                "Intercept is on"
            } else {
                "Intercept is off"
            },
            action: Action::ToggleIntercept,
            live: true,
            target: release(Action::Intercept(InterceptCmd::SetEnabled(!on))),
            style: if on {
                |t| Style::default().fg(t.warn).add_modifier(Modifier::BOLD)
            } else {
                |t| t.muted()
            },
        },
        BarItem {
            key: "responses",
            label: if responses {
                "Responses on"
            } else {
                "Responses off"
            },
            action: Action::Intercept(InterceptCmd::ToggleResponses),
            live: true,
            target: HitTarget::Button(Box::new(Action::Intercept(InterceptCmd::ToggleResponses))),
            style: if responses {
                |t| Style::default().fg(t.text)
            } else {
                |t| t.muted()
            },
        },
    ]
}

/// Buttons in the left group (the rest are right-aligned).
const LEFT: usize = 3;

/// The plain text of a Pending row (the tree's value; the drawn line adds
/// the cue, the edited mark and the colours).
fn row_text(s: &InterceptSummary) -> String {
    let (arrow, what) = arrow_what(s);
    format!(
        "{arrow} {what} {} {}",
        columns::clean(&s.url),
        columns::clock(s.queued_at)
    )
}

/// The row's direction arrow and its `what` (method, status, `ws:text`).
fn arrow_what(s: &InterceptSummary) -> (&'static str, String) {
    match s.kind {
        InterceptKind::Request => ("→", columns::clean(&s.method)),
        InterceptKind::WsToServer => ("→", format!("ws:{}", columns::clean(&s.method))),
        InterceptKind::WsToClient => ("←", format!("ws:{}", columns::clean(&s.method))),
        InterceptKind::Response => (
            "←",
            s.status
                .map_or_else(|| "resp".to_owned(), |c| c.to_string()),
        ),
    }
}

/// One frame's (or the dispatcher's) Held tree.
pub(crate) struct Built {
    /// The lens subtree.
    pub spec: NodeSpec,
    /// Every node action and the [`Action`] it runs.
    pub resolve: Vec<(NodeId, ActionName, Action)>,
    /// Ids.
    pub ids: Ids,
}

/// Builds the Held tree. `window` is the Pending rows shown (the frame's
/// rows, or the last frame's for the dispatcher); `show_focus` false
/// while an overlay owns focus (no node is focused then).
pub(crate) fn build(v: &InterceptView, window: usize, show_focus: bool) -> Built {
    let ids = Ids::new();
    let mut resolve = Vec::new();
    let focus = v.panes().focus();
    let on = |pane: usize| show_focus && focus == pane;

    let mut bar = NodeSpec::new(slot("bar"), Role::Toolbar, TreeText::hexe("Held actions"));
    for (i, b) in bar_items(v).into_iter().enumerate() {
        let id = ids.bar.child(&slot(b.key));
        resolve.push((id, ActionName::new(b.action.id()), b.action.clone()));
        let kind = if i == 0 {
            ActionKind::Primary
        } else {
            ActionKind::Secondary
        };
        let mut n = NodeSpec::new(slot(b.key), Role::Button, TreeText::hexe(b.label))
            .action(NodeAction::new(b.action.id(), b.action.title(), kind));
        if !b.live {
            n = n.state(NodeState::DISABLED);
        }
        bar = bar.child(n);
    }

    let loaded = v.current_loaded();
    let role = match v.current_summary().map(|s| s.kind) {
        Some(InterceptKind::Response | InterceptKind::WsToClient) => Role::ResponseView,
        _ => Role::RequestView {
            editable: loaded.is_some_and(|l| !l.too_large),
        },
    };
    let mut state = NodeState::FOCUSABLE;
    // A field of the bottom bar has the keys: the bar's node is the focus.
    if on(MESSAGE) && !loaded.is_some_and(|l| l.find.typing()) {
        state |= NodeState::FOCUSED;
    }
    if loaded.is_some_and(|l| l.too_large) {
        state |= NodeState::READ_ONLY;
    }
    let mut msg = NodeSpec::new(
        slot("message"),
        role.clone(),
        TreeText::hexe(message_title(v)),
    )
    .state(state);
    if let Some(l) = loaded {
        msg = msg
            .context(ContextName::new(Context::Editor.name()))
            .value(crate::tools::traffic_view::summary(l.current()));
        if let Some(w) = warning_text(l, None, v.auto_length()) {
            msg = msg.description(TreeText::hexe(w));
        }
    }
    if let Some(s) = v.current_summary() {
        msg = msg.child(
            NodeSpec::new(slot("info"), Role::Label, TreeText::hexe("Held message"))
                .value(TreeText::target(info_text(s))),
        );
    }
    if let Some(l) = loaded {
        // The bottom bar (the message role's): find and replace, the size.
        let response = role == Role::ResponseView;
        for c in message::find::nodes(
            &l.find,
            &l.bar_meta(),
            ids.message,
            on(MESSAGE),
            response,
            !l.too_large,
            &mut resolve,
        ) {
            msg = msg.child(c);
        }
    }

    let n = v.queue().len();
    let mut list = NodeSpec::new(slot("pending"), Role::List, TreeText::hexe("Pending"))
        .context(ContextName::new(Context::List.name()))
        .count(Count {
            total: n as u64,
            first_shown: v.queue_top() as u64,
        });
    let current = v.current();
    let mut row_focused = false;
    for i in v.queue_top()..v.queue_top().saturating_add(window).min(n) {
        let Some(s) = v.queue().get(i) else { break };
        let mut row = NodeSpec::new(
            NodeKey::Intercept(s.id),
            Role::ListItem,
            TreeText::hexe((i + 1).to_string()),
        )
        .value(TreeText::target(row_text(s)));
        if v.is_edited(s.id) {
            row = row.description(TreeText::hexe("edited"));
        }
        if current == Some(s.id) {
            row = row.state(NodeState::SELECTED);
            if on(QUEUE) {
                row = row.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
                row_focused = true;
            }
        }
        list = list.child(row);
    }
    let mut state = NodeState::FOCUSABLE;
    if on(QUEUE) && !row_focused {
        state |= NodeState::FOCUSED;
    }
    list = list.state(state);

    let lens = NodeSpec::new(
        slot(LENS),
        Role::Lens(std::borrow::Cow::Borrowed(LENS)),
        TreeText::hexe("Held"),
    )
    .value(TreeText::hexe(if v.enabled() { "on" } else { "off" }))
    .context(ContextName::new(Context::Proxy.name()))
    .child(bar)
    .child(msg)
    .child(list);
    Built {
        spec: lens,
        resolve,
        ids,
    }
}

/// The lens subtree for the dispatcher ([`crate::tools::ToolView::tree`]).
pub(crate) fn lens_tree(v: &InterceptView) -> crate::dispatch::LensTree {
    let built = build(v, v.queue_rows(), true);
    crate::dispatch::LensTree {
        spec: built.spec,
        resolve: built.resolve,
    }
}

/// One Held frame: the tree, its layout and the looks it is drawn with.
pub(crate) struct Model<'a> {
    tree: Tree,
    ids: Ids,
    index: TabId,
    rects: [Rect; 3],
    /// A bar button's style and the target its press fires, by node.
    bar: HashMap<NodeId, (Style, HitTarget)>,
    /// The info line over the editor (already fitted).
    info: Option<Line<'static>>,
    /// The framing caveat, live key filled in.
    caveats: Vec<String>,
    /// The editor's status (the status line's segment) and its caveat cue.
    status: Option<(crate::editor::EditorStatus, bool)>,
    /// The editor.
    paint: Paint<'a>,
    /// The bottom bar: what it says, whether the message can be edited,
    /// and whether the current match lies past what the editor shows.
    bar_look: Option<(message::find::Meta, bool, bool)>,
    /// The message's empty lines (nothing held).
    empty: Vec<Filled>,
    /// A Pending row's line, by node.
    rows: HashMap<NodeId, Line<'static>>,
}

/// The frame's model of `v` in `area` (the body under the context line).
pub(crate) fn model<'a>(
    v: &'a InterceptView,
    index: TabId,
    area: Rect,
    cx: &RenderCx,
) -> Model<'a> {
    let theme = cx.theme;
    let rects = rects(area, v.queue().len());
    let queue_inner = pane_block("", false, theme).inner(rects[2]);
    let built = build(v, usize::from(queue_inner.height), cx.show_focus);
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(built.spec);
    let tree = TreeBuilder::new().build(root);
    let ids = built.ids;

    let mut bar = HashMap::new();
    for b in bar_items(v) {
        let style = if b.live {
            (b.style)(theme)
        } else {
            Style::default().fg(theme.text_disabled)
        };
        bar.insert(ids.bar.child(&slot(b.key)), (style, b.target));
    }

    let mut paint = Paint::new();
    let mut bar_look = None;
    let mut caveats = Vec::new();
    let mut status = None;
    if let Some(l) = v.current_loaded() {
        paint.put(ids.message, PaintItem::Editor(&l.editor));
        paint.put(
            ids.message.child(&message::find::bar_key()),
            PaintItem::Find(&l.find),
        );
        bar_look = Some((l.bar_meta(), !l.too_large, l.find.past_view(&l.editor)));
        let fix =
            cx.labels
                .compact_preferring(&Action::FixContentLength, &v.pane_chain(MESSAGE), None);
        caveats.extend(warning_text(l, fix.as_deref(), v.auto_length()));
        // Lens (QA-2103, shell.md L9): an unfocused pane's caveat is the
        // `!` on its rule; the focused editor's status goes to the status
        // line.
        let caveat = l.warning.is_some() || l.editor.status().hint.is_some();
        status = Some((l.editor.status(), caveat));
    }
    let info = v.current_summary().map(|s| {
        let inner = pane_block("", false, theme).inner(rects[1]);
        info_line(s, theme, inner.width.saturating_sub(2))
    });
    let chain = v.pane_chain(MESSAGE);
    let empty = v
        .empty_lines()
        .iter()
        .map(|l| fill_marked(l, &chain, &cx.labels, &cx.values))
        .collect();

    let mut rows = HashMap::new();
    let n = v.queue().len();
    let digits = n.to_string().len();
    // `ws:binary` needs 9 cells; HTTP-only queues keep the 7-cell column.
    let what_w = if v.queue().iter().any(|s| s.kind.is_ws()) {
        9
    } else {
        7
    };
    // A3 (QA-2957): a queue that scrolls keeps its last cell for the bar.
    let scrolls = n > usize::from(queue_inner.height);
    if let Some(list) = tree.get(ids.pending) {
        for row in tree.children(list) {
            let NodeKey::Intercept(id) = row.key else {
                continue;
            };
            let Some(i) = v.queue().iter().position(|s| s.id == id) else {
                continue;
            };
            let Some(s) = v.queue().get(i) else { continue };
            let r = Rect {
                height: 1,
                ..queue_inner
            };
            let mut text = super::render::padded(r, theme);
            if scrolls && text.right() == r.right() {
                text.width = text.width.saturating_sub(1);
            }
            let line = queue_row(
                s,
                (i, digits, what_w),
                row.state.contains(NodeState::SELECTED),
                row.description.is_some(),
                text.width,
                theme,
            );
            rows.insert(row.id, line);
        }
    }
    Model {
        bar_look,
        tree,
        ids,
        index,
        rects,
        bar,
        info,
        caveats,
        status,
        paint,
        empty,
        rows,
    }
}

/// Draws the whole view from `m`.
pub(crate) fn draw(m: &Model, frame: &mut Frame, hits: &mut HitMap, cx: &RenderCx) {
    let [toolbar, message, queue] = m.rects;
    let index = m.index;
    hits.push(
        message,
        HitTarget::Pane {
            tool: index,
            pane: MESSAGE,
        },
    );
    hits.push(
        queue,
        HitTarget::Pane {
            tool: index,
            pane: QUEUE,
        },
    );
    if let Some(lens) = m.tree.get(m.ids.lens) {
        hits.place(
            m.rects.iter().fold(toolbar, |a, r| a.union(*r)),
            lens.id,
            Part::Body,
        );
    }
    if let Some(bar) = m.tree.get(m.ids.bar) {
        draw_bar(m, bar, toolbar, frame, hits);
    }
    if let Some(node) = m.tree.get(m.ids.message) {
        draw_message(m, node, message, frame, hits, cx);
    }
    if let Some(node) = m.tree.get(m.ids.pending) {
        draw_pending(m, node, queue, frame, hits, cx.theme);
    }
}

/// The bar: the toolbar node's buttons, `[ Label ]` one cell apart, the
/// first [`LEFT`] from the left, the switches right-aligned. When short of
/// room, Responses goes first, then Forward all (both stay in the
/// palette). Each drawn button is placed as its node, its gesture the
/// target it was drawn for.
fn draw_bar(m: &Model, bar: &Node, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    hits.place(area, bar.id, Part::Body);
    let kids = m.tree.children(bar);
    let label = |n: &Node| format!("[ {} ]", n.label.text);
    let mut left: Vec<&Node> = kids.iter().take(LEFT).collect();
    let mut right: Vec<&Node> = kids.iter().skip(LEFT).collect();
    let width = |ns: &[&Node]| -> u16 {
        ns.iter()
            .map(|n| u16::try_from(columns::cells(&label(n))).unwrap_or(0) + 1)
            .sum()
    };
    let room = area.width.saturating_sub(1);
    if width(&left) + width(&right) > room {
        right.pop();
    }
    if width(&left) + width(&right) > room {
        left.pop();
    }
    let mut x = area.x + 1;
    for n in &left {
        x = draw_button(m, n, &label(n), x, area, frame, hits);
    }
    let mut x = (area.x + area.width).saturating_sub(width(&right));
    for n in &right {
        x = draw_button(m, n, &label(n), x, area, frame, hits);
    }
}

/// Draws button `n` at column `x` of `row`; returns the next free column.
fn draw_button(
    m: &Model,
    n: &Node,
    text: &str,
    x: u16,
    row: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) -> u16 {
    let w = u16::try_from(columns::cells(text)).unwrap_or(0);
    let end = row.x + row.width;
    if x >= end {
        return x;
    }
    let r = Rect::new(x, row.y, w.min(end - x), 1);
    let (style, target) = match m.bar.get(&n.id) {
        Some((s, t)) => (*s, Some(t.clone())),
        None => (Style::default(), None),
    };
    frame.render_widget(Paragraph::new(Span::styled(text.to_owned(), style)), r);
    let gesture = target.filter(|_| !n.state.contains(NodeState::DISABLED));
    hits.place_node(r, n.id, Part::Body, gesture);
    x.saturating_add(w).saturating_add(1)
}

/// The message pane: its rule (the node's label, the caveat's `!`), the
/// info line, the editor (the node's payload) and the framing caveat on
/// the rule; the empty lines when nothing is held.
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
    let caveat = m.status.as_ref().is_some_and(|(_, c)| *c);
    let block = pane_block_marked(&node.label.text, focused, caveat, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.place(Rect { height: 1, ..rect }, node.id, Part::Header);
    let Some(info) = &m.info else {
        empty_state(&m.empty, inner, frame, theme);
        return;
    };
    if inner.height == 0 || inner.width < 3 {
        return;
    }
    let info_rect = Rect {
        x: inner.x + 1,
        width: inner.width - 2,
        height: 1,
        ..inner
    };
    frame.render_widget(Paragraph::new(info.clone()), info_rect);
    let body = Rect {
        y: inner.y + 1,
        height: inner.height - 1,
        ..inner
    };
    let Some((status, _)) = &m.status else {
        empty_state(&["Loading the message…".to_owned()], body, frame, theme);
        return;
    };
    // The bottom bar takes the last row (two while a replace row shows).
    let bar = node.id.child(&message::find::bar_key());
    let body = match (m.paint.get(bar), m.bar_look) {
        (Some(PaintItem::Find(find)), Some((meta, editable, past_view))) => {
            let look = message::find::Look {
                meta,
                editable,
                response: node.role == Role::ResponseView,
                focused: message::bar_focused(&m.tree, node),
                past_view,
            };
            message::find::draw(find, node.id, &look, body, frame, hits, theme)
        }
        _ => body,
    };
    if body.height > 0 {
        hits.place(body, node.id, Part::Body);
        if let Some(view) = message::draw(node, body, &m.paint, frame.buffer_mut(), theme) {
            if focused {
                if let Some(pos) = view.cursor {
                    frame.set_cursor_position(pos);
                }
            }
            hits.note(m.index, SLOT_EDITOR, LayoutNote::Editor(view));
        }
    }
    // QA-2749: the framing caveat is a safety cue: it stays on the Held
    // rule whatever has focus (the status line says it only while the
    // editor is focused).
    if let Some(w) = m.caveats.first() {
        // The update-on-forward note is news, not a warning.
        let style = if w.starts_with("! ") {
            Style::default().fg(theme.warn).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.info)
        };
        let line = Line::styled(w.clone(), style);
        border::draw_line(&line, rect, frame.buffer_mut(), theme);
    }
    border::editor_status_fit(
        status,
        &m.caveats,
        focused,
        rect,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// The Pending pane: its rule, then the list node's rows (each line from
/// the model, the selection's background across the padding), or
/// `Nothing pending`; the scroll bar over the last column.
fn draw_pending(
    m: &Model,
    list: &Node,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let index = m.index;
    // The list has the keys when it or one of its items is focused.
    let focused = list.state.contains(NodeState::FOCUSED)
        || m.tree
            .children(list)
            .iter()
            .any(|r| r.state.contains(NodeState::FOCUSED));
    let count = list.count.unwrap_or(Count {
        total: 0,
        first_shown: 0,
    });
    let title = if count.total == 0 {
        "Pending".to_owned()
    } else {
        format!("Pending · {}", count.total)
    };
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.place(Rect { height: 1, ..rect }, list.id, Part::Header);
    hits.note(index, SLOT_QUEUE, LayoutNote::Area(inner));
    if count.total == 0 {
        empty_state(&["Nothing pending".to_owned()], inner, frame, theme);
        return;
    }
    hits.place(inner, list.id, Part::Body);
    for (k, row) in m.tree.children(list).iter().enumerate() {
        let Ok(k) = u16::try_from(k) else { break };
        if k >= inner.height {
            break;
        }
        let r = Rect {
            y: inner.y + k,
            height: 1,
            ..inner
        };
        let i = count.first_shown + u64::from(k);
        hits.push(
            r,
            HitTarget::Row {
                tool: index,
                pane: QUEUE,
                row: i,
            },
        );
        hits.place(r, row.id, Part::Body);
        // One cell of padding at each end (shell spec section 1); the
        // selected row's background spans the padding too.
        let mut text = super::render::padded(r, theme);
        if count.total > u64::from(inner.height) && text.right() == r.right() {
            text.width = text.width.saturating_sub(1);
        }
        if row.state.contains(NodeState::SELECTED) {
            frame.render_widget(Paragraph::new("").style(selected_style(theme)), r);
        }
        if let Some(line) = m.rows.get(&row.id) {
            frame.render_widget(Paragraph::new(line.clone()), text);
        }
    }
    // A3: the list's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        inner,
        (index, QUEUE),
        count.total,
        count.first_shown,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// `Intercept · request 2 of 3 · edited · rule no-gzip applied`.
fn message_title(v: &InterceptView) -> String {
    let (Some(s), Some(i)) = (v.current_summary(), v.current_index()) else {
        return "Intercept".to_owned();
    };
    let kind = match s.kind {
        InterceptKind::Request => "request",
        InterceptKind::Response => "response",
        InterceptKind::WsToServer => "WebSocket message to server",
        InterceptKind::WsToClient => "WebSocket message to client",
    };
    let mut t = format!("Intercept · {kind} {} of {}", i + 1, v.queue().len());
    match v.current_loaded() {
        Some(l) if l.too_large => t.push_str(" · too large to edit"),
        Some(l) if l.is_edited() => t.push_str(" · edited"),
        _ => {}
    }
    // MR: the held request is already the rules' rewrite.
    match s.rewritten_by.as_slice() {
        [] => {}
        [one] => t.push_str(&format!(
            " · rule {} applied",
            crate::ui::escape::escaped_text(one)
        )),
        many => t.push_str(&format!(
            " · rules {} applied",
            crate::ui::escape::escaped_text(&many.join(", "))
        )),
    }
    t
}

/// Least room the URL keeps on the info line before the rest is cut.
const MIN_URL: usize = 12;

/// The line above the editor: what, where it really goes (when that is
/// not the URL the client wrote), from whom, since when. Fitted to `max`
/// cells: the URL is cut first (down to [`MIN_URL`]) so the real target
/// stays readable, then the line's tail.
fn info_line(s: &InterceptSummary, theme: &Theme, max: u16) -> Line<'static> {
    let (arrow, head) = match s.kind {
        InterceptKind::Request => ("→ ", columns::clean(&s.method)),
        InterceptKind::WsToServer => ("→ ", format!("ws:{} message to", columns::clean(&s.method))),
        InterceptKind::WsToClient => (
            "← ",
            format!("ws:{} message from", columns::clean(&s.method)),
        ),
        InterceptKind::Response => (
            "← ",
            match s.status {
                Some(code) => format!("{code} for {}", columns::clean(&s.method)),
                None => format!("response for {}", columns::clean(&s.method)),
            },
        ),
    };
    let url = columns::clean(&s.url);
    let note = target_note(s).map(|t| format!(" · to {t}"));
    let tail = format!(
        " · from {} · {}",
        s.client_addr,
        columns::clock(s.queued_at)
    );
    let others = columns::cells(arrow)
        + columns::cells(&head)
        + 1
        + note.as_deref().map_or(0, columns::cells)
        + columns::cells(&tail);
    let url_room = usize::from(max).saturating_sub(others).max(MIN_URL);
    let url = columns::fit(&url, u16::try_from(url_room).unwrap_or(u16::MAX));
    let mut spans = vec![
        Span::styled(arrow, theme.accented()),
        Span::styled(
            head,
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!(" {url}"), Style::default().fg(theme.text)),
    ];
    if let Some(note) = note {
        spans.push(Span::styled(note, Style::default().fg(theme.warn)));
    }
    spans.push(Span::styled(tail, theme.muted()));
    fit_line(Line::from(spans), max)
}

/// Cuts a styled line to `max` cells (the last span gets the `…`).
fn fit_line(line: Line<'static>, max: u16) -> Line<'static> {
    let mut left = usize::from(max);
    let mut out = Vec::new();
    for span in line.spans {
        let w = columns::cells(&span.content);
        if w <= left {
            left -= w;
            out.push(span);
            continue;
        }
        let cut = columns::fit(&span.content, u16::try_from(left).unwrap_or(0));
        out.push(Span::styled(cut, span.style));
        break;
    }
    Line::from(out)
}

/// The info line's plain text (the tree's value).
fn info_text(s: &InterceptSummary) -> String {
    info_line(s, &Theme::default(), u16::MAX)
        .spans
        .iter()
        .map(|sp| sp.content.as_ref())
        .collect()
}

/// The framing warning as a caveat (`! …`), naming `fix` (its live key)
/// when Fix Content-Length would cure it (C5). With the update on forward
/// on (`auto`) and the edit's length one it fixes, the caveat says what
/// forward will send instead (`Content-Length 5 → 12 on forward`, no `!`:
/// the framing will be right).
fn warning_text(loaded: &Loaded, fix: Option<&str>, auto: bool) -> Option<String> {
    if let (true, Some(u)) = (auto, loaded.length_update) {
        if loaded.warning.is_some() {
            return Some(format!("{} on forward", u.note()));
        }
    }
    loaded.warning.as_ref().map(|w| match fix {
        Some(k) if loaded.fixable => {
            let what = w.strip_suffix(WILL_CLOSE).unwrap_or(w);
            format!("! {what} · {k} fixes{WILL_CLOSE}")
        }
        _ => format!("! {w}"),
    })
}

/// The selected Pending row.
fn selected_style(theme: &Theme) -> Style {
    theme.selected()
}

/// `at`: the row index, its number's width and the `what` column's width.
fn queue_row(
    s: &InterceptSummary,
    at: (usize, usize, usize),
    selected: bool,
    edited: bool,
    width: u16,
    theme: &Theme,
) -> Line<'static> {
    let base = if selected {
        selected_style(theme)
    } else {
        Style::default().fg(theme.text)
    };
    let (i, digits, what_w) = at;
    let tint = |c| theme.tint(base, c, selected);
    let (arrow, what) = match s.kind {
        InterceptKind::Request => ("→", columns::clean(&s.method)),
        InterceptKind::WsToServer => ("→", format!("ws:{}", columns::clean(&s.method))),
        InterceptKind::WsToClient => ("←", format!("ws:{}", columns::clean(&s.method))),
        InterceptKind::Response => (
            "←",
            s.status
                .map_or_else(|| "resp".to_owned(), |c| c.to_string()),
        ),
    };
    let time = columns::clock(s.queued_at);
    let head = format!("{:>digits$} {arrow} ", i + 1);
    let what = columns::pad(&what, u16::try_from(what_w).unwrap_or(7), false);
    // Marker, edited mark, space, head, what, space, url, space, time.
    let fixed = 3 + columns::cells(&head) + what_w + 1 + 1 + time.len();
    let url_w = usize::from(width).saturating_sub(fixed);
    let url = columns::pad(
        &columns::clean(&s.url),
        u16::try_from(url_w).unwrap_or(0),
        false,
    );
    Line::from(vec![
        Span::styled(
            if selected { "▸" } else { " " },
            tint(theme.accent).add_modifier(Modifier::BOLD),
        ),
        // Unsent edits: the same `•` Recast's tab strip uses.
        Span::styled(
            if edited { "•" } else { " " },
            tint(theme.warn).add_modifier(Modifier::BOLD),
        ),
        Span::styled(" ", base),
        Span::styled(
            head,
            tint(if selected {
                theme.selection_fg
            } else {
                theme.text_muted
            }),
        ),
        Span::styled(what, base.add_modifier(Modifier::BOLD)),
        Span::styled(" ", base),
        Span::styled(url, base),
        Span::styled(" ", base),
        Span::styled(
            time,
            tint(if selected {
                theme.selection_fg
            } else {
                theme.text_muted
            }),
        ),
    ])
}
