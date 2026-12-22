//! Drawing the Oracle tool (`oracle.md` §2–§6). Pure: reads
//! the tool, writes the frame and the hit map (strip labels, header
//! buttons, chips, rows, the badge, view chips, layout feedback).

use std::time::SystemTime;

use hexe_core::oast::InteractionKind;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use super::text::{self, cells, clean, fit, fit_left, fit_middle, pad};
use super::{Oracle, Part, View, DETAIL, SLOT_EDITOR, SLOT_PAYLOADS, SLOT_ROWS, TABLE};
use crate::action::{Action, OastCmd};
use crate::engine::OastHealth;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::shell::context_line::{ContextLine, Crumb, Item};
use crate::shell::lens::{Lens, LensView};
use crate::theme::Theme;
use crate::tools::lens_tree::Nodes;
use crate::tools::tab::TabId;
use crate::tools::{border, note_pane_gutters, pane_block, pane_block_marked, RenderCx};
use crate::tree::Node as TreeNode;
use crate::ui::roles::message;
use crate::ui::roles::Part as NodePart;
use hexe_core::tree::{NodeSpec, NodeState, Role, TreeText};

use super::tree::{Ids, Layout, Windows};

/// Detail stays at least this wide when optional columns are added.
const DETAIL_ROOM: usize = 26;
/// Detail width from which `Note` grows.
const DETAIL_WIDE: usize = 64;

/// A table column (`oracle.md` §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    /// The sortable columns (roles-tables). `Note` is display-only: it
    /// belongs to the payload, not the interaction row.
    pub(super) const SORTABLE: [Col; 7] = [
        Col::Seq,
        Col::Utc,
        Col::Type,
        Col::Payload,
        Col::Custom,
        Col::Ip,
        Col::Detail,
    ];

    pub(super) fn header(self) -> &'static str {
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

