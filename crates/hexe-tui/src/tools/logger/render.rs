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
use super::{Input, Logger, LOG, PANES, REQUEST, RESPONSE};
use crate::action::Action;
use crate::hit::HitMap;
use crate::keymap::Context;
use crate::shell::context_line::{
    Badge, BadgeKind, ChipLabel, ContextLine, Count, Field, FilterSlot, QuickChip,
};
use crate::shell::lens::{Lens, LensView};
use crate::tools::proxy::actions::{FilterToggle, HistoryAction, StatusClass};
use crate::tools::proxy::columns;
use crate::tools::proxy::filter::HistoryFilter;
use crate::tools::proxy::page;
use crate::tools::proxy::render::chip_label;
use crate::tools::tab::TabId;
use crate::tools::{fill_marked, Filled, RenderCx, ToolView};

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
const TOGGLES: [FilterToggle; 8] = [
    FilterToggle::HideStatic,
    FilterToggle::HasParams,
    FilterToggle::InScope,
    FilterToggle::MimeNext,
    FilterToggle::Since,
    FilterToggle::Last,
    FilterToggle::Marked,
    FilterToggle::Noted,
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

/// The lens Logger (U4, ST5): the log over the whole body, the peek under
/// it when open, or an opened exchange's request │ response, all from the
/// Traffic tree ([`crate::tools::traffic_view`]).
fn render_lens(
    l: &Logger,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let rects = l.lens_rects_at(area, cx.level, cx.side_page);
    let src = l.traffic_src(index);
    let chain = l.pane_chain(LOG);
    let t = &l.table;
    // Nothing logged yet (or cleared, or paused): the teaching lines.
    let onboarding = (l.log_empty() && l.input.is_none()).then(|| empty_lines(l, &chain, cx));
    let field = match &l.input {
        Some(Input::Filter(f)) => Some(f),
        _ => None,
    };
    let filter_note = crate::tools::proxy::filter_note::note(&t.filter, field)
        .map(|n| (n, cx.labels.primary_compact(&Action::FocusNext, &chain)));
    let list = crate::tools::traffic_view::ListLook {
        onboarding,
        empty: body_empty_lines(l, cx, &chain),
        filter_note,
        pane_empty: [PANES[REQUEST].empty, PANES[RESPONSE].empty],
    };
    let m = crate::tools::traffic_view::model(&src, list, area, area, rects, cx);
    crate::tools::traffic_view::draw(&m, frame, hits, cx);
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
    (line.crumbs, line.crumbs_held) = page::line_crumbs(&l.table, &l.folds(), cx.side_page);
    if cx.side_page {
        // §19: the page has the views and the chips that filter.
        line.switcher = None;
        line.rail = true;
    }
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
    let mut shown = chips(l);
    if cx.side_page {
        shown.retain(|c| match c {
            Chip::Source(_) | Chip::Status(_) => false,
            Chip::Toggle(t) => !page::has(*t),
            Chip::Clear => true,
        });
    }
    let shown = shown;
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
    line.steady = true;
    line.chips = (0..shown.len())
        .filter_map(|i| shown.get(i).map(|c| (i, *c)))
        .map(|(i, c)| {
            let on = chip_on(filter, c);
            QuickChip {
                label: c.label(filter),
                count: match c {
                    Chip::Status(s) => page::chip_rows(FilterToggle::Status(s), &l.table),
                    Chip::Toggle(t) => page::chip_rows(t, &l.table),
                    Chip::Source(_) | Chip::Clear => None,
                },
                on,
                sticky: on || c == Chip::Clear,
                command: c == Chip::Clear,
                lasting: false,
                held: false,
                // Two cells between groups, as in the classic bar.
                group: gap_before(&shown, i) == 2,
                passing: c == Chip::Clear,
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
            count: None,
            on: false,
            sticky: false,
            command: true,
            lasting: false,
            held: false,
            group: false,
            passing: false,
            action: Action::Logger(cmd),
        });
    }
    line.chips
        .extend(page::back_chip(&l.traffic.page, cx.level));
    if cx.side_page && l.traffic.pair_shown() && l.table.selected_id().is_some() {
        line.chips.extend(page::word_chips(&l.table));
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

/// The tools offered as sources: the ones that always are, and the late
/// ones the log has rows of (or that are on).
pub(super) fn sources(l: &Logger) -> Vec<SourceChip> {
    let on = l.table.filter.sources();
    let late = LATE_SOURCES
        .into_iter()
        .filter(|s| l.has_rows_from(*s) || on.contains(&s.source()));
    SOURCES.into_iter().chain(late).collect()
}

/// The filter bar's chips, before any are dropped for width: the source
/// chips, the status chips, the palette-only toggles that are on, then
/// `clear` while a filter is active.
fn chips(l: &Logger) -> Vec<Chip> {
    let f = &l.table.filter;
    let mut v: Vec<Chip> = sources(l).into_iter().map(Chip::Source).collect();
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
