//! Style-aware snapshots (QA A4 #7): which theme *token* paints each cell.
//!
//! [`trace_theme`] gives every semantic colour and every syntax token of
//! [`Theme`] a unique indexed colour, so a rendered cell's colours map back
//! to token names ([`token_name`]). [`styled_text`] dumps a buffer as one
//! text line per row followed by its style runs:
//!
//! ```text
//! ┏ History ━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
//!     · 0-38 border_focus b
//! ```
//!
//! A run label is `fg[@bg][ mods]`: `fg` is the foreground token, `@bg` is
//! added when the background is not the screen background (`bg`), and the
//! modifiers are `b`old, `i`talic, `u`nderlined, `r`eversed, `d`im. A space
//! has no visible foreground: on a coloured background it joins a run with
//! the same background (or starts an `@bg` run); on the screen background
//! it is blank, left out, and only bridges two glyph runs of the same
//! label. A run never ends in blank cells.
//! Colours that are not theme tokens (a literal colour in render code, a
//! history highlight hue) appear as their `Debug` form, which is itself a
//! finding: render code must name tokens (theme.md §1).
//!
//! The struct literal in [`trace_theme`] lists every [`Theme`] field
//! without `..`, so A6 adding a token fails to compile here until the
//! tracer names it.

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::UnicodeWidthStr;

use crate::theme::{Depth, SeverityTheme, Syn, Theme, Variant};

/// First indexed colour used for the semantic (non-syntax) tokens; syntax
/// tokens use `0..Syn::ALL.len()`.
const SEMANTIC_BASE: u8 = 160;

/// Semantic token names, in the order [`trace_theme`] numbers them.
const SEMANTIC: &[&str] = &[
    "bg",
    "surface",
    "border",
    "border_focus",
    "text",
    "text_muted",
    "accent",
    "danger",
    "warn",
    "ok",
    "selection",
    "text_disabled",
    "accent_fg",
    "key",
    "info",
    "selection_fg",
    "match",
    "match_fg",
    "insertion",
    "insertion_fg",
    "control",
    "escape",
    "highlight.red",
    "highlight.orange",
    "highlight.yellow",
    "highlight.green",
    "highlight.cyan",
    "highlight.blue",
    "highlight.pink",
    "highlight.magenta",
    "highlight.gray",
    "severity.high",
    "severity.medium",
    "severity.low",
    "severity.info",
    "confidence.certain",
    "confidence.firm",
    "confidence.tentative",
    "hover",
    // WP-01, appended so the earlier indices (and snapshots) stay.
    "surface_raised",
    "diff.add",
    "diff.remove",
    "diff.change",
    "severity.critical",
];

/// The colour [`trace_theme`] gives semantic token `name`.
fn semantic(name: &str) -> Color {
    let i = SEMANTIC.iter().position(|n| *n == name).unwrap_or(0);
    Color::Indexed(SEMANTIC_BASE + u8::try_from(i).unwrap_or(0))
}

/// A theme whose every token has a unique colour (see the module docs).
/// Syntax tokens keep their modifiers.
pub fn trace_theme() -> Theme {
    trace_theme_at(Depth::TrueColor)
}

/// [`trace_theme`] with the state styles of `depth`: in 16 colours and
/// no-colour mode selection, the active tab and buttons use reverse video
/// (theme.md §5), which the trace shows as the `r` modifier.
pub fn trace_theme_at(depth: Depth) -> Theme {
    let mut syntax = Theme::dark().syntax;
    for (i, s) in Syn::ALL.iter().enumerate() {
        let m = syntax.get(*s).add_modifier;
        let idx = u8::try_from(i).unwrap_or(u8::MAX);
        *syntax.get_mut(*s) = Style::new().fg(Color::Indexed(idx)).add_modifier(m);
    }
    Theme {
        bg: semantic("bg"),
        surface: semantic("surface"),
        surface_raised: semantic("surface_raised"),
        border: semantic("border"),
        border_focus: semantic("border_focus"),
        text: semantic("text"),
        text_muted: semantic("text_muted"),
        accent: semantic("accent"),
        danger: semantic("danger"),
        warn: semantic("warn"),
        ok: semantic("ok"),
        selection: semantic("selection"),
        text_disabled: semantic("text_disabled"),
        accent_fg: semantic("accent_fg"),
        key: semantic("key"),
        info: semantic("info"),
        selection_fg: semantic("selection_fg"),
        hover: semantic("hover"),
        match_bg: semantic("match"),
        match_fg: semantic("match_fg"),
        insertion: semantic("insertion"),
        insertion_fg: semantic("insertion_fg"),
        control: semantic("control"),
        escape: semantic("escape"),
        diff_add: semantic("diff.add"),
        diff_remove: semantic("diff.remove"),
        diff_change: semantic("diff.change"),
        syntax,
        severity: SeverityTheme::from_fn(|s| {
            let m = Theme::dark().severity.get(s).add_modifier;
            Style::new().fg(semantic(s.name())).add_modifier(m)
        }),
        highlights: crate::theme::HIGHLIGHTS.map(|(_, t)| semantic(t.name())),
        depth,
        variant: Variant::Dark,
        palette: crate::theme::PaletteId::Graphite,
        shell: crate::shell::Shell::Lens,
        glyphs: crate::shell::glyphs::Glyphs::Unicode,
        dim_unfocused: true,
        selection_dim: semantic("text_muted"),
        menu_icons: true,
        accent_note: None,
    }
}

