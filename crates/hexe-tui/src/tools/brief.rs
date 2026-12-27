//! The lens shell's **brief view** of a message (U4, `docs/ux/shell.md` L8):
//! the start line, the headers that are not on the fold list
//! (`[ui] brief_fold_headers`), one fold line naming the folded headers,
//! then the body.
//!
//! ```text
//!  POST /api/v1/cart HTTP/1.1
//!  Host: 127.0.0.1:9000
//!  Cookie: sid=c0ffee1234
//!  Content-Type: application/json
//!  +4 User-Agent · Accept · Proxy-Connection · Content-Length
//!  {"sku":"A-1001","qty":3,"coupon":"WELCOME10"}
//! ```
//!
//! A **read-only display view** over an [`Editor`]'s raw bytes
//! (architecture rule 2): the parts are spans from
//! [`hexe_core::http::brief::Brief`], drawn through the core display model
//! (`\xNN` / `\u{…}` escapes, 1:1 bytes to glyphs) in the editor's own
//! syntax runs, so nothing is tokenized again and no byte is ever changed.
//! It is never an editable buffer: hosts switch an editable pane to `raw`
//! before an edit reaches its editor. A copy of the brief takes the raw
//! bytes of what it shows ([`Brief::shown_bytes`]).
//!
//! Drawing is bounded: only the visible lines are laid out, a body line is
//! walked only until the area is full, and skipping `scroll` lines scans at
//! most the bytes before them.

use hexe_core::http::brief::{Brief, FoldList};
use hexe_core::http::{DisplayOptions, GlyphKind, Glyphs, HttpMessage, Span};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use crate::editor::Editor;
use crate::theme::{Syn, Theme};

/// One logical line of the brief view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    /// Raw bytes: the start line, a kept header line, a body line (no
    /// terminator).
    Text(Span),
    /// The `+N name · name` fold line.
    Fold,
    /// Kept headers past the listed cap.
    More(usize),
    /// An empty row between the head and the body when no fold line
    /// separates them (QA-1723: else a body line such as `X-Admin: 1`
    /// read as one more header).
    Gap,
}

/// The logical lines of the head (start line, kept headers split at their
/// folded continuations, the fold line); bounded by the [`Brief`] caps.
fn head_items(msg: &HttpMessage, b: &Brief) -> Vec<Item> {
    let mut out = Vec::with_capacity(b.kept.len() + 3);
    out.push(Item::Text(b.start));
    for k in &b.kept {
        for piece in split_lines(msg.as_bytes(), *k) {
            out.push(Item::Text(piece));
        }
    }
    if b.more_kept > 0 {
        out.push(Item::More(b.more_kept));
    }
    if b.folded > 0 {
        out.push(Item::Fold);
    } else if b.more_kept == 0 && !b.body.is_empty() {
        out.push(Item::Gap);
    }
    out
}

/// `span` split at LF (a CR before it dropped); a trailing LF ends the last
/// line instead of starting an empty one.
fn split_lines(buf: &[u8], span: Span) -> impl Iterator<Item = Span> + '_ {
    let end = span.end.min(buf.len());
    let mut pos = span.start.min(end);
    let mut done = span.is_empty();
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let rest = buf.get(pos..end)?;
        match rest.iter().position(|b| *b == b'\n') {
            Some(i) => {
                let mut e = pos + i;
                if e > pos && buf.get(e - 1) == Some(&b'\r') {
                    e -= 1;
                }
                let line = Span::new(pos, e);
                pos += i + 1;
                if pos >= end {
                    done = true;
                }
                Some(line)
            }
            None => {
                done = true;
                Some(Span::new(pos, end))
            }
        }
    })
}

/// Logical lines the brief of `msg` has (head plus body lines). Counts the
/// body's line breaks: for scroll clamping in action handlers, not render.
pub fn line_count(msg: &HttpMessage, fold: &FoldList) -> usize {
    let b = Brief::of(msg, fold);
    head_items(msg, &b).len() + split_lines(msg.as_bytes(), b.body).count()
}

/// [`line_count`], stopping at `cap` (bounded work for layout decisions).
pub fn line_count_up_to(msg: &HttpMessage, fold: &FoldList, cap: usize) -> usize {
    let b = Brief::of(msg, fold);
    let head = head_items(msg, &b).len();
    if head >= cap {
        return cap;
    }
    head + split_lines(msg.as_bytes(), b.body).take(cap - head).count()
}

