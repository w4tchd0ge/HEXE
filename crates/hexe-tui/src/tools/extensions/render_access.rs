//! The detail rows of a file-backed plugin (PC6, `docs/ux/plugin-views.md`
//! §13.2, §13.6, §13.7): source and state with its cue, the header enable
//! button, declared surfaces, the `access` block and the `autoload` row;
//! for a bare script its two fixed lines. Pure, like the rest of the
//! tab's rendering.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::action::Action;
use crate::engine::plugin_packages::{Answered, PackageInfo, PkgKind};
use crate::engine::plugins::PluginRow;
use crate::shell::glyphs::Glyphs;
use crate::theme::Theme;
use crate::tools::RenderCx;
use crate::ui::escape::escaped_text;
use crate::ui::width;

use super::access::{access_rows, AccessState};
use super::actions::ExtensionsCmd;
use super::Extensions;

/// The label column.
const LABEL: u16 = 9;
/// Line, column, width and action of a button in the detail.
pub(super) type Target = (usize, u16, u16, Action);

/// `n thing` / `n things`.
fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

fn label(k: &str, theme: &Theme) -> Span<'static> {
    Span::styled(format!("{k:<9}"), theme.muted())
}

fn pad() -> Span<'static> {
    Span::raw(" ".repeat(usize::from(LABEL)))
}

/// A glyph, or its plain form (`glyphs = "plain"`).
fn g(cx: &RenderCx, fancy: &'static str, plain: &'static str) -> &'static str {
    if cx.theme.glyphs == Glyphs::Plain {
        plain
    } else {
        fancy
    }
}

/// A button's text and style; `on` false draws it `text_disabled`.
fn button(text: &str, on: bool, theme: &Theme) -> Span<'static> {
    let style = if on {
        Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.text_disabled)
    };
    Span::styled(format!("[ {text} ]"), style)
}