/// The token name of a colour painted with [`trace_theme`]; `None` for the
/// terminal default (`Reset` / unset).
pub fn token_name(color: Option<Color>) -> Option<String> {
    match color {
        None | Some(Color::Reset) => None,
        Some(Color::Indexed(i)) if usize::from(i) < Syn::ALL.len() => {
            Some(Syn::ALL[usize::from(i)].name().to_owned())
        }
        Some(Color::Indexed(i)) if i >= SEMANTIC_BASE => {
            match SEMANTIC.get(usize::from(i - SEMANTIC_BASE)) {
                Some(n) => Some((*n).to_owned()),
                None => Some(format!("{:?}", Color::Indexed(i))),
            }
        }
        Some(other) => Some(format!("{other:?}")),
    }
}

/// True when `bg` is the screen background (theme `bg` or the default).
fn is_screen_bg(bg: Option<Color>) -> bool {
    matches!(bg, None | Some(Color::Reset)) || bg == Some(semantic("bg"))
}

/// The modifier suffix of a run label.
fn mods(m: Modifier) -> String {
    let mut s = String::new();
    for (flag, c) in [
        (Modifier::BOLD, 'b'),
        (Modifier::ITALIC, 'i'),
        (Modifier::UNDERLINED, 'u'),
        (Modifier::REVERSED, 'r'),
        (Modifier::DIM, 'd'),
    ] {
        if m.contains(flag) {
            s.push(c);
        }
    }
    if s.is_empty() {
        s
    } else {
        format!(" {s}")
    }
}

/// The background suffix of a run label (`@token`), empty on the screen
/// background.
fn bg_label(bg: Option<Color>) -> String {
    if is_screen_bg(bg) {
        return String::new();
    }
    format!("@{}", token_name(bg).unwrap_or_else(|| "default".into()))
}

/// The run label of a non-blank cell.
fn label(st: Style) -> String {
    let fg = token_name(st.fg).unwrap_or_else(|| "default".into());
    format!("{fg}{}{}", bg_label(st.bg), mods(st.add_modifier))
}

/// A style run being built.
struct Run {
    start: u16,
    /// Scan position: the run may still grow from here.
    end: u16,
    /// End of what the run really covers: screen-background spaces it
    /// absorbed tentatively count only once a same-styled glyph follows.
    solid: u16,
    label: String,
    bg: Option<Color>,
    rev: bool,
}

