//! Drawing the Proxy panes. Pure: reads the tool, writes the frame and the
//! hit map (row, header, chip and badge targets plus layout feedback).
//!
//! History pane, inside its border (1 cell of padding left and right):
//!
//! ```text
//!  Filter: login                 2xx 3xx 4xx 5xx  hide:static params mime:all clear
//!     #▲ Host            Method URL                     Status Length MIME  UTC
//! ▸●*  12  example.com    GET    /login?next=/          302       0 empty 12:01:33
//! ```
//!
//! The pane title carries the counts (`HTTP history · 12 of 340` when
//! filtered); the bottom border carries the selected row's comment (when
//! the Comment column is hidden) and the `N new ↓` badge. The message
//! panes draw the editor status in their bottom border
//! ([`crate::tools::border`]).
//!
//! Above the panes, one row of sub-tabs picks the view: `Intercept` (with
//! the pending count) or `HTTP history`. The intercept view is drawn by
//! [`super::intercept_render`].

use hexe_core::history::SortDir;
use ratatui::layout::{Alignment, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use super::actions::{FilterToggle, HistoryAction, HistoryColumn, InterceptCmd, StatusClass};
use super::columns::{self, PREFIX};
use super::table::sort_column;
use super::{Input, Proxy, View, HISTORY, PANES, REQUEST, RESPONSE, SLOT_ROWS};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::render_view::{
    self,
    draw::{chips_on_border, CHIPS_WIDTH},
};
use crate::shell::context_line::{
    Badge, BadgeKind, ContextLine, Count, Crumb, Field, FilterSlot, QuickChip,
};
use crate::shell::lens::{Lens, LensView};
use crate::theme::Theme;
use crate::tools::tab::TabId;
use crate::tools::{
    border, fill_marked, pane_block, pane_block_marked, Filled, RenderCx, ToolView,
};

/// Chips in the filter bar, dropped from the end when space is short. The
/// first [`STATUS_CHIPS`] are the status group; `hide:assets` is the
/// view's hide list (playtest B8; drawn only while the list has a class);
/// `scope` keeps in-scope rows (G1/B6; with no scope rules everything is
/// in scope); `clear` follows while any filter is active and is never
/// dropped.
const CHIPS: [FilterToggle; 9] = [
    FilterToggle::Status(StatusClass::Success),
    FilterToggle::Status(StatusClass::Redirect),
    FilterToggle::Status(StatusClass::ClientError),
    FilterToggle::Status(StatusClass::ServerError),
    FilterToggle::HideList,
    FilterToggle::HideStatic,
    FilterToggle::HasParams,
    FilterToggle::InScope,
    FilterToggle::MimeNext,
];

/// The context line's quick filters (lens, mocks 1 and 3): the status
/// group, `static`, `scope`, `assets` (the hide list, B8), then `params`
/// and `mime:` while they are set. `assets` stands after `scope`: idle
/// lasting chips give way in line order, and the chip that turns the
/// default filter back on must be the last of them to go.
const LENS_CHIPS: [FilterToggle; 9] = [
    FilterToggle::Status(StatusClass::Success),
    FilterToggle::Status(StatusClass::Redirect),
    FilterToggle::Status(StatusClass::ClientError),
    FilterToggle::Status(StatusClass::ServerError),
    FilterToggle::HideStatic,
    FilterToggle::InScope,
    FilterToggle::HideList,
    FilterToggle::HasParams,
    FilterToggle::MimeNext,
];

/// Chips in the status group (2 spaces after it).
const STATUS_CHIPS: usize = 4;

/// Placeholder of the empty filter field.
const FILTER_PLACEHOLDER: &str = "url, host or header text";

/// Room the filter text keeps before chips are dropped.
const MIN_TEXT: u16 = 18;

/// The lens shell's context line (U2, shell.md L7): Traffic › `proxy`
/// with the history filter, chips, `N new` badge and count; Traffic ›
/// `sockets`; or Held with the listener and the pending count (L17 #5).
pub(super) fn context_line<'a>(p: &'a Proxy, cx: &RenderCx) -> ContextLine<'a> {
    match p.view {
        View::Intercept => {
            let mut line = ContextLine::lens(Lens::Held, None);
            line.crumbs.push(Crumb {
                text: format!("proxy {}", columns::clean(cx.values.listener)),
                action: None,
            });
            let n = p.intercept.queue().len() as u64;
            line.count = Some(Count::of(n, "pending"));
            line
        }
        View::WebSockets => super::websockets::context_line(&p.ws, cx),
        View::History => history_line(p, cx),
    }
}

/// A quick-filter chip's label on the context line: as in the filter bar,
/// but `static` for Hide static (shell.md L7).
fn lens_chip_label(f: &super::filter::HistoryFilter, c: FilterToggle) -> String {
    match c {
        FilterToggle::HideStatic => "static".into(),
        FilterToggle::HideList => "assets".into(),
        other => chip_label(f, other),
    }
}

/// Columns from which the lens list says what its hide list hides.
pub(super) const HIDE_NOTE_COLS: u16 = 120;

/// Rows the list keeps above the hide note (below, the rows win).
const HIDE_NOTE_MIN_ROWS: u16 = 8;

