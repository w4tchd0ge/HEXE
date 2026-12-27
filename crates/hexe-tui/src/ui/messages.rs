//! Draws the Messages panel (`crate::messages`): a sheet above the status
//! line, over the panes, at its full width.
//!
//! ```text
//! ▸ Messages · 3 ─────────────────────────────────────────── ✕
//!   14:41  ✗ Listener stopped: address already in use
//!   14:20  ! Recast tabs not saved · see log ×4
//!  [Show log file]  [Copy]
//! ```
//!
//! Rows are [`HitTarget::MenuRow`] level 0 (a click selects). A selected
//! message longer than its row is shown whole below the list, as far as
//! the sheet has room. The text was masked and escaped when it was kept.
//! Pure: reads state, writes the frame and the hit map.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear};
use ratatui::Frame;

use crate::action::Action;
use crate::app::AppState;
use crate::hit::{HitMap, HitTarget};
use crate::messages::{MessagesCmd, MessagesPanel};
use crate::toast::ToastLevel;

/// The most message rows shown at once.
const MAX_ROWS: u16 = 10;
/// Rows kept for the rest of a long selected message.
const DETAIL_ROWS: u16 = 3;
/// Cells before a message's text: `  14:41  ✗ `.
const LEAD: u16 = 2;

/// The sheet's rect on `screen` for `len` messages: above the status line,
/// at most half the screen.
pub fn panel(screen: Rect, len: usize) -> Rect {
    let room = screen.height.saturating_sub(1);
    let rows = u16::try_from(len).unwrap_or(u16::MAX).clamp(1, MAX_ROWS);
    // Title, rows, the detail and the buttons.
    let want = rows + DETAIL_ROWS + 2;
    let h = want.min((screen.height / 2).max(5)).min(room);
    Rect::new(
        screen.x,
        screen.bottom().saturating_sub(1).saturating_sub(h),
        screen.width,
        h,
    )
}

/// The rows of `panel` its list, its detail and its buttons take. The
/// detail gives way first.
fn split(panel: Rect) -> (Rect, Rect, u16) {
    let inner = panel.height.saturating_sub(2);
    let detail = if inner > DETAIL_ROWS { DETAIL_ROWS } else { 0 };
    let list = Rect {
        y: panel.y.saturating_add(1),
        height: inner - detail,
        ..panel
    };
    let detail = Rect {
        y: list.bottom(),
        height: detail,
        ..panel
    };
    (list, detail, panel.bottom().saturating_sub(1))
}

/// How many messages `panel` lists at once.
pub fn visible_rows(panel: Rect) -> usize {
    usize::from(split(panel).0.height)
}

