//! Drawing Cast Settings: the pane (rule with its views, the rows with a
//! muted label column, the cursor). Its two dialogs (Edit decoded,
//! Transmute…) are tree nodes drawn by the form role ([`super::form`]).
//! Pure: reads state, writes the frame and hit regions.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::actions::CastSettingsCmd;
use super::{Cell, Row, Tone, View};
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

/// What the pane shows (ST2: its host's model derives it, so the draw
/// reads no state): the view, its rows, the cursor's row and the scroll.
#[derive(Debug, Clone)]
pub struct PaneView {
    /// The view shown.
    pub view: View,
    /// Its rows.
    pub rows: Vec<Row>,
    /// The cursor's row, when the pane has focus.
    pub cursor: Option<usize>,
    /// The first row shown (before the cursor is kept in view).
    pub scroll: usize,
}

/// Everything the pane needs to draw besides what it shows.
pub struct Ctx<'a> {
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
    p: &PaneView,
    cx: &Ctx<'_>,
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
    let view = p.view;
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
    let rows = &p.rows;
    let cursor = p.cursor;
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
        let field = row
            .input
            .as_ref()
            .map(|_| field_at(&pieces, content.width, label_w));
        let last = pieces.iter().map(|p| p.line).max().unwrap_or(0);
        let lines = last.max(field.map_or(0, |(l, _)| l)) + 1;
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
        if let (Some(input), Some((line, x))) = (&row.input, field) {
            if line < r.height {
                let at = Rect::new(r.x + x, r.y + line, r.width.saturating_sub(x), 1);
                let base = Style::default()
                    .fg(theme.text)
                    .add_modifier(Modifier::UNDERLINED);
                let lead = Span::raw("");
                crate::line_input::render_row(input, lead, "", at, base, cx.focused, theme, frame);
            }
        }
        y = y.saturating_add(lines);
    }
}

/// Fewest cells a value's field gets beside its name.
const FIELD_MIN: u16 = 16;

/// Where the field of a value edited in its row goes: after the row's
/// pieces, on the next line when too little room is left there.
fn field_at(pieces: &[Piece], w: u16, label_w: u16) -> (u16, u16) {
    let x0 = (2 + label_w + 1).min(w.saturating_sub(1));
    let (line, x) = pieces
        .last()
        .map_or((0, x0), |p| (p.line, p.x.saturating_add(width(&p.text))));
    if x.saturating_add(FIELD_MIN) <= w {
        (line, x)
    } else {
        (line + 1, x0)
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
        // A button is one word: it goes to the next line whole.
        if c.action.is_some() || c.tone == Tone::Button {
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
    if under_cursor && row.input.is_none() {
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