/// The lens list's hide note (QA-2901): its text (`assets hides 1:
/// images, media, CSS, fonts, source maps`, cut to the list), the row
/// it takes (the last of `list`) and the rest for the list. `None` under
/// [`HIDE_NOTE_COLS`] columns (`cols`: the frame's), in a short list, over
/// the empty lines, and while the list hides nothing.
pub(super) fn hide_note(
    p: &Proxy,
    empty: bool,
    cols: u16,
    list: Rect,
) -> Option<(String, Rect, Rect)> {
    let t = &p.table;
    let f = &t.filter;
    if empty || cols < HIDE_NOTE_COLS || list.height < HIDE_NOTE_MIN_ROWS + 2 || !f.hides() {
        return None;
    }
    // The count is the list's own only while nothing else narrows it.
    let hidden = match (t.matched(), t.total()) {
        (Some(n), Some(m)) if !f.narrowed_by_hand() => m.saturating_sub(n),
        _ => 0,
    };
    // Sized for the 62-cell list: the count leads, so a cut takes the
    // last class name, never the number.
    let text = if hidden > 0 {
        format!(" assets hides {hidden}: {}", f.hide_text())
    } else {
        format!(" assets hides {}", f.hide_text())
    };
    let row = Rect {
        y: list.y + list.height - 1,
        height: 1,
        ..list
    };
    let rest = Rect {
        height: list.height - 1,
        ..list
    };
    Some((columns::fit(&text, list.width.saturating_sub(1)), row, rest))
}

/// Traffic › `proxy`.
fn history_line<'a>(p: &'a Proxy, cx: &RenderCx) -> ContextLine<'a> {
    let mut line = ContextLine::lens(Lens::Traffic, Some(LensView::Proxy));
    // U3: the folded constant columns (from the cached facets).
    line.crumbs = super::lens_list::crumbs(&p.folds());
    let chain = p.pane_chain(HISTORY);
    let key = cx
        .labels
        .primary_compact(&Action::Search, &chain)
        .unwrap_or_else(|| "/".to_owned());
    let filter = &p.table.filter;
    let focused = focused(p, HISTORY, cx);
    let field = |f: &'a super::filter::LineInput| Field::Line(f);
    line.filter = Some(match &p.input {
        Some(Input::Filter(f)) => FilterSlot::Editing {
            prefix: if filter.search_bodies {
                format!("{key} bodies: ")
            } else {
                format!("{key} ")
            },
            input: field(f),
            placeholder: FILTER_PLACEHOLDER,
            focused,
        },
        Some(Input::Comment(id, f)) => FilterSlot::Editing {
            prefix: format!("Comment {id}: "),
            input: field(f),
            placeholder: "",
            focused,
        },
        None if !filter.text.trim().is_empty() => FilterSlot::Active {
            key,
            text: if filter.search_bodies {
                format!("bodies: {}", columns::clean(&filter.text))
            } else {
                columns::clean(&filter.text)
            },
        },
        None => FilterSlot::Idle { key },
    });
    line.chips = LENS_CHIPS
        .iter()
        // `params` and `mime:` are chips only while set (mock 1 shows
        // `static scope`; an unset `mime:all` says nothing); their palette
        // rows and the filter keys reach them otherwise.
        .filter(|c| {
            !matches!(c, FilterToggle::HasParams | FilterToggle::MimeNext) || filter.is_on(**c)
        })
        // B8: no hide list (an empty `[proxy] history_hide`), no chip.
        .filter(|c| **c != FilterToggle::HideList || !filter.hide.is_empty())
        .enumerate()
        .map(|(i, c)| {
            let chip = QuickChip::filter(
                lens_chip_label(filter, *c),
                filter.is_on(*c),
                Action::History(HistoryAction::Filter(*c)),
            );
            // Two cells after the status group (mock 3: `5xx  static`).
            // `static`, `scope` (and a set `params` / `mime:`) are state
            // the status chips do not carry: they outlast the status group
            // (mock 1 keeps `static scope` at the 62-cell list).
            match i.cmp(&STATUS_CHIPS) {
                std::cmp::Ordering::Less => chip,
                std::cmp::Ordering::Equal => chip.grouped().lasting(),
                std::cmp::Ordering::Greater => chip.lasting(),
            }
        })
        .collect();
    // B8: the hide list alone (on from the start) brings no `clear`: its
    // own chip turns it off. `clear` still turns it off with the rest.
    if filter.narrowed_by_hand() {
        line.chips.push(QuickChip::command(
            chip_label(filter, FilterToggle::Clear),
            Action::History(HistoryAction::Filter(FilterToggle::Clear)),
        ));
    }
    let t = &p.table;
    let unseen = t.unseen();
    if unseen > 0 {
        let arrow = match t.newest_at_bottom() {
            Some(true) => " ↓",
            Some(false) => " ↑",
            None => "",
        };
        line.badges.push(Badge {
            text: format!("{} new{arrow}", crate::ui::compact_count(unseen)),
            kind: BadgeKind::Accent,
            action: Some(Action::History(HistoryAction::Newest)),
        });
    }
    if let Some(m) = t.matched() {
        line.count = Some(Count {
            shown: m,
            total: t.total().filter(|_| filter.is_active()),
            noun: "flows",
        });
        let at = t.selected().map_or(0, |i| i.saturating_add(1));
        line.position = Some(crate::ui::position(at, m));
    }
    line
}

/// Draws the sub-tab strip and the shown view.
pub fn render(
    p: &Proxy,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let (strip, body) = Proxy::split(area);
    // Lens (U2): the strip's row is the context line.
    if !cx.theme.shell.is_lens() {
        render_strip(p, strip, frame, hits, cx.theme);
    }
    match p.view {
        View::Intercept => {
            super::intercept_render::render(&p.intercept, index, body, frame, hits, cx);
        }
        View::History => render_history_view(p, index, area, frame, hits, cx),
        View::WebSockets => super::websockets::render(&p.ws, index, body, frame, hits, cx),
    }
}

