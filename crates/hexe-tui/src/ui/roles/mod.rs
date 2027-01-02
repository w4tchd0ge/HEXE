//! Role renderers (`docs/arch/semantic-tree.md` §10, D13 option C): each
//! draws one role of the semantic tree from the [`Tree`](crate::tree::Tree)
//! node, the rect the layout gave it, and — for custom widgets — a
//! [`Paint`] payload keyed by [`NodeId`]. The look of a role is defined
//! here once; a lens cannot draw a toolbar differently from another.
//!
//! Every renderer records what it drew in the frame's **layout map**
//! ([`HitMap::place`](crate::hit::HitMap::place): `(Rect, NodeId, Part)`),
//! the map mouse input resolves against (§9). Until the dispatcher reads it
//! (ST3) a lens bridges its entries to today's hit regions.
//!
//! Built so far (ST2, the Recast pilot): [`toolbar`] (`Toolbar` with
//! `Button`, `ComboBox` chip and `Label` note children), [`message`]
//! (the `RequestView` / `ResponseView` custom widgets over an editor),
//! [`rule`] (a pane's rule: its title forms and its view `TabList`),
//! [`notice`] (one-row `Label` / `Status` / `Alert` notices and a centred
//! empty state), [`dialog`] (a `Dialog` of paragraphs, a field and
//! buttons) and [`context`] (the context line's `TabList`, target and
//! attempts); BX5 adds [`label`] (a `Label` as a one-row note); QA-2777
//! adds [`form`] (a form `Dialog` whose rows the lens lays out: fields,
//! button rows, toned rows, a strip) and [`field`] (the `Field` role);
//! ST5 adds [`table`] (`Table` with its `ColumnHeader`s and a virtualised
//! window of `Row`s of `Cell`s) and [`document`] (a read-only `Document`
//! viewer). [`reorder`] is behaviour, not a look: dragging the items of a
//! list whose order the user owns.

use std::collections::HashMap;

use hexe_core::tree::{ActionKind, ActionName, NodeId};

use crate::action::Action;
use crate::tree::{Node, Tree};

use crate::editor::Editor;
use crate::hit::HitMap;
use crate::line_input::LineInput;
use crate::render_view::RenderPane;

pub mod bar;
pub mod context;
pub mod dialog;
pub mod document;
pub mod field;
pub mod form;
pub mod label;
pub mod message;
pub mod notice;
pub mod reorder;
pub mod rule;
pub mod table;
pub mod table_state;
pub mod tablist;
pub mod toolbar;

/// Which part of a node a layout-map rect is (§9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    /// The node itself (a button, a pane's content).
    Body,
    /// Its header or rule row.
    Header,
    /// A split's divider.
    Divider,
    /// A scrollbar (recorded once a list role renderer draws one).
    #[allow(dead_code)]
    Scrollbar,
}

/// What a custom widget draws beyond its node's text: borrowed handles to
/// state the frame already holds. Never in `NodeSpec`, never exported.
#[derive(Debug, Clone, Copy)]
pub enum PaintItem<'a> {
    /// A message editor (the request editor, the response body).
    Editor(&'a Editor),
    /// The Render view of a response (its chips and its page).
    Render(&'a RenderPane),
    /// A one-line text field being edited (a dialog's name, the target).
    Input(&'a LineInput),
    /// A message pane's bottom bar: its find state (keyed by the bar's
    /// `SearchBox` node).
    Find(&'a message::Find),
}

/// The frame's paint payloads, keyed by node.
#[derive(Debug, Default)]
pub struct Paint<'a> {
    items: HashMap<NodeId, PaintItem<'a>>,
}

impl<'a> Paint<'a> {
    /// No payloads.
    pub fn new() -> Self {
        Self::default()
    }

    /// Hands `item` to the widget drawing node `id`.
    pub fn put(&mut self, id: NodeId, item: PaintItem<'a>) {
        self.items.insert(id, item);
    }

    /// The payload for node `id`.
    pub fn get(&self, id: NodeId) -> Option<PaintItem<'a>> {
        self.items.get(&id).copied()
    }
}

/// A lens's resolve table (§7): which [`Action`] each node action runs.
/// Role renderers take what a click runs from it, never from state.
#[derive(Debug, Clone, Copy)]
pub struct Actions<'a>(pub &'a [(NodeId, ActionName, Action)]);

impl<'a> Actions<'a> {
    /// The action node `id` offers as `name`.
    pub fn get(&self, id: NodeId, name: &str) -> Option<&'a Action> {
        self.0
            .iter()
            .find(|(n, a, _)| *n == id && a.as_str() == name)
            .map(|(_, _, act)| act)
    }

    /// `node`'s first action of `kind`, resolved.
    pub fn of_kind(&self, node: &Node, kind: ActionKind) -> Option<&'a Action> {
        self.all_of_kind(node, kind).into_iter().next()
    }

    /// Every action of `kind` on `node`, in the node's order, resolved.
    pub fn all_of_kind(&self, node: &Node, kind: ActionKind) -> Vec<&'a Action> {
        node.actions
            .iter()
            .filter(|a| a.kind == kind)
            .filter_map(|a| self.get(node.id, a.name.as_str()))
            .collect()
    }

    /// The wheel over a list that scrolls by itself (a page of the left
    /// bar): `node`'s two navigation actions, down then up, over its blank
    /// cells and over everything in it (a row is the topmost region of its
    /// cells). The two need names of their own: [`Self::get`] finds an
    /// action by its name.
    pub fn wheel(&self, tree: &Tree, node: &Node, hits: &mut HitMap) {
        if let [down, up] = self.all_of_kind(node, ActionKind::Navigation).as_slice() {
            debug_assert_ne!(down, up, "both directions resolve to one action");
            let mut inside = vec![node];
            while let Some(n) = inside.pop() {
                hits.wheel_node(n.id, (*up).clone(), (*down).clone());
                inside.extend(tree.children(n));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use hexe_core::tree::{NodeAction, NodeKey, NodeSpec, Role, TreeText};

    use super::*;
    use crate::tree::TreeBuilder;

    /// A node's actions resolve through the table by kind, in the node's
    /// order; an action the table lacks resolves to nothing.
    #[test]
    fn actions_resolve_by_kind_in_node_order() {
        let spec = NodeSpec::new(NodeKey::slot("t"), Role::Tab, TreeText::hexe("#1"))
            .action(NodeAction::new("a.press", "Press", ActionKind::Primary))
            .action(NodeAction::new("a.next", "Next", ActionKind::Navigation))
            .action(NodeAction::new("a.prev", "Prev", ActionKind::Navigation))
            .action(NodeAction::new("a.gone", "Gone", ActionKind::Destructive));
        let tree = TreeBuilder::new().build(spec);
        let Some(n) = tree.root() else {
            panic!("no root");
        };
        let table = vec![
            (n.id, ActionName::new("a.prev"), Action::RecastTabPrev),
            (n.id, ActionName::new("a.press"), Action::Confirm),
            (n.id, ActionName::new("a.next"), Action::RecastTabNext),
        ];
        let a = Actions(&table);
        assert_eq!(a.of_kind(n, ActionKind::Primary), Some(&Action::Confirm));
        assert_eq!(
            a.all_of_kind(n, ActionKind::Navigation),
            vec![&Action::RecastTabNext, &Action::RecastTabPrev]
        );
        assert_eq!(a.of_kind(n, ActionKind::Destructive), None);
    }
}
