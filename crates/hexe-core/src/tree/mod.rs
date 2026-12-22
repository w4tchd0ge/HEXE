//! The semantic tree's vocabulary (`docs/arch/semantic-tree.md`, decision
//! D13, WP-T1).
//!
//! Every frame the TUI builds a tree of nodes from its state; the renderer,
//! the export adapter and the dispatcher all read it. This module holds only
//! the plain data a node is described with, so built-ins and plugins share
//! one vocabulary: keys and ids ([`key`]), roles ([`role`]), state flags
//! ([`state`]), actions ([`action`]), text with its origin ([`text`]) and
//! the [`NodeSpec`] a builder or a plugin hands in. The tree type, the
//! builder and the diff live in the TUI (`hexe-tui/src/tree/`). Nothing
//! here knows about cells or the terminal.

pub mod action;
pub mod key;
pub mod role;
pub mod state;
pub mod text;

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

pub use action::{ActionKind, ActionName, AgentExposure, ContextName, NodeAction};
pub use key::{decode_path, encode_path, KeyError, NodeId, NodeKey, MAX_PLUGIN_KEY};
pub use role::{BarEdge, Role, SlotPos};
pub use state::NodeState;
pub use text::{Origin, TreeText, MAX_TEXT_BYTES};

/// Deepest a tree may nest (the root is depth 0). Real screens are about
/// 15 deep; the cap keeps a plugin's spec from exhausting the stack of
/// whoever walks it.
pub const MAX_DEPTH: usize = 64;

/// Most nodes in one tree. A busy screen has a few hundred (lists are
/// virtualised); the cap bounds a plugin's spec.
pub const MAX_NODES: usize = 1 << 18;

/// The window a virtualised list shows of its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Count {
    /// Rows in the whole list.
    pub total: u64,
    /// Index of the first row present as a child.
    pub first_shown: u64,
}

/// The direction a table is sorted in: one type shared by every table and
/// store (docs/design/roles/tables.md §2.1; `history::SortDir` and
/// `findings::SortDir` re-export it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SortDir {
    /// Smallest first.
    #[default]
    Asc,
    /// Largest first.
    Desc,
}

impl SortDir {
    /// The opposite direction.
    pub fn flip(self) -> Self {
        match self {
            Self::Asc => Self::Desc,
            Self::Desc => Self::Asc,
        }
    }
}

/// One node as a builder or a plugin describes it, with its children.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeSpec {
    /// Its key among its siblings.
    pub key: NodeKey,
    /// What it is.
    pub role: Role,
    /// Its name (HEXE's own text for HEXE chrome).
    pub label: TreeText,
    /// Its value, capped to [`MAX_TEXT_BYTES`] by the builder.
    #[serde(default)]
    pub value: Option<TreeText>,
    /// A longer description, capped like `value`.
    #[serde(default)]
    pub description: Option<TreeText>,
    /// Its state.
    #[serde(default)]
    pub state: NodeState,
    /// What it offers.
    #[serde(default)]
    pub actions: Vec<NodeAction>,
    /// The keymap context it adds to the chain.
    #[serde(default)]
    pub context: Option<ContextName>,
    /// For a virtualised list: its total and first shown row.
    #[serde(default)]
    pub count: Option<Count>,
    /// The graph entity the node stands for (ST6, §6): a row of a plugin's
    /// `Rows` pane, any node a builder links. The dispatcher's finishing
    /// pass gives every node with one HEXE's pivot. Serialised as its ref
    /// text.
    #[serde(default, with = "role::entity_text_opt")]
    pub entity: Option<crate::graph::view::EntityRef>,
    /// Its children, in order.
    #[serde(default)]
    pub children: Vec<NodeSpec>,
}

impl NodeSpec {
    /// A node with a key, a role and a label, and nothing else.
    pub fn new(key: NodeKey, role: Role, label: TreeText) -> Self {
        Self {
            key,
            role,
            label,
            value: None,
            description: None,
            state: NodeState::EMPTY,
            actions: Vec::new(),
            context: None,
            count: None,
            entity: None,
            children: Vec::new(),
        }
    }

    /// Sets the entity the node stands for.
    pub fn entity(mut self, entity: crate::graph::view::EntityRef) -> Self {
        self.entity = Some(entity);
        self
    }

    /// Adds a child.
    pub fn child(mut self, child: NodeSpec) -> Self {
        self.children.push(child);
        self
    }

    /// Sets the value.
    pub fn value(mut self, value: TreeText) -> Self {
        self.value = Some(value);
        self
    }

    /// Sets the description (an untrusted text goes here or in the
    /// value, never in the label, §12).
    pub fn description(mut self, description: TreeText) -> Self {
        self.description = Some(description);
        self
    }

    /// Adds state flags.
    pub fn state(mut self, state: NodeState) -> Self {
        self.state |= state;
        self
    }

    /// Adds an action.
    pub fn action(mut self, action: NodeAction) -> Self {
        self.actions.push(action);
        self
    }

    /// Sets the keymap context.
    pub fn context(mut self, context: ContextName) -> Self {
        self.context = Some(context);
        self
    }

    /// Sets the list window.
    pub fn count(mut self, count: Count) -> Self {
        self.count = Some(count);
        self
    }

