//! Drawing Cast Settings: the pane (rule with its views, the rows with a
//! muted label column, the cursor) and its two dialogs (Edit decoded,
//! Transmute…). Pure: reads state, writes the frame and hit regions.

use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use super::actions::CastSettingsCmd;
use super::{Cell, Dialog, EditDialog, Pane, Picker, Preview, Row, Subject, Tone, View};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::tools::tab::TabId;
use crate::ui::{ellipsize, width};

/// The label column (C.3: a fixed 11-cell column, wider for a long layer
/// name).
pub const LABEL_CELLS: u16 = 11;
/// Hit target `pane` index of the Cast Settings pane in its host.
pub const PANE: usize = 2;

/// Everything the pane needs to draw besides its state.
pub struct Ctx<'a, 'b> {
    /// The host's subject.
    pub subject: &'a Subject<'b>,
    /// The live key that reveals insertion points (`F9`).
    pub points_key: Option<&'a str>,
    /// The pane has focus (draw `━ ▸`).
    pub focused: bool,
    /// The host tool's tab (for the pane's hit target).
    pub tool: TabId,
    /// The pane covers the response (a short slot, recast.md §C.1): the
    /// live key that shows it again, said on the rule (`response · Tab`).
    pub covers_response: Option<&'a str>,
}

/// Draws the pane into `rect`.
pub fn pane(
    p: &Pane,
    cx: &Ctx<'_, '_>,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    if rect.width < 4 || rect.height == 0 {
        return;
    }
    hits.push(
        rect,
        HitTarget::Pane {
            tool: cx.tool,
            pane: PANE,
        },
    );
    let view = p.view(cx.subject);
    let full: Vec<(&str, Action, bool)> = View::ALL
        .iter()
        .map(|v| (v.label(), Action::CastSettings(v.cmd()), *v == view))
        .collect();
    let short_labels = ["sel", "req", "resp", "opts"];
    let short: Vec<(&str, Action, bool)> = View::ALL
        .iter()
        .zip(short_labels)
        .map(|(v, l)| (l, Action::CastSettings(v.cmd()), *v == view))
        .collect();
    let labels: Vec<&str> = full.iter().map(|(l, ..)| *l).collect();
    let need_full = crate::tools::peek::switch_width(&labels) + 4 + 13 + 4;
    // Covering the response, the rule says so first: the short labels.
    let switch = if rect.width >= need_full && cx.covers_response.is_none() {
        full
    } else {
        short
    };
    let titles: Vec<String> = match cx.covers_response {
        Some(key) => vec![
            format!("Cast Settings · response · {key}"),
            format!("Settings · response · {key}"),
            "Settings".to_owned(),
        ],
        None => vec!["Cast Settings".to_owned(), "Settings".to_owned()],
    };
    let inner = crate::tools::peek::message_rule(
        &titles, &switch, cx.focused, false, None, rect, frame, hits, theme,
    );
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    if inner.height < 3 {
        let msg = "Make room · drag the splitter or Shift+F11";
        frame.render_widget(
            Paragraph::new(Span::styled(ellipsize(msg, inner.width), theme.muted())),
            inner,
        );
        return;
    }
    let rows = p.rows(view, cx.subject, cx.points_key, None);
    let cursor = p.cursor_row(&rows).filter(|_| cx.focused);
    let label_w = rows
        .iter()
        .map(|r| width(&r.label))
        .max()
        .unwrap_or(0)
        .clamp(LABEL_CELLS, 18);
    let content = Rect {
        x: inner.x.saturating_add(1),
        width: inner.width.saturating_sub(1),
        ..inner
    };
    // Keep the cursor in view.
    let height = usize::from(content.height);
    let mut top = p.scroll.min(rows.len().saturating_sub(1));
    if let Some(c) = cursor {
        if c < top {
            top = c;
        } else if c >= top + height {
            top = c + 1 - height;
        }
    }
    let mut y = content.y;
    for (i, row) in rows.iter().enumerate().skip(top) {
        if y >= content.bottom() {
            break;
        }
        let pieces = layout_row(row, content.width, label_w);
        let lines = pieces.iter().map(|p| p.line).max().unwrap_or(0) + 1;
        let lines = lines.min(content.bottom() - y);
        let r = Rect::new(content.x, y, content.width, lines);
        draw_row(
            row,
            i,
            cursor == Some(i),
            label_w,
            &pieces,
            r,
            frame,
            hits,
            theme,
        );
        y = y.saturating_add(lines);
    }
}

