//! Drawing the Jobs panel: the jobs table, the output / results pane and
//! the Run a tool form. Pure: reads state, writes the frame and hit
//! regions, and notes the table's row area and the output's text area in
//! the hit map (handed back through `ToolView::on_layout`).
//!
//! Tool output, results, labels and targets are drawn through the escape
//! model ([`escaped`]): control bytes as `\xNN`, invisible or reordering
//! characters as `\u{…}`, in the `escape` colour. Nothing a tool prints
//! reaches the terminal raw.

use std::time::Duration;

use hexe_core::jobs::{JobImport, JobProgress, JobState, JobSummary, Stream};
use hexe_core::tools::Discovery;
use ratatui::layout::{Alignment, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;

use super::actions::JobsCmd;
use super::form::{FormFocus, FormTool, RunForm};
use super::text::View;
use super::{status_word, Jobs, Lower, OUTPUT, SLOT_BODY, SLOT_ROWS, SLOT_TEXT, TABLE};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::render_view::select;
use crate::theme::Theme;
use crate::tools::proxy::columns;
use crate::tools::recast::input::LineInput;
use crate::tools::recast::render::{input_spans, place};
use crate::tools::tab::TabId;
use crate::tools::{fill_marked, pane_block, RenderCx, ToolView};
use crate::ui::escape::{escaped_text, wrap_escaped};
use crate::ui::width;

/// Most rows the wrapped `$ command` line takes above the output.
const CMD_ROWS: u16 = 3;
/// The selection marker column (as in Logger and Findings).
const MARKER: &str = "▸ ";
const MARKER_W: u16 = 2;

/// Most rows the form's note takes.
const NOTE_ROWS: usize = 4;
/// Widest the form gets.
pub(crate) const FORM_MAX_WIDTH: u16 = 72;
/// Label column of the form.
const LABEL_W: u16 = 10;

/// Draws the tool.
pub fn render(
    j: &Jobs,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let geo = cx.theme.shell.geometry();
    let rects = j.panes().rects_in(area, geo);
    let (Some(table), Some(lower)) = (rects.get(TABLE).copied(), rects.get(OUTPUT).copied()) else {
        return;
    };
    let focus = j.panes().focus();
    let show = cx.show_focus && j.form.is_none() && j.editing.is_none();
    render_table(j, index, table, show && focus == TABLE, frame, hits, cx);
    render_lower(j, index, lower, show && focus == OUTPUT, frame, hits, cx);
    // Lens: the `│` between the table and the output once turned to columns.
    crate::shell::draw_separators(frame.buffer_mut(), &rects, cx.theme);
    // PL: the table/output gutter, after both panes drew (each records its
    // whole rect, which holds the classic border or the lens rule), beneath
    // the controls already on that row.
    if j.form.is_none() && j.editing.is_none() {
        crate::tools::note_gutters_late(hits, index, area, &j.panes().gutters_in(area, geo));
    }
    if let Some(form) = &j.form {
        render_form(form, area, frame, hits, cx);
    }
    // PT-G2.3: the typed Edit command of a form run's confirm, over all.
    if let Some(e) = &j.editing {
        crate::tools::target::edit_command_render::render(
            &e.dialog,
            index,
            super::SLOT_EDIT_FIELDS,
            area,
            frame,
            hits,
            cx,
        );
    }
}

/// The cell a row menu opens at (below the selected row's marker).
pub fn row_cell(j: &Jobs) -> Option<Position> {
    let area = j.rows_area?;
    let at = j
        .selected
        .and_then(|id| j.rows.iter().position(|r| r.id == id))?;
    let off = u16::try_from(at.checked_sub(j.top())?).ok()?;
    (off < area.height).then(|| Position::new(area.x.saturating_add(2), area.y + off))
}

// ---- escaping ------------------------------------------------------------------

/// `text` as spans in `base`, escapes in the theme's escape colour, cut to
/// `max` cells (with `…` when cut). See [`crate::ui::escape`].
pub fn escaped(text: &str, base: Style, theme: &Theme, max: u16) -> Vec<Span<'static>> {
    crate::ui::escape::escaped(text, base, theme, max)
}

/// `text` escaped, wrapped by cells at `cols` ([`wrap_escaped`]) or cut
/// at `cols` (`wrap` off).
fn rows_of(text: &str, base: Style, theme: &Theme, cols: u16, wrap: bool) -> Vec<Line<'static>> {
    if wrap {
        wrap_escaped(text, base, theme, cols)
    } else {
        vec![Line::from(escaped(text, base, theme, cols))]
    }
}

/// [`escaped`] padded to `w` cells.
fn cell(text: &str, w: u16, style: Style, theme: &Theme) -> Vec<Span<'static>> {
    let mut spans = escaped(text, style, theme, w);
    let used: u16 = spans.iter().map(|s| width(&s.content)).sum();
    if used < w {
        spans.push(Span::styled(" ".repeat(usize::from(w - used)), style));
    }
    spans
}

// ---- table ---------------------------------------------------------------------

/// `1m 03s`, `12s`, `2h 05m`.
pub fn duration_text(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{}h {:02}m", s / 3600, s % 3600 / 60)
    }
}

/// The Exit column.
fn exit_text(r: &JobSummary) -> String {
    match (r.exit_code, r.signal) {
        (Some(c), _) => c.to_string(),
        (None, Some(s)) => format!("sig {s}"),
        (None, None) => "—".to_owned(),
    }
}

/// `0:12`, `1:02:03`: a run time as tools print it.
pub fn clock_text(d: Duration) -> String {
    let s = d.as_secs();
    if s < 3600 {
        format!("{}:{:02}", s / 60, s % 60)
    } else {
        format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
    }
}

/// `412/4614`, or `9%` when the count could get wider than `max` cells:
/// decided on `total/total`, so a run keeps one form start to end.
fn count_text(p: &JobProgress, max: u16) -> String {
    if width(&format!("{}/{}", p.total, p.total)) <= max {
        return format!("{}/{}", p.done, p.total);
    }
    let pct = p
        .done
        .saturating_mul(100)
        .checked_div(p.total)
        .unwrap_or(0)
        .min(100);
    format!("{pct}%")
}

/// What a progress line says besides the count, longest first:
/// `38 req/s · 0:12 · ETA 1:51`, `38 req/s · ETA 1:51`, `ETA 1:51`.
fn progress_tails(p: &JobProgress) -> Vec<String> {
    let rate = p.rate.map(|r| format!("{r} req/s"));
    let took = p.elapsed.map(clock_text);
    let eta = p.eta().map(|d| format!("ETA {}", clock_text(d)));
    let join = |parts: &[&Option<String>]| -> Option<String> {
        let v: Vec<&str> = parts.iter().filter_map(|p| p.as_deref()).collect();
        (!v.is_empty()).then(|| v.join(" · "))
    };
    let mut out: Vec<String> = [
        join(&[&rate, &took, &eta]),
        join(&[&rate, &eta]),
        join(&[&eta]),
        join(&[&rate]),
    ]
    .into_iter()
    .flatten()
    .collect();
    out.dedup();
    out
}

/// What a row shows after its target, longest first: `38 req/s · ETA
/// 1:51`, `ETA 1:51`, `38 req/s`. Never the tool's run time (L2 UX 2): the
/// row's Duration says it.
fn row_tails(p: &JobProgress) -> Vec<String> {
    let rate = p.rate.map(|r| format!("{r} req/s"));
    let eta = p.eta().map(|d| format!("ETA {}", clock_text(d)));
    let mut out: Vec<String> = match (rate, eta) {
        (Some(r), Some(e)) => vec![format!("{r} · {e}"), e, r],
        (Some(r), None) => vec![r],
        (None, Some(e)) => vec![e],
        (None, None) => Vec::new(),
    };
    out.dedup();
    out
}

/// The whole progress, `412/4614 · 38 req/s · 0:12 · ETA 1:51` (Output
/// header).
pub fn progress_text(p: &JobProgress) -> String {
    let count = format!("{}/{}", p.done, p.total);
    match progress_tails(p).into_iter().next() {
        Some(t) => format!("{count} · {t}"),
        None => count,
    }
}

