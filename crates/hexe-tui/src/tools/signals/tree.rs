//! The Signals view as a semantic tree (`docs/ux/signals.md` §9): a pure
//! function of the view's state. Under the window root sits
//! `Lens(signals)` with the list (while the left bar does not hold it),
//! the two message regions, the row of verbs and, while open, the dialog.
//!
//! The same builder makes the dispatcher's tree ([`lens_tree`]) and the
//! frame's ([`build`]), so the drawing reads its titles and controls from
//! the nodes.
//!
//! **Chain.** The contexts along the focus path are the tool's focus
//! chain: the lens carries `oracle`, a message region `canary`, a message
//! `editor`; the list's come from [`super::LIST_CHAIN`].
//!
//! **Origins.** Token names, request lines and what a page reported are the
//! target's (`Origin::Target`). Nothing here is offered to agents but the
//! view switches, which only change what is shown.

use std::borrow::Cow;

use hexe_core::signals::Via;
use hexe_core::tree::{
    ActionKind, ActionName, ContextName, NodeId, NodeKey, NodeSpec, NodeState, Role, TreeText,
};

use super::actions::SignalsCmd;
use super::page::{self, act};
use super::shown::{Load, Subject};
use super::{text, Signals, BACK, PLANTED};
use crate::action::{Action, CanaryCmd, FindingsCmd, OastCmd};
use crate::engine::notice::OastAsk;
use crate::keymap::Context;
use crate::tools::proxy::columns;
use crate::ui::roles::message::{self, pair};

/// The two messages' names in the switch.
pub(super) const NAMES: pair::Names = pair::Names {
    first: "Planted",
    second: "Came back",
};
/// Most returns that get a tab each; more are stepped through.
const MAX_TABS: usize = 4;

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn ctx(c: Context) -> ContextName {
    ContextName::new(c.name())
}

/// Node ids the drawing places.
pub(super) struct Ids;

impl Ids {
    pub fn lens() -> NodeId {
        NodeId::root(&crate::dispatch::root_key()).child(&slot("signals"))
    }
    pub fn pane(pane: usize) -> NodeId {
        Self::lens().child(&slot(if pane == PLANTED { "planted" } else { "back" }))
    }
    pub fn message(pane: usize) -> NodeId {
        Self::pane(pane).child(&slot("message"))
    }
    /// The switch between the requests, or the returns.
    pub fn steps(pane: usize) -> NodeId {
        Self::pane(pane).child(&slot("steps"))
    }
    pub fn pair() -> NodeId {
        Self::lens().child(&pair::key())
    }
    pub fn verbs() -> NodeId {
        Self::lens().child(&slot("verbs"))
    }
    pub fn empty() -> NodeId {
        Self::lens().child(&slot("empty"))
    }
    /// What stands in the empty view while Oracle was kept off.
    pub fn off() -> NodeId {
        Self::lens().child(&slot("off"))
    }
    pub fn ask_again() -> NodeId {
        Self::off().child(&slot("consent"))
    }
    pub fn dialog() -> NodeId {
        Self::lens().child(&slot("dialog"))
    }
}

/// How the frame lays the view out.
#[derive(Debug, Clone, Copy)]
pub(super) struct Look {
    /// The left bar draws the list.
    pub rail: bool,
    /// One message at a time.
    pub one: bool,
}

/// The tree and its resolve table.
pub(super) struct Built {
    pub spec: NodeSpec,
    pub resolve: Vec<(NodeId, ActionName, Action)>,
}

/// The view's subtree.
pub(super) fn build(t: &Signals, look: Look, show_focus: bool) -> Built {
    let mut resolve = Vec::new();
    let r = &mut resolve;
    let mut lens = NodeSpec::new(
        slot("signals"),
        Role::Lens(Cow::Borrowed("signals")),
        TreeText::hexe("Signals"),
    )
    .context(ctx(Context::Oracle));
    if !look.rail {
        let keys = show_focus && t.on_page() && t.field.is_none();
        let at = Ids::lens();
        lens = lens
            .child(page::filter_node(t, at, keys && t.page.typing, r))
            .child(
                NodeSpec::new(slot("count"), Role::Status, TreeText::hexe("Listed"))
                    .value(TreeText::hexe(text::count(t))),
            )
            .child(page::list_node(t, at, false, keys && !t.page.typing, r));
    }
    if t.is_empty() {
        let line = if t.loaded {
            text::EMPTY[0]
        } else {
            "Reading…"
        };
        lens = lens.child(
            NodeSpec::new(slot("empty"), Role::Status, TreeText::hexe("Signals"))
                .value(TreeText::hexe(line)),
        );
        if let (true, Some(why)) = (t.loaded, text::kept_off(t)) {
            lens = lens.child(kept_off(t, why, r));
        }
    } else {
        let shown = t.panes.shown_in(&[PLANTED, BACK]);
        if look.one {
            lens = lens.child(pair::node_named(
                NAMES,
                Ids::lens(),
                shown == BACK,
                r,
                hexe_core::tree::AgentExposure::Read,
                false,
            ));
        }
        for pane in [PLANTED, BACK] {
            let mut region = region(t, pane, show_focus, r);
            if look.one && pane != shown {
                region = region.state(NodeState::HIDDEN);
            }
            lens = lens.child(region);
        }
        lens = lens.child(verbs(t, r));
    }
    if let Some(dialog) = dialog(t, show_focus, r) {
        lens = lens.child(dialog);
    }
    if let Some(form) = super::response::node_if(t, r) {
        lens = lens.child(form);
    }
    Built {
        spec: lens,
        resolve,
    }
}

