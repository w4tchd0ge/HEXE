//! Drawing the enlarged text field ([`FieldEditor`]): the overlay frame
//! with the field's name, the wrapped text with its selection and caret,
//! the help line of its kind and the two buttons. Pure; the geometry is
//! [`FieldEditor::layout`]'s, which the mouse reads too.

use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::AppState;
use crate::field_editor::{button, glyph, FieldEditor};
use crate::hit::{HitMap, HitTarget};

const ACCEPT: &str = "[ Accept ]";
const CANCEL: &str = "[ Cancel ]";

/// Draws the box in `area`.
pub fn render(
    state: &AppState,
    ed: &FieldEditor,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let l = ed.layout(area);
    frame.render_widget(Clear, l.rect);
    let title = crate::ui::ellipsize(&ed.label, l.rect.width.saturating_sub(4));
    frame.render_widget(super::overlay::overlay_block(state, &title), l.rect);
    hits.push(l.rect, HitTarget::Overlay);

    // The text: a field's underline on every row, so its extent shows.
    let base = Style::default()
        .fg(theme.text)
        .bg(theme.bg)
        .add_modifier(Modifier::UNDERLINED);
    let selected = theme.on_selection(base.fg(theme.selection_fg));
    let selection = ed.input.selection().unwrap_or_default();
    let secret = ed.input.is_secret();
    let rows = ed.rows(l.text.width);
    let chars: Vec<char> = ed.input.text().chars().map(|c| glyph(c, secret)).collect();
    for y in 0..l.text.height {
        let (s, e) = rows
            .get(l.top + usize::from(y))
            .copied()
            .unwrap_or_default();
        let part = |a: usize, b: usize| -> String {
            chars
                .get(a.clamp(s, e)..b.clamp(s, e))
                .map_or_else(String::new, |c| c.iter().collect())
        };
        let (a, b) = selection;
        let text = [part(s, a), part(a, b), part(b.max(s), e)];
        let used: u16 = text.iter().map(|t| crate::ui::width(t)).sum();
        let [before, mid, after] = text;
        let line = Line::from(vec![
            Span::styled(before, base),
            Span::styled(mid, selected),
            Span::styled(after, base),
            Span::styled(
                " ".repeat(usize::from(l.text.width.saturating_sub(used))),
                base,
            ),
        ]);
        let row = Rect {
            y: l.text.y + y,
            height: 1,
            ..l.text
        };
        frame.render_widget(Paragraph::new(line), row);
    }
    let (row, col) = ed.cell_of(&rows, ed.input.cursor());
    if let Ok(y) = u16::try_from(row.saturating_sub(l.top)) {
        if y < l.text.height {
            frame.set_cursor_position(Position::new(
                l.text.x + col.min(l.text.width.saturating_sub(1)),
                l.text.y + y,
            ));
        }
    }
    let stuck = ed.unresolved();
    let help = if stuck {
        Style::default().fg(theme.warn).bg(theme.surface)
    } else {
        theme.muted().bg(theme.surface)
    };
    frame.render_widget(
        Paragraph::new(Span::styled(ed.line(), help)).wrap(Wrap { trim: true }),
        l.help,
    );
    if l.buttons.is_empty() {
        return;
    }
    // Accept first and lit: it is what Enter does.
    let n = ed.input.text().chars().count();
    let count = if ed.input.truncated() {
        format!("{n} characters · the paste was cut")
    } else {
        format!("{n} characters")
    };
    let mut x = l.buttons.x;
    for (text, accept) in [(ACCEPT, true), (CANCEL, false)] {
        let r = Rect::new(x, l.buttons.y, crate::ui::width(text), 1).intersection(l.buttons);
        let style = if accept && stuck {
            Style::default().fg(theme.text_disabled).bg(theme.surface)
        } else {
            theme.button(false, accept)
        };
        frame.render_widget(Paragraph::new(Span::styled(text, style)), r);
        hits.push(r, button(accept));
        x = x.saturating_add(r.width + 2);
    }
    let w = crate::ui::width(&count);
    if x + w <= l.buttons.right() {
        frame.render_widget(
            Paragraph::new(Span::styled(count, theme.muted().bg(theme.surface))),
            Rect::new(l.buttons.right() - w, l.buttons.y, w, 1),
        );
    }
}
