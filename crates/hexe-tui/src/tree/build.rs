//! [`TreeBuilder`]: [`NodeSpec`]s in, a [`Tree`] out.
//!
//! The builder assigns every node its id from its key path, caps texts to
//! [`MAX_TEXT_BYTES`], and enforces the rules a spec cannot carry: sibling
//! keys unique, no two paths on one id, depth and size within the caps. A
//! node that breaks one is dropped with its subtree and reported as a
//! [`BuildProblem`]; building never panics and never recurses, so a hostile
//! plugin spec can neither crash HEXE nor exhaust its stack.
//!
//! **Layout.** Nodes live in one arena in breadth-first order, so a node's
//! children are one contiguous slice and the root is index 0.

use std::collections::{HashMap, VecDeque};
use std::ops::Range;

use hexe_core::tree::{
    ContextName, Count, NodeAction, NodeId, NodeKey, NodeSpec, NodeState, Role, SpecIssue,
    SpecProblem, TreeText, MAX_DEPTH, MAX_NODES, MAX_PROBLEMS, MAX_TEXT_BYTES,
};

/// A problem the builder found; the node it names was dropped.
pub type BuildProblem = SpecProblem;

/// One node of a built tree.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Its id (FNV-1a 64 of its key path).
    pub id: NodeId,
    /// Its key among its siblings.
    pub key: NodeKey,
    /// What it is.
    pub role: Role,
    /// Its name.
    pub label: TreeText,
    /// Its value (capped).
    pub value: Option<TreeText>,
    /// Its description (capped).
    pub description: Option<TreeText>,
    /// Its state.
    pub state: NodeState,
    /// What it offers.
    pub actions: Vec<NodeAction>,
    /// The keymap context it adds.
    pub context: Option<ContextName>,
    /// A virtualised list's window.
    pub count: Option<Count>,
    /// The graph entity it stands for (ST6, §6).
    pub entity: Option<hexe_core::graph::view::EntityRef>,
    /// Its depth (the root is 0).
    pub depth: u16,
    /// Its index among its siblings.
    pub ordinal: u32,
    parent: Option<u32>,
    children: Range<u32>,
}

impl Node {
    /// True when everything but the children equals `other`'s (what the
    /// diff calls "changed").
    pub fn same_content(&self, other: &Node) -> bool {
        self.key == other.key
            && self.role == other.role
            && self.label == other.label
            && self.value == other.value
            && self.description == other.description
            && self.state == other.state
            && self.actions == other.actions
            && self.context == other.context
            && self.count == other.count
            && self.entity == other.entity
    }

    /// Number of children.
    pub fn child_count(&self) -> usize {
        self.children.len()
    }
}

/// One frame's semantic tree.
#[derive(Debug, Clone)]
pub struct Tree {
    nodes: Vec<Node>,
    index: HashMap<NodeId, u32>,
    problems: Vec<BuildProblem>,
}

impl Tree {
    /// The root.
    pub fn root(&self) -> Option<&Node> {
        self.nodes.first()
    }

    /// Number of nodes.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// True for a tree with no nodes (never built).
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The node with id `id`.
    pub fn get(&self, id: NodeId) -> Option<&Node> {
        let i = *self.index.get(&id)?;
        self.nodes.get(i as usize)
    }

    /// True when a node has id `id`.
    pub fn contains(&self, id: NodeId) -> bool {
        self.index.contains_key(&id)
    }

    /// The node at key path `path` (root first).
    pub fn by_path(&self, path: &[NodeKey]) -> Option<&Node> {
        let node = self.get(NodeId::of_path(path)?)?;
        // Guard against a hash collision: the keys must match all the way up.
        let mut at = Some(node);
        for key in path.iter().rev() {
            let n = at?;
            if &n.key != key {
                return None;
            }
            at = self.id_parent(n);
        }
        at.is_none().then_some(node)
    }

    /// The key path of `node` its id is folded from, root first: a
    /// `BarSlot` ancestor is left out (§8.2), so `#stats/findings` names
    /// the Findings entry in whichever slot it sits.
    pub fn path(&self, node: &Node) -> Vec<NodeKey> {
        let mut path = Vec::with_capacity(usize::from(node.depth) + 1);
        let mut at = Some(node);
        while let Some(n) = at {
            path.push(n.key.clone());
            at = self.id_parent(n);
        }
        path.reverse();
        path
    }

    /// The nearest ancestor whose key is part of `node`'s id: the parent,
    /// or past a `BarSlot` parent, the bar.
    fn id_parent(&self, node: &Node) -> Option<&Node> {
        let mut at = self.parent(node)?;
        while transparent(&at.role) {
            at = self.parent(at)?;
        }
        Some(at)
    }

    /// The parent of `node`.
    pub fn parent(&self, node: &Node) -> Option<&Node> {
        self.nodes.get(node.parent? as usize)
    }

    /// The children of `node`, in order.
    pub fn children(&self, node: &Node) -> &[Node] {
        let r = node.children.start as usize..node.children.end as usize;
        self.nodes.get(r).unwrap_or(&[])
    }