/// The width of a line's spans.
fn used(spans: &[Span<'_>]) -> u16 {
    spans
        .iter()
        .map(|s| width(&s.content))
        .fold(0u16, u16::saturating_add)
}

/// The `state` cue of a directory plugin and its colour (§13.2).
pub(super) fn state_cue(
    row: &PluginRow,
    pkg: &PackageInfo,
    theme: &Theme,
) -> Option<(String, Style)> {
    let muted = theme.muted();
    let warn = Style::default().fg(theme.warn);
    // Only what this build can grant is counted (QA-2733): `send` and
    // `exec` read `✗ not available` on their rows and in no number.
    let n = pkg.requested.iter().filter(|c| c.available()).count();
    let m = pkg
        .granted
        .iter()
        .filter(|c| c.available() && pkg.requested.contains(c))
        .count();
    if row.state == "UNLOADED" {
        return Some(if pkg.requested.is_empty() {
            ("ready · nothing to approve".to_owned(), muted)
        } else {
            match pkg.answered {
                Answered::No if n == 0 => ("asks before it loads".to_owned(), warn),
                Answered::No => (
                    format!(
                        "asks before it loads · {}",
                        plural(n, "access request", "access requests")
                    ),
                    warn,
                ),
                Answered::Stale => ("files changed · asks again".to_owned(), warn),
                Answered::Current => (format!("approved · {m} of {n} allowed"), muted),
            }
        });
    }
    if pkg.changed_since_load() {
        return Some((
            "files changed since load · reload to review".to_owned(),
            warn,
        ));
    }
    if n == 0 {
        return None;
    }
    let refused: u32 = pkg
        .refused
        .iter()
        .map(|r| r.count)
        .fold(0, u32::saturating_add);
    let mut cue = format!("{m} of {n} allowed");
    if refused > 0 {
        cue.push_str(&format!(" · {refused} refused"));
    }
    Some((cue, if m < n || refused > 0 { warn } else { muted }))
}

/// The detail lines of a directory plugin (valid or `INVALID`) after its
/// title. Returns the access cursor's line (first line, count).
pub(super) fn dir_lines(
    ext: &Extensions,
    row: &PluginRow,
    pkg: &PackageInfo,
    cols: u16,
    lines: &mut Vec<Line<'static>>,
    targets: &mut Vec<Target>,
    cx: &RenderCx,
) -> Option<(usize, usize)> {
    let theme = cx.theme;
    let PkgKind::Directory { folder } = &pkg.kind else {
        return None;
    };
    let source = format!("Rhai · directory plugins/{}", escaped_text(folder));
    if let Some(reason) = &pkg.invalid {
        super::render::push_hung(
            lines,
            vec![label("source", theme)],
            &source,
            theme.base(),
            LABEL,
            cols,
        );
        let danger = Style::default().fg(theme.danger);
        lines.push(Line::from(vec![
            label("state", theme),
            Span::styled("INVALID", danger.add_modifier(Modifier::BOLD)),
        ]));
        // The reason, hung under the label column, at most 2 lines.
        let room = usize::from(cols.saturating_sub(LABEL)).max(8);
        let mut parts = super::render::wrap_words(&escaped_text(reason), room);
        if parts.len() > 2 {
            parts.truncate(2);
            if let Some(last) = parts.last_mut() {
                *last = crate::ui::ellipsize(
                    &format!("{last}…"),
                    u16::try_from(room).unwrap_or(u16::MAX),
                );
            }
        }
        for p in parts {
            lines.push(Line::from(vec![pad(), Span::styled(p, danger)]));
        }
        return None;
    }
    let loaded = row.state != "UNLOADED";
    lines.push(Line::from(vec![
        label("id", theme),
        Span::styled(escaped_text(&row.id), theme.base()),
    ]));
    lines.push(Line::from(vec![
        label("version", theme),
        Span::styled(crate::ui::kit::form::chrome(&row.version, 32), theme.base()),
        Span::styled("  api ", theme.muted()),
        Span::styled(
            crate::ui::kit::form::chrome(&row.api_version, 16),
            theme.base(),
        ),
    ]));
    // Wrapped here, hung under the label column: the hit rows below count
    // these lines.
    super::render::push_hung(
        lines,
        vec![label("source", theme)],
        &source,
        theme.base(),
        LABEL,
        cols,
    );
    let word_style = match row.state {
        "ENABLED" => Style::default().fg(theme.ok).add_modifier(Modifier::BOLD),
        "FAULTED" => Style::default()
            .fg(theme.danger)
            .add_modifier(Modifier::BOLD),
        "LOADING" => Style::default().fg(theme.warn),
        _ => theme.muted(),
    };
    let mut state = vec![label("state", theme), Span::styled(row.state, word_style)];
    match state_cue(row, pkg, theme) {
        // A cue that does not fit after the word but fits a line of its
        // own goes whole to the next line; a longer one wraps, hung.
        Some((cue, style))
            if used(&state).saturating_add(3).saturating_add(width(&cue)) > cols
                && LABEL.saturating_add(width(&cue)) <= cols =>
        {
            state.push(Span::styled(" ·", theme.muted()));
            lines.push(Line::from(state));
            lines.push(Line::from(vec![pad(), Span::styled(cue, style)]));
        }
        Some((cue, style)) => {
            state.push(Span::styled(" · ", theme.muted()));
            super::render::push_hung(lines, state, &cue, style, LABEL, cols);
        }
        None => lines.push(Line::from(state)),
    }
    if !loaded {
        // The header button: `[ Enable… ]` says a question follows.
        let text = if pkg.asks() { "Enable…" } else { "Enable" };
        let b = button(text, true, theme);
        targets.push((
            lines.len(),
            LABEL,
            width(&b.content),
            Action::Extensions(ExtensionsCmd::Enable),
        ));
        lines.push(Line::from(vec![pad(), b]));
    }
    // Surfaces: what the manifest declares until it runs.
    if loaded {
        let s = if row.surfaces.is_empty() {
            "none".to_owned()
        } else {
            row.surfaces.join(", ")
        };
        lines.push(Line::from(vec![
            label("surfaces", theme),
            Span::styled(s, theme.base()),
        ]));
    } else if !row.surfaces.is_empty() {
        lines.push(Line::from(vec![
            label("surfaces", theme),
            Span::styled(row.surfaces.join(", "), theme.base()),
            Span::styled(" declared", theme.muted()),
        ]));
    }
    let cursor = access_lines(ext, row, pkg, cols, lines, targets, cx);
    autoload_line(row, pkg, cols, lines, targets, cx);
    cursor
}

/// The `access` block (§13.6). Returns the cursor row's line.
/// The word an access row says of its capability.
fn state_word(st: AccessState) -> &'static str {
    match st {
        AccessState::Requested => "requested",
        AccessState::AsksAgain => "asks again",
        AccessState::Granted => "granted",
        AccessState::Refused => "refused",
        AccessState::NotAvailable => "not available",
    }
}