/// Oracle is off after a no: which question it was, and the button that
/// asks it again. With tokens in the list the context line has the button.
fn kept_off(t: &Signals, why: String, resolve: &mut Vec<(NodeId, ActionName, Action)>) -> NodeSpec {
    let why = match &t.oracle.last_ask {
        Some(OastAsk::Provider { plugin, .. }) => TreeText::plugin(plugin.as_str(), why),
        _ => TreeText::hexe(why),
    };
    let again = act(
        resolve,
        Ids::ask_again(),
        Action::Oast(OastCmd::AskAgain),
        ActionKind::Primary,
    );
    NodeSpec::new(slot("off"), Role::Group, TreeText::hexe("Oracle is off"))
        .value(why)
        .child(
            NodeSpec::new(slot("consent"), Role::Button, TreeText::hexe("Turn on…")).action(again),
        )
}

/// A message region: its title, the switch between its requests or
/// returns, and the message or what stands in its place.
fn region(
    t: &Signals,
    pane: usize,
    show_focus: bool,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    let focused = show_focus && t.field.is_none() && !t.on_page() && t.panes.focus() == pane;
    let (key, label) = if pane == PLANTED {
        ("planted", NAMES.first)
    } else {
        ("back", NAMES.second)
    };
    let mut region = NodeSpec::new(slot(key), Role::Region, TreeText::hexe(label))
        .value(TreeText::target(text::title(t, pane)))
        .context(ctx(Context::Canary));
    if let Some(steps) = steps(t, pane, resolve) {
        region = region.child(steps);
    }
    let id = Ids::message(pane);
    let shown = t.shown(pane);
    if let Some(p) = shown.pane() {
        let mut own = Vec::new();
        let spec = message::spec(
            p,
            slot("message"),
            label,
            id,
            focused,
            &t.exchange(pane),
            &mut own,
        );
        // Both regions may hold a request: a press names its region.
        resolve.extend(own.into_iter().map(|(at, name, a)| {
            let a = in_pane(pane, &a).unwrap_or(a);
            (at, name, a)
        }));
        return region.child(spec);
    }
    let mut state = NodeState::FOCUSABLE | NodeState::READ_ONLY;
    if focused {
        state |= NodeState::FOCUSED;
    }
    let mut doc = NodeSpec::new(slot("message"), Role::Document, TreeText::hexe(label))
        .context(ctx(Context::Editor))
        .state(state);
    doc = match (&shown.subject, &t.sighting) {
        (Subject::Sighting(_), Some(s)) => doc
            .value(TreeText::target(columns::clean(&s.snippet)))
            .description(TreeText::target(columns::clean(&s.url))),
        // The request's own line may hold a secret in its path.
        _ if shown.load == Load::Gone => doc.value(TreeText::hexe(
            text::missing(t, pane)
                .into_iter()
                .next()
                .unwrap_or_default(),
        )),
        _ => {
            let mut lines = text::missing(t, pane);
            if pane == PLANTED {
                lines.extend(text::candidates(t, false));
            }
            doc.value(TreeText::target(lines.join(" · ")))
        }
    };
    region.child(doc)
}

/// A message view or find-bar press as one that names its region; `None`
/// for any other action.
pub(super) fn in_pane(pane: usize, action: &Action) -> Option<Action> {
    matches!(action, Action::MessageView { .. } | Action::PaneFind { .. }).then(|| {
        Action::Signals(SignalsCmd::InPane {
            pane,
            action: Box::new(action.clone()),
        })
    })
}

