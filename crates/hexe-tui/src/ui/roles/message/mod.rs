//! The `RequestView` / `ResponseView` custom widget (§10.3): the message
//! editor of the node's [`PaintItem::Editor`] payload, drawn into the rect
//! the layout gave the node's content. Focus is the node's `FOCUSED`
//! state; the bytes come from the payload, never from the node's (capped,
//! summarised) value.

//!
//! The role is one component (`docs/design/roles/message.md`): a tool
//! holds a [`Pane`] per shown message and supplies an [`Exchange`]; the
//! node ([`spec`]), the keys and mouse ([`Pane::handle`]), the drawing
//! ([`draw_pane`], [`draw_switch`], [`draw_status`]) and the menu
//! ([`menu`]) are the role's, the same in every view.

use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, NodeAction, NodeId, NodeKey, NodeSpec,
    NodeState, Role, TreeText,
};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Span;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::{Actions, Paint, PaintItem, Part};
use crate::action::{Action, ViewCmd};
use crate::editor::EditorView;
use crate::hit::{HitMap, HitTarget};
use crate::keymap::Context;
use crate::menu::{Entry, Item, Menu};
use crate::theme::Theme;
use crate::tree::{Node, Tree};

pub mod find;
pub mod pair;
mod pane;
#[cfg(test)]
pub(crate) mod tests;
pub mod vim;

pub use find::Find;
pub use pane::{Exchange, Kind, Pane, VIEW_CAP};

/// Draws `node`'s message into `rect` (the pane's content; the layout
/// records the pane itself); `None` when the node has no editor payload
/// (nothing is drawn then).
pub fn draw(
    node: &Node,
    rect: Rect,
    paint: &Paint<'_>,
    buf: &mut Buffer,
    theme: &Theme,
) -> Option<EditorView> {
    let Some(PaintItem::Editor(editor)) = paint.get(node.id) else {
        return None;
    };
    Some(editor.render(rect, buf, theme, node.state.contains(NodeState::FOCUSED)))
}

/// The editor of `node`'s payload (a message pane's status, its brief
/// view), if it has one.
pub fn editor<'a>(node: &Node, paint: &Paint<'a>) -> Option<&'a crate::editor::Editor> {
    match paint.get(node.id)? {
        PaintItem::Editor(e) => Some(e),
        _ => None,
    }
}

/// The key of a message node's view switch.
fn view_key() -> NodeKey {
    NodeKey::slot("view")
}

/// The node of `pane` under `key` (its id is `id`): `ResponseView` or
/// `RequestView` by what it holds (a `Document` for bytes that are no HTTP
/// message), its state, the `editor` context, its summary as the value
/// (`Origin::Target`), the view switch as a `TabList`, and the verbs the
/// exchange `ex` can run. Every verb is `agent = never` (rule 10); the
/// view switch is `read`. The tool appends its own actions and children.
pub fn spec(
    pane: &Pane,
    key: NodeKey,
    label: &str,
    id: NodeId,
    focused: bool,
    ex: &Exchange,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    let read_only = pane.editor().options().read_only || pane.brief();
    let role = match pane.kind() {
        Kind::Bytes => Role::Document,
        Kind::Http if pane.response() => Role::ResponseView,
        Kind::Http => Role::RequestView {
            editable: !read_only,
        },
    };
    let mut state = NodeState::FOCUSABLE;
    // While a field of the bottom bar has the keys, it carries the focus.
    if focused && !pane.typing() {
        state |= NodeState::FOCUSED;
    }
    if read_only {
        state |= NodeState::READ_ONLY;
    }
    let mut node = NodeSpec::new(key, role, TreeText::hexe(label))
        .state(state)
        .context(ContextName::new(Context::Editor.name()));
    if !pane.loaded() {
        return node;
    }
    if pane.kind() == Kind::Http {
        node = node.value(crate::tools::traffic_view::summary(pane.editor().message()));
        // The exchange's request in the graph: the node gets HEXE's pivot
        // (`graph.pivot_open`) from the dispatcher's finishing pass.
        if let Some(id) = ex.history {
            node = node.entity(hexe_core::graph::view::EntityRef::Node(
                hexe_core::graph::NodeId::Request(id),
            ));
        }
    }
    for action in verbs(pane, ex) {
        resolve.push((id, ActionName::new(action.id()), action.clone()));
        node = node.action(NodeAction::new(
            action.id(),
            action.title(),
            ActionKind::Secondary,
        ));
    }
    node = node.child(switch_node(id, pane.switch(), resolve));
    // The bottom bar, after the switch (reading order: the rule, the
    // message, its last row): the find field and the size (and time).
    for child in find::nodes(
        pane.find(),
        &pane.meta(),
        id,
        focused,
        pane.response(),
        pane.editable(),
        resolve,
    ) {
        node = node.child(child);
    }
    node
}

