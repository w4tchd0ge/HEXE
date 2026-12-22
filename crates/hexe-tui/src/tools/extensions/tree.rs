//! The Extensions tab's semantic tree (ST5, `docs/arch/semantic-tree.md`
//! §16 WP-T5, schema in `docs/ux/extensions.md` "Tree schema"): a pure
//! function of the tab's state. Under the window root sits
//! `Place(extensions)`; under it the plugin list (a `List` of `ListItem`s
//! keyed by plugin id, with `Count`) and the Details pane (its view rows
//! and the buttons its text carries: settings, delete, a command's key
//! line, access grants).
//!
//! The Details pane's buttons are laid out inside wrapped text, so the
//! frame knows them first: the frame places the `n`th button as node
//! `controls/<n>` with the action it carries, and the tab keeps the
//! buttons the last frame placed (`Extensions::controls`) so the
//! dispatcher's tree (no layout) holds the buttons on screen.
//!
//! **Chain.** The focus path's contexts are the pane chain exactly: the
//! list adds `list`, the place `extensions`.
//!
//! **Origins (§12).** A plugin's name, state reason and view titles are
//! the plugin's (`Origin::Plugin`). Nothing here is offered to agents:
//! loading, enabling and granting change what runs.

use std::borrow::Cow;

use hexe_core::tree::{
    ActionKind, ActionName, ContextName, Count, NodeAction, NodeId, NodeKey, NodeSpec, NodeState,
    Role, TreeText,
};

use super::{Extensions, DETAIL, LIST};
use crate::action::Action;
use crate::keymap::Context;
pub(crate) use crate::tools::lens_tree::Nodes;

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn owned(s: String) -> NodeKey {
    NodeKey::Slot(Cow::Owned(s))
}

fn ordinal(i: usize) -> NodeKey {
    NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX))
}

/// The most Details buttons the dispatcher's tree keeps.
pub(crate) const MAX_CONTROLS: usize = 256;

/// The ids the renderer places nodes by.
pub(crate) struct Ids;

impl Ids {
    /// `Place(extensions)`.
    pub fn place() -> NodeId {
        NodeId::root(&crate::dispatch::root_key()).child(&slot("extensions"))
    }

    /// Pane `pane`.
    pub fn pane(pane: usize) -> NodeId {
        Self::place().child(&slot(if pane == LIST { "list" } else { "detail" }))
    }

    /// The row of plugin `id`.
    pub fn row(id: &str) -> NodeId {
        Self::pane(LIST)
            .child(&slot("plugins"))
            .child(&owned(id.to_owned()))
    }

    /// View row `n` of the Details pane.
    pub fn view_row(n: usize) -> NodeId {
        Self::pane(DETAIL).child(&slot("views")).child(&ordinal(n))
    }

    /// The `n`th button of the Details pane.
    pub fn control(n: usize) -> NodeId {
        Self::pane(DETAIL)
            .child(&slot("controls"))
            .child(&ordinal(n))
    }
}

/// One frame's (or the dispatcher's) tree.
pub(crate) struct Built {
    /// The window root with `Place(extensions)` its only child.
    pub spec: NodeSpec,
    /// Every node action and the [`Action`] it resolves to.
    pub resolve: Vec<(NodeId, ActionName, Action)>,
}

