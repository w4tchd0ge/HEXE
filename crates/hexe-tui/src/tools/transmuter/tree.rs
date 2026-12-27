//! Transmuter's semantic tree (ST5, `docs/arch/semantic-tree.md` §16
//! WP-T5, schema in `docs/ux/transmuter.md` "Tree schema"): a pure
//! function of the tool's state. Under the window root sits
//! `Place(transmuter)`; the panels view hangs its panels under it (each
//! with its bar as a `Toolbar` and the `✕` that removes the transform
//! that made it), plus the `▲` / `▼` rows while the stack scrolls; the
//! recipe view is built by [`super::recipe::tree`].
//!
//! Beside the [`NodeSpec`] the builder returns the resolve table (§7:
//! node id + action name → [`Action`]); every control resolves to the very
//! `Action` its click region carried before the port, so the mouse, keys
//! and the palette behave as they did. The frame builds the same tree
//! ([`Nodes`]) and places each control, panel and row at the rect it
//! draws it in.
//!
//! **Chain.** The focus path's contexts are the view's pane chain exactly
//! (pinned in the tests): a panel adds `editor`, the place `transmuter`
//! (`transmuter_recipe` in the recipe view).
//!
//! **Origins (§12).** Panel bytes are never in the tree; a panel's value
//! is its title (transform, size, state: HEXE's words). A panel's view
//! switch (text / hex / JWT) is how it shows what it holds, so agents may
//! read it; nothing else is offered to agents.

use std::borrow::Cow;

use hexe_core::tree::{
    ActionKind, ActionName, ContextName, NodeAction, NodeId, NodeKey, NodeSpec, NodeState, Role,
    TreeText,
};

use super::actions::{PanelCmd, PanelView, TransmuterCmd};
use super::render::{bar_items, title};
use super::{window, Panel, State, Transmuter, TxView};
use crate::action::Action;
use crate::keymap::Context;
pub(crate) use crate::tools::lens_tree::Nodes;
use crate::ui::roles::message::find;

/// The resolve table as the builder grows it.
pub(crate) type Resolve = Vec<(NodeId, ActionName, Action)>;

/// One frame's (or the dispatcher's) Transmuter tree.
pub(crate) struct Built {
    /// The window root with `Place(transmuter)` its only child.
    pub spec: NodeSpec,
    /// Every node action and the [`Action`] it resolves to.
    pub resolve: Resolve,
}

impl Built {
    /// The frame's tree and table ([`Nodes`]).
    pub(crate) fn nodes(self) -> Nodes {
        Nodes::new(self.spec, self.resolve)
    }
}

pub(crate) fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

pub(crate) fn owned(s: String) -> NodeKey {
    NodeKey::Slot(Cow::Owned(s))
}

pub(crate) fn ctx(c: Context) -> ContextName {
    ContextName::new(c.name())
}

/// `action` on node `id`, named `name` (its keymap id, or the click's
/// `mouse.*` id) and labelled `label`; agents get it only when
/// [`crate::shell::tree::exposure`] reads it as a view switch.
pub(crate) fn act(
    resolve: &mut Resolve,
    id: NodeId,
    label: &'static str,
    action: Action,
    kind: ActionKind,
) -> NodeAction {
    let name = action.id();
    let agent = crate::shell::tree::exposure(&action);
    resolve.push((id, ActionName::new(name), action));
    NodeAction::new(name, label, kind).agent(agent)
}

/// The ids the renderer places nodes by.
pub(crate) struct Ids;

impl Ids {
    /// `Place(transmuter)`.
    pub fn place() -> NodeId {
        NodeId::root(&crate::dispatch::root_key()).child(&slot("transmuter"))
    }

    /// Panel `i` (`input`, `output-1`, …).
    pub fn panel(i: usize) -> NodeId {
        Self::place().child(&panel_key(i))
    }

    /// Panel `i`'s bar button for `cmd`.
    pub fn bar_button(i: usize, cmd: PanelCmd) -> NodeId {
        Self::panel(i)
            .child(&slot("bar"))
            .child(&slot(button_key(cmd)))
    }

    /// Panel `i`'s `✕`.
    pub fn remove(i: usize) -> NodeId {
        Self::panel(i).child(&slot("remove"))
    }

    /// The `▲ n more above` row.
    pub fn above() -> NodeId {
        Self::place().child(&slot("above"))
    }

    /// The `▼ n more below` row.
    pub fn below() -> NodeId {
        Self::place().child(&slot("below"))
    }
}

fn panel_key(i: usize) -> NodeKey {
    if i == 0 {
        slot("input")
    } else {
        owned(format!("output-{i}"))
    }
}

