//! Drawing the typed "Edit command" dialog (playtest G2, `docs/ux/map.md`
//! §26): a pure function of [`EditCommand`]. It records hit regions (one
//! `Button` per field, header, `↺`, preview word; `ReleaseButton`s for the
//! buttons), the tutorial's named regions and the fields' area as a layout
//! note (the wheel scrolls from it). No I/O.
//!
//! Layout, top to bottom: the fields' rows (scrolling: group headers,
//! packed fields, `Raw arguments`), then pinned: the problem or help line,
//! `── Command ──`, the command wrapped (never cut) and the buttons.

use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::actions::TargetCmd;
use super::edit_command::{Button, EditCommand, Focus, Placed, Row, PATH_LABEL, STALE, TITLE};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::theme::Theme;
use crate::tools::proxy::columns;
use crate::tools::tab::TabId;
use crate::tools::RenderCx;
use crate::tutorial::anchor::Region;
use hexe_core::actions::{OptionKind, OptionValue, Source};

/// Widest the dialog gets.
pub const MAX_WIDTH: u16 = 120;
/// Fewest field rows drawn; below that the dialog asks for more room.
const MIN_FIELD_ROWS: u16 = 2;
/// What a window too small for the dialog shows.
pub const TOO_SMALL: &str = "Make the window larger to edit the command · Esc goes back";

/// Words wrapped into lines of at most `w` cells: `(word index, text)`
/// pieces per line; a word longer than a line is split, never cut.
pub fn wrap_words(words: &[String], w: u16) -> Vec<Vec<(usize, String)>> {
    let w = usize::from(w.max(4));
    let mut lines: Vec<Vec<(usize, String)>> = vec![Vec::new()];
    let mut used = 0usize;
    for (i, word) in words.iter().enumerate() {
        let shown = columns::clean(word);
        let cells = columns::cells(&shown);
        let gap = usize::from(used > 0);
        if used + gap + cells <= w {
            if let Some(line) = lines.last_mut() {
                line.push((i, shown));
            }
            used += gap + cells;
            continue;
        }
        if cells <= w {
            lines.push(vec![(i, shown)]);
            used = cells;
            continue;
        }
        // Longer than a line: split it across lines.
        let mut piece = String::new();
        let mut piece_cells = 0usize;
        if used > 0 {
            lines.push(Vec::new());
        }
        for c in shown.chars() {
            let cw = columns::cells(&c.to_string());
            if piece_cells + cw > w {
                if let Some(line) = lines.last_mut() {
                    line.push((i, std::mem::take(&mut piece)));
                }
                lines.push(Vec::new());
                piece_cells = 0;
            }
            piece.push(c);
            piece_cells += cw;
        }
        if let Some(line) = lines.last_mut() {
            line.push((i, piece));
        }
        used = piece_cells;
    }
    lines.retain(|l| !l.is_empty());
    lines
}

