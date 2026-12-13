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

use hexe_core::history::SortDir;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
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
use crate::theme::Theme;
use crate::tools::proxy::actions::{FilterToggle, HistoryAction, HistoryColumn, StatusClass};
use crate::tools::proxy::columns::{self, ColumnSet, PREFIX};
use crate::tools::proxy::filter::HistoryFilter;
use crate::tools::proxy::render::{
    chip_label, empty_state, padded, row_line_cue, truncation_caveat,
};
use crate::tools::proxy::table::sort_column;
use crate::tools::proxy::Proxy;
use crate::tools::tab::TabId;
use crate::tools::{
    border, fill_marked, pane_block, pane_block_marked, Filled, RenderCx, ToolView, FOCUS_MARKER,
};

/// The Logger's columns: the standard Logger order (`# Time Tool Method Host URL
/// Status …`); the Tool column is never dropped.
pub const COLUMNS: ColumnSet = ColumnSet {
    required: &[
        HistoryColumn::Id,
        HistoryColumn::Tool,
        HistoryColumn::Method,
        HistoryColumn::Host,
        HistoryColumn::Url,
        HistoryColumn::Status,
    ],
    by_priority: &[
        HistoryColumn::Time,
        HistoryColumn::Length,
        HistoryColumn::Mime,
        HistoryColumn::Duration,
        HistoryColumn::Title,
        HistoryColumn::Tls,
        HistoryColumn::Comment,
    ],
    order: &[
        HistoryColumn::Id,
        HistoryColumn::Time,
        HistoryColumn::Tool,
        HistoryColumn::Method,
        HistoryColumn::Host,
        HistoryColumn::Url,
        HistoryColumn::Status,
        HistoryColumn::Length,
        HistoryColumn::Mime,
        HistoryColumn::Duration,
        HistoryColumn::Title,
        HistoryColumn::Tls,
        HistoryColumn::Comment,
    ],
};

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
const TOGGLES: [FilterToggle; 4] = [
    FilterToggle::HideStatic,
    FilterToggle::HasParams,
    FilterToggle::InScope,
    FilterToggle::MimeNext,
];

/// Placeholder of the empty filter field.
const FILTER_PLACEHOLDER: &str = "text, host: method: status: source:";

/// Prefix of the open filter field.
const FILTER_PREFIX: &str = "Filter: ";

/// Compact prefix when the field is squeezed below [`MIN_TEXT`] (QA-103):
/// the on-chips never drop, so at 60x16 the full `Filter: ` prefix would
/// leave no room for the typed text. `/ ` mirrors the `/` that opens it.
const FILTER_PREFIX_NARROW: &str = "/ ";

/// Room the filter text keeps before chips are dropped.
const MIN_TEXT: u16 = 18;

/// Draws the three panes.
pub fn render(
    l: &Logger,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let shell = cx.theme.shell;
    if shell.is_lens() {
        render_lens(l, index, area, frame, hits, cx);
        return;
    }
    let rects = l.rects_in(area, shell);
    for (pane, rect) in rects.iter().enumerate() {
        hits.push(*rect, HitTarget::Pane { tool: index, pane });
    }
    // Resizable split panes (below the panes' border controls).
    crate::tools::note_gutters(hits, index, area, &l.gutters(area, shell), shell);
    let [log, req, resp] = rects;
    render_log(l, index, log, frame, hits, cx);
    render_message(l, index, REQUEST, req, frame, hits, cx);
    render_message(l, index, RESPONSE, resp, frame, hits, cx);
    crate::shell::draw_separator(frame.buffer_mut(), req, resp, cx.theme);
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
    let shell = cx.theme.shell;
    hits.note(index, super::SLOT_BODY, LayoutNote::Area(area));
    let r = l.lens_rects_at(area, cx.level);
    for (pane, rect) in [(LOG, r.list), (REQUEST, r.request), (RESPONSE, r.response)] {
        if rect.area() > 0 {
            hits.push(rect, HitTarget::Pane { tool: index, pane });
        }
    }
    let gutters = crate::tools::peek::lens_gutters(&r, area);
    crate::tools::note_gutters(hits, index, area, &gutters, shell);
    crate::tools::peek::note_columns(hits, index, &r, area, l.traffic.exchange);
    if r.list.area() > 0 {
        render_log(l, index, r.list, frame, hits, cx);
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
            Some(m) => peek::rule_titles(
                name,
                status,
                Some(m.len() as u64),
                peek::response_took(&r.record.summary, true),
            ),
            None => vec![name.to_owned()],
        },
        None => vec![name.to_owned()],
    };
    let switch: Vec<(&str, Action, bool)> = if pane == REQUEST && editor.is_some() {
        l.traffic.req_view.items().to_vec()
    } else {
        Vec::new()
    };
    // U5: the comment is on the exchange header, not in the rule.
    let comment = None;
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

