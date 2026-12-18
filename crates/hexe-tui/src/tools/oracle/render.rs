//! Drawing the Oracle tool (`oracle.md` §2–§6). Pure: reads
//! the tool, writes the frame and the hit map (strip labels, header
//! buttons, chips, rows, the badge, view chips, layout feedback).

use std::time::SystemTime;

use hexe_core::oast::{InteractionKind, InteractionSummary};
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use super::table::KINDS;
use super::text::{self, cells, clean, fit, fit_left, fit_middle, pad};
use super::{
    is_ns_minimisation, protocol_word, FieldKind, Oracle, Part, View, DETAIL, SLOT_EDITOR,
    SLOT_PAYLOADS, SLOT_ROWS, TABLE,
};
use crate::action::{Action, OastCmd};
use crate::engine::OastHealth;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::shell::context_line::{ContextLine, Crumb, Item};
use crate::shell::lens::{Lens, LensView};
use crate::theme::Theme;
use crate::tools::tab::TabId;
use crate::tools::{border, note_pane_gutters, pane_block, pane_block_marked, RenderCx};

/// Detail stays at least this wide when optional columns are added.
const DETAIL_ROOM: usize = 26;
/// Detail width from which `Note` grows.
const DETAIL_WIDE: usize = 64;

/// A table column (`oracle.md` §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Col {
    /// Arrival number.
    Seq,
    /// Receive time.
    Utc,
    /// DNS / HTTP / SMTP.
    Type,
    /// Payload id tail.
    Payload,
    /// Custom data.
    Custom,
    /// Client address.
    Ip,
    /// Summary line.
    Detail,
    /// The payload's note.
    Note,
}

impl Col {
    fn header(self) -> &'static str {
        match self {
            Col::Seq => "#",
            Col::Utc => "UTC",
            Col::Type => "Type",
            Col::Payload => "Payload",
            Col::Custom => "Custom",
            Col::Ip => "Client IP",
            Col::Detail => "Detail",
            Col::Note => "Note",
        }
    }
}

/// What the columns need to know about the rows.
#[derive(Debug, Clone, Copy, Default)]
pub struct Widths {
    /// Dates are shown (`MM-DD HH:MM:SS`).
    pub dates: bool,
    /// Digits of the largest arrival number.
    pub seq: usize,
    /// Widest client address.
    pub ip: usize,
    /// Widest custom data.
    pub custom: usize,
}

/// The columns shown in `width` cells (prefix included), in display order.
pub fn columns(width: u16, w: Widths) -> Vec<(Col, usize)> {
    let avail = usize::from(width).saturating_sub(2);
    let utc = if w.dates { 14 } else { 8 };
    let mut shown: Vec<(Col, usize)> = vec![
        (Col::Utc, utc),
        (Col::Type, 4),
        (Col::Payload, 9),
        (Col::Detail, 16),
    ];
    let used = |v: &[(Col, usize)]| -> usize {
        v.iter().map(|(_, w)| *w).sum::<usize>() + v.len().saturating_sub(1)
    };
    let optional = [
        (Col::Ip, 15),
        (Col::Custom, 6),
        (Col::Seq, w.seq.clamp(4, 8)),
        (Col::Note, 12),
    ];
    for (col, min) in optional {
        let mut next = shown.clone();
        next.push((col, min));
        // Detail keeps its 16 plus room to read.
        if used(&next) + (DETAIL_ROOM - 16) > avail {
            break;
        }
        shown = next;
    }
    let grow = |shown: &mut Vec<(Col, usize)>, col: Col, cap: usize| {
        let room = avail
            .saturating_sub(used(shown))
            .saturating_sub(DETAIL_ROOM - 16);
        if let Some((_, w)) = shown.iter_mut().find(|(c, _)| *c == col) {
            *w += cap.saturating_sub(*w).min(room);
        }
    };
    grow(&mut shown, Col::Ip, w.ip.clamp(15, 22));
    grow(&mut shown, Col::Custom, w.custom.clamp(6, 16));
    // Leftover to Detail; Note grows once Detail is wide.
    let rest = avail.saturating_sub(used(&shown));
    if let Some((_, d)) = shown.iter_mut().find(|(c, _)| *c == Col::Detail) {
        *d += rest;
    }
    let detail = shown
        .iter()
        .find(|(c, _)| *c == Col::Detail)
        .map_or(0, |(_, w)| *w);
    if detail > DETAIL_WIDE {
        let give = (detail - DETAIL_WIDE).min(12);
        let has_note = shown.iter().any(|(c, _)| *c == Col::Note);
        if has_note {
            for (c, w) in &mut shown {
                match c {
                    Col::Note => *w += give,
                    Col::Detail => *w -= give,
                    _ => {}
                }
            }
        }
    }
    let order = [
        Col::Seq,
        Col::Utc,
        Col::Type,
        Col::Payload,
        Col::Custom,
        Col::Ip,
        Col::Detail,
        Col::Note,
    ];
    order
        .iter()
        .filter_map(|c| shown.iter().find(|(s, _)| s == c).copied())
        .collect()
}

/// Draws the tool into `area`.
pub fn render(
    t: &Oracle,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if t.is_off() {
        render_off(t, index, area, frame, hits, cx);
        return;
    }
    if area.height < 4 {
        return;
    }
    // Lens (U2): the strip's row is the context line (Signals › oracle with
    // Interactions / Payloads as the inner group and the server state as a
    // crumb).
    let mut body = Rect {
        y: area.y + 1,
        height: area.height - 1,
        ..area
    };
    // Below 24 terminal rows the payload bar goes (§2).
    if area.height >= 22 && t.ready() {
        render_payload_bar(t, Rect { height: 1, ..body }, frame, hits, cx);
        body = Rect {
            y: body.y + 1,
            height: body.height - 1,
            ..body
        };
    }
    match t.view {
        View::Interactions => {
            let rects = t
                .interaction_panes
                .rects_in(body, cx.theme.shell.geometry());
            for (i, r) in rects.iter().enumerate() {
                hits.push(
                    *r,
                    HitTarget::Pane {
                        tool: index,
                        pane: i,
                    },
                );
            }
            // Gutters sit above the plain pane border but below the controls
            // a pane draws on that border (the "new ↓" badge), so a click on a
            // control still reaches it.
            note_pane_gutters(hits, index, &t.interaction_panes, body);
            if let Some(r) = rects.get(TABLE) {
                render_table(t, index, *r, frame, hits, cx);
            }
            if let Some(r) = rects.get(DETAIL) {
                render_detail(t, index, *r, frame, hits, cx);
            }
            crate::shell::draw_separators(frame.buffer_mut(), &rects, cx.theme);
        }
        View::Payloads => {
            hits.push(
                body,
                HitTarget::Pane {
                    tool: index,
                    pane: 0,
                },
            );
            render_payloads(t, index, body, frame, hits, cx);
        }
    }
}