/// The progress of running job `r`, if its tool reports one.
fn progress_of<'a>(j: &'a Jobs, r: &JobSummary) -> Option<&'a JobProgress> {
    if r.state != JobState::Running {
        return None;
    }
    j.live.get(&r.id).and_then(|l| l.progress.as_ref())
}

/// Least cells the Target column keeps for the target next to progress.
const MIN_TARGET: u16 = 12;

/// Glyph and style of a status.
fn status_style(r: &JobSummary, theme: &Theme) -> (&'static str, Style) {
    match r.state {
        JobState::Queued => ("◷", theme.muted()),
        JobState::Running => ("●", Style::default().fg(theme.info)),
        // Exited 0 but its output could not be read (L2 UX 7): still
        // `done`, marked as needing a look; likewise (L1) when its output
        // was not imported into Target › Services.
        JobState::Done
            if r.error.is_some() || r.import.as_ref().is_some_and(|i| i.is_refused()) =>
        {
            ("!", Style::default().fg(theme.warn))
        }
        JobState::Done => ("✓", Style::default().fg(theme.ok)),
        JobState::Failed => ("✗", Style::default().fg(theme.danger)),
        JobState::Cancelled => ("■", theme.muted()),
        JobState::Interrupted => ("!", Style::default().fg(theme.warn)),
    }
}

/// Column widths: status, #, action, target, started, duration, exit
/// (0: dropped).
fn widths(w: u16, last_id: i64) -> [u16; 7] {
    let id_w = u16::try_from(format!("#{last_id}").len())
        .unwrap_or(5)
        .max(3);
    let status = 13;
    let (started, duration) = match w {
        0..=59 => (0, 0),
        60..=71 => (0, 8),
        _ => (8, 8),
    };
    let exit = 6;
    let fixed = status + id_w + started + duration + exit;
    let gaps = 6 - u16::from(started == 0) - u16::from(duration == 0);
    let flex = w.saturating_sub(fixed + gaps);
    // The action is a short label; long targets (URLs) get the room.
    let action = (flex / 2).clamp(4, 28);
    let target = flex.saturating_sub(action);
    [status, id_w, action, target, started, duration, exit]
}

fn render_table(
    j: &Jobs,
    index: TabId,
    rect: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let running = j
        .rows
        .iter()
        .filter(|r| r.state == JobState::Running)
        .count();
    let queued = j
        .rows
        .iter()
        .filter(|r| r.state == JobState::Queued)
        .count();
    let title = match (running, queued) {
        (0, 0) => "Jobs".to_owned(),
        (r, 0) => format!("Jobs · {r} running"),
        (0, q) => format!("Jobs · {q} queued"),
        (r, q) => format!("Jobs · {r} running · {q} queued"),
    };
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(
        rect,
        HitTarget::Pane {
            tool: index,
            pane: TABLE,
        },
    );
    // The Run button on the top border, right-aligned.
    let label = " + Run a tool ";
    let bw = width(label);
    if rect.width > bw + width(&title) + 8 {
        let inset = crate::tools::RULE_END_INSET;
        let r = Rect::new(rect.right().saturating_sub(bw + inset), rect.y, bw, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(label, theme.button(false, false))),
            r,
        );
        hits.push(r, HitTarget::Button(Box::new(Action::Jobs(JobsCmd::New))));
    }
    let mut body = crate::tools::proxy::render::padded(inner, theme);
    // HEXE's browser (Q10): one strip above the table while it runs, or why
    // it cannot.
    if let Some(strip) = j.browser.strip() {
        if body.height >= 2 {
            let used = render_browser_strip(&strip, body, frame, hits, cx);
            body.y += used;
            body.height -= used;
        }
    }
    if j.rows.is_empty() {
        teach(j, TABLE, body, frame, cx);
        return;
    }
    if body.height < 2 || body.width < 20 {
        return;
    }
    // A3: a table that scrolls keeps its last cell for the scroll bar.
    let bar = u16::from(j.rows.len() > usize::from(body.height - 1));
    let w = widths(
        body.width.saturating_sub(MARKER_W + bar),
        j.rows.first().map_or(0, |r| r.id.0),
    );
    // Times are UTC, labelled as in Proxy history and Logger.
    let heads = ["Status", "#", "Action", "Target", "UTC", "Duration", "Exit"];
    let head_style = theme.muted().add_modifier(Modifier::BOLD);
    let mut spans = vec![Span::styled(" ".repeat(usize::from(MARKER_W)), head_style)];
    for (k, (h, cw)) in heads.iter().zip(w).enumerate() {
        if cw == 0 {
            continue;
        }
        if k > 0 {
            spans.push(Span::styled(" ", head_style));
        }
        spans.extend(cell(h, cw, head_style, theme));
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)),
        Rect { height: 1, ..body },
    );
    let rows_rect = Rect {
        y: body.y + 1,
        height: body.height - 1,
        ..body
    };
    hits.note(index, SLOT_ROWS, LayoutNote::Area(rows_rect));
    let now = j.clock;
    for (off, (i, r)) in j
        .rows
        .iter()
        .enumerate()
        .skip(j.top())
        .take(usize::from(rows_rect.height))
        .enumerate()
    {
        let y = rows_rect.y + u16::try_from(off).unwrap_or(0);
        let line_rect = Rect::new(rows_rect.x, y, rows_rect.width, 1);
        let selected = j.selected == Some(r.id);
        let base = if selected {
            if focused {
                theme.selected()
            } else {
                theme
                    .base()
                    .patch(theme.selected())
                    .remove_modifier(Modifier::BOLD)
            }
        } else {
            theme.base()
        };
        let (glyph, st) = status_style(r, theme);
        // The glyph keeps its state colour on the selected row (a failed
        // job's red ✗ stays red); the word takes the row's style.
        let glyph_style = match st.fg {
            Some(fg) => base.fg(fg),
            None => base,
        };
        let st = if selected { base } else { st };
        // L2: a running job with progress shows its count instead of the
        // word (the glyph says running), and the rate, run time and ETA
        // after its target when there is room.
        let progress = progress_of(j, r);
        let status = match progress {
            Some(p) => count_text(p, w[0].saturating_sub(2)),
            None => status_word(r).to_owned(),
        };
        let tail = progress.and_then(|p| {
            let room = w[3].saturating_sub(MIN_TARGET + 1);
            row_tails(p).into_iter().find(|t| width(t) <= room)
        });
        let cells: [(String, Style); 7] = [
            (status, st),
            (format!("#{}", r.id.0), base),
            (r.label.clone(), base),
            (r.target.clone(), base),
            (
                r.started.map_or_else(|| "—".to_owned(), columns::clock),
                base,
            ),
            (
                r.duration(now)
                    .map_or_else(|| "—".to_owned(), duration_text),
                base,
            ),
            (exit_text(r), base),
        ];
        let mut spans = vec![Span::styled(if selected { MARKER } else { "  " }, base)];
        for (k, ((text, style), cw)) in cells.iter().zip(w).enumerate() {
            if cw == 0 {
                continue;
            }
            if k > 0 {
                spans.push(Span::styled(" ", base));
            }
            if k == 0 {
                // The glyph in its colour, then the word.
                spans.push(Span::styled(format!("{glyph} "), glyph_style));
                spans.extend(cell(text, cw.saturating_sub(2), *style, theme));
            } else if let (3, Some(t)) = (k, &tail) {
                // The target, then the progress right-aligned in its cell.
                let tw = width(t);
                let tstyle = if selected { base } else { theme.muted() };
                spans.extend(cell(text, cw.saturating_sub(tw + 1), *style, theme));
                spans.push(Span::styled(" ", base));
                spans.push(Span::styled(t.clone(), tstyle));
            } else {
                spans.extend(cell(text, cw, *style, theme));
            }
        }
        frame.render_widget(Paragraph::new(Line::from(spans)).style(base), line_rect);
        hits.push(
            line_rect,
            HitTarget::Row {
                tool: index,
                pane: TABLE,
                row: u64::try_from(i).unwrap_or(u64::MAX),
            },
        );
    }
    // A3: the list's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        rows_rect,
        (index, TABLE),
        j.rows.len() as u64,
        j.top() as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// The browser strip: `● Browser · 127.0.0.1:41873 · … [ Close ]` while it
