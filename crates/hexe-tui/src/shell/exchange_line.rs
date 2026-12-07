//! The exchange column's context line (`docs/ux/shell.md` L7 under the
//! header correction L18, U5): `#id · source · time of day` on the left,
//! the selected row's comment muted and right-aligned. It names which
//! exchange the panes below belong to and repeats nothing in them (no
//! method, path, status, size or time: the request line, the response line
//! and the panes' rules carry those).
//!
//! Give-way: the comment is cut with `…` and drops below 3 cells; then the
//! time of day, then the source; `#id` never drops. In the opened exchange
//! the line runs over both panes and, with no rail, starts with the lens
//! chip ` Traffic ` (mock 5; U5 review): it never drops, like `#id`, and a
//! click opens the lens menu as the list line's chip does.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::action::Action;
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::ui::{ellipsize, width};

/// What the exchange header shows (from the loaded record, never a scan).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExchangeLine {
    /// `#11`.
    pub id: String,
    /// The row's `ToolSource` tag (`proxy`), free of hidden characters.
    pub source: String,
    /// The time of day (`13:46:10`).
    pub time: String,
    /// The selected row's comment, free of hidden characters.
    pub comment: Option<String>,
    /// The lens chip (`Traffic`), drawn first when the line stands alone
    /// (an opened exchange, no rail); set by the app, never by the tool.
    pub chip: Option<String>,
    /// The exchange is opened over the list (UX-01-03): the line starts
    /// with a clickable `‹ back` that runs `back`; set by the app.
    pub back: Option<Action>,
}

/// The way-back label of an opened exchange (UX-01-03).
pub const BACK_LABEL: &str = "‹ back";

/// Fewest cells a comment keeps before it drops.
const MIN_COMMENT: u16 = 3;

impl ExchangeLine {
    /// The header's spans, fullest first: with the time, without it, `#id`.
    fn variants(&self, theme: &Theme) -> [Vec<Span<'static>>; 3] {
        let id = Span::styled(
            self.id.clone(),
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        );
        let sep = || Span::styled(" · ", Style::default().fg(theme.border));
        let src = Span::styled(self.source.clone(), theme.muted());
        let time = Span::styled(self.time.clone(), theme.muted());
        let with = |parts: &[&Span<'static>]| {
            let mut v = vec![id.clone()];
            for p in parts.iter().filter(|p| !p.content.is_empty()) {
                v.push(sep());
                v.push((*p).clone());
            }
            v
        };
        [with(&[&src, &time]), with(&[&src]), vec![id.clone()]]
    }

    /// The line as plain text in `avail` cells (tests).
    #[cfg(test)]
    pub fn text(&self, avail: u16, theme: &Theme) -> String {
        let mut buf = Buffer::empty(Rect::new(0, 0, avail, 1));
        render(
            self,
            Rect::new(0, 0, avail, 1),
            &mut buf,
            &mut HitMap::new(),
            theme,
        );
        (0..avail)
            .map(|x| buf[(x, 0)].symbol().to_owned())
            .collect::<String>()
            .trim_end()
            .to_owned()
    }
}

fn spans_w(spans: &[Span]) -> u16 {
    spans
        .iter()
        .map(|s| width(&s.content))
        .fold(0, u16::saturating_add)
}