/// Most screen lines one row wraps onto.
const MAX_ROW_LINES: u16 = 3;

/// One drawn piece of a row's content.
struct Piece {
    /// Screen line within the row.
    line: u16,
    /// Cells from the row's left edge.
    x: u16,
    /// What is drawn.
    text: String,
    /// The cell it comes from.
    cell: usize,
}

/// Lays `row`'s cells out in `w` cells after the label column: text wraps
/// at the edge (character by character), a button moves to the next line
/// whole; at most [`MAX_ROW_LINES`] lines, the last cut with `…`.
fn layout_row(row: &Row, w: u16, label_w: u16) -> Vec<Piece> {
    let x0 = (2 + label_w + 1).min(w.saturating_sub(1));
    let mut out = Vec::new();
    let (mut x, mut line) = (x0, 0u16);
    'cells: for (ci, c) in row.cells.iter().enumerate() {
        if c.action.is_some() {
            let cw = width(&c.text);
            if x + cw > w && x > x0 {
                line += 1;
                x = x0;
            }
            if line >= MAX_ROW_LINES {
                break;
            }
            let text = ellipsize(&c.text, w.saturating_sub(x));
            let tw = width(&text);
            out.push(Piece {
                line,
                x,
                text,
                cell: ci,
            });
            x = x.saturating_add(tw);
            continue;
        }
        let mut rest: &str = &c.text;
        while !rest.is_empty() {
            let room = w.saturating_sub(x);
            if room == 0 {
                line += 1;
                x = x0;
                if line >= MAX_ROW_LINES || w <= x0 {
                    break 'cells;
                }
                continue;
            }
            let mut used = 0u16;
            let mut cut = rest.len();
            for (bi, ch) in rest.char_indices() {
                let cw = u16::try_from(unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0))
                    .unwrap_or(1);
                if used + cw > room {
                    cut = bi;
                    break;
                }
                used += cw;
            }
            // Wrap at the last space that fits, when there is one.
            if cut < rest.len() {
                if let Some(sp) = rest
                    .get(..cut)
                    .and_then(|h| h.rfind(' '))
                    .filter(|&sp| sp > 0)
                {
                    cut = sp + 1;
                    used = width(rest.get(..cut).unwrap_or_default());
                }
            }
            let (head, tail) = rest.split_at(cut);
            let last = line + 1 >= MAX_ROW_LINES;
            if last && !tail.is_empty() {
                out.push(Piece {
                    line,
                    x,
                    text: ellipsize(rest, room),
                    cell: ci,
                });
                break 'cells;
            }
            if !head.is_empty() {
                out.push(Piece {
                    line,
                    x,
                    text: head.to_owned(),
                    cell: ci,
                });
            }
            x = x.saturating_add(used);
            rest = tail;
            if !rest.is_empty() {
                line += 1;
                x = x0;
                if head.is_empty() && x == x0 && used == 0 {
                    // Not even one character fits: give up on the cell.
                    break 'cells;
                }
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)] // one call site, all of it row state
fn draw_row(
    row: &Row,
    index: usize,
    under_cursor: bool,
    label_w: u16,
    pieces: &[Piece],
    r: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    if row.act.is_some() {
        hits.push(
            r,
            HitTarget::Button(Box::new(Action::CastSettings(CastSettingsCmd::Row(index)))),
        );
    }
    let mark = if row.marked { "▸ " } else { "  " };
    let buf = frame.buffer_mut();
    let (end, _) = buf.set_line(r.x, r.y, &Line::styled(mark, theme.accented()), r.width);
    let label = ellipsize(&row.label, label_w);
    let lw = r.right().saturating_sub(end);
    buf.set_line(end, r.y, &Line::styled(label, theme.muted()), lw);
    for p in pieces {
        if p.line >= r.height {
            continue;
        }
        let Some(c) = row.cells.get(p.cell) else {
            continue;
        };
        let x = r.x.saturating_add(p.x);
        let y = r.y + p.line;
        let room = r.right().saturating_sub(x);
        if room == 0 {
            continue;
        }
        let (end, _) = buf.set_line(x, y, &Line::styled(p.text.clone(), tone(c, theme)), room);
        if let Some(a) = &c.action {
            let w = end.saturating_sub(x);
            if w > 0 {
                hits.push(
                    Rect::new(x, y, w, 1),
                    HitTarget::Button(Box::new(a.clone())),
                );
            }
        }
    }
    if under_cursor {
        // The cursor row reads as a selected row (one cue: the pane rule
        // already says the pane has focus).
        buf.set_style(r, theme.on_selection(Style::default()));
    }
}

