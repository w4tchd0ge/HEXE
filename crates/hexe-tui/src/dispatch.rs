//! The dispatcher (ST3, `docs/arch/semantic-tree.md` §7–§9, decision D13):
//! inputs resolve to an [`Action`] **on a node** of the frame's semantic
//! tree, and only then reach `apply_action` (rule 3: the output is still
//! an `Action`, never a side door).
//!
//! A [`View`] is the window's tree as the dispatcher sees it: the tree, the
//! resolve table of the ported lens on it (§7: node id + action name →
//! `Action`) and, for a view not ported yet, the `Opaque` shim's chain
//! (§14). From it come:
//!
//! - **the focus path** ([`View::focus`]): the key path from the root to
//!   the focused node (§8). The topmost `MODAL` node traps it; within, the
//!   last `FOCUSED` node in tree order is the focus. Focus is identity, not
//!   a pane index, so [`restore`] finds it again after a change (the node,
//!   else its next sibling, else the previous one, else its parent).
//! - **the keymap chain** ([`View::chain`]): the `context`s along the focus
//!   path, deepest first (`global` stays implicit). An `Opaque` node on the
//!   path stands for its view's own chain, unchanged.
//! - **key resolution** ([`View::on_focus_path`]): a chord's action runs on
//!   the deepest node on the focus path that offers it (a `DISABLED` node
//!   offers nothing); a chord no node offers keeps the keymap's action (the
//!   `Opaque` shim and `global`).
//! - **mouse gestures** ([`gesture`]): what a press on a node does, from
//!   its role and its actions as resolved in the drawn tree. The hit map
//!   records [`HitTarget::Node`] and lowers it through these gestures when
//!   the event comes in.
//! - **help and palette groups** ([`View::node_groups`]): the focus path's
//!   nodes, deepest first (generic widget contexts last), each with the
//!   actions it offers and its context's bindings (`Recast · Request`, §7). The `Opaque` shim has
//!   none: an unported view keeps its context groups.
//!
//! The window root holds the view first (where focus falls back to) and,
//! when [`View::with_shell`] adds them, the shell's navigation nodes after
//! it (§8.1, rule 11: lenses, places, quick menus, stats bar, status line).
//! Those are never `FOCUSED` nor `MODAL`, so they never join the focus
//! path: the chain, keys and groups are the same with them or without.

use hexe_core::tree::{ActionKind, ActionName, NodeId, NodeKey, NodeSpec, NodeState, Role};

use crate::action::Action;
use crate::hit::HitTarget;
use crate::keymap::Context;
use crate::tree::{Node, Tree, TreeBuilder};
use crate::ui::roles::Actions;

/// What a ported lens hands the dispatcher: its subtree under the window
/// root (its `Place` or `Lens` node) and its resolve table.
#[derive(Debug, Clone)]
pub struct LensTree {
    /// The lens's subtree (keyed so that its ids are `root/<lens>/…`).
    pub spec: NodeSpec,
    /// Every node action and the [`Action`] it runs.
    pub resolve: Vec<(NodeId, ActionName, Action)>,
}

/// The key of the window root every tree hangs under (`root`).
pub fn root_key() -> NodeKey {
    NodeKey::slot("root")
}

/// The shell's navigation under the window root (§8.1): its nodes, keyed
/// as the root's children, and the actions they run.
#[derive(Debug, Clone, Default)]
pub struct ShellNodes {
    /// The nodes, in window order after the view.
    pub nodes: Vec<NodeSpec>,
    /// Every node action and the [`Action`] it runs.
    pub resolve: Vec<(NodeId, ActionName, Action)>,
}

/// One help / palette group (§7): a node on the focus path, its title
/// along the path (`Recast · Request`), and what it offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeGroup {
    /// The group's title: the view's label, then the node's (`Recast ·
    /// Request`); the view's own node is the view's label alone.
    pub title: String,
    /// The node's own actions, in tree order (not `DISABLED`).
    pub actions: Vec<ActionName>,
    /// The keymap context the node adds: its bindings are the group's too.
    pub context: Option<Context>,
}