/// The switch between several requests, or several returns: a tab each
/// while they are few, else `‹ 3 of 16 ›`.
fn steps(
    t: &Signals,
    pane: usize,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> Option<NodeSpec> {
    let card = t.card()?;
    let id = Ids::steps(pane);
    let returns = t.returns();
    let (at, n, label, prev, next) = if pane == PLANTED {
        (
            // None is shown when it is not sure which one: `– of 3`.
            t.selected_plant(),
            card.plants.len(),
            "Requests with this token",
            SignalsCmd::RequestPrev,
            SignalsCmd::RequestNext,
        )
    } else {
        (
            Some(t.selected_return()?.0),
            returns.len(),
            "Returns",
            SignalsCmd::ReturnPrev,
            SignalsCmd::ReturnNext,
        )
    };
    if n == 0 || (n == 1 && at.is_some()) {
        return None;
    }
    let calls = returns.iter().all(|i| {
        card.returns
            .get(*i)
            .is_some_and(|r| matches!(r.via, Via::Callback { .. }))
    });
    if pane == BACK && calls && n <= MAX_TABS {
        let mut list = NodeSpec::new(slot("steps"), Role::TabList, TreeText::hexe(label));
        for (i, ret) in returns
            .iter()
            .filter_map(|i| card.returns.get(*i))
            .enumerate()
        {
            let key = NodeKey::Slot(Cow::Owned(format!("return-{i}")));
            let action = act(
                resolve,
                id.child(&key),
                Action::Signals(SignalsCmd::Return(i)),
                ActionKind::Primary,
            );
            let mut tab = NodeSpec::new(key, Role::Tab, TreeText::hexe(text::return_word(t, ret)))
                .action(action);
            if at == Some(i) {
                tab = tab.state(NodeState::SELECTED);
            }
            list = list.child(tab);
        }
        return Some(list);
    }
    let mut group = NodeSpec::new(slot("steps"), Role::Group, TreeText::hexe(label)).value(
        TreeText::hexe(at.map_or_else(|| format!("– of {n}"), |at| format!("{} of {n}", at + 1))),
    );
    for (key, label, cmd) in [("prev", "‹", prev), ("next", "›", next)] {
        let action = act(
            resolve,
            id.child(&slot(key)),
            Action::Signals(cmd),
            ActionKind::Primary,
        );
        group = group
            .child(NodeSpec::new(slot(key), Role::Button, TreeText::hexe(label)).action(action));
    }
    Some(group)
}

/// The row of verbs under the messages: those that can run.
fn verbs(t: &Signals, resolve: &mut Vec<(NodeId, ActionName, Action)>) -> NodeSpec {
    let mut group = NodeSpec::new(slot("verbs"), Role::Group, TreeText::hexe("Actions"));
    // K10: for a payload, editing the link's response stands first. Where it
    // cannot be done the button stays, disabled, carrying the reason; a press
    // still says why (`signals.md` §12).
    if t.card()
        .is_some_and(|c| super::payload_of(&c.key.token).is_some())
    {
        let id = Ids::verbs().child(&slot("edit_response"));
        let action = act(
            resolve,
            id,
            Action::Oast(OastCmd::EditResponse),
            ActionKind::Primary,
        );
        let mut btn = NodeSpec::new(
            slot("edit_response"),
            Role::Button,
            TreeText::hexe("Edit Oracle's Response"),
        )
        .action(action);
        if let Err(why) = t.response_reason() {
            btn = btn.state(NodeState::DISABLED).value(TreeText::hexe(why));
        }
        group = group.child(btn);
    }
    let planted = t.exchange(PLANTED);
    let back = t.exchange(BACK);
    let hit = t.shown_return().is_some();
    let list = [
        (
            "traffic",
            "Show in Traffic",
            Action::ShowInTraffic,
            planted.history.is_some() || back.history.is_some(),
        ),
        (
            "recast",
            "Send to Recast",
            Action::SendToRecast,
            hit && (planted.request.is_some() || back.request.is_some()),
        ),
        (
            "finding",
            "Create finding",
            Action::Findings(FindingsCmd::CreateFrom),
            hit,
        ),
        (
            "copy",
            "Copy again",
            Action::Canary(CanaryCmd::Copy),
            !hit && t.card().is_some(),
        ),
    ];
    for (key, label, action, on) in list {
        if on {
            let id = Ids::verbs().child(&slot(key));
            let action = act(resolve, id, action, ActionKind::Primary);
            group = group.child(
                NodeSpec::new(slot(key), Role::Button, TreeText::hexe(label)).action(action),
            );
        }
    }
    group
}

/// The one-line dialog.
fn dialog(
    t: &Signals,
    show_focus: bool,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> Option<NodeSpec> {
    let field = t.field.as_ref()?;
    let mut state = NodeState::FOCUSABLE;
    if show_focus {
        state |= NodeState::FOCUSED;
    }
    let mut dialog = NodeSpec::new(slot("dialog"), Role::Dialog, TreeText::hexe(field.title()))
        .state(NodeState::MODAL)
        .child(
            NodeSpec::new(
                slot("field"),
                Role::TextInput,
                TreeText::hexe(field.prompt()),
            )
            .value(TreeText::hexe(field.text.text().to_owned()))
            .context(ctx(Context::TextInput))
            .state(state),
        );
    for (key, label, action) in [
        ("confirm", field.verb(), Action::Confirm),
        ("cancel", "Cancel", Action::Cancel),
    ] {
        let id = Ids::dialog().child(&slot(key));
        let action = act(resolve, id, action, ActionKind::Primary);
        dialog = dialog
            .child(NodeSpec::new(slot(key), Role::Button, TreeText::hexe(label)).action(action));
    }
    Some(dialog)
}

/// The dispatcher's subtree ([`crate::tools::ToolView::tree`]): the last
/// frame's layout, focus as logic.
pub(super) fn lens_tree(t: &Signals) -> crate::dispatch::LensTree {
    let look = Look {
        rail: t.page.on_rail,
        one: t.one,
    };
    let built = build(t, look, true);
    crate::dispatch::LensTree {
        spec: built.spec,
        resolve: built.resolve,
    }
}
