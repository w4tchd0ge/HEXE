//! Drawing Scry: the unified pane of a [`DiffView`] (shared with the
//! Scry tab) and the overlay (part tabs, mode and layout chips, the
//! difference stepper, the comparison, a key line). Pure: reads state,
//! writes the frame and hit regions, and notes the editors' geometry under
//! [`SCRY_NOTE`] (handed back through [`Scry::on_layout`]).

use hexe_core::compare::{Mode, Side};
use hexe_core::http::display::{DisplayOptions, Glyphs};
use hexe_core::http::Span as ByteSpan;
use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;

use super::unified::RowKind;
use super::view::{DiffLayout, DiffView};
use super::{
    BodyView, ScryOverlay, ScryOverlayCmd, ScryPart, ScryState, SCRY_NOTE, SLOT_UNIFIED, WIDE,
};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::label::Labeler;
use crate::keymap::Context;
use crate::theme::Theme;
use crate::tools::pane_block;
use crate::tools::transmuter::size_label;
use crate::ui::escape::escaped_text;
use crate::ui::{ellipsize, width};

/// Draws the unified rows of `v` into `area` from its scroll position.
/// Long rows soft-wrap: continuation lines keep the `-` / `+` / space
/// sign (no line numbers) and the marks carry across; a row longer than
/// [`MAX_WRAP`](super::unified::MAX_WRAP) lines is cut with `›` (in the
/// warn style when a difference lies past the cut).
pub fn render_unified(v: &DiffView, area: Rect, buf: &mut Buffer, theme: &Theme) {
    if area.width < 8 || area.height == 0 {
        return;
    }
    let u = v.unified();
    if u.rows.is_empty() && u.truncated == 0 {
        let msg = if v.result.is_identical() {
            "Identical · the same bytes on both sides"
        } else {
            "No lines to show"
        };
        buf.set_stringn(
            area.x,
            area.y,
            ellipsize(msg, area.width),
            usize::from(area.width),
            theme.muted(),
        );
        return;
    }
    let w = u.num_width.max(1);
    let cols = v.unified_cols(area.width);
    let text = Style::default().fg(theme.text);
    let esc = text.fg(theme.escape);
    let end = area.x + area.width;
    let bottom = area.y + area.height;
    let top = v.top();
    let (mut index, mut sub) = (top.row, top.sub);
    let mut y = area.y;
    while y < bottom {
        let Some(row) = u.rows.get(index) else {
            if index == u.rows.len() && u.truncated > 0 {
                let note = format!("… {} more lines not shown (row limit)", u.truncated);
                buf.set_stringn(
                    area.x,
                    y,
                    ellipsize(&note, area.width),
                    usize::from(area.width),
                    theme.muted(),
                );
            }
            break;
        };
        let Some(wrapped) = v.wrapped(index, cols) else {
            break;
        };
        let last = wrapped.segments.len().saturating_sub(1);
        let sign = row.kind.sign();
        let gutter_style = match row.kind {
            RowKind::Removed => Style::default().fg(theme.danger),
            RowKind::Added => Style::default().fg(theme.ok),
            RowKind::Context | RowKind::Fold => theme.muted(),
        };
        let src = v.bytes(row.side);
        for (k, seg) in wrapped.segments.iter().enumerate().skip(sub.min(last)) {
            if y >= bottom {
                break;
            }
            // Continuation lines keep the sign, not the numbers.
            let num = |n: Option<usize>| match n {
                Some(n) if k == 0 => format!("{n:>w$}"),
                _ => " ".repeat(w),
            };
            let gutter = format!("{} {} {sign} ", num(row.left_no), num(row.right_no));
            let gw = width(&gutter).min(area.width);
            buf.set_stringn(area.x, y, &gutter, usize::from(gw), gutter_style);
            let mut x = area.x + gw;
            if row.kind == RowKind::Fold {
                let s = if row.hidden == 1 {
                    "1 unchanged line".to_owned()
                } else {
                    format!("{} unchanged lines", row.hidden)
                };
                let room = end.saturating_sub(x);
                buf.set_stringn(x, y, ellipsize(&s, room), usize::from(room), theme.muted());
                y += 1;
                continue;
            }
            let span = ByteSpan::new(seg.range.start, seg.range.end);
            let mut cut = wrapped.cut && k == last;
            for g in Glyphs::new(src, span, seg.col, DisplayOptions::default()) {
                let gw = u16::try_from(g.width).unwrap_or(u16::MAX);
                // Keep the last cell for `›` when the row is cut here.
                let limit = if cut { end.saturating_sub(1) } else { end };
                if x.saturating_add(gw) > limit {
                    cut = true;
                    break;
                }
                let base = if g.kind.is_escape() { esc } else { text };
                let style = row
                    .marks
                    .iter()
                    .find(|m| m.range.contains(&g.span.start))
                    .map_or(base, |m| {
                        theme.diff_mark(m.kind, v.current == Some(m.hunk), base)
                    });
                buf.set_stringn(x, y, g.text().to_string(), usize::from(gw), style);
                x += gw;
            }
            if cut {
                // A difference past the cut is not drawn: say so.
                let hidden = row.marks.iter().any(|m| m.range.end > seg.range.end);
                let style = if hidden {
                    Style::default().fg(theme.warn).add_modifier(Modifier::BOLD)
                } else {
                    theme.muted()
                };
                buf.set_stringn(end.saturating_sub(1), y, "›", 1, style);
            } else if k == last && row.no_newline && row.kind != RowKind::Context {
                let note = " (no newline at end)";
                let room = end.saturating_sub(x);
                buf.set_stringn(
                    x,
                    y,
                    ellipsize(note, room),
                    usize::from(room),
                    theme.muted(),
                );
            }
            y += 1;
        }
        index += 1;
        sub = 0;
    }
}

