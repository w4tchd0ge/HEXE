//! Drawing the Logger. Pure: reads the tool, writes the frame and the hit
//! map (rows, headers, chips, the badge and the border buttons, plus
//! layout feedback).
//!
//! Log pane, inside its border (1 cell of padding left and right):
//!
//! ```text
//! ┏ ▸ Log · 12 of 340 · paused · 3 left out ━━━━━━━━━━━━━━ resume  clear… ━┓
//! ┃ Filter: method:post     proxy recast ritual  2xx 3xx 4xx 5xx  scope clear ┃
//! ┃    #▲ UTC      Tool     Method Host         URL                   Status ┃
//! ┃ ▸  12 12:01:33 Recast POST   shop.test    /login                   302 ┃
//! ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ 3 new ↓ ━┛
//! ```
//!
//! The message panes are Proxy history's (read-only editors, status in the
//! bottom border).

use ratatui::layout::Rect;
use ratatui::Frame;

use super::actions::{LoggerCmd, SourceChip};
use super::{Input, Logger, LOG, PANES, REQUEST, RESPONSE, SLOT_ROWS};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::shell::context_line::{
    Badge, BadgeKind, ChipLabel, ContextLine, Count, Field, FilterSlot, QuickChip,
};
use crate::shell::lens::{Lens, LensView};
use crate::tools::proxy::actions::{FilterToggle, HistoryAction, StatusClass};
use crate::tools::proxy::columns;
use crate::tools::proxy::filter::HistoryFilter;
use crate::tools::proxy::render::{chip_label, empty_state, truncation_caveat};
use crate::tools::proxy::Proxy;
use crate::tools::tab::TabId;
use crate::tools::{border, fill_marked, Filled, RenderCx, ToolView};

/// A filter-bar chip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Chip {
    /// A tool.
    Source(SourceChip),
    /// A status class.
    Status(StatusClass),
    /// A quick toggle with no chip of its own (hide static, params, scope,
    /// MIME): shown only while on, so an active filter is never invisible.
    Toggle(FilterToggle),
    /// Clear every filter.
    Clear,
}

impl Chip {
    fn action(self) -> Action {
        match self {
            Self::Source(c) => Action::Logger(LoggerCmd::Source(c)),
            Self::Status(s) => Action::History(HistoryAction::Filter(FilterToggle::Status(s))),
            Self::Toggle(t) => Action::History(HistoryAction::Filter(t)),
            Self::Clear => Action::History(HistoryAction::Filter(FilterToggle::Clear)),
        }
    }

    fn label(self, f: &HistoryFilter) -> String {
        match self {
            Self::Source(c) => c.label().to_owned(),
            Self::Status(s) => s.label().to_owned(),
            Self::Toggle(t) => chip_label(f, t),
            Self::Clear => "clear".to_owned(),
        }
    }

    /// Chip group: a group change puts two spaces before the chip.
    fn group(self) -> u8 {
        match self {
            Self::Source(_) => 0,
            Self::Status(_) => 1,
            Self::Toggle(_) => 2,
            // `clear` follows the last chip with one space.
            Self::Clear => u8::MAX,
        }
    }
}

/// Source chips always shown (ffuf because a discovered-URL replay logs
/// `tool:ffuf` rows; QA-194).
const SOURCES: [SourceChip; 4] = [
    SourceChip::Proxy,
    SourceChip::Recast,
    SourceChip::Ritual,
    SourceChip::Ffuf,
];

/// Sources whose chip shows once the Logger has seen a row of theirs
/// ([`Logger::has_rows_from`]; QA-2910: a quick scan's probes are rows
/// like any other), or while it is on. `source:` terms accept them
/// either way (docs/ux/logger.md §10 #13).
const LATE_SOURCES: [SourceChip; 2] = [SourceChip::Scanner, SourceChip::Extension];

/// Status chips.
const STATUSES: [StatusClass; 4] = [
    StatusClass::Success,
    StatusClass::Redirect,
    StatusClass::ClientError,
    StatusClass::ServerError,
];

/// Palette-only quick toggles, shown as chips while on.
const TOGGLES: [FilterToggle; 6] = [
    FilterToggle::HideStatic,
    FilterToggle::HasParams,
    FilterToggle::InScope,
    FilterToggle::MimeNext,
    FilterToggle::Since,
    FilterToggle::Last,
];

