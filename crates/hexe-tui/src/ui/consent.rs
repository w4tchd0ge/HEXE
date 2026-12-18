//! Draws the plugin consent dialog (PC6, `docs/ux/plugin-views.md` §13.4).
//! Pure: it reads the dialog and the app's clock and records hit regions.
//!
//! HEXE draws the frame, the title, every verb and the buttons; the
//! plugin's name, version, description and hosts appear only as values in
//! the body, cleaned (the chrome rule) or, for a host, exactly (a host
//! with a hidden character never passes the manifest). A bullet is never
//! cut: the body scrolls between the pinned buttons and key line, and the
//! scroll cues have cells of their own (the `↓ N more` row under the
//! text, the `↑` column right of it), so no cue ever covers a word.

use std::time::Instant;

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use hexe_core::plugin::Capability;

use crate::action::Action;
use crate::app::AppState;
use crate::consent::{Btn, ConsentDialog, Fit, MIN_SIZE};
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::ui::kit::form::chrome;
use crate::ui::{ellipsize, width};

/// Widest the dialog is.
const MAX_W: u16 = 72;
/// Inner width the three buttons need on one line.
const ONE_LINE: u16 = 61;
/// Gap between buttons on one line.
const GAP: u16 = 3;
/// Widest a bullet's text runs.
const BULLET_W: u16 = 56;
/// The key line, and its short form (stacked buttons).
pub const KEYS: &str = "Tab, arrows move · Enter picks · Esc cancels";
/// The key line at the narrow width.
pub const KEYS_SHORT: &str = "Tab move · Enter pick · Esc cancels";
/// The closing line.
pub const CLOSING: &str = "Nothing runs until you choose. Cancel changes nothing.";
/// The closing line when rows are short.
pub const CLOSING_SHORT: &str = "Nothing runs until you choose.";

/// How one body line is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    /// Plain text.
    Text,
    /// Muted (closing line, not-available heading).
    Muted,
    /// The identity line (bold).
    Strong,
}

/// The dialog laid out in `area`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// The frame.
    pub rect: Rect,
    /// Inside the frame.
    pub inner: Rect,
    /// Every body line.
    lines: Vec<(String, Tone)>,
    /// Rows the body takes: its text rows and, when it scrolls, the cue
    /// row under them.
    pub body_rows: u16,
    /// Body text rows shown.
    text_rows: u16,
    /// The body scrolls (more lines than rows).
    scrolls: bool,
    /// The rows above the body inside the frame (a blank at the top).
    top: u16,
    /// The buttons are stacked.
    pub stacked: bool,
    /// A roomy layout (blank rows, the folder, the long closing line).
    roomy: bool,
}

impl Layout {
    /// What the keys need to know.
    pub fn fit(&self) -> Fit {
        let total = u16::try_from(self.lines.len()).unwrap_or(u16::MAX);
        Fit {
            stacked: self.stacked,
            max_scroll: total.saturating_sub(self.text_rows),
            page: self.text_rows.saturating_sub(1).max(1),
        }
    }
}

/// Word-wraps `text` to `cols` cells; a word longer than a row is broken
/// inside. Never drops a character.
fn wrap(text: &str, cols: u16) -> Vec<String> {
    let cols = cols.max(1);
    let mut out: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in text.split(' ').filter(|w| !w.is_empty()) {
        let w = width(word);
        let room = if line.is_empty() {
            cols
        } else {
            cols.saturating_sub(width(&line) + 1)
        };
        if w <= room {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
            continue;
        }
        if !line.is_empty() {
            out.push(std::mem::take(&mut line));
        }
        if w <= cols {
            line.push_str(word);
            continue;
        }
        // Longer than a row: broken by cells.
        let mut piece = String::new();
        for c in word.chars() {
            let mut next = piece.clone();
            next.push(c);
            if width(&next) > cols {
                out.push(std::mem::take(&mut piece));
            }
            piece.push(c);
        }
        line = piece;
    }
    if !line.is_empty() || out.is_empty() {
        out.push(line);
    }
    out
}

/// The cells kept free right of the body text when it scrolls: a gap and
/// the `↑` cue.
const CUE_COL: u16 = 2;

