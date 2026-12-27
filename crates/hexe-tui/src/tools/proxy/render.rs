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
use super::{Input, Proxy, View, HISTORY, PANES, REQUEST, RESPONSE};
use crate::action::Action;
use crate::editor::Editor;
use crate::hit::HitMap;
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
/// `mime:`, `since:`, `last:`, `marked` and `with a note` while they are
/// set. `assets` stands after `scope`: idle
/// lasting chips give way in line order, and the chip that turns the
/// default filter back on must be the last of them to go.
const LENS_CHIPS: [FilterToggle; 13] = [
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
    FilterToggle::Marked,
    FilterToggle::Noted,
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
            // Where the shown message goes; with nothing held, where the
            // proxy listens. How many are held is the top bar's to say.
            let text = match p.intercept.current_summary() {
                // Cut: the line drops a crumb that does not fit whole.
                Some(s) => columns::fit(&columns::clean(&s.target.to_string()), 48),
                None => format!("proxy {}", columns::clean(cx.values.listener)),
            };
            line.crumbs.push(Crumb { text, action: None });
            line
        }
        View::WebSockets => {
            let mut line = super::websockets::context_line(&p.ws, cx);
            if cx.side_page {
                line.switcher = None;
                line.rail = true;
            }
            line.chips
                .extend(super::page::back_chip(&p.traffic.page, cx.level));
            line
        }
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

/// Traffic › `proxy`.
fn history_line<'a>(p: &'a Proxy, cx: &RenderCx) -> ContextLine<'a> {
    let mut line = ContextLine::lens(Lens::Traffic, Some(LensView::Proxy));
    // U3: the folded constant columns (from the cached facets).
    (line.crumbs, line.crumbs_held) = super::page::line_crumbs(&p.table, &p.folds(), cx.side_page);
    if cx.side_page {
        // §19: the page has the views and the chips that filter.
        line.switcher = None;
        line.rail = true;
    }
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
    line.steady = true;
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
                    | FilterToggle::Marked
                    | FilterToggle::Noted
            ) || filter.is_on(**c)
        })
        .filter(|c| !cx.side_page || !super::page::has(**c))
        // B8: no hide list (an empty `[proxy] history_hide`), no chip.
        .filter(|c| **c != FilterToggle::HideList || !filter.hide.is_empty())
        .enumerate()
        .map(|(i, c)| {
            let mut chip = QuickChip::filter(
                lens_chip_label(filter, *c),
                filter.is_on(*c),
                Action::History(HistoryAction::Filter(*c)),
            );
            chip.count = super::page::chip_rows(*c, &p.table);
            if cx.side_page {
                return chip.lasting();
            }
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
        line.chips.push(
            QuickChip::command(
                chip_label(filter, FilterToggle::Clear),
                Action::History(HistoryAction::Filter(FilterToggle::Clear)),
            )
            .passing(),
        );
    }
    line.chips
        .extend(super::page::back_chip(&p.traffic.page, cx.level));
    if cx.side_page && p.traffic.pair_shown() && p.table.selected_id().is_some() {
        line.chips.extend(super::page::word_chips(&p.table));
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
            let m = super::intercept_render::model(&p.intercept, index, body, cx);
            super::intercept_render::draw(&m, frame, hits, cx);
        }
        View::History => render_history_view(p, index, area, frame, hits, cx),
        View::WebSockets => super::websockets::render(&p.ws, index, body, frame, hits, cx),
    }
}

/// Draws the history view (U4, ST5): the list over the whole body, the
/// peek under it when open, or an opened exchange's request │ response,
/// all from the Traffic tree ([`crate::tools::traffic_view`]).
fn render_history_view(
    p: &Proxy,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let (_, body) = Proxy::split(area);
    let rects = p.lens_rects_at(area, cx.level, cx.side_page);
    let src = p.traffic_src(index);
    let list = list_look(p, cx);
    let m = crate::tools::traffic_view::model(&src, list, area, body, rects, cx);
    crate::tools::traffic_view::draw(&m, frame, hits, cx);
}

/// The list's texts for this frame: the onboarding lines while nothing is
/// recorded, the body's lines instead of rows, the filter note and what
/// the empty panes say.
fn list_look(p: &Proxy, cx: &RenderCx) -> crate::tools::traffic_view::ListLook {
    let chain = p.pane_chain(HISTORY);
    let t = &p.table;
    // Nothing recorded yet (or no engine): the onboarding empty state.
    // The hide list alone (on by default, B8) hides nothing of nothing.
    let onboarding = (p.history_empty() && p.input.is_none()).then(|| {
        let mut lines: Vec<Filled> = match cx.values.proxy_down {
            // CQ-3: a stopped proxy owns no address to point a browser at
            // (another program, or another hexe, may hold that port).
            Some(why) => super::stopped_lines(why, cx.values.listener, cx.values.ca_path),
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
        lines
    });
    let filter_note = super::filter_note::note(&t.filter, filter_input(p))
        .map(|n| (n, cx.labels.primary_compact(&Action::FocusNext, &chain)));
    crate::tools::traffic_view::ListLook {
        onboarding,
        empty: body_empty_lines(p, cx, &chain),
        filter_note,
        pane_empty: [PANES[REQUEST].empty, PANES[RESPONSE].empty],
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
        FilterToggle::Marked => "marked".into(),
        FilterToggle::Noted => "with a note".into(),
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

/// The lens rule's note on a message whose viewer `ed` holds a part of it
/// (QA-2751; the size is in the rule's meta already).
pub(crate) fn truncation_note(ed: &Editor) -> Option<String> {
    let shown = ed.message();
    // The decoded view's own label says where it is cut.
    (shown.is_cut() && !shown.body_is_decoded())
        .then(|| format!("Showing first {}", columns::size(shown.len() as u64)))
}

/// The border caveat of a message of `len` bytes whose viewer `ed` holds a
/// part of it.
pub(crate) fn truncation_caveat(ed: &Editor, len: usize) -> Option<String> {
    let shown = ed.message();
    (shown.is_cut() && !shown.body_is_decoded()).then(|| {
        format!(
            "Showing first {} of {}",
            columns::size(shown.len() as u64),
            columns::size(len as u64)
        )
    })
}