/// The window's tree as the dispatcher sees it.
#[derive(Debug, Clone)]
pub struct View {
    tree: Tree,
    resolve: Vec<(NodeId, ActionName, Action)>,
    /// The chain the `Opaque` shim stands for (an unported view's own).
    opaque_chain: Vec<Context>,
    /// The view's subtree as built, kept for [`View::with_shell`].
    view: NodeSpec,
}

impl View {
    /// The view of a ported lens.
    pub fn ported(lens: LensTree) -> Self {
        Self::build(lens.spec, lens.resolve, Vec::new())
    }

    /// The `Opaque` shim (§14) for a view not ported yet: one focused
    /// `Opaque` node keyed `key`, labelled `label`, standing for `chain`.
    pub fn opaque(key: NodeKey, label: &str, chain: Vec<Context>) -> Self {
        let node = NodeSpec::new(
            key,
            Role::Opaque,
            hexe_core::tree::TreeText::hexe(label.to_owned()),
        )
        .state(NodeState::FOCUSABLE | NodeState::FOCUSED);
        Self::build(node, Vec::new(), chain)
    }

    fn build(
        lens: NodeSpec,
        resolve: Vec<(NodeId, ActionName, Action)>,
        opaque_chain: Vec<Context>,
    ) -> Self {
        let root = NodeSpec::new(
            root_key(),
            Role::Window,
            hexe_core::tree::TreeText::hexe("HEXE"),
        )
        .child(lens.clone());
        Self {
            tree: TreeBuilder::new().build(root),
            resolve,
            opaque_chain,
            view: lens,
        }
    }

    /// The same view with the shell's navigation nodes after it under the
    /// window root, their actions in the resolve table (§8.1, rule 11).
    /// A shell node is never focused, so the focus path, the chain and
    /// [`View::key`] do not change.
    pub fn with_shell(mut self, shell: ShellNodes) -> Self {
        let mut root = NodeSpec::new(
            root_key(),
            Role::Window,
            hexe_core::tree::TreeText::hexe("HEXE"),
        )
        .child(self.view.clone());
        root.children.extend(shell.nodes);
        self.tree = TreeBuilder::new().build(root);
        self.resolve.extend(shell.resolve);
        self
    }

    /// The help and palette groups (§7): the focus path's nodes that offer
    /// an action or add a context, deepest first, but a node that only
    /// offers actions (no context) after those adding their own context and
    /// a node whose context is a generic widget's (editor, list, text
    /// input) last, so the view's own keys lead (J1 UX review #2, as the
    /// context groups did; E3: Recast's split comes after the view). Empty for the `Opaque` shim
    /// (an unported view keeps its context groups).
    pub fn node_groups(&self) -> Vec<NodeGroup> {
        let path = self.focus();
        let Some(view) = path.get(1) else {
            return Vec::new();
        };
        if view.role == Role::Opaque {
            return Vec::new();
        }
        let mut groups = path
            .iter()
            .rev()
            .filter(|n| n.depth > 0)
            .filter_map(|n| {
                let actions: Vec<ActionName> = if n.state.contains(NodeState::DISABLED) {
                    Vec::new()
                } else {
                    n.actions.iter().map(|a| a.name.clone()).collect()
                };
                let context = n
                    .context
                    .as_ref()
                    .and_then(|c| Context::from_name(c.as_str()));
                if actions.is_empty() && context.is_none() {
                    return None;
                }
                let title = if n.id == view.id {
                    view.label.text.clone()
                } else {
                    format!("{} · {}", view.label.text, n.label.text)
                };
                // A node with its own (non-generic) context first (a dialog,
                // the view), then one with actions only (Recast's split,
                // E3), then a generic widget's.
                let rank = match context {
                    Some(c) if c.is_generic() => 2,
                    Some(_) => 0,
                    None => 1,
                };
                Some((
                    rank,
                    NodeGroup {
                        title,
                        actions,
                        context,
                    },
                ))
            })
            .collect::<Vec<_>>();
        // Stable: deepest first within each rank.
        groups.sort_by_key(|(rank, _)| *rank);
        groups.into_iter().map(|(_, g)| g).collect()
    }