/// The body lines for an inner width of `inner_w`, leaving `reserve`
/// cells free at the right (the scroll cue's column).
fn body(
    d: &ConsentDialog,
    inner_w: u16,
    reserve: u16,
    roomy: bool,
    plain: bool,
) -> Vec<(String, Tone)> {
    let i = &d.info;
    let body_w = inner_w.saturating_sub(4 + reserve).max(8);
    let mut lines: Vec<(String, Tone)> = Vec::new();
    let mut ident = format!(
        "{} {} · api {}",
        chrome(&i.name, 32),
        chrome(&i.version, 16),
        chrome(&i.api, 8)
    );
    if roomy {
        ident.push_str(" · plugins/");
        ident.push_str(&crate::ui::escape::escaped_text(&i.folder));
    }
    lines.push((ellipsize(&ident, body_w), Tone::Strong));
    let desc = chrome(&i.description, 512);
    if !desc.is_empty() {
        let mut d_lines = wrap(&desc, body_w);
        if d_lines.len() > 2 {
            d_lines.truncate(2);
            if let Some(last) = d_lines.last_mut() {
                *last = ellipsize(&format!("{last} …"), body_w);
                if !last.ends_with('…') {
                    last.push('…');
                }
            }
        }
        lines.extend(d_lines.into_iter().map(|l| (l, Tone::Text)));
    }
    if roomy {
        lines.push((String::new(), Tone::Text));
    }
    if i.reask {
        lines.push((
            "Its files changed since you last allowed it.".to_owned(),
            Tone::Text,
        ));
        lines.push(("Read what it asks again.".to_owned(), Tone::Text));
    }
    lines.push(("It asks to:".to_owned(), Tone::Text));
    let bullet = if plain { "*" } else { "•" };
    // BULLET_W (56) is above 8, so the clamp cannot panic.
    let text_w = body_w.saturating_sub(3).clamp(8, BULLET_W);
    let (now, later): (Vec<&Capability>, Vec<&Capability>) =
        i.asks.iter().partition(|c| c.available());
    for cap in now {
        for (n, row) in wrap(&cap.sentence(), text_w).into_iter().enumerate() {
            let lead = if n == 0 {
                format!(" {bullet} ")
            } else {
                "   ".to_owned()
            };
            lines.push((format!("{lead}{row}"), Tone::Text));
        }
    }
    if !later.is_empty() {
        lines.push(("Not available in this version:".to_owned(), Tone::Muted));
        let cross = if plain { "x" } else { "✗" };
        for cap in later {
            lines.push((format!(" {cross} {cap}"), Tone::Muted));
        }
    }
    if roomy {
        lines.push((String::new(), Tone::Text));
        lines.push((CLOSING.to_owned(), Tone::Muted));
    } else {
        lines.push((CLOSING_SHORT.to_owned(), Tone::Muted));
    }
    lines
}

/// The dialog's place in `area`, or `None` below 60×16 (no dialog opens
/// there).
pub fn layout(d: &ConsentDialog, area: Rect, plain: bool) -> Option<Layout> {
    if area.width < MIN_SIZE.0 || area.height < MIN_SIZE.1 {
        return None;
    }
    let w = MAX_W.min(area.width.saturating_sub(4));
    let inner_w = w.saturating_sub(2);
    let stacked = inner_w < ONE_LINE;
    let roomy = area.height >= 30 && !stacked;
    let mut lines = body(d, inner_w, 0, roomy, plain);
    let n = d.buttons().len() as u16;
    // Pinned under the body: a blank (not when stacked), the buttons, the
    // key line, and a blank at the bottom when roomy.
    let pinned = if stacked { n + 1 } else { 3 + u16::from(roomy) };
    let top = u16::from(roomy);
    let most = area.height.saturating_sub(2);
    let room = most.saturating_sub(2 + pinned + top).max(1);
    let mut total = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    // U1: a body that scrolls gives its cues cells of their own: the last
    // row is the `↓ N more` row, and the text is wrapped short of the
    // `↑` column.
    let scrolls = total > room;
    if scrolls {
        lines = body(d, inner_w, CUE_COL, roomy, plain);
        total = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    }
    let body_rows = total.min(room);
    let text_rows = if scrolls {
        room.saturating_sub(1).max(1)
    } else {
        body_rows
    };
    let h = body_rows + pinned + top + 2;
    let rect = Rect {
        x: area.x + (area.width.saturating_sub(w)) / 2,
        y: area.y + (area.height.saturating_sub(h)) / 2,
        width: w,
        height: h,
    };
    let inner = Rect {
        x: rect.x + 1,
        y: rect.y + 1,
        width: inner_w,
        height: h.saturating_sub(2),
    };
    Some(Layout {
        rect,
        inner,
        lines,
        body_rows,
        text_rows,
        scrolls,
        top,
        stacked,
        roomy,
    })
}

/// The style of a body line.
fn tone_style(t: Tone, theme: &Theme) -> Style {
    match t {
        Tone::Text => theme.base(),
        Tone::Muted => theme.muted(),
        Tone::Strong => theme.base().add_modifier(Modifier::BOLD),
    }
}

/// The frame's title: `Enable <plugin>?` / `Allow more for <plugin>?`
/// (the id cleaned and cut to 20 cells; HEXE's words, never the
/// plugin's).
pub fn title(d: &ConsentDialog) -> String {
    let who = chrome(&d.info.id, 20);
    if d.info.review {
        format!("Allow more for {who}?")
    } else {
        format!("Enable {who}?")
    }
}

