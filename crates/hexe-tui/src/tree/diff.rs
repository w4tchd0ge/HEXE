//! What changed between two frames' trees, by node id
//! (`docs/arch/semantic-tree.md` §11).
//!
//! The export adapter turns a [`TreeDiff`] into one update with AccessKit's
//! rule: every added or changed node sent whole, a parent whenever its child
//! list changed, removed nodes by omission. The diff names ids only; the
//! nodes themselves are read from the new tree.

use hexe_core::tree::NodeId;

use super::build::Tree;

/// The difference between an old and a new tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeDiff {
    /// In the new tree only (new tree's breadth-first order).
    pub added: Vec<NodeId>,
    /// In the old tree only (old tree's breadth-first order).
    pub removed: Vec<NodeId>,
    /// In both, with different content (role, texts, state, actions,
    /// context, count).
    pub changed: Vec<NodeId>,
    /// In both, with a different child id list (order included).
    pub children_changed: Vec<NodeId>,
}

impl TreeDiff {
    /// True when the trees mean the same.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.changed.is_empty()
            && self.children_changed.is_empty()
    }
}

/// The diff from `old` to `new`: one pass over each tree, one hash lookup
/// per node.
pub fn diff(old: &Tree, new: &Tree) -> TreeDiff {
    let mut d = TreeDiff::default();
    for n in new.nodes() {
        let Some(o) = old.get(n.id) else {
            d.added.push(n.id);
            continue;
        };
        if !n.same_content(o) {
            d.changed.push(n.id);
        }
        let (a, b) = (old.children(o), new.children(n));
        if a.len() != b.len() || a.iter().zip(b).any(|(x, y)| x.id != y.id) {
            d.children_changed.push(n.id);
        }
    }
    for o in old.nodes() {
        if !new.contains(o.id) {
            d.removed.push(o.id);
        }
    }
    d
}