/// Draws `p` over `area` (the whole screen).
pub fn render(
    state: &AppState,
    p: &MessagesPanel,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let len = state.messages.len();
    let rect = panel(area, len);
    if rect.height < 3 {
        return;
    }
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Block::default().style(Style::default().bg(theme.surface).fg(theme.text)),
        rect,
    );
    hits.push(rect, HitTarget::Overlay);
    let (list, detail, buttons_y) = split(rect);
    let buf = frame.buffer_mut();

    // The title rule, with the close button at its end.
    let title = format!("{}Messages · {len} ", crate::tools::FOCUS_MARKER);
    let rule = "─".repeat(usize::from(rect.width));
    buf.set_string(
        rect.x,
        rect.y,
        rule,
        Style::default().fg(theme.border_focus),
    );
    buf.set_string(rect.x, rect.y, &title, theme.accented());
    let close = Rect::new(rect.right().saturating_sub(3), rect.y, 3, 1);
    buf.set_string(close.x, close.y, " ✕ ", theme.muted());
    button(hits, close, MessagesCmd::Close);

    let visible = usize::from(list.height);
    let top = p.top.min(len.saturating_sub(visible));
    let mut rest = None;
    if len == 0 {
        buf.set_string(
            list.x + LEAD,
            list.y,
            "No errors or warnings this session",
            theme.muted(),
        );
    }
    for (i, m) in state
        .messages
        .newest_first()
        .enumerate()
        .skip(top)
        .take(visible)
    {
        let y = list.y + u16::try_from(i - top).unwrap_or(0);
        let row = Rect::new(list.x, y, list.width, 1);
        let selected = i == p.selected;
        let color = if m.level == ToastLevel::Error {
            theme.danger
        } else {
            theme.warn
        };
        let lead = format!("  {}  ", m.at);
        let times = if m.times > 1 {
            format!(" ×{}", m.times)
        } else {
            String::new()
        };
        let room = row
            .width
            .saturating_sub(crate::ui::width(&lead))
            .saturating_sub(crate::ui::width(m.level.glyph()))
            .saturating_sub(crate::ui::width(&times))
            .saturating_sub(1);
        let text = crate::ui::ellipsize(&m.text, room);
        if selected {
            buf.set_style(row, theme.selected());
            if text != m.text {
                rest = Some(m.text.clone());
            }
        }
        let on = |s: Style| {
            if selected {
                s.fg(theme.selection_fg)
            } else {
                s
            }
        };
        let line = Line::from(vec![
            Span::styled(lead, on(theme.muted())),
            Span::styled(
                m.level.glyph(),
                on(Style::default().fg(color).add_modifier(Modifier::BOLD)),
            ),
            Span::styled(text, on(Style::default().fg(theme.text))),
            Span::styled(times, on(theme.muted())),
        ]);
        buf.set_line(row.x, y, &line, row.width);
        hits.push(row, HitTarget::MenuRow { level: 0, row: i });
    }

    // What the row has no room for, or where the log file is.
    if let Some(text) = p.log.as_ref().or(rest.as_ref()) {
        let cols = usize::from(detail.width.saturating_sub(LEAD * 2));
        for (y, part) in (detail.y..detail.bottom()).zip(chunks(text, cols)) {
            buf.set_string(detail.x + LEAD, y, part, theme.muted());
        }
    }

    // The buttons.
    let mut x = rect.x + 1;
    for (label, cmd) in [
        ("[Show log file]", MessagesCmd::ShowLog),
        ("[Copy]", MessagesCmd::Copy),
    ] {
        if cmd == MessagesCmd::Copy && len == 0 {
            continue;
        }
        let w = crate::ui::width(label);
        let at = Rect::new(x, buttons_y, w, 1).intersection(rect);
        buf.set_string(at.x, at.y, label, theme.accented());
        button(hits, at, cmd);
        x = x.saturating_add(w).saturating_add(2);
    }
    if len > visible {
        crate::ui::kit::scrollbar::overlay(
            rect,
            list,
            0,
            len,
            top,
            frame.buffer_mut(),
            hits,
            theme,
        );
    }
}

fn button(hits: &mut HitMap, at: Rect, cmd: MessagesCmd) {
    hits.push(at, HitTarget::Button(Box::new(Action::Messages(cmd))));
}

/// `text` in pieces of at most `cols` cells.
fn chunks(text: &str, cols: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut line = String::new();
    let mut used = 0usize;
    for c in text.chars() {
        let mut one = [0u8; 4];
        let w = usize::from(crate::ui::width(c.encode_utf8(&mut one)));
        if used + w > cols.max(1) && !line.is_empty() {
            out.push(std::mem::take(&mut line));
            used = 0;
        }
        line.push(c);
        used += w;
    }
    if !line.is_empty() {
        out.push(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sheet_leaves_the_status_line_and_half_the_screen() {
        for (w, h) in [(60, 16), (80, 24), (100, 30), (173, 53)] {
            for len in [0, 1, 5, 200] {
                let screen = Rect::new(0, 0, w, h);
                let r = panel(screen, len);
                assert_eq!(r.bottom(), h - 1, "{w}x{h} {len}");
                assert!(r.height <= h / 2, "{w}x{h} {len}");
                assert!(visible_rows(r) >= 1, "{w}x{h} {len}");
            }
        }
        // No size panics.
        for h in 0..8 {
            let _ = visible_rows(panel(Rect::new(0, 0, 10, h), 3));
        }
    }

    #[test]
    fn long_text_is_cut_into_pieces_that_fit() {
        assert_eq!(chunks("abcdef", 4), ["abcd", "ef"]);
        assert_eq!(chunks("", 4), Vec::<String>::new());
        assert_eq!(chunks("ab", 0), ["a", "b"]);
    }
}