/// Draws `d` over `area`.
pub fn render(
    state: &AppState,
    d: &ConsentDialog,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let plain = theme.glyphs == crate::shell::glyphs::Glyphs::Plain;
    let Some(l) = layout(d, area, plain) else {
        return;
    };
    let now: Instant = state.now();
    let armed = d.armed(now) && d.waiting.is_none();
    frame.render_widget(Clear, l.rect);
    let title = title(d);
    let block = super::overlay::overlay_block(state, &title);
    frame.render_widget(block, l.rect);
    hits.push(l.rect, HitTarget::Overlay);
    let x = l.inner.x + 2;
    let body_w = l.inner.width.saturating_sub(4);
    let fit = l.fit();
    let scroll = d.scroll.min(fit.max_scroll);
    let y0 = l.inner.y + l.top;
    for (row, (text, tone)) in l
        .lines
        .iter()
        .skip(usize::from(scroll))
        .take(usize::from(l.text_rows))
        .enumerate()
    {
        let y = y0 + u16::try_from(row).unwrap_or(0);
        let r = Rect::new(x, y, body_w, 1);
        frame.render_widget(
            Paragraph::new(Line::styled(text.clone(), tone_style(*tone, theme))),
            r,
        );
    }
    // A3: the body's scroll bar, on the right border beside its text
    // rows (the cues below keep their own cells).
    if l.scrolls {
        crate::ui::kit::scrollbar::overlay(
            l.rect,
            Rect::new(l.inner.x, y0, l.inner.width, l.text_rows),
            0,
            l.lines.len(),
            usize::from(scroll),
            frame.buffer_mut(),
            hits,
            theme,
        );
    }
    // The scroll cues, in cells no body text is ever drawn in: the row
    // under the text and the column right of it.
    let below = fit.max_scroll.saturating_sub(scroll);
    if below > 0 && l.scrolls && l.body_rows > l.text_rows {
        let arrow = if plain { "v" } else { "↓" };
        let cue = format!("{arrow} {below} more");
        let cw = width(&cue);
        let y = y0 + l.body_rows - 1;
        let r = Rect::new(x + body_w.saturating_sub(cw), y, cw.min(body_w), 1);
        frame.render_widget(Paragraph::new(Line::styled(cue, theme.muted())), r);
    }
    if scroll > 0 && l.scrolls {
        let arrow = if plain { "^" } else { "↑" };
        let cw = width(arrow);
        let r = Rect::new(x + body_w.saturating_sub(cw), y0, cw, 1);
        frame.render_widget(Paragraph::new(Line::styled(arrow, theme.muted())), r);
    }
    // Pinned: the buttons and the key line.
    let mut y = y0 + l.body_rows;
    if !l.stacked {
        y += 1;
    }
    let draw_button = |b: Btn, bx: u16, by: u16, frame: &mut Frame, hits: &mut HitMap| -> u16 {
        let text = format!("[ {} ]", d.label(b));
        let w = width(&text).min((l.inner.x + l.inner.width).saturating_sub(bx));
        let off = b != Btn::Cancel && !armed;
        let style = if off {
            Style::default().fg(theme.text_disabled).bg(theme.surface)
        } else {
            theme.button(false, d.focus == b)
        };
        let r = Rect::new(bx, by, w, 1);
        frame.render_widget(Paragraph::new(Line::from(Span::styled(text, style))), r);
        hits.push(
            r,
            HitTarget::ReleaseButton(Box::new(Action::ConsentButton(b.index()))),
        );
        w
    };
    if l.stacked {
        for b in d.buttons() {
            draw_button(b, x, y, frame, hits);
            y += 1;
        }
        let r = Rect::new(x, y, body_w, 1);
        frame.render_widget(Paragraph::new(Line::styled(KEYS_SHORT, theme.muted())), r);
    } else {
        let mut bx = x;
        for b in d.buttons() {
            let w = draw_button(b, bx, y, frame, hits);
            bx = bx.saturating_add(w).saturating_add(GAP);
        }
        y += 1;
        let r = Rect::new(x + 4, y, body_w.saturating_sub(4), 1);
        frame.render_widget(Paragraph::new(Line::styled(KEYS, theme.muted())), r);
    }
    let _ = l.roomy;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_keeps_every_character_and_breaks_long_words() {
        let long = "a".repeat(30);
        let rows = wrap(&format!("one {long} two"), 10);
        assert_eq!(rows.concat().replace(' ', ""), format!("one{long}two"));
        assert!(rows.iter().all(|r| width(r) <= 10));
        assert_eq!(wrap("", 10), [""]);
    }
}