/// The brief's line count, kept per shown message (QA-1727): a scroll key
/// or wheel step used to walk the whole body each time (a 10 MiB body on
/// every notch). Keyed by the host's subject (a history id, a Recast tab
/// and part), the message's length and buffer and the fold list; a host
/// also clears it when the bytes change in place. Logical lines do not
/// depend on the width, so it is not part of the key.
#[derive(Debug, Clone, Default)]
pub struct LineCache {
    /// (subject, part, bytes address, length, fold list) → lines.
    slots: Vec<(LineKey, usize)>,
    /// Counts taken (tests: the cache is used).
    #[cfg_attr(not(test), allow(dead_code))]
    misses: usize,
}

/// What a cached count belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LineKey {
    subject: u64,
    part: u8,
    addr: usize,
    len: usize,
    fold: FoldList,
}

/// Slots a [`LineCache`] keeps (request and response of one exchange, and
/// one more while the selection moves).
const LINE_SLOTS: usize = 4;

impl LineCache {
    /// The brief line count of `msg`, part `part` of `subject`, under
    /// `fold`: counted once, then read back.
    pub fn lines(&mut self, subject: u64, part: u8, msg: &HttpMessage, fold: &FoldList) -> usize {
        let bytes = msg.as_bytes();
        let key = LineKey {
            subject,
            part,
            addr: bytes.as_ptr() as usize,
            len: bytes.len(),
            fold: fold.clone(),
        };
        if let Some((_, n)) = self.slots.iter().find(|(k, _)| *k == key) {
            return *n;
        }
        let n = line_count(msg, fold);
        self.misses += 1;
        if self.slots.len() >= LINE_SLOTS {
            self.slots.remove(0);
        }
        self.slots.push((key, n));
        n
    }

    /// Forgets every count (the bytes changed in place, the fold list
    /// changed).
    pub fn clear(&mut self) {
        self.slots.clear();
    }

    /// Counts taken so far.
    #[cfg(test)]
    pub fn misses(&self) -> usize {
        self.misses
    }
}

/// What a copy of the brief view of `msg` takes: the raw bytes it shows.
pub fn shown_bytes(msg: &HttpMessage, fold: &FoldList) -> Vec<u8> {
    Brief::of(msg, fold).shown_bytes(msg)
}

/// What [`draw`] drew.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Drawn {
    /// The fold line's cells (a hit target: it opens `raw`).
    pub fold: Option<Rect>,
    /// Rows drawn.
    pub rows: u16,
}

/// The syntax token at byte `off` from sorted, non-overlapping `runs`.
fn syn_at(runs: &[(Span, Syn)], off: usize) -> Syn {
    let i = runs.partition_point(|(s, _)| s.end <= off);
    match runs.get(i) {
        Some((s, syn)) if s.start <= off => *syn,
        _ => Syn::Plain,
    }
}

/// Draws the brief view of `ed`'s message into `area`, from logical line
/// `scroll`, wrapping long lines at the area's width.
pub fn draw(
    ed: &Editor,
    fold: &FoldList,
    scroll: usize,
    area: Rect,
    buf: &mut Buffer,
    theme: &Theme,
) -> Drawn {
    let mut drawn = Drawn::default();
    if area.is_empty() {
        return drawn;
    }
    let msg = ed.message();
    let b = Brief::of(msg, fold);
    let head = head_items(msg, &b);
    let body_skip = scroll.saturating_sub(head.len());
    let items = head.iter().copied().skip(scroll).chain(
        split_lines(msg.as_bytes(), b.body)
            .skip(body_skip)
            .map(Item::Text),
    );
    let mut y = area.y;
    for item in items {
        if y >= area.bottom() {
            break;
        }
        match item {
            Item::Text(span) => {
                y = draw_text(msg, ed.syntax_runs(), span, area, y, buf, theme);
            }
            Item::Fold => {
                let w = draw_fold(msg, &b, Rect::new(area.x, y, area.width, 1), buf, theme);
                drawn.fold = Some(Rect::new(area.x, y, w, 1));
                y += 1;
            }
            Item::More(n) => {
                let s = if n == 1 { "" } else { "s" };
                let text = crate::ui::ellipsize(
                    &format!("… {n} more header{s} (raw shows them)"),
                    area.width,
                );
                buf.set_stringn(
                    area.x,
                    y,
                    &text,
                    usize::from(area.width),
                    Style::default().fg(theme.text_disabled),
                );
                y += 1;
            }
            Item::Gap => y += 1,
        }
    }
    drawn.rows = y - area.y;
    drawn
}

