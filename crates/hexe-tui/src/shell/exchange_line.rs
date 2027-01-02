//! The exchange column's context line (`docs/ux/shell.md` L7 under the
//! header correction L18, U5): `#id · host · time of day` on the left. It
//! names which exchange the panes below belong to and repeats nothing in
//! them (no method, path, status, size or time: the request line, the
//! response line and the panes' rules carry those).
//!
//! At its right end stand the row's **words** (Traffic,
//! `docs/ux/proxy-history.md` §19): `→ Recast ^R   → Ritual   ● mark
//! note…`, each a click for what its key does; the note word shows the
//! row's comment once there is one. A line without words (the Map's) shows
//! the comment there, muted.
//!
//! Give-way: the words' keys, then the time of day, then the host, then
//! the words; without words the comment is cut with `…` and drops below 3
//! cells, then the time, then the host; `#id` never drops. In the opened exchange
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

/// One thing to do with the shown exchange, as a word on its header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    /// The word (`→ Recast`).
    pub label: std::borrow::Cow<'static, str>,
    /// Its live key (`^R`); set by the app, drawn while there is room.
    pub key: Option<String>,
    /// What a click runs.
    pub action: Action,
}

impl Word {
    /// The word that edits the row's comment.
    fn is_note(&self) -> bool {
        matches!(
            self.action,
            Action::History(crate::tools::proxy::actions::HistoryAction::Comment)
        )
    }
}

impl Word {
    /// The word as a chip says it: the note word is `note`, cut.
    pub(crate) fn text(&self, note: Option<&str>) -> String {
        match note.filter(|_| self.is_note()) {
            Some(n) => ellipsize(n, NOTE_CELLS),
            None => self.label.clone().into_owned(),
        }
    }
}

/// Cells between two words.
pub(crate) const WORD_GAP: u16 = 3;
/// The same where the line would lose the time or the host for them.
const WORD_GAP_TIGHT: u16 = 2;
/// Cells a comment on the note word is cut to while the line fits its
/// parts; free cells widen it.
const NOTE_CELLS: u16 = 12;

/// Each word as drawn: its text (the note word: `note`, cut to `cells`)
/// and its key (with `keys`).
fn word_parts<'a>(
    words: &'a [Word],
    keys: bool,
    note: Option<&str>,
    cells: u16,
) -> Vec<(String, Option<&'a str>, &'a Word)> {
    words
        .iter()
        .map(|w| {
            let text = match note.filter(|_| w.is_note()) {
                Some(n) => ellipsize(n, cells),
                None => w.label.clone().into_owned(),
            };
            (text, w.key.as_deref().filter(|_| keys), w)
        })
        .collect()
}

fn parts_w(parts: &[(String, Option<&str>, &Word)], gap: u16) -> u16 {
    let gaps = u16::try_from(parts.len().saturating_sub(1)).unwrap_or(u16::MAX);
    parts
        .iter()
        .map(|(t, k, _)| width(t).saturating_add(k.map_or(0, |k| width(k).saturating_add(1))))
        .fold(gaps.saturating_mul(gap), u16::saturating_add)
}

/// Cells `words` take, with their keys or without, `gap` cells apart.
pub(crate) fn words_width(words: &[Word], keys: bool, note: Option<&str>, gap: u16) -> u16 {
    parts_w(&word_parts(words, keys, note, NOTE_CELLS), gap)
}

/// Draws `words` flush right in `rect`'s first row (a longer note takes
/// what is free of it), each with its press.
pub(crate) fn draw_words(
    words: &[Word],
    (keys, gap): (bool, u16),
    note: Option<&str>,
    rect: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let free = rect
        .width
        .saturating_sub(words_width(words, keys, note, gap));
    let parts = word_parts(words, keys, note, NOTE_CELLS.saturating_add(free));
    let mut x = rect
        .right()
        .saturating_sub(parts_w(&parts, gap).min(rect.width));
    for (text, key, word) in parts {
        let mut spans = vec![Span::styled(text, theme.accented())];
        if let Some(k) = key {
            spans.push(Span::raw(" "));
            spans.push(Span::styled(k.to_owned(), theme.muted()));
        }
        let w = spans_w(&spans).min(rect.right().saturating_sub(x));
        if w == 0 {
            break;
        }
        buf.set_line(x, rect.y, &Line::from(spans), w);
        hits.push(
            Rect::new(x, rect.y, w, 1),
            HitTarget::Button(Box::new(word.action.clone())),
        );
        x = x.saturating_add(w).saturating_add(gap);
    }
}