/// The sub-tab strip: ` Intercept 2 ` and ` HTTP history `, the shown one
/// in the active-tab style; a press on a label shows that view.
fn render_strip(p: &Proxy, area: Rect, frame: &mut Frame, hits: &mut HitMap, theme: &Theme) {
    let pending = p.intercept.queue().len();
    let tabs = [
        (
            View::Intercept,
            " Intercept ",
            InterceptCmd::ShowIntercept,
            (pending > 0).then(|| format!("{pending} ")),
        ),
        (
            View::History,
            " HTTP history ",
            InterceptCmd::ShowHistory,
            None,
        ),
        (
            View::WebSockets,
            " WebSockets history ",
            InterceptCmd::ShowWebSockets,
            None,
        ),
    ];
    let mut x = area.x;
    let end = area.x + area.width;
    for (view, label, cmd, badge) in tabs {
        if x >= end {
            break;
        }
        let active = p.view == view;
        let style = if active {
            theme.active_subtab()
        } else {
            theme.muted()
        };
        let badge_style = if active {
            style
        } else {
            Style::default().fg(theme.warn).add_modifier(Modifier::BOLD)
        };
        let mut spans = vec![Span::styled(label, style)];
        if let Some(b) = badge {
            spans.push(Span::styled(b, badge_style));
        }
        let line = Line::from(spans);
        let w = u16::try_from(line.width()).unwrap_or(u16::MAX);
        let r = Rect::new(x, area.y, w.min(end - x), 1);
        frame.render_widget(Paragraph::new(line), r);
        hits.push(r, HitTarget::Button(Box::new(Action::Intercept(cmd))));
        x = x.saturating_add(w).saturating_add(1);
    }
}

/// Draws the history view's three panes.
fn render_history_view(
    p: &Proxy,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let shell = cx.theme.shell;
    if shell.is_lens() {
        render_history_lens(p, index, area, frame, hits, cx);
        return;
    }
    let rects = p.rects_in(area, shell);
    for (pane, rect) in rects.iter().enumerate() {
        hits.push(*rect, HitTarget::Pane { tool: index, pane });
    }
    // Resizable split panes: the history/detail and request/response dividers,
    // noted below the panes' border controls (so a click still reaches them).
    crate::tools::note_gutters(hits, index, area, &p.history_gutters(area, shell), shell);
    let [h, req, resp] = rects;
    render_history(p, index, h, frame, hits, cx);
    render_message(p, index, REQUEST, req, frame, hits, cx);
    render_message(p, index, RESPONSE, resp, frame, hits, cx);
    crate::shell::draw_separator(frame.buffer_mut(), req, resp, cx.theme);
}

/// The lens history view (U4): the list over the whole body, the peek under
/// it when open, or an opened exchange's request │ response.
fn render_history_lens(
    p: &Proxy,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let shell = cx.theme.shell;
    let (_, body) = Proxy::split(area);
    hits.note(index, super::SLOT_BODY, LayoutNote::Area(body));
    let r = p.lens_rects_at(area, cx.level);
    for (pane, rect) in [
        (HISTORY, r.list),
        (REQUEST, r.request),
        (RESPONSE, r.response),
    ] {
        if rect.area() > 0 {
            hits.push(rect, HitTarget::Pane { tool: index, pane });
        }
    }
    let gutters = crate::tools::peek::lens_gutters(&r, area);
    crate::tools::note_gutters(hits, index, area, &gutters, shell);
    crate::tools::peek::note_columns(hits, index, &r, area, p.traffic.exchange);
    if r.list.area() > 0 {
        render_history(p, index, r.list, frame, hits, cx);
    }
    if p.traffic.exchange {
        render_message(p, index, REQUEST, r.request, frame, hits, cx);
        render_message(p, index, RESPONSE, r.response, frame, hits, cx);
        crate::shell::draw_separator(frame.buffer_mut(), r.request, r.response, cx.theme);
        return;
    }
    if let Some(col) = r.column {
        // U5: the exchange column, request above response (L4); its `│`
        // runs from the context line's row down (L2).
        hits.note(index, super::SLOT_PREVIEW, LayoutNote::Area(col));
        render_message(p, index, REQUEST, r.request, frame, hits, cx);
        render_message(p, index, RESPONSE, r.response, frame, hits, cx);
        let full = Rect {
            y: area.y,
            height: body.bottom().saturating_sub(area.y),
            ..r.list
        };
        let right = Rect {
            y: area.y,
            height: full.height,
            ..col
        };
        crate::shell::draw_separator(frame.buffer_mut(), full, right, cx.theme);
        return;
    }
    if let Some(rect) = r.peek {
        render_peek(p, index, rect, frame, hits, cx);
    }
}

/// The peek (U4): the loaded exchange (the previous row's until the new
/// one arrives), or what is happening instead.
fn render_peek(
    p: &Proxy,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let subject = p.loaded.as_ref().map(|l| crate::tools::peek::Subject {
        summary: &l.record.summary,
        request: &l.request,
        response: l.response.as_ref(),
        now: cx.now,
    });
    let selected = p.table.selected_id();
    let empty: Vec<String> = match selected {
        None => vec!["No request selected".to_owned()],
        Some(id) if p.load_error.as_ref().is_some_and(|(e, _)| *e == id) => vec![
            format!("Cannot show {id}"),
            columns::clean(p.load_error.as_ref().map_or("", |(_, e)| e.as_str())),
        ],
        Some(id) => vec![format!("Loading {id}…")],
    };
    let drawn = crate::tools::peek::render(
        &p.traffic.peek,
        subject,
        &empty,
        &p.traffic.fold,
        index,
        rect,
        frame,
        hits,
        cx.theme,
    );
    if let Some(v) = drawn.request {
        hits.note(index, REQUEST, LayoutNote::Editor(v));
    }
    if let Some(v) = drawn.response {
        hits.note(index, RESPONSE, LayoutNote::Editor(v));
    }
}