/// Below this many cells a wrapped line has no mark: the text needs them.
const WRAP_MARK_FROM: usize = 12;

/// The mark in front of a wrapped line's further rows (two cells).
fn wrap_mark(theme: &Theme) -> &'static str {
    match theme.glyphs {
        crate::shell::glyphs::Glyphs::Unicode => "↪ ",
        crate::shell::glyphs::Glyphs::Plain => "> ",
    }
}

/// Draws one raw line, wrapped; returns the row after it. A further row of
/// the same line starts with [`wrap_mark`], so it never reads as a line of
/// the message.
fn draw_text(
    msg: &HttpMessage,
    runs: &[(Span, Syn)],
    span: Span,
    area: Rect,
    mut y: u16,
    buf: &mut Buffer,
    theme: &Theme,
) -> u16 {
    let width = usize::from(area.width);
    let hang = if width >= WRAP_MARK_FROM { 2 } else { 0 };
    let mut start = 0usize;
    let mut x = 0usize;
    for g in Glyphs::new(msg.as_bytes(), span, 0, DisplayOptions::default()) {
        if x + g.width > width && x > start {
            start = hang;
            x = hang;
            y += 1;
            if hang > 0 && y < area.bottom() {
                let mark = Style::default().fg(theme.text_disabled);
                buf.set_stringn(area.x, y, wrap_mark(theme), hang, mark);
            }
        }
        if y >= area.bottom() {
            return y;
        }
        let syn = if g.kind.is_escape() {
            Syn::Escape
        } else {
            syn_at(runs, g.span.start)
        };
        let style = theme.syntax.get(syn);
        let cx = area.x.saturating_add(u16::try_from(x).unwrap_or(u16::MAX));
        let room = width.saturating_sub(x);
        match g.kind {
            GlyphKind::Char(c) => {
                let mut tmp = [0u8; 4];
                buf.set_stringn(cx, y, c.encode_utf8(&mut tmp), room, style);
            }
            GlyphKind::Tab | GlyphKind::Byte(_) | GlyphKind::Hidden(_) => {
                buf.set_stringn(cx, y, g.text().to_string(), room, style);
            }
        }
        x += g.width;
    }
    y + 1
}

/// The fold line's text in raw-escape form: a name's bytes as the display
/// model shows them (never a control or bidi character raw).
fn escaped(msg: &HttpMessage, span: Span) -> String {
    Glyphs::new(msg.as_bytes(), span, 0, DisplayOptions::default())
        .map(|g| g.text().to_string())
        .collect()
}

/// Draws `+N name · name · …` cut by cells with `…`; returns its width.
fn draw_fold(msg: &HttpMessage, b: &Brief, row: Rect, buf: &mut Buffer, theme: &Theme) -> u16 {
    let count = format!("+{}", b.folded);
    let names: Vec<String> = b.folded_names.iter().map(|s| escaped(msg, *s)).collect();
    let mut rest = names.join(" · ");
    if b.folded > b.folded_names.len() {
        rest.push_str(" · …");
    }
    let count_style = theme.muted().add_modifier(Modifier::BOLD);
    let names_style = Style::default().fg(theme.text_disabled);
    let line = fold_text(&count, &rest, row.width);
    let cw = crate::ui::width(&count).min(row.width);
    buf.set_stringn(row.x, row.y, &count, usize::from(row.width), count_style);
    let after = line.chars().skip(count.chars().count()).collect::<String>();
    buf.set_stringn(
        row.x + cw,
        row.y,
        &after,
        usize::from(row.width.saturating_sub(cw)),
        names_style,
    );
    crate::ui::width(&line).min(row.width)
}

