//! Scry (the Comparer) as a semantic tree (ST5, `docs/arch/semantic-tree.md`
//! §16 WP-T5, schema in `docs/ux/scry.md` §11): a pure function
//! of Scry's state. Under the window root sits `Place(scry)`, and under it
//! the Item 1 and Item 2 lists, the bar (compare buttons, the difference
//! stepper, the Text | Hex switch, the legend) and the two compared items
//! (or the one unified diff).
//!
//! The same builder makes the dispatcher's tree ([`lens_tree`]: the lists'
//! last windows, the whole bar) and the frame's ([`build`] with the rows
//! and the bar groups the frame draws, the rest `HIDDEN`), so the drawing
//! reads titles and rows from the nodes and places each click region as
//! its node.
//!
//! **Chain.** The focus path's contexts are the pane chain exactly (pinned
//! in the tests): a list `list` → `scry`, a diff `editor` → `scry`.
//!
//! **Keys.** An item is `item-<n>` (its session number; no core `NodeKey`
//! names a Scry item). **Origins (§12):** an item's first line is the
//! target's; nothing here is offered to agents.

use std::borrow::Cow;

use hexe_core::tree::{
    ActionKind, ActionName, ContextName, Count, NodeAction, NodeId, NodeKey, NodeSpec, NodeState,
    Role, TreeText,
};

use super::render::BarGroup;
use super::{Scry, DIFF1, DIFF2, LIST1, LIST2};
use crate::action::Action;
use crate::keymap::Context;
use crate::scry::view::DiffLayout;
use crate::tools::transmuter::size_label;

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn ctx(c: Context) -> ContextName {
    ContextName::new(c.name())
}

/// What a frame lays out (the dispatcher's tree: `None`, nothing hidden).
#[derive(Debug, Clone, Default)]
pub(super) struct Frame {
    /// Each list's drawn rows: `(first, how many)`.
    pub lists: [(usize, usize); 2],
    /// Which bar groups are drawn (by [`BarGroup::key`]).
    pub bar: Option<Vec<&'static str>>,
}

/// Node ids the drawing places.
pub(super) struct Ids;

impl Ids {
    pub fn place() -> NodeId {
        NodeId::root(&crate::dispatch::root_key()).child(&slot("scry"))
    }
    pub fn pane(pane: usize) -> NodeId {
        Self::place().child(&slot(match pane {
            LIST1 => "list-1",
            LIST2 => "list-2",
            DIFF1 => "diff-1",
            DIFF2 => "diff-2",
            _ => "unified",
        }))
    }
    pub fn items(list: usize) -> NodeId {
        Self::pane(list).child(&slot("items"))
    }
    pub fn bar() -> NodeId {
        Self::place().child(&slot("bar"))
    }
    pub fn seg(group: &'static str, seg: &'static str) -> NodeId {
        Self::bar().child(&slot(group)).child(&slot(seg))
    }
    pub fn viewer(pane: usize) -> NodeId {
        Self::pane(pane).child(&slot("viewer"))
    }
}

/// Pane index of the unified diff's region in [`Ids::pane`].
pub(super) const UNIFIED: usize = 9;

fn item_key(id: u32) -> NodeKey {
    NodeKey::Slot(Cow::Owned(format!("item-{id}")))
}

/// The tree and its resolve table.
pub(super) struct Built {
    pub spec: NodeSpec,
    pub resolve: Vec<(NodeId, ActionName, Action)>,
}

/// A list's drawn title.
pub(super) fn list_title(c: &Scry, list: usize) -> String {
    let name = c.panes.specs().get(list).map_or("Item", |s| s.title);
    match c.picked(list) {
        Some(id) => format!("{name} · #{id}"),
        None => name.to_owned(),
    }
}

/// A diff side's drawn title.
fn diff_title(c: &Scry, side: usize) -> String {
    let pane = DIFF1 + side;
    let name = c.panes.specs().get(pane).map_or("Item diff", |s| s.title);
    let shown = c.shown.as_ref();
    match (shown, shown.and_then(|s| s.editor(side))) {
        (Some(s), Some(ed)) => format!(
            "{name} · #{} · {}",
            s.ids.get(side).copied().unwrap_or(0),
            size_label(ed.message().len())
        ),
        _ => name.to_owned(),
    }
}