    /// Checks the whole spec without building it: sibling keys unique, keys
    /// valid, depth and size within the caps. Iterative, so a hostile spec
    /// cannot exhaust the stack; at most [`MAX_PROBLEMS`] problems.
    pub fn validate(&self) -> Vec<SpecProblem> {
        let mut problems = Vec::new();
        let mut report = |at: NodeId, issue: SpecIssue| {
            if problems.len() < MAX_PROBLEMS {
                problems.push(SpecProblem { at, issue });
            }
        };
        let root = NodeId::root(&self.key);
        if let Err(e) = self.key.check() {
            report(root, SpecIssue::BadKey(e));
        }
        let mut seen = 1usize;
        let mut stack = vec![(self, root, 0usize)];
        while let Some((node, id, depth)) = stack.pop() {
            if node.children.is_empty() {
                continue;
            }
            if depth + 1 > MAX_DEPTH {
                report(id, SpecIssue::TooDeep);
                continue;
            }
            let mut keys = HashSet::with_capacity(node.children.len());
            for child in &node.children {
                let child_id = id.child(&child.key);
                if !keys.insert(&child.key) {
                    report(id, SpecIssue::DuplicateKey(child.key.clone()));
                    continue;
                }
                if let Err(e) = child.key.check() {
                    report(child_id, SpecIssue::BadKey(e));
                    continue;
                }
                seen += 1;
                if seen > MAX_NODES {
                    report(id, SpecIssue::TooManyNodes);
                    return problems;
                }
                stack.push((child, child_id, depth + 1));
            }
        }
        problems
    }
}

/// Most problems one check reports.
pub const MAX_PROBLEMS: usize = 256;

/// What is wrong with a spec. A builder drops the offending node (and its
/// subtree) and reports it; nothing panics.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SpecIssue {
    /// Two siblings share a key (reported at the parent).
    #[error("two siblings share the key `{0}`")]
    DuplicateKey(NodeKey),
    /// Two different key paths hash to one id (reported at the id).
    #[error("two key paths share one id")]
    IdCollision,
    /// A key breaks a rule its type cannot carry.
    #[error("bad key: {0}")]
    BadKey(KeyError),
    /// Nested deeper than [`MAX_DEPTH`] (reported at the deepest kept node).
    #[error("nested deeper than {MAX_DEPTH}")]
    TooDeep,
    /// More than [`MAX_NODES`] nodes.
    #[error("more than {MAX_NODES} nodes")]
    TooManyNodes,
}

/// A spec problem and the node it was found at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecProblem {
    /// The node the problem is reported at.
    pub at: NodeId,
    /// What is wrong.
    pub issue: SpecIssue,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(slot: &'static str) -> NodeSpec {
        NodeSpec::new(NodeKey::slot(slot), Role::Group, TreeText::hexe(slot))
    }

    #[test]
    fn a_clean_spec_has_no_problems() {
        let spec = n("root")
            .child(n("a").child(n("x")))
            .child(n("b").child(n("x")));
        assert_eq!(spec.validate(), []);
    }

    #[test]
    fn duplicate_siblings_are_reported_not_panicked() {
        let spec = n("root").child(n("a")).child(n("a"));
        let root = NodeId::root(&NodeKey::slot("root"));
        assert_eq!(
            spec.validate(),
            [SpecProblem {
                at: root,
                issue: SpecIssue::DuplicateKey(NodeKey::slot("a")),
            }]
        );
    }

    #[test]
    fn bad_keys_and_depth_are_reported() {
        let long = NodeSpec::new(
            NodeKey::plugin("p", "k".repeat(65)),
            Role::Group,
            TreeText::plugin("p", "x"),
        );
        let problems = n("root").child(long).validate();
        assert!(matches!(
            problems.as_slice(),
            [SpecProblem {
                issue: SpecIssue::BadKey(KeyError::PluginKeyTooLong(65)),
                ..
            }]
        ));
        let mut deep = n("leaf");
        for _ in 0..=MAX_DEPTH {
            deep = n("d").child(deep);
        }
        assert!(deep
            .validate()
            .iter()
            .any(|p| p.issue == SpecIssue::TooDeep));
    }

    #[test]
    fn specs_round_trip_through_serde() {
        let spec = n("root").child(
            NodeSpec::new(NodeKey::RecastTab(3), Role::Tab, TreeText::hexe("#3"))
                .value(TreeText::target("GET /login"))
                .state(NodeState::SELECTED)
                .action(NodeAction::new(
                    "recast.close_tab",
                    "Close",
                    ActionKind::Destructive,
                ))
                .context(ContextName::new("recast"))
                .count(Count {
                    total: 10,
                    first_shown: 2,
                })
                .entity("host:a.example".parse().unwrap_or_else(|_| unreachable!())),
        );
        let json = serde_json::to_string(&spec).unwrap_or_default();
        assert_eq!(serde_json::from_str::<NodeSpec>(&json).ok(), Some(spec));
        let minimal = r#"{"key":"x","role":"group","label":{"text":"x"}}"#;
        assert!(serde_json::from_str::<NodeSpec>(minimal).is_ok());
    }
}