fn access_lines(
    ext: &Extensions,
    row: &PluginRow,
    pkg: &PackageInfo,
    cols: u16,
    lines: &mut Vec<Line<'static>>,
    targets: &mut Vec<Target>,
    cx: &RenderCx,
) -> Option<(usize, usize)> {
    let theme = cx.theme;
    let loaded = row.state != "UNLOADED";
    let rows = access_rows(row);
    if rows.is_empty() {
        if loaded {
            lines.push(Line::from(vec![
                label("access", theme),
                Span::styled("none requested", theme.muted()),
            ]));
        }
        return None;
    }
    let names: Vec<String> = rows
        .iter()
        .map(|(c, _)| escaped_text(&c.to_string()))
        .collect();
    // The state words line up as one column as wide as its longest word
    // (the §13.10 mock: `granted  [ Revoke ]` / `refused  [ Grant… ]`).
    let word_w = rows
        .iter()
        .map(|(_, st)| state_word(*st).len())
        .max()
        .unwrap_or(0);
    let wide = cols >= 100;
    // The names line up too, but QA-2734: one long capability name must not
    // pad every row past the pane — the pad spilled onto a line of its own
    // and wrapped them all. The column is as wide as the longest name that
    // still leaves its row the state word on the same line; a longer name
    // takes no part in it and only its own row wraps.
    let gap_w: u16 = if wide { 2 } else { 1 };
    let fits = cols
        .saturating_sub(LABEL + 2 + gap_w)
        .saturating_sub(u16::try_from(word_w).unwrap_or(u16::MAX));
    let name_w = names
        .iter()
        .map(|n| width(n))
        .filter(|w| *w <= fits)
        .max()
        .unwrap_or(0);
    let mut cursor = None;
    for (n, ((cap, st), name)) in rows.iter().zip(&names).enumerate() {
        let word = state_word(*st);
        let (mark, style, btn) = match st {
            AccessState::Requested => (g(cx, "–", "-"), theme.muted(), None),
            AccessState::AsksAgain => (g(cx, "–", "-"), Style::default().fg(theme.warn), None),
            AccessState::Granted => (
                g(cx, "✓", "+"),
                Style::default().fg(theme.ok),
                Some("Revoke"),
            ),
            AccessState::Refused => (
                g(cx, "✗", "x"),
                Style::default().fg(theme.warn),
                Some("Grant…"),
            ),
            AccessState::NotAvailable => (g(cx, "✗", "x"), theme.muted(), None),
        };
        let first = lines.len();
        let selected =
            ext.access_cursor() == Some(n) && ext.selected_row().is_some_and(|r| r.id == row.id);
        let lead = if n == 0 {
            label("access", theme)
        } else {
            pad()
        };
        let name_pad = usize::from(name_w.saturating_sub(width(name)));
        let mut spans = vec![
            lead,
            Span::styled(format!("{mark} "), style),
            Span::styled(format!("{name}{}", " ".repeat(name_pad)), theme.base()),
        ];
        // One space in a narrow pane, two in a wide one (the §13.6 mocks);
        // a word that does not fit goes whole to the next line.
        let gap = if wide { "  " } else { " " };
        let said = Span::styled(format!("{gap}{word:<word_w$}"), style);
        if used(&spans).saturating_add(width(&said.content)) > cols {
            push_row(lines, spans, selected, cols, theme);
            spans = vec![pad(), Span::raw("  ")];
            spans.push(Span::styled(word.to_owned(), style));
        } else {
            spans.push(said);
        }
        if let Some(b) = btn {
            let b = button(b, true, theme);
            let bw = width(&b.content);
            let action =
                Action::Extensions(ExtensionsCmd::AccessRow(u8::try_from(n).unwrap_or(u8::MAX)));
            if used(&spans).saturating_add(2).saturating_add(bw) <= cols {
                spans.push(Span::raw("  "));
                targets.push((lines.len(), used(&spans), bw, action));
                spans.push(b);
            } else {
                // Never split: the button goes to the next line, behind
                // the label column.
                push_row(lines, spans, selected, cols, theme);
                targets.push((lines.len(), LABEL + 2, bw, action));
                spans = vec![pad(), Span::raw("  "), b];
            }
        }
        if wide {
            let hint = cap.hint();
            if used(&spans).saturating_add(2).saturating_add(width(hint)) <= cols {
                spans.push(Span::styled(format!("  {hint}"), theme.muted()));
            }
        }
        push_row(lines, spans, selected, cols, theme);
        // What this load tried without it.
        let tried: u32 = pkg
            .refused
            .iter()
            .filter(|r| r.capability.as_ref() == Some(cap))
            .map(|r| r.count)
            .fold(0, u32::saturating_add);
        if tried > 0 && *st != AccessState::Granted {
            let text = format!(
                "{} refused · needs {cap}",
                plural(
                    usize::try_from(tried).unwrap_or(usize::MAX),
                    "registration",
                    "registrations"
                )
            );
            super::render::push_hung(
                lines,
                vec![pad(), Span::raw("  ")],
                &text,
                Style::default().fg(theme.warn),
                LABEL + 2,
                cols,
            );
        }
        if selected {
            cursor = Some((first, lines.len() - first));
        }
    }
    // What the plugin tried that its manifest did not declare.
    let undeclared: u32 = pkg
        .refused
        .iter()
        .filter(|r| r.capability.is_none())
        .map(|r| r.count)
        .fold(0, u32::saturating_add);
    if undeclared > 0 {
        let text = format!(
            "{} refused · not declared in plugin.toml",
            plural(
                usize::try_from(undeclared).unwrap_or(usize::MAX),
                "registration",
                "registrations"
            )
        );
        super::render::push_hung(
            lines,
            vec![pad(), Span::raw("  ")],
            &text,
            Style::default().fg(theme.warn),
            LABEL + 2,
            cols,
        );
    }
    cursor
}