/// One row's text and style runs (`(start, end, label)`), wide glyphs
/// counted once.
fn row(buf: &Buffer, y: u16) -> (String, Vec<(u16, u16, String)>) {
    let area = buf.area;
    let mut line = String::new();
    let mut runs: Vec<Run> = Vec::new();
    let mut hidden = 0usize;
    for x in area.left()..area.right() {
        if hidden > 0 {
            hidden -= 1;
            continue;
        }
        let cell = &buf[(x, y)];
        let sym = cell.symbol();
        hidden = UnicodeWidthStr::width(sym).saturating_sub(1);
        let w = u16::try_from(hidden + 1).unwrap_or(1);
        line.push_str(sym);
        let st = cell.style();
        let rev = st.add_modifier.contains(Modifier::REVERSED);
        let blank = is_screen_bg(st.bg) && !rev;
        if sym == " " {
            // Spaces: only the background (and reversal) shows.
            if let Some(last) = runs.last_mut().filter(|r| r.end == x) {
                if !blank && last.bg == st.bg && last.rev == rev {
                    last.end = x + w;
                    last.solid = last.end;
                    continue;
                }
                if blank && is_screen_bg(last.bg) {
                    last.end = x + w;
                    continue;
                }
            }
            if blank {
                continue;
            }
            let l = format!("{}{}", bg_label(st.bg), if rev { " r" } else { "" });
            runs.push(Run {
                start: x,
                end: x + w,
                solid: x + w,
                label: l.trim_start().to_owned(),
                bg: st.bg,
                rev,
            });
            continue;
        }
        let name = label(st);
        match runs.last_mut() {
            Some(last) if last.end == x && last.label == name => {
                last.end = x + w;
                last.solid = last.end;
            }
            _ => runs.push(Run {
                start: x,
                end: x + w,
                solid: x + w,
                label: name,
                bg: st.bg,
                rev,
            }),
        }
    }
    let runs = runs
        .into_iter()
        .map(|r| (r.start, r.solid, r.label))
        .collect();
    (line.trim_end().to_owned(), runs)
}

/// The buffer as text with style runs (see the module docs). Rows with no
/// styled cells get no run line.
pub fn styled_text(buf: &Buffer) -> String {
    let mut out = String::new();
    for y in buf.area.top()..buf.area.bottom() {
        let (line, runs) = row(buf, y);
        out.push_str(&line);
        out.push('\n');
        if !runs.is_empty() {
            let r: Vec<String> = runs
                .iter()
                .map(|(a, b, n)| format!("{a}-{b} {n}"))
                .collect();
            out.push_str("    · ");
            out.push_str(&r.join(" | "));
            out.push('\n');
        }
    }
    out
}

/// The buffer as plain text, one line per row, wide glyphs counted once,
/// trailing spaces kept (the shape of the screen is part of a snapshot).
pub fn plain_text(buf: &Buffer) -> String {
    let mut out = String::new();
    for y in buf.area.top()..buf.area.bottom() {
        let mut hidden = 0usize;
        for x in buf.area.left()..buf.area.right() {
            if hidden > 0 {
                hidden -= 1;
                continue;
            }
            let sym = buf[(x, y)].symbol();
            hidden = UnicodeWidthStr::width(sym).saturating_sub(1);
            out.push_str(sym);
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;

    #[test]
    fn every_token_has_a_unique_traceable_colour() {
        let t = trace_theme();
        let mut seen = std::collections::HashSet::new();
        for s in Syn::ALL {
            let c = t.syntax.get(*s).fg;
            assert!(seen.insert(c), "{s:?}");
            assert_eq!(token_name(c).as_deref(), Some(s.name()));
        }
        for name in SEMANTIC {
            let c = Some(semantic(name));
            assert!(seen.insert(c), "{name}");
            assert_eq!(token_name(c).as_deref(), Some(*name));
        }
        assert!(SEMANTIC_BASE as usize >= Syn::ALL.len());
        assert!(SEMANTIC_BASE as usize + SEMANTIC.len() <= 256);
        // Spot-check field wiring (a swapped pair would mislabel cells).
        assert_eq!(
            token_name(Some(t.border_focus)).as_deref(),
            Some("border_focus")
        );
        assert_eq!(token_name(Some(t.match_bg)).as_deref(), Some("match"));
        assert_eq!(token_name(Some(t.danger)).as_deref(), Some("danger"));
    }

    #[test]
    fn runs_merge_spaces_on_the_same_background_and_skip_blanks() {
        let t = trace_theme();
        let mut buf = Buffer::empty(Rect::new(0, 0, 12, 2));
        buf.set_style(buf.area, Style::new().bg(t.bg));
        buf.set_string(0, 0, "ab", Style::new().fg(t.text).bg(t.selection));
        buf.set_string(2, 0, "  ", Style::new().bg(t.selection));
        buf.set_string(
            6,
            0,
            "x",
            Style::new().fg(t.danger).add_modifier(Modifier::BOLD),
        );
        buf.set_string(0, 1, "界z", Style::new().fg(t.accent));
        let out = styled_text(&buf);
        assert_eq!(
            out,
            "ab    x\n    · 0-4 text@selection | 6-7 danger b\n界z\n    · 0-3 accent\n"
        );
    }
}
