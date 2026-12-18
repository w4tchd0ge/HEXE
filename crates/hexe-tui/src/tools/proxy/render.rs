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

use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use super::actions::{FilterToggle, HistoryAction, StatusClass};
use super::columns::{self};
use super::{Input, Proxy, View, HISTORY, PANES, REQUEST, RESPONSE, SLOT_ROWS};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::shell::context_line::{
    Badge, BadgeKind, ContextLine, Count, Crumb, Field, FilterSlot, QuickChip,
};
use crate::shell::lens::{Lens, LensView};
use crate::theme::Theme;
use crate::tools::tab::TabId;
use crate::tools::{fill_marked, Filled, RenderCx, ToolView};

/// The context line's quick filters (lens, mocks 1 and 3): the status
/// group, `static`, `scope`, `assets` (the hide list, B8), then `params`
/// and `mime:` while they are set. `assets` stands after `scope`: idle
/// lasting chips give way in line order, and the chip that turns the
/// default filter back on must be the last of them to go.
const LENS_CHIPS: [FilterToggle; 11] = [
    FilterToggle::Status(StatusClass::Success),
    FilterToggle::Status(StatusClass::Redirect),
    FilterToggle::Status(StatusClass::ClientError),
    FilterToggle::Status(StatusClass::ServerError),
    FilterToggle::HideStatic,
    FilterToggle::InScope,
    FilterToggle::HideList,
    FilterToggle::HasParams,
    FilterToggle::MimeNext,
    FilterToggle::Since,
    FilterToggle::Last,
];

/// Chips in the status group (2 spaces after it).
const STATUS_CHIPS: usize = 4;

/// Placeholder of the empty filter field.
const FILTER_PLACEHOLDER: &str = "text, or host: status: since:";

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
        // `params`, `mime:`, `since:` and `last:` are chips only while
        // set (mock 1 shows
        // `static scope`; an unset `mime:all` says nothing); their palette
        // rows and the filter keys reach them otherwise.
        .filter(|c| {
            !matches!(
                c,
                FilterToggle::HasParams
                    | FilterToggle::MimeNext
                    | FilterToggle::Since
                    | FilterToggle::Last
            ) || filter.is_on(**c)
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

/// The open filter field, if the field open is the filter.
fn filter_input(p: &Proxy) -> Option<&super::filter::LineInput> {
    match &p.input {
        Some(Input::Filter(f)) => Some(f),
        _ => None,
    }
}

/// Draws the filter note (E9) at the top of `area` when there is one;
/// the rest is the list's. Shared with Traffic › all.
pub(crate) fn filter_note_row(
    filter: &super::filter::HistoryFilter,
    input: Option<&super::filter::LineInput>,
    chain: &[Context],
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) -> Rect {
    let Some(note) = super::filter_note::note(filter, input) else {
        return area;
    };
    let key = cx.labels.primary_compact(&Action::FocusNext, chain);
    super::filter_note::draw(&note, area, frame, hits, cx.theme, key.as_deref())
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
    let (_, body) = Proxy::split(area);
    // Lens (U2): the strip's row is the context line.
    match p.view {
        View::Intercept => {
            super::intercept_render::render(&p.intercept, index, body, frame, hits, cx);
        }
        View::History => render_history_view(p, index, area, frame, hits, cx),
        View::WebSockets => super::websockets::render(&p.ws, index, body, frame, hits, cx),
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
    render_history_lens(p, index, area, frame, hits, cx);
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
    crate::tools::note_gutters(hits, index, area, &gutters);
    crate::tools::peek::note_columns(hits, index, &r, area, p.traffic.exchange);
    // E3: the layout's tree (rule 10) and its nodes in the layout map.
    let tree = crate::tools::traffic_layout::build(
        &p.traffic,
        &r,
        &crate::tools::traffic_layout::TreeCx {
            view: "proxy",
            context: crate::keymap::Context::Proxy,
            list_focused: focused(p, HISTORY, cx),
            exchange_focused: focused(p, REQUEST, cx) || focused(p, RESPONSE, cx),
        },
    );
    crate::tools::traffic_layout::place(hits, &tree.ids, &r, &gutters);
    if r.list.area() > 0 {
        render_history(p, index, r.list, frame, hits, cx);
    }
    if let Some(lower) = r.below.filter(|_| !p.traffic.exchange) {
        // E3: the pair under the list, request │ response (stacked when
        // narrow), focusable like the exchange column.
        hits.note(index, super::SLOT_PREVIEW, LayoutNote::Area(lower));
        render_message(p, index, REQUEST, r.request, frame, hits, cx);
        render_message(p, index, RESPONSE, r.response, frame, hits, cx);
        crate::shell::draw_separator(frame.buffer_mut(), r.request, r.response, cx.theme);
        return;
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

/// `rect` (a pane's `inner`) without its content padding: one cell on the
/// left only, where the separator or the screen edge is the edge
/// (shell.md L5).
pub(crate) fn padded(rect: Rect, _theme: &Theme) -> Rect {
    Rect {
        x: rect.x.saturating_add(1),
        width: rect.width.saturating_sub(1),
        ..rect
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
    let inner = {
        frame.render_widget(ratatui::widgets::Block::default().style(theme.base()), rect);
        rect
    };
    let chain = p.pane_chain(HISTORY);
    let t = &p.table;

    // Nothing recorded yet (or no engine): the onboarding empty state.
    // The hide list alone (on by default, B8) hides nothing of nothing.
    let empty_history = p.history_empty();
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

    // U3: the path-first Traffic list (no padding: the marker is the
    // first cell, as in the brief's mocks).
    let empty = body_empty_lines(p, cx, &chain);
    // E9: an error, completions or a hint under the filter line.
    let inner = filter_note_row(&t.filter, filter_input(p), &chain, inner, frame, hits, cx);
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
        FilterToggle::MimeNext | FilterToggle::Since | FilterToggle::Last => {
            f.value_label(c).unwrap_or_default()
        }
        FilterToggle::Clear => "clear".into(),
        FilterToggle::Reset => "reset".into(),
    }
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

/// One muted line summarising a request's reverse enrichment (QA-1246), led by
/// `derived ·` so it reads as computed-from-history, not verified fact.
pub(super) fn enrich_summary(enrich: &hexe_core::graph::view::EntityEnrichment) -> String {
    let joined = enrich
        .lines
        .iter()
        .map(|a| columns::clean(&a.text))
        .collect::<Vec<_>>()
        .join(" · ");
    format!("derived · {joined}")
}

/// The lens rule's note on a message shown cut to [`super::VIEW_LIMIT`]
/// (QA-2751; the size is in the rule's meta already).
pub(crate) fn truncation_note(len: usize) -> Option<String> {
    (len > super::VIEW_LIMIT)
        .then(|| format!("Showing first {}", columns::size(super::VIEW_LIMIT as u64)))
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
    super::lens_render::render_message(p, index, pane, rect, frame, hits, cx);
}