/// runs (whole segments shed as the width shrinks, `[ Close ]` always
/// kept; a click on `N refused` or the most-refused host opens the
/// refused-hosts list), `! HEXE's browser: <why>` when it cannot (wrapped
/// to two rows when long, so the fix is never cut at 80 columns). Host
/// names come from the browser's traffic: escaped. Returns the rows used.
fn render_browser_strip(
    strip: &super::browser::Strip,
    body: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) -> u16 {
    use super::browser::{BrowserCmd, Strip};
    let theme = cx.theme;
    let area = Rect { height: 1, ..body };
    match strip {
        Strip::Unavailable(why) => {
            // `{browser.launch}` names its live key, or the palette title
            // while it has none (it ships unbound).
            let key = cx
                .labels
                .primary_full(
                    &Action::Browser(BrowserCmd::Launch),
                    &[crate::keymap::Context::List, crate::keymap::Context::Jobs],
                )
                .unwrap_or_else(|| "Open HEXE's browser… in the palette".to_owned());
            let text = format!("HEXE's browser: {}", why.replace("{browser.launch}", &key));
            let cols = body.width.saturating_sub(2);
            let room = if body.height >= 3 { 2 } else { 1 };
            // Escaped first, then wrapped at spaces; a third row's worth
            // ends in `…` (the toast already said "see Tools").
            let rows = cut_rows(
                word_rows(&escaped_text(&text), usize::from(cols)),
                room,
                cols,
            );
            let used = u16::try_from(rows.len().max(1)).unwrap_or(1);
            for (i, row) in rows.into_iter().enumerate() {
                let glyph = if i == 0 { "! " } else { "  " };
                let spans = vec![
                    Span::styled(glyph, Style::default().fg(theme.warn)),
                    Span::styled(row, theme.muted()),
                ];
                let y = area.y + u16::try_from(i).unwrap_or(0);
                frame.render_widget(Paragraph::new(Line::from(spans)), Rect { y, ..area });
            }
            used
        }
        Strip::Running(segs) => {
            let button = " Close ";
            let bw = width(button) + 2;
            let show_button = area.width > bw + 12;
            let room = area
                .width
                .saturating_sub(2 + if show_button { bw + 1 } else { 0 });
            let shown = Strip::fitting(segs, room);
            let mut spans = vec![Span::styled("● ", Style::default().fg(theme.accent))];
            let mut x = area.x + 2;
            let mut list_hits: Vec<Rect> = Vec::new();
            for (i, seg) in shown.iter().enumerate() {
                if i > 0 {
                    spans.push(Span::styled(" · ", theme.muted()));
                    x += 3;
                }
                let style = if seg.warn {
                    Style::default().fg(theme.warn)
                } else if seg.muted {
                    theme.muted()
                } else {
                    theme.base()
                };
                let left = room.saturating_sub(x - area.x - 2);
                let part = escaped(&seg.text, style, theme, left);
                let w: u16 = part.iter().map(|s| width(&s.content)).sum();
                if seg.opens_list && w > 0 {
                    list_hits.push(Rect::new(x, area.y, w, 1));
                }
                spans.extend(part);
                x += w;
            }
            frame.render_widget(Paragraph::new(Line::from(spans)), area);
            for r in list_hits {
                hits.push(
                    r,
                    HitTarget::Button(Box::new(Action::Browser(BrowserCmd::RefusedHosts))),
                );
            }
            if show_button {
                let r = Rect::new(area.right().saturating_sub(bw), area.y, bw, 1);
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        format!("[{button}]"),
                        theme.button(false, false),
                    )),
                    r,
                );
                hits.push(
                    r,
                    HitTarget::Button(Box::new(Action::Browser(BrowserCmd::Close))),
                );
            }
            1
        }
    }
}

/// Teaching lines centred in `area`: a bold headline, then muted lines.
fn teach(j: &Jobs, pane: usize, area: Rect, frame: &mut Frame, cx: &RenderCx) {
    let theme = cx.theme;
    // The pane's own chain, not the open form's (whose text field hides
    // bare keys): the copy names the keys that work once it closes.
    let chain = if pane == TABLE {
        vec![crate::keymap::Context::List, crate::keymap::Context::Jobs]
    } else {
        vec![crate::keymap::Context::Jobs]
    };
    // QA-CQ1-T4: with only some tools installed, name those.
    let partial = (pane == TABLE && !j.example)
        .then(|| j.partial_empty())
        .flatten();
    let partial: Vec<&str> = partial.iter().flatten().map(String::as_str).collect();
    let empty: &[&str] = if !partial.is_empty() {
        &partial
    } else if pane == TABLE && j.example {
        super::EXAMPLE_EMPTY
    } else if pane == TABLE && j.none_installed {
        // CQ-6: nothing here can run yet; say so instead of `runs nmap…`.
        super::NONE_INSTALLED_EMPTY
    } else {
        j.panes()
            .specs()
            .get(pane)
            .map(|s| s.empty)
            .unwrap_or_default()
    };
    let lines: Vec<Line> = empty
        .iter()
        .enumerate()
        .map(|(n, l)| {
            let filled = fill_marked(l, &chain, &cx.labels, &cx.values);
            let style = if n == 0 {
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
            } else {
                theme.muted()
            };
            filled.line(style, theme)
        })
        .collect();
    text_block(lines, area, frame);
}

fn text_block(lines: Vec<Line<'static>>, area: Rect, frame: &mut Frame) {
    let rows = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    let top = area.height.saturating_sub(rows) / 2;
    let body = Rect {
        y: area.y.saturating_add(top),
        height: area.height.saturating_sub(top),
        ..area
    };
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        body,
    );
}

// ---- output / results ----------------------------------------------------------