/// The interactions table's geometry in its pane `rect`: the columns,
/// the window of rows drawn (first, how many) and the widths' inputs.
fn table_geometry(
    t: &Oracle,
    rect: Rect,
    theme: &Theme,
) -> (Vec<(Col, usize)>, (usize, usize), Widths) {
    let inner = pane_block("", false, theme).inner(rect);
    let rows_h = inner.height.saturating_sub(1);
    let rows = t.table.rows();
    let widths = Widths {
        dates: t.table.spans_days(t.now()),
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
    let bar = u16::from(rows.len() > usize::from(rows_h.saturating_sub(1)));
    let cols = columns(inner.width.saturating_sub(bar), widths);
    (
        cols,
        (t.table.top(), usize::from(rows_h.saturating_sub(1))),
        widths,
    )
}

/// The payloads table's geometry in its pane `rect`: where its header
/// and rows go (under the field), the column widths and the window.
struct PayloadGeo {
    /// The header and rows (under the field and its problem line).
    area: Rect,
    utc: usize,
    payload: usize,
    custom: usize,
    note: usize,
    show_note: bool,
}

fn payload_geometry(t: &Oracle, rect: Rect, theme: &Theme) -> PayloadGeo {
    let inner = pane_block("", false, theme).inner(rect);
    let mut y = inner.y;
    if let Some(field) = &t.field {
        y += 1;
        if !field.valid() && y < inner.y + inner.height {
            y += 1;
        }
    }
    let end = inner.y + inner.height;
    let area = Rect::new(inner.x, y.min(end), inner.width, end.saturating_sub(y));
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
    PayloadGeo {
        area,
        utc,
        payload: payload_w,
        custom,
        note,
        show_note,
    }
}

/// The frame's tree ([`super::tree::build`]) for what this frame lays out.
fn frame_nodes(t: &Oracle, w: Windows, layout: &Layout, show_focus: bool) -> Nodes {
    let built = super::tree::build(t, w, layout, show_focus);
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(built.spec);
    Nodes::new(root, built.resolve)
}

/// A node's drawn title: its value, else its label.
fn title_of(nodes: &Nodes, id: hexe_core::tree::NodeId, fallback: &str) -> String {
    nodes.tree().get(id).map_or_else(
        || fallback.to_owned(),
        |n| {
            n.value
                .as_ref()
                .map_or_else(|| n.label.text.clone(), |v| v.text.clone())
        },
    )
}

/// Draws the tool into `area` from its frame tree.
pub fn render(
    t: &Oracle,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if t.is_off() {
        let layout = Layout {
            laid: true,
            ..Layout::default()
        };
        let nodes = frame_nodes(t, Windows::default(), &layout, cx.show_focus);
        render_off(t, &nodes, index, area, frame, hits, cx);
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
    let bar = area.height >= 22 && t.ready();
    let bar_rect = Rect { height: 1, ..body };
    if bar {
        body = Rect {
            y: body.y + 1,
            height: body.height - 1,
            ..body
        };
    }
    let theme = cx.theme;
    match t.view {
        View::Interactions => {
            let rects = t
                .interaction_panes
                .rects_in(body, cx.theme.shell.geometry());
            let geo = rects.get(TABLE).map(|r| table_geometry(t, *r, theme));
            let layout = Layout {
                laid: true,
                bar,
                cols: Some(
                    geo.as_ref()
                        .map_or_else(Vec::new, |g| g.0.iter().map(|(c, _)| *c).collect()),
                ),
                note: false,
            };
            let w = Windows {
                interactions: geo.as_ref().map_or((0, 0), |g| g.1),
                payloads: (0, 0),
            };
            let nodes = frame_nodes(t, w, &layout, cx.show_focus);
            if bar {
                render_payload_bar(t, &nodes, bar_rect, frame, hits, cx);
            }
            let panes = [Ids::interactions(), Ids::detail()];
            for (i, r) in rects.iter().enumerate() {
                let pane = HitTarget::Pane {
                    tool: index,
                    pane: i,
                };
                match panes.get(i) {
                    Some(id) => nodes.place_as(hits, *r, *id, pane),
                    None => hits.push(*r, pane),
                }
            }
            // Gutters sit above the plain pane border but below the controls
            // a pane draws on that border (the "new ↓" badge), so a click on a
            // control still reaches it.
            note_pane_gutters(hits, index, &t.interaction_panes, body);
            if let (Some(r), Some(g)) = (rects.get(TABLE), &geo) {
                render_table(t, &nodes, g, index, *r, frame, hits, cx);
            }
            if let Some(r) = rects.get(DETAIL) {
                render_detail(t, &nodes, index, *r, frame, hits, cx);
            }
            crate::shell::draw_separators(frame.buffer_mut(), &rects, cx.theme);
        }
        View::Payloads => {
            let geo = payload_geometry(t, body, theme);
            let layout = Layout {
                laid: true,
                bar,
                cols: None,
                note: geo.show_note,
            };
            let w = Windows {
                interactions: (0, 0),
                payloads: (
                    t.payloads.top,
                    usize::from(geo.area.height.saturating_sub(1)),
                ),
            };
            let nodes = frame_nodes(t, w, &layout, cx.show_focus);
            if bar {
                render_payload_bar(t, &nodes, bar_rect, frame, hits, cx);
            }
            nodes.place_as(
                hits,
                body,
                Ids::payloads(),
                HitTarget::Pane {
                    tool: index,
                    pane: 0,
                },
            );
            render_payloads(t, &nodes, &geo, index, body, frame, hits, cx);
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

fn render_payload_bar(
    t: &Oracle,
    nodes: &Nodes,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let Some(copy) = nodes.tree().get(Ids::copy()) else {
        return;
    };
    let label = nodes
        .tree()
        .parent(copy)
        .and_then(|bar| nodes.tree().children(bar).first())
        .map_or("Payload", |n| n.label.text.as_str());
    let last = nodes
        .tree()
        .parent(copy)
        .and_then(|bar| nodes.tree().children(bar).first())
        .and_then(|n| n.value.as_ref())
        .map(|v| v.text.clone());
    let button = format!("[ {} ]", copy.label.text);
    let button = button.as_str();
    let bw = cells(button);
    let width = usize::from(area.width);
    let room = width.saturating_sub(bw + 3);
    let label = format!("{label}  ");
    let (value, style) = match last {
        Some(p) => (p, bold(Style::default().fg(theme.text))),
        None => {
            let k = copy_key(cx, &t.focus_chain_now());
            (format!("none yet · {k} copies a new one"), theme.muted())
        }
    };
    let mut spans = vec![Span::raw(" ")];
    if cells(&label) + cells(&value) <= room {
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
        nodes.place(hits, r, copy.id);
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

#[allow(clippy::too_many_arguments)]
fn render_table(
    t: &Oracle,
    nodes: &Nodes,
    geo: &(Vec<(Col, usize)>, (usize, usize), Widths),
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let focused = cx.show_focus && t.focus() == TABLE;
    let title = title_of(nodes, Ids::interactions(), "Interactions");
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.height == 0 || inner.width < 4 {
        return;
    }
    render_chips(nodes, Rect { height: 1, ..inner }, frame, hits, cx);
    let rows_area = Rect {
        y: inner.y + 1,
        height: inner.height.saturating_sub(1),
        ..inner
    };
    let badge = render_badge(nodes, rect, frame, hits, theme);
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
    let (cols, (top, _), _) = geo;
    let tree = nodes.tree();
    let Some(table) = tree.get(Ids::table()) else {
        return;
    };
    // Header: the table role draws the visible `ColumnHeader`s at the
    // look's widths, the sorted one with its arrow, and a press on a
    // sortable heading sorts (again: reverses).
    if let Some(h) = crate::ui::roles::table::header(tree, table) {
        use crate::ui::roles::table::{Align, ColumnLook, HeaderLayout};
        let looks: Vec<ColumnLook> = cols
            .iter()
            .map(|(c, w)| {
                let align = if *c == Col::Seq {
                    Align::Right
                } else {
                    Align::Left
                };
                ColumnLook::new(u16::try_from(*w).unwrap_or(u16::MAX), align)
            })
            .collect();
        let layout = HeaderLayout {
            lead: 2,
            gap: 1,
            columns: &looks,
        };
        crate::ui::roles::table::draw_header(
            tree,
            h,
            layout,
            &nodes.actions(),
            Rect {
                height: 1,
                ..rows_area
            },
            frame,
            hits,
            theme,
        );
    }
    let list = Rect {
        y: rows_area.y + 1,
        height: rows_area.height.saturating_sub(1),
        ..rows_area
    };
    hits.note(index, SLOT_ROWS, LayoutNote::Area(list));
    let total = table.count.map_or(0, |c| c.total);
    for (n, row) in crate::ui::roles::table::rows(tree, table).enumerate() {
        let Ok(n16) = u16::try_from(n) else { break };
        if n16 >= list.height {
            break;
        }
        let r = Rect::new(list.x, list.y + n16, list.width, 1);
        let is_sel = row.state.contains(NodeState::SELECTED);
        let line = row_line(tree, row, cols, is_sel, theme);
        let base = if is_sel {
            theme.selected()
        } else {
            Style::default()
        };
        frame.render_widget(Paragraph::new(line).style(base), r);
        nodes.place_as(
            hits,
            r,
            row.id,
            HitTarget::Row {
                tool: index,
                pane: TABLE,
                row: (top + n) as u64,
            },
        );
    }
    // A3: the list's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        list,
        (index, TABLE),
        total,
        *top as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// A row's line from its `Cell` nodes: the visible columns at the look's
/// widths, styled by column; the target's text never styled as HEXE's.
fn row_line(
    tree: &crate::tree::Tree,
    row: &TreeNode,
    cols: &[(Col, usize)],
    selected: bool,
    theme: &Theme,
) -> Line<'static> {
    let muted_row = !selected && row.description.is_some();
    let text = Style::default().fg(theme.text);
    let muted = theme.muted();
    let mut spans = vec![if selected {
        // Reverse video in low colour keeps the row one colour (theme.md §5).
        Span::styled("▸ ", bold(theme.tint(Style::default(), theme.accent, true)))
    } else {
        Span::raw("  ")
    }];
    let cells_of = tree.children(row);
    for (i, (c, w)) in cols.iter().enumerate() {
        let key = super::tree::col_key(*c);
        let cell = cells_of
            .iter()
            .find(|n| n.key == hexe_core::tree::NodeKey::slot(key));
        let value = cell
            .and_then(|n| n.value.as_ref())
            .map_or("", |v| v.text.as_str());
        let untrusted = cell
            .and_then(|n| n.value.as_ref())
            .is_some_and(|v| v.is_untrusted());
        let (value, style) = match c {
            Col::Seq | Col::Note => (value.to_owned(), muted),
            Col::Type => (value.to_owned(), bold(text)),
            Col::Custom if !untrusted => (value.to_owned(), muted),
            Col::Ip => (fit_middle(value, *w), text),
            _ => (value.to_owned(), text),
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

fn render_chips(nodes: &Nodes, area: Rect, frame: &mut Frame, hits: &mut HitMap, cx: &RenderCx) {
    let theme = cx.theme;
    let tree = nodes.tree();
    let Some(chips) = tree.get(Ids::chips()) else {
        return;
    };
    let on = bold(Style::default().fg(theme.key)).add_modifier(Modifier::REVERSED);
    let off = theme.muted();
    let mut x = area.x;
    let end = area.x + area.width;
    let kids = tree.children(chips);
    let kinds = kids.iter().filter(|n| n.role == Role::CheckBox).count();
    for (i, chip) in kids.iter().enumerate() {
        let label = chip.label.text.clone();
        let style = if chip.key == hexe_core::tree::NodeKey::slot("clear") {
            theme.key_label()
        } else if chip.state.contains(NodeState::SELECTED) {
            on
        } else {
            off
        };
        // One cell between the kinds, two after the last kind and after
        // the payload chip.
        let gap = if i + 1 < kinds { 1 } else { 2 };
        let w = u16::try_from(cells(&label)).unwrap_or(0);
        if x + w > end {
            break;
        }
        let r = Rect::new(x, area.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(label, style)), r);
        nodes.place(hits, r, chip.id);
        x += w + gap;
    }
}

/// Draws the `N new ↓` badge; returns the cells it takes (0 when hidden).
fn render_badge(
    nodes: &Nodes,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> u16 {
    let Some(badge) = nodes.tree().get(Ids::badge()) else {
        return 0;
    };
    if rect.height < 2 {
        return 0;
    }
    let label = format!(" {} ", badge.label.text);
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
    nodes.place(hits, r, badge.id);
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
    nodes: &Nodes,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let focused = cx.show_focus && t.focus() == DETAIL;
    let title = title_of(nodes, Ids::detail(), "Interaction");
    // The shown editor's caveat, known before the block so the lens rule can
    // mark it while the pane is not focused (shell.md L9).
    let caveat = !t.render.rendering()
        && t.detail.loaded.as_ref().is_some_and(|l| {
            let response = t.detail.part == Some(Part::Response);
            let pane = if response {
                l.response.as_ref()
            } else {
                l.main.as_ref()
            };
            pane.is_some_and(|p| p.caveat().is_some() || p.editor().status().hint.is_some())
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
    let tabs = [Part::Request, Part::Response]
        .map(|p| nodes.tree().get(Ids::part(p)))
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    if !tabs.is_empty() && y < end {
        let mut x = inner.x + 1;
        for tab in tabs {
            let active = tab.state.contains(NodeState::SELECTED);
            let label = format!(" {} ", tab.label.text);
            let label = label.as_str();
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
            nodes.place(hits, r, tab.id);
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
    let pane = if response {
        l.response.as_ref()
    } else {
        l.main.as_ref()
    };
    let message = nodes
        .tree()
        .get(Ids::detail().child(&hexe_core::tree::NodeKey::slot("message")));
    let (Some(pane), Some(node)) = (pane, message) else {
        let lines = if response {
            vec!["No response recorded".to_owned()]
        } else {
            vec!["No details recorded for this interaction".to_owned()]
        };
        empty_state(&lines, body, frame, theme);
        return;
    };
    // The viewer is the message role's: its switch in the pane's rule,
    // the bytes, the caret, the status and the cut's caveat.
    message::draw_switch(
        nodes.tree(),
        node,
        &nodes.actions(),
        rect,
        frame,
        hits,
        theme,
    );
    if let Some(view) = message::draw_pane(nodes.tree(), node, pane, body, frame, hits, theme) {
        hits.note(index, SLOT_EDITOR, LayoutNote::Editor(view));
    }
    message::draw_status(node, pane, rect, frame, hits, theme);
}

// ---- payloads ------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn render_payloads(
    t: &Oracle,
    nodes: &Nodes,
    geo: &PayloadGeo,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let focused = cx.show_focus;
    let tree = nodes.tree();
    let title = title_of(nodes, Ids::payloads(), "Payloads");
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
    let Some(table) = tree.get(Ids::payload_table()) else {
        return;
    };
    let mut y = inner.y;
    let input = tree
        .children(table)
        .iter()
        .find(|n| n.role == Role::TextInput);
    if let (Some(input), Some(field)) = (input, &t.field) {
        crate::line_input::render_row(
            &field.text,
            Span::styled(
                format!(" {}: ", input.label.text),
                bold(Style::default().fg(theme.accent)),
            ),
            "",
            Rect::new(inner.x, y, inner.width.saturating_sub(1), 1),
            Style::default().fg(theme.text),
            focused,
            theme,
            frame,
        );
        y += 1;
        if let Some(problem) = input
            .description
            .as_ref()
            .filter(|_| input.state.contains(NodeState::INVALID))
        {
            if y < inner.y + inner.height {
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        format!(" {}", problem.text),
                        Style::default().fg(theme.warn),
                    )),
                    Rect::new(inner.x, y, inner.width, 1),
                );
            }
        }
    }
    let area = geo.area;
    if area.height == 0 {
        return;
    }
    let count = table.count.unwrap_or(hexe_core::tree::Count {
        total: 0,
        first_shown: 0,
    });
    if count.total == 0 {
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
    // Column widths by key (the look); the names are the headers'.
    let hits_w = 4;
    let width = |key: &hexe_core::tree::NodeKey| -> (usize, bool) {
        match key {
            k if *k == hexe_core::tree::NodeKey::slot("utc") => (geo.utc, false),
            k if *k == hexe_core::tree::NodeKey::slot("payload") => (geo.payload, false),
            k if *k == hexe_core::tree::NodeKey::slot("custom") => (geo.custom, false),
            k if *k == hexe_core::tree::NodeKey::slot("note") => (geo.note, false),
            _ => (hits_w, true),
        }
    };
    let header = crate::ui::roles::table::header(tree, table);
    let mut head = String::from("  ");
    if let Some(h) = header {
        let shown: Vec<_> = tree
            .children(h)
            .iter()
            .filter(|n| !n.state.contains(NodeState::HIDDEN))
            .collect();
        for (i, n) in shown.iter().enumerate() {
            let (w, right) = width(&n.key);
            head.push_str(&pad(&n.label.text, w, right));
            if i + 1 < shown.len() {
                head.push(' ');
            }
        }
    }
    frame.render_widget(
        Paragraph::new(Span::styled(head, bold(theme.muted()))),
        Rect { height: 1, ..area },
    );
    if let Some(h) = header {
        hits.place(Rect { height: 1, ..area }, h.id, NodePart::Header);
    }
    let list = Rect {
        y: area.y + 1,
        height: area.height.saturating_sub(1),
        ..area
    };
    hits.note(index, SLOT_PAYLOADS, LayoutNote::Area(list));
    let text_style = Style::default().fg(theme.text);
    for (n, row) in crate::ui::roles::table::rows(tree, table).enumerate() {
        let Ok(n16) = u16::try_from(n) else { break };
        if n16 >= list.height {
            break;
        }
        let r = Rect::new(list.x, list.y + n16, list.width, 1);
        let sel = row.state.contains(NodeState::SELECTED);
        let mut spans = vec![if sel {
            Span::styled("▸ ", bold(Style::default().fg(theme.accent)))
        } else {
            Span::raw("  ")
        }];
        let cells_of: Vec<_> = tree
            .children(row)
            .iter()
            .filter(|c| !c.state.contains(NodeState::HIDDEN))
            .collect();
        for (i, c) in cells_of.iter().enumerate() {
            let value = c.value.as_ref().map_or("", |v| v.text.as_str());
            let (w, right) = width(&c.key);
            let key = &c.key;
            let is = |k: &'static str| *key == hexe_core::tree::NodeKey::slot(k);
            let (value, style) = if is("payload") {
                (fit_middle(value, w), bold(text_style))
            } else if (is("custom") && value == "—") || is("note") {
                (value.to_owned(), theme.muted())
            } else {
                (value.to_owned(), text_style)
            };
            let sep = if i + 1 < cells_of.len() { " " } else { "" };
            spans.push(Span::styled(
                format!("{}{sep}", pad(&value, w, right)),
                style,
            ));
        }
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
        nodes.place_as(
            hits,
            r,
            row.id,
            HitTarget::Row {
                tool: index,
                pane: 0,
                row: count.first_shown + n as u64,
            },
        );
    }
}

// ---- off ----------------------------------------------------------------------

fn render_off(
    t: &Oracle,
    nodes: &Nodes,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let title = nodes
        .tree()
        .get(Ids::off())
        .map_or("Oracle", |n| n.label.text.as_str())
        .to_owned();
    let block = pane_block(&title, cx.show_focus, theme);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    nodes.place_as(
        hits,
        area,
        Ids::off(),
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