fn bold(style: Style) -> Style {
    style.add_modifier(Modifier::BOLD)
}

/// The live label of `action` under `chain`, or `(unbound)`.
fn key(cx: &RenderCx, action: &Action, chain: &[Context]) -> String {
    cx.labels
        .primary_full(action, chain)
        .unwrap_or_else(|| "(unbound)".to_owned())
}

/// The live label that copies a new payload under `chain`: the global
/// copy, or where the editor context shadows it (the read-only detail
/// pane), the insert key, which falls through to a copy there (QA-28).
fn copy_key(cx: &RenderCx, chain: &[Context]) -> String {
    let copy = Action::Oast(OastCmd::CopyPayload);
    let insert = Action::Oast(OastCmd::InsertPayload);
    cx.labels
        .primary_full(&copy, chain)
        .or_else(|| cx.labels.primary_full(&insert, chain))
        .unwrap_or_else(|| "(unbound)".to_owned())
}

/// Centred empty-state lines: a bold headline, muted teaching.
fn empty_state(lines: &[String], area: Rect, frame: &mut Frame, theme: &Theme) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let lines: Vec<Line> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            if i == 0 {
                Line::styled(l.clone(), bold(Style::default().fg(theme.text)))
            } else {
                Line::styled(l.clone(), theme.muted())
            }
        })
        .collect();
    let rows = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    let top = area.height.saturating_sub(rows) / 2;
    let body = Rect {
        y: area.y + top,
        height: area.height - top,
        ..area
    };
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        body,
    );
}

// ---- lens context line ------------------------------------------------------

/// Oracle's lens context line (U2, shell.md L7): Signals › `oracle`, its own
/// views (Interactions, Payloads) as the inner group after `│`, and the
/// server state (the classic strip's right side) as a crumb whose click
/// runs the strip button's action.
pub(super) fn context_line<'a>(t: &'a Oracle, cx: &RenderCx) -> ContextLine<'a> {
    let mut line = ContextLine::lens(Lens::Signals, Some(LensView::Oracle));
    if t.is_off() {
        return line;
    }
    let total = t.table.total().unwrap_or(t.table.rows().len() as u64);
    line.inner = vec![
        Item::view(
            "Interactions",
            t.view == View::Interactions,
            Action::Oast(OastCmd::ShowInteractions),
        )
        .badged(Some(total.to_string())),
        Item::view(
            "Payloads",
            t.view == View::Payloads,
            Action::Oast(OastCmd::ShowPayloads),
        )
        .badged(Some(t.payloads.count_label())),
    ];
    // QA-2758: the header's widest form, with its narrower ones for the
    // line to fall back on before the crumb drops (the server, its health,
    // the insecure markers and the Poll / Retry / Start button, §12.1).
    let text_of =
        |spans: &[Span<'static>]| spans.iter().map(|s| s.content.as_ref()).collect::<String>();
    let mut forms = status_forms(t, cx).into_iter();
    if let Some((spans, button, marked)) = forms.next() {
        let text = text_of(&spans).trim().to_owned();
        if !text.is_empty() {
            // The insecure markers are the only lasting reminder (§12.1):
            // on the context line no form drops them (the view tab goes
            // first, then the whole crumb).
            let mut shorter: Vec<String> = Vec::new();
            for (spans, _, has_markers) in forms {
                let s = text_of(&spans).trim().to_owned();
                if marked && !has_markers {
                    continue;
                }
                if s != text && !s.is_empty() && !shorter.contains(&s) {
                    shorter.push(s);
                }
            }
            line.crumbs.push(Crumb {
                text,
                action: button.map(|(_, a)| a),
            });
            line.crumb_forms = shorter;
        }
    }
    line
}

// ---- strip and server status ------------------------------------------------

/// How much of a header part a narrowing level keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keep {
    /// The long form.
    Full,
    /// The short form (cut server, `[ Poll ]`, `! http`).
    Short,
    /// Markers only: both in one word (`! insecure`).
    Tiny,
    /// The short markers without the space after `!` (`!http !no cert`;
    /// ST0 U4: they give that room before the server or the button go).
    Tight,
    /// [`Keep::Tiny`] tightened (`!insecure`).
    TinyTight,
    /// Dropped.
    Gone,
}

/// A header button: long and short label, its action, whether it is live.
type HeaderButton = (&'static str, &'static str, Action, bool);

/// The state word, its style, the time shown and the button.
type StatusParts = (String, Style, Option<SystemTime>, Option<HeaderButton>);