/// `+N` and the names, cut to `width` cells with `…` (the count is never
/// cut while it fits).
pub fn fold_text(count: &str, names: &str, width: u16) -> String {
    let cw = crate::ui::width(count);
    if names.is_empty() || width <= cw.saturating_add(1) {
        // The count alone; cut only when not even it fits.
        return crate::ui::ellipsize(count, width);
    }
    crate::ui::ellipsize(&format!("{count} {names}"), width)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::EditorOptions;

    fn editor(raw: &[u8], response: bool) -> Editor {
        let msg = if response {
            HttpMessage::response(raw.to_vec())
        } else {
            HttpMessage::request(raw.to_vec())
        };
        Editor::new(msg).with_options(EditorOptions {
            read_only: true,
            wrap: true,
            line_numbers: false,
            show_status: false,
            ..EditorOptions::default()
        })
    }

    fn rows(ed: &Editor, fold: &FoldList, scroll: usize, w: u16, h: u16) -> (Vec<String>, Drawn) {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        let d = draw(ed, fold, scroll, area, &mut buf, &Theme::default());
        let lines = (0..h)
            .map(|y| {
                (0..w)
                    .map(|x| buf[(x, y)].symbol().to_owned())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect();
        (lines, d)
    }

    const CART: &[u8] = b"POST /api/v1/cart HTTP/1.1\r\nHost: 127.0.0.1:9000\r\nUser-Agent: Mozilla/5.0 (X11; Linux x86_64) Firefox/131.0\r\nAccept: */*\r\nProxy-Connection: Keep-Alive\r\nCookie: sid=c0ffee1234\r\nContent-Type: application/json\r\nContent-Length: 45\r\n\r\n{\"sku\":\"A-1001\",\"qty\":3,\"coupon\":\"WELCOME10\"}";

    #[test]
    fn the_mock_request_reads_as_in_mock_4() {
        let ed = editor(CART, false);
        let (lines, d) = rows(&ed, &FoldList::default(), 0, 78, 6);
        assert_eq!(
            lines,
            [
                "POST /api/v1/cart HTTP/1.1",
                "Host: 127.0.0.1:9000",
                "Cookie: sid=c0ffee1234",
                "Content-Type: application/json",
                "+4 User-Agent · Accept · Proxy-Connection · Content-Length",
                r#"{"sku":"A-1001","qty":3,"coupon":"WELCOME10"}"#,
            ]
        );
        assert_eq!(d.rows, 6);
        assert_eq!(d.fold, Some(Rect::new(0, 4, 58, 1)));
        assert_eq!(line_count(ed.message(), &FoldList::default()), 6);
    }

    #[test]
    fn the_fold_line_is_cut_by_cells() {
        let ed = editor(CART, false);
        let (lines, d) = rows(&ed, &FoldList::default(), 0, 30, 6);
        assert_eq!(lines[4], "+4 User-Agent · Accept · Prox…");
        assert_eq!(d.fold.map(|r| r.width), Some(30));
        assert_eq!(fold_text("+5", "Host", 2), "+5");
        assert_eq!(fold_text("+12", "", 10), "+12");
    }

    #[test]
    fn duplicate_folded_names_are_listed_twice() {
        let raw = b"HTTP/1.1 201 Created\r\nServer: BaseHTTP/0.6 Python/3.13.18\r\nDate: Wed, 18 Nov 2026 13:46:10 GMT\r\nContent-Type: application/json\r\nContent-Length: 24\r\nServer: shopd/2.4\r\n\r\n{\"ok\": true, \"items\": 3}";
        let ed = editor(raw, true);
        let (lines, _) = rows(&ed, &FoldList::default(), 0, 78, 4);
        assert_eq!(
            lines,
            [
                "HTTP/1.1 201 Created",
                "Content-Type: application/json",
                "+4 Server · Date · Content-Length · Server",
                r#"{"ok": true, "items": 3}"#,
            ]
        );
    }

    #[test]
    fn scrolling_skips_logical_lines_and_long_lines_wrap() {
        let ed = editor(CART, false);
        let (lines, _) = rows(&ed, &FoldList::default(), 4, 78, 3);
        assert_eq!(
            lines[0],
            "+4 User-Agent · Accept · Proxy-Connection · Content-Length"
        );
        let (lines, _) = rows(&ed, &FoldList::default(), 5, 20, 3);
        // P-DE-6: a further row of one line is marked, a new line is not.
        assert_eq!(
            lines,
            [
                r#"{"sku":"A-1001","qty"#,
                r#"↪ ":3,"coupon":"WELC"#,
                r#"↪ OME10"}"#
            ]
        );
        // Too narrow for the mark: the text keeps every cell.
        let (lines, _) = rows(&ed, &FoldList::default(), 5, 8, 2);
        assert_eq!(lines, [r#"{"sku":""#, r#"A-1001","#]);
        // Past the end: nothing.
        let (_, d) = rows(&ed, &FoldList::default(), 99, 20, 3);
        assert_eq!(d.rows, 0);
    }

    #[test]
    fn non_utf8_and_controls_are_escaped() {
        let raw = b"HTTP/1.1 200 OK\r\nX-Bin: \xff\x1b[2J\xe2\x80\xae\r\nSe\x01rver: x\r\n\r\n\xfe\x00ok\r\nline 2\r\n";
        let ed = editor(raw, true);
        let (lines, _) = rows(&ed, &FoldList::default(), 0, 60, 6);
        assert_eq!(lines[1], r"X-Bin: \xff\x1b[2J\u{202e}");
        assert_eq!(lines[2], r"Se\x01rver: x");
        // Nothing folded: an empty row parts the head from the body.
        assert_eq!(lines[3], "");
        assert_eq!(lines[4], r"\xfe\x00ok");
        assert_eq!(lines[5], "line 2");
        assert_eq!(line_count(ed.message(), &FoldList::default()), 6);
    }

    #[test]
    fn no_headers_no_body_and_no_blank_line() {
        let ed = editor(b"GET / HTTP/1.1\r\n\r\n", false);
        let (lines, d) = rows(&ed, &FoldList::default(), 0, 30, 3);
        assert_eq!(lines[0], "GET / HTTP/1.1");
        assert_eq!(d.rows, 1);
        assert!(d.fold.is_none());
        let ed = editor(b"HTTP/1.1 204 No Content\r\nServer: x", true);
        let (lines, d) = rows(&ed, &FoldList::default(), 0, 30, 3);
        assert_eq!(lines[..2], ["HTTP/1.1 204 No Content", "+1 Server"]);
        assert_eq!(d.rows, 2);
        let ed = editor(b"", false);
        let (_, d) = rows(&ed, &FoldList::default(), 0, 30, 3);
        assert!(d.rows <= 1);
    }

    /// QA-1723: with nothing folded, a body that looks like a header stays
    /// apart from the headers (an empty row); with a fold line, that line
    /// separates them.
    #[test]
    fn a_body_never_reads_as_a_header() {
        let ed = editor(b"GET / HTTP/1.1\r\nCookie: a\r\n\r\nX-Admin: 1", false);
        let (lines, d) = rows(&ed, &FoldList::default(), 0, 30, 5);
        assert_eq!(
            lines[..4],
            ["GET / HTTP/1.1", "Cookie: a", "", "X-Admin: 1"]
        );
        assert_eq!(d.rows, 4);
        assert_eq!(line_count(ed.message(), &FoldList::default()), 4);
        // No body: no gap.
        let ed = editor(b"GET / HTTP/1.1\r\nCookie: a\r\n\r\n", false);
        let (_, d) = rows(&ed, &FoldList::default(), 0, 30, 5);
        assert_eq!(d.rows, 2);
        // Anomalous framing is shown (QA-1722): a second Content-Length.
        let ed = editor(
            b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nContent-Length: 9\r\n\r\nx",
            false,
        );
        let (lines, _) = rows(&ed, &FoldList::default(), 0, 30, 5);
        assert_eq!(
            lines[..4],
            [
                "POST / HTTP/1.1",
                "Host: a",
                "Content-Length: 1",
                "Content-Length: 9"
            ]
        );
    }

    #[test]
    fn a_very_long_line_draws_only_what_fits() {
        let mut raw = b"HTTP/1.1 200 OK\r\nX-Long: ".to_vec();
        raw.extend(std::iter::repeat_n(b'a', 1_000_000));
        raw.extend_from_slice(b"\r\n\r\n");
        let ed = editor(&raw, true);
        let w = crate::testkit::cpu::Work::start();
        for _ in 0..50 {
            let (lines, d) = rows(&ed, &FoldList::default(), 0, 80, 10);
            assert_eq!(d.rows, 10);
            assert!(lines[1].starts_with("X-Long: aaaa"));
        }
        assert!(w.cpu() < std::time::Duration::from_secs(2), "{:?}", w.cpu());
    }

    #[test]
    fn drawing_never_changes_the_bytes() {
        let ed = editor(CART, false);
        let before = ed.message().as_bytes().to_vec();
        let _ = rows(&ed, &FoldList::default(), 0, 40, 10);
        assert_eq!(ed.message().as_bytes(), before.as_slice());
        assert_eq!(
            shown_bytes(ed.message(), &FoldList::default()),
            b"POST /api/v1/cart HTTP/1.1\r\nHost: 127.0.0.1:9000\r\nCookie: sid=c0ffee1234\r\nContent-Type: application/json\r\n\r\n{\"sku\":\"A-1001\",\"qty\":3,\"coupon\":\"WELCOME10\"}"
        );
    }
}