/// How much of the title to keep (shortened before the border buttons
/// are dropped; docs/ux/logger.md §10 #9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TitleCut {
    /// Count and `· N left out`.
    Full,
    /// Without `· N left out`.
    NoMissed,
    /// Without the count either.
    Bare,
}

/// The paused marker in the title (drawn in `warn`).
const PAUSED: &str = "paused";

fn title(l: &Logger, cut: TitleCut) -> String {
    let t = &l.table;
    let mut s = match (t.matched(), t.total()) {
        _ if cut == TitleCut::Bare => "Log".to_owned(),
        (Some(n), Some(m)) if t.filter.is_active() => format!("Log · {n} of {m}"),
        (_, Some(m)) if m > 0 => format!("Log · {m}"),
        _ => "Log".to_owned(),
    };
    if l.is_paused() {
        s.push_str(" · ");
        s.push_str(PAUSED);
        let n = l.missed();
        if n > 0 && cut == TitleCut::Full {
            s.push_str(&format!(" · {n} left out"));
        }
    }
    s
}

/// The border buttons as (text, style, command).
fn buttons(l: &Logger, theme: &Theme) -> [(&'static str, Style, LoggerCmd); 2] {
    let pause = if l.is_paused() {
        (
            " resume ",
            Style::default()
                .fg(theme.warn)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED),
            LoggerCmd::TogglePause,
        )
    } else {
        (
            " pause ",
            Style::default().fg(theme.key).add_modifier(Modifier::BOLD),
            LoggerCmd::TogglePause,
        )
    };
    [
        pause,
        (
            " clear… ",
            Style::default().fg(theme.key).add_modifier(Modifier::BOLD),
            LoggerCmd::Clear,
        ),
    ]
}

/// The title and how many border buttons fit beside it in `rect`: the
/// title is shortened first, then `clear…` drops, then pause / resume.
fn title_and_buttons(l: &Logger, rect: Rect, theme: &Theme) -> (String, usize) {
    let all = buttons(l, theme);
    let width = |n: usize| -> usize { all.iter().take(n).map(|(t, ..)| columns::cells(t)).sum() };
    // The title's own cells plus its padding and marker, the corners and
    // a cell of border on each side must fit.
    let fits = |title: &str, n: usize| {
        rect.height >= 2 && usize::from(rect.width) >= columns::cells(title) + 4 + width(n) + 6
    };
    let cuts = [TitleCut::Full, TitleCut::NoMissed, TitleCut::Bare];
    for n in [2, 1] {
        for cut in cuts {
            let t = title(l, cut);
            if fits(&t, n) {
                return (t, n);
            }
        }
    }
    (title(l, TitleCut::Full), 0)
}

/// The pause / resume and clear buttons, right-aligned in the top border.
fn render_buttons(
    l: &Logger,
    rect: Rect,
    count: usize,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let buttons = buttons(l, theme);
    let shown = buttons.get(..count).unwrap_or(&[]);
    let width: usize = shown.iter().map(|(t, ..)| columns::cells(t)).sum();
    if width == 0 {
        return;
    }
    let mut x = (rect.x + rect.width - crate::tools::rule_end_inset(theme))
        .saturating_sub(u16::try_from(width).unwrap_or(0));
    for (text, style, cmd) in shown {
        let w = u16::try_from(columns::cells(text)).unwrap_or(0);
        let r = Rect::new(x, rect.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(*text, *style)), r);
        hits.push(r, HitTarget::Button(Box::new(Action::Logger(*cmd))));
        x += w;
    }
}