/// The server status in each of its forms, widest first ([`status_line`]
/// draws the first that fits; the lens context line falls back through
/// them, QA-2758). Empty while Oracle is off.
fn status_forms(t: &Oracle, cx: &RenderCx) -> Vec<StatusForm> {
    let theme = cx.theme;
    let muted = theme.muted();
    let (word, word_style, time, button): StatusParts = match &t.health {
        OastHealth::Off => return Vec::new(),
        OastHealth::Starting => ("… connecting".to_owned(), muted, None, None),
        OastHealth::Ok if t.polling => (
            "✓ polling…".to_owned(),
            Style::default().fg(theme.ok),
            None,
            Some(("[ Poll now ]", "[ Poll ]", Action::OastPollNow, false)),
        ),
        OastHealth::Ok => (
            "✓".to_owned(),
            Style::default().fg(theme.ok),
            t.last_ok,
            Some(("[ Poll now ]", "[ Poll ]", Action::OastPollNow, true)),
        ),
        OastHealth::Unreachable { since, .. } => (
            "✗ unreachable".to_owned(),
            Style::default().fg(theme.warn),
            Some(*since),
            Some((
                "[ Retry now ]",
                "[ Retry ]",
                Action::OastPollNow,
                !t.polling,
            )),
        ),
        OastHealth::Stopped {
            new_client: true, ..
        } => (
            "✗ stopped".to_owned(),
            Style::default().fg(theme.danger),
            None,
            Some((
                "[ Start new client ]",
                "[ New client ]",
                Action::OastNewClient,
                true,
            )),
        ),
        OastHealth::Stopped { reason, .. } => (
            format!("✗ stopped · {}", fit(&clean(reason), 30)),
            Style::default().fg(theme.danger),
            None,
            None,
        ),
    };
    let unreachable = matches!(t.health, OastHealth::Unreachable { .. });
    // (long, short): the short forms keep the warning on narrow terminals
    // after the server name is gone (QA-30).
    let mut markers: Vec<(&str, &str)> = Vec::new();
    if t.setup.plain_http {
        markers.push(("! plain http", "! http"));
    }
    if t.setup.no_cert_check {
        markers.push(("! no cert check", "! no cert"));
    }
    // (utc, time, button, server, markers), widest first. The state glyph
    // and word are never dropped; the markers outlast the server name and
    // the button, as they are the only lasting reminder (§12.1).
    // ST0 (U4): the markers tighten before the server name goes, and the
    // short button (`[ Retry ]`) outlasts the server name; both markers
    // named still outrank the button (`!insecure [ Retry ]` only where
    // `!http !no cert` does not fit).
    let levels: [(bool, bool, Keep, Keep, Keep); 15] = [
        (true, true, Keep::Full, Keep::Full, Keep::Full),
        (false, true, Keep::Full, Keep::Full, Keep::Full),
        (false, false, Keep::Full, Keep::Full, Keep::Full),
        (false, false, Keep::Short, Keep::Full, Keep::Full),
        (false, false, Keep::Short, Keep::Full, Keep::Short),
        (false, false, Keep::Short, Keep::Full, Keep::Tight),
        (false, false, Keep::Short, Keep::Short, Keep::Short),
        (false, false, Keep::Short, Keep::Short, Keep::Tight),
        (false, false, Keep::Short, Keep::Gone, Keep::Short),
        (false, false, Keep::Short, Keep::Gone, Keep::Tight),
        (false, false, Keep::Gone, Keep::Gone, Keep::Short),
        (false, false, Keep::Short, Keep::Gone, Keep::TinyTight),
        (false, false, Keep::Gone, Keep::Gone, Keep::Tiny),
        (false, false, Keep::Short, Keep::Gone, Keep::Gone),
        (false, false, Keep::Gone, Keep::Gone, Keep::Gone),
    ];
    // Both markers in one word, for the narrowest headers.
    let tiny: Vec<(&str, &str)> = if markers.len() > 1 {
        vec![("! insecure", "! insecure")]
    } else {
        markers.clone()
    };
    let server = t.setup.server.clone();
    let mut out = Vec::with_capacity(levels.len());
    for (utc, with_time, button_keep, server_keep, marker_keep) in levels {
        let mut spans: Vec<Span<'static>> = Vec::new();
        if server_keep != Keep::Gone && !server.is_empty() {
            let s = if server_keep == Keep::Short {
                fit_left(&server, 12)
            } else {
                server.clone()
            };
            spans.push(Span::styled(s, muted));
            spans.push(Span::raw(" "));
        }
        if marker_keep != Keep::Gone {
            let set = if matches!(marker_keep, Keep::Tiny | Keep::TinyTight) {
                &tiny
            } else {
                &markers
            };
            for (long, short) in set {
                let m = match marker_keep {
                    Keep::Full => (*long).to_owned(),
                    Keep::Tight | Keep::TinyTight => short.replacen("! ", "!", 1),
                    _ => (*short).to_owned(),
                };
                spans.push(Span::styled(m, Style::default().fg(theme.warn)));
                spans.push(Span::raw(" "));
            }
        }
        spans.push(Span::styled(word.clone(), word_style));
        if let (Some(at), true) = (time, with_time) {
            let clock = text::clock(at);
            let t = match (unreachable, utc) {
                (true, true) => format!(" since {clock} UTC"),
                (true, false) => format!(" since {clock}"),
                (false, true) => format!(" {clock} UTC"),
                (false, false) => format!(" {clock}"),
            };
            let style = if unreachable {
                Style::default().fg(theme.warn)
            } else {
                muted
            };
            spans.push(Span::styled(t, style));
        }
        let mut live = None;
        let shown = button.as_ref().filter(|_| button_keep != Keep::Gone);
        if let Some((long, short_text, action, active)) = shown {
            let b = if button_keep == Keep::Short {
                *short_text
            } else {
                *long
            };
            spans.push(Span::raw(" "));
            let style = if *active {
                bold(Style::default().fg(theme.accent))
            } else {
                muted
            };
            spans.push(Span::styled(b.to_owned(), style));
            if *active {
                live = Some((cells(b), action.clone()));
            }
        }
        out.push((
            spans,
            live,
            marker_keep != Keep::Gone && !markers.is_empty(),
        ));
    }
    out
}

