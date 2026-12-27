//! Untrusted text drawn through the escape model: control bytes as
//! `\xNN`, invisible or reordering characters as `\u{…}` (core
//! `http::display`), escapes in the theme's `escape` colour. Nothing the
//! text holds reaches the terminal raw, and no character is dropped or
//! merged: wrapping is by cells, never by words.

use hexe_core::http::display::{DisplayOptions, Glyph, Glyphs};
use hexe_core::http::Span as ByteSpan;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::theme::Theme;

#[cfg(test)]
thread_local! {
    /// Texts laid out through the escape model on this thread (tests:
    /// work budgets that count, not time, what a gesture lays out).
    static LAID_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many texts this thread has laid out through the escape model.
#[cfg(test)]
pub fn laid_out() -> usize {
    LAID_OUT.with(std::cell::Cell::get)
}

fn glyphs(text: &str) -> Glyphs<'_> {
    #[cfg(test)]
    LAID_OUT.with(|n| n.set(n.get() + 1));
    let bytes = text.as_bytes();
    Glyphs::new(
        bytes,
        ByteSpan::new(0, bytes.len()),
        0,
        DisplayOptions::default(),
    )
}

/// Appends `g` to the spans being built, merging runs of one kind.
fn push(
    spans: &mut Vec<Span<'static>>,
    run: &mut (String, bool),
    g: &Glyph,
    base: Style,
    esc: Style,
) {
    let is_esc = g.kind.is_escape();
    if is_esc != run.1 && !run.0.is_empty() {
        let style = if run.1 { esc } else { base };
        spans.push(Span::styled(std::mem::take(&mut run.0), style));
    }
    run.1 = is_esc;
    run.0.push_str(&g.text().to_string());
}

fn flush(spans: &mut Vec<Span<'static>>, run: &mut (String, bool), base: Style, esc: Style) {
    if !run.0.is_empty() {
        let style = if run.1 { esc } else { base };
        spans.push(Span::styled(std::mem::take(&mut run.0), style));
    }
}

/// `text` through the escape model as one plain string (`nmap\u{202e}`),
/// for one-style surfaces such as toasts: nothing is dropped or merged.
pub fn escaped_text(text: &str) -> String {
    glyphs(text).map(|g| g.text().to_string()).collect()
}

/// `text` as spans in `base`, escapes in the escape colour, cut to `max`
/// cells (ending in `…` when cut).
pub fn escaped(text: &str, base: Style, theme: &Theme, max: u16) -> Vec<Span<'static>> {
    let esc = base.fg(theme.escape);
    let max = usize::from(max);
    let total: usize = glyphs(text).map(|g| g.width).sum();
    let room = if total > max {
        max.saturating_sub(1)
    } else {
        max
    };
    let mut spans = Vec::new();
    let mut run = (String::new(), false);
    let mut used = 0usize;
    for g in glyphs(text) {
        if used + g.width > room {
            break;
        }
        push(&mut spans, &mut run, &g, base, esc);
        used += g.width;
    }
    flush(&mut spans, &mut run, base, esc);
    if total > max && max > 0 {
        spans.push(Span::styled("…", base));
    }
    spans
}

/// The start of a value on one line in `max` cells: `head` through the
/// escape model with line breaks and tabs as `\n`, `\r` and `\t`, ending in
/// `…` when it does not fit or when the value (`len` bytes) is longer than
/// `head`.
pub fn value_line(
    head: &[u8],
    len: usize,
    base: Style,
    theme: &Theme,
    max: u16,
) -> Vec<Span<'static>> {
    use hexe_core::http::display::GlyphKind;
    let esc = base.fg(theme.escape);
    let max = usize::from(max);
    // A character cut by the end of `head` is the value's, not a stray
    // byte in it.
    let head = match std::str::from_utf8(head) {
        Err(e) if len > head.len() && e.error_len().is_none() => {
            head.get(..e.valid_up_to()).unwrap_or(head)
        }
        _ => head,
    };
    let mut spans = Vec::new();
    let mut run = (String::new(), false);
    let mut used = 0usize;
    let mut cut = len > head.len();
    // Every glyph takes a cell at least, so `max` of them are enough.
    let all = Glyphs::new(
        head,
        ByteSpan::new(0, head.len()),
        0,
        DisplayOptions::default(),
    );
    // Where the text ends when `…` has to fit behind it.
    let mut parts: Vec<(String, bool, usize)> = Vec::new();
    for g in all {
        let (text, is_esc) = match g.kind {
            GlyphKind::Byte(b'\n') => ("\\n".to_owned(), true),
            GlyphKind::Byte(b'\r') => ("\\r".to_owned(), true),
            GlyphKind::Tab => ("\\t".to_owned(), true),
            k => (g.text().to_string(), k.is_escape()),
        };
        let w = usize::from(crate::ui::width(&text));
        if used + w > max {
            cut = true;
            break;
        }
        used += w;
        parts.push((text, is_esc, w));
    }
    if cut {
        while used + 1 > max {
            let Some((_, _, w)) = parts.pop() else { break };
            used -= w;
        }
    }
    for (text, is_esc, _) in parts {
        if is_esc != run.1 {
            flush(&mut spans, &mut run, base, esc);
        }
        run.1 = is_esc;
        run.0.push_str(&text);
    }
    flush(&mut spans, &mut run, base, esc);
    if cut && max > 0 {
        spans.push(Span::styled("…", base));
    }
    spans
}

