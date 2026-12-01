//! Plugin text on its way to the screen: every string a plugin sends goes
//! through the escape model here (core `http::display`: control bytes as
//! `\xNN`, bidi, zero-width and other invisible characters as `\u{…}`,
//! tabs to the next 4-column stop) and becomes [`Cell`]s, one per glyph,
//! that keep their span's role. Cutting (`…`), wrapping and aligning work
//! on cells, so nothing a plugin sends reaches a terminal cell raw and a
//! cut never lands inside an escape.

use std::ops::Range;

use hexe_core::http::display::{is_hidden_char, DisplayOptions, Glyphs};
use hexe_core::http::Span as ByteSpan;
use hexe_core::plugin::view::{StyleRole, StyledLine};
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::theme::{Depth, Theme};

/// One glyph of plugin text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Cell {
    /// What is drawn (a character, a tab's spaces, an escape).
    pub text: String,
    /// Cells it takes (at least 1).
    pub width: u16,
    /// The role of the span it came from.
    pub role: StyleRole,
    /// It is an escape (`\x1b`, `\u{202e}`), drawn in the escape colour.
    pub escape: bool,
    /// A line may break after it (a space or a tab).
    pub space: bool,
}

/// The glyphs of `text` in `role`, the first at display column `col`
/// (tab stops count from the start of the line).
fn push_cells(out: &mut Vec<Cell>, text: &str, role: StyleRole, col: &mut usize) {
    let bytes = text.as_bytes();
    let glyphs = Glyphs::new(
        bytes,
        ByteSpan::new(0, bytes.len()),
        *col,
        DisplayOptions::default(),
    );
    for g in glyphs {
        let shown = g.text().to_string();
        out.push(Cell {
            space: shown.chars().all(|c| c == ' '),
            text: shown,
            width: u16::try_from(g.width).unwrap_or(u16::MAX),
            role,
            escape: g.kind.is_escape(),
        });
        *col = col.saturating_add(g.width);
    }
}

/// The cells of a plugin line.
pub(super) fn cells(line: &StyledLine) -> Vec<Cell> {
    let mut out = Vec::new();
    let mut col = 0;
    for span in &line.spans {
        push_cells(&mut out, &span.text, span.role, &mut col);
    }
    out
}

/// True for a glyph hexe itself draws as structure inside a pane: the
/// box-drawing block (pane borders, the `│` between columns), the focus
/// and selection markers (`▸`, `▶`) and the plugin and project markers
/// (`◇`, `◆`).
fn is_structure_char(c: char) -> bool {
    matches!(c, '\u{2500}'..='\u{257f}' | '▸' | '▶' | '◇' | '◆')
}

/// True for a character that draws as nothing but room: every Unicode
/// white space (the no-break space, the U+2000 block's spaces, U+202F,
/// U+205F, the ideographic space U+3000, ...) and the letters that are
/// drawn blank (the braille blank and the Hangul fillers).
fn is_blank_char(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '\u{2800}' | '\u{3164}' | '\u{115f}' | '\u{1160}' | '\u{ffa0}'
        )
}

/// The cells of a **row** (a list row, a table cell): as [`cells`], with
/// what could pass for the row's own structure made plain (QA-2540):
///
/// - a glyph hexe draws as structure ([`is_structure_char`]) is shown as
///   its escape (`\u{2502}`), like every other character that is not
///   what it seems;
/// - a run of spaces **inside** a span is one space, so text from
///   traffic (`x.test  99999`) cannot fake a second column. The spaces a
///   span starts or ends with stay: that is how a plugin spaces two spans
///   apart, and columns that must line up belong in a table;
/// - every other blank ([`is_blank_char`]: a no-break or ideographic
///   space, which may be two cells wide) counts as a space and is drawn
///   as one, so a run of those is no wider gap either (QA-2552).
pub(super) fn row_cells(line: &StyledLine) -> Vec<Cell> {
    let mut out: Vec<Cell> = Vec::new();
    let mut col = 0;
    for span in &line.spans {
        let mut cells = Vec::new();
        push_cells(&mut cells, &span.text, span.role, &mut col);
        for c in &mut cells {
            if !c.space && !c.escape && !c.text.is_empty() && c.text.chars().all(is_blank_char) {
                c.text = " ".to_owned();
                c.width = 1;
                c.space = true;
            }
        }
        let first = cells.iter().position(|c| !c.space);
        let last = cells.iter().rposition(|c| !c.space);
        let mut in_run = false;
        for (i, mut c) in cells.into_iter().enumerate() {
            let inside = matches!((first, last), (Some(f), Some(l)) if i > f && i < l);
            if c.space && inside {
                if in_run {
                    continue;
                }
                in_run = true;
                c.text = " ".to_owned();
                c.width = 1;
            } else {
                in_run = false;
            }
            let mut chars = c.text.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                if !c.escape && is_structure_char(ch) {
                    c.text = format!("\\u{{{:x}}}", u32::from(ch));
                    c.width = u16::try_from(c.text.len()).unwrap_or(u16::MAX);
                    c.escape = true;
                }
            }
            out.push(c);
        }
    }
    out
}