/// The tab's tree. `window`: the list rows shown (the frame's, or the
/// last frame's for the dispatcher); `controls`: the Details pane's
/// buttons in drawing order.
pub(crate) fn build(
    ext: &Extensions,
    show_focus: bool,
    window: usize,
    controls: &[Action],
) -> Built {
    let views = ext
        .selected_row()
        .filter(|p| p.pkg.as_deref().is_none_or(|k| k.invalid.is_none()))
        .map_or(0, |p| ext.views_of(&p.id).count());
    let mut resolve = Vec::new();
    let focus = ext.panes.focus();
    let on = |pane: usize| show_focus && focus == pane;

    // The list.
    let n = ext.plugins().len();
    let selected = ext.selected_index();
    let top = crate::ui::kit::scrollbar::follow_top(selected, window.max(1));
    let mut list = NodeSpec::new(slot("plugins"), Role::List, TreeText::hexe("Plugins"))
        .context(ContextName::new(Context::List.name()))
        .count(Count {
            total: n as u64,
            first_shown: top as u64,
        });
    let mut row_focused = false;
    for (i, p) in ext.plugins().iter().enumerate().skip(top).take(window) {
        let mut row = NodeSpec::new(
            owned(p.id.clone()),
            Role::ListItem,
            TreeText::hexe(p.state.to_ascii_lowercase()),
        )
        .value(TreeText::plugin(
            p.id.clone(),
            super::render::shown_name(p, 128),
        ));
        if let Some(f) = &p.fault {
            row = row.description(TreeText::plugin(p.id.clone(), f.clone()));
        }
        let mut state = NodeState::FOCUSABLE;
        if i == selected {
            state |= NodeState::SELECTED;
            if on(LIST) {
                state |= NodeState::FOCUSED;
                row_focused = true;
            }
        }
        if p.state == "FAULTED" || p.state == "INVALID" {
            state |= NodeState::INVALID;
        }
        list = list.child(row.state(state));
    }
    let mut state = NodeState::FOCUSABLE;
    if on(LIST) && !row_focused {
        state |= NodeState::FOCUSED;
    }
    list = list.state(state);
    // The pane's rule says `N loaded`; with none it is just the title.
    let mut list_pane = NodeSpec::new(slot("list"), Role::Region, TreeText::hexe("Extensions"));
    if n > 0 {
        list_pane = list_pane.value(TreeText::hexe(format!("{n} loaded")));
    }
    let list_pane = list_pane.child(list);

    // The Details pane.
    let mut detail = NodeSpec::new(slot("detail"), Role::Region, TreeText::hexe("Details")).state(
        if on(DETAIL) {
            NodeState::FOCUSABLE | NodeState::FOCUSED
        } else {
            NodeState::FOCUSABLE
        },
    );
    if let Some(p) = ext.selected_row() {
        detail = detail.value(TreeText::plugin(
            p.id.clone(),
            super::render::shown_name(p, 128),
        ));
    }
    if views > 0 {
        let mut rows =
            NodeSpec::new(slot("views"), Role::List, TreeText::hexe("Views")).count(Count {
                total: views as u64,
                first_shown: 0,
            });
        for k in 0..views {
            rows = rows.child(NodeSpec::new(
                ordinal(k),
                Role::ListItem,
                TreeText::hexe(format!("View {}", k + 1)),
            ));
        }
        detail = detail.child(rows);
    }
    if !controls.is_empty() {
        let mut bar = NodeSpec::new(slot("controls"), Role::Group, TreeText::hexe("Controls"));
        for (k, a) in controls.iter().enumerate() {
            let id = Ids::control(k);
            let name = a.id();
            resolve.push((id, ActionName::new(name), a.clone()));
            bar = bar.child(
                NodeSpec::new(ordinal(k), Role::Button, TreeText::hexe(a.title()))
                    .action(NodeAction::new(name, a.title(), ActionKind::Primary)),
            );
        }
        detail = detail.child(bar);
    }

    let place = NodeSpec::new(
        slot("extensions"),
        Role::Place(Cow::Borrowed("extensions")),
        TreeText::hexe("Extensions"),
    )
    .context(ContextName::new(Context::Extensions.name()))
    .child(list_pane)
    .child(detail);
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

/// The place subtree for the dispatcher ([`crate::tools::ToolView::tree`]).
pub(crate) fn lens_tree(ext: &Extensions) -> crate::dispatch::LensTree {
    let built = build(ext, true, usize::from(ext.list_rows.max(1)), &ext.controls);
    crate::dispatch::LensTree::from_window(built.spec, built.resolve)
}

/// The tab's tree in the snapshot format (the capture harness).
#[cfg(test)]
pub(crate) fn snapshot_of(state: &crate::app::AppState) -> Option<String> {
    let lens = state
        .tools
        .get(crate::tools::ToolId::Extensions.index())?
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