fn focused(p: &Proxy, pane: usize, cx: &RenderCx) -> bool {
    cx.show_focus && p.panes.focus() == pane
}

/// Centred headline plus muted teaching lines.
/// Key labels in the lines use the `key` token (theme.md §3.1).
pub(crate) fn empty_state<L: Clone + Into<Filled>>(
    lines: &[L],
    area: Rect,
    frame: &mut Frame,
    theme: &Theme,
) {
    let styled: Vec<Line> = lines
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let style = if i == 0 {
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
            } else {
                theme.muted()
            };
            let filled: Filled = t.clone().into();
            filled.line(style, theme)
        })
        .collect();
    let styled = crate::tools::wrap_empty_lines(styled, area.width);
    let rows = u16::try_from(styled.len()).unwrap_or(u16::MAX);
    let top = area.height.saturating_sub(rows) / 2;
    let body = Rect {
        y: area.y.saturating_add(top),
        height: area.height.saturating_sub(top),
        ..area
    };
    frame.render_widget(
        Paragraph::new(styled)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        body,
    );
}

/// `rect` (a pane's `inner`) without its content padding: one cell on each
/// side under the classic shell, one cell on the left only under the lens
/// shell, where the separator or the screen edge is the edge (shell.md L5).
pub(crate) fn padded(rect: Rect, theme: &Theme) -> Rect {
    let right = if theme.shell.is_lens() { 1 } else { 2 };
    Rect {
        x: rect.x.saturating_add(1),
        width: rect.width.saturating_sub(right),
        ..rect
    }
}

/// The classic pane title in `width` cells: the count, and what the hide
/// list hides while it is on and the words fit (B8).
fn history_title(p: &Proxy, width: u16) -> String {
    let t = &p.table;
    let title = match (t.matched(), t.total()) {
        (Some(n), Some(m)) if t.filter.is_active() => format!("HTTP history · {n} of {m}"),
        (_, Some(m)) if m > 0 => format!("HTTP history · {m}"),
        _ => "HTTP history".to_owned(),
    };
    if !t.filter.hides() {
        return title;
    }
    let long = format!("{title} · hiding {}", t.filter.hide_text());
    // The frame: corners, the focus mark and a space on either side.
    if columns::cells(&long) + 8 <= usize::from(width) {
        long
    } else {
        title
    }
}