fn render_lower(
    j: &Jobs,
    index: TabId,
    rect: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let title = match j.lower {
        Lower::Output => "Output",
        Lower::Results => "Results",
    };
    let block = pane_block(title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(
        rect,
        HitTarget::Pane {
            tool: index,
            pane: OUTPUT,
        },
    );
    let body = crate::tools::proxy::render::padded(inner, theme);
    let Some(row) = j.selected_row() else {
        teach(j, OUTPUT, body, frame, cx);
        return;
    };
    if body.height < 3 || body.width < 10 {
        return;
    }
    // Bar: the two views as tabs, then what the job is.
    let mut x = body.x;
    for (label, view, cmd) in [
        (" Output ", Lower::Output, JobsCmd::Output),
        (" Results ", Lower::Results, JobsCmd::Results),
    ] {
        let w = width(label).min(body.right().saturating_sub(x));
        let r = Rect::new(x, body.y, w, 1);
        let style = if j.lower == view {
            theme.active_subtab()
        } else {
            theme.muted()
        };
        frame.render_widget(Paragraph::new(Span::styled(label, style)), r);
        hits.push(r, HitTarget::Button(Box::new(Action::Jobs(cmd))));
        x = x.saturating_add(w).saturating_add(1);
    }
    // What the job is; a running job's progress as long as it fits
    // (`412/4614 · 38 req/s · 0:12 · ETA 1:51`, then shorter).
    let room = body.right().saturating_sub(x);
    // The target last, with the address beside a name (review should-fix
    // 9), dropped before the progress when room runs out.
    let target = target_text(&row.target, &row.hosts);
    let about_of = |progress: &str, with_target: bool| {
        let mut a = format!(
            " #{} {} · {}{progress} · {}",
            row.id.0,
            row.label,
            status_word(row),
            lines_word(row.lines.max(j.shown.total))
        );
        if with_target {
            a.push_str(" · ");
            a.push_str(&target);
        }
        a
    };
    let mut candidates: Vec<String> = progress_of(j, row)
        .map(|p| {
            let count = format!(" · {}/{}", p.done, p.total);
            let mut v = vec![format!(" · {}", progress_text(p))];
            v.extend(
                progress_tails(p)
                    .into_iter()
                    .skip(1)
                    .map(|t| format!("{count} · {t}")),
            );
            v.push(count);
            v.dedup();
            v
        })
        .unwrap_or_default();
    candidates.push(String::new());
    let about = candidates
        .iter()
        .map(|c| about_of(c, true))
        .chain(candidates.iter().map(|c| about_of(c, false)))
        .find(|a| width(&escaped_text(a)) <= room)
        .unwrap_or_else(|| about_of(candidates.first().map_or("", String::as_str), false));
    frame.render_widget(
        Paragraph::new(Line::from(escaped(&about, theme.muted(), theme, room))),
        Rect::new(x, body.y, room, 1),
    );
    // The exact command (wrapped to a few rows, continuation rows under
    // its first character), then the text.
    let cmd_cols = body.width.saturating_sub(2);
    let mut cmd_rows = rows_of(&row.display_command, theme.muted(), theme, cmd_cols, j.wrap);
    let cap = usize::from(CMD_ROWS.min((body.height - 2) / 2).max(1));
    if cmd_rows.len() > cap {
        cmd_rows.truncate(cap);
        if let Some(last) = cmd_rows.last_mut() {
            // Room for the `…` that says the rest is cut (copy: c).
            let mut used: u16 = last.spans.iter().map(|s| width(&s.content)).sum();
            while used >= cmd_cols && !last.spans.is_empty() {
                if let Some(mut s) = last.spans.pop() {
                    let mut t = s.content.to_string();
                    t.pop();
                    if !t.is_empty() {
                        s.content = t.into();
                        last.spans.push(s);
                    }
                }
                used = last.spans.iter().map(|s| width(&s.content)).sum();
            }
            last.spans.push(Span::styled("…", theme.muted()));
        }
    }
    let cmd_h = u16::try_from(cmd_rows.len()).unwrap_or(1);
    let cmd_lines: Vec<Line> = cmd_rows
        .into_iter()
        .enumerate()
        .map(|(i, l)| {
            let lead = if i == 0 { "$ " } else { "  " };
            let mut spans = vec![Span::styled(lead, theme.muted())];
            spans.extend(l.spans);
            Line::from(spans)
        })
        .collect();
    frame.render_widget(
        Paragraph::new(cmd_lines),
        Rect::new(body.x, body.y + 1, body.width, cmd_h),
    );
    let mut text = Rect {
        y: body.y + 1 + cmd_h,
        height: body.height - 1 - cmd_h,
        ..body
    };
    // Playtest F2: the find field takes the pane's last row.
    if let Some(f) = j.find().filter(|_| text.height >= 3) {
        text.height -= 1;
        let row = Rect::new(text.x, text.bottom(), text.width, 1);
        find_row(f, row, focused, frame, hits, theme);
    }
    // A3: the wrapped output and the Results view scroll by wrapped row,
    // so their bar takes a column of its own whenever the text may
    // overflow (as the editor's, scroll-bar.md §2): a moving thumb never
    // rewraps a line and the bar never hides a cell of text.
    let own_bar = (j.wrap || j.lower == Lower::Results) && may_overflow(j, text, theme);
    if own_bar {
        text.width -= 1;
    }
    hits.note(index, SLOT_TEXT, LayoutNote::Area(text));
    let (lines, button, body) = match j.lower {
        Lower::Output => (output_lines(j, row, text, theme), None, None),
        Lower::Results => result_lines(j, row, text, theme),
    };
    frame.render_widget(Paragraph::new(lines), text);
    // A3: the output's scroll bar, over its last column. Without wrap the
    // unit is the kept line; wrapped, and in Results, see below.
    if j.lower == Lower::Output && !j.wrap {
        let len = j.output_len();
        let rows = j.follow_rows();
        let tail = len.saturating_sub(rows);
        let top = if j.shown.follow {
            tail
        } else {
            j.shown.top.min(tail)
        };
        crate::ui::kit::scrollbar::pane_with_view(
            text,
            (index, OUTPUT),
            len as u64,
            rows as u64,
            top as u64,
            frame.buffer_mut(),
            hits,
            theme,
        );
    }
    if own_bar {
        let beside = Rect {
            width: text.width + 1,
            ..text
        };
        match (j.lower, body) {
            (Lower::Output, _) => {
                // In lines: the top line of the last screenful is the end.
                let lines = &j.shown.lines;
                let len = lines.len();
                let end = super::wrapped_tail(lines, text.width.max(1), j.follow_rows()).0;
                let top = if j.shown.follow {
                    end
                } else {
                    j.shown.top.min(end)
                };
                crate::ui::kit::scrollbar::pane_with_view(
                    beside,
                    (index, OUTPUT),
                    len as u64,
                    len.saturating_sub(end).max(1) as u64,
                    top as u64,
                    frame.buffer_mut(),
                    hits,
                    theme,
                );
            }
            (Lower::Results, Some(v)) => {
                // In results: the top result of the last screenful is the end.
                let n = j.results().len();
                let end = n
                    .checked_sub(1)
                    .map_or(0, |last| j.result_top_for(last, v.rect));
                crate::ui::kit::scrollbar::pane_with_view(
                    Rect {
                        width: v.rect.width + 1,
                        ..v.rect
                    },
                    (index, OUTPUT),
                    n as u64,
                    n.saturating_sub(end).max(1) as u64,
                    v.scroll.0 as u64,
                    frame.buffer_mut(),
                    hits,
                    theme,
                );
            }
            _ => {}
        }
    }
    // A5/F1: the result rows (cursor, click targets) and the selection,
    // over the rows just drawn. Only the rows on screen are laid out.
    let view = match body {
        Some(body) => {
            hits.note(index, SLOT_BODY, LayoutNote::Area(body.rect));
            result_rows(j, index, body, focused, frame, hits, theme);
            Some(body)
        }
        None if j.lower == Lower::Output => j.output_view_in(text),
        None => None,
    };
    // Playtest F2: every match on screen, under the selection (the current
    // match is the selection).
    if let (Some(f), Some(v)) = (j.find(), view) {
        let lines = j.lower_text();
        let refs = select::visible(&lines, v.scroll.0, v.scroll.1, v.rect.width, v.rect.height);
        super::find::paint(
            &lines,
            &refs,
            &f.needle(),
            v.rect,
            frame.buffer_mut(),
            theme,
        );
    }
    if let (Some(sel), Some(v)) = (j.sel.range(), view) {
        let lines = j.lower_text();
        let refs = select::visible(&lines, v.scroll.0, v.scroll.1, v.rect.width, v.rect.height);
        select::paint(&lines, &refs, sel, v.rect, frame.buffer_mut(), theme);
    }
    // L1: `[ Show in Services ]` under the import's line.
    if let Some(at) = button.filter(|r| *r < text.height) {
        let w = width(SHOW_IN_SERVICES).min(text.width);
        hits.push(
            Rect::new(text.x, text.y + at, w, 1),
            HitTarget::Button(Box::new(Action::Jobs(JobsCmd::ShowInServices))),
        );
    }
}

/// The job's target, and beside a name the address it was scope-checked
/// on (L3/L5 review should-fix 9: `www.example:443/tcp (192.0.2.10)`).
pub(super) fn target_text(target: &str, hosts: &[String]) -> String {
    let named = target.split(':').next().is_some_and(|h| {
        !h.is_empty() && h.parse::<std::net::IpAddr>().is_err() && !h.starts_with('[')
    });
    let address = hosts
        .iter()
        .find(|h| h.parse::<std::net::IpAddr>().is_ok() && !target.contains(h.as_str()));
    match address {
        Some(a) if named => format!("{target} ({a})"),
        _ => target.to_owned(),
    }
}

fn lines_word(n: u64) -> String {
    if n == 1 {
        "1 line".to_owned()
    } else {
        format!("{n} lines")
    }
}

/// The visible output lines, escaped and styled by stream.
fn output_lines(j: &Jobs, row: &JobSummary, area: Rect, theme: &Theme) -> Vec<Line<'static>> {
    let style_of = |s: Stream| match s {
        Stream::Stdout => theme.base(),
        Stream::Stderr => Style::default().fg(theme.warn),
        Stream::Info => theme.muted().add_modifier(Modifier::ITALIC),
    };
    // L2: the line a tool redraws in place (ffuf's progress) is the last
    // row, cut at the edge, below the output it has ended so far.
    let live = j.live_line().and_then(|l| {
        let text = l.line.as_deref()?;
        Some(Line::from(escaped(
            text,
            style_of(l.stream),
            theme,
            area.width,
        )))
    });
    match live {
        Some(live) if area.height >= 2 && !j.shown.lines.is_empty() => {
            let above = Rect {
                height: area.height - 1,
                ..area
            };
            let mut out = shown_lines(j, row, above, theme);
            out.push(live);
            out
        }
        Some(live) if j.shown.lines.is_empty() => vec![live],
        _ => shown_lines(j, row, area, theme),
    }
}