    /// The tree.
    #[allow(dead_code)] // the export adapter (ST4) and tests
    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// The resolve table as role renderers read it.
    pub fn actions(&self) -> Actions<'_> {
        Actions(&self.resolve)
    }

    /// The [`Action`] node `id` runs as `name`: only when that node, as it
    /// is in this tree, offers `name` and is not `DISABLED` (§7).
    pub fn resolve(&self, id: NodeId, name: &str) -> Option<&Action> {
        let node = self.tree.get(id)?;
        offers(node, name)
            .then(|| self.actions().get(id, name))
            .flatten()
    }

    /// The focus path, root first: the nodes from the root to the focused
    /// node (see the module header). Never empty for a built view.
    pub fn focus(&self) -> Vec<&Node> {
        let Some(root) = self.tree.root() else {
            return Vec::new();
        };
        let visible = |n: &&Node| !self.hidden(n);
        let modal = self
            .tree
            .preorder()
            .filter(visible)
            .filter(|n| n.state.contains(NodeState::MODAL))
            .last();
        let scope = modal.unwrap_or(root);
        let focused = self
            .tree
            .preorder()
            .filter(visible)
            .filter(|n| n.state.contains(NodeState::FOCUSED))
            .filter(|n| self.within(n, scope))
            .last()
            .unwrap_or_else(|| self.unfocused(scope));
        let mut path = Vec::with_capacity(usize::from(focused.depth) + 1);
        let mut at = Some(focused);
        while let Some(n) = at {
            path.push(n);
            at = self.tree.parent(n);
        }
        path.reverse();
        path
    }

    /// The focus path as keys (identity, §8), root first.
    #[allow(dead_code)] // agents' `ui.snapshot` (ST4), Coven presence; tests
    pub fn focus_path(&self) -> Vec<NodeKey> {
        self.focus().into_iter().map(|n| n.key.clone()).collect()
    }

    /// The keymap chain from the focus path, deepest first (`global`
    /// implicit): each node's context; an `Opaque` node its view's chain.
    pub fn chain(&self) -> Vec<Context> {
        let mut chain = Vec::new();
        for n in self.focus().into_iter().rev() {
            if n.role == Role::Opaque && n.depth == 1 {
                chain.extend(self.opaque_chain.iter().copied());
            }
            if let Some(c) = n
                .context
                .as_ref()
                .and_then(|c| Context::from_name(c.as_str()))
            {
                if !chain.contains(&c) {
                    chain.push(c);
                }
            }
        }
        chain
    }

    /// The deepest node on the focus path that offers `name`, and the
    /// action it runs there (§7 "a chord's action runs on the deepest node
    /// on the focus path that offers it").
    pub fn on_focus_path(&self, name: &str) -> Option<(NodeId, &Action)> {
        self.focus()
            .into_iter()
            .rev()
            .find_map(|n| self.resolve(n.id, name).map(|a| (n.id, a)))
    }

    /// A key's action through the tree: the keymap's `action` (looked up
    /// along [`View::chain`]) runs on the deepest focus-path node that
    /// offers it; a chord no node offers keeps the keymap's action (the
    /// `Opaque` shim, `global`). Typed keys ([`Action::Key`]) pass through.
    pub fn key(&self, action: Action) -> Action {
        if matches!(action, Action::Key(_) | Action::CapturedKey(_)) {
            return action;
        }
        match self.on_focus_path(action.id()) {
            Some((_, resolved)) => resolved.clone(),
            None => action,
        }
    }

    /// The focus when nothing in `scope` is `FOCUSED`: the scope itself,
    /// or for the window root its view (the first visible child), so the
    /// view's own context still holds the keys.
    fn unfocused<'t>(&'t self, scope: &'t Node) -> &'t Node {
        if scope.depth > 0 {
            return scope;
        }
        self.tree
            .children(scope)
            .iter()
            .find(|n| !n.state.contains(NodeState::HIDDEN))
            .unwrap_or(scope)
    }

    /// True when `node` or one of its ancestors is `HIDDEN`.
    fn hidden(&self, node: &Node) -> bool {
        let mut at = Some(node);
        while let Some(n) = at {
            if n.state.contains(NodeState::HIDDEN) {
                return true;
            }
            at = self.tree.parent(n);
        }
        false
    }

    /// True when `node` is `scope` or lies under it.
    fn within(&self, node: &Node, scope: &Node) -> bool {
        let mut at = Some(node);
        while let Some(n) = at {
            if n.id == scope.id {
                return true;
            }
            at = self.tree.parent(n);
        }
        false
    }
}