/// `text` as a list row would show it, as one string: the escape model,
/// the glyphs hexe draws as structure shown as escapes, every run of
/// blanks one space ([`row_cells`]), and none at either end. What a toast
/// shows of a plugin's words (QA-2560): the same rule as the row the words
/// came from, so `pipe│bar.test` reads the same in both places.
pub(crate) fn row_text(text: &str) -> String {
    let line = StyledLine::plain(text.trim_matches(is_blank_char));
    row_cells(&line).iter().map(|c| c.text.as_str()).collect()
}

/// The cells of a plain plugin string in `role`.
pub(super) fn plain_cells(text: &str, role: StyleRole) -> Vec<Cell> {
    let mut out = Vec::new();
    push_cells(&mut out, text, role, &mut 0);
    out
}

/// Cells `cells` take.
pub(super) fn width(cells: &[Cell]) -> u16 {
    cells.iter().fold(0u16, |w, c| w.saturating_add(c.width))
}

/// `cells` cut to `max` cells, ending in `…` when cut (the `…` keeps the
/// role of the cell it replaces). A cell is never split.
pub(super) fn fit(cells: &[Cell], max: u16) -> Vec<Cell> {
    if width(cells) <= max {
        return cells.to_vec();
    }
    if max == 0 {
        return Vec::new();
    }
    let room = max - 1;
    let mut out = Vec::new();
    let mut used = 0u16;
    let mut role = StyleRole::Plain;
    for c in cells {
        role = c.role;
        if used.saturating_add(c.width) > room {
            break;
        }
        used = used.saturating_add(c.width);
        out.push(c.clone());
    }
    out.push(Cell {
        text: "…".to_owned(),
        width: 1,
        role,
        escape: false,
        space: false,
    });
    out
}

/// Word-wraps `cells` to rows of at most `cols` cells: a row ends after
/// the last space before the word that does not fit (the spaces stay on
/// that row, past the edge if need be); a word wider than a row is cut
/// between cells. At least one row, even for no cells. The ranges cover
/// every cell, in order.
pub(super) fn wrap(cells: &[Cell], cols: u16) -> Vec<Range<usize>> {
    let cols = cols.max(1);
    let mut rows = Vec::new();
    let mut start = 0usize;
    // Width of `cells[start..i]`.
    let mut used = 0u16;
    // One past the row's last space, and the width up to there.
    let mut brk: Option<(usize, u16)> = None;
    for (i, c) in cells.iter().enumerate() {
        if c.space {
            used = used.saturating_add(c.width);
            brk = Some((i + 1, used));
            continue;
        }
        if used.saturating_add(c.width) > cols && i > start {
            match brk {
                Some((at, w)) if at > start => {
                    rows.push(start..at);
                    start = at;
                    used = used.saturating_sub(w);
                }
                _ => {
                    rows.push(start..i);
                    start = i;
                    used = 0;
                }
            }
            brk = None;
            // The word carried over is itself wider than a row: cut it.
            if used.saturating_add(c.width) > cols && i > start {
                rows.push(start..i);
                start = i;
                used = 0;
            }
        }
        used = used.saturating_add(c.width);
    }
    rows.push(start..cells.len());
    rows
}