/// The kept output lines that fit `area`.
fn shown_lines(j: &Jobs, row: &JobSummary, area: Rect, theme: &Theme) -> Vec<Line<'static>> {
    let shown = &j.shown;
    if shown.lines.is_empty() {
        let text = match row.state {
            JobState::Queued => "Waiting for a free slot…",
            JobState::Running if !shown.loaded => "Loading output…",
            JobState::Running => "No output yet",
            _ if !shown.loaded => "Loading output…",
            _ => "No output",
        };
        return vec![Line::styled(text, theme.muted())];
    }
    let rows = usize::from(area.height);
    let len = shown.lines.len();
    let older = shown.lines.front().map_or(0, |l| l.seq);
    let style_of = |s: Stream| match s {
        Stream::Stdout => theme.base(),
        Stream::Stderr => Style::default().fg(theme.warn),
        Stream::Info => theme.muted().add_modifier(Modifier::ITALIC),
    };
    let note = || {
        Line::styled(
            // QA-2909: `1 earlier line is`, not `1 earlier lines are`.
            if older == 1 {
                "… 1 earlier line is stored with the job".to_owned()
            } else {
                format!("… {older} earlier lines are stored with the job")
            },
            theme.muted().add_modifier(Modifier::ITALIC),
        )
    };
    if j.wrap {
        // Rows, not lines: the position is a line and a row within it;
        // following shows the last screenful of rows.
        let tail = super::wrapped_tail(&shown.lines, area.width, rows);
        let (top, skip) = if shown.follow {
            tail
        } else {
            (shown.top, shown.top_row).min(tail)
        };
        let mut out = Vec::with_capacity(rows);
        if top == 0 && skip == 0 && older > 0 && rows > 1 {
            out.push(note());
        }
        let mut skip = skip;
        'fill: for l in shown.lines.iter().skip(top) {
            // Continuation rows get no prefix; the stream colour carries.
            for r in wrap_escaped(&l.text, style_of(l.stream), theme, area.width) {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                if out.len() >= rows {
                    break 'fill;
                }
                out.push(r);
            }
        }
        return out;
    }
    let max = len.saturating_sub(rows);
    let start = if shown.follow {
        max
    } else {
        shown.top.min(max)
    };
    let mut out = Vec::with_capacity(rows);
    // Lines older than the scrollback: say so at the very top.
    let mut room = rows;
    if start == 0 && older > 0 && rows > 1 {
        out.push(note());
        room -= 1;
    }
    for l in shown.lines.iter().skip(start).take(room) {
        out.push(Line::from(escaped(
            &l.text,
            style_of(l.stream),
            theme,
            area.width,
        )));
    }
    out
}

/// Most alternative names a TLS result row lists (playtest I2).
const TLS_ALT_NAMES: usize = 6;

/// `Medium Legacy protocol`: an issue's severity word and kind, as the
/// TLS result row writes them and [`tint_severities`] finds them again.
fn issue_words(issue: &hexe_core::assets::TlsIssue) -> String {
    format!("{} {}", issue.severity.label(), issue.kind.label())
}

/// Playtest I2: the severity word of every issue of a TLS result row in
/// the theme's `severity.*` colour. The row's text is unchanged (the
/// word says the severity without colour); only spans still in the row's
/// base style are touched, so escapes keep theirs. A word a wrap split
/// across two rows stays plain.
pub(super) fn tint_severities(
    line: Line<'static>,
    t: &hexe_core::assets::TlsResult,
    base: Style,
    theme: &Theme,
) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = line.spans;
    for issue in &t.issues {
        let words = issue_words(issue);
        let word = issue.severity.label();
        let style = crate::tools::findings::severity_style(issue.severity, theme);
        let mut next: Vec<Span<'static>> = Vec::with_capacity(spans.len() + 2);
        let mut done = false;
        for span in spans {
            let at = (!done && span.style == base)
                .then(|| span.content.find(&words))
                .flatten();
            let Some(at) = at else {
                next.push(span);
                continue;
            };
            done = true;
            let text = span.content.into_owned();
            let (before, rest) = text.split_at(at);
            let (sev, after) = rest.split_at(word.len().min(rest.len()));
            if !before.is_empty() {
                next.push(Span::styled(before.to_owned(), base));
            }
            next.push(Span::styled(sev.to_owned(), style));
            if !after.is_empty() {
                next.push(Span::styled(after.to_owned(), base));
            }
        }
        spans = next;
    }
    Line::from(spans)
}

/// One result as a line.
/// A3: whether the wrapped output or the Results view may overflow `text`
/// with the bar's column taken (a bound: exact only while there are fewer
/// lines than rows, which is when it is cheap; never a count of all rows).
fn may_overflow(j: &Jobs, text: Rect, theme: &Theme) -> bool {
    if text.width < 13 {
        return false;
    }
    let rows = usize::from(text.height);
    let cols = text.width - 1;
    match j.lower {
        Lower::Output => {
            let lines = &j.shown.lines;
            if !j.shown.follow && (j.shown.top > 0 || j.shown.top_row > 0) {
                return true;
            }
            // The live line may take the last row.
            let room = rows.saturating_sub(1);
            lines.len() > room
                || lines
                    .iter()
                    .map(|l| crate::ui::escape::wrapped_rows(&l.text, cols))
                    .sum::<usize>()
                    > room
        }
        Lower::Results => {
            let parsed = j.results();
            // The head (an import's lines, the count, an error) takes at
            // least a row; count three to stay on the safe side.
            let room = rows.saturating_sub(3);
            if j.result_top > 0 || parsed.len() > room {
                return true;
            }
            parsed
                .iter()
                .map(|d| rows_of(&result_text(d), theme.base(), theme, cols, j.wrap).len())
                .sum::<usize>()
                > room
        }
    }
}