/// The style of a cell.
fn tone(c: &Cell, theme: &Theme) -> Style {
    match c.tone {
        Tone::Text => Style::default().fg(theme.text),
        Tone::Muted => theme.muted(),
        Tone::Name => theme.syntax.get(crate::theme::Syn::HttpQueryName),
        Tone::Value => theme.syntax.get(crate::theme::Syn::HttpQueryValue),
        Tone::Button => theme.button(false, false),
        Tone::On => theme
            .button(false, false)
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
        Tone::Disabled => Style::default().fg(theme.text_disabled),
        Tone::Warn => Style::default().fg(theme.warn),
        Tone::Status(code) => {
            let c = match code {
                200..=299 => theme.ok,
                300..=399 => theme.info,
                400..=499 => theme.warn,
                _ => theme.danger,
            };
            Style::default().fg(c).add_modifier(Modifier::BOLD)
        }
    }
}

/// Draws the open dialog over `area` (the whole Recast area): the screen
/// underneath dims, clicks there are swallowed.
/// `enter` is the live label of the key that adds the picked operation in
/// Transmute… (`Enter`).
pub fn dialog(
    p: &Pane,
    area: Rect,
    enter: &str,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let Some(d) = &p.dialog else {
        return;
    };
    frame
        .buffer_mut()
        .set_style(area, Style::default().fg(theme.border));
    hits.push(area, HitTarget::Backdrop);
    match d {
        Dialog::Edit(e) => edit_dialog(e, area, frame, hits, theme),
        Dialog::Transmute(t) => picker(t, area, enter, frame, hits, theme),
    }
}

fn frame_box(
    title: &str,
    area: Rect,
    w: u16,
    h: u16,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Rect {
    let rect = crate::tools::recast::render::place(area, w, h);
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .title(Span::styled(format!(" {title} "), theme.accented()))
        .style(Style::default().bg(theme.surface).fg(theme.text));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    inner
}

fn line_at(inner: Rect, row: u16, line: Line<'_>, frame: &mut Frame) {
    if row >= inner.height {
        return;
    }
    let r = Rect::new(inner.x + 1, inner.y + row, inner.width.saturating_sub(2), 1);
    frame.render_widget(Paragraph::new(line), r);
}

/// Buttons on `row`, left-aligned; each a release button.
fn buttons(
    inner: Rect,
    row: u16,
    items: &[(&str, Action, bool, bool)],
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    if row >= inner.height {
        return;
    }
    let mut x = inner.x + 1;
    for (label, action, default, enabled) in items {
        let text = format!("[ {label} ]");
        let w = width(&text).min(inner.right().saturating_sub(x));
        if w == 0 {
            break;
        }
        let style = if !*enabled {
            Style::default().fg(theme.text_disabled)
        } else {
            theme.button(false, *default)
        };
        let r = Rect::new(x, inner.y + row, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), r);
        hits.push(r, HitTarget::ReleaseButton(Box::new(action.clone())));
        x = x.saturating_add(w).saturating_add(2);
    }
}