fn render_history(
    p: &Proxy,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    // Lens (U2, shell.md L7): the list has no rule; the context line is its
    // header (title, count, filter, chips and the `N new` badge), and its
    // focus cue is the selected row (L6).
    let lens = theme.shell.is_lens();
    let inner = if lens {
        frame.render_widget(ratatui::widgets::Block::default().style(theme.base()), rect);
        rect
    } else {
        let title = history_title(p, rect.width);
        let block = pane_block(&title, focused(p, HISTORY, cx), theme);
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        inner
    };
    let chain = p.pane_chain(HISTORY);
    let t = &p.table;

    // Nothing recorded yet (or no engine): the onboarding empty state.
    // The hide list alone (on by default, B8) hides nothing of nothing.
    let empty_history = t.surely_empty() && !t.filter.narrowed_by_hand();
    if empty_history && p.input.is_none() {
        let mut lines: Vec<Filled> = match cx.values.proxy_down {
            // CQ-3: a stopped proxy owns no address to point a browser at
            // (another program, or another hexe, may hold that port).
            Some(why) => super::stopped_lines(why, cx.values.listener),
            None => PANES[HISTORY]
                .empty
                .iter()
                .map(|l| fill_marked(l, &chain, &cx.labels, &cx.values))
                .collect::<Vec<Filled>>(),
        };
        // Proxy history is proxy-only (G3): say where the other tools'
        // requests went (docs/ux/logger.md §10 #10).
        if t.only_outside_base() {
            lines.push("Recast and Ritual requests are in Logger".into());
        }
        empty_state(&lines, inner, frame, theme);
        return;
    }

    if lens {
        // U3: the path-first Traffic list (no padding: the marker is the
        // first cell, as in the brief's mocks).
        let empty = body_empty_lines(p, cx, &chain);
        // QA-2901: what `assets` hides, in words. The chip is one word and
        // the list's context line (62 cells beside the exchange) is full,
        // so from 120 columns the note has the list's last row: muted,
        // while the list is on, never over the empty lines.
        let inner = match hide_note(p, empty.is_some(), frame.area().width, inner) {
            Some((text, row, rest)) => {
                frame.render_widget(Paragraph::new(Line::styled(text, theme.muted())), row);
                rest
            }
            None => inner,
        };
        let body = super::lens_list::render(
            &super::lens_list::PROXY_SET,
            &p.lens,
            &p.hidden,
            t,
            (index, HISTORY),
            focused(p, HISTORY, cx),
            empty,
            inner,
            frame,
            hits,
            theme,
        );
        if let Some(body) = body {
            hits.note(index, SLOT_ROWS, LayoutNote::Area(body));
            hits.note(index, super::SLOT_LENS, LayoutNote::Area(body));
        }
        return;
    }

    let content = padded(inner, theme);
    // The filter bar row (classic) and the column header; under the lens
    // the filter lives in the context line.
    let bar_rows = u16::from(!lens);
    if content.height < 2 + bar_rows || content.width < 10 {
        return;
    }
    let header = Rect {
        y: content.y + bar_rows,
        height: 1,
        ..content
    };
    let body = Rect {
        y: content.y + bar_rows + 1,
        height: content.height - bar_rows - 1,
        ..content
    };
    if !lens {
        let bar = Rect {
            height: 1,
            ..content
        };
        render_filter_bar(p, bar, frame, hits, cx, &chain);
    }
    hits.note(index, SLOT_ROWS, LayoutNote::Area(body));

    let id_digits = t
        .matched()
        .map(|_| {
            (t.offset()..t.offset() + u64::from(body.height))
                .filter_map(|i| t.row(i))
                .map(|r| r.id.0.to_string().len())
                .max()
                .unwrap_or(2)
        })
        .unwrap_or(2);
    let cols = columns::layout(
        content.width,
        &p.hidden,
        u16::try_from(id_digits).unwrap_or(2),
        t.sort().0,
    );
    render_header(p, &cols, header, frame, hits, theme);

    if let Some(e) = t.error() {
        empty_state(
            &["History unavailable".to_owned(), columns::clean(e)],
            body,
            frame,
            theme,
        );
        return;
    }
    match t.matched() {
        None => {
            empty_state(&["Loading history…".to_owned()], body, frame, theme);
            return;
        }
        Some(0) => {
            let hidden = t.total().unwrap_or(0);
            let search = cx
                .labels
                .primary_full(&Action::Search, &chain)
                .unwrap_or_else(|| "/".to_owned());
            let clear = cx
                .labels
                .primary_full(
                    &Action::History(HistoryAction::Filter(FilterToggle::Clear)),
                    &chain,
                )
                .map_or_else(
                    || "palette: Clear history filters".to_owned(),
                    |k| format!("{k} clear filters"),
                );
            let s = if hidden == 1 { "" } else { "s" };
            let mut lines = vec![
                "No matching items".to_owned(),
                format!("{hidden} item{s} hidden by the filter"),
            ];
            // B8: the hide list is on from the start, so say what it is.
            if t.filter.hides() {
                lines.push(format!("assets hidden: {}", t.filter.hide_text()));
            }
            lines.push(format!("{search} edit · {clear}"));
            empty_state(&lines, body, frame, theme);
            return;
        }
        Some(_) => {}
    }
    for k in 0..body.height {
        let i = t.offset() + u64::from(k);
        if t.matched().is_some_and(|m| i >= m) {
            break;
        }
        let row_rect = Rect {
            y: body.y + k,
            height: 1,
            ..body
        };
        hits.push(
            row_rect,
            HitTarget::Row {
                tool: index,
                pane: HISTORY,
                row: i,
            },
        );
        let line = match t.row(i) {
            Some(r) => row_line_cue(
                r,
                t.selected() == Some(i),
                !lens || focused(p, HISTORY, cx),
                &cols,
                theme,
            ),
            None => Line::styled("  …", theme.muted()),
        };
        frame.render_widget(Paragraph::new(line), row_rect);
    }
    if lens {
        // The badge and the comment have no rule to sit in: the badge is in
        // the context line, the comment in its column (toggle it on).
        return;
    }
    let badge = render_badge(p, rect, frame, hits, theme);
    // The selected row's comment, when its column is not shown.
    let comment = t
        .selected_row()
        .and_then(|r| r.comment.as_deref())
        .filter(|_| !cols.iter().any(|(c, _)| *c == HistoryColumn::Comment));
    if let Some(c) = comment {
        let room = rect.width.saturating_sub(8).saturating_sub(badge);
        if room >= 4 {
            let text = columns::fit(&format!("* {}", columns::clean(c)), room);
            let line = Line::from(Span::styled(text, Style::default().fg(theme.text)));
            border::draw_line(&line, rect, frame.buffer_mut(), theme);
        }
    }
}

/// The lens list's body text instead of rows (an error, loading, nothing
/// matching), as the classic body draws it; `None` when there are rows.
fn body_empty_lines(p: &Proxy, cx: &RenderCx, chain: &[Context]) -> Option<Vec<String>> {
    let t = &p.table;
    if let Some(e) = t.error() {
        return Some(vec!["History unavailable".to_owned(), columns::clean(e)]);
    }
    match t.matched() {
        None => Some(vec!["Loading history…".to_owned()]),
        Some(0) => {
            let hidden = t.total().unwrap_or(0);
            let search = cx
                .labels
                .primary_full(&Action::Search, chain)
                .unwrap_or_else(|| "/".to_owned());
            let clear = cx
                .labels
                .primary_full(
                    &Action::History(HistoryAction::Filter(FilterToggle::Clear)),
                    chain,
                )
                .map_or_else(
                    || "palette: Clear history filters".to_owned(),
                    |k| format!("{k} clear filters"),
                );
            let s = if hidden == 1 { "" } else { "s" };
            let mut lines = vec![
                "No matching items".to_owned(),
                format!("{hidden} item{s} hidden by the filter"),
            ];
            // B8: the hide list is on from the start, so say what it is.
            if t.filter.hides() {
                lines.push(format!("assets hidden: {}", t.filter.hide_text()));
            }
            lines.push(format!("{search} edit · {clear}"));
            Some(lines)
        }
        Some(_) => None,
    }
}

/// A quick-filter chip's label (`mime:` names the preset).
pub(crate) fn chip_label(f: &super::filter::HistoryFilter, c: FilterToggle) -> String {
    match c {
        FilterToggle::Status(s) => s.label().to_owned(),
        FilterToggle::HideStatic => "hide:static".into(),
        FilterToggle::HideList => "hide:assets".into(),
        FilterToggle::HasParams => "params".into(),
        FilterToggle::InScope => "scope".into(),
        FilterToggle::MimeNext => format!("mime:{}", f.mime.label()),
        FilterToggle::Clear => "clear".into(),
        FilterToggle::Reset => "reset".into(),
    }
}

