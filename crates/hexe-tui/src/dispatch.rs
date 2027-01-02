//! The dispatcher (ST3, `docs/arch/semantic-tree.md` §7–§9, decision D13):
//! inputs resolve to an [`Action`] **on a node** of the frame's semantic
//! tree, and only then reach `apply_action` (rule 3: the output is still
//! an `Action`, never a side door).
//!
//! A [`View`] is the window's tree as the dispatcher sees it: the tree and
//! the resolve table of the view on it (§7: node id + action name →
//! `Action`). Every view is on the tree (ST6.2 removed the `Opaque` shim:
//! [`crate::tools::ToolView::tree`] is required). From it come:
//!
//! - **the focus path** ([`View::focus`]): the key path from the root to
//!   the focused node (§8). The topmost `MODAL` node traps it; within, the
//!   last `FOCUSED` node in tree order is the focus. Focus is identity, not
//!   a pane index, so [`restore`] finds it again after a change (the node,
//!   else its next sibling, else the previous one, else its parent).
//! - **the keymap chain** ([`View::chain`]): the `context`s along the focus
//!   path, deepest first (`global` stays implicit).
//! - **key resolution** ([`View::on_focus_path`]): a chord's action runs on
//!   the deepest node on the focus path that offers it (a `DISABLED` node
//!   offers nothing); a chord no node offers keeps the keymap's action
//!   (`global`, a plugin view's own keys).
//! - **role keys** ([`ROLE_KEYS`], rule 12): a key a role owns. `Tab`
//!   on a focused `Field(Path)` is its completion (`field.complete`),
//!   whatever feature built the field; the same table names the key help
//!   shows for it.
//! - **mouse gestures** ([`gesture`]): what a press on a node does, from
//!   its role and its actions as resolved in the drawn tree. The hit map
//!   records [`HitTarget::Node`] and lowers it through these gestures when
//!   the event comes in.
//! - **help and palette groups** ([`View::node_groups`]): the focus path's
//!   nodes, deepest first (generic widget contexts last), each with the
//!   actions it offers and its context's bindings (`Recast · Request`, §7).
//!
//! The window root holds the view first (where focus falls back to) and,
//! when [`View::with_shell`] adds them, the shell's navigation nodes after
//! it (§8.1, rule 11: lenses, places, quick menus, stats bar, status line).
//! Those are never `FOCUSED` nor `MODAL`, so they never join the focus
//! path: the chain, keys and groups are the same with them or without.
//! The one exception (§8.2, F9): the entries of a view's own page on the
//! rail may be `FOCUSED` and carry a context, and then join the focus
//! path, the chain and key resolution like the view's own nodes.

use hexe_core::tree::{ActionKind, ActionName, NodeId, NodeKey, NodeSpec, NodeState, Role};

use crate::action::Action;
use crate::hit::HitTarget;
use crate::keymap::Context;
use crate::tree::{Node, Tree, TreeBuilder};
use crate::ui::roles::Actions;

/// What a view hands the dispatcher: its subtree under the window root
/// (its `Place` or `Lens` node) and its resolve table.
#[derive(Debug, Clone)]
pub struct LensTree {
    /// The lens's subtree (keyed so that its ids are `root/<lens>/…`).
    pub spec: NodeSpec,
    /// Every node action and the [`Action`] it runs.
    pub resolve: Vec<(NodeId, ActionName, Action)>,
}

impl LensTree {
    /// The view of a builder that made the whole window (`window`, the
    /// root with the view its first child): that child and `resolve`. A
    /// root without a child (no builder makes one) is taken whole.
    pub fn from_window(mut window: NodeSpec, resolve: Vec<(NodeId, ActionName, Action)>) -> Self {
        let spec = if window.children.is_empty() {
            window
        } else {
            window.children.swap_remove(0)
        };
        Self { spec, resolve }
    }
}