fn field(
    input: &crate::tools::recast::input::LineInput,
    inner: Rect,
    row: u16,
    frame: &mut Frame,
    theme: &Theme,
) {
    if row >= inner.height {
        return;
    }
    let fw = inner.width.saturating_sub(2);
    let base = Style::default()
        .fg(theme.text)
        .bg(theme.bg)
        .add_modifier(Modifier::UNDERLINED);
    let (spans, caret) = crate::tools::recast::render::input_spans(input, fw, base, theme);
    let fr = Rect::new(inner.x + 1, inner.y + row, fw, 1);
    frame.render_widget(Paragraph::new(Line::from(spans)), fr);
    frame.set_cursor_position(Position::new(fr.x.saturating_add(caret), fr.y));
}

fn edit_dialog(e: &EditDialog, area: Rect, frame: &mut Frame, hits: &mut HitMap, theme: &Theme) {
    let w = area.width.saturating_sub(4).min(72);
    let inner = frame_box("Edit decoded", area, w, 10, frame, hits, theme);
    if inner.height == 0 {
        return;
    }
    let through: Vec<String> = e
        .layers
        .layers
        .iter()
        .take(e.depth + 1)
        .map(|l| match l.encode {
            Some(enc) => format!("{} ↔ {}", l.decode.id(), enc.id()),
            None => format!("{} (one-way)", l.decode.id()),
        })
        .collect();
    field(&e.input, inner, 0, frame, theme);
    line_at(
        inner,
        2,
        Line::styled(
            format!("encodes back through {}", through.join(" › ")),
            theme.muted(),
        ),
        frame,
    );
    let room = usize::from(inner.width.saturating_sub(16));
    let preview = match e.preview() {
        Ok(b) => Line::from(vec![
            Span::styled("replaces with  ", theme.muted()),
            Span::styled(
                hexe_core::transmuter::selection::escape_display(&b, room),
                Style::default().fg(theme.text),
            ),
        ]),
        Err(msg) => Line::styled(msg, Style::default().fg(theme.warn)),
    };
    line_at(inner, 3, preview, frame);
    if let Some(err) = &e.error {
        line_at(
            inner,
            4,
            Line::styled(err.clone(), Style::default().fg(theme.danger)),
            frame,
        );
    }
    let ok = e.preview().is_ok();
    buttons(
        inner,
        inner.height.saturating_sub(2),
        &[
            (
                "Apply",
                Action::CastSettings(CastSettingsCmd::Apply),
                true,
                ok,
            ),
            ("Cancel", Action::Cancel, false, true),
        ],
        frame,
        hits,
        theme,
    );
    line_at(
        inner,
        inner.height.saturating_sub(1),
        Line::styled("Enter applies · Esc cancels", theme.muted()),
        frame,
    );
}