fn u16_of(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

/// Draws the dialog over `area` (Target's modal, and Jobs' for a Run a
/// tool confirm, PT-G2.3); `slot` is the layout note of the fields' area.
pub(crate) fn render(
    e: &EditCommand,
    index: TabId,
    slot: usize,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let title = format!(
        "{TITLE} · {} · {}",
        columns::clean(&e.label),
        columns::clean(&e.target)
    );
    let width = area.width.saturating_sub(2).min(MAX_WIDTH);
    let inner_w = width.saturating_sub(2);
    let cw = inner_w.saturating_sub(2);
    let stale = !e.problems.is_empty();
    let words: Vec<String> = e
        .preview
        .as_ref()
        .map(|(p, _)| p.words.clone())
        .unwrap_or_default();
    let lines = wrap_words(&words, cw);
    let preview_rows = u16_of(lines.len().max(1));
    // Message, Command header, the command, buttons.
    let pinned = 3 + preview_rows;
    let rows = e.rows(cw);
    let avail = area.height.saturating_sub(2);
    let field_rows = u16_of(rows.len()).min(avail.saturating_sub(pinned));
    let fit = field_rows >= MIN_FIELD_ROWS.min(u16_of(rows.len()));
    let inner = super::render::modal_frame_w(
        &columns::fit(&title, width.saturating_sub(6)),
        area,
        if fit { field_rows + pinned } else { 2 },
        MAX_WIDTH,
        frame,
        hits,
        theme,
    );
    if !fit || inner.width < 20 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                columns::fit(TOO_SMALL, inner.width),
                theme.muted(),
            )),
            Rect::new(inner.x, inner.y, inner.width, 1),
        );
        return;
    }
    let x0 = inner.x + 1;
    let fields = Rect::new(x0, inner.y, cw, field_rows);
    hits.note(index, slot, LayoutNote::Area(fields));
    let offset = e.offset(cw, field_rows);
    for (k, row) in rows
        .iter()
        .skip(offset)
        .take(usize::from(field_rows))
        .enumerate()
    {
        let r = Rect::new(x0, inner.y + u16_of(k), cw, 1);
        draw_row(e, row, r, frame, hits, theme);
    }
    // The pinned part.
    let mut y = inner.y + field_rows;
    let msg = Rect::new(x0, y, cw, 1);
    let (text, style) = match e.problems.first() {
        Some(p) => (
            format!("✗ {}", columns::clean(&p.message)),
            Style::default().fg(theme.danger),
        ),
        None => (
            focused_help(e).unwrap_or_else(|| e.keys().to_owned()),
            theme.muted(),
        ),
    };
    frame.render_widget(
        Paragraph::new(Span::styled(columns::fit(&text, cw), style)),
        msg,
    );
    y += 1;
    let head = if stale && e.preview.is_some() {
        format!("Command · {STALE}")
    } else {
        "Command".to_owned()
    };
    rule(&head, Rect::new(x0, y, cw, 1), frame, theme.muted());
    y += 1;
    let preview_area = Rect::new(x0, y, cw, preview_rows);
    hits.name(preview_area, Region::EditPreview);
    if lines.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "fix the problem above to see the command",
                theme.muted(),
            )),
            preview_area,
        );
    }
    let program = e.preview.as_ref().map_or(0, |(p, _)| p.program);
    let focused_source = |s: Option<Source>| match (s, e.focus) {
        (Some(Source::Option(k)), Focus::Field(f)) => k == f,
        (Some(Source::Raw(_)), Focus::Raw) => true,
        _ => false,
    };
    for (n, line) in lines.iter().enumerate() {
        let mut x = x0;
        let ly = y + u16_of(n);
        for (j, (word, piece)) in line.iter().enumerate() {
            if j > 0 {
                x += 1;
            }
            let source = word
                .checked_sub(program + 1)
                .and_then(|arg| e.source_of(arg));
            let style = if stale || *word <= program {
                theme.muted()
            } else if focused_source(source) {
                theme.accented().add_modifier(Modifier::BOLD)
            } else if matches!(source, Some(Source::Fixed)) {
                Style::default().fg(theme.text_muted)
            } else {
                Style::default().fg(theme.text)
            };
            let w = u16_of(columns::cells(piece)).min((x0 + cw).saturating_sub(x));
            let r = Rect::new(x, ly, w, 1);
            frame.render_widget(Paragraph::new(Span::styled(piece.clone(), style)), r);
            // A click on a flag focuses its field.
            match source.and_then(|s| e.focus_of(s)) {
                Some(Focus::Field(k)) => push_click(hits, r, k),
                Some(Focus::Raw) => push_click(hits, r, e.option_count()),
                _ => {}
            }
            x += w;
        }
    }
    y += preview_rows;
    draw_buttons(e, Rect::new(x0, y, cw, 1), frame, hits, theme);
}

/// The focused field's help line, if it has one.
fn focused_help(e: &EditCommand) -> Option<String> {
    match e.focus {
        Focus::Field(i) => e.options().options.get(i).and_then(|o| {
            o.help
                .as_ref()
                .map(|h| format!("{}: {}", columns::clean(&o.label), columns::clean(h)))
        }),
        Focus::Raw => Some(
            "Anything else, split as a shell would (no shell runs) · quotes keep spaces".into(),
        ),
        Focus::Path => Some(format!(
            "{PATH_LABEL}: the folder to start from on this origin (/admin/, / for the root)"
        )),
        Focus::Button(_) => None,
    }
}