/// A test view standing for `chain` (innermost first): nested `Group`s
/// keyed `key`, `c1`, `c2`, …, each adding one context of the chain, the
/// innermost focused, so [`View::chain`] is `chain` exactly (ST6.2: the
/// test probes' trees, where the `Opaque` shim stood for their chain).
#[cfg(test)]
pub fn chain_tree(key: &'static str, label: &str, chain: &[Context]) -> LensTree {
    let mut levels = chain.iter().rev();
    let mut spec = NodeSpec::new(
        NodeKey::slot(key),
        Role::Place(std::borrow::Cow::Borrowed("probe")),
        hexe_core::tree::TreeText::hexe(label.to_owned()),
    );
    if let Some(c) = levels.next() {
        spec = spec.context(hexe_core::tree::ContextName::new(c.name()));
    }
    // Innermost last: built from the inside out.
    let inner: Vec<Context> = levels.copied().collect();
    let mut node: Option<NodeSpec> = None;
    for (i, c) in inner.iter().enumerate().rev() {
        let mut n = NodeSpec::new(
            NodeKey::Slot(std::borrow::Cow::Owned(format!("c{}", i + 1))),
            Role::Group,
            hexe_core::tree::TreeText::hexe(c.name()),
        )
        .context(hexe_core::tree::ContextName::new(c.name()));
        if let Some(child) = node.take() {
            n = n.child(child);
        } else {
            n = n.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
        }
        node = Some(n);
    }
    match node {
        Some(n) => spec = spec.child(n),
        None => spec = spec.state(NodeState::FOCUSABLE | NodeState::FOCUSED),
    }
    LensTree {
        spec,
        resolve: Vec::new(),
    }
}

/// Keys a role owns (rule 12): `(node action, keymap action it rides)`.
/// On the focused node, when it offers the node action, the keymap
/// action's key runs it instead (`Tab` completes a `Field(Path)`); help
/// lists the node action with that key. No chord of its own: the keymap
/// is unchanged.
pub const ROLE_KEYS: &[(&str, &str)] = &[(crate::ui::roles::field::COMPLETE, "focus.next")];

/// The keymap action a role-owned node action `name` rides, if it is one.
pub fn rides(name: &str) -> Option<&'static str> {
    ROLE_KEYS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, key)| *key)
}

/// True when `action` reaching a node of `role` is that role's
/// completion (rule 12): `field.complete` itself, or on a `Field(Path)`
/// the key it rides (`focus.next`, or a bare `Tab` typed into the field).
/// Features with a path field ask this instead of matching keys.
pub fn completes(role: &Role, action: &Action) -> bool {
    if !crate::ui::roles::field::is_path(role) {
        return false;
    }
    let tab = matches!(action, Action::Key(c)
        if c.key == crate::keymap::chord::Key::Tab && c.mods == crate::keymap::Mods::NONE);
    tab || matches!(action, Action::FieldComplete)
        || rides(crate::ui::roles::field::COMPLETE) == Some(action.id())
}

/// The finishing pass: what a node's role or entity brings, whatever view
/// it is in. A text field's role brings [`Action::FieldExpand`]
/// (PT042-A). The pivot (ST6.4, `semantic-tree.md` §6): every node of
/// the tree under `parent` that stands for an entity offers HEXE's pivot
/// ([`Action::PivotOpen`], `Navigation`, `Read`: an agent may open it, as
/// it may on Recast's target) unless it offers it already. The plugin that
/// built a row hears nothing about a pivot (O2). Iterative and bounded by
/// the tree's depth cap. Ids fold as [`TreeBuilder`] folds them: a bar's
/// slot adds no segment (§8.2), or a view's page on the rail would offer
/// actions its nodes cannot resolve.
fn finish_nodes(
    top: &mut NodeSpec,
    parent: NodeId,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) {
    let pivot = Action::PivotOpen;
    let mut stack: Vec<(&mut NodeSpec, NodeId, usize)> = vec![(top, parent, 1)];
    while let Some((node, parent, depth)) = stack.pop() {
        let id = parent.child(&node.key);
        if node.entity.is_some() && !node.actions.iter().any(|a| a.name.as_str() == pivot.id()) {
            node.actions.push(
                hexe_core::tree::NodeAction::new(pivot.id(), pivot.title(), ActionKind::Navigation)
                    .agent(hexe_core::tree::AgentExposure::Read),
            );
            resolve.push((id, ActionName::new(pivot.id()), pivot.clone()));
        }
        // Rule 12: every one-line text field opens in the larger editor.
        if crate::ui::roles::field::larger(&node.role).is_some()
            && !node.state.contains(NodeState::DISABLED)
            && !node
                .actions
                .iter()
                .any(|a| a.name.as_str() == Action::FieldExpand.id())
        {
            let enlarge = Action::FieldExpand;
            node.actions.push(hexe_core::tree::NodeAction::new(
                enlarge.id(),
                enlarge.title(),
                ActionKind::Secondary,
            ));
            resolve.push((id, ActionName::new(enlarge.id()), enlarge));
        }
        if depth >= hexe_core::tree::MAX_DEPTH {
            continue;
        }
        let base = if crate::tree::build::transparent(&node.role) {
            parent
        } else {
            id
        };
        for child in &mut node.children {
            stack.push((child, base, depth + 1));
        }
    }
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
    /// The view's subtree as built, kept for [`View::with_shell`].
    view: NodeSpec,
}

