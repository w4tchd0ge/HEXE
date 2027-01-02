//! Replay as as a semantic tree (`docs/ux/replay-as.md` §9): one pure
//! builder for the dispatcher ([`lens_tree`]) and the frame ([`build`]).
//! No credential is in a node, and no action is offered to agents.

use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, NodeAction, NodeId, NodeKey, NodeSpec,
    NodeState, Role, TreeText,
};

use super::{form, Replay, COLUMNS, REQUEST, TABLE, VERBS};
use crate::action::Action;
use crate::dispatch::LensTree;
use crate::keymap::Context;
use crate::tools::proxy::columns;
use crate::ui::roles::table_state::Fitted;

/// Node ids the drawing places.
pub(super) struct Ids;

impl Ids {
    pub fn lens() -> NodeId {
        NodeId::root(&crate::dispatch::root_key()).child(&NodeKey::slot("replay"))
    }
    pub fn at(key: &'static str) -> NodeId {
        Self::lens().child(&NodeKey::slot(key))
    }
    pub fn table() -> NodeId {
        Self::at("identities")
    }
    pub fn verbs() -> NodeId {
        Self::at("verbs")
    }
    pub fn form() -> NodeId {
        Self::at("form")
    }
}

/// `action` on node `id`, never an agent's.
pub(super) fn act(
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
    id: NodeId,
    action: Action,
    kind: ActionKind,
) -> NodeAction {
    let name = action.id();
    let a = NodeAction::new(name, action.title(), kind).agent(AgentExposure::Never);
    resolve.push((id, ActionName::new(name), action));
    a
}

/// What a frame lays out.
#[derive(Default)]
pub(super) struct Frame {
    /// The table's columns (`None`: nothing hidden).
    pub fitted: Option<Fitted>,
    /// Rows of the table's window.
    pub height: usize,
}

/// The view's subtree and its resolve table.
pub(super) fn build(t: &Replay, f: &Frame, show_focus: bool) -> LensTree {
    let mut resolve = Vec::new();
    let on = |pane: usize| show_focus && t.form.is_none() && t.panes.focus() == pane;
    let mut place = NodeSpec::new(
        NodeKey::slot("replay"),
        Role::Lens(std::borrow::Cow::Borrowed("replay")),
        TreeText::hexe("Replay as"),
    )
    .child(
        NodeSpec::new(
            NodeKey::slot("request"),
            Role::Region,
            TreeText::hexe("Replay as"),
        )
        .value(TreeText::target(t.headline())),
    );
    // The form keeps its keys to itself (as `focus_chain`).
    if t.form.is_none() {
        place = place.context(ContextName::new(Context::Replay.name()));
    }
    if t.shown.is_none() {
        let mut empty = NodeSpec::new(
            NodeKey::slot("empty"),
            Role::Status,
            TreeText::hexe(t.status_lines().first().cloned().unwrap_or_default()),
        )
        .state(NodeState::FOCUSABLE)
        .context(ContextName::new(Context::List.name()));
        if show_focus && t.form.is_none() {
            empty = empty.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
        }
        return LensTree {
            spec: place.child(empty),
            resolve,
        };
    }
    // What the view does, wherever its keys are: the palette leads with it.
    if t.form.is_none() {
        for cmd in t.own_commands() {
            let action = Action::Replay(cmd);
            place = place.action(act(
                &mut resolve,
                Ids::lens(),
                action,
                ActionKind::Secondary,
            ));
        }
    }
    place = place.child(t.table.node(
        Ids::table(),
        NodeKey::slot("identities"),
        "Identities",
        COLUMNS,
        f.fitted.as_ref(),
        f.height,
        on(TABLE),
        |n| t.row(n),
        &mut resolve,
    ));
    let mut bar = NodeSpec::new(
        NodeKey::slot("verbs"),
        Role::Toolbar,
        TreeText::hexe("Actions"),
    )
    .context(ContextName::new(Context::List.name()));
    for (i, v) in t.verbs().into_iter().enumerate() {
        let id = Ids::verbs().child(&NodeKey::slot(v.key));
        let kind = if i == 0 {
            ActionKind::Primary
        } else {
            ActionKind::Secondary
        };
        let mut b = NodeSpec::new(NodeKey::slot(v.key), Role::Button, TreeText::hexe(v.label))
            .action(act(&mut resolve, id, Action::Replay(v.cmd), kind));
        let mut state = NodeState::FOCUSABLE;
        if let Err(why) = v.enabled {
            state |= NodeState::DISABLED;
            b = b.description(TreeText::hexe(why));
        }
        if on(VERBS) && t.verb == i {
            state |= NodeState::FOCUSED;
        }
        bar = bar.child(b.state(state));
    }
    place = place.child(bar);
    for (pane, key, label) in [
        (REQUEST, "sent", "Request"),
        (REQUEST + 1, "answer", "Answer"),
    ] {
        let mut state = NodeState::FOCUSABLE | NodeState::READ_ONLY;
        if on(pane) {
            state |= NodeState::FOCUSED;
        }
        place = place.child(
            NodeSpec::new(NodeKey::slot(key), Role::Document, TreeText::hexe(label))
                .value(TreeText::hexe(t.pane_title(pane)))
                .description(TreeText::target(note(t, pane)))
                .context(ContextName::new(Context::Editor.name()))
                .state(state),
        );
    }
    if let Some(f) = &t.form {
        place = place.child(form::Form::node(f, &mut resolve));
    }
    LensTree {
        spec: place,
        resolve,
    }
}

/// The subtree for the dispatcher: the last window, focus as logic.
pub(super) fn lens_tree(t: &Replay) -> LensTree {
    let f = Frame {
        fitted: None,
        height: t.body.map_or(0, |r| usize::from(r.height)),
    };
    build(t, &f, true)
}

/// The lines under a pane's title.
fn note(t: &Replay, pane: usize) -> String {
    let note = columns::clean(&t.pane_note(pane));
    if t.lists(pane) {
        format!("{note}\n{}", super::REFERENCE)
    } else {
        note
    }
}