fn picker(
    t: &Picker,
    area: Rect,
    enter: &str,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let w = area.width.saturating_sub(4).min(76);
    let h = area.height.saturating_sub(2).clamp(8, 20);
    let inner = frame_box("Transmute selection", area, w, h, frame, hits, theme);
    if inner.height < 4 {
        return;
    }
    // The chain strip: each step a click target that removes it.
    let mut x = inner.x + 1;
    let y = inner.y;
    if t.chain.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled("pick an operation", theme.muted())),
            Rect::new(x, y, inner.width.saturating_sub(2), 1),
        );
    }
    for (i, step) in t.chain.iter().enumerate() {
        if i > 0 {
            let sep = " › ";
            frame.render_widget(
                Paragraph::new(Span::styled(sep, theme.muted())),
                Rect::new(x, y, width(sep).min(inner.right().saturating_sub(x)), 1),
            );
            x = x.saturating_add(width(sep));
        }
        let text = step.id();
        let wd = width(text).min(inner.right().saturating_sub(x));
        if wd == 0 {
            break;
        }
        let r = Rect::new(x, y, wd, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(
                text,
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
            )),
            r,
        );
        hits.push(
            r,
            HitTarget::Button(Box::new(Action::CastSettings(CastSettingsCmd::DropStep(i)))),
        );
        x = x.saturating_add(wd);
    }
    field(&t.filter, inner, 1, frame, theme);
    // The list.
    let list_rows = inner.height.saturating_sub(7);
    let matches = t.matches();
    let pick = t.pick.min(matches.len().saturating_sub(1));
    let top = pick.saturating_sub(usize::from(list_rows).saturating_sub(1));
    for (k, op) in matches
        .iter()
        .enumerate()
        .skip(top)
        .take(usize::from(list_rows))
    {
        let row = 2 + u16::try_from(k - top).unwrap_or(0);
        let r = Rect::new(inner.x + 1, inner.y + row, inner.width.saturating_sub(2), 1);
        let text = format!("{:<24} {}", op.id(), op.title());
        let style = if k == pick {
            theme.on_selection(Style::default().fg(theme.selection_fg))
        } else {
            Style::default().fg(theme.text)
        };
        frame.render_widget(
            Paragraph::new(Span::styled(ellipsize(&text, r.width), style)),
            r,
        );
        let index = hexe_core::transmuter::Transform::CATALOG
            .iter()
            .position(|c| c == op)
            .unwrap_or(0);
        hits.push(
            r,
            HitTarget::Button(Box::new(Action::CastSettings(CastSettingsCmd::PickOp(
                index,
            )))),
        );
    }
    if matches.is_empty() {
        line_at(
            inner,
            2,
            Line::styled("no operation matches", theme.muted()),
            frame,
        );
    }
    // The preview.
    let prow = inner.height.saturating_sub(4);
    let room = usize::from(inner.width.saturating_sub(4)) / 2;
    let before = hexe_core::transmuter::selection::escape_display(&t.input, room);
    let after = match &t.preview {
        Preview::Empty => Span::styled("", theme.muted()),
        Preview::Pending(_) => Span::styled("previewing…", theme.muted()),
        Preview::Ready(Ok(b)) => Span::styled(
            format!(
                "{}   {} B → {} B",
                hexe_core::transmuter::selection::escape_display(b, room),
                t.input.len(),
                b.len()
            ),
            Style::default().fg(theme.text),
        ),
        Preview::Ready(Err(e)) => Span::styled(e.clone(), Style::default().fg(theme.warn)),
    };
    line_at(
        inner,
        prow,
        Line::from(vec![
            Span::styled(before, Style::default().fg(theme.text)),
            Span::styled(" → ", theme.muted()),
            after,
        ]),
        frame,
    );
    let ok = t.result().is_some();
    let actions: Vec<(&str, Action, bool, bool)> = if t.read_only {
        vec![
            (
                "Copy result",
                Action::CastSettings(CastSettingsCmd::Apply),
                true,
                ok,
            ),
            ("Open in Transmuter", Action::SendToTransmuter, false, true),
            ("Cancel", Action::Cancel, false, true),
        ]
    } else {
        vec![
            (
                "Apply",
                Action::CastSettings(CastSettingsCmd::Apply),
                true,
                ok,
            ),
            ("Cancel", Action::Cancel, false, true),
        ]
    };
    buttons(
        inner,
        inner.height.saturating_sub(2),
        &actions,
        frame,
        hits,
        theme,
    );
    // Applying is `[ Apply ]` only (QA review): Enter adds the picked
    // operation, never applies.
    line_at(
        inner,
        inner.height.saturating_sub(1),
        Line::styled(
            format!("type to filter · ↑↓ pick · {enter} adds · Backspace removes last"),
            theme.muted(),
        ),
        frame,
    );
}
