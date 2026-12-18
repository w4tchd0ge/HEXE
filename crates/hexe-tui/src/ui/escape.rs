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
    fn escaped_text_is_the_same_model_as_plain_text() {
        assert_eq!(escaped_text("nmap\u{202e} x\u{1b}"), "nmap\\u{202e} x\\x1b");
        assert_eq!(escaped_text("plain · text"), "plain · text");
        assert_eq!(escaped_text(""), "");
    }

    fn width(s: &str) -> usize {
        usize::from(crate::ui::width(s))
    }
}
