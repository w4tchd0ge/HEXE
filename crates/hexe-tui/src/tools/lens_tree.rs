//! A ported lens's frame tree for its click regions (ST5,
//! `docs/arch/semantic-tree.md` §9, rule 10): the lens builds its tree once
//! per frame and places each control, row and pane it draws at its rect in
//! the layout map ([`HitMap::place_node`]). A control's press is its node's
//! action as the tree resolves it; a row or pane keeps the press it always
//! had (selection, double click, an editor's gestures) as its node's
//! gesture. Used by the lenses still drawn by their own code until their
//! roles exist (Findings, Jobs); their tables draw through the `Table`
//! role ([`Nodes::table`]).

use hexe_core::tree::{ActionKind, ActionName, NodeId, NodeSpec};
use ratatui::layout::Rect;

use crate::action::Action;
use crate::hit::{HitMap, HitTarget};
use crate::tree::{Tree, TreeBuilder};
use crate::ui::roles::{Actions, Part};

/// Marks the column headers of the table at `path` (keys from the root's
/// child) `HIDDEN` where `keep(column index)` is false: the layout's
/// choice for a width; the tree keeps them (§18).
pub(crate) fn hide_columns(
    root: &mut NodeSpec,
    path: &[hexe_core::tree::NodeKey],
    keep: impl Fn(usize) -> bool,
) {
    let header = crate::ui::roles::table::header_key();
    let mut at = root;
    for key in path.iter().chain(std::iter::once(&header)) {
        let Some(next) = at.children.iter_mut().find(|c| c.key == *key) else {
            return;
        };
        at = next;
    }
    for (i, h) in at.children.iter_mut().enumerate() {
        if !keep(i) {
            h.state |= hexe_core::tree::NodeState::HIDDEN;
        }
    }
}

/// The frame's tree and its resolve table.
pub(crate) struct Nodes {
    tree: Tree,
    resolve: Vec<(NodeId, ActionName, Action)>,
}

impl Nodes {
    /// The tree built from `spec` (the window root) and its table.
    pub(crate) fn new(spec: NodeSpec, resolve: Vec<(NodeId, ActionName, Action)>) -> Self {
        Self {
            tree: TreeBuilder::new().build(spec),
            resolve,
        }
    }

    /// Node `id`, if the tree holds it (a lens drawing a node's text).
    pub(crate) fn get(&self, id: NodeId) -> Option<&crate::tree::Node> {
        self.tree.get(id)
    }

    /// Places node `id` at `rect`; a press runs its action as the tree
    /// resolves it (the dispatcher's gesture, else its `Primary` action
    /// for a column header, a tab or a text field). A node the tree does
    /// not hold is not placed.
    pub(crate) fn place(&self, hits: &mut HitMap, rect: Rect, id: NodeId) {
        let Some(node) = self.tree.get(id) else {
            return;
        };
        let actions = Actions(&self.resolve);
        let press = crate::dispatch::gesture(node, actions, false).or_else(|| {
            actions
                .of_kind(node, ActionKind::Primary)
                .map(|a| HitTarget::Button(Box::new(a.clone())))
        });
        hits.place_node(rect, id, Part::Body, press);
    }

    /// The frame's resolve table, for a role renderer that places a
    /// node's controls itself (the message role's view switch).
    pub(crate) fn actions(&self) -> Actions<'_> {
        Actions(&self.resolve)
    }

    /// The frame's tree (a lens that draws by its own code reads its
    /// titles, rows and controls from it).
    pub(crate) fn tree(&self) -> &Tree {
        &self.tree
    }

    /// Draws the `Table` node `id` through the table role in `rect`
    /// (header, rows, their hit regions); `None` when the tree lacks it or
    /// `rect` is too small.
    pub(crate) fn table(
        &self,
        id: NodeId,
        look: &crate::ui::roles::table::Look,
        rect: Rect,
        frame: &mut ratatui::Frame,
        hits: &mut HitMap,
        theme: &crate::theme::Theme,
    ) -> Option<Rect> {
        let node = self.tree.get(id)?;
        crate::ui::roles::table::draw(
            &self.tree,
            node,
            look,
            &Actions(&self.resolve),
            rect,
            frame,
            hits,
            theme,
        )
    }

    /// Places node `id` at `rect` with the press it always had (a row's
    /// selection, a pane's focus, a dialog button's release); without the
    /// node, the press alone.
    pub(crate) fn place_as(&self, hits: &mut HitMap, rect: Rect, id: NodeId, press: HitTarget) {
        if self.tree.get(id).is_some() {
            hits.place_node(rect, id, Part::Body, Some(press));
        } else {
            hits.push(rect, press);
        }
    }
}

impl Nodes {
    /// Adopts the regions a shared widget pushed since `from` (a
    /// [`HitMap::mark`]) as the nodes `pick` names, when the tree holds
    /// them; the rest stay as pushed (ST5: the Apprentice's card rows).
    pub(crate) fn adopt_since(
        &self,
        hits: &mut HitMap,
        from: usize,
        pick: impl Fn(&HitTarget) -> Option<NodeId>,
    ) {
        hits.adopt_since(from, |t| pick(t).filter(|id| self.tree.get(*id).is_some()));
    }
}

/// The hit map with the frame's tree (ST5 lane C): a lens whose drawing
/// functions record regions as they go passes this instead of the bare
/// map, so each region is placed as its node ([`Placer::node`]) while the
/// rest (notes, scroll bars, gutters) reaches the map through `Deref`.
pub(crate) struct Placer<'a> {
    /// The frame's hit map.
    pub map: &'a mut HitMap,
    /// The frame's tree.
    pub nodes: &'a Nodes,
}

impl Placer<'_> {
    /// Node `id` at `rect` with the press it always had
    /// ([`Nodes::place_as`]).
    pub(crate) fn node(&mut self, rect: Rect, id: NodeId, press: HitTarget) {
        self.nodes.place_as(self.map, rect, id, press);
    }
}

impl std::ops::Deref for Placer<'_> {
    type Target = HitMap;
    fn deref(&self) -> &HitMap {
        self.map
    }
}

impl std::ops::DerefMut for Placer<'_> {
    fn deref_mut(&mut self) -> &mut HitMap {
        self.map
    }
}