impl View {
    /// The view of a lens (every view is ported, ST6.2).
    pub fn ported(lens: LensTree) -> Self {
        Self::build(lens.spec, lens.resolve)
    }

    fn build(mut lens: NodeSpec, mut resolve: Vec<(NodeId, ActionName, Action)>) -> Self {
        finish_nodes(&mut lens, NodeId::root(&root_key()), &mut resolve);
        let root = NodeSpec::new(
            root_key(),
            Role::Window,
            hexe_core::tree::TreeText::hexe("HEXE"),
        )
        .child(lens.clone());
        Self {
            tree: TreeBuilder::new().build(root),
            resolve,
            view: lens,
        }
    }

    /// The same view with the shell's navigation nodes after it under the
    /// window root, their actions in the resolve table (§8.1, rule 11).
    /// A shell node is never focused, so the focus path, the chain and
    /// [`View::key`] do not change.
    pub fn with_shell(mut self, mut shell: ShellNodes) -> Self {
        for node in &mut shell.nodes {
            finish_nodes(node, NodeId::root(&root_key()), &mut shell.resolve);
        }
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
    /// context groups did; E3: Recast's split comes after the view).
    #[allow(dead_code)] // tests; the app titles groups with its theme's marker
    pub fn node_groups(&self) -> Vec<NodeGroup> {
        self.node_groups_marked(crate::tools::plugin_tab::MARKER)
    }

    /// [`Self::node_groups`] with `marker` leading the title of a plugin's
    /// view (ST6.1): a view labelled by a plugin is titled
    /// `<marker> <plugin> · <Title>`, so a plugin's title never stands as
    /// a HEXE group of its own (`plugin-view-kit-v2.md` §4.3).
    pub fn node_groups_marked(&self, marker: &str) -> Vec<NodeGroup> {
        let path = self.focus();
        let Some(view) = path.get(1) else {
            return Vec::new();
        };
        // A view's page on the left bar is the view, not the bar.
        let label = match view.role {
            Role::Bar(_) => &self.view.label,
            _ => &view.label,
        };
        let base = match &label.origin {
            hexe_core::tree::Origin::Plugin(id) => {
                crate::tools::plugin_tab::group_title(marker, id, &label.text)
            }
            _ => label.text.clone(),
        };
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
                    base.clone()
                } else {
                    format!("{base} · {}", n.label.text)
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

    /// What the view's own node offers while the keys are in it, by id.
    pub fn own_actions(&self) -> std::collections::BTreeSet<String> {
        let path = self.focus();
        let view = path.get(1).filter(|n| matches!(n.role, Role::Lens(_)));
        let all = view.into_iter().flat_map(|n| &n.actions);
        all.map(|a| a.name.as_str().to_owned()).collect()
    }

    /// The entity of the deepest node on the focus path that stands for
    /// one (ST6.4, §6): what a pivot from here is about.
    pub fn focus_entity(&self) -> Option<hexe_core::graph::view::EntityRef> {
        self.focus().iter().rev().find_map(|n| n.entity.clone())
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
        // The id path: a bar's slot is left out (§8.2), so `restore` finds
        // a rail page entry by id wherever `[ui.bars]` puts it.
        self.focus()
            .last()
            .map(|n| self.tree.path(n))
            .unwrap_or_default()
    }

    /// The keymap chain from the focus path, deepest first (`global`
    /// implicit): each node's context.
    pub fn chain(&self) -> Vec<Context> {
        let mut chain = Vec::new();
        for n in self.focus().into_iter().rev() {
            if let Some(c) = n
                .context
                .as_ref()
                .and_then(|c| Context::from_name(c.as_str()))
            {
                let layers = crate::ui::roles::message::vim::expand(c);
                for c in layers.iter().copied().chain([c]) {
                    if !chain.contains(&c) {
                        chain.push(c);
                    }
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
    /// offers it; a chord no node offers keeps the keymap's action
    /// (`global`, a plugin view's own keys). Typed keys ([`Action::Key`])
    /// pass through.
    pub fn key(&self, action: Action) -> Action {
        // Rule 12: a key the focused node's role owns (`Tab` on a path
        // field) runs the role's action there.
        let focused = self.focus().last().copied();
        if let Some(n) = focused.filter(|n| completes(&n.role, &action)) {
            if let Some(a) = self.resolve(n.id, crate::ui::roles::field::COMPLETE) {
                return a.clone();
            }
        }
        if matches!(action, Action::Key(_) | Action::CapturedKey(_)) {
            return action;
        }
        match self.on_focus_path(action.id()) {
            Some((_, resolved)) => resolved.clone(),
            None => action,
        }
    }

    /// Where `find.open` starts a search from the focus (rule 12: the
    /// roles decide, not the feature; the user 2026-12-21, "Ctrl+F starts the
    /// search everywhere"). Up the focus path, deepest first, each node
    /// is asked in turn: its own find, the `SearchBox` it holds (a
    /// message pane's bottom bar), its own filter (`nav.search`, a list
    /// or table), a filter node it holds; a dialog ends the walk (nothing
    /// behind it is searched). `None` when nothing on the path can be
    /// searched: the app then asks the tool for its list filter and,
    /// last, takes [`Self::find_any`].
    pub fn find_open(&self) -> Option<Action> {
        let path = self.focus();
        for n in path.iter().rev() {
            let kids = self.tree.children(n);
            let found = self
                .resolve(n.id, FIND)
                .or_else(|| {
                    kids.iter()
                        .filter(|c| c.role == Role::SearchBox && !self.hidden(c))
                        .find_map(|c| self.resolve(c.id, FIND))
                })
                .or_else(|| self.resolve(n.id, SEARCH))
                .or_else(|| {
                    kids.iter()
                        .filter(|c| !self.hidden(c))
                        .find_map(|c| self.resolve(c.id, SEARCH))
                });
            if let Some(a) = found {
                return Some(a.clone());
            }
            // A dialog traps the focus: nothing behind it is searched.
            if n.state.contains(NodeState::MODAL) {
                return None;
            }
        }
        None
    }

    /// The first search box in view (the message beside a list that has
    /// no filter of its own): where `find.open` goes when the focus has
    /// no search. `None` under a dialog and when the view shows none.
    pub fn find_any(&self) -> Option<Action> {
        if self
            .focus()
            .iter()
            .any(|n| n.state.contains(NodeState::MODAL))
        {
            return None;
        }
        self.tree
            .preorder()
            .filter(|n| n.role == Role::SearchBox && !self.hidden(n))
            .find_map(|n| self.resolve(n.id, FIND))
            .cloned()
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

/// The node action that opens a search box (the message role's bar).
const FIND: &str = "find.open";
/// The node action that opens a list's or table's filter.
const SEARCH: &str = "nav.search";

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
/// toggle, form field, list row or column heading (its sort, ST5) runs its Primary (else Secondary)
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
            | Role::ColumnHeader
    ) {
        return None;
    }
    // A role-owned action (a path field's completion) is a key's and
    // `field.expand` a double click's, never a press's.
    let action = actions
        .of_kind(node, ActionKind::Primary)
        .or_else(|| {
            node.actions
                .iter()
                .filter(|a| {
                    a.kind == ActionKind::Secondary
                        && rides(a.name.as_str()).is_none()
                        && a.name.as_str() != crate::ui::roles::field::EXPAND
                })
                .find_map(|a| actions.get(node.id, a.name.as_str()))
        })?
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
