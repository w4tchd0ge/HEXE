//! The `RequestView` / `ResponseView` custom widget (§10.3): the message
//! editor of the node's [`PaintItem::Editor`] payload, drawn into the rect
//! the layout gave the node's content. Focus is the node's `FOCUSED`
//! state; the bytes come from the payload, never from the node's (capped,
//! summarised) value.

use hexe_core::tree::NodeState;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::{Paint, PaintItem};
use crate::editor::EditorView;
use crate::theme::Theme;
use crate::tree::Node;

/// Draws `node`'s message into `rect` (the pane's content; the layout
/// records the pane itself); `None` when the node has no editor payload
/// (nothing is drawn then).
pub fn draw(
    node: &Node,
    rect: Rect,
    paint: &Paint<'_>,
    buf: &mut Buffer,
    theme: &Theme,
) -> Option<EditorView> {
    let Some(PaintItem::Editor(editor)) = paint.get(node.id) else {
        return None;
    };
    Some(editor.render(rect, buf, theme, node.state.contains(NodeState::FOCUSED)))
}

/// The editor of `node`'s payload (a message pane's status, its brief
/// view), if it has one.
pub fn editor<'a>(node: &Node, paint: &Paint<'a>) -> Option<&'a crate::editor::Editor> {
    match paint.get(node.id)? {
        PaintItem::Editor(e) => Some(e),
        _ => None,
    }
}