/// One form of the server status: its spans, the live button's width and
/// action, and whether it shows the insecure markers.
type StatusForm = (Vec<Span<'static>>, Option<(usize, Action)>, bool);

// ---- payload bar -------------------------------------------------------------

fn render_payload_bar(t: &Oracle, area: Rect, frame: &mut Frame, hits: &mut HitMap, cx: &RenderCx) {
    let theme = cx.theme;
    let button = "[ Copy new ]";
    let bw = cells(button);
    let width = usize::from(area.width);
    let room = width.saturating_sub(bw + 3);
    let label = "Payload  ";
    let (value, style) = match &t.last_copied {
        Some(p) => (clean(p), bold(Style::default().fg(theme.text))),
        None => {
            let k = copy_key(cx, &t.focus_chain_now());
            (format!("none yet · {k} copies a new one"), theme.muted())
        }
    };
    let mut spans = vec![Span::raw(" ")];
    if cells(label) + cells(&value) <= room {
        spans.push(Span::styled(label, theme.muted()));
        spans.push(Span::styled(value, style));
    } else {
        spans.push(Span::styled(fit_middle(&value, room), style));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
    if width > bw + 1 {
        let x = area.x + area.width - u16::try_from(bw + 1).unwrap_or(0);
        let r = Rect::new(x, area.y, u16::try_from(bw).unwrap_or(0), 1);
        frame.render_widget(
            Paragraph::new(Span::styled(
                button,
                bold(Style::default().fg(theme.accent)),
            )),
            r,
        );
        hits.push(
            r,
            HitTarget::Button(Box::new(Action::Oast(OastCmd::CopyPayload))),
        );
    }
}

impl Oracle {
    /// The focus chain as the keymap sees it now.
    fn focus_chain_now(&self) -> Vec<Context> {
        use crate::tools::ToolView;
        self.focus_chain()
    }
}

// ---- interactions table ------------------------------------------------------

fn table_title(t: &Oracle) -> String {
    match (t.table.matched(), t.table.total()) {
        (Some(m), Some(n)) if t.table.filter().active() => format!("Interactions · {m} of {n}"),
        (_, Some(n)) => format!("Interactions · {n}"),
        _ => "Interactions".to_owned(),
    }
}

fn render_table(
    t: &Oracle,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let focused = cx.show_focus && t.focus() == TABLE;
    let title = table_title(t);
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.height == 0 || inner.width < 4 {
        return;
    }
    render_chips(t, Rect { height: 1, ..inner }, frame, hits, cx);
    let rows_area = Rect {
        y: inner.y + 1,
        height: inner.height.saturating_sub(1),
        ..inner
    };
    let badge = render_badge(t, rect, frame, hits, theme);
    if let OastHealth::Unreachable { error, .. } = &t.health {
        if !t.table.rows().is_empty() {
            let room = usize::from(rect.width).saturating_sub(8 + usize::from(badge));
            let line = Line::styled(
                fit(&format!("! {}", clean(error)), room),
                Style::default().fg(theme.warn),
            );
            border::draw_line(&line, rect, frame.buffer_mut(), theme);
        }
    }
    if t.table.rows().is_empty() {
        let lines = table_empty(t, cx);
        empty_state(&lines, rows_area, frame, theme);
        hits.note(
            index,
            SLOT_ROWS,
            LayoutNote::Area(Rect {
                height: rows_area.height.saturating_sub(1),
                ..rows_area
            }),
        );
        return;
    }
    let now = t.now();
    let rows = t.table.rows();
    let widths = Widths {
        dates: t.table.spans_days(now),
        seq: rows.back().map_or(1, |r| r.seq.0.to_string().len()),
        ip: rows
            .iter()
            .map(|r| r.client_ip.to_string().len())
            .max()
            .unwrap_or(0),
        custom: rows
            .iter()
            .map(|r| r.custom_data.as_deref().map_or(1, |c| cells(&clean(c))))
            .max()
            .unwrap_or(0),
    };
    // A3 (QA-2957): a table that scrolls keeps its last cell for the bar,
    // so a cut summary keeps its `…`.
    let bar = u16::from(rows.len() > usize::from(rows_area.height.saturating_sub(1)));
    let cols = columns(inner.width.saturating_sub(bar), widths);
    // Header.
    let header: String = std::iter::once("  ".to_owned())
        .chain(cols.iter().enumerate().map(|(i, (c, w))| {
            let sep = if i + 1 < cols.len() { " " } else { "" };
            format!("{}{sep}", pad(c.header(), *w, *c == Col::Seq))
        }))
        .collect();
    frame.render_widget(
        Paragraph::new(Span::styled(header, bold(theme.muted()))),
        Rect {
            height: 1,
            ..rows_area
        },
    );
    let list = Rect {
        y: rows_area.y + 1,
        height: rows_area.height.saturating_sub(1),
        ..rows_area
    };
    hits.note(index, SLOT_ROWS, LayoutNote::Area(list));
    let selected = t.table.selected();
    for (n, (i, row)) in rows
        .iter()
        .enumerate()
        .skip(t.table.top())
        .take(usize::from(list.height))
        .enumerate()
    {
        let y = list.y + u16::try_from(n).unwrap_or(0);
        let r = Rect::new(list.x, y, list.width, 1);
        let is_sel = selected == Some(row.seq);
        let line = row_line(t, row, &cols, is_sel, widths.dates, theme);
        let base = if is_sel {
            theme.selected()
        } else {
            Style::default()
        };
        frame.render_widget(Paragraph::new(line).style(base), r);
        hits.push(
            r,
            HitTarget::Row {
                tool: index,
                pane: TABLE,
                row: i as u64,
            },
        );
    }
    // A3: the list's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        list,
        (index, TABLE),
        rows.len() as u64,
        t.table.top() as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

fn row_line(
    t: &Oracle,
    row: &InteractionSummary,
    cols: &[(Col, usize)],
    selected: bool,
    dates: bool,
    theme: &Theme,
) -> Line<'static> {
    let muted_row = !selected && is_ns_minimisation(row);
    let text = Style::default().fg(theme.text);
    let muted = theme.muted();
    let mut spans = vec![if selected {
        // Reverse video in low colour keeps the row one colour (theme.md §5).
        Span::styled("▸ ", bold(theme.tint(Style::default(), theme.accent, true)))
    } else {
        Span::raw("  ")
    }];
    for (i, (c, w)) in cols.iter().enumerate() {
        let (value, style) = match c {
            Col::Seq => (row.seq.0.to_string(), muted),
            Col::Utc => (
                if dates {
                    text::date_clock(row.received_at)
                } else {
                    text::clock(row.received_at)
                },
                text,
            ),
            Col::Type => (row.kind.to_string(), bold(text)),
            Col::Payload => (text::tail(row.payload_id.as_str(), 8), text),
            Col::Custom => match &row.custom_data {
                Some(c) => (clean(c), text),
                None => ("—".to_owned(), muted),
            },
            Col::Ip => (fit_middle(&row.client_ip.to_string(), *w), text),
            Col::Detail => (clean(&row.detail), text),
            Col::Note => (
                t.notes
                    .get(&row.payload_id)
                    .map(|n| clean(n))
                    .unwrap_or_default(),
                muted,
            ),
        };
        let style = if selected {
            Style::default().add_modifier(style.add_modifier)
        } else if muted_row {
            muted
        } else {
            style
        };
        let sep = if i + 1 < cols.len() { " " } else { "" };
        spans.push(Span::styled(
            format!("{}{sep}", pad(&value, *w, *c == Col::Seq)),
            style,
        ));
    }
    Line::from(spans)
}

fn render_chips(t: &Oracle, area: Rect, frame: &mut Frame, hits: &mut HitMap, cx: &RenderCx) {
    let theme = cx.theme;
    let filter = t.table.filter();
    let on = bold(Style::default().fg(theme.key)).add_modifier(Modifier::REVERSED);
    let off = theme.muted();
    let mut x = area.x;
    let end = area.x + area.width;
    let mut chip = |label: String, style: Style, action: Action, gap: u16, frame: &mut Frame| {
        let w = u16::try_from(cells(&label)).unwrap_or(0);
        if x + w > end {
            return;
        }
        let r = Rect::new(x, area.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(label, style)), r);
        hits.push(r, HitTarget::Button(Box::new(action)));
        x += w + gap;
    };
    for (i, kind) in KINDS.iter().enumerate() {
        let label = match kind {
            InteractionKind::Dns => "dns",
            InteractionKind::Http => "http",
            InteractionKind::Smtp => "smtp",
        };
        let style = if filter.has_kind(*kind) { on } else { off };
        let gap = if i + 1 == KINDS.len() { 2 } else { 1 };
        chip(
            label.to_owned(),
            style,
            Action::Oast(OastCmd::FilterKind(*kind)),
            gap,
            frame,
        );
    }
    let (label, style, action) = match &filter.payload {
        Some(p) => (
            format!("payload:{}", text::tail(p.as_str(), 8)),
            on,
            Action::Oast(OastCmd::FilterPayload),
        ),
        None => (
            "payload:all".to_owned(),
            off,
            Action::Oast(OastCmd::ShowPayloads),
        ),
    };
    chip(label, style, action, 2, frame);
    if filter.active() {
        chip(
            "clear".to_owned(),
            theme.key_label(),
            Action::Oast(OastCmd::FilterClear),
            0,
            frame,
        );
    }
}

/// Draws the `N new ↓` badge; returns the cells it takes (0 when hidden).
fn render_badge(
    t: &Oracle,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> u16 {
    let n = t.table.unseen();
    if n == 0 || rect.height < 2 {
        return 0;
    }
    let label = format!(" {n} new ↓ ");
    let w = u16::try_from(cells(&label)).unwrap_or(0);
    if w + 4 > rect.width {
        return 0;
    }
    // Classic: the bottom border; lens (no bottom border): the header rule,
    // left of any control already at its right end.
    let r = {
        match border::rule_slot(rect, frame.buffer_mut(), w) {
            Some(r) => r,
            None => return 0,
        }
    };
    frame.render_widget(Paragraph::new(Span::styled(label, theme.active_tab())), r);
    hits.push(
        r,
        HitTarget::Button(Box::new(Action::Oast(OastCmd::SelectNewest))),
    );
    w + 2
}

/// What the table says when it has no rows (§6).
fn table_empty(t: &Oracle, cx: &RenderCx) -> Vec<String> {
    let chain = t.focus_chain_for(TABLE);
    let copy = copy_key(cx, &chain);
    let insert = key(
        cx,
        &Action::Oast(OastCmd::InsertPayload),
        &[Context::Editor],
    );
    let poll = key(cx, &Action::OastPollNow, &chain);
    let server = if t.setup.server.is_empty() {
        "the server".to_owned()
    } else {
        t.setup.server.clone()
    };
    if let Some(e) = t.table.error() {
        return vec!["Interactions unavailable".to_owned(), fit(&clean(e), 70)];
    }
    match &t.health {
        OastHealth::Starting => vec![
            format!("Connecting to {server}…"),
            "Payloads work once the server answers".to_owned(),
        ],
        OastHealth::Unreachable { error, .. } => {
            // QA-2365: a server that answered is not unreachable; and the
            // reason wraps onto a second line instead of being cut.
            let head = if error.contains("not an interactsh server") {
                "Oracle server answered, but is not an interactsh server"
            } else {
                "Oracle server unreachable"
            };
            let mut lines = vec![head.to_owned()];
            lines.extend(
                crate::ui::word_wrap(&clean(error), 70)
                    .into_iter()
                    .take(2)
                    .map(|l| fit(&l, 70)),
            );
            lines.push(format!("Retrying on its own · {poll} retries now"));
            lines
        }
        OastHealth::Stopped {
            new_client: true, ..
        } => vec![
            "Oracle stopped".to_owned(),
            format!("The saved client does not match {server}"),
            "Start new client (header button or palette) · old payloads stop reporting".to_owned(),
        ],
        OastHealth::Stopped { reason, .. } => vec![
            "Oracle stopped".to_owned(),
            fit(&clean(reason), 70),
            "Details are in the hexe log".to_owned(),
        ],
        _ if t.table.filter().active() && t.table.total().is_some_and(|n| n > 0) => {
            let hidden = t.table.total().unwrap_or(0);
            let clear = key(cx, &Action::Oast(OastCmd::FilterClear), &chain);
            vec![
                "No matching interactions".to_owned(),
                format!("{hidden} hidden by the filter"),
                format!("{clear} clear filters"),
            ]
        }
        _ if t.payloads.loaded && t.payloads.rows.is_empty() => vec![
            "No payloads yet".to_owned(),
            format!("{copy} copies a new payload · {insert} inserts one in an editor"),
            format!("Hits appear here within {} s", t.setup.poll_secs.max(1)),
        ],
        _ => {
            let n = t.payloads.count_label();
            let s = if n == "1" { "" } else { "s" };
            let waiting = match t.last_ok {
                Some(at) => format!("{n} payload{s} waiting · last poll {} UTC", text::clock(at)),
                None => format!("{n} payload{s} waiting"),
            };
            vec![
                "No interactions yet".to_owned(),
                waiting,
                format!("{poll} polls now"),
            ]
        }
    }
}

impl Oracle {
    fn focus_chain_for(&self, pane: usize) -> Vec<Context> {
        use crate::tools::ToolView;
        self.pane_chain(pane)
    }
}

// ---- detail ------------------------------------------------------------------

fn detail_title(t: &Oracle) -> String {
    if let Some(l) = &t.detail.loaded {
        return format!(
            "Interaction #{} · {}",
            l.record.seq.0,
            protocol_word(&l.record.interaction)
        );
    }
    match t
        .detail
        .seq
        .and_then(|s| t.table.rows().iter().find(|r| r.seq == s))
    {
        Some(r) => format!("Interaction #{} · {}", r.seq.0, r.kind),
        None => "Interaction".to_owned(),
    }
}

/// The facts row (§4.1): parts dropped right to left to fit `room`.
fn facts(t: &Oracle, room: usize, theme: &Theme) -> Line<'static> {
    let Some(l) = &t.detail.loaded else {
        return Line::default();
    };
    let i = &l.record.interaction;
    // interactsh reports no port for HTTP and SMTP (0): the address alone.
    let addr = match (i.client_ip, i.client_port) {
        (ip, 0) => ip.to_string(),
        (std::net::IpAddr::V6(ip), port) => format!("[{ip}]:{port}"),
        (std::net::IpAddr::V4(ip), port) => format!("{ip}:{port}"),
    };
    let mut parts: Vec<String> = Vec::new();
    if let Some(d) = &i.dns {
        parts.push(format!("{} ({})", d.qtype, d.qtype.code()));
    }
    if let Some(c) = &i.custom_data {
        parts.push(clean(c));
    }
    if let Some(n) = t.notes.get(&i.payload_id) {
        parts.push(clean(n));
    }
    parts.push(format!("{} UTC", text::clock(l.record.received_at)));
    let skew = l.record.skew_ms() / 1000;
    if skew.abs() > 2 {
        let sign = if skew > 0 { "+" } else { "-" };
        parts.push(format!("server clock {sign}{} s", skew.abs()));
    }
    let muted = theme.muted();
    let value = Style::default().fg(theme.text);
    loop {
        let mut spans = vec![
            Span::styled("from ", muted),
            Span::styled(addr.clone(), value),
        ];
        for p in &parts {
            spans.push(Span::styled(" · ", muted));
            spans.push(Span::styled(p.clone(), value));
        }
        let w: usize = spans.iter().map(|s| cells(&s.content)).sum();
        if w <= room || parts.is_empty() {
            return Line::from(spans);
        }
        parts.pop();
    }
}

fn render_detail(
    t: &Oracle,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let focused = cx.show_focus && t.focus() == DETAIL;
    let title = detail_title(t);
    // The shown editor's caveat, known before the block so the lens rule can
    // mark it while the pane is not focused (shell.md L9).
    let caveat = !t.render.rendering()
        && t.detail.loaded.as_ref().is_some_and(|l| {
            let response = t.detail.part == Some(Part::Response);
            let ed = if response {
                l.response.as_ref()
            } else {
                l.main.as_ref()
            };
            let cut = if response { l.cut.1 } else { l.cut.0 };
            ed.is_some_and(|ed| cut.is_some() || ed.status().hint.is_some())
        });
    let block = pane_block_marked(&title, focused, caveat, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.height == 0 || inner.width < 4 {
        return;
    }
    let pad_x = |r: Rect| Rect {
        x: r.x + 1,
        width: r.width.saturating_sub(1),
        ..r
    };
    let Some(l) = &t.detail.loaded else {
        let lines = match (t.detail.seq, &t.detail.error) {
            (Some(s), Some((e, why))) if *e == s => {
                vec![format!("Cannot show #{}", s.0), fit(&clean(why), 70)]
            }
            (Some(s), _) => vec![format!("Loading #{}…", s.0)],
            (None, _) => vec![
                "No interaction selected".to_owned(),
                "Select one in Interactions".to_owned(),
            ],
        };
        empty_state(&lines, inner, frame, theme);
        return;
    };
    let mut y = inner.y;
    let end = inner.y + inner.height;
    let row = |y: u16| pad_x(Rect::new(inner.x, y, inner.width, 1));
    let room = usize::from(inner.width.saturating_sub(1));
    frame.render_widget(Paragraph::new(facts(t, room, theme)), row(y));
    y += 1;
    let i = &l.record.interaction;
    if inner.height >= 8 && y < end {
        let full = t
            .full
            .get(&i.payload_id)
            .cloned()
            .unwrap_or_else(|| i.payload_id.to_string());
        let line = Line::from(vec![
            Span::styled("payload ", theme.muted()),
            Span::styled(
                fit_middle(&clean(&full), room.saturating_sub(8)),
                Style::default().fg(theme.text),
            ),
        ]);
        frame.render_widget(Paragraph::new(line), row(y));
        y += 1;
    }
    let summary_ns = i.kind == InteractionKind::Dns
        && i.custom_data.is_none()
        && i.dns
            .as_ref()
            .is_some_and(|d| d.qtype == hexe_core::oast::DnsQueryType::Ns);
    if summary_ns && y < end {
        frame.render_widget(
            Paragraph::new(Span::styled(
                fit("Likely a resolver's NS lookup (query minimisation)", room),
                theme.muted(),
            )),
            row(y),
        );
        y += 1;
    }
    if i.kind == InteractionKind::Http && y < end {
        let mut x = inner.x + 1;
        for (part, label, cmd) in [
            (Part::Request, " Request ", OastCmd::ViewPrev),
            (Part::Response, " Response ", OastCmd::ViewNext),
        ] {
            let active = t.detail.part == Some(part);
            let style = if active {
                theme.active_subtab()
            } else {
                theme.muted()
            };
            let w = u16::try_from(cells(label)).unwrap_or(0);
            if x + w > inner.x + inner.width {
                break;
            }
            let r = Rect::new(x, y, w, 1);
            frame.render_widget(Paragraph::new(Span::styled(label, style)), r);
            hits.push(r, HitTarget::Button(Box::new(Action::Oast(cmd))));
            x += w + 1;
        }
        // R2: Raw | Render for the response, after a gap.
        if t.shown_response().is_some() {
            let max_x = inner.x + inner.width;
            crate::render_view::draw::chips(&t.render, x + 2, y, max_x, frame, hits, theme);
        }
        y += 1;
    }
    if y >= end {
        return;
    }
    let body = pad_x(Rect::new(inner.x, y, inner.width, end - y));
    if t.render.rendering() {
        let chain = crate::tools::ToolView::pane_chain(t, DETAIL);
        crate::render_view::draw::body(&t.render, body, &chain, frame, hits, cx, (index, DETAIL));
        crate::render_view::draw::selection_status(&t.render, hits);
        return;
    }
    let response = t.detail.part == Some(Part::Response);
    let editor = if response {
        l.response.as_ref()
    } else {
        l.main.as_ref()
    };
    let Some(ed) = editor else {
        let lines = if response {
            vec!["No response recorded".to_owned()]
        } else {
            vec!["No details recorded for this interaction".to_owned()]
        };
        empty_state(&lines, body, frame, theme);
        return;
    };
    let view = ed.render(body, frame.buffer_mut(), theme, focused);
    if focused {
        if let Some(pos) = view.cursor {
            frame.set_cursor_position(pos);
        }
    }
    hits.note(index, SLOT_EDITOR, LayoutNote::Editor(view));
    let full = if response { l.cut.1 } else { l.cut.0 };
    let caveat = full.map(|n| format!("Showing first 256 KiB of {}", text::fit(&size(n), 12)));
    border::editor_status(
        &ed.status(),
        caveat,
        focused,
        rect,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// `n` bytes as `1.2 MiB`.
fn size(n: usize) -> String {
    const MIB: usize = 1024 * 1024;
    if n >= MIB {
        format!("{:.1} MiB", n as f64 / MIB as f64)
    } else {
        format!("{} KiB", n / 1024)
    }
}

// ---- payloads ------------------------------------------------------------------

fn render_payloads(
    t: &Oracle,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let focused = cx.show_focus;
    let title = if t.payloads.more {
        format!("Payloads · newest {}", t.payloads.rows.len())
    } else {
        format!("Payloads · {}", t.payloads.rows.len())
    };
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if rect.height >= 3 {
        let line = Line::styled(
            "Shift+drag selects text for your terminal's copy",
            theme.muted(),
        );
        border::draw_line(&line, rect, frame.buffer_mut(), theme);
    }
    if inner.height == 0 || inner.width < 4 {
        return;
    }
    let mut y = inner.y;
    if let Some(field) = &t.field {
        let label = match field.kind {
            FieldKind::Custom => "Custom data: ",
            FieldKind::Note(_) => "Note: ",
        };
        crate::line_input::render_row(
            &field.text,
            Span::styled(format!(" {label}"), bold(Style::default().fg(theme.accent))),
            "",
            Rect::new(inner.x, y, inner.width.saturating_sub(1), 1),
            Style::default().fg(theme.text),
            focused,
            theme,
            frame,
        );
        y += 1;
        if !field.valid() && y < inner.y + inner.height {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    format!(" {}", text::CUSTOM_INVALID),
                    Style::default().fg(theme.warn),
                )),
                Rect::new(inner.x, y, inner.width, 1),
            );
            y += 1;
        }
    }
    let end = inner.y + inner.height;
    if y >= end {
        return;
    }
    let area = Rect::new(inner.x, y, inner.width, end - y);
    if t.payloads.rows.is_empty() {
        let chain = t.focus_chain_now();
        let copy = copy_key(cx, &chain);
        let insert = key(
            cx,
            &Action::Oast(OastCmd::InsertPayload),
            &[Context::Editor],
        );
        let lines = match &t.payloads.error {
            Some(e) => vec!["Payloads unavailable".to_owned(), fit(&clean(e), 70)],
            None => vec![
                "No payloads yet".to_owned(),
                format!("{copy} copies one · {insert} inserts one in an editor"),
            ],
        };
        empty_state(&lines, area, frame, theme);
        return;
    }
    let now = t.now();
    let dates = t
        .payloads
        .rows
        .iter()
        .any(|p| !text::same_day(p.record.created, now));
    let utc = if dates { 14 } else { 8 };
    let width = usize::from(area.width).saturating_sub(2);
    let custom = 6usize.max(
        t.payloads
            .rows
            .iter()
            .map(|p| p.record.payload.custom_data().map_or(1, cells))
            .max()
            .unwrap_or(1)
            .min(16),
    );
    let hits_w = 4;
    let mut note = 12;
    let fixed = utc + custom + hits_w + 4;
    let mut payload_w = width.saturating_sub(fixed + note + 1);
    let longest = t
        .payloads
        .rows
        .iter()
        .map(|p| cells(&p.record.payload.to_string()))
        .max()
        .unwrap_or(0);
    if payload_w > longest {
        note += (payload_w - longest).min(12);
        payload_w = width.saturating_sub(fixed + note + 1);
    }
    let show_note = payload_w >= 20;
    if !show_note {
        payload_w = width.saturating_sub(fixed);
    }
    let header = {
        let mut h = format!(
            "  {} {} {} ",
            pad("UTC", utc, false),
            pad("Payload", payload_w, false),
            pad("Custom", custom, false)
        );
        if show_note {
            h.push_str(&pad("Note", note, false));
            h.push(' ');
        }
        h.push_str(&pad("Hits", hits_w, true));
        h
    };
    frame.render_widget(
        Paragraph::new(Span::styled(header, bold(theme.muted()))),
        Rect { height: 1, ..area },
    );
    let list = Rect {
        y: area.y + 1,
        height: area.height.saturating_sub(1),
        ..area
    };
    hits.note(index, SLOT_PAYLOADS, LayoutNote::Area(list));
    let text_style = Style::default().fg(theme.text);
    for (n, (i, p)) in t
        .payloads
        .rows
        .iter()
        .enumerate()
        .skip(t.payloads.top)
        .take(usize::from(list.height))
        .enumerate()
    {
        let y = list.y + u16::try_from(n).unwrap_or(0);
        let r = Rect::new(list.x, y, list.width, 1);
        let sel = i == t.payloads.selected;
        let rec = &p.record;
        let clock = if dates {
            text::date_clock(rec.created)
        } else {
            text::clock(rec.created)
        };
        let custom_text = rec.payload.custom_data().map_or("—".to_owned(), clean);
        let mut spans = vec![
            if sel {
                Span::styled("▸ ", bold(Style::default().fg(theme.accent)))
            } else {
                Span::raw("  ")
            },
            Span::styled(format!("{} ", pad(&clock, utc, false)), text_style),
            Span::styled(
                format!(
                    "{} ",
                    pad(
                        &fit_middle(&rec.payload.to_string(), payload_w),
                        payload_w,
                        false
                    )
                ),
                bold(text_style),
            ),
            Span::styled(
                format!("{} ", pad(&custom_text, custom, false)),
                if rec.payload.custom_data().is_some() {
                    text_style
                } else {
                    theme.muted()
                },
            ),
        ];
        if show_note {
            let note_text = rec.note.as_deref().map(clean).unwrap_or_default();
            spans.push(Span::styled(
                format!("{} ", pad(&note_text, note, false)),
                theme.muted(),
            ));
        }
        let hits_text = if p.hits == 0 {
            "—".to_owned()
        } else {
            p.hits.to_string()
        };
        spans.push(Span::styled(pad(&hits_text, hits_w, true), text_style));
        let base = if sel {
            theme.selected()
        } else {
            Style::default()
        };
        let spans: Vec<Span> = if sel {
            spans
                .into_iter()
                .map(|s| {
                    let m = s.style.add_modifier;
                    Span::styled(s.content, Style::default().add_modifier(m))
                })
                .collect()
        } else {
            spans
        };
        frame.render_widget(Paragraph::new(Line::from(spans)).style(base), r);
        hits.push(
            r,
            HitTarget::Row {
                tool: index,
                pane: 0,
                row: i as u64,
            },
        );
    }
}

// ---- off ----------------------------------------------------------------------

fn render_off(
    t: &Oracle,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let block = pane_block("Oracle", cx.show_focus, theme);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    hits.push(
        area,
        HitTarget::Pane {
            tool: index,
            pane: 0,
        },
    );
    let muted = theme.muted();
    let head = bold(Style::default().fg(theme.text));
    let snippet = Style::default().fg(theme.text);
    // Prose is word-wrapped to the pane (never cut mid-word, §16 #5).
    let wrap_w = inner.width.max(1);
    let prose = |lines: &mut Vec<(String, Style)>, s: &str, style: Style| {
        for l in crate::ui::word_wrap(s, wrap_w) {
            lines.push((l, style));
        }
    };
    let mut lines: Vec<(String, Style)> = Vec::new();
    prose(&mut lines, "Oracle is off", head);
    if t.declined {
        prose(&mut lines, "Turned off for this session", muted);
    }
    lines.push((String::new(), muted));
    prose(
        &mut lines,
        "Payloads that report DNS, HTTP and SMTP callbacks from targets",
        muted,
    );
    prose(
        &mut lines,
        &format!(
            "Turn it on in Settings › Oracle, or in {}/config.toml, then restart hexe:",
            cx.values.config_dir
        ),
        muted,
    );
    let snippet_lines = [
        "",
        "  [oracle]",
        "  backend = \"interactsh\"",
        "  server_url = \"https://your-server.example\"",
        "",
    ];
    let tail_long = [
        "Public interactsh servers (oast.fun, oast.pro) are run by a third party",
        "who sees every hit. Self-host interactsh-server for sensitive work.",
        "Details: docs/CONFIG.md, section [oracle]",
    ];
    let tail_short = ["Public servers see every hit · see docs/CONFIG.md"];
    let room = usize::from(inner.height);
    let base = lines.len() + snippet_lines.len();
    // The long privacy lines only when they fit unwrapped; else the
    // one-line form (§6.1 at 60×16).
    let long_fits = tail_long
        .iter()
        .all(|l| cells(l) <= usize::from(inner.width));
    let tail: &[&str] = if long_fits && base + tail_long.len() <= room {
        &tail_long
    } else {
        &tail_short
    };
    // The snippet is kept whole or not at all.
    let with_snippet = base + tail.len().min(1) <= room;
    if with_snippet {
        for s in snippet_lines {
            lines.push((s.to_owned(), snippet));
        }
    }
    let mut tail_lines = Vec::new();
    for l in tail {
        prose(&mut tail_lines, l, muted);
    }
    for l in tail_lines {
        if lines.len() >= room {
            break;
        }
        lines.push(l);
    }
    lines.truncate(room);
    // The snippet is aligned as a block, the prose centred.
    let width = lines.iter().map(|(l, _)| cells(l)).max().unwrap_or(0);
    let w = u16::try_from(width).unwrap_or(0).min(inner.width);
    let x = inner.x + inner.width.saturating_sub(w) / 2;
    let rows = u16::try_from(lines.len()).unwrap_or(0);
    let top = inner.height.saturating_sub(rows) / 2;
    let text: Vec<Line> = lines
        .into_iter()
        .map(|(l, s)| Line::styled(fit(&l, usize::from(w)), s))
        .collect();
    frame.render_widget(
        Paragraph::new(text),
        Rect::new(x, inner.y + top, w, inner.height - top),
    );
}