/// True when `node` offers `name` and is not `DISABLED`.
fn offers(node: &Node, name: &str) -> bool {
    !node.state.contains(NodeState::DISABLED)
        && node.actions.iter().any(|a| a.name.as_str() == name)
}

/// Focus restored by identity (§8): `path` (a focus path in the `old`
/// tree) if it still resolves in `new`; else, at the deepest ancestor of
/// the lost node that still exists, the lost child's next sibling (in the
/// old order) that still exists, else its previous one, else that
/// ancestor itself.
#[allow(dead_code)] // ported lenses with lists (ST5), `ui.act` (ST4); tests
pub fn restore(old: &Tree, new: &Tree, path: &[NodeKey]) -> Vec<NodeKey> {
    if new.by_path(path).is_some() {
        return path.to_vec();
    }
    // The deepest ancestor still in the new tree (the root is always kept).
    let mut keep = path.len().saturating_sub(1);
    while keep > 0 && new.by_path(path.get(..keep).unwrap_or_default()).is_none() {
        keep -= 1;
    }
    if keep == 0 {
        return new.root().map(|r| vec![r.key.clone()]).unwrap_or_default();
    }
    let parent_path = path.get(..keep).unwrap_or_default();
    let mut out = parent_path.to_vec();
    let (Some(lost), Some(old_parent), Some(new_parent)) = (
        path.get(keep),
        old.by_path(parent_path),
        new.by_path(parent_path),
    ) else {
        return out;
    };
    let siblings = old.children(old_parent);
    let at = siblings.iter().position(|n| &n.key == lost);
    let alive = |n: &&Node| new.children(new_parent).iter().any(|m| m.key == n.key);
    let pick = at.and_then(|i| {
        siblings
            .get(i + 1..)
            .and_then(|after| after.iter().find(alive))
            .or_else(|| siblings.get(..i).and_then(|b| b.iter().rev().find(alive)))
    });
    if let Some(n) = pick {
        out.push(n.key.clone());
    }
    out
}

/// What a press on `node` does, from its role and its first actions as
/// the drawn tree resolves them (§9 gestures): a button, combo box,
/// toggle, form field or list row runs its Primary (else Secondary)
/// action on press; a `spot` (a
/// control whose action flips under the pointer, QA-1843) runs it on press
/// and swallows a double or middle press. `None`: the node takes no press
/// of its own (its region stays inert).
pub fn gesture(node: &Node, actions: Actions<'_>, spot: bool) -> Option<HitTarget> {
    if !matches!(
        node.role,
        Role::Button
            | Role::ComboBox
            | Role::CheckBox
            | Role::Label
            | Role::Field(_)
            | Role::ListItem
            | Role::ListBoxOption
    ) {
        return None;
    }
    let action = actions
        .of_kind(node, ActionKind::Primary)
        .or_else(|| actions.of_kind(node, ActionKind::Secondary))?
        .clone();
    Some(if spot {
        let swallow = Box::new(Action::RecastGroup(crate::action::GroupCmd::Press(
            crate::action::DialogPress::Swallow,
        )));
        HitTarget::Label {
            press: Box::new(action),
            double: swallow.clone(),
            middle: swallow,
        }
    } else {
        HitTarget::Button(Box::new(action))
    })
}

#[cfg(test)]
mod tests;