/// The overlay's box in `area`: about 90 % × 85 %, centred; the whole
/// screen below [`WIDE`] columns.
pub fn overlay_rect(area: Rect) -> Rect {
    if area.width < WIDE {
        return area;
    }
    let w = (area.width.saturating_mul(9) / 10).max(40).min(area.width);
    let h = (area.height.saturating_mul(85) / 100)
        .max(10)
        .min(area.height);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

/// One clickable (or not) piece of the controls row.
struct Seg {
    text: String,
    style: Style,
    action: Option<Action>,
}

impl Seg {
    fn new(text: impl Into<String>, style: Style, action: Option<Action>) -> Self {
        Self {
            text: text.into(),
            style,
            action,
        }
    }
}

/// The controls row's groups, left to right, each with its priority (0
/// first): when the row is short, whole groups are left out from the
/// lowest priority up (the stepper outranks `→ Scry tab`).
fn control_groups(s: &ScryOverlay, theme: &Theme) -> Vec<(u8, Vec<Seg>)> {
    let button = Style::default().fg(theme.text).add_modifier(Modifier::BOLD);
    let active = theme.selected().add_modifier(Modifier::BOLD);
    let mut groups = Vec::new();
    // Request | Response: a part a side lacks stays, muted.
    let parts = [ScryPart::Request, ScryPart::Response].map(|p| {
        let [a, b] = s.has_part(p);
        let style = if p == s.part() {
            active
        } else if a && b {
            button
        } else {
            theme.muted()
        };
        Seg::new(
            format!(" {} ", p.label()),
            style,
            (p != s.part()).then_some(Action::ScryOverlay(ScryOverlayCmd::ShowPart(p))),
        )
    });
    groups.push((0, parts.into_iter().collect()));
    let mode = [Mode::Words, Mode::Bytes].map(|m| {
        Seg::new(
            format!(" {} ", m.label()),
            if s.mode() == m { active } else { button },
            (s.mode() != m).then_some(Action::ScryOverlay(ScryOverlayCmd::Mode)),
        )
    });
    groups.push((3, mode.into_iter().collect()));
    // Decoded | raw (QA-2420): only when a response body has a coding.
    let decoded = match s.body_view() {
        BodyView::Plain => None,
        BodyView::Decoded => Some(true),
        BodyView::Raw | BodyView::RawFallback(_) => Some(false),
    };
    if let Some(decoded) = decoded {
        let seg = |label: &str, on: bool| {
            Seg::new(
                format!(" {label} "),
                if on { active } else { button },
                (!on).then_some(Action::ScryOverlay(ScryOverlayCmd::Decoded)),
            )
        };
        groups.push((3, vec![seg("decoded", decoded), seg("raw", !decoded)]));
    }
    let layout = [DiffLayout::SideBySide, DiffLayout::Unified].map(|l| {
        Seg::new(
            format!(" {} ", l.label()),
            if s.layout() == l { active } else { button },
            (s.layout() != l).then_some(Action::ScryOverlay(ScryOverlayCmd::Layout)),
        )
    });
    groups.push((2, layout.into_iter().collect()));
    if let Some(v) = s.view() {
        let n = v.result.hunks.len();
        if n > 0 {
            let at = v.current.map_or(0, |i| i + 1);
            groups.push((
                1,
                vec![
                    Seg::new(
                        " ◂ ",
                        button,
                        Some(Action::ScryOverlay(ScryOverlayCmd::PrevDiff)),
                    ),
                    Seg::new(format!("{at}/{n}"), Style::default().fg(theme.text), None),
                    Seg::new(
                        " ▸ ",
                        button,
                        Some(Action::ScryOverlay(ScryOverlayCmd::NextDiff)),
                    ),
                ],
            ));
        }
    }
    groups.push((
        4,
        vec![Seg::new(
            " → Scry tab ",
            button,
            Some(Action::ScryOverlay(ScryOverlayCmd::ToTab)),
        )],
    ));
    groups
}

/// Which groups of `widths` (`(priority, cells)`, 2 cells apart) fit in
/// `room` cells: the lowest priorities are dropped first.
pub(crate) fn fitting_groups(widths: &[(u8, u16)], room: u16) -> Vec<bool> {
    let mut keep = vec![true; widths.len()];
    let total = |keep: &[bool]| -> u32 {
        let shown: Vec<u32> = widths
            .iter()
            .zip(keep)
            .filter(|(_, k)| **k)
            .map(|((_, w), _)| u32::from(*w))
            .collect();
        let gaps = u32::try_from(shown.len().saturating_sub(1)).unwrap_or(u32::MAX);
        shown.iter().sum::<u32>() + 2 * gaps
    };
    let mut order: Vec<usize> = (0..widths.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(widths.get(i).map_or(0, |w| w.0)));
    for i in order {
        if total(&keep) <= u32::from(room) {
            break;
        }
        if let Some(k) = keep.get_mut(i) {
            *k = false;
        }
    }
    keep
}

/// Draws the controls into the one-row `row`.
fn render_controls(
    s: &ScryOverlay,
    row: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let mut x = row.x;
    let groups = control_groups(s, theme);
    let widths: Vec<(u8, u16)> = groups
        .iter()
        .map(|(p, g)| (*p, g.iter().map(|g| width(&g.text)).sum()))
        .collect();
    let keep = fitting_groups(&widths, row.width);
    for ((_, group), keep) in groups.into_iter().zip(keep) {
        if !keep {
            continue;
        }
        for seg in group {
            let w = width(&seg.text);
            let r = Rect::new(x, row.y, w, 1);
            frame.render_widget(Paragraph::new(Span::styled(seg.text, seg.style)), r);
            if let Some(a) = seg.action {
                hits.push(r, HitTarget::Button(Box::new(a)));
            }
            x = x.saturating_add(w);
        }
        x = x.saturating_add(2);
    }
}

/// The summary line: counts (or the state), sizes and notes.
fn summary(s: &ScryOverlay) -> String {
    let mut parts = Vec::new();
    match s.state() {
        ScryState::Ready(v) => parts.push(v.summary()),
        ScryState::Comparing { .. } => parts.push("comparing…".to_owned()),
        ScryState::Failed(_) | ScryState::LoadFailed { .. } => {
            parts.push("not compared".to_owned());
        }
        ScryState::Loading => parts.push("loading…".to_owned()),
        ScryState::TooLarge { .. } => parts.push("too large to compare".to_owned()),
        ScryState::Missing { .. } => parts.push(format!("no {} to compare", s.part().noun())),
    }
    // Before the sizes (raw sizes; they are cut first on a short line).
    match s.body_view() {
        BodyView::Plain => {}
        BodyView::Decoded => parts.push("decoded body".to_owned()),
        BodyView::Raw => parts.push("raw body".to_owned()),
        BodyView::RawFallback(why) => parts.push(format!("raw body — {why}")),
    }
    let sizes: Vec<String> = [("A", &s.a), ("B", &s.b)]
        .iter()
        .filter_map(|(n, item)| {
            item.part(s.part())
                .map(|m| format!("{n} {}", size_label(m.len())))
        })
        .collect();
    if !sizes.is_empty() {
        parts.push(sizes.join(" · "));
    }
    if s.binary() {
        parts.push(if s.mode() == Mode::Bytes {
            "binary — showing byte diff".to_owned()
        } else {
            "binary content".to_owned()
        });
    }
    parts.join("  ·  ")
}

/// ` {key} close · {key} next · …` from the live `[scry_overlay]` keys, in
/// priority order; whole entries are dropped from the low-priority end so
/// the line fits `cells` (never cut mid-entry). `decodable`: a response
/// body has a coding, so `decoded/raw` is offered.
pub(crate) fn key_line(labels: &Labeler, cells: u16, decodable: bool) -> String {
    let chain = [Context::ScryOverlay];
    let entries: Vec<String> = [
        (Action::Cancel, "close"),
        (Action::ScryOverlay(ScryOverlayCmd::NextDiff), "next"),
        (Action::ScryOverlay(ScryOverlayCmd::PrevDiff), "prev"),
        (Action::ScryOverlay(ScryOverlayCmd::Part), "req/resp"),
        (Action::ScryOverlay(ScryOverlayCmd::Layout), "layout"),
        (Action::ScryOverlay(ScryOverlayCmd::Mode), "words/bytes"),
        (Action::ScryOverlay(ScryOverlayCmd::Decoded), "decoded/raw"),
        (Action::ScryOverlay(ScryOverlayCmd::ToTab), "to Scry tab"),
    ]
    .iter()
    .filter(|(a, _)| decodable || *a != Action::ScryOverlay(ScryOverlayCmd::Decoded))
    .filter_map(|(a, verb)| {
        labels
            .primary_compact(a, &chain)
            .map(|k| format!("{k} {verb}"))
    })
    .collect();
    let mut line = String::new();
    for e in entries {
        let next = if line.is_empty() {
            format!(" {e}")
        } else {
            format!("{line} · {e}")
        };
        if width(&next) > cells {
            break;
        }
        line = next;
    }
    line
}

/// Centred lines: a bold headline, then muted ones.
fn teach(lines: &[String], area: Rect, frame: &mut Frame, theme: &Theme) {
    let text: Vec<Line> = lines
        .iter()
        .enumerate()
        .map(|(n, l)| {
            let style = if n == 0 {
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
            } else {
                theme.muted()
            };
            Line::styled(escaped_text(l), style)
        })
        .collect();
    let rows = u16::try_from(text.len()).unwrap_or(u16::MAX);
    let top = area.height.saturating_sub(rows) / 2;
    let body = Rect {
        y: area.y.saturating_add(top),
        height: area.height.saturating_sub(top),
        ..area
    };
    frame.render_widget(
        Paragraph::new(text)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        body,
    );
}

/// `9.0 MiB`.
fn mib(len: usize) -> String {
    #[allow(clippy::cast_precision_loss)] // a size label
    let m = len as f64 / (1024.0 * 1024.0);
    format!("{m:.1} MiB")
}

/// The lines for a state with nothing to draw yet.
fn state_lines(s: &ScryOverlay) -> Vec<String> {
    let side = |a: bool| if a { "A" } else { "B" };
    match s.state() {
        ScryState::Missing { a, b } => {
            let noun = s.part().noun();
            let head = match (a, b) {
                (true, true) => format!("No {noun} on either side"),
                (true, false) => format!("No {noun} on side A"),
                _ => format!("No {noun} on side B"),
            };
            let other = s.part().other();
            let [oa, ob] = s.has_part(other);
            let mut v = vec![head];
            if oa && ob {
                v.push(format!("The switch above shows the {}", other.noun()));
            }
            v
        }
        ScryState::TooLarge { side: which, len } => vec![
            format!("Too large to compare ({})", mib(*len)),
            format!(
                "Item {} is over the {} limit",
                side(*which == Side::Left),
                mib(hexe_core::compare::MAX_INPUT)
            ),
        ],
        ScryState::Comparing { job, .. } => vec![
            "Comparing…".to_owned(),
            format!(
                "{} and {} · {}",
                size_label(job.left.len()),
                size_label(job.right.len()),
                job.mode.label()
            ),
        ],
        ScryState::Failed(reason) => vec!["Not compared".to_owned(), reason.clone()],
        ScryState::Loading => {
            let state = |item: &super::ScryItem, loading: bool| {
                if loading {
                    format!("{} · loading…", item.label)
                } else {
                    format!("{} · loaded", item.label)
                }
            };
            let [a, b] = s.loading_sides();
            vec![
                "Loading from history…".to_owned(),
                format!("A: {}", state(&s.a, a)),
                format!("B: {}", state(&s.b, b)),
            ]
        }
        ScryState::LoadFailed { a, b } => {
            let head = match (a, b) {
                (Some(_), Some(_)) => "Could not load A or B",
                (Some(_), None) => "Could not load A",
                _ => "Could not load B",
            };
            let mut v = vec![head.to_owned()];
            for (name, why) in [("A", a), ("B", b)] {
                if let Some(why) = why {
                    v.push(format!("{name}: {why}"));
                }
            }
            v
        }
        ScryState::Ready(_) => Vec::new(),
    }
}

/// The comparison body.
fn render_body(s: &ScryOverlay, body: Rect, frame: &mut Frame, hits: &mut HitMap, theme: &Theme) {
    let Some(v) = s.view() else {
        teach(&state_lines(s), body, frame, theme);
        return;
    };
    if v.result.is_identical() {
        // Nothing to step through: say so, centred, with the sizes (like
        // the too-large state).
        let size = |side: usize| v.editor(side).map_or(0, |e| e.message().len());
        let lines = [
            format!("Identical {}s", s.part().noun()),
            format!(
                "A {} · B {} · {}",
                size_label(size(0)),
                size_label(size(1)),
                s.mode().label()
            ),
        ];
        teach(&lines, body, frame, theme);
        return;
    }
    match v.layout() {
        DiffLayout::Unified => {
            let title = format!("Unified · {} · - A  + B", s.part().label());
            let block = pane_block(&title, false, theme);
            let inner = block.inner(body);
            frame.render_widget(block, body);
            hits.note(SCRY_NOTE, SLOT_UNIFIED, LayoutNote::Area(inner));
            render_unified(v, inner, frame.buffer_mut(), theme);
        }
        DiffLayout::SideBySide => {
            let left = body.width / 2;
            let halves = [
                Rect {
                    width: left,
                    ..body
                },
                Rect {
                    x: body.x + left,
                    width: body.width - left,
                    ..body
                },
            ];
            for (side, rect) in halves.into_iter().enumerate() {
                let (name, item) = if side == 0 { ("A", &s.a) } else { ("B", &s.b) };
                let len = v.editor(side).map_or(0, |e| e.message().len());
                let title = pane_title(
                    name,
                    &escaped_text(&item.label),
                    &size_label(len),
                    rect.width.saturating_sub(6),
                );
                let block = pane_block(&title, false, theme);
                let inner = block.inner(rect);
                frame.render_widget(block, rect);
                if inner.width < 2 || inner.height == 0 {
                    continue;
                }
                if let Some(ed) = v.editor(side) {
                    let view = ed.render(inner, frame.buffer_mut(), theme, false);
                    // QA-2955: the editor's bar lies in no pane, so it is
                    // recorded here as a part of the overlay.
                    if let Some(b) = view.vbar {
                        let bar = crate::hit::ScrollBar {
                            owner: crate::hit::ScrollOwner::Overlay {
                                part: super::BAR_PART + side,
                            },
                            ..b.model()
                        };
                        hits.push(b.track, HitTarget::ScrollBar(Box::new(bar)));
                    }
                    hits.note(SCRY_NOTE, side, LayoutNote::Editor(view));
                }
            }
        }
    }
}

/// A side-by-side pane title `A · <label> · <size>` in `cells`: the label
/// is cut first, then dropped (`A · <size>`); the size stays.
fn pane_title(name: &str, label: &str, size: &str, cells: u16) -> String {
    let full = format!("{name} · {label} · {size}");
    if width(&full) <= cells {
        return full;
    }
    let short = format!("{name} · {size}");
    let room = cells.saturating_sub(width(&short) + width(" · "));
    if room >= 6 {
        return format!("{name} · {} · {size}", ellipsize(label, room));
    }
    ellipsize(&short, cells)
}

/// The overlay title: `Scry · A: <label>  ↔  B: <label>`, the two labels
/// cut evenly to fit `cells`.
fn title(s: &ScryOverlay, cells: u16) -> String {
    let full = escaped_text(&s.title());
    if width(&full) <= cells {
        return full;
    }
    let fixed = width("Scry · A:   ↔  B: ");
    let each = cells.saturating_sub(fixed) / 2;
    format!(
        "Scry · A: {}  ↔  B: {}",
        ellipsize(&escaped_text(&s.a.label), each),
        ellipsize(&escaped_text(&s.b.label), each)
    )
}

/// Draws the overlay over `area` (the whole screen).
pub fn render(
    s: &ScryOverlay,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
    labels: &Labeler,
) {
    // Dim what is underneath and keep clicks from reaching it.
    frame
        .buffer_mut()
        .set_style(area, Style::default().fg(theme.border));
    hits.push(area, HitTarget::Backdrop);
    crate::shell::top_panel::repaint_edges(hits, frame.buffer_mut(), theme);
    // Below the top bar's panel, unless it takes the whole screen.
    let rect = if area.width < WIDE {
        overlay_rect(area)
    } else {
        overlay_rect(crate::shell::top_panel::overlay_area(area))
    };
    hits.note(SCRY_NOTE, usize::MAX, LayoutNote::Area(rect));
    frame.render_widget(Clear, rect);
    let t = title(s, rect.width.saturating_sub(4));
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .title(Span::styled(format!(" {t} "), theme.accented()))
        .style(Style::default().bg(theme.surface).fg(theme.text));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    if inner.height < 4 || inner.width < 20 {
        return;
    }
    let row = |dy: u16| Rect::new(inner.x, inner.y + dy, inner.width, 1);
    render_controls(s, row(0), frame, hits, theme);
    // One cell in, level with the control labels.
    let sum = ellipsize(&format!(" {}", summary(s)), inner.width);
    frame.render_widget(Paragraph::new(Span::styled(sum, theme.muted())), row(1));
    let decodable = *s.body_view() != BodyView::Plain;
    let keys = key_line(labels, inner.width, decodable);
    let footer = row(inner.height - 1);
    frame.render_widget(Paragraph::new(Span::styled(keys, theme.muted())), footer);
    let body = Rect {
        y: inner.y + 2,
        height: inner.height.saturating_sub(3),
        ..inner
    };
    render_body(s, body, frame, hits, theme);
}