pub(super) fn result_text(d: &Discovery) -> String {
    let opt = |o: &Option<String>| o.clone().unwrap_or_default();
    match d {
        Discovery::Host { name, ip } => format!(
            "host   {} {}",
            ip.map(|i| i.to_string()).unwrap_or_default(),
            opt(name)
        ),
        Discovery::Subdomain { name, source } => match source {
            Some(s) => format!("domain {name}  ({s})"),
            None => format!("domain {name}"),
        },
        Discovery::OpenPort {
            host,
            port,
            proto,
            service,
            product,
            version,
            tunnel,
        } => {
            // `ssl/http`, as Target › Services names it (QA-185).
            let name = match (tunnel.as_deref(), service.as_deref()) {
                (Some(t), Some(s)) => format!("{t}/{s}"),
                (Some(t), None) => format!("{t}/"),
                (None, s) => s.unwrap_or_default().to_owned(),
            };
            format!(
                "port   {host} {port}/{proto}  {name} {} {}",
                opt(product),
                opt(version)
            )
            .trim_end()
            .to_owned()
        }
        Discovery::Dropped {
            what,
            count,
            reason,
        } => match count {
            0 => format!("drop   {what} {}", reason.text()),
            n => format!("drop   {n} {what} · {}", reason.text()),
        },
        Discovery::Url {
            url,
            status,
            length,
            ..
        } => format!(
            "url    {} {:>8}  {url}",
            status.map_or_else(|| "—".to_owned(), |s| s.to_string()),
            length.map_or_else(String::new, |l| format!("{l} B"))
        ),
        Discovery::Note { text } => format!("note   {text}"),
        Discovery::Tls(t) => {
            let port = t.port.map_or_else(String::new, |p| format!(":{p}"));
            let issues = match t.issues.len() {
                0 => "no issues".to_owned(),
                1 => "1 issue".to_owned(),
                n => format!("{n} issues"),
            };
            let mut line = format!(
                "tls    {}{port}  {}  {issues}",
                t.host,
                t.enabled_protocols().join(" ")
            );
            // Playtest I2: who the certificate is for, then every issue
            // with its severity word (tinted by [`tint_severities`]).
            if let Some(c) = &t.cert {
                if let Some(s) = c.subject.as_deref().filter(|s| !s.trim().is_empty()) {
                    line.push_str(&format!("  subject {s}"));
                }
                let alt = hexe_core::assets::hosts_line::alt_names(c);
                if !alt.is_empty() {
                    let shown: Vec<&str> =
                        alt.iter().take(TLS_ALT_NAMES).map(String::as_str).collect();
                    line.push_str(&format!("  alt names ({}) {}", alt.len(), shown.join(", ")));
                    if alt.len() > shown.len() {
                        line.push_str(&format!(", +{} more", alt.len() - shown.len()));
                    }
                }
            }
            for (i, issue) in t.issues.iter().enumerate() {
                line.push_str(if i == 0 { "  · " } else { "; " });
                line.push_str(&issue_words(issue));
                if !issue.detail.is_empty() {
                    line.push_str(&format!(" ({})", issue.detail));
                }
            }
            line
        }
        Discovery::Smb(r) => {
            let port = r.port.map_or_else(String::new, |p| format!(":{p}"));
            let mut parts: Vec<String> = Vec::new();
            match r.signing_required {
                Some(true) => parts.push("signing required".to_owned()),
                Some(false) => parts.push("signing not required".to_owned()),
                None => {}
            }
            // UX §15.17 #9: the same session words as the menu and detail.
            if r.smbv1 == Some(true) {
                parts.push("SMBv1 enabled".to_owned());
            }
            let said = |ok: bool| if ok { "allowed" } else { "refused" };
            if let Some(ok) = r.null_session() {
                parts.push(format!("null session {}", said(ok)));
            }
            if let Some(ok) = r.guest_session() {
                parts.push(format!("guest session {}", said(ok)));
            }
            if let Some(s) = &r.shares {
                parts.push(format!("{} shares", s.len()));
            }
            if r.truncated {
                parts.push("(cut)".to_owned());
            }
            format!("smb    {}{port}  {}", r.host, parts.join(" · "))
                .trim_end()
                .to_owned()
        }
        _ => "other".to_owned(),
    }
}