fn render_filter_bar(
    p: &Proxy,
    bar: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    chain: &[Context],
) {
    let theme = cx.theme;
    let filter = &p.table.filter;
    // Chips, right-aligned; drop from the end (never `clear`) until the
    // text keeps room. Each chip has a space before it, the first one
    // after the status group two.
    let mut chips: Vec<(FilterToggle, String)> = CHIPS
        .iter()
        // B8: no hide list (an empty `[proxy] history_hide`), no chip.
        .filter(|c| **c != FilterToggle::HideList || !filter.hide.is_empty())
        .map(|c| (*c, chip_label(filter, *c)))
        .collect();
    // B8: not for the hide list alone (its own chip turns it off).
    let clear = filter
        .narrowed_by_hand()
        .then(|| (FilterToggle::Clear, chip_label(filter, FilterToggle::Clear)));
    let gap_before = |i: usize| -> u16 {
        if i == STATUS_CHIPS {
            2
        } else {
            1
        }
    };
    let chips_width = |v: &[(FilterToggle, String)]| -> u16 {
        v.iter()
            .chain(clear.iter())
            .enumerate()
            .map(|(i, (_, l))| u16::try_from(columns::cells(l)).unwrap_or(0) + gap_before(i))
            .sum()
    };
    while !chips.is_empty() && chips_width(&chips).saturating_add(MIN_TEXT) > bar.width {
        chips.pop();
    }
    let cw = chips_width(&chips).min(bar.width);
    let mut x = bar.x + bar.width - cw;
    let shown: Vec<(FilterToggle, String)> = chips.iter().cloned().chain(clear.clone()).collect();
    for (i, (toggle, label)) in shown.iter().enumerate() {
        let w = u16::try_from(columns::cells(label)).unwrap_or(0);
        x = x.saturating_add(gap_before(i));
        let w = w.min((bar.x + bar.width).saturating_sub(x));
        let r = Rect::new(x, bar.y, w, 1);
        let style = if *toggle == FilterToggle::Clear {
            Style::default().fg(theme.key).add_modifier(Modifier::BOLD)
        } else if filter.is_on(*toggle) {
            Style::default()
                .fg(theme.key)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            theme.muted()
        };
        frame.render_widget(Paragraph::new(Span::styled(label.clone(), style)), r);
        hits.push(
            r,
            HitTarget::Button(Box::new(Action::History(HistoryAction::Filter(*toggle)))),
        );
        x = x.saturating_add(w);
    }

    let text_area = Rect {
        width: bar.width.saturating_sub(cw),
        ..bar
    };
    hits.push(text_area, HitTarget::Button(Box::new(Action::Search)));
    let (prefix, field) = match &p.input {
        Some(Input::Filter(f)) => ("Filter: ".to_owned(), Some(f)),
        Some(Input::Comment(id, f)) => (format!("Comment {id}: "), Some(f)),
        None => (String::new(), None),
    };
    let line = match field {
        Some(f) => {
            let room = usize::from(text_area.width)
                .saturating_sub(columns::cells(&prefix))
                .saturating_sub(1)
                .max(1);
            // Keep the caret visible: show the tail when the text is long.
            let chars: Vec<char> = f.text().chars().collect();
            let start = f.caret().saturating_sub(room);
            let shown: String = chars.iter().skip(start).take(room).collect();
            let caret_x = columns::cells(&prefix)
                + columns::cells(&columns::clean(
                    &chars[start..f.caret().min(chars.len())]
                        .iter()
                        .collect::<String>(),
                ));
            if focused(p, HISTORY, cx) {
                let cx_ = text_area.x + u16::try_from(caret_x).unwrap_or(0);
                if cx_ < text_area.x + text_area.width {
                    frame.set_cursor_position(Position::new(cx_, text_area.y));
                }
            }
            let placeholder = matches!(p.input, Some(Input::Filter(_))) && f.text().is_empty();
            let mut spans = vec![
                Span::styled(prefix, theme.accented()),
                Span::styled(columns::clean(&shown), Style::default().fg(theme.text)),
            ];
            if placeholder {
                spans.push(Span::styled(FILTER_PLACEHOLDER, theme.muted()));
            }
            Line::from(spans)
        }
        None if !filter.text.trim().is_empty() => Line::from(vec![
            Span::styled("Filter: ", theme.muted()),
            Span::styled(
                columns::fit(
                    &columns::clean(&filter.text),
                    text_area.width.saturating_sub(8),
                ),
                Style::default().fg(theme.text),
            ),
        ]),
        None => {
            let key = cx
                .labels
                .primary_compact(&Action::Search, chain)
                .unwrap_or_default();
            Line::from(vec![
                Span::styled(
                    key,
                    Style::default().fg(theme.key).add_modifier(Modifier::BOLD),
                ),
                Span::styled(" filter…", theme.muted()),
            ])
        }
    };
    frame.render_widget(Paragraph::new(line), text_area);
}

fn render_header(
    p: &Proxy,
    cols: &[(HistoryColumn, u16)],
    header: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let (sorted, dir) = p.table.sort();
    let style = Style::default()
        .fg(theme.text_muted)
        .add_modifier(Modifier::BOLD);
    let mut x = header.x + PREFIX;
    let mut spans = vec![Span::raw(" ".repeat(usize::from(PREFIX)))];
    for (i, (c, w)) in cols.iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw(" "));
            x += 1;
        }
        let arrow = if *c == sorted {
            match dir {
                SortDir::Asc => "▲",
                SortDir::Desc => "▼",
            }
        } else {
            ""
        };
        let text = format!("{}{arrow}", c.header());
        let cell_style = if *c == sorted {
            style.fg(theme.text)
        } else {
            style
        };
        spans.push(Span::styled(
            columns::pad(&text, *w, columns::right_aligned(*c)),
            cell_style,
        ));
        if sort_column(*c).is_some() {
            hits.push(
                Rect::new(x, header.y, *w, 1),
                HitTarget::Button(Box::new(Action::History(HistoryAction::SortBy(*c)))),
            );
        }
        x += w;
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), header);
}