/// Draws `paused` in the title in `warn`, so the state reads from the
/// title even where the buttons drop.
fn mark_paused(title: &str, focused: bool, rect: Rect, frame: &mut Frame, theme: &Theme) {
    let Some(at) = title.find(PAUSED) else { return };
    let before = columns::cells(title.get(..at).unwrap_or(""));
    let marker = if focused {
        columns::cells(FOCUS_MARKER)
    } else {
        0
    };
    // The border corner, the title's leading space, the focus marker.
    let x = usize::from(rect.x) + 2 + marker + before;
    let end = usize::from(rect.x) + usize::from(rect.width.saturating_sub(1));
    let (Ok(x), Ok(w)) = (
        u16::try_from(x),
        u16::try_from(columns::cells(PAUSED).min(end.saturating_sub(x))),
    ) else {
        return;
    };
    if w == 0 {
        return;
    }
    frame.buffer_mut().set_style(
        Rect::new(x, rect.y, w, 1),
        Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
    );
}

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
    let lens = theme.shell.is_lens();
    let inner = if lens {
        rect
    } else {
        let (title, buttons) = title_and_buttons(l, rect, theme);
        let block = pane_block(&title, is_focused, theme);
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        if l.is_paused() {
            mark_paused(&title, is_focused, rect, frame, theme);
        }
        render_buttons(l, rect, buttons, frame, hits, theme);
        inner
    };
    let chain = l.pane_chain(LOG);
    let t = &l.table;

    let empty_log = t.surely_empty() && !t.filter.is_active();
    if empty_log && l.input.is_none() {
        empty_state(&empty_lines(l, &chain, cx), inner, frame, theme);
        return;
    }

    if lens {
        // U3: the path-first Traffic list.
        let empty = body_empty_lines(l, cx, &chain);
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
            hits.note(index, super::SLOT_LENS, LayoutNote::Area(body));
        }
        return;
    }

    let content = padded(inner, theme);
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
        render_filter_bar(l, bar, frame, hits, cx, &chain);
    }
    hits.note(index, SLOT_ROWS, LayoutNote::Area(body));

    let id_digits = (t.offset()..t.offset() + u64::from(body.height))
        .filter_map(|i| t.row(i))
        .map(|r| r.id.0.to_string().len())
        .max()
        .unwrap_or(2);
    let cols = columns::layout_with(
        &COLUMNS,
        content.width,
        &l.hidden,
        u16::try_from(id_digits).unwrap_or(2),
        t.sort().0,
    );
    render_header(l, &cols, header, frame, hits, theme);

    if let Some(e) = t.error() {
        empty_state(
            &["Log unavailable".to_owned(), columns::clean(e)],
            body,
            frame,
            theme,
        );
        return;
    }
    match t.matched() {
        None => {
            empty_state(&["Loading the log…".to_owned()], body, frame, theme);
            return;
        }
        Some(0) => {
            let hidden = t.total().unwrap_or(0);
            let clear = cx
                .labels
                .primary_full(
                    &Action::History(HistoryAction::Filter(FilterToggle::Clear)),
                    &chain,
                )
                .map_or_else(
                    || "palette: Clear history filters".to_owned(),
                    |k| format!("{k} clears filters"),
                );
            let s = if hidden == 1 { "" } else { "s" };
            empty_state(
                &[
                    "No matching requests".to_owned(),
                    format!("{hidden} request{s} hidden by the filter"),
                    clear,
                ],
                body,
                frame,
                theme,
            );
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
                pane: LOG,
                row: i,
            },
        );
        let line = match t.row(i) {
            Some(r) => row_line_cue(
                r,
                t.selected() == Some(i),
                !lens || is_focused,
                &cols,
                theme,
            ),
            None => Line::styled("  …", theme.muted()),
        };
        frame.render_widget(Paragraph::new(line), row_rect);
    }
    if !lens {
        render_badge(l, rect, frame, hits, theme);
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
        Chip::Source(s) => f.sources.contains(&s.source()),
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
            .filter(|s| l.has_rows_from(*s) || f.sources.contains(&s.source()))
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

/// Cells the chips take, gaps included.
fn chips_width(v: &[Chip], f: &HistoryFilter) -> u16 {
    (0..v.len())
        .map(|i| {
            let w = v.get(i).map_or(0, |c| columns::cells(&c.label(f)));
            u16::try_from(w)
                .unwrap_or(u16::MAX)
                .saturating_add(gap_before(v, i))
        })
        .fold(0u16, u16::saturating_add)
}

/// The chips shown in a bar `width` cells wide that keeps `room` cells
/// for the text: chips that are off drop from the end first; chips that
/// are on (and `clear`) never drop, so an active filter stays visible.
fn fit_chips(l: &Logger, width: u16, room: u16) -> Vec<Chip> {
    let f = &l.table.filter;
    let mut v = chips(l);
    while chips_width(&v, f).saturating_add(room) > width {
        let Some(i) = v.iter().rposition(|c| *c != Chip::Clear && !chip_on(f, *c)) else {
            break;
        };
        v.remove(i);
    }
    v
}

fn render_filter_bar(
    l: &Logger,
    bar: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    chain: &[Context],
) {
    let theme = cx.theme;
    let filter = &l.table.filter;
    // While the field is open and empty its placeholder (the filter
    // terms) must be readable: chips give way to it until the first
    // character is typed.
    let room = match &l.input {
        Some(Input::Filter(f)) if f.text().is_empty() => {
            u16::try_from(columns::cells(FILTER_PREFIX) + columns::cells(FILTER_PLACEHOLDER) + 1)
                .unwrap_or(u16::MAX)
        }
        _ => MIN_TEXT,
    };
    let shown = fit_chips(l, bar.width, room);
    let cw = chips_width(&shown, filter).min(bar.width);
    let mut x = bar.x + bar.width - cw;
    for (i, chip) in shown.iter().enumerate() {
        let label = chip.label(filter);
        let w = u16::try_from(columns::cells(&label)).unwrap_or(0);
        x = x.saturating_add(gap_before(&shown, i));
        let w = w.min((bar.x + bar.width).saturating_sub(x));
        if w == 0 {
            break;
        }
        let r = Rect::new(x, bar.y, w, 1);
        let style = if *chip == Chip::Clear {
            Style::default().fg(theme.key).add_modifier(Modifier::BOLD)
        } else if chip_on(filter, *chip) {
            Style::default()
                .fg(theme.key)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            theme.muted()
        };
        frame.render_widget(Paragraph::new(Span::styled(label, style)), r);
        hits.push(r, HitTarget::Button(Box::new(chip.action())));
        x = x.saturating_add(w);
    }

    let text_area = Rect {
        width: bar.width.saturating_sub(cw),
        ..bar
    };
    hits.push(text_area, HitTarget::Button(Box::new(Action::Search)));
    let (prefix, field) = match &l.input {
        Some(Input::Filter(f)) => {
            // QA-103: when the on-chips squeeze the field below the minimum,
            // the long prefix leaves no room for the typed text; swap in the
            // 2-cell marker so the text (its tail) stays readable.
            let p = if text_area.width < MIN_TEXT {
                FILTER_PREFIX_NARROW
            } else {
                FILTER_PREFIX
            };
            (p.to_owned(), Some(f))
        }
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
            let before: String = chars
                .iter()
                .skip(start)
                .take(f.caret().saturating_sub(start))
                .collect();
            let caret_x = columns::cells(&prefix) + columns::cells(&columns::clean(&before));
            if focused(l, LOG, cx) {
                let cx_ = text_area.x + u16::try_from(caret_x).unwrap_or(0);
                if cx_ < text_area.x + text_area.width {
                    frame.set_cursor_position(Position::new(cx_, text_area.y));
                }
            }
            let placeholder = matches!(l.input, Some(Input::Filter(_))) && f.text().is_empty();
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
    l: &Logger,
    cols: &[(HistoryColumn, u16)],
    header: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let (sorted, dir) = l.table.sort();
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
        let arrow = match (*c == sorted, dir) {
            (true, SortDir::Asc) => "▲",
            (true, SortDir::Desc) => "▼",
            (false, _) => "",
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

/// Draws the `N new` badge in the bottom border.
fn render_badge(l: &Logger, rect: Rect, frame: &mut Frame, hits: &mut HitMap, theme: &Theme) {
    let n = l.table.unseen();
    if n == 0 || rect.height < 2 {
        return;
    }
    let arrow = match l.table.newest_at_bottom() {
        Some(true) => " ↓",
        Some(false) => " ↑",
        None => "",
    };
    let text = format!(" {} new{arrow} ", crate::ui::compact_count(n));
    let w = u16::try_from(columns::cells(&text)).unwrap_or(0);
    if w + 4 > rect.width {
        return;
    }
    // Classic: the bottom border; lens (no bottom border): the header rule,
    // left of any control already at its right end.
    let r = if theme.shell.is_lens() {
        match border::rule_slot(rect, frame.buffer_mut(), w) {
            Some(r) => r,
            None => return,
        }
    } else {
        Rect::new(rect.x + rect.width - w - 2, rect.y + rect.height - 1, w, 1)
    };
    frame.render_widget(Paragraph::new(Span::styled(text, theme.active_tab())), r);
    hits.push(
        r,
        HitTarget::Button(Box::new(Action::History(HistoryAction::Newest))),
    );
}

fn message_title(l: &Logger, pane: usize) -> String {
    let base = if pane == REQUEST {
        "Request"
    } else {
        "Response"
    };
    let Some(loaded) = l.selected_record() else {
        return base.to_owned();
    };
    let rec = &loaded.record;
    let msg = if pane == REQUEST {
        Some(&rec.request)
    } else {
        rec.response.as_ref()
    };
    let Some(msg) = msg else {
        return base.to_owned();
    };
    let mut parts = vec![base.to_owned()];
    if pane == REQUEST {
        parts.push(columns::clean(&rec.summary.source.to_string()));
    } else if let Some(s) = rec.summary.status {
        parts.push(s.to_string());
    }
    parts.push(columns::size(msg.len() as u64));
    if pane == RESPONSE {
        if let Some(t) = rec.summary.timings.total {
            parts.push(columns::took(t));
        }
    }
    parts.join(" · ")
}

fn render_message(
    l: &Logger,
    index: TabId,
    pane: usize,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let is_focused = focused(l, pane, cx);
    let title = message_title(l, pane);
    let selected = l.table.selected_id();
    let record = l.selected_record();
    let editor = record.and_then(|r| {
        if pane == REQUEST {
            Some(&r.request)
        } else {
            r.response.as_ref()
        }
    });
    // Known before the block so the lens rule can mark an unfocused
    // pane's caveat (shell.md L9).
    let shown = editor.zip(record).map(|(ed, r)| {
        let full = if pane == REQUEST {
            Some(r.record.request.len())
        } else {
            r.record.response.as_ref().map(|m| m.len())
        };
        (ed.status(), full.and_then(truncation_caveat))
    });
    let caveat = shown
        .as_ref()
        .is_some_and(|(st, c)| border::has_caveat(st, c.as_slice()));
    let block = pane_block_marked(&title, is_focused, caveat, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let chain = l.pane_chain(pane);

    if let (Some(ed), Some((status, caveat))) = (editor, shown) {
        let content = Rect {
            x: inner.x.saturating_add(1),
            width: inner.width.saturating_sub(1),
            ..inner
        };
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