/// A bar button's slot name.
fn button_key(cmd: PanelCmd) -> &'static str {
    use super::actions::Picker;
    match cmd {
        PanelCmd::View(PanelView::Text) => "text",
        PanelCmd::View(PanelView::Hex) => "hex",
        PanelCmd::View(PanelView::Jwt) => "jwt",
        PanelCmd::Picker(Picker::Decode) => "decode",
        PanelCmd::Picker(Picker::Encode) => "encode",
        PanelCmd::Picker(Picker::Hash) => "hash",
        PanelCmd::Smart => "smart",
        PanelCmd::Remove => "remove",
        PanelCmd::Focus => "focus",
        // The find bar's nodes have the role's own keys.
        PanelCmd::Find(_) => "find",
    }
}

/// What a bar button is called (its long label, the tree's).
fn button_label(cmd: PanelCmd) -> &'static str {
    use super::actions::Picker;
    match cmd {
        PanelCmd::View(PanelView::Text) => "Text",
        PanelCmd::View(PanelView::Hex) => "Hex",
        PanelCmd::View(PanelView::Jwt) => "JWT",
        PanelCmd::Picker(Picker::Decode) => "Decode as",
        PanelCmd::Picker(Picker::Encode) => "Encode as",
        PanelCmd::Picker(Picker::Hash) => "Hash with",
        PanelCmd::Smart => "Smart decode",
        PanelCmd::Remove => "Remove transform",
        PanelCmd::Focus => "Show panel",
        PanelCmd::Find(cmd) => cmd.meta().1,
    }
}

/// A click on panel `i`.
pub(crate) fn on(i: usize, cmd: PanelCmd) -> Action {
    Action::Transmuter(TransmuterCmd::On {
        panel: u8::try_from(i).unwrap_or(u8::MAX),
        cmd,
    })
}

/// Transmuter's tree. `show_focus`: mark the focused node `FOCUSED` (the
/// dispatcher always does; focus is logic, §8). `height`: the panels
/// view's body rows (the frame's, or the last frame's for the
/// dispatcher), which decide the window over the panels; `bar`: each
/// panel's bar width (`None`: no layout, every button shown);
/// `recipe_shown`: which recipe panes the frame draws (`None`: no layout).
pub(crate) fn build(
    t: &Transmuter,
    show_focus: bool,
    height: u16,
    bar: Option<&dyn Fn(usize) -> u16>,
    recipe_shown: Option<[bool; 4]>,
) -> Built {
    let mut resolve = Vec::new();
    let place = match t.view {
        TxView::Recipe => {
            super::recipe::tree::place(&t.recipe, show_focus, recipe_shown, &mut resolve)
        }
        TxView::Panels => panels(t, show_focus, height, bar, &mut resolve),
    };
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(place);
    Built {
        spec: root,
        resolve,
    }
}

/// The place node of the panels view.
fn panels(
    t: &Transmuter,
    show_focus: bool,
    height: u16,
    bar: Option<&dyn Fn(usize) -> u16>,
    resolve: &mut Resolve,
) -> NodeSpec {
    let mut place = NodeSpec::new(
        slot("transmuter"),
        Role::Place(Cow::Borrowed("transmuter")),
        TreeText::hexe("Transmuter"),
    )
    .value(TreeText::hexe("panels"))
    .context(ctx(Context::Transmuter));
    let n = t.panels.len();
    let focus = t.focus();
    let w = window(n, focus, t.top, height);
    for (i, p) in t.panels.iter().enumerate() {
        let shown = (w.start..w.start + w.count).contains(&i);
        place = place.child(panel(
            t,
            i,
            p,
            show_focus && focus == i,
            shown,
            bar,
            resolve,
        ));
    }
    if w.scrolls && w.start > 0 {
        let id = Ids::above();
        let a = act(
            resolve,
            id,
            "Show panel",
            on(w.start - 1, PanelCmd::Focus),
            ActionKind::Primary,
        );
        place = place.child(
            NodeSpec::new(slot("above"), Role::Button, TreeText::hexe("More above"))
                .value(TreeText::hexe(format!("{} more above", w.start)))
                .action(a),
        );
    }
    if w.scrolls && w.start + w.count < n {
        let id = Ids::below();
        let a = act(
            resolve,
            id,
            "Show panel",
            on(w.start + w.count, PanelCmd::Focus),
            ActionKind::Primary,
        );
        place = place.child(
            NodeSpec::new(slot("below"), Role::Button, TreeText::hexe("More below"))
                .value(TreeText::hexe(format!(
                    "{} more below",
                    n.saturating_sub(w.start + w.count)
                )))
                .action(a),
        );
    }
    place
}