/// `text` escaped and wrapped to rows of at most `cols` cells (a glyph is
/// never split; one wider than `cols` gets a row of its own). At least one
/// row, even for empty text.
pub fn wrap_escaped(text: &str, base: Style, theme: &Theme, cols: u16) -> Vec<Line<'static>> {
    let esc = base.fg(theme.escape);
    let cols = usize::from(cols.max(1));
    let mut lines = Vec::new();
    let mut spans = Vec::new();
    let mut run = (String::new(), false);
    let mut used = 0usize;
    for g in glyphs(text) {
        if used + g.width > cols && used > 0 {
            flush(&mut spans, &mut run, base, esc);
            lines.push(Line::from(std::mem::take(&mut spans)));
            used = 0;
        }
        push(&mut spans, &mut run, &g, base, esc);
        used += g.width;
    }
    flush(&mut spans, &mut run, base, esc);
    lines.push(Line::from(spans));
    lines
}

/// Where the rows [`wrap_escaped`] makes of `text` at `cols` start, as
/// character indices into [`escaped_text`] (the first is 0): what a text
/// selection maps screen cells through (playtest A5).
pub fn wrap_starts(text: &str, cols: u16) -> Vec<usize> {
    let cols = usize::from(cols.max(1));
    let mut starts = vec![0];
    let mut used = 0usize;
    let mut at = 0usize;
    for g in glyphs(text) {
        if used + g.width > cols && used > 0 {
            starts.push(at);
            used = 0;
        }
        used += g.width;
        at += g.text().to_string().chars().count();
    }
    starts
}

/// Rows [`wrap_escaped`] makes of `text` at `cols` (at least 1).
pub fn wrapped_rows(text: &str, cols: u16) -> usize {
    let cols = usize::from(cols.max(1));
    let mut rows = 1;
    let mut used = 0usize;
    for g in glyphs(text) {
        if used + g.width > cols && used > 0 {
            rows += 1;
            used = 0;
        }
        used += g.width;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &[Line<'_>]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    }

    #[test]
    fn wrapping_keeps_every_character_and_escapes_controls() {
        let theme = Theme::default();
        let s = "ffuf -w '/x/my  lists/a.txt'\u{1b}[2J";
        let rows = wrap_escaped(s, Style::default(), &theme, 10);
        let joined: String = text(&rows).concat();
        assert_eq!(joined, "ffuf -w '/x/my  lists/a.txt'\\x1b[2J");
        assert!(
            text(&rows).iter().all(|r| width(r) <= 10),
            "{:?}",
            text(&rows)
        );
        assert_eq!(wrapped_rows(s, 10), rows.len());
        assert_eq!(wrapped_rows("", 10), 1);
        assert_eq!(text(&wrap_escaped("", Style::default(), &theme, 4)), [""]);
        // A glyph is never split across rows.
        let e = wrap_escaped("ab\u{202e}", Style::default(), &theme, 4);
        assert_eq!(text(&e), ["ab", "\\u{202e}"]);
    }

    #[test]
    fn wrap_starts_are_the_rows_of_wrap_escaped() {
        let theme = Theme::default();
        for (t, cols) in [
            ("", 5),
            ("abcdefghij", 4),
            ("ab\x1b[0mcd\u{202e}ef", 5),
            ("wide 日本語 text", 3),
            ("x", 1),
        ] {
            let rows = text(&wrap_escaped(t, Style::default(), &theme, cols));
            let all: Vec<char> = escaped_text(t).chars().collect();
            let starts = wrap_starts(t, cols);
            assert_eq!(starts.len(), rows.len(), "{t:?}");
            for (k, row) in rows.iter().enumerate() {
                let end = starts.get(k + 1).copied().unwrap_or(all.len());
                let got: String = all[starts[k]..end].iter().collect();
                assert_eq!(&got, row, "{t:?} row {k}");
            }
        }
    }

    #[test]
    fn a_value_line_shows_every_byte_and_says_when_it_is_cut() {
        let theme = Theme::default();
        let line = |head: &[u8], len: usize, max: u16| -> String {
            super::value_line(head, len, Style::default(), &theme, max)
                .iter()
                .map(|s| s.content.as_ref())
                .collect()
        };
        assert_eq!(
            line(b"{\n\t\"a\": 1\r\n}", 12, 40),
            "{\\n\\t\"a\": 1\\r\\n}"
        );
        assert_eq!(line(b"\x1b[31m\xff", 6, 40), "\\x1b[31m\\xff");
        assert_eq!(line("a\u{202e}b".as_bytes(), 5, 40), "a\\u{202e}b");
        assert_eq!(line(b"abcdef", 6, 6), "abcdef");
        assert_eq!(line(b"abcdef", 6, 5), "abcd…");
        assert_eq!(line(b"abc", 900, 40), "abc…");
        // The é that `head` cuts in half is not shown as a stray byte.
        assert_eq!(line(b"caf\xc3", 900, 40), "caf…");
        assert_eq!(line(b"caf\xc3", 4, 40), "caf\\xc3");
        // An escape is shown whole or not at all.
        assert_eq!(line(b"ab\x00cd", 5, 4), "ab…");
        assert_eq!(line(b"abc", 3, 0), "");
    }

    #[test]
    fn escaped_text_is_the_same_model_as_plain_text() {
        assert_eq!(escaped_text("nmap\u{202e} x\u{1b}"), "nmap\\u{202e} x\\x1b");
        assert_eq!(escaped_text("plain · text"), "plain · text");
        assert_eq!(escaped_text(""), "");
    }

    fn width(s: &str) -> usize {
        usize::from(crate::ui::width(s))
    }
}