/// One access row, in the `selection` style across the pane when the
/// cursor is on it.
fn push_row(
    lines: &mut Vec<Line<'static>>,
    spans: Vec<Span<'static>>,
    selected: bool,
    cols: u16,
    theme: &Theme,
) {
    if !selected {
        lines.push(Line::from(spans));
        return;
    }
    let fill = usize::from(cols.saturating_sub(used(&spans)).saturating_sub(1));
    let sel = theme.selected();
    let mut spans: Vec<Span<'static>> = spans
        .into_iter()
        .map(|s| {
            let style = s.style;
            s.style(style.bg(sel.bg.unwrap_or_default()))
        })
        .collect();
    spans.push(Span::styled(" ".repeat(fill), sel));
    lines.push(Line::from(spans));
}

/// The `autoload` row (§13.7).
fn autoload_line(
    row: &PluginRow,
    pkg: &PackageInfo,
    cols: u16,
    lines: &mut Vec<Line<'static>>,
    targets: &mut Vec<Target>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let action = Action::Extensions(ExtensionsCmd::Autoload);
    let mut spans = vec![label("autoload", theme)];
    let b = if pkg.autoload && !pkg.changed_since_load() {
        let pin = pkg
            .loaded_hash
            .or(pkg.hash)
            .map(|h| h.short())
            .unwrap_or_default();
        spans.push(Span::styled("on", theme.base()));
        spans.push(Span::styled(format!(" · pinned {pin}"), theme.muted()));
        Some(button("Turn off", true, theme))
    } else if pkg.autoload_lost || (pkg.autoload && pkg.changed_since_load()) {
        super::render::push_hung(
            lines,
            spans,
            "files changed · autoload off · enable to review",
            Style::default().fg(theme.warn),
            LABEL,
            cols,
        );
        return;
    } else {
        spans.push(Span::styled("off", theme.base()));
        let on = row.state == "ENABLED" && !pkg.changed_since_load();
        Some(button("Turn on", on, theme))
    };
    if let Some(b) = b {
        spans.push(Span::styled(" · ", theme.muted()));
        let bw = width(&b.content);
        if used(&spans).saturating_add(bw) <= cols {
            targets.push((lines.len(), used(&spans), bw, action));
            spans.push(b);
            lines.push(Line::from(spans));
        } else {
            lines.push(Line::from(spans));
            targets.push((lines.len(), LABEL, bw, action));
            lines.push(Line::from(vec![pad(), b]));
        }
    }
}