fn push_click(hits: &mut HitMap, r: Rect, k: usize) {
    if let Ok(k) = u16::try_from(k) {
        hits.push(
            r,
            HitTarget::Button(Box::new(Action::Target(TargetCmd::EditClick(k)))),
        );
    }
}

/// `── text ─────` across `r`.
fn rule(text: &str, r: Rect, frame: &mut Frame, style: Style) {
    let head = format!("── {text} ");
    let used = columns::cells(&head);
    let line = format!(
        "{head}{}",
        "─".repeat(usize::from(r.width).saturating_sub(used))
    );
    frame.render_widget(
        Paragraph::new(Span::styled(columns::fit(&line, r.width), style)),
        r,
    );
}

fn draw_row(
    e: &EditCommand,
    row: &Row,
    r: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    match row {
        Row::Header(g) => {
            let groups = e.options().groups();
            let Some(name) = groups.get(*g) else { return };
            let folded = e.folded.iter().any(|f| f == name);
            let text = if folded {
                let changed = e
                    .options()
                    .options
                    .iter()
                    .enumerate()
                    .filter(|(i, o)| o.group == *name && e.changed(*i))
                    .count();
                if changed > 0 {
                    format!("▸ {} · {changed} changed", columns::clean(name))
                } else {
                    format!("▸ {}", columns::clean(name))
                }
            } else {
                format!("▾ {}", columns::clean(name))
            };
            rule(&text, r, frame, theme.muted());
            if *g == 0 {
                hits.name(r, Region::EditGroup);
            }
            if let Ok(g) = u16::try_from(*g) {
                hits.push(
                    r,
                    HitTarget::Button(Box::new(Action::Target(TargetCmd::EditFoldAt(g)))),
                );
            }
        }
        Row::RawHeader => {
            rule("Raw arguments (anything else)", r, frame, theme.muted());
        }
        // F3: the folder `Run again from here…` starts in.
        Row::PathHeader => rule("Target", r, frame, theme.muted()),
        Row::Path => {
            let Some(path) = e.path.as_ref() else { return };
            let focused = e.focus == Focus::Path;
            let bad = e.problems.iter().any(|p| p.at == Some(Focus::Path));
            let label = format!("{PATH_LABEL} ");
            let lw = u16_of(columns::cells(&label));
            let label_style = if bad {
                Style::default().fg(theme.danger)
            } else {
                Style::default().fg(theme.text)
            };
            frame.render_widget(
                Paragraph::new(Span::styled(label, label_style)),
                Rect::new(r.x + 2, r.y, lw, 1),
            );
            let bx = r.x + 2 + lw;
            let bw = r.width.saturating_sub(2 + lw).min(48);
            let bracket = bracket_style(focused, bad, theme);
            frame.render_widget(
                Paragraph::new(Span::styled("[", bracket)),
                Rect::new(bx, r.y, 1, 1),
            );
            frame.render_widget(
                Paragraph::new(Span::styled("]", bracket)),
                Rect::new(bx + bw.saturating_sub(1), r.y, 1, 1),
            );
            input(
                path,
                Rect::new(bx + 1, r.y, bw.saturating_sub(2), 1),
                focused,
                Some("/"),
                frame,
                hits,
                theme,
            );
            push_click(
                hits,
                Rect::new(r.x, r.y, 2 + lw + bw, 1),
                e.option_count() + 1,
            );
        }
        Row::Raw => {
            let focused = e.focus == Focus::Raw;
            let bad = e.problems.iter().any(|p| p.at == Some(Focus::Raw));
            let bracket = bracket_style(focused, bad, theme);
            let inner = Rect::new(r.x + 1, r.y, r.width.saturating_sub(2), 1);
            frame.render_widget(
                Paragraph::new(Span::styled("[", bracket)),
                Rect { width: 1, ..r },
            );
            frame.render_widget(
                Paragraph::new(Span::styled("]", bracket)),
                Rect::new(r.x + r.width.saturating_sub(1), r.y, 1, 1),
            );
            input(
                &e.raw,
                inner,
                focused,
                Some("any other options, as you would type them"),
                frame,
                hits,
                theme,
            );
            hits.name(r, Region::EditRaw);
            push_click(hits, r, e.option_count());
        }
        Row::Fields(placed) => {
            if placed.iter().any(|p| e.changed(p.field)) {
                frame.render_widget(
                    Paragraph::new(Span::styled("▎", Style::default().fg(theme.accent))),
                    Rect { width: 1, ..r },
                );
            }
            for p in placed {
                draw_field(e, p, r, frame, hits, theme);
            }
        }
    }
}