/// What the exchange header shows (from the loaded record, never a scan).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExchangeLine {
    /// `#11`.
    pub id: String,
    /// Where it went (`shop.test`), led by the tool that sent it unless it
    /// was the proxy (`recast · shop.test`); free of hidden characters.
    pub source: String,
    /// The time of day (`13:46:10`).
    pub time: String,
    /// The selected row's comment, free of hidden characters.
    pub comment: Option<String>,
    /// What can be done with it, drawn at the right end (Traffic).
    pub words: Vec<Word>,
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
        let title = Line::from(super::context_line::title_spans(chip, row.width, theme));
        let w = u16::try_from(title.width()).map_or(row.width, |w| w.min(row.width));
        buf.set_line(row.x, row.y, &title, w);
        hits.push(
            Rect::new(row.x, row.y, w, 1),
            super::context_line::title_press(),
        );
        super::rail::place_title(Rect::new(row.x, row.y, w, 1), hits);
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
    if !line.words.is_empty() {
        let note = line.comment.as_deref();
        // Fullest first: (header, keys, gap).
        let forms = [
            (0, true, WORD_GAP),
            (0, false, WORD_GAP),
            (0, false, WORD_GAP_TIGHT),
            (1, false, WORD_GAP),
            (1, false, WORD_GAP_TIGHT),
            (2, false, WORD_GAP),
            (2, false, WORD_GAP_TIGHT),
        ];
        let fit = forms.into_iter().find_map(|(v, keys, gap)| {
            let head = variants.get(v)?;
            let need = spans_w(head)
                .saturating_add(WORD_GAP)
                .saturating_add(words_width(&line.words, keys, note, gap));
            (need <= room).then_some((head, (keys, gap)))
        });
        if let Some((head, form)) = fit {
            let head_w = spans_w(head);
            let x = row.x.saturating_add(1);
            buf.set_line(x, row.y, &Line::from(head.clone()), room);
            let taken = head_w.saturating_add(WORD_GAP);
            let right = Rect {
                x: x.saturating_add(taken),
                width: room.saturating_sub(taken),
                ..row
            };
            draw_words(&line.words, form, note, right, buf, hits, theme);
            return;
        }
    }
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
            words: Vec::new(),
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
            Some(&crate::shell::context_line::title_press())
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

    /// §19: the words stand at the right end and run their actions; the
    /// keys go first, then the time, the host, and last the words.
    #[test]
    fn the_words_run_their_actions_and_give_way_last() {
        let t = Theme::default();
        let mut words = crate::tools::peek::exchange_words(&[]);
        words[0].key = Some("^R".into());
        let l = ExchangeLine {
            source: "shop.test".into(),
            words,
            ..line(None)
        };
        let s = l.text(80, &t);
        assert!(s.starts_with(" #11 · shop.test · 13:46:10"), "{s}");
        assert!(
            s.ends_with("→ Recast ^R   → Ritual   ● mark   note…   tag…"),
            "{s}"
        );
        let s = l.text(76, &t);
        assert!(s.contains("13:46:10") && !s.contains("^R"), "{s}");
        let s = l.text(66, &t);
        assert!(s.contains("shop.test") && !s.contains("13:46"), "{s}");
        let s = l.text(54, &t);
        assert!(s.starts_with(" #11   ") && s.ends_with("tag…"), "{s}");
        assert_eq!(l.text(24, &t), " #11 · shop.test");
        let area = Rect::new(0, 0, 80, 1);
        let mut buf = Buffer::empty(area);
        let mut hits = HitMap::new();
        render(&l, area, &mut buf, &mut hits, &t);
        let at = l.text(80, &t).split("→ Recast").next().map_or(0, width);
        assert_eq!(
            hits.hit(at, 0),
            Some(&HitTarget::Button(Box::new(Action::SendToRecast)))
        );
        // The note word is the comment, cut, and still edits it.
        let l = ExchangeLine {
            comment: Some("check the coupon twice".into()),
            ..l
        };
        assert!(l.text(74, &t).contains("check"), "{}", l.text(74, &t));
        assert!(l.text(100, &t).ends_with("check the coupon twice   tag…"));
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
