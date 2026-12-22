//! The read-only `Document` role (§10, ST5): a viewer. With an editor
//! payload ([`PaintItem::Editor`]) it draws the editor's view of the raw
//! bytes (rule 2: the bytes are authoritative, non-UTF-8 shows as `\xNN`)
//! with no caret, whatever its focus; without one it draws the node's own
//! value, one line per `\n`, every character through the escape model
//! (`ui/escape.rs`: controls, bidi and zero-width characters shown, never
//! obeyed), muted, cut to the rect. A document never edits: a lens that
//! needs editing uses `RequestView { editable }`.

use hexe_core::tree::NodeState;
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::{Paint, PaintItem, Part};
use crate::editor::EditorView;
use crate::hit::HitMap;
use crate::theme::Theme;
use crate::tree::Node;

/// Draws `node` read-only in `rect`, records it, and returns the editor's
/// view when an editor drew it (its layout note; the caret is never set).
#[allow(dead_code)] // shared role: Traffic's peek keeps its own drawing; lanes B/C (ST5) use it
pub fn draw(
    node: &Node,
    rect: Rect,
    paint: &Paint<'_>,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Option<EditorView> {
    if rect.is_empty() {
        return None;
    }
    hits.place(rect, node.id, Part::Body);
    let focused = node.state.contains(NodeState::FOCUSED);
    if let Some(PaintItem::Editor(ed)) = paint.get(node.id) {
        let mut view = ed.render(rect, frame.buffer_mut(), theme, focused);
        view.cursor = None;
        return Some(view);
    }
    value(node, rect, frame, theme);
    None
}

/// As [`draw`], but a focused editor payload keeps its caret (ST5, lane B's
/// evidence viewer: move and select in a read-only exchange). The bytes
/// still never change: the editor stays read-only in its host.
#[allow(dead_code)] // lane B's evidence viewer is its first user
pub fn draw_with_caret(
    node: &Node,
    rect: Rect,
    paint: &Paint<'_>,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Option<EditorView> {
    if rect.is_empty() {
        return None;
    }
    hits.place(rect, node.id, Part::Body);
    let focused = node.state.contains(NodeState::FOCUSED);
    if let Some(PaintItem::Editor(ed)) = paint.get(node.id) {
        let mut view = ed.render(rect, frame.buffer_mut(), theme, focused);
        if !focused {
            view.cursor = None;
        }
        return Some(view);
    }
    value(node, rect, frame, theme);
    None
}

/// The node's value, line by line through the escape model, muted.
fn value(node: &Node, rect: Rect, frame: &mut Frame, theme: &Theme) {
    let text = node.value.as_ref().map_or("", |v| v.text.as_str());
    let lines: Vec<Line> = text
        .split('\n')
        .take(usize::from(rect.height))
        .map(|l| {
            Line::from(crate::ui::escape::escaped(
                l,
                theme.muted(),
                theme,
                rect.width,
            ))
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), rect);
}

#[cfg(test)]
mod tests {
    use hexe_core::tree::{NodeKey, NodeSpec, Role, TreeText};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use super::*;
    use crate::tree::TreeBuilder;

    fn text_of(buf: &ratatui::buffer::Buffer) -> String {
        (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf.cell((x, y)).map_or(" ", |c| c.symbol()))
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Without a payload the value is drawn line by line through the
    /// escape model: a bidi override and a control show, never act.
    #[test]
    fn a_value_is_drawn_escaped_and_cut() {
        let spec = NodeSpec::new(NodeKey::slot("doc"), Role::Document, TreeText::hexe("Body"))
            .value(TreeText::target("ok\u{202e}evil\nline\u{7}two\nthree"));
        let tree = TreeBuilder::new().build(spec);
        let Some(node) = tree.root() else {
            panic!("no root");
        };
        let theme = Theme::default();
        let mut hits = HitMap::default();
        let mut term = Terminal::new(TestBackend::new(20, 2)).unwrap_or_else(|_| unreachable!());
        let mut view = None;
        let _ = term.draw(|f| {
            view = draw(
                node,
                Rect::new(0, 0, 20, 2),
                &Paint::new(),
                f,
                &mut hits,
                &theme,
            );
        });
        assert!(view.is_none());
        let text = text_of(term.backend().buffer());
        assert!(!text.contains('\u{202e}'), "{text}");
        assert!(!text.contains('\u{7}'), "{text}");
        assert!(text.starts_with("ok"), "{text}");
        assert!(!text.contains("three"), "cut to the rect: {text}");
        assert_eq!(
            hits.layout(),
            &[(Rect::new(0, 0, 20, 2), node.id, Part::Body)]
        );
    }

    /// An editor payload is drawn read-only: no caret even when focused.
    #[test]
    fn an_editor_payload_never_sets_a_caret() {
        let spec = NodeSpec::new(NodeKey::slot("doc"), Role::Document, TreeText::hexe("Body"))
            .state(NodeState::FOCUSABLE | NodeState::FOCUSED);
        let tree = TreeBuilder::new().build(spec);
        let Some(node) = tree.root() else {
            panic!("no root");
        };
        let ed = crate::editor::Editor::new(hexe_core::http::HttpMessage::request(
            b"GET / HTTP/1.1\r\n\r\n".to_vec(),
        ));
        let mut paint = Paint::new();
        paint.put(node.id, PaintItem::Editor(&ed));
        let theme = Theme::default();
        let mut hits = HitMap::default();
        let mut term = Terminal::new(TestBackend::new(30, 3)).unwrap_or_else(|_| unreachable!());
        let mut view = None;
        let _ = term.draw(|f| {
            view = draw(node, Rect::new(0, 0, 30, 3), &paint, f, &mut hits, &theme);
        });
        let Some(view) = view else {
            panic!("the editor drew");
        };
        assert_eq!(view.cursor, None);
        assert!(text_of(term.backend().buffer()).contains("GET / HTTP/1.1"));
    }
}
