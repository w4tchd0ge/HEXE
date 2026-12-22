//! `ui_snapshot`'s answer from an [`ExportTree`] (§11 "Agents", §12): the
//! visible tree, nested, with only the actions an agent may run, untrusted
//! text escaped and marked, at most a budget of nodes (breadth-first, so a
//! cut keeps the upper levels).

use std::collections::VecDeque;

use hexe_core::apprentice::ui_tools::{UiAction, UiNode, UiSnapshot};

use super::map::{ExportNode, ExportTree};

/// The snapshot of `tree` with at most `budget` nodes.
pub fn ui_snapshot(tree: &ExportTree, budget: usize) -> UiSnapshot {
    // Breadth-first choice of the kept nodes, then a nested build.
    let mut keep = vec![false; tree.nodes.len()];
    let mut kept = 0usize;
    let mut queue = VecDeque::from([0u32]);
    let mut truncated = false;
    while let Some(i) = queue.pop_front() {
        let Some(n) = tree.get(i) else { continue };
        if kept >= budget {
            truncated = true;
            break;
        }
        if let Some(k) = keep.get_mut(i as usize) {
            *k = true;
        }
        kept += 1;
        queue.extend(n.children.iter().copied());
    }
    let root = tree.get(0).map(|_| build(tree, 0, &keep));
    UiSnapshot {
        root,
        focus: tree.focus.map(|f| f.to_string()),
        nodes: kept,
        truncated,
    }
}

/// The node at `i` and its kept descendants. Recursion is bounded by the
/// tree's depth cap (`MAX_DEPTH`).
fn build(tree: &ExportTree, i: u32, keep: &[bool]) -> UiNode {
    let Some(n) = tree.get(i) else {
        return empty();
    };
    let children = n
        .children
        .iter()
        .filter(|c| keep.get(**c as usize).copied().unwrap_or(false))
        .map(|c| build(tree, *c, keep))
        .collect();
    node(n, children)
}

fn node(n: &ExportNode, children: Vec<UiNode>) -> UiNode {
    UiNode {
        id: n.id.to_string(),
        role: n.role.word().to_owned(),
        label: n.label.clone(),
        value: n.value.clone(),
        description: n.description.clone(),
        untrusted: n.untrusted,
        state: n.state.words().map(str::to_owned).collect(),
        actions: n
            .actions
            .iter()
            .map(|a| UiAction {
                name: a.name.as_str().to_owned(),
                label: a.label.clone(),
            })
            .collect(),
        set_size: n.set_size,
        position: n.position,
        entity: n.entity.clone(),
        children,
    }
}

fn empty() -> UiNode {
    UiNode {
        id: String::new(),
        role: String::new(),
        label: String::new(),
        value: None,
        description: None,
        untrusted: false,
        state: Vec::new(),
        actions: Vec::new(),
        set_size: None,
        position: None,
        entity: None,
        children: Vec::new(),
    }
}