/// The style of a cell: its role's token over `base` (`docs/ux/
/// plugin-views.md` 4.1). On a `selected` row plain and muted text take
/// the row's own colour, and in reverse video every cell does.
pub(super) fn cell_style(cell: &Cell, base: Style, theme: &Theme, selected: bool) -> Style {
    let none = theme.depth() == Depth::None;
    let bold = |st: Style| {
        if none {
            st.add_modifier(Modifier::BOLD)
        } else {
            st
        }
    };
    if cell.escape {
        return theme.tint(base, theme.escape, selected);
    }
    match cell.role {
        StyleRole::Muted if !selected => base.fg(theme.text_muted),
        StyleRole::Accent => bold(theme.tint(base, theme.accent, selected)),
        StyleRole::Ok => theme.tint(base, theme.ok, selected),
        StyleRole::Warn => bold(theme.tint(base, theme.warn, selected)),
        StyleRole::Error => bold(theme.tint(base, theme.danger, selected)),
        StyleRole::Heading => base.add_modifier(Modifier::BOLD),
        StyleRole::Code => theme.tint(base, theme.info, selected),
        // Plain, muted on a selected row, and any role a newer core adds.
        _ => base,
    }
}

/// `cells` as spans over `base`, runs of one style merged.
pub(super) fn spans(
    cells: &[Cell],
    base: Style,
    theme: &Theme,
    selected: bool,
) -> Vec<Span<'static>> {
    let mut out: Vec<Span<'static>> = Vec::new();
    let mut run = String::new();
    let mut run_style = base;
    for c in cells {
        let style = cell_style(c, base, theme, selected);
        if style != run_style && !run.is_empty() {
            out.push(Span::styled(std::mem::take(&mut run), run_style));
        }
        run_style = style;
        run.push_str(&c.text);
    }
    if !run.is_empty() {
        out.push(Span::styled(run, run_style));
    }
    out
}

/// True for a character hexe's own chrome draws between or before names:
/// the box-drawing block (`│` between the status line's segments and
/// around every pane), an ASCII or broken bar (the plain-glyph forms),
/// the path and overflow arrows (`›`, `‹`), the focus marker (`▸`) and
/// the plugin and project markers (`◇`, `◆`).
fn is_chrome_char(c: char) -> bool {
    matches!(
        c,
        '\u{2500}'..='\u{257f}' | '|' | '¦' | '›' | '‹' | '»' | '«' | '▸' | '▶' | '◇' | '◆'
    )
}

/// A plugin's title for hexe's chrome (`docs/ux/plugin-views.md` section
/// 2): hidden characters (control, bidi, zero-width) become `·`, runs of
/// whitespace one space, the ends are trimmed, a leading plugin marker
/// (`◇`, `~`) is stripped so a title cannot fake one, and the result is cut
/// to `max` characters. A character the tab bar or the status line draws
/// as chrome ([`is_chrome_char`]) reads as a space wherever it stands, so
/// `Notes │ Proxy` cannot pass for two tabs (QA-2534).
pub(crate) fn clean_title(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in text.chars() {
        if c.is_whitespace() || is_chrome_char(c) {
            gap = !out.is_empty();
            continue;
        }
        if out.is_empty() && matches!(c, '◇' | '~' | '◆') {
            continue;
        }
        if gap {
            out.push(' ');
            gap = false;
        }
        out.push(if is_hidden_char(c) { '·' } else { c });
    }
    match out.char_indices().nth(max) {
        Some((at, _)) => out.get(..at).unwrap_or_default().trim_end().to_owned(),
        None => out,
    }
}