/// Draws `line` into the first row of `area`, on `surface`, and records
/// the chip's hit region. Pure.
pub fn render(line: &ExchangeLine, area: Rect, buf: &mut Buffer, hits: &mut HitMap, theme: &Theme) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let mut row = Rect { height: 1, ..area };
    let bar = Style::default().bg(theme.surface).fg(theme.text);
    buf.set_style(row, bar);
    for x in row.left()..row.right() {
        if let Some(c) = buf.cell_mut((x, row.y)) {
            c.set_symbol(" ");
        }
    }
    // The lens chip at the left edge (mock 5: ` Traffic  #11 …`), as on
    // the list's line; the header then keeps its own one-cell padding.
    if let Some(chip) = &line.chip {
        // UX-01-01: the chip opens the lens menu, so it ends in `▾`.
        let text = format!(" {chip} ");
        let w = width(&text)
            .saturating_add(width(super::context_line::MENU_MARK))
            .min(row.width);
        buf.set_line(
            row.x,
            row.y,
            &Line::from(vec![
                Span::styled(text, theme.active_tab()),
                Span::styled(super::context_line::MENU_MARK, theme.muted()),
            ]),
            w,
        );
        hits.push(
            Rect::new(row.x, row.y, w, 1),
            HitTarget::Button(Box::new(Action::LensMenu)),
        );
        row.x = row.x.saturating_add(w);
        row.width = row.width.saturating_sub(w);
    }
    // UX-01-03: an opened exchange starts with a clickable `‹ back` (the
    // same action as the status line's `Esc back`).
    if let Some(back) = &line.back {
        let w = width(BACK_LABEL).saturating_add(1).min(row.width);
        buf.set_line(
            row.x.saturating_add(1),
            row.y,
            &Line::from(Span::styled(BACK_LABEL, theme.accented())),
            w.saturating_sub(1),
        );
        hits.push(
            Rect::new(row.x.saturating_add(1), row.y, w.saturating_sub(1), 1),
            HitTarget::Button(Box::new(back.clone())),
        );
        row.x = row.x.saturating_add(w).saturating_add(1);
        row.width = row.width.saturating_sub(w.saturating_add(1));
        let sep = Span::styled("│", Style::default().fg(theme.border));
        buf.set_line(row.x, row.y, &Line::from(sep), 1.min(row.width));
        row.x = row.x.saturating_add(1);
        row.width = row.width.saturating_sub(1);
    }
    // One cell of padding at each end (mock 1: ` #11 …`).
    let room = row.width.saturating_sub(2);
    let variants = line.variants(theme);
    let Some(head) = variants
        .iter()
        .find(|v| spans_w(v) <= room)
        .or(variants.last())
    else {
        return;
    };
    let head_w = spans_w(head).min(room);
    buf.set_line(
        row.x.saturating_add(1),
        row.y,
        &Line::from(head.clone()),
        room,
    );
    let Some(comment) = &line.comment else {
        return;
    };
    // Three cells between the header and the comment, a cell at the end.
    let free = room.saturating_sub(head_w).saturating_sub(3);
    if free < MIN_COMMENT {
        return;
    }
    let text = ellipsize(comment, free);
    let w = width(&text);
    let x = row.right().saturating_sub(1).saturating_sub(w);
    buf.set_line(x, row.y, &Line::from(Span::styled(text, theme.muted())), w);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(comment: Option<&str>) -> ExchangeLine {
        ExchangeLine {
            id: "#11".into(),
            source: "proxy".into(),
            time: "13:46:10".into(),
            comment: comment.map(str::to_owned),
            chip: None,
            back: None,
        }
    }

    /// Mock 5 (U5 review): standing alone the line starts with the lens
    /// chip, which never drops and opens the lens menu; the header gives
    /// way after it as without one.
    #[test]
    fn the_chip_leads_an_opened_exchange() {
        let t = Theme::default();
        let l = ExchangeLine {
            chip: Some("Traffic".into()),
            ..line(None)
        };
        assert_eq!(l.text(80, &t), " Traffic ▾ #11 · proxy · 13:46:10");
        assert_eq!(l.text(24, &t), " Traffic ▾ #11 · proxy");
        assert_eq!(l.text(15, &t), " Traffic ▾ #11");
        let mut buf = Buffer::empty(Rect::new(0, 0, 40, 1));
        let mut hits = HitMap::new();
        render(&l, Rect::new(0, 0, 40, 1), &mut buf, &mut hits, &t);
        assert_eq!(
            hits.hit(3, 0),
            Some(&HitTarget::Button(Box::new(Action::LensMenu)))
        );
        let chip = t.active_tab();
        if let Some(fg) = chip.fg {
            assert_eq!(buf[(2, 0)].fg, fg, "the chip is active_tab()");
        }
        if let Some(bg) = chip.bg {
            assert_eq!(buf[(2, 0)].bg, bg, "the chip is active_tab()");
        }
    }

    /// UX-01-03: an opened exchange starts with a clickable `‹ back` that
    /// runs the way back (the status line's `Esc back`).
    #[test]
    fn an_opened_exchange_has_a_clickable_back() {
        let t = Theme::default();
        let l = ExchangeLine {
            back: Some(Action::Cancel),
            ..line(None)
        };
        assert_eq!(l.text(60, &t), " ‹ back │ #11 · proxy · 13:46:10");
        let mut buf = Buffer::empty(Rect::new(0, 0, 60, 1));
        let mut hits = HitMap::new();
        render(&l, Rect::new(0, 0, 60, 1), &mut buf, &mut hits, &t);
        assert_eq!(
            hits.hit(2, 0),
            Some(&HitTarget::Button(Box::new(Action::Cancel)))
        );
        assert!(hits.hover_at(2, 0).is_some());
    }

    #[test]
    fn the_header_gives_way_time_then_source_and_id_stays() {
        let t = Theme::default();
        assert_eq!(line(None).text(40, &t), " #11 · proxy · 13:46:10");
        assert_eq!(line(None).text(20, &t), " #11 · proxy");
        assert_eq!(line(None).text(8, &t), " #11");
        assert_eq!(line(None).text(3, &t), " #");
        assert_eq!(line(None).text(0, &t), "");
    }

    #[test]
    fn the_comment_is_right_aligned_cut_then_dropped() {
        let t = Theme::default();
        let s = line(Some("login works")).text(40, &t);
        assert!(s.starts_with(" #11 · proxy · 13:46:10"), "{s}");
        assert!(s.ends_with("login works"), "{s}");
        assert_eq!(s.chars().count(), 39, "one cell kept at the end: {s:?}");
        let s = line(Some("a long comment that will not fit")).text(34, &t);
        assert!(s.ends_with('…'), "{s}");
        // Under three free cells the comment drops before the header.
        let s = line(Some("hello")).text(27, &t);
        assert_eq!(s, " #11 · proxy · 13:46:10");
    }

    #[test]
    fn the_line_is_on_surface() {
        let t = Theme::default();
        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 1));
        render(
            &line(None),
            Rect::new(0, 0, 30, 1),
            &mut buf,
            &mut HitMap::new(),
            &t,
        );
        assert_eq!(buf[(0, 0)].bg, t.surface);
        assert_eq!(buf[(29, 0)].bg, t.surface);
        assert!(buf[(1, 0)].modifier.contains(Modifier::BOLD));
    }
}