/// Builds the Scry tree. `show_focus`: mark the focused pane's node
/// `FOCUSED` (the dispatcher always does; an overlay hides the mark only).
pub(super) fn build(c: &Scry, f: &Frame, groups: &[BarGroup], show_focus: bool) -> Built {
    let mut resolve = Vec::new();
    let focus = c.panes.focus();
    let on = |pane: usize| show_focus && focus == pane;
    let mut place = NodeSpec::new(
        slot("scry"),
        Role::Place(Cow::Borrowed("scry")),
        TreeText::hexe("Scry"),
    )
    .context(ctx(Context::Scry));

    for list in [LIST1, LIST2] {
        let (first, n) = f.lists.get(list).copied().unwrap_or((0, 0));
        let picked = c.picked(list);
        let mut items = NodeSpec::new(slot("items"), Role::List, TreeText::hexe("Items"))
            .context(ctx(Context::List))
            .count(Count {
                total: c.items.len() as u64,
                first_shown: first as u64,
            });
        let mut row_focused = false;
        for item in c.items.iter().skip(first).take(n) {
            let mut row = NodeSpec::new(
                item_key(item.id),
                Role::ListItem,
                TreeText::hexe(format!("#{}", item.id)),
            )
            .value(TreeText::target(item.preview.clone()))
            .description(TreeText::hexe(format!(
                "{} · {}",
                size_label(item.msg.len()),
                item.label
            )));
            if picked == Some(item.id) {
                row = row.state(NodeState::SELECTED);
                if on(list) {
                    row = row.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
                    row_focused = true;
                }
            }
            items = items.child(row);
        }
        let mut state = NodeState::FOCUSABLE;
        if on(list) && !row_focused {
            state |= NodeState::FOCUSED;
        }
        let name = if list == LIST1 { "Item 1" } else { "Item 2" };
        let key = if list == LIST1 { "list-1" } else { "list-2" };
        let mut region =
            NodeSpec::new(slot(key), Role::Region, TreeText::hexe(name)).child(items.state(state));
        let title = list_title(c, list);
        if title != name {
            region = region.value(TreeText::hexe(title));
        }
        place = place.child(region);
    }

    // The bar: a group per part, a button per live control.
    let mut bar = NodeSpec::new(slot("bar"), Role::Toolbar, TreeText::hexe("Compare"));
    for g in groups {
        let mut group = NodeSpec::new(slot(g.key), Role::Group, TreeText::hexe(g.label));
        if f.bar.as_ref().is_some_and(|shown| !shown.contains(&g.key)) {
            group = group.state(NodeState::HIDDEN);
        }
        for seg in &g.segs {
            let role = if seg.action.is_some() {
                Role::Button
            } else {
                Role::Label
            };
            let mut n = NodeSpec::new(slot(seg.key), role, TreeText::hexe(seg.text.trim()));
            if seg.on {
                n = n.state(NodeState::SELECTED);
            }
            if let Some(a) = &seg.action {
                let name = a.id();
                resolve.push((Ids::seg(g.key, seg.key), ActionName::new(name), a.clone()));
                n = n.action(
                    NodeAction::new(name, a.title(), ActionKind::Primary)
                        .agent(crate::shell::tree::exposure(a)),
                );
            }
            group = group.child(n);
        }
        bar = bar.child(group);
    }
    place = place.child(bar);

    // The compared items: two sides, or one unified diff.
    let unified = c
        .shown
        .as_ref()
        .is_some_and(|s| s.layout() == DiffLayout::Unified);
    let viewer = |focused: bool, value: Option<String>| {
        let mut state = NodeState::FOCUSABLE | NodeState::READ_ONLY;
        if focused {
            state |= NodeState::FOCUSED;
        }
        let mut d = NodeSpec::new(slot("viewer"), Role::Document, TreeText::hexe("Diff"))
            .context(ctx(Context::Editor))
            .state(state);
        if let Some(v) = value {
            d = d.value(TreeText::hexe(v));
        }
        d
    };
    if let Some(s) = c.shown.as_ref().filter(|_| unified) {
        let [a, b] = s.ids;
        let n = s.result.hunks.len();
        place = place.child(
            NodeSpec::new(
                slot("unified"),
                Role::Region,
                TreeText::hexe("Unified diff"),
            )
            .value(TreeText::hexe(format!(
                "Unified diff · #{a} ↔ #{b} · - #{a}  + #{b}"
            )))
            .child(viewer(
                show_focus && focus >= DIFF1,
                Some(format!("{n} differences")),
            )),
        );
    } else {
        for side in 0..2 {
            let pane = DIFF1 + side;
            let key = if side == 0 { "diff-1" } else { "diff-2" };
            let name = if side == 0 {
                "Item 1 diff"
            } else {
                "Item 2 diff"
            };
            let shown = c.shown.as_ref().and_then(|s| s.editor(side)).map(|_| {
                let n = c.shown.as_ref().map_or(0, |s| s.result.hunks.len());
                format!("{n} differences")
            });
            let mut region = NodeSpec::new(slot(key), Role::Region, TreeText::hexe(name))
                .child(viewer(on(pane), shown));
            let title = diff_title(c, side);
            if title != name {
                region = region.value(TreeText::hexe(title));
            }
            place = place.child(region);
        }
    }
    Built {
        spec: place,
        resolve,
    }
}

/// The place subtree for the dispatcher ([`crate::tools::ToolView::tree`]):
/// the lists' last windows, the whole bar, focus as logic.
pub(super) fn lens_tree(c: &Scry) -> crate::dispatch::LensTree {
    let rows = |list: usize| {
        c.areas
            .get(list)
            .copied()
            .flatten()
            .map_or(0, |r| usize::from(r.height))
    };
    let f = Frame {
        lists: [
            (c.top.first().copied().unwrap_or(0), rows(LIST1)),
            (c.top.get(1).copied().unwrap_or(0), rows(LIST2)),
        ],
        bar: None,
    };
    let built = build(c, &f, &super::render::bar_groups(c, None), true);
    crate::dispatch::LensTree {
        spec: built.spec,
        resolve: built.resolve,
    }
}