/// A plugin's action label or reason for hexe's chrome: as
/// [`clean_title`], and without the brackets a button is drawn in, so
/// `Save ] [ Quit hexe` cannot read as two buttons.
pub(crate) fn clean_label(text: &str, max: usize) -> String {
    let plain: String = text
        .chars()
        .map(|c| if matches!(c, '[' | ']') { ' ' } else { c })
        .collect();
    clean_title(&plain, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(cells: &[Cell]) -> String {
        cells.iter().map(|c| c.text.as_str()).collect()
    }

    fn rows(s: &str, cols: u16) -> Vec<String> {
        let cells = plain_cells(s, StyleRole::Plain);
        wrap(&cells, cols)
            .into_iter()
            .map(|r| text(&cells[r]))
            .collect()
    }

    #[test]
    fn hostile_text_is_escaped_cell_by_cell() {
        let line = StyledLine::plain("a\u{1b}[2J").then("\u{202e}x\ty\n", StyleRole::Error);
        let cells = cells(&line);
        assert_eq!(text(&cells), "a\\x1b[2J\\u{202e}x   y\\x0a");
        // Nothing drawn is a control or a hidden character.
        assert!(cells
            .iter()
            .all(|c| c.text.chars().all(|ch| !is_hidden_char(ch))));
        let escapes: Vec<&str> = cells
            .iter()
            .filter(|c| c.escape)
            .map(|c| c.text.as_str())
            .collect();
        assert_eq!(escapes, ["\\x1b", "\\u{202e}", "\\x0a"]);
        // Roles follow the spans.
        assert_eq!(cells[0].role, StyleRole::Plain);
        assert_eq!(cells.last().map(|c| c.role), Some(StyleRole::Error));
    }

    #[test]
    fn a_cut_never_splits_an_escape_or_a_wide_character() {
        let cells = plain_cells("ab\u{202e}cd", StyleRole::Warn);
        // `\u{202e}` is 8 cells: it does not fit in the 3 left after `ab`.
        let cut = fit(&cells, 6);
        assert_eq!(text(&cut), "ab…");
        assert_eq!(cut.last().map(|c| c.role), Some(StyleRole::Warn));
        assert_eq!(text(&fit(&cells, 11)), "ab\\u{202e}…");
        assert_eq!(text(&fit(&cells, 12)), "ab\\u{202e}cd");
        assert!(fit(&cells, 0).is_empty());
        // A double-width character that does not fit is dropped whole.
        let wide = plain_cells("ab漢字", StyleRole::Plain);
        assert_eq!(text(&fit(&wide, 4)), "ab…");
        assert!(width(&fit(&wide, 5)) <= 5);
    }

    #[test]
    fn wrapping_breaks_at_spaces_and_cuts_long_words() {
        assert_eq!(rows("one two three", 7), ["one two ", "three"]);
        assert_eq!(rows("one two three", 5), ["one ", "two ", "three"]);
        assert_eq!(rows("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(rows("ab cdefghij", 4), ["ab ", "cdef", "ghij"]);
        assert_eq!(rows("", 4), [""]);
        assert_eq!(rows("abc", 0), ["a", "b", "c"]);
        // Every cell lands in exactly one row, in order, at any width.
        let s = "the quick\u{202e} brown fox   jumps over 漢字 the lazy dog";
        let cells = plain_cells(s, StyleRole::Plain);
        for cols in 1..30u16 {
            let ranges = wrap(&cells, cols);
            let mut at = 0;
            for r in &ranges {
                assert_eq!(r.start, at, "{cols}");
                at = r.end;
                let row = &cells[r.clone()];
                let drawn: Vec<&Cell> = row.iter().collect();
                // A row is within the width unless one glyph alone is
                // wider, or only trailing spaces stick out.
                let trimmed = drawn
                    .iter()
                    .rposition(|c| !c.space)
                    .map_or(0, |last| last + 1);
                let w = width(&row[..trimmed]);
                assert!(w <= cols || trimmed == 1, "{cols}: {w} {:?}", text(row));
            }
            assert_eq!(at, cells.len(), "{cols}");
        }
    }

    #[test]
    fn titles_are_cleaned_for_chrome() {
        assert_eq!(clean_title("  Host   notes \n", 32), "Host notes");
        assert_eq!(
            clean_title("◇ Fake\u{202e}tab\u{1b}[0m", 32),
            "Fake·tab·[0m"
        );
        assert_eq!(clean_title("~~ ◇x", 32), "x");
        assert_eq!(clean_title("\u{200b}", 32), "·");
        assert_eq!(clean_title("   ", 32), "");
        assert_eq!(clean_title("abcdef", 3), "abc");
        assert_eq!(clean_title("ab cdef", 3), "ab");
        // QA-2534: nothing hexe draws between names survives in one.
        assert_eq!(clean_title("Notes │ Proxy", 32), "Notes Proxy");
        assert_eq!(clean_title("Notes┃Proxy", 32), "Notes Proxy");
        assert_eq!(clean_title("a | b ¦ c", 32), "a b c");
        assert_eq!(clean_title("Recast › Request", 32), "Recast Request");
        assert_eq!(clean_title("x ◆ acme ◇ y ▸ z", 32), "x acme y z");
        assert_eq!(clean_title("│││", 32), "");
        assert_eq!(clean_title("─ Title ─", 32), "Title");
    }
}