/// The view switch of the message node `id` as its `TabList`: each item
/// (label, node action id, the action a press runs, lit).
pub fn switch_node(
    id: NodeId,
    items: Vec<(&'static str, &'static str, Action, bool)>,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    let list_id = id.child(&view_key());
    let mut list = NodeSpec::new(view_key(), Role::TabList, TreeText::hexe("View"));
    for (label, name, action, on) in items {
        let tab_key = NodeKey::slot(label);
        resolve.push((list_id.child(&tab_key), ActionName::new(name), action));
        let mut tab = NodeSpec::new(tab_key, Role::Tab, TreeText::hexe(label)).action(
            NodeAction::new(name, view_title(name), ActionKind::Primary).agent(AgentExposure::Read),
        );
        if on {
            tab = tab.state(NodeState::SELECTED);
        }
        list = list.child(tab);
    }
    list
}

/// A view switch item's title: its keymap action's.
fn view_title(name: &'static str) -> &'static str {
    Action::from_id(name).map_or(name, |a| a.title())
}

/// The verbs a message node offers, in menu order: what `ex` can run,
/// then the selection verbs, Save to file and the Space menu. Bytes that
/// are no HTTP message get no send-to and no save: there is no request
/// to preload and no message to split into parts.
fn verbs(pane: &Pane, ex: &Exchange) -> Vec<Action> {
    let mut v = Vec::new();
    let http = pane.kind() == Kind::Http;
    if http && ex.request.is_some() && ex.target.is_some() {
        v.extend([Action::SendToRecast, Action::SendToRitual]);
    }
    if http {
        v.extend([Action::SendToTransmuter, Action::SendToScry]);
    }
    if ex.history.is_some() {
        v.push(Action::ShowInTraffic);
    }
    if http && ex.has(pane.response()) {
        v.push(save_whole(pane));
    }
    v.push(Action::Shell(crate::shell::quick_menu::ShellCmd::SpaceMenu));
    v
}

/// Save this pane's side to a file, whole (`save.request` /
/// `save.response`): the one save verb on a message node. The other
/// parts are rows of the menu's Save to file group.
fn save_whole(pane: &Pane) -> Action {
    Action::Save(crate::action::SaveCmd {
        response: pane.response(),
        part: hexe_core::http::save::SavePart::Whole,
    })
}

/// The context menu of a message pane (and so the Space menu's Act
/// group): the tool's `own` rows, the shared editor rows (send to a tool,
/// the selection verbs, clipboard, copy-as, view toggles), Show in
/// Traffic and the view switch; anchored at the caret.
pub fn menu(pane: &Pane, ex: &Exchange, own: Vec<Entry>) -> Menu {
    let mut entries = own;
    if !entries.is_empty() {
        entries.push(Entry::Separator);
    }
    let blocked = (pane.kind() != Kind::Http || ex.request.is_none() || ex.target.is_none())
        .then_some("no request to send");
    entries.extend(crate::menu::editor_entries(pane.editor(), blocked));
    entries.push(Entry::Separator);
    entries.push(
        Item::new(Action::ShowInTraffic)
            .label("Show in Traffic")
            .enabled_if(ex.history.is_some(), "not in Traffic")
            .into(),
    );
    if pane.kind() == Kind::Http && ex.has(pane.response()) {
        entries.push(crate::action::SaveCmd::menu(pane.response()));
    }
    for (label, _, action, on) in pane.switch() {
        entries.push(
            Item::new(action)
                .label(format!("View: {label}"))
                .checked(on)
                .into(),
        );
    }
    let m = Menu::new(entries);
    match pane.editor().caret_cell().filter(|_| !pane.brief()) {
        Some(p) => m.at(p),
        None => m,
    }
}

/// Draws `pane` as `node`'s content in `rect` and records it in the
/// layout map: the brief view, else the editor's view of the bytes (the
/// terminal caret set while the node is `FOCUSED`). Returns the editor's
/// view for the host's layout note (`None` for the brief view).
pub fn draw_pane(
    tree: &Tree,
    node: &Node,
    pane: &Pane,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Option<EditorView> {
    if rect.is_empty() {
        return None;
    }
    // The bottom bar takes the last row (two while an editable message's
    // find is open); the message gets the rest.
    let rect = if pane.loaded() {
        let look = find::Look {
            meta: pane.meta(),
            editable: pane.editable(),
            side: (pane.response()).into(),
            focused: bar_focused(tree, node),
            past_view: pane.find().past_view(pane.editor()),
        };
        find::draw(pane.find(), node.id, &look, rect, frame, hits, theme)
    } else {
        rect
    };
    hits.place(rect, node.id, Part::Body);
    let focused = node.state.contains(NodeState::FOCUSED);
    if pane.brief() {
        let (fold, scroll) = pane.brief_at();
        let d =
            crate::tools::brief::draw(pane.editor(), fold, scroll, rect, frame.buffer_mut(), theme);
        if let Some(r) = d.fold {
            // The fold line opens the raw view.
            hits.push(
                r,
                HitTarget::Button(Box::new(Action::MessageView {
                    response: false,
                    view: ViewCmd::Raw,
                })),
            );
        }
        return None;
    }
    let view = pane
        .editor()
        .render(rect, frame.buffer_mut(), theme, focused);
    if focused {
        if let Some(pos) = view.cursor {
            frame.set_cursor_position(pos);
        }
    }
    Some(view)
}

/// True when a field of `node`'s bottom bar has the focus in `tree` (the
/// find field, or its replace field).
pub fn bar_focused(tree: &Tree, node: &Node) -> bool {
    tree.children(node)
        .iter()
        .find(|n| n.role == Role::SearchBox)
        .is_some_and(|bar| {
            bar.state.contains(NodeState::FOCUSED)
                || tree
                    .children(bar)
                    .iter()
                    .any(|c| c.state.contains(NodeState::FOCUSED))
        })
}

/// Draws `node`'s view switch right-aligned in the free run of the rule
/// on the top row of `rect` (the pane), each item placed as its `Tab`
/// node. It gives way: `pretty` goes first (unless it is on), and nothing
/// is drawn when the run is still too short.
pub fn draw_switch(
    tree: &Tree,
    node: &Node,
    actions: &Actions<'_>,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let Some(list) = tree
        .children(node)
        .iter()
        .find(|n| n.role == Role::TabList && n.key == view_key())
    else {
        return;
    };
    let all: Vec<&Node> = tree.children(list).iter().collect();
    let kept = |t: &&Node| {
        t.label.text != crate::tools::peek::PRETTY || t.state.contains(NodeState::SELECTED)
    };
    let fewer: Vec<&Node> = all.iter().copied().filter(kept).collect();
    let fitted = [all, fewer].into_iter().find_map(|tabs| {
        let labels: Vec<&str> = tabs.iter().map(|t| t.label.text.as_str()).collect();
        let w = crate::tools::peek::switch_width(&labels);
        let slot = crate::tools::border::rule_slot(rect, frame.buffer_mut(), w)?;
        Some((tabs, slot))
    });
    let Some((tabs, slot)) = fitted else {
        return;
    };
    let mut x = slot.x;
    for tab in tabs {
        let text = format!(" {} ", tab.label.text);
        let tw = crate::ui::width(&text);
        let style = if tab.state.contains(NodeState::SELECTED) {
            theme.active_subtab()
        } else {
            theme.muted()
        };
        let r = Rect::new(x, slot.y, tw, 1);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), r);
        let press = actions
            .of_kind(tab, ActionKind::Primary)
            .map(|a| HitTarget::Button(Box::new(a.clone())));
        hits.place_node(r, tab.id, Part::Body, press);
        x = x.saturating_add(tw);
    }
}

/// Draws `pane`'s status and caveat (the 256 KiB cut, the decoded view)
/// in the bottom border of `rect` (the pane). The brief view has none.
pub fn draw_status(
    node: &Node,
    pane: &Pane,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    if pane.brief() || !pane.loaded() {
        return;
    }
    crate::tools::border::editor_status(
        &pane.editor().status(),
        pane.caveat(),
        node.state.contains(NodeState::FOCUSED),
        rect,
        frame.buffer_mut(),
        hits,
        theme,
    );
}