pub(crate) fn status_style(s: Option<u16>, theme: &Theme) -> Style {
    let fg = match s {
        Some(200..=299) => theme.ok,
        Some(300..=399) => theme.info,
        Some(400..=499) => theme.warn,
        Some(500..=599) | None => theme.danger,
        Some(_) => theme.text_muted,
    };
    Style::default().fg(fg)
}

pub(crate) fn row_line<'a>(
    r: &hexe_core::history::HistorySummary,
    selected: bool,
    cols: &[(HistoryColumn, u16)],
    theme: &Theme,
) -> Line<'a> {
    row_line_cue(r, selected, true, cols, theme)
}

/// [`row_line`] with the lens list's focus cue (shell.md L6): the selected
/// row of a focused list is the selection bar with an accent `▸`; while the
/// list is not focused (`focused` false) the bar keeps its background in
/// colour with a muted `▸`, and in 16 colours and `none` only the `▸`
/// remains (no reverse bar, so the focused pane's `━` is the one cue).
pub(crate) fn row_line_cue<'a>(
    r: &hexe_core::history::HistorySummary,
    selected: bool,
    focused: bool,
    cols: &[(HistoryColumn, u16)],
    theme: &Theme,
) -> Line<'a> {
    let marked = selected;
    let selected = selected && (focused || !theme.reverse_states());
    let base = if selected {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    // In reverse video a selected row is one colour (theme.md §5).
    let tint = |c| theme.tint(base, c, selected);
    let mut spans = Vec::with_capacity(cols.len() * 2 + 3);
    let marker = if focused {
        tint(theme.accent).add_modifier(Modifier::BOLD)
    } else {
        tint(theme.text_muted)
    };
    spans.push(Span::styled(if marked { "▸" } else { " " }, marker));
    match r.highlight {
        Some(h) => spans.push(Span::styled("●", tint(theme.highlight(h)))),
        None => spans.push(Span::styled(" ", base)),
    }
    spans.push(Span::styled(
        if r.comment.is_some() { "*" } else { " " },
        tint(theme.text_muted),
    ));
    for (i, (c, w)) in cols.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(" ", base));
        }
        let cell = match c {
            HistoryColumn::Host => columns::host_fitted(r, *w),
            _ => columns::cell(*c, r),
        };
        let text = columns::pad(&cell, *w, columns::right_aligned(*c));
        let style = match c {
            HistoryColumn::Status => match status_style(r.status, theme).fg {
                Some(fg) => tint(fg),
                None => base,
            },
            HistoryColumn::Method => base.add_modifier(Modifier::BOLD),
            HistoryColumn::Id | HistoryColumn::Time | HistoryColumn::Duration => {
                tint(if selected {
                    theme.selection_fg
                } else {
                    theme.text_muted
                })
            }
            _ => base,
        };
        spans.push(Span::styled(text, style));
    }
    Line::from(spans)
}

/// Draws the `N new` badge; returns the cells it takes (0 when hidden).
fn render_badge(p: &Proxy, rect: Rect, frame: &mut Frame, hits: &mut HitMap, theme: &Theme) -> u16 {
    let n = p.table.unseen();
    if n == 0 || rect.height < 2 {
        return 0;
    }
    let arrow = match p.table.newest_at_bottom() {
        Some(true) => " ↓",
        Some(false) => " ↑",
        None => "",
    };
    let text = format!(" {} new{arrow} ", crate::ui::compact_count(n));
    let w = u16::try_from(columns::cells(&text)).unwrap_or(0);
    if w + 4 > rect.width {
        return 0;
    }
    // Classic: the bottom border; lens (no bottom border): the header rule,
    // left of any control already at its right end.
    let r = if theme.shell.is_lens() {
        match border::rule_slot(rect, frame.buffer_mut(), w) {
            Some(r) => r,
            None => return 0,
        }
    } else {
        Rect::new(rect.x + rect.width - w - 2, rect.y + rect.height - 1, w, 1)
    };
    frame.render_widget(Paragraph::new(Span::styled(text, theme.active_tab())), r);
    hits.push(
        r,
        HitTarget::Button(Box::new(Action::History(HistoryAction::Newest))),
    );
    w + 2
}

fn message_title(p: &Proxy, pane: usize) -> String {
    let base = if pane == REQUEST {
        "Request"
    } else {
        "Response"
    };
    let Some(l) = p.selected_record() else {
        return base.to_owned();
    };
    let msg = if pane == REQUEST {
        Some(&l.record.request)
    } else {
        l.record.response.as_ref()
    };
    let Some(msg) = msg else {
        return base.to_owned();
    };
    let mut parts = vec![base.to_owned()];
    if pane == RESPONSE {
        if let Some(s) = l.record.summary.status {
            parts.push(s.to_string());
        }
    }
    parts.push(columns::size(msg.len() as u64));
    if pane == RESPONSE {
        if let Some(t) = l.record.summary.timings.total {
            parts.push(columns::took(t));
        }
    }
    parts.join(" · ")
}