fn bracket_style(focused: bool, bad: bool, theme: &Theme) -> Style {
    if bad {
        Style::default().fg(theme.danger)
    } else if focused {
        Style::default()
            .fg(theme.border_focus)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.text_muted)
    }
}

fn input(
    input: &crate::line_input::LineInput,
    r: Rect,
    focused: bool,
    placeholder: Option<&str>,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    hits.text_field(r);
    let base = Style::default().fg(theme.text).bg(theme.bg);
    if input.text().is_empty() && !focused {
        if let Some(ph) = placeholder {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    columns::fit(ph, r.width),
                    base.fg(theme.text_muted),
                )),
                r,
            );
            return;
        }
    }
    let (spans, caret) = crate::line_input::spans(input, r.width, base, theme);
    frame.render_widget(Paragraph::new(Line::from(spans)), r);
    if focused {
        frame.set_cursor_position(Position::new(r.x.saturating_add(caret), r.y));
    }
}

fn draw_field(
    e: &EditCommand,
    p: &Placed,
    row: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let Some(o) = e.options().options.get(p.field) else {
        return;
    };
    let Some(f) = e.fields.get(p.field) else {
        return;
    };
    let focused = e.focus == Focus::Field(p.field);
    let bad = e
        .problems
        .iter()
        .any(|q| q.at == Some(Focus::Field(p.field)));
    let x = row.x + p.x;
    let end = row.x + row.width;
    let clip = |x: u16, w: u16| Rect::new(x.min(end), row.y, w.min(end.saturating_sub(x)), 1);
    let label_style = if bad {
        Style::default()
            .fg(theme.danger)
            .add_modifier(Modifier::BOLD)
    } else if focused {
        theme.accented()
    } else {
        Style::default().fg(theme.text)
    };
    let bracket = bracket_style(focused, bad, theme);
    let label = columns::fit(&columns::clean(&o.label), p.label);
    let total = p.label + 1 + p.boxed;
    match (&o.kind, &f.value) {
        (OptionKind::Bool, OptionValue::Bool(on)) => {
            let mark = if *on { "x" } else { " " };
            let line = Line::from(vec![
                Span::styled("[", bracket),
                Span::styled(mark, label_style.add_modifier(Modifier::BOLD)),
                Span::styled("]", bracket),
                Span::raw(" "),
                Span::styled(label, label_style),
            ]);
            frame.render_widget(Paragraph::new(line), clip(x, total));
            if focused {
                frame.set_cursor_position(Position::new(x + 1, row.y));
            }
        }
        _ => {
            frame.render_widget(
                Paragraph::new(Span::styled(label, label_style)),
                clip(x, p.label),
            );
            let bx = x + p.label + 1;
            frame.render_widget(Paragraph::new(Span::styled("[", bracket)), clip(bx, 1));
            frame.render_widget(
                Paragraph::new(Span::styled("]", bracket)),
                clip(bx + p.boxed.saturating_sub(1), 1),
            );
            let inner = clip(bx + 1, p.boxed.saturating_sub(2));
            match &o.kind {
                OptionKind::Enum(_) | OptionKind::Path => {
                    let w = inner.width.saturating_sub(2);
                    let shown = columns::fit(&columns::clean(&e.shown_value(p.field)), w);
                    let pad = usize::from(w).saturating_sub(columns::cells(&shown));
                    let style = if focused {
                        Style::default()
                            .fg(theme.text)
                            .bg(theme.bg)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(theme.text).bg(theme.bg)
                    };
                    frame.render_widget(
                        Paragraph::new(Line::from(vec![
                            Span::styled(format!("{shown}{}", " ".repeat(pad)), style),
                            Span::styled(" ▾", style.fg(theme.text_muted)),
                        ])),
                        inner,
                    );
                    if focused {
                        frame.set_cursor_position(Position::new(inner.x, row.y));
                    }
                }
                _ => {
                    if let Some(i) = &f.input {
                        input(
                            i,
                            inner,
                            focused,
                            o.placeholder.as_deref(),
                            frame,
                            hits,
                            theme,
                        );
                    }
                }
            }
        }
    }
    push_click(hits, clip(x, total), p.field);
    if e.changed(p.field) {
        let r = clip(x + total + 1, 1);
        frame.render_widget(
            Paragraph::new(Span::styled("↺", Style::default().fg(theme.accent))),
            r,
        );
        if let Ok(k) = u16::try_from(p.field) {
            hits.push(
                r,
                HitTarget::Button(Box::new(Action::Target(TargetCmd::EditResetAt(k)))),
            );
        }
    }
}