/// `text` (already escaped) word-wrapped to `cols` cells: lines break at
/// spaces; a word wider than a line breaks after a `/` (paths), and only
/// a single token without one is cut between characters (QA-199).
pub(super) fn word_rows(text: &str, cols: usize) -> Vec<String> {
    let cols = cols.max(1);
    let w = |s: &str| usize::from(width(s));
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ').filter(|w| !w.is_empty()) {
        let gap = usize::from(!line.is_empty());
        if w(&line) + gap + w(word) <= cols {
            if gap == 1 {
                line.push(' ');
            }
            line.push_str(word);
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        let mut rest = word;
        while w(rest) > cols {
            let (piece, tail) = split_word(rest, cols);
            lines.push(piece.to_owned());
            rest = tail;
        }
        line.push_str(rest);
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

/// `word` (wider than `cols`) split into a first line of at most `cols`
/// cells and the rest: after its last `/` that fits, else at the edge
/// (always at least one character, so the caller moves on).
fn split_word(word: &str, cols: usize) -> (&str, &str) {
    use unicode_width::UnicodeWidthChar;
    let mut used = 0usize;
    let mut edge = 0usize;
    let mut slash = None;
    for (i, c) in word.char_indices() {
        let cw = c.width().unwrap_or(0);
        if used + cw > cols && i > 0 {
            break;
        }
        used += cw;
        edge = i + c.len_utf8();
        if c == '/' && edge < word.len() {
            slash = Some(edge);
        }
    }
    let at = slash
        .unwrap_or(edge)
        .max(word.chars().next().map_or(0, char::len_utf8));
    word.split_at(at.min(word.len()))
}

/// `lines` cut to at most `max` (at least one), the last ending in `…`
/// when any were dropped.
pub(super) fn cut_rows(mut lines: Vec<String>, max: usize, cols: u16) -> Vec<String> {
    let max = max.max(1);
    if lines.len() > max {
        lines.truncate(max);
        if let Some(last) = lines.last_mut() {
            *last = columns::fit(&format!("{last} …"), cols);
        }
    }
    lines
}

/// The button under a job's import line (L1).
pub const SHOW_IN_SERVICES: &str = "[ Show in Map ]";

/// Marks the results drawn in `body`: each one's rows are a click target
/// (`HitTarget::Row` of the lower pane), and the cursor's rows take the
/// list selection style (bold only while the pane is focused; not drawn
/// while text is selected).
fn result_rows(
    j: &Jobs,
    index: TabId,
    body: View,
    focused: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let lines = j.lower_text();
    let rect = body.rect;
    let refs = select::visible(&lines, body.scroll.0, 0, rect.width, rect.height);
    // A text selection takes the bar's place: on the cursor row the two
    // would read as one.
    let cursor = j
        .cursor_result()
        .filter(|_| j.sel.range().is_none())
        .map(|_| j.result_cursor.min(j.results().len().saturating_sub(1)));
    for (k, rr) in refs.iter().enumerate() {
        let Some(y) = u16::try_from(k).ok().filter(|k| *k < rect.height) else {
            break;
        };
        let line = Rect::new(rect.x, rect.y + y, rect.width, 1);
        if cursor == Some(rr.line) {
            let style = if focused {
                theme.selected()
            } else {
                theme.selected().remove_modifier(Modifier::BOLD)
            };
            frame.buffer_mut().set_style(line, style);
        }
        hits.push(
            line,
            HitTarget::Row {
                tool: index,
                pane: OUTPUT,
                row: u64::try_from(rr.line).unwrap_or(u64::MAX),
            },
        );
    }
}

/// The Results lines, the row of the `[ Show in Services ]` button when
/// there is one, and where the result rows are (below the head lines).
fn result_lines(
    j: &Jobs,
    row: &JobSummary,
    area: Rect,
    theme: &Theme,
) -> (Vec<Line<'static>>, Option<u16>, Option<View>) {
    let rec = j.record.as_ref().filter(|r| r.summary.id == row.id);
    let Some(rec) = rec else {
        let text = if row.state.is_finished() {
            "Loading results…"
        } else {
            "Results arrive when the job ends"
        };
        return (vec![Line::styled(text, theme.muted())], None, None);
    };
    let mut out = Vec::new();
    // L1: what became of an nmap job's output in Target › Services (kept
    // with the job, so it reads the same after a restart). It comes first
    // and is word-wrapped whatever the wrap toggle; on a short pane its
    // detail is cut with `…` so the outcome itself stays (QA-199).
    let mut button = None;
    let import = row.import.as_ref().or(rec.summary.import.as_ref());
    if let Some(import) = import {
        use crate::tools::target::services::text::{job_import_head, JobImportTone};
        let (text, tone) = job_import_head(import);
        let style = match tone {
            JobImportTone::Ok => Style::default().fg(theme.ok),
            JobImportTone::Warn => Style::default().fg(theme.warn),
            JobImportTone::Muted => theme.muted(),
        };
        // F4: a job whose results went into the Map gets the button too.
        let has_button =
            import.import_id().is_some() || import.filed().is_some_and(|f| f.entry.is_some());
        // Leave a row for the button and one for the results head.
        let room = usize::from(area.height)
            .saturating_sub(usize::from(has_button) + 1)
            .max(1);
        let lines = cut_rows(word_rows(&text, usize::from(area.width)), room, area.width);
        out.extend(lines.into_iter().map(|l| Line::styled(l, style)));
        if has_button {
            button = u16::try_from(out.len()).ok();
            out.push(Line::styled(
                SHOW_IN_SERVICES,
                Style::default().fg(theme.key).add_modifier(Modifier::BOLD),
            ));
        }
    }
    let mut head = match rec.parsed.iter().filter(|d| d.is_result()).count() {
        0 => "No results".to_owned(),
        1 => "1 result".to_owned(),
        n => format!("{n} results"),
    };
    if rec.summary.truncated {
        head.push_str(" · output was cut at its cap");
    }
    out.push(Line::styled(
        head,
        theme.muted().add_modifier(Modifier::BOLD),
    ));
    // A refused import already said why the output was not read; the
    // parser's error would say it again (QA-199).
    let refused = import.is_some_and(JobImport::is_refused);
    if let Some(e) = rec.summary.error.as_ref().filter(|_| !refused) {
        let style = Style::default().fg(theme.danger);
        if j.wrap {
            out.extend(
                word_rows(&escaped_text(e), usize::from(area.width))
                    .into_iter()
                    .map(|l| Line::styled(l, style)),
            );
        } else {
            out.extend(rows_of(e, style, theme, area.width, false));
        }
    }
    let head = u16::try_from(out.len()).unwrap_or(u16::MAX);
    let body = Rect {
        y: area.y.saturating_add(head.min(area.height)),
        height: area.height.saturating_sub(head),
        ..area
    };
    let start = j.result_start(body);
    // Results scroll by result; a wrapped one takes the rows it needs.
    let limit = usize::from(area.height);
    'fill: for d in rec.parsed.iter().skip(start) {
        for r in rows_of(&result_text(d), theme.base(), theme, area.width, j.wrap) {
            if out.len() >= limit {
                break 'fill;
            }
            out.push(match d {
                Discovery::Tls(t) => tint_severities(r, t, theme.base(), theme),
                _ => r,
            });
        }
    }
    let view = (!body.is_empty() && !rec.parsed.is_empty()).then_some(View {
        rect: body,
        scroll: (start, 0),
    });
    (out, button, view)
}

// ---- the form --------------------------------------------------------------------

/// The modal frame: dims the tool, swallows clicks.
pub(crate) fn modal_frame(
    title: &str,
    area: Rect,
    rows: u16,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Rect {
    frame
        .buffer_mut()
        .set_style(area, Style::default().fg(theme.border));
    hits.push(area, HitTarget::Backdrop);
    let w = area.width.saturating_sub(2).min(FORM_MAX_WIDTH);
    let rect = place(area, w, rows.saturating_add(2));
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

/// A one-line text field (its placeholder muted when empty), with the
/// cursor when focused.
pub(crate) fn input_line(
    input: &LineInput,
    rect: Rect,
    focused: bool,
    placeholder: &str,
    frame: &mut Frame,
    theme: &Theme,
) {
    let base = Style::default()
        .fg(theme.text)
        .bg(theme.bg)
        .add_modifier(Modifier::UNDERLINED);
    let (spans, caret) = if input.text().is_empty() {
        let shown = columns::fit(placeholder, rect.width);
        let pad = usize::from(rect.width).saturating_sub(columns::cells(&shown));
        (
            vec![
                Span::styled(shown, base.fg(theme.text_muted)),
                Span::styled(" ".repeat(pad), base),
            ],
            0,
        )
    } else {
        input_spans(input, rect.width, base, theme)
    };
    frame.render_widget(Paragraph::new(Line::from(spans)), rect);
    if focused {
        frame.set_cursor_position(Position::new(rect.x.saturating_add(caret), rect.y));
    }
}

pub(crate) fn label_style(focused: bool, theme: &Theme) -> Style {
    if focused {
        theme.accented()
    } else {
        Style::default().fg(theme.text)
    }
}

/// The form's key line for `w` cells: `Tab next field` is the first to
/// drop out (the status bar's priority rule), so `Esc cancels` stays.
pub fn form_keys(w: u16) -> &'static str {
    const FULL: &str = "Enter shows the command · Tab next field · Esc cancels";
    if width(FULL) <= w {
        FULL
    } else {
        "Enter shows the command · Esc cancels"
    }
}

fn render_form(f: &RunForm, area: Rect, frame: &mut Frame, hits: &mut HitMap, cx: &RenderCx) {
    let theme = cx.theme;
    let fields: u16 = if f.has_third_row() { 3 } else { 2 };
    // The retype note (QA-158) wraps, escaped, above the fields: at most
    // NOTE_ROWS rows and a blank after it.
    let note_w = area
        .width
        .saturating_sub(2)
        .min(FORM_MAX_WIDTH)
        .saturating_sub(6)
        .max(1);
    let note: Vec<Line> = f.note.as_deref().map_or_else(Vec::new, |n| {
        // Escaped first (it quotes a stored command), then wrapped at words.
        let mut lines: Vec<Line> = crate::ui::word_wrap(&escaped_text(n), note_w)
            .into_iter()
            .map(|l| Line::styled(l, theme.muted()))
            .collect();
        if lines.len() > NOTE_ROWS {
            lines.truncate(NOTE_ROWS - 1);
            lines.push(Line::styled(
                "… (the rest is in the job's Output)",
                theme.muted(),
            ));
        }
        lines
    });
    let top = match u16::try_from(note.len()).unwrap_or(0) {
        0 => 0,
        n => n + 1,
    };
    // Blank, note, fields, blank, help, keys, blank, buttons.
    let rows = fields + 6 + top;
    let inner = modal_frame("Run a tool", area, rows, frame, hits, theme);
    if inner.height < rows || inner.width < 30 {
        return;
    }
    if !note.is_empty() {
        let r = Rect::new(
            inner.x + 2,
            inner.y + 1,
            inner.width.saturating_sub(4),
            top.saturating_sub(1),
        );
        frame.render_widget(Paragraph::new(note), r);
    }
    let row = |k: u16| {
        Rect::new(
            inner.x + 2,
            inner.y + 1 + top + k,
            inner.width.saturating_sub(4),
            1,
        )
    };
    let field_of = |r: Rect| Rect {
        x: r.x + LABEL_W,
        width: r.width.saturating_sub(LABEL_W),
        ..r
    };
    // Tool chips.
    let r = row(0);
    frame.render_widget(
        Paragraph::new(Span::styled(
            "Tool",
            label_style(f.focus == FormFocus::Tool, theme),
        )),
        Rect {
            width: LABEL_W,
            ..r
        },
    );
    // Chips carry a cell of padding: start one early so the names line up
    // with the fields below.
    let mut x = r.x + LABEL_W - 1;
    for (i, t) in f.tools.iter().enumerate() {
        // QA-2357: a tool the startup probe did not find says so on its
        // chip, before the form is filled in (`nmap ✗`).
        let text = if t.missing.is_some() {
            format!(" {} ✗ ", escaped_text(&t.id))
        } else {
            format!(" {} ", escaped_text(&t.id))
        };
        let w = width(&text).min(r.right().saturating_sub(x));
        let chip = Rect::new(x, r.y, w, 1);
        let style = if i == f.tool {
            let s = theme.selected();
            if f.focus == FormFocus::Tool {
                s.add_modifier(Modifier::BOLD)
            } else {
                s
            }
        } else {
            theme.muted()
        };
        frame.render_widget(Paragraph::new(Span::styled(text, style)), chip);
        hits.push(
            chip,
            HitTarget::Button(Box::new(Action::Jobs(JobsCmd::FormTool(
                u8::try_from(i).unwrap_or(0),
            )))),
        );
        x = x.saturating_add(w).saturating_add(1);
    }
    if f.focus == FormFocus::Tool {
        let at = f
            .tools
            .iter()
            .take(f.tool)
            .map(|t| width(&escaped_text(&t.id)) + 3 + if t.missing.is_some() { 2 } else { 0 })
            .sum::<u16>();
        frame.set_cursor_position(Position::new(r.x + LABEL_W + at, r.y));
    }
    // Text fields.
    let mut k = 1;
    for (n, label, input, focus, placeholder) in [
        (1u8, "Target", &f.target, FormFocus::Target, f.placeholder()),
        (
            2u8,
            "Wordlist",
            &f.wordlist,
            FormFocus::Wordlist,
            "/usr/share/wordlists/dirb/common.txt",
        ),
    ] {
        if focus == FormFocus::Wordlist && !f.wants_wordlist() {
            continue;
        }
        let r = row(k);
        frame.render_widget(
            Paragraph::new(Span::styled(label, label_style(f.focus == focus, theme))),
            Rect {
                width: LABEL_W,
                ..r
            },
        );
        let field = field_of(r);
        hits.push(
            field,
            HitTarget::Button(Box::new(Action::Jobs(JobsCmd::FormField(n)))),
        );
        input_line(input, field, f.focus == focus, placeholder, frame, theme);
        k += 1;
    }
    // PT-G2.2 (B5): subfinder's `All sources (slower)` checkbox, ticked by
    // default; a click on the row ticks or clears it.
    if f.wants_all_sources() {
        let r = row(k);
        let focused = f.focus == FormFocus::AllSources;
        frame.render_widget(
            Paragraph::new(Span::styled("Sources", label_style(focused, theme))),
            Rect {
                width: LABEL_W,
                ..r
            },
        );
        let field = field_of(r);
        let text = format!(
            "[{}] {}",
            if f.all_sources { 'x' } else { ' ' },
            super::form::ALL_SOURCES_LABEL
        );
        let w = width(&text).min(field.width);
        let style = if focused {
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.text)
        };
        frame.render_widget(
            Paragraph::new(Span::styled(text, style)),
            Rect { width: w, ..field },
        );
        hits.push(
            Rect { width: w, ..field },
            HitTarget::Button(Box::new(Action::Jobs(JobsCmd::FormCheck))),
        );
        if focused {
            frame.set_cursor_position(Position::new(field.x + 1, field.y));
        }
    }
    // Help (or the error), keys, buttons.
    let help = row(fields + 1);
    let (text, style) = match &f.error {
        Some(e) => (e.clone(), Style::default().fg(theme.danger)),
        None if f.focus == FormFocus::AllSources => {
            (super::form::ALL_SOURCES_HELP.to_owned(), theme.muted())
        }
        None => match f.chosen() {
            Some(FormTool {
                id,
                missing: Some(hint),
                ..
            }) => (
                format!(
                    "{id} is not installed (not found on PATH) · {}",
                    super::short_hint(hint)
                ),
                Style::default().fg(theme.warn),
            ),
            Some(t) if t.custom => (
                format!(
                    "{} · your [tools.{}] entry · always asks before it runs",
                    t.hint, t.id
                ),
                theme.muted(),
            ),
            Some(t) => (t.hint.clone(), theme.muted()),
            None => (String::new(), theme.muted()),
        },
    };
    frame.render_widget(
        Paragraph::new(Line::from(escaped(&text, style, theme, help.width))),
        help,
    );
    let keys = row(fields + 2);
    frame.render_widget(
        // `Tab next field` drops out first when the line does not fit
        // (60x16), so `Esc cancels` is never cut; below that, `…`.
        Paragraph::new(Line::from(escaped(
            form_keys(keys.width),
            theme.muted(),
            theme,
            keys.width,
        ))),
        keys,
    );
    let y = inner.y + inner.height - 1;
    let texts = ["[ Review ]", "[ Cancel ]"];
    let gap: u16 = 3;
    let total = texts.iter().map(|t| width(t)).sum::<u16>() + gap;
    let mut x = inner.x + inner.width.saturating_sub(total) / 2;
    for (i, (text, action)) in texts
        .iter()
        .zip([Action::Confirm, Action::Cancel])
        .enumerate()
    {
        let w = width(text).min(inner.right().saturating_sub(x));
        let r = Rect::new(x, y, w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(*text, theme.button(false, i == 0))),
            r,
        );
        hits.push(r, HitTarget::ReleaseButton(Box::new(action)));
        x = x.saturating_add(w).saturating_add(gap);
    }
}