/// Panel `i`: an editable text input in the text view, a read-only
/// document in the hex and JWT views; its bar and `✕` under it.
fn panel(
    t: &Transmuter,
    i: usize,
    p: &Panel,
    focused: bool,
    shown: bool,
    bar: Option<&dyn Fn(usize) -> u16>,
    resolve: &mut Resolve,
) -> NodeSpec {
    let id = Ids::panel(i);
    let name = t.panes.specs().get(i).map_or("Output", |s| s.title);
    let role = if p.view() == PanelView::Text {
        Role::MultilineTextInput
    } else {
        Role::Document
    };
    let mut state = NodeState::FOCUSABLE;
    if p.view() != PanelView::Text {
        state |= NodeState::READ_ONLY;
    }
    // A field of the find bar has the keys: the bar's node is the focus.
    if focused && !p.typing() {
        state |= NodeState::FOCUSED;
    }
    if matches!(p.state(), State::Pending) {
        state |= NodeState::BUSY;
    }
    if matches!(p.state(), State::Failed(_)) {
        state |= NodeState::INVALID;
    }
    if !shown && !focused && bar.is_some() {
        state |= NodeState::HIDDEN;
    }
    let full = title(t, i, p);
    let rest = full
        .strip_prefix(name)
        .map(|r| r.trim_start_matches(" · ").to_owned())
        .unwrap_or(full);
    let mut node = NodeSpec::new(panel_key(i), role, TreeText::hexe(name))
        .state(state)
        // While a field of the find bar is typed in, the keys are its.
        .context(ctx(if focused && p.typing() {
            Context::TextInput
        } else {
            Context::Editor
        }));
    if !rest.is_empty() {
        node = node.value(TreeText::hexe(rest));
    }
    if let State::Failed(why) = p.state() {
        node = node.description(TreeText::hexe(why.clone()));
    }

    // The bar: every button the panel has, the ones its width leaves out
    // `HIDDEN` (the layout's choice, the tree keeps them).
    let fits: Option<Vec<PanelCmd>> =
        bar.map(|w| bar_items(p, w(i)).into_iter().map(|b| b.action).collect());
    let mut toolbar = NodeSpec::new(slot("bar"), Role::Toolbar, TreeText::hexe("Panel actions"));
    let bar_id = id.child(&slot("bar"));
    let cmds = PanelView::ALL
        .into_iter()
        .filter(|v| *v != PanelView::Jwt || p.has_jwt())
        .map(PanelCmd::View)
        .chain(
            super::actions::Picker::ALL
                .into_iter()
                .map(PanelCmd::Picker),
        )
        .chain([PanelCmd::Smart]);
    for cmd in cmds {
        let key = button_key(cmd);
        let a = act(
            resolve,
            bar_id.child(&slot(key)),
            button_label(cmd),
            on(i, cmd),
            ActionKind::Primary,
        );
        let mut b =
            NodeSpec::new(slot(key), Role::Button, TreeText::hexe(button_label(cmd))).action(a);
        if let PanelCmd::View(v) = cmd {
            if p.view() == v {
                b = b.state(NodeState::SELECTED);
            }
        }
        if fits.as_ref().is_some_and(|f| !f.contains(&cmd)) {
            b = b.state(NodeState::HIDDEN);
        }
        toolbar = toolbar.child(b);
    }
    node = node.child(toolbar);
    if p.barred() {
        for c in find::nodes(
            p.find(),
            &p.meta(),
            id,
            focused,
            find::Side::Panel(u8::try_from(i).unwrap_or(u8::MAX)),
            p.editable(),
            resolve,
        ) {
            node = node.child(c);
        }
    }
    if i > 0 {
        let a = act(
            resolve,
            Ids::remove(i),
            "Remove transform",
            on(i, PanelCmd::Remove),
            ActionKind::Primary,
        );
        node = node.child(
            NodeSpec::new(
                slot("remove"),
                Role::Button,
                TreeText::hexe("Remove transform"),
            )
            .action(a),
        );
    }
    node
}

/// The place subtree for the dispatcher ([`crate::tools::ToolView::tree`]).
pub(crate) fn lens_tree(t: &Transmuter) -> crate::dispatch::LensTree {
    let built = build(t, true, t.body_h, None, None);
    crate::dispatch::LensTree::from_window(built.spec, built.resolve)
}

/// Transmuter's tree in the snapshot format (the capture harness).
#[cfg(test)]
pub(crate) fn snapshot_of(state: &crate::app::AppState) -> Option<String> {
    let lens = state
        .tools
        .get(crate::tools::ToolId::Transmuter.index())?
        .tree();
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(lens.spec);
    Some(crate::tree::snapshot(
        &crate::tree::TreeBuilder::new().build(root),
    ))
}