/// Placeholder of the empty filter field.
const FILTER_PLACEHOLDER: &str = "text, host: method: status: source:";

/// Draws the three panes.
pub fn render(
    l: &Logger,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    render_lens(l, index, area, frame, hits, cx);
}

/// The lens Logger (U4): the log over the whole body, the peek under it
/// when open, or an opened exchange's request │ response.
fn render_lens(
    l: &Logger,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    hits.note(index, super::SLOT_BODY, LayoutNote::Area(area));
    let r = l.lens_rects_at(area, cx.level);
    for (pane, rect) in [(LOG, r.list), (REQUEST, r.request), (RESPONSE, r.response)] {
        if rect.area() > 0 {
            hits.push(rect, HitTarget::Pane { tool: index, pane });
        }
    }
    let gutters = crate::tools::peek::lens_gutters(&r, area);
    crate::tools::note_gutters(hits, index, area, &gutters);
    crate::tools::peek::note_columns(hits, index, &r, area, l.traffic.exchange);
    // E3: the layout's tree (rule 10) and its nodes in the layout map.
    let shows = |pane: usize| cx.show_focus && l.panes.focus() == pane;
    let tree = crate::tools::traffic_layout::build(
        &l.traffic,
        &r,
        &crate::tools::traffic_layout::TreeCx {
            view: "all",
            context: crate::keymap::Context::Logger,
            list_focused: shows(LOG),
            exchange_focused: shows(REQUEST) || shows(RESPONSE),
        },
    );
    crate::tools::traffic_layout::place(hits, &tree.ids, &r, &gutters);
    if r.list.area() > 0 {
        render_log(l, index, r.list, frame, hits, cx);
    }
    if let Some(lower) = r.below.filter(|_| !l.traffic.exchange) {
        // E3: the pair under the log, request │ response (stacked when
        // narrow), focusable like the exchange column.
        hits.note(index, super::SLOT_PREVIEW, LayoutNote::Area(lower));
        render_message_lens(l, index, REQUEST, r.request, frame, hits, cx);
        render_message_lens(l, index, RESPONSE, r.response, frame, hits, cx);
        crate::shell::draw_separator(frame.buffer_mut(), r.request, r.response, cx.theme);
        return;
    }
    if l.traffic.exchange {
        render_message_lens(l, index, REQUEST, r.request, frame, hits, cx);
        render_message_lens(l, index, RESPONSE, r.response, frame, hits, cx);
        crate::shell::draw_separator(frame.buffer_mut(), r.request, r.response, cx.theme);
        return;
    }
    if let Some(col) = r.column {
        // U5: the exchange column, request above response (L4).
        hits.note(index, super::SLOT_PREVIEW, LayoutNote::Area(col));
        render_message_lens(l, index, REQUEST, r.request, frame, hits, cx);
        render_message_lens(l, index, RESPONSE, r.response, frame, hits, cx);
        crate::shell::draw_separator(frame.buffer_mut(), r.list, col, cx.theme);
        return;
    }
    let Some(rect) = r.peek else { return };
    let subject = l.loaded.as_ref().map(|x| crate::tools::peek::Subject {
        summary: &x.record.summary,
        request: &x.request,
        response: x.response.as_ref(),
        now: cx.now,
    });
    let empty: Vec<String> = match l.table.selected_id() {
        None => vec!["No request selected".to_owned()],
        Some(id) if l.load_error.as_ref().is_some_and(|(e, _)| *e == id) => vec![
            format!("Cannot show {id}"),
            columns::clean(l.load_error.as_ref().map_or("", |(_, e)| e.as_str())),
        ],
        Some(id) => vec![format!("Loading {id}…")],
    };
    let drawn = crate::tools::peek::render(
        &l.traffic.peek,
        subject,
        &empty,
        &l.traffic.fold,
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

/// A lens message pane of an opened exchange (U4): the header-corrected
/// rule (`Request · 276 B`, `Response · 194 B · 2 ms`, the status only
/// while line 1 is off screen), the request's `brief  raw  hex` switch,
/// the brief view or the editor.
fn render_message_lens(
    l: &Logger,
    index: TabId,
    pane: usize,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    use crate::tools::peek::{self, MsgView};
    let theme = cx.theme;
    let is_focused = focused(l, pane, cx);
    let record = l.shown_record();
    let editor = record.and_then(|r| {
        if pane == REQUEST {
            Some(&r.request)
        } else {
            r.response.as_ref()
        }
    });
    let brief = pane == REQUEST && l.traffic.req_view == MsgView::Brief;
    let shown = editor.zip(record).map(|(ed, r)| {
        let full = if pane == REQUEST {
            Some(r.record.request.len())
        } else {
            r.record.response.as_ref().map(|m| m.len())
        };
        (ed.status(), full.and_then(truncation_caveat))
    });
    let caveat = !brief
        && shown
            .as_ref()
            .is_some_and(|(st, c)| border::has_caveat(st, c.as_slice()));
    let name = if pane == REQUEST {
        "Request"
    } else {
        "Response"
    };
    // L18: the status only while line 1 is off screen.
    let status = record
        .filter(|r| pane == RESPONSE && r.record.response.is_some())
        .filter(|_| editor.is_some_and(|e| !e.at_top()))
        .and_then(|r| peek::status_of(&r.record.summary, editor));
    let code = status.as_ref().map(|(c, _)| *c);
    let titles = match record {
        Some(r) if pane == REQUEST => {
            peek::rule_titles(name, None, Some(r.record.request.len() as u64), None)
        }
        Some(r) => match r.record.response.as_ref() {
            Some(m) => {
                // E6: while the viewer shows decoded bytes the rule says so.
                let label = l.decoded.label(Some(m));
                crate::tools::decoded::names(
                    name,
                    label,
                    theme.glyphs == crate::shell::glyphs::Glyphs::Plain,
                )
                .iter()
                .flat_map(|n| {
                    peek::rule_titles(
                        n,
                        status.clone(),
                        Some(m.len() as u64),
                        peek::response_took(&r.record.summary, true),
                    )
                })
                .collect()
            }
            None => vec![name.to_owned()],
        },
        None => vec![name.to_owned()],
    };
    let switch: Vec<(&str, Action, bool)> = if pane == REQUEST && editor.is_some() {
        l.traffic.req_view.items().to_vec()
    } else if pane == RESPONSE && editor.is_some() {
        // E6: the bytes as received, or the decoded view of them.
        let decoded = l.traffic.resp_decoded;
        vec![
            ("raw", Action::ResponseDecoded(false), !decoded),
            (
                crate::tools::decoded::SWITCH,
                Action::ResponseDecoded(true),
                decoded,
            ),
        ]
    } else {
        Vec::new()
    };
    // E6: `decoded` where the rule has the room, the label first.
    let switch = crate::tools::decoded::fit_switch(
        switch,
        &titles,
        pane == RESPONSE && l.traffic.resp_decoded,
        |sw| peek::title_room(sw, is_focused, caveat, rect, theme),
    );
    // U5: the comment is on the exchange header, not in the rule; E3: the
    // pair at the bottom has no exchange header, so its request rule
    // carries it.
    let comment = record
        .filter(|_| pane == REQUEST && l.traffic.pair_shown())
        .and_then(|x| x.record.summary.comment.as_deref());
    let inner = peek::message_rule(
        &titles, &switch, is_focused, caveat, comment, rect, frame, hits, theme,
    );
    peek::paint_status(code, rect, frame.buffer_mut(), theme);
    let chain = l.pane_chain(pane);
    // L5: content starts one cell in; numbered lines (U5) put their gutter
    // in that cell budget instead (mock 5: `  1 POST …` from the edge).
    let numbered = !brief && editor.is_some_and(|e| e.options().line_numbers);
    let pad = u16::from(!numbered);
    let content = Rect {
        x: inner.x.saturating_add(pad),
        width: inner.width.saturating_sub(pad),
        ..inner
    };
    if let (Some(ed), Some((status, caveat))) = (editor, shown) {
        if brief {
            let d = crate::tools::brief::draw(
                ed,
                &l.traffic.fold,
                l.traffic.req_scroll,
                content,
                frame.buffer_mut(),
                theme,
            );
            if let Some(r) = d.fold {
                hits.push(
                    r,
                    HitTarget::Button(Box::new(Action::View(crate::action::ViewCmd::Raw))),
                );
            }
            return;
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
    let selected = l.table.selected_id();
    let lines: Vec<Filled> = match (selected, record) {
        (Some(_), Some(r)) => vec![
            Proxy::outcome_line(&r.record).into(),
            Proxy::recorded_line(&r.record).into(),
        ],
        (Some(id), None) if l.load_error.as_ref().is_some_and(|(e, _)| *e == id) => vec![
            format!("Cannot show {id}").into(),
            columns::clean(l.load_error.as_ref().map_or("", |(_, e)| e.as_str())).into(),
        ],
        (Some(id), None) => vec![format!("Loading {id}…").into()],
        (None, _) => PANES
            .get(pane)
            .map(|s| {
                s.empty
                    .iter()
                    .map(|line| fill_marked(line, &chain, &cx.labels, &cx.values))
                    .collect::<Vec<Filled>>()
            })
            .unwrap_or_default(),
    };
    empty_state(&lines, inner, frame, theme);
}

fn focused(l: &Logger, pane: usize, cx: &RenderCx) -> bool {
    cx.show_focus && l.panes.focus() == pane
}

/// The paused marker in the title (drawn in `warn`).
const PAUSED: &str = "paused";

/// The empty log's teaching lines (nothing logged, cleared, or paused).
fn empty_lines(l: &Logger, chain: &[Context], cx: &RenderCx) -> Vec<Filled> {
    let fill = |s: &str| fill_marked(s, chain, &cx.labels, &cx.values);
    if l.is_paused() {
        let n = l.missed();
        let s = if n == 1 { "" } else { "s" };
        return vec![
            fill("Logging paused"),
            fill(&format!("{n} request{s} left out so far")),
            fill("{logger.pause_toggle} resumes"),
        ];
    }
    if l.cleared() {
        return vec![
            fill("Log cleared"),
            fill("New requests from every tool appear here"),
            fill("Right-click › Show cleared and paused requests"),
        ];
    }
    PANES[LOG].empty.iter().map(|s| fill(s)).collect()
}

fn render_log(
    l: &Logger,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let is_focused = focused(l, LOG, cx);
    // Lens (U2, shell.md L7): no rule; the context line carries the count,
    // the filter, the chips, pause / clear and the `paused` state.
    let inner = rect;
    let chain = l.pane_chain(LOG);
    let t = &l.table;

    let empty_log = l.log_empty();
    if empty_log && l.input.is_none() {
        empty_state(&empty_lines(l, &chain, cx), inner, frame, theme);
        return;
    }

    // U3: the path-first Traffic list.
    let empty = body_empty_lines(l, cx, &chain);
    // E9: an error, completions or a hint under the filter line.
    let field = match &l.input {
        Some(Input::Filter(f)) => Some(f),
        _ => None,
    };
    let inner = crate::tools::proxy::render::filter_note_row(
        &t.filter, field, &chain, inner, frame, hits, cx,
    );
    let body = crate::tools::proxy::lens_list::render(
        &crate::tools::proxy::lens_list::LOGGER_SET,
        &l.lens,
        &l.hidden,
        t,
        (index, LOG),
        is_focused,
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
fn body_empty_lines(l: &Logger, cx: &RenderCx, chain: &[Context]) -> Option<Vec<String>> {
    let t = &l.table;
    if let Some(e) = t.error() {
        return Some(vec!["Log unavailable".to_owned(), columns::clean(e)]);
    }
    match t.matched() {
        None => Some(vec!["Loading the log…".to_owned()]),
        Some(0) => {
            let hidden = t.total().unwrap_or(0);
            let clear = cx
                .labels
                .primary_full(
                    &Action::History(HistoryAction::Filter(FilterToggle::Clear)),
                    chain,
                )
                .map_or_else(
                    || "palette: Clear history filters".to_owned(),
                    |k| format!("{k} clears filters"),
                );
            let s = if hidden == 1 { "" } else { "s" };
            Some(vec![
                "No matching requests".to_owned(),
                format!("{hidden} request{s} hidden by the filter"),
                clear,
            ])
        }
        Some(_) => None,
    }
}

/// Traffic › `all` on the lens context line (U2): the filter, the source,
/// status and toggle chips (the ones that are on, and `clear`, stay last),
/// `pause` / `clear…`, the `N new` and `paused` badges and the count.
pub(super) fn context_line<'a>(l: &'a Logger, cx: &RenderCx) -> ContextLine<'a> {
    let mut line = ContextLine::lens(Lens::Traffic, Some(LensView::All));
    // U3: the folded constant columns (from the cached facets).
    line.crumbs = crate::tools::proxy::lens_list::crumbs(&l.folds());
    let chain = l.pane_chain(LOG);
    let key = cx
        .labels
        .primary_compact(&Action::Search, &chain)
        .unwrap_or_else(|| "/".to_owned());
    let filter = &l.table.filter;
    let focused = focused(l, LOG, cx);
    let field = |f: &'a crate::tools::proxy::filter::LineInput| Field::Line(f);
    line.filter = Some(match &l.input {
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
    let shown = chips(l);
    // QA-1624: the source chips read like a second view switcher beside
    // `proxy`; a muted `from` says they filter by tool.
    let sources = shown
        .iter()
        .take_while(|c| matches!(c, Chip::Source(_)))
        .count();
    if sources > 0 {
        line.chip_label = Some(ChipLabel {
            text: "from",
            chips: sources,
        });
    }
    line.chip_fold = true;
    line.chips = (0..shown.len())
        .filter_map(|i| shown.get(i).map(|c| (i, *c)))
        .map(|(i, c)| {
            let on = chip_on(filter, c);
            QuickChip {
                label: c.label(filter),
                on,
                sticky: on || c == Chip::Clear,
                command: c == Chip::Clear,
                lasting: false,
                held: false,
                // Two cells between groups, as in the classic bar.
                group: gap_before(&shown, i) == 2,
                action: c.action(),
            }
        })
        .collect();
    let pause = if l.is_paused() { "resume" } else { "pause" };
    for (label, cmd) in [
        (pause, LoggerCmd::TogglePause),
        ("clear…", LoggerCmd::Clear),
    ] {
        line.chips.push(QuickChip {
            label: label.to_owned(),
            on: false,
            sticky: false,
            command: true,
            lasting: false,
            held: false,
            group: false,
            action: Action::Logger(cmd),
        });
    }
    let t = &l.table;
    if l.is_paused() {
        let n = l.missed();
        let text = if n > 0 {
            format!("{PAUSED} · {n} left out")
        } else {
            PAUSED.to_owned()
        };
        line.badges.push(Badge {
            text,
            kind: BadgeKind::Warn,
            action: Some(Action::Logger(LoggerCmd::TogglePause)),
        });
    }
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

fn chip_on(f: &HistoryFilter, c: Chip) -> bool {
    match c {
        Chip::Source(s) => f.sources().contains(&s.source()),
        Chip::Status(s) => f.is_on(FilterToggle::Status(s)),
        Chip::Toggle(t) => f.is_on(t),
        Chip::Clear => false,
    }
}

/// The filter bar's chips, before any are dropped for width: the source
/// chips, the status chips, the palette-only toggles that are on, then
/// `clear` while a filter is active.
fn chips(l: &Logger) -> Vec<Chip> {
    let f = &l.table.filter;
    let mut v: Vec<Chip> = SOURCES.into_iter().map(Chip::Source).collect();
    v.extend(
        LATE_SOURCES
            .into_iter()
            .filter(|s| l.has_rows_from(*s) || f.sources().contains(&s.source()))
            .map(Chip::Source),
    );
    v.extend(STATUSES.into_iter().map(Chip::Status));
    v.extend(
        TOGGLES
            .into_iter()
            .map(Chip::Toggle)
            .filter(|c| chip_on(f, *c)),
    );
    if f.is_active() {
        v.push(Chip::Clear);
    }
    v
}

/// Cells before chip `i` of `v` (two at a group change, else one).
fn gap_before(v: &[Chip], i: usize) -> u16 {
    match (i.checked_sub(1).and_then(|p| v.get(p)), v.get(i)) {
        (Some(prev), Some(c)) if *c != Chip::Clear && prev.group() != c.group() => 2,
        _ => 1,
    }
}