/// The find field's row (playtest F2): `Find › text`, the count (`3 of
/// 17`, `no match` in the warning colour), and `‹` `›` `×` to click.
fn find_row(
    f: &super::find::Find,
    row: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    use super::find::{LABEL, PLACEHOLDER};
    const BUTTONS: [(&str, JobsCmd); 3] = [
        (" ‹ ", JobsCmd::FindPrev),
        (" › ", JobsCmd::FindNext),
        (" × ", JobsCmd::FindClose),
    ];
    let count = f.count_text();
    let buttons_w: u16 = BUTTONS.iter().map(|(t, _)| width(t)).sum();
    let count_w = if count.is_empty() {
        0
    } else {
        width(&count) + 2
    };
    let tail = (buttons_w + count_w).min(row.width);
    let field = Rect {
        width: row.width - tail,
        ..row
    };
    crate::line_input::render_row(
        &f.input,
        Span::styled(LABEL, theme.accented()),
        PLACEHOLDER,
        field,
        theme.base(),
        focused && f.editing,
        theme,
        frame,
    );
    hits.push(field, HitTarget::Button(Box::new(Action::Search)));
    let mut x = field.right();
    if count_w > 0 && x + count_w <= row.right() {
        let style = if f.no_match() {
            Style::default().fg(theme.warn)
        } else {
            theme.muted()
        };
        frame.render_widget(
            Paragraph::new(Span::styled(format!(" {count} "), style)),
            Rect::new(x, row.y, count_w, 1),
        );
        x += count_w;
    }
    for (text, cmd) in BUTTONS {
        let w = width(text);
        if x + w > row.right() {
            break;
        }
        let r = Rect::new(x, row.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(text, theme.accented())), r);
        hits.push(r, HitTarget::Button(Box::new(Action::Jobs(cmd))));
        x += w;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hexe_core::assets::{SmbLogin, SmbResult};

    /// UX §15.17 #9: the Jobs result line uses the session words of the
    /// menu and the detail; QA-183: a cut run says so.
    #[test]
    fn smb_result_line_uses_the_session_words() {
        let r = SmbResult {
            host: "192.0.2.20".into(),
            port: Some(445),
            smbv1: Some(true),
            logins: vec![
                SmbLogin {
                    ok: true,
                    ..SmbLogin::default()
                },
                SmbLogin {
                    user: "guest".into(),
                    ..SmbLogin::default()
                },
            ],
            truncated: true,
            ..SmbResult::default()
        };
        let line = result_text(&Discovery::Smb(Box::new(r)));
        assert_eq!(
            line,
            "smb    192.0.2.20:445  SMBv1 enabled · null session allowed · guest session refused · (cut)"
        );
    }

    /// A named target shows the scanned address beside it (should-fix 9),
    /// but only when it is a name and the address is not already in it.
    #[test]
    fn target_text_names_the_scanned_address() {
        let hosts = vec!["192.0.2.10".to_owned()];
        assert_eq!(
            target_text("www.example:443/tcp", &hosts),
            "www.example:443/tcp (192.0.2.10)"
        );
        // An IP-literal target: nothing added.
        assert_eq!(
            target_text("192.0.2.10:443/tcp", &hosts),
            "192.0.2.10:443/tcp"
        );
        // The address already in the target: not repeated.
        assert_eq!(
            target_text("www.example (192.0.2.10)", &["192.0.2.10".to_owned()]),
            "www.example (192.0.2.10)"
        );
        // No address known: the name stands alone.
        assert_eq!(target_text("www.example", &[]), "www.example");
    }
}
