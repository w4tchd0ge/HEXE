//! One-row notices and empty states (§10): a `Label`, `Status` or `Alert`
//! node drawn as one line (muted, or `danger` for an alert) at the top of
//! the rect it is given, the rest returned; and a pane's empty state, its
//! lines centred and wrapped.

use hexe_core::tree::Role;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use super::Part;
use crate::hit::HitMap;
use crate::theme::Theme;
use crate::tree::Node;

/// Draws `text` (already fitted) as `node`'s one-row notice on the top row
/// of `rect`, records it, and returns the rows under it.
pub fn row(
    node: &Node,
    text: String,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Rect {
    let style = match node.role {
        Role::Alert => Style::default().fg(theme.danger),
        _ => theme.muted(),
    };
    let one = Rect { height: 1, ..rect };
    frame.render_widget(Paragraph::new(Span::styled(text, style)), one);
    hits.place(one, node.id, Part::Body);
    Rect {
        y: rect.y.saturating_add(1),
        height: rect.height.saturating_sub(1),
        ..rect
    }
}

/// Centred, word-wrapped lines (a pane's empty state).
pub fn centered(lines: Vec<Line>, inner: Rect, frame: &mut Frame) {
    let rows = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    let top = inner.height.saturating_sub(rows) / 2;
    let body = Rect {
        y: inner.y.saturating_add(top),
        height: inner.height.saturating_sub(top),
        ..inner
    };
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        body,
    );
}
