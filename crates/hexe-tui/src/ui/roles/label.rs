//! The `Label` role as a one-row note (BX5: Recast's `From the browser`
//! line): `label · value` in muted text, the value cut in the middle so both
//! of its ends (what it is, and `not sent`) stay readable. The value is the
//! node's text as the builder capped and cleaned it; a target's text is
//! drawn as text, never interpreted.

use ratatui::layout::Rect;
use ratatui::text::Span;
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;

use super::Part;
use crate::hit::HitMap;
use crate::theme::Theme;
use crate::tree::Node;
use crate::ui::kit::form::middle_cut;
use crate::ui::width;

/// Draws `node` into the first row of `rect` and records it in the layout
/// map.
pub fn draw(node: &Node, rect: Rect, frame: &mut Frame, hits: &mut HitMap, theme: &Theme) {
    if rect.is_empty() {
        return;
    }
    let row = Rect { height: 1, ..rect };
    frame.render_widget(Block::default().style(theme.base()), row);
    let head = format!(" {}", node.label.text);
    let text = match &node.value {
        Some(v) if !v.text.is_empty() => {
            let room = row
                .width
                .saturating_sub(width(&head))
                .saturating_sub(width(" · "));
            format!("{head} · {}", middle_cut(&v.text, room))
        }
        _ => head,
    };
    frame.render_widget(Paragraph::new(Span::styled(text, theme.muted())), row);
    hits.place(row, node.id, Part::Body);
}