/// A bare script's two fixed rows (§13.2): it can hold no access and
/// cannot autoload; with what it tried that needs a manifest.
pub(super) fn script_lines(
    pkg: &PackageInfo,
    cols: u16,
    lines: &mut Vec<Line<'static>>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    // Hung under its value in a narrow pane (U5), never back under the
    // label.
    super::render::push_hung(
        lines,
        vec![label("access", theme)],
        "none · a script cannot hold access",
        theme.muted(),
        LABEL,
        cols,
    );
    let tried: u32 = pkg
        .refused
        .iter()
        .map(|r| r.count)
        .fold(0, u32::saturating_add);
    if tried > 0 {
        let text = format!(
            "{} refused · needs a plugin.toml",
            plural(
                usize::try_from(tried).unwrap_or(usize::MAX),
                "registration",
                "registrations"
            )
        );
        super::render::push_hung(
            lines,
            vec![pad()],
            &text,
            Style::default().fg(theme.warn),
            LABEL,
            cols,
        );
    }
    lines.push(Line::from(vec![
        label("autoload", theme),
        Span::styled("off · needs a plugin.toml", theme.muted()),
    ]));
}

/// A native plugin's access (PC6, user decision 2026-12-12): what its
/// code declares, each `built in` when it holds it (`secrets`: no dialog,
/// it is part of the hexe binary) or `not granted`, then what it tried
/// without, with the exact reason. No button: nothing here can be
/// granted or revoked.
pub(super) fn native_lines(
    pkg: &PackageInfo,
    cols: u16,
    lines: &mut Vec<Line<'static>>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let name_w = pkg
        .requested
        .iter()
        .map(|c| width(&c.to_string()))
        .max()
        .unwrap_or(0);
    for (n, cap) in pkg.requested.iter().enumerate() {
        let held = pkg.granted.contains(cap);
        let (mark, style, word) = if held {
            (g(cx, "✓", "+"), Style::default().fg(theme.ok), "built in")
        } else {
            (g(cx, "✗", "x"), theme.muted(), "not granted")
        };
        let name = cap.to_string();
        let name_pad = usize::from(name_w.saturating_sub(width(&name)));
        lines.push(Line::from(vec![
            if n == 0 {
                label("access", theme)
            } else {
                pad()
            },
            Span::styled(format!("{mark} "), style),
            Span::styled(format!("{name}{}", " ".repeat(name_pad)), theme.base()),
            Span::styled(format!(" {word}"), style),
        ]));
    }
    if pkg.requested.is_empty() {
        lines.push(Line::from(vec![
            label("access", theme),
            Span::styled("none declared", theme.muted()),
        ]));
    }
    for r in &pkg.refused {
        super::render::push_hung(
            lines,
            vec![pad(), Span::raw("  ")],
            &format!("{} refused · {}", r.count, escaped_text(&r.reason)),
            Style::default().fg(theme.warn),
            LABEL + 2,
            cols,
        );
    }
}