/// `[ Reset ]  [ Save for project ]  [ Once ]  [ Cancel ]` with their
/// letters (the shared lettered style, G1), and the problem count.
fn draw_buttons(e: &EditCommand, r: Rect, frame: &mut Frame, hits: &mut HitMap, theme: &Theme) {
    let blocked = !e.problems.is_empty();
    let count = match e.problems.len() {
        0 => String::new(),
        1 => "1 problem".to_owned(),
        n => format!("{n} problems"),
    };
    let texts: Vec<String> = e
        .buttons()
        .iter()
        .map(|b| format!("[ {} ]", b.label()))
        .collect();
    let total: u16 = texts.iter().map(|t| u16_of(columns::cells(t))).sum::<u16>()
        + 2 * u16_of(texts.len().saturating_sub(1));
    let room = r.width.saturating_sub(u16_of(columns::cells(&count)) + 1);
    let mut x = r.x + room.saturating_sub(total) / 2;
    for (b, text) in e.buttons().into_iter().zip(&texts) {
        let w = u16_of(columns::cells(text)).min((r.x + r.width).saturating_sub(x));
        if w == 0 {
            break;
        }
        let selected = e.focus == Focus::Button(b);
        let disabled = blocked && matches!(b, Button::Save | Button::Once);
        let style = if disabled && !selected {
            Style::default()
                .fg(theme.text_disabled)
                .add_modifier(Modifier::DIM)
        } else {
            theme.button(false, selected)
        };
        let mark = crate::ui::overlay::button_letter_style(theme, style, selected);
        let mut spans = vec![Span::styled("[ ", style)];
        spans.extend(crate::ui::quick_menu::lettered(
            b.label(),
            Some(b.key()),
            style,
            mark,
        ));
        spans.push(Span::styled(" ]", style));
        let br = Rect::new(x, r.y, w, 1);
        frame.render_widget(Paragraph::new(Line::from(spans)), br);
        hits.push(br, HitTarget::ReleaseButton(Box::new(b.action())));
        x = x.saturating_add(w).saturating_add(2);
    }
    if !count.is_empty() {
        let cw = u16_of(columns::cells(&count));
        frame.render_widget(
            Paragraph::new(Span::styled(count, Style::default().fg(theme.danger))),
            Rect::new(r.x + r.width.saturating_sub(cw), r.y, cw, 1),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_commands_wrap_and_are_never_cut() {
        let words: Vec<String> = [
            "ffuf",
            "-u",
            "https://www.example/FUZZ",
            "-w",
            "/a/very/long/path/to/a/list.txt",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let lines = wrap_words(&words, 12);
        let joined: String = lines
            .iter()
            .flat_map(|l| l.iter().map(|(_, s)| s.clone()))
            .collect();
        assert_eq!(joined, words.concat());
        assert!(lines
            .iter()
            .all(|l| l.iter().map(|(_, s)| columns::cells(s)).sum::<usize>() + l.len() - 1 <= 12));
    }
}