    /// Every node, breadth first (the arena order).
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// Every node in tree order (depth first, children in order): the order
    /// of Tab focus and of snapshots.
    pub fn preorder(&self) -> impl Iterator<Item = &Node> {
        let mut stack: Vec<&Node> = self.root().into_iter().collect();
        std::iter::from_fn(move || {
            let n = stack.pop()?;
            stack.extend(self.children(n).iter().rev());
            Some(n)
        })
    }

    /// What the builder dropped, and why.
    pub fn problems(&self) -> &[BuildProblem] {
        &self.problems
    }
}

/// Builds trees, reusing the last tree's size as the next capacity.
#[derive(Debug, Default)]
pub struct TreeBuilder {
    capacity: usize,
}

impl TreeBuilder {
    /// A builder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds the tree rooted at `root`. The root is always kept.
    pub fn build(&mut self, mut root: NodeSpec) -> Tree {
        let mut nodes = Vec::with_capacity(self.capacity);
        let mut index = HashMap::with_capacity(self.capacity);
        let mut problems = Vec::new();
        let mut report = |at: NodeId, issue: SpecIssue| {
            if problems.len() < MAX_PROBLEMS {
                problems.push(BuildProblem { at, issue });
            }
        };

        let root_id = NodeId::root(&root.key);
        if let Err(e) = root.key.check() {
            report(root_id, SpecIssue::BadKey(e));
        }
        let kids = std::mem::take(&mut root.children);
        nodes.push(node(root, root_id, None, 0, 0));
        index.insert(root_id, 0u32);

        let mut queue = VecDeque::new();
        if !kids.is_empty() {
            queue.push_back((kids, 0u32));
        }
        let mut full = false;
        while let Some((kids, p)) = queue.pop_front() {
            let Some(parent) = nodes.get(p as usize) else {
                discard(kids);
                continue;
            };
            let depth = usize::from(parent.depth) + 1;
            // A `BarSlot` adds no segment to its children's ids (§8.2): they
            // fold from the bar's id, so a moved entry keeps its id.
            let mut base = parent;
            while transparent(&base.role) {
                match base.parent.and_then(|g| nodes.get(g as usize)) {
                    Some(g) => base = g,
                    None => break,
                }
            }
            let parent_id = base.id;
            if depth > MAX_DEPTH {
                report(parent_id, SpecIssue::TooDeep);
                discard(kids);
                continue;
            }
            let start = nodes.len() as u32;
            let mut ordinal = 0u32;
            for mut spec in kids {
                if nodes.len() >= MAX_NODES {
                    if !full {
                        report(parent_id, SpecIssue::TooManyNodes);
                        full = true;
                    }
                    discard(std::mem::take(&mut spec.children));
                    continue;
                }
                let id = parent_id.child(&spec.key);
                let issue = if let Err(e) = spec.key.check() {
                    Some((id, SpecIssue::BadKey(e)))
                } else if let Some(&j) = index.get(&id) {
                    let twin = nodes
                        .get(j as usize)
                        .is_some_and(|o: &Node| o.parent == Some(p) && o.key == spec.key);
                    Some(if twin {
                        (parent_id, SpecIssue::DuplicateKey(spec.key.clone()))
                    } else {
                        (id, SpecIssue::IdCollision)
                    })
                } else {
                    None
                };
                if let Some((at, issue)) = issue {
                    report(at, issue);
                    discard(std::mem::take(&mut spec.children));
                    continue;
                }
                let grand = std::mem::take(&mut spec.children);
                let i = nodes.len() as u32;
                // `depth` ≤ MAX_DEPTH (64), so it fits.
                nodes.push(node(spec, id, Some(p), depth as u16, ordinal));
                index.insert(id, i);
                ordinal += 1;
                if !grand.is_empty() {
                    queue.push_back((grand, i));
                }
            }
            let end = nodes.len() as u32;
            if let Some(parent) = nodes.get_mut(p as usize) {
                parent.children = start..end;
            }
        }
        self.capacity = nodes.len();
        Tree {
            nodes,
            index,
            problems,
        }
    }
}

/// Whether a node with `role` adds no key segment to its children's ids
/// (a bar's slot, §8.2).
pub fn transparent(role: &Role) -> bool {
    matches!(role, Role::BarSlot(_))
}

/// A node from its spec (children already taken out), texts capped.
fn node(spec: NodeSpec, id: NodeId, parent: Option<u32>, depth: u16, ordinal: u32) -> Node {
    let cap = |mut t: TreeText| {
        t.cap(MAX_TEXT_BYTES);
        t
    };
    Node {
        id,
        key: spec.key,
        role: spec.role,
        label: cap(spec.label),
        value: spec.value.map(cap),
        description: spec.description.map(cap),
        state: spec.state,
        actions: spec.actions,
        context: spec.context,
        count: spec.count,
        entity: spec.entity,
        depth,
        ordinal,
        parent,
        children: 0..0,
    }
}

/// Drops specs without recursing (a deep spec's own `Drop` would).
fn discard(mut stack: Vec<NodeSpec>) {
    while let Some(mut s) = stack.pop() {
        stack.append(&mut s.children);
    }
}