/// `title` (`Response · 200 · 101 B · 45ms`) in at most `room` cells:
/// whole ` · ` parts are dropped from the end first, then it is cut.
fn fit_parts(title: &str, room: u16) -> String {
    let mut parts: Vec<&str> = title.split(" · ").collect();
    while parts.len() > 1 {
        let t = parts.join(" · ");
        if columns::cells(&t) <= usize::from(room) {
            return t;
        }
        parts.pop();
    }
    columns::fit(parts.first().copied().unwrap_or_default(), room)
}

/// One muted line summarising a request's reverse enrichment (QA-1246), led by
/// `derived ·` so it reads as computed-from-history, not verified fact.
fn enrich_summary(enrich: &hexe_core::graph::view::EntityEnrichment) -> String {
    let joined = enrich
        .lines
        .iter()
        .map(|a| columns::clean(&a.text))
        .collect::<Vec<_>>()
        .join(" · ");
    format!("derived · {joined}")
}

/// The border caveat of a message shown cut to [`super::VIEW_LIMIT`].
pub(crate) fn truncation_caveat(len: usize) -> Option<String> {
    (len > super::VIEW_LIMIT).then(|| {
        format!(
            "Showing first {} of {}",
            columns::size(super::VIEW_LIMIT as u64),
            columns::size(len as u64)
        )
    })
}

fn render_message(
    p: &Proxy,
    index: TabId,
    pane: usize,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if cx.theme.shell.is_lens() {
        super::lens_render::render_message(p, index, pane, rect, frame, hits, cx);
        return;
    }
    let theme = cx.theme;
    let is_focused = focused(p, pane, cx);
    let record = p.selected_record();
    // R2: Raw | Render chips on the Response pane's top border once there
    // is a response; the title gives way to them.
    let chips = pane == RESPONSE
        && p.render.enabled()
        && record.is_some_and(|l| l.record.response.is_some());
    let editor = record.and_then(|l| {
        if pane == REQUEST {
            Some(&l.request)
        } else {
            l.response.as_ref()
        }
    });
    // The editor's status and the host's caveat, known before the block so
    // the lens rule can mark a caveat on an unfocused pane (shell.md L9).
    let shown = (!chips || !p.render.rendering())
        .then(|| editor.zip(record))
        .flatten()
        .map(|(ed, l)| {
            let full = if pane == REQUEST {
                Some(l.record.request.len())
            } else {
                l.record.response.as_ref().map(|m| m.len())
            };
            (ed.status(), full.and_then(truncation_caveat))
        });
    let caveat = shown
        .as_ref()
        .is_some_and(|(st, c)| border::has_caveat(st, c.as_slice()));
    let mut title = message_title(p, pane);
    if chips {
        // Corners, the title's padding (and focus marker), a gap each side.
        let pad = if is_focused { 7 } else { 5 };
        let pad = pad + crate::tools::caveat_mark_width(caveat, is_focused, theme);
        title = fit_parts(&title, rect.width.saturating_sub(CHIPS_WIDTH + pad));
    }
    let block = pane_block_marked(&title, is_focused, caveat, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let chain = p.pane_chain(pane);
    if chips {
        chips_on_border(&p.render, rect, frame, hits, theme);
        if p.render.rendering() {
            let content = Rect {
                x: inner.x.saturating_add(1),
                width: inner.width.saturating_sub(1),
                ..inner
            };
            render_view::draw::body(&p.render, content, &chain, frame, hits, cx);
            render_view::draw::selection_status(&p.render, rect, frame, theme);
            return;
        }
    }

    let selected = p.table.selected_id();
    if let (Some(ed), Some((status, caveat))) = (editor, shown) {
        // Line numbers are off: one cell of padding from the border.
        let mut content = Rect {
            x: inner.x.saturating_add(1),
            width: inner.width.saturating_sub(1),
            ..inner
        };
        // QA-1246: a muted "derived" reverse-enrichment line above the request
        // editor (open ports on the host, param cross-refs, a JWT cookie,
        // lineage), so it shows without opening the Graph view.
        if pane == REQUEST && content.height > 2 {
            if let Some(enrich) = p.enrichment() {
                let line = enrich_summary(enrich);
                let r = Rect {
                    height: 1,
                    ..content
                };
                frame.render_widget(
                    Paragraph::new(Span::styled(columns::fit(&line, r.width), theme.muted())),
                    r,
                );
                content = Rect {
                    y: content.y.saturating_add(1),
                    height: content.height.saturating_sub(1),
                    ..content
                };
            }
        }
        let view = ed.render(content, frame.buffer_mut(), theme, is_focused);
        if is_focused {
            if let Some(pos) = view.cursor {
                frame.set_cursor_position(pos);
            }
        }
        hits.note(index, pane, LayoutNote::Editor(view));
        border::editor_status(
            &status,
            caveat,
            is_focused,
            rect,
            frame.buffer_mut(),
            hits,
            theme,
        );
        return;
    }
    let lines: Vec<Filled> = match (selected, record) {
        (Some(_), Some(l)) => vec![
            super::Proxy::outcome_line(&l.record).into(),
            super::Proxy::recorded_line(&l.record).into(),
        ],
        (Some(id), None) if p.load_error.as_ref().is_some_and(|(e, _)| *e == id) => vec![
            format!("Cannot show {id}").into(),
            columns::clean(p.load_error.as_ref().map_or("", |(_, e)| e.as_str())).into(),
        ],
        (Some(id), None) => vec![format!("Loading {id}…").into()],
        (None, _) => PANES
            .get(pane)
            .map(|s| {
                s.empty
                    .iter()
                    .map(|l| fill_marked(l, &chain, &cx.labels, &cx.values))
                    .collect::<Vec<Filled>>()
            })
            .unwrap_or_default(),
    };
    empty_state(&lines, inner, frame, theme);
}
