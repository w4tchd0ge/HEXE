//! Target rendering: the strip, the site map tree with its filter bar,
//! Contents, the message panes, the scope rule list and the modals.
//! Pure functions of the tool's state; they record hit regions and layout
//! notes only.

use hexe_core::history::SortDir;
use hexe_core::scope::ScopeRule;
use hexe_core::sitemap::{ScopeMark, SiteMap};
use ratatui::layout::{Alignment, Constraint, Layout, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use super::actions::{TargetCmd, TreeToggle};
use super::creds::{row_cells, CredField};
use super::scope::{rule_count, rule_text, Field, EVERY_HOST};
use super::{
    Modal, Target, View, CONTENTS, CREDS, CREDS_PANES, MAP_PANES, REQUEST, RESPONSE, RULES,
    SCOPE_PANES, SLOT_CONTENTS, SLOT_CREDS, SLOT_RULES, SLOT_TREE, TREE,
};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::shell::context_line::{self as cl, ContextLine, Count, FilterSlot, QuickChip};
use crate::shell::lens::{Lens, LensView};
use crate::shell::Shell;
use crate::theme::Theme;
use crate::tools::deck::{self, Slot};
use crate::tools::proxy::actions::HistoryColumn;
use crate::tools::proxy::columns::{self, PREFIX};
use crate::tools::proxy::render::{empty_state, padded, row_line, truncation_caveat};
use crate::tools::proxy::table::sort_column;
use crate::tools::recast::render::{input_spans, place};
use crate::tools::tab::TabId;
use crate::tools::{
    border, fill_marked, note_pane_gutters, pane_block, Filled, RenderCx, ToolView, STACK_BELOW,
};

/// Chips of the site map filter bar (`clear` follows while active).
const CHIPS: [TreeToggle; 3] = [
    TreeToggle::InScope,
    TreeToggle::Hide404,
    TreeToggle::HideStatic,
];

/// The empty map's headline, also shown in Contents then (§14 #4).
const NO_HOSTS: &str = "No hosts yet";

/// The scope pane's header once the project folder is gone (QA-CQ4-T1),
/// in place of `Saved to <path>`.
pub(super) const SCOPE_NOT_SAVED: &str = "Not saved · project folder is gone: reopen the project";

/// The filter field's placeholder.
const FILTER_PLACEHOLDER: &str = "host or path";

/// The filter text keeps at least this many cells before chips drop.
const MIN_TEXT: u16 = 14;

/// Widest modal.
const MODAL_MAX_WIDTH: u16 = 64;

/// The strip (one row) and the view below it.
fn split(area: Rect) -> (Rect, Rect) {
    let [strip, body] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    (strip, body)
}

/// Site map slots inside the view's `body` (target.md §2, T5): from 80
/// columns the tree on the left and Contents above the message panes,
/// which sit side by side from 80 cells, are stacked below that, and
/// become one deck when a stacked pane would get fewer than 4 content
/// rows. Below 80 columns: the tree on top and a detail deck of Contents,
/// Request and Response below.
#[cfg(test)]
pub fn map_slots(body: Rect) -> Vec<Slot> {
    map_slots_in(body, Shell::Classic)
}

/// `map_slots` for `shell`'s chrome: under the lens shell each pane to
/// the right of another gives its first cell to the `│` separator.
pub fn map_slots_in(body: Rect, shell: Shell) -> Vec<Slot> {
    if body.width < STACK_BELOW {
        let [top, bottom] =
            Layout::vertical([Constraint::Percentage(45), Constraint::Percentage(55)]).areas(body);
        return vec![
            Slot::single(top, TREE),
            Slot::deck(bottom, &[CONTENTS, REQUEST, RESPONSE]),
        ];
    }
    let mut cols: [Rect; 2] =
        Layout::horizontal([Constraint::Percentage(40), Constraint::Percentage(60)]).areas(body);
    shell.carve_cols(&mut cols);
    let [left, right] = cols;
    let [contents, bottom] =
        Layout::vertical([Constraint::Percentage(45), Constraint::Percentage(55)]).areas(right);
    let mut slots = vec![Slot::single(left, TREE), Slot::single(contents, CONTENTS)];
    if right.width >= STACK_BELOW {
        let mut rr: [Rect; 2] =
            Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
                .areas(bottom);
        shell.carve_cols(&mut rr);
        let [req, resp] = rr;
        slots.extend([Slot::single(req, REQUEST), Slot::single(resp, RESPONSE)]);
    } else if deck::too_short(bottom.height, 2) {
        slots.push(Slot::deck(bottom, &[REQUEST, RESPONSE]));
    } else {
        let [req, resp] =
            Layout::vertical([Constraint::Percentage(50), Constraint::Percentage(50)])
                .areas(bottom);
        slots.extend([Slot::single(req, REQUEST), Slot::single(resp, RESPONSE)]);
    }
    slots
}

/// Pane rectangles of the shown view inside the tool's `area`, in
/// reading order; a deck's hidden members get an empty rectangle.
/// The Services view's panes. With the URL table open (L6) the pane that
/// holds it gets more room: 60 % beside the tree from 160 columns, 62 %
/// in the tree's place from 80; below 80 they stack as usual.
fn services_rects(t: &Target, body: Rect, shell: Shell) -> Vec<Rect> {
    if t.services.urls.is_none() || body.width < STACK_BELOW {
        return t.services_panes.rects_in(body, shell);
    }
    let pcts = if super::services::urls_wide_at(body.width, shell.is_lens()) {
        [40, 60]
    } else {
        [62, 38]
    };
    let mut rects = Layout::horizontal([
        Constraint::Percentage(pcts[0]),
        Constraint::Percentage(pcts[1]),
    ])
    .split(body)
    .to_vec();
    shell.carve_cols(&mut rects);
    rects
}

/// Pane rectangles of the shown view inside the tool's `area` (classic
/// chrome; see [`pane_rects_in`]).
pub fn pane_rects(t: &Target, area: Rect) -> Vec<Rect> {
    pane_rects_in(t, area, Shell::Classic)
}

/// [`pane_rects`] for `shell`'s chrome.
pub fn pane_rects_in(t: &Target, area: Rect, shell: Shell) -> Vec<Rect> {
    let (_, body) = split(area);
    match t.view {
        View::Scope | View::Credentials | View::Graph => vec![body],
        View::Services => services_rects(t, body, shell),
        View::SiteMap => {
            deck::member_rects(&t.map_panes, &map_slots_in(body, shell), MAP_PANES.len())
        }
    }
}

/// The deck holding `pane`, if it is in one.
fn deck_of(slots: &[Slot], pane: usize) -> Option<&Slot> {
    slots
        .iter()
        .find(|s| s.is_deck() && s.members.contains(&pane))
}

/// The block of `pane`: its own, or its deck's with every member title.
#[allow(clippy::too_many_arguments)] // pane state plus the lens caveat mark
fn slot_block<'a>(
    t: &Target,
    pane: usize,
    title: &'a str,
    caveat: bool,
    rect: Rect,
    deck: Option<&Slot>,
    hits: &mut HitMap,
    cx: &RenderCx,
) -> crate::tools::PaneBlock<'a> {
    let focused = focused(t, View::SiteMap, pane, cx);
    let Some(slot) = deck else {
        return crate::tools::pane_block_marked(title, focused, caveat, cx.theme);
    };
    let titles: Vec<deck::Title> = slot
        .members
        .iter()
        .map(|&m| deck::Title {
            pane: m,
            full: pane_title(t, m, cx.theme.shell.is_lens()),
            short: MAP_PANES.get(m).map_or("", |s| s.title).to_owned(),
        })
        .collect();
    deck::block(&titles, pane, focused, rect, hits, cx.theme, |m| {
        Action::Target(TargetCmd::ShowPane(u8::try_from(m).unwrap_or(u8::MAX)))
    })
}

/// The full title of a site map pane.
fn pane_title(t: &Target, pane: usize, lens: bool) -> String {
    match pane {
        TREE => tree_title(t),
        CONTENTS => contents_title(t),
        p => message_title(t, p, lens),
    }
}

/// Draws the strip, the shown view and an open modal.
pub fn render(
    t: &Target,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let (strip, body) = split(area);
    // Lens (U2): the strip's row is the context line (the Map lens's
    // views).
    if !cx.theme.shell.is_lens() {
        render_strip(t, strip, frame, hits, cx.theme);
    }
    let shell = cx.theme.shell;
    let rects = pane_rects_in(t, area, shell);
    for (pane, rect) in rects.iter().enumerate() {
        if rect.area() > 0 {
            hits.push(*rect, HitTarget::Pane { tool: index, pane });
        }
    }
    // Split pane resize: only the Services view is a plain `services_panes`
    // layout; the URL-table variant, the SiteMap deck and the single-pane
    // views are not PaneSet-driven, so they get no gutter.
    if t.view == View::Services && t.services.urls.is_none() {
        note_pane_gutters(hits, index, &t.services_panes, body, shell);
    }
    match t.view {
        View::SiteMap => {
            let slots = map_slots_in(body, shell);
            for (pane, rect) in rects.iter().enumerate() {
                if rect.area() == 0 {
                    continue;
                }
                let deck = deck_of(&slots, pane);
                match pane {
                    TREE => render_tree(t, index, *rect, frame, hits, cx),
                    CONTENTS => render_contents(t, index, *rect, deck, frame, hits, cx),
                    p => render_message(t, index, p, *rect, deck, frame, hits, cx),
                }
            }
            // Lens: `│` between the tree and the right column, and between
            // Request and Response when they sit side by side.
            let shown: Vec<Rect> = slots.iter().map(|s| s.rect).collect();
            for (i, a) in shown.iter().enumerate() {
                for b in shown.iter().skip(i + 1) {
                    if b.x > a.x && b.x == a.right().saturating_add(1) {
                        crate::shell::draw_separator(frame.buffer_mut(), *a, *b, cx.theme);
                    }
                }
            }
        }
        View::Scope => {
            if let Some(r) = rects.first() {
                render_rules(t, index, *r, frame, hits, cx);
            }
        }
        View::Services => {
            super::services::render::render(t, index, body, &rects, frame, hits, cx);
            crate::shell::draw_separators(frame.buffer_mut(), &rects, cx.theme);
        }
        View::Credentials => {
            if let Some(r) = rects.first() {
                render_creds(t, index, *r, frame, hits, cx);
            }
        }
        View::Graph => {
            if let Some(r) = rects.first() {
                super::graph::render(t, index, *r, frame, hits, cx);
            }
        }
    }
    if let Some(m) = &t.modal {
        // L8 UX review 1: the import prompt hides while its one-origin
        // dialog is open (the dialog would stack over it).
        let hidden = matches!(m, Modal::Path(_)) && t.origins.is_some();
        if !hidden {
            let (_, body) = split(area);
            render_modal(m, &t.scans.nmap, body, frame, hits, cx);
        }
    }
}

/// Draws an open modal over a view the caller drew (U8: the surface view).
pub(super) fn render_modal_only(
    t: &Target,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if let Some(m) = &t.modal {
        let hidden = matches!(m, Modal::Path(_)) && t.origins.is_some();
        if !hidden {
            let (_, body) = split(area);
            render_modal(m, &t.scans.nmap, body, frame, hits, cx);
        }
    }
}

fn focused(t: &Target, view: View, pane: usize, cx: &RenderCx) -> bool {
    cx.show_focus && t.modal.is_none() && t.view == view && t.panes().focus() == pane
}

/// ` Site map `, ` Services 4 ` and ` Scope 3 ` (counts left out at 0),
/// the shown one in the active style.
fn render_strip(t: &Target, area: Rect, frame: &mut Frame, hits: &mut HitMap, theme: &Theme) {
    let rules = rule_count(t.scope());
    let hosts = t.services.hosts().len();
    let creds = t.creds.refs.len();
    // Count suffix (left out at zero).
    let suffix = |n: usize| {
        if n == 0 {
            String::new()
        } else {
            format!(" {n}")
        }
    };
    let full = [
        (
            View::SiteMap,
            " Site map ".to_owned(),
            TargetCmd::ShowSiteMap,
        ),
        (
            View::Services,
            format!(" Services{} ", suffix(hosts)),
            TargetCmd::ShowServices,
        ),
        (
            View::Scope,
            format!(" Scope{} ", suffix(rules)),
            TargetCmd::ShowScope,
        ),
        (
            View::Credentials,
            format!(" Credentials{} ", suffix(creds)),
            TargetCmd::ShowCredentials,
        ),
        (View::Graph, " Graph ".to_owned(), TargetCmd::ShowGraph),
    ];
    // QA-1245: on a narrow strip the full labels overflow and the last tab
    // (Graph) would never draw. When they will not fit, use short labels so
    // every view — Graph included — stays visible and clickable.
    let full_cells: usize = full
        .iter()
        .map(|(_, l, _)| columns::cells(l) + 1)
        .sum::<usize>()
        .saturating_sub(1);
    let short = [
        (View::SiteMap, " Map ".to_owned(), TargetCmd::ShowSiteMap),
        (
            View::Services,
            format!(" Svc{} ", suffix(hosts)),
            TargetCmd::ShowServices,
        ),
        (
            View::Scope,
            format!(" Scope{} ", suffix(rules)),
            TargetCmd::ShowScope,
        ),
        (
            View::Credentials,
            format!(" Creds{} ", suffix(creds)),
            TargetCmd::ShowCredentials,
        ),
        (View::Graph, " Graph ".to_owned(), TargetCmd::ShowGraph),
    ];
    let tabs = if full_cells > usize::from(area.width) {
        short
    } else {
        full
    };
    let mut x = area.x;
    let end = area.x + area.width;
    for (view, label, cmd) in tabs {
        if x >= end {
            break;
        }
        let style = if t.view == view {
            theme.active_subtab()
        } else {
            theme.muted()
        };
        let w = u16::try_from(columns::cells(&label)).unwrap_or(u16::MAX);
        let r = Rect::new(x, area.y, w.min(end - x), 1);
        frame.render_widget(Paragraph::new(Span::styled(label, style)), r);
        hits.push(r, HitTarget::Button(Box::new(Action::Target(cmd))));
        x = x.saturating_add(w).saturating_add(1);
    }
}

// ---- lens context line ----------------------------------------------------

/// Target's lens context line (U2, shell.md L7, L13): the Map lens with its
/// five views, and in Site map and Services the filter (prompt, text or
/// field) and the quick-filter chips that the classic filter bar holds,
/// plus the count (hosts, scope rules, credentials).
pub(super) fn context_line<'a>(t: &'a Target, cx: &RenderCx) -> ContextLine<'a> {
    let view = match t.view {
        View::SiteMap | View::Services | View::Graph => LensView::Surface,
        View::Scope => LensView::Scope,
        View::Credentials => LensView::Creds,
    };
    let mut line = ContextLine::lens(Lens::Map, Some(view));
    let key = |pane: usize| {
        cx.labels
            .primary_compact(&Action::Search, &super::base_chain(t, pane))
            .unwrap_or_else(|| "/".to_owned())
    };
    let field = |f: &'a crate::tools::proxy::filter::LineInput| cl::Field::Line(f);
    match t.view {
        View::SiteMap => {
            let filter = &t.tree.filter;
            let key = key(TREE);
            line.filter = Some(match &t.filter {
                Some(f) => FilterSlot::Editing {
                    prefix: format!("{key} "),
                    input: field(f),
                    placeholder: FILTER_PLACEHOLDER,
                    focused: focused(t, View::SiteMap, TREE, cx),
                },
                None if !filter.text.trim().is_empty() => FilterSlot::Active {
                    key,
                    text: columns::clean(&filter.text),
                },
                None => FilterSlot::Idle { key },
            });
            line.chips = CHIPS
                .iter()
                .map(|c| {
                    // `scope` is also a view's name on this line (U2
                    // review): the chip says what it keeps.
                    let label = match c {
                        TreeToggle::InScope => "in scope",
                        _ => chip_label(*c),
                    };
                    QuickChip::filter(
                        label,
                        filter.is_on(*c),
                        Action::Target(TargetCmd::Filter(*c)),
                    )
                })
                .collect();
            if filter.is_active() {
                line.chips.push(QuickChip::command(
                    chip_label(TreeToggle::Clear),
                    Action::Target(TargetCmd::Filter(TreeToggle::Clear)),
                ));
            }
            let map = t.tree.map();
            let hosts = map
                .roots()
                .iter()
                .filter(|r| map.node(**r).is_some_and(|n| n.is_requested()))
                .count();
            line.count = Some(Count::of(hosts as u64, "hosts"));
        }
        // Lens (UA1, MAP-01): the open URL table holds its own filter and
        // chips; the line counts its URLs, not the Services tree's hosts.
        View::Services if t.services.urls.is_some() => {
            line.count = Some(Count::of(t.services.table_urls().len() as u64, "URLs"));
        }
        View::Services => {
            super::services::render::context_parts(t, &mut line, &key(super::SVC_TREE), cx);
        }
        View::Scope => {
            let n = rule_count(t.scope()) as u64;
            line.count = Some(Count::of(n, "rules"));
        }
        View::Credentials => {
            line.count = Some(Count::of(t.creds.refs.len() as u64, "credentials"));
        }
        View::Graph => {}
    }
    line
}

// ---- site map ---------------------------------------------------------------

fn tree_title(t: &Target) -> String {
    // `◌`-only origins (found by a tool, never requested) are not hosts
    // of the history yet (L6 QA).
    let map = t.tree.map();
    let hosts = map
        .roots()
        .iter()
        .filter(|r| map.node(**r).is_some_and(|n| n.is_requested()))
        .count();
    match hosts {
        0 => "Site map".to_owned(),
        1 => "Site map · 1 host".to_owned(),
        n => format!("Site map · {n} hosts"),
    }
}

/// The tree's bottom-border line: `No rules · all in scope` or the mark
/// legend (dropped below 24 cells), then, if the map hit a bound,
/// `Truncated at N items` (the map is full and stopped growing) or `Long
/// paths cut` (one path was too deep or long; the rest is complete), in
/// the shorter form `Map full` / `Paths cut`, or not at all, as room
/// allows. The legend comes first and always stays (QA-63).
pub(super) fn tree_note(
    map: &SiteMap,
    unconstrained: bool,
    width: u16,
    theme: &Theme,
) -> Option<Line<'static>> {
    let mut spans: Vec<Span<'static>> = if map.is_empty() {
        Vec::new()
    } else if unconstrained {
        vec![Span::styled("No rules · all in scope", theme.muted())]
    } else if width >= 24 {
        let ok = Style::default().fg(theme.ok);
        vec![
            Span::styled("●", ok),
            Span::styled(" in scope · ", theme.muted()),
            Span::styled("○", ok),
            Span::styled(" partly", theme.muted()),
        ]
    } else {
        Vec::new()
    };
    let forms: Vec<(String, Style)> = if map.is_truncated() {
        let warn = Style::default().fg(theme.warn);
        vec![
            (format!("Truncated at {} items", map.len()), warn),
            ("Map full".to_owned(), warn),
        ]
    } else if map.is_clipped() {
        vec![
            ("Long paths cut".to_owned(), theme.muted()),
            ("Paths cut".to_owned(), theme.muted()),
        ]
    } else {
        Vec::new()
    };
    // `border::draw_line` keeps 3 cells free at each end.
    let room = usize::from(width.saturating_sub(6));
    let used: usize = spans.iter().map(Span::width).sum();
    let sep = if spans.is_empty() { 0 } else { 3 };
    if let Some((text, style)) = forms
        .into_iter()
        .find(|(t, _)| used + sep + columns::cells(t) <= room)
    {
        if sep > 0 {
            spans.push(Span::styled(" · ", theme.muted()));
        }
        spans.push(Span::styled(text, style));
    }
    (!spans.is_empty()).then(|| Line::from(spans))
}

fn render_tree(
    t: &Target,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let title = tree_title(t);
    let block = pane_block(&title, focused(t, View::SiteMap, TREE, cx), theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let chain = t.pane_chain(TREE);
    let tree = &t.tree;
    let map = tree.map();

    // Bottom border (T6): "no rules" while no rule is enabled, else the
    // mark legend; then a bound note where it fits (QA-63).
    let unconstrained = tree.view().is_unconstrained();
    let note = if theme.shell.is_lens() {
        // Lens: the note shares the header rule with the title, so it gets
        // the rule's free run, and a legend that does not fit whole is left
        // out rather than cut to a bare `● in` (U1).
        let room = border::rule_room(rect, frame.buffer_mut());
        tree_note(map, unconstrained, room.saturating_add(6), theme)
            .filter(|n| n.width() <= usize::from(room))
    } else {
        tree_note(map, unconstrained, rect.width, theme)
    };
    if let Some(n) = note {
        border::draw_line(&n, rect, frame.buffer_mut(), theme);
    }

    if let Some(e) = tree.error() {
        empty_state(
            &["Site map unavailable".to_owned(), columns::clean(e)],
            inner,
            frame,
            theme,
        );
        return;
    }
    if map.is_empty() && t.filter.is_none() {
        if !tree.loaded() && tree.busy() {
            empty_state(&["Loading site map…".to_owned()], inner, frame, theme);
            return;
        }
        // A line that does not fit with a 1-cell gutter on each side breaks
        // before its placeholder: `Browse through` / `{listener}` (§14 #3).
        let fill = |l: &str| fill_marked(l, &chain, &cx.labels, &cx.values);
        let room = usize::from(inner.width.saturating_sub(2));
        let mut lines: Vec<Filled> = Vec::new();
        for l in MAP_PANES[TREE].empty {
            let whole = fill(l);
            match l.split_once(" {") {
                Some((head, tail)) if columns::cells(&whole.text) > room => {
                    lines.push(fill(head));
                    lines.push(fill(&format!("{{{tail}")));
                }
                _ => lines.push(whole),
            }
        }
        empty_state(&lines, inner, frame, theme);
        return;
    }
    let content = padded(inner, theme);
    // Lens (U2): the filter lives in the context line.
    let bar_rows = u16::from(!theme.shell.is_lens());
    if content.height < 1 + bar_rows || content.width < 8 {
        return;
    }
    let body = Rect {
        y: content.y + bar_rows,
        height: content.height - bar_rows,
        ..content
    };
    if bar_rows > 0 {
        let bar = Rect {
            height: 1,
            ..content
        };
        render_filter_bar(t, bar, frame, hits, cx, &chain);
    }
    hits.note(index, SLOT_TREE, LayoutNote::Area(body));
    let rows = tree.rows();
    if rows.is_empty() {
        let hosts = map.roots().len();
        let s = if hosts == 1 { "" } else { "s" };
        let search = cx
            .labels
            .primary_full(&Action::Search, &chain)
            .unwrap_or_else(|| "/".to_owned());
        let clear = cx
            .labels
            .primary_full(
                &Action::Target(TargetCmd::Filter(TreeToggle::Clear)),
                &chain,
            )
            .unwrap_or_else(|| "x".to_owned());
        empty_state(
            &[
                "No matching items".to_owned(),
                format!("{hosts} host{s} hidden by the filter"),
                format!("{search} edit · {clear} clear filters"),
            ],
            body,
            frame,
            theme,
        );
        return;
    }
    let constrained = !tree.view().is_unconstrained();
    for k in 0..body.height {
        let i = tree.offset() + usize::from(k);
        let Some(row) = rows.get(i) else { break };
        let Some(node) = map.node(row.id) else {
            continue;
        };
        let r = Rect {
            y: body.y + k,
            height: 1,
            ..body
        };
        let row_no = u64::try_from(i).unwrap_or(u64::MAX);
        hits.push(
            r,
            HitTarget::Row {
                tool: index,
                pane: TREE,
                row: row_no,
            },
        );
        let selected = tree.selected() == Some(i);
        let base = if selected {
            theme.selected()
        } else {
            Style::default().fg(theme.text)
        };
        let tint = |c| theme.tint(base, c, selected);
        let mut spans: Vec<Span> = Vec::with_capacity(8);
        spans.push(Span::styled(
            if selected { "▸" } else { " " },
            tint(theme.accent).add_modifier(Modifier::BOLD),
        ));
        let (mark, mark_style) = match (constrained, node.scope) {
            (false, _) => (" ", base),
            (true, ScopeMark::In) => ("●", tint(theme.ok)),
            (true, ScopeMark::Partial) => ("○", tint(theme.ok)),
            (true, ScopeMark::Out) => (" ", base),
        };
        spans.push(Span::styled(mark, mark_style));
        let indent = usize::from(row.depth).min(usize::from(body.width / 3)) * 2;
        spans.push(Span::styled(" ".repeat(indent + 1), base));
        let arrow = match (row.has_children, row.expanded) {
            (true, true) => "▼",
            (true, false) => "▶",
            (false, _) => " ",
        };
        let arrow_x = body.x + 3 + u16::try_from(indent).unwrap_or(0);
        spans.push(Span::styled(arrow, tint(theme.text_muted)));
        spans.push(Span::styled(" ", base));
        // L6: a URL a tool found and nothing requested yet is `◌`.
        let requested = node.is_requested();
        let count = if requested {
            node.stats.requests.to_string()
        } else {
            "◌".to_owned()
        };
        let params = !node.stats.params.is_empty();
        let used = 3 + indent + 2;
        let room = usize::from(body.width)
            .saturating_sub(used)
            .saturating_sub(columns::cells(&count) + 1)
            .saturating_sub(usize::from(params));
        let out = constrained && node.scope == ScopeMark::Out;
        let label_style = match (node.is_origin(), out || !requested) {
            (_, true) => tint(theme.text_muted),
            (true, false) => base.add_modifier(Modifier::BOLD),
            (false, false) => base,
        };
        let (label, label_style) = if node.label().is_empty() && !node.is_origin() {
            ("/".to_owned(), tint(theme.text_muted))
        } else {
            (columns::clean(node.label()), label_style)
        };
        let label = columns::fit(&label, u16::try_from(room).unwrap_or(u16::MAX));
        let label_w = columns::cells(&label);
        spans.push(Span::styled(label, label_style));
        if params {
            spans.push(Span::styled("?", tint(theme.text_muted)));
        }
        let gap = usize::from(body.width)
            .saturating_sub(used + label_w + usize::from(params) + columns::cells(&count));
        spans.push(Span::styled(" ".repeat(gap), base));
        spans.push(Span::styled(count, tint(theme.text_muted)));
        frame.render_widget(Paragraph::new(Line::from(spans)), r);
        if row.has_children && arrow_x < body.x + body.width {
            hits.push(
                Rect::new(arrow_x, r.y, 1, 1),
                HitTarget::Button(Box::new(Action::Target(TargetCmd::ToggleRow(row_no)))),
            );
        }
    }
}

fn chip_label(c: TreeToggle) -> &'static str {
    match c {
        TreeToggle::InScope => "scope",
        TreeToggle::Hide404 => "hide:404",
        TreeToggle::HideStatic => "hide:static",
        TreeToggle::Clear => "clear",
    }
}

fn render_filter_bar(
    t: &Target,
    bar: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    chain: &[crate::keymap::Context],
) {
    let theme = cx.theme;
    let filter = &t.tree.filter;
    let mut chips: Vec<TreeToggle> = CHIPS.to_vec();
    let clear = filter.is_active().then_some(TreeToggle::Clear);
    let width = |v: &[TreeToggle]| -> u16 {
        v.iter()
            .chain(clear.iter())
            .map(|c| u16::try_from(chip_label(*c).len()).unwrap_or(0) + 1)
            .sum()
    };
    while !chips.is_empty() && width(&chips).saturating_add(MIN_TEXT) > bar.width {
        chips.pop();
    }
    let cw = width(&chips).min(bar.width);
    let mut x = bar.x + bar.width - cw;
    for c in chips.iter().chain(clear.iter()) {
        let label = chip_label(*c);
        x = x.saturating_add(1);
        let w = u16::try_from(label.len())
            .unwrap_or(0)
            .min((bar.x + bar.width).saturating_sub(x));
        let style = if *c == TreeToggle::Clear {
            Style::default().fg(theme.key).add_modifier(Modifier::BOLD)
        } else if filter.is_on(*c) {
            Style::default()
                .fg(theme.key)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            theme.muted()
        };
        let r = Rect::new(x, bar.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(label, style)), r);
        hits.push(
            r,
            HitTarget::Button(Box::new(Action::Target(TargetCmd::Filter(*c)))),
        );
        x = x.saturating_add(w);
    }
    let text_area = Rect {
        width: bar.width.saturating_sub(cw),
        ..bar
    };
    hits.push(text_area, HitTarget::Button(Box::new(Action::Search)));
    let line = match &t.filter {
        Some(f) => {
            let prefix = "Filter: ";
            let room = usize::from(text_area.width)
                .saturating_sub(prefix.len() + 1)
                .max(1);
            let chars: Vec<char> = f.text().chars().collect();
            let start = f.caret().saturating_sub(room);
            let shown: String = chars.iter().skip(start).take(room).collect();
            let before: String = chars
                .get(start..f.caret().min(chars.len()))
                .unwrap_or_default()
                .iter()
                .collect();
            let caret_x = prefix.len() + columns::cells(&columns::clean(&before));
            if focused(t, View::SiteMap, TREE, cx) {
                let x = text_area.x + u16::try_from(caret_x).unwrap_or(0);
                if x < text_area.x + text_area.width {
                    frame.set_cursor_position(Position::new(x, text_area.y));
                }
            }
            let mut spans = vec![
                Span::styled(prefix, theme.accented()),
                Span::styled(columns::clean(&shown), Style::default().fg(theme.text)),
            ];
            if f.text().is_empty() {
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

// ---- contents ---------------------------------------------------------------

/// Contents columns at `width` cells: `# Method URL Status`, then Length,
/// MIME and Took while they fit; URL takes the rest.
fn contents_columns(
    width: u16,
    id_digits: u16,
    sorted: HistoryColumn,
) -> Vec<(HistoryColumn, u16)> {
    let avail = width.saturating_sub(PREFIX);
    let min = |c: HistoryColumn| -> u16 {
        let base = match c {
            HistoryColumn::Id => id_digits.max(2),
            HistoryColumn::Url => 10,
            _ => 6,
        };
        if c == sorted {
            base.max(u16::try_from(c.header().len()).unwrap_or(0) + 1)
        } else {
            base
        }
    };
    let mut shown = vec![
        HistoryColumn::Id,
        HistoryColumn::Method,
        HistoryColumn::Url,
        HistoryColumn::Status,
    ];
    let cost = |cols: &[HistoryColumn]| -> u16 {
        cols.iter().map(|c| min(*c)).sum::<u16>()
            + u16::try_from(cols.len().saturating_sub(1)).unwrap_or(0)
    };
    for c in [
        HistoryColumn::Length,
        HistoryColumn::Mime,
        HistoryColumn::Duration,
    ] {
        let mut with = shown.clone();
        with.push(c);
        if cost(&with) > avail {
            break;
        }
        shown = with;
    }
    let spare = avail.saturating_sub(cost(&shown));
    shown
        .iter()
        .map(|c| {
            let w = min(*c);
            (
                *c,
                if *c == HistoryColumn::Url {
                    w + spare
                } else {
                    w
                },
            )
        })
        .collect()
}

fn contents_title(t: &Target) -> String {
    match (t.contents.node(), t.contents.matched()) {
        (Some(_), Some(1)) => "Contents · 1 request".to_owned(),
        (Some(_), Some(n)) => format!("Contents · {n} requests"),
        _ => "Contents".to_owned(),
    }
}

/// The selected item's aggregates in one line: status classes, MIME
/// kinds, parameter names.
fn info_line(t: &Target, width: u16, theme: &Theme) -> Option<Line<'static>> {
    let id = t.tree.selected_id()?;
    let node = t.tree.map().node(id)?;
    let s = &node.stats;
    let mut spans: Vec<Span> = Vec::new();
    for c in s.status.classes() {
        let fg = match c {
            2 => theme.ok,
            3 => theme.info,
            4 => theme.warn,
            5 => theme.danger,
            _ => theme.text_muted,
        };
        spans.push(Span::styled(format!("{c}xx "), Style::default().fg(fg)));
    }
    if s.status.has_other() {
        spans.push(Span::styled("err ", Style::default().fg(theme.danger)));
    }
    let kinds: Vec<&str> = s.mime.kinds().map(|k| k.as_str()).collect();
    if !kinds.is_empty() {
        spans.push(Span::styled(
            format!("· {} ", kinds.join(" ")),
            theme.muted(),
        ));
    }
    if !s.params.is_empty() {
        let names: Vec<String> = s
            .params
            .iter()
            .map(|p| format!("?{}", columns::clean(p)))
            .collect();
        let more = if s.params_truncated { " …" } else { "" };
        spans.push(Span::styled(
            format!("· {}{more}", names.join(" ")),
            Style::default().fg(theme.text),
        ));
    }
    let text: String = spans.iter().map(|s| s.content.as_ref()).collect();
    if columns::cells(&text) > usize::from(width) {
        // Cut the last span to fit.
        let mut out: Vec<Span> = Vec::new();
        let mut used = 0usize;
        for sp in spans {
            let w = columns::cells(&sp.content);
            if used + w <= usize::from(width) {
                used += w;
                out.push(sp);
            } else {
                let room = u16::try_from(usize::from(width).saturating_sub(used)).unwrap_or(0);
                if room > 1 {
                    out.push(Span::styled(columns::fit(&sp.content, room), sp.style));
                }
                break;
            }
        }
        return Some(Line::from(out));
    }
    Some(Line::from(spans))
}

#[allow(clippy::too_many_arguments)]
fn render_contents(
    t: &Target,
    index: TabId,
    rect: Rect,
    deck: Option<&Slot>,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let title = contents_title(t);
    let block = slot_block(t, CONTENTS, &title, false, rect, deck, hits, cx);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let chain = t.pane_chain(CONTENTS);
    let table = &t.contents;
    if table.node().is_none() && t.tree.map().is_empty() {
        // Nothing to select yet (§14 #4).
        empty_state(&[NO_HOSTS.to_owned()], inner, frame, theme);
        return;
    }
    // L6 QA: a `◌` node has no rows to list.
    let unrequested = t
        .tree
        .selected_id()
        .and_then(|id| t.tree.map().node(id))
        .is_some_and(|n| !n.is_requested());
    if unrequested {
        empty_state(
            &[
                "Not requested yet · found by ffuf".to_owned(),
                "Send it to Recast from Services › URLs".to_owned(),
            ],
            inner,
            frame,
            theme,
        );
        return;
    }
    if table.node().is_none() {
        let lines: Vec<Filled> = MAP_PANES[CONTENTS]
            .empty
            .iter()
            .map(|l| fill_marked(l, &chain, &cx.labels, &cx.values))
            .collect();
        empty_state(&lines, inner, frame, theme);
        return;
    }
    let content = padded(inner, theme);
    if content.height < 3 || content.width < 10 {
        return;
    }
    let bar = Rect {
        height: 1,
        ..content
    };
    let header = Rect {
        y: content.y + 1,
        height: 1,
        ..content
    };
    let body = Rect {
        y: content.y + 2,
        height: content.height - 2,
        ..content
    };
    if let Some(line) = info_line(t, bar.width, theme) {
        frame.render_widget(Paragraph::new(line), bar);
    }
    hits.note(index, SLOT_CONTENTS, LayoutNote::Area(body));
    let id_digits = (table.offset()..table.offset() + u64::from(body.height))
        .filter_map(|i| table.row(i))
        .map(|r| r.id.0.to_string().len())
        .max()
        .unwrap_or(2);
    let (sorted, dir) = table.sort();
    let cols = contents_columns(content.width, u16::try_from(id_digits).unwrap_or(2), sorted);
    // Header (click sorts).
    let hstyle = Style::default()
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
            _ => "",
        };
        let style = if *c == sorted {
            hstyle.fg(theme.text)
        } else {
            hstyle
        };
        spans.push(Span::styled(
            columns::pad(
                &format!("{}{arrow}", c.header()),
                *w,
                columns::right_aligned(*c),
            ),
            style,
        ));
        if sort_column(*c).is_some() {
            hits.push(
                Rect::new(x, header.y, *w, 1),
                HitTarget::Button(Box::new(Action::Target(TargetCmd::SortBy(*c)))),
            );
        }
        x += w;
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), header);
    if let Some(e) = table.error() {
        empty_state(
            &["Contents unavailable".to_owned(), columns::clean(e)],
            body,
            frame,
            theme,
        );
        return;
    }
    match table.matched() {
        None => {
            empty_state(&["Loading…".to_owned()], body, frame, theme);
            return;
        }
        Some(0) => {
            empty_state(&["No requests here".to_owned()], body, frame, theme);
            return;
        }
        Some(_) => {}
    }
    for k in 0..body.height {
        let i = table.offset() + u64::from(k);
        if table.matched().is_some_and(|m| i >= m) {
            break;
        }
        let r = Rect {
            y: body.y + k,
            height: 1,
            ..body
        };
        hits.push(
            r,
            HitTarget::Row {
                tool: index,
                pane: CONTENTS,
                row: i,
            },
        );
        let line = match table.row(i) {
            Some(row) => row_line(row, table.selected() == Some(i), &cols, theme),
            None => Line::styled("  …", theme.muted()),
        };
        frame.render_widget(Paragraph::new(line), r);
    }
}

/// `Response · 200 · 89 B` (classic). Under the lens shell (U4, shell.md
/// L18) a header never repeats the bytes under it: the status only while
/// the response's line 1 is scrolled off screen.
fn message_title(t: &Target, pane: usize, lens: bool) -> String {
    let base = if pane == REQUEST {
        "Request"
    } else {
        "Response"
    };
    let Some(l) = t.selected_record() else {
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
    let status_shown = !lens || l.response.as_ref().is_some_and(|e| !e.at_top());
    if pane == RESPONSE && status_shown {
        if let Some(s) = l.record.summary.status {
            parts.push(s.to_string());
        }
    }
    parts.push(columns::size(msg.len() as u64));
    parts.join(" · ")
}

#[allow(clippy::too_many_arguments)]
fn render_message(
    t: &Target,
    index: TabId,
    pane: usize,
    rect: Rect,
    deck: Option<&Slot>,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let is_focused = focused(t, View::SiteMap, pane, cx);
    let title = message_title(t, pane, theme.shell.is_lens());
    let record = t.selected_record();
    let editor = record.and_then(|l| {
        if pane == REQUEST {
            Some(&l.request)
        } else {
            l.response.as_ref()
        }
    });
    let full = record.and_then(|l| {
        if pane == REQUEST {
            Some(l.record.request.len())
        } else {
            l.record.response.as_ref().map(|m| m.len())
        }
    });
    let caveat = editor.is_some_and(|ed| {
        let own: Vec<String> = full.and_then(truncation_caveat).into_iter().collect();
        border::has_caveat(&ed.status(), &own)
    });
    let block = slot_block(t, pane, &title, caveat, rect, deck, hits, cx);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let chain = t.pane_chain(pane);
    if let (Some(ed), Some(_)) = (editor, record) {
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
            &ed.status(),
            full.and_then(truncation_caveat),
            is_focused,
            rect,
            frame.buffer_mut(),
            hits,
            theme,
        );
        return;
    }
    let selected = t.contents.selected_id();
    let lines: Vec<Filled> = match (selected, record) {
        (Some(_), Some(_)) => vec!["No response".into(), "Only the request was recorded".into()],
        (Some(id), None) if t.load_error.as_ref().is_some_and(|(e, _)| *e == id) => vec![
            format!("Cannot show {id}").into(),
            columns::clean(t.load_error.as_ref().map_or("", |(_, e)| e.as_str())).into(),
        ],
        (Some(id), None) => vec![format!("Loading {id}…").into()],
        (None, _) => MAP_PANES
            .get(pane)
            .map(|s| {
                s.empty
                    .iter()
                    .map(|l| fill_marked(l, &chain, &cx.labels, &cx.values))
                    .collect()
            })
            .unwrap_or_default(),
    };
    empty_state(&lines, inner, frame, theme);
}

// ---- scope ------------------------------------------------------------------

/// One rule row: `[x] text  # comment`.
fn rule_line(r: &ScopeRule, selected: bool, width: u16, theme: &Theme) -> Line<'static> {
    let base = if selected {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    let tint = |c| theme.tint(base, c, selected);
    let box_ = if r.enabled { "[x]" } else { "[ ]" };
    let text_style = if r.enabled {
        base
    } else {
        tint(theme.text_muted)
    };
    let mut spans = vec![
        Span::styled(
            if selected { "▸" } else { " " },
            tint(theme.accent).add_modifier(Modifier::BOLD),
        ),
        Span::styled(" ", base),
        Span::styled(
            box_,
            tint(if r.enabled {
                theme.ok
            } else {
                theme.text_muted
            }),
        ),
        Span::styled(" ", base),
    ];
    let room = width.saturating_sub(6);
    let text = rule_text(r);
    let comment = (!r.comment.is_empty()).then(|| format!("  # {}", columns::clean(&r.comment)));
    let tw = u16::try_from(columns::cells(&text)).unwrap_or(u16::MAX);
    let shown = columns::fit(&text, room);
    let used = u16::try_from(columns::cells(&shown)).unwrap_or(0);
    spans.push(Span::styled(shown, text_style));
    if let Some(c) = comment.filter(|_| tw < room) {
        spans.push(Span::styled(
            columns::fit(&c, room.saturating_sub(used)),
            tint(theme.text_muted),
        ));
    }
    let total: usize = spans.iter().map(|s| s.width()).sum();
    spans.push(Span::styled(
        " ".repeat(usize::from(width).saturating_sub(total)),
        base,
    ));
    Line::from(spans)
}

fn render_rules(
    t: &Target,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let scope = t.scope();
    let n = rule_count(scope);
    let title = match (scope.include.len(), scope.exclude.len()) {
        (0, 0) => "Scope".to_owned(),
        (i, e) => format!("Scope · {i} include · {e} exclude"),
    };
    let block = pane_block(&title, focused(t, View::Scope, RULES, cx), theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let chain = t.pane_chain(RULES);
    if let Some(p) = &t.scope_path {
        // QA-CQ4-T1: once the project folder is gone the scope is not
        // saved anywhere; the header must not name a path as if it were.
        let line = if t.project_gone {
            Line::from(Span::styled(
                SCOPE_NOT_SAVED,
                Style::default().fg(theme.danger),
            ))
        } else {
            Line::from(Span::styled(
                format!("Saved to {}", columns::clean(p)),
                theme.muted(),
            ))
        };
        border::draw_line(&line, rect, frame.buffer_mut(), theme);
    }
    let content = padded(inner, theme);
    if content.height < 3 || content.width < 10 {
        return;
    }
    // Toolbar: buttons, each also a palette action.
    let bar = Rect {
        height: 1,
        ..content
    };
    let mut x = bar.x;
    let end = bar.x + bar.width;
    for (label, cmd, needs_rule) in [
        ("+ Include", TargetCmd::RuleAddInclude, false),
        ("+ Exclude", TargetCmd::RuleAddExclude, false),
        ("Edit", TargetCmd::RuleEdit, true),
        ("Remove", TargetCmd::RuleRemove, true),
        ("Import…", TargetCmd::Import, false),
        ("Export…", TargetCmd::Export, false),
    ] {
        let w = u16::try_from(columns::cells(label)).unwrap_or(0);
        if x + w > end {
            break;
        }
        let on = !needs_rule || t.selected_rule().is_some();
        let style = if on {
            Style::default().fg(theme.key).add_modifier(Modifier::BOLD)
        } else {
            theme.muted()
        };
        let r = Rect::new(x, bar.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(label, style)), r);
        // QA-2362: a greyed button still answers a click, with the reason
        // (its action toasts why it cannot run), never silence.
        hits.push(r, HitTarget::Button(Box::new(Action::Target(cmd))));
        x = x.saturating_add(w).saturating_add(2);
    }
    let body = Rect {
        y: content.y + 2,
        height: content.height.saturating_sub(2),
        ..content
    };
    hits.note(index, SLOT_RULES, LayoutNote::Area(body));
    if n == 0 {
        let lines: Vec<Filled> = SCOPE_PANES[RULES]
            .empty
            .iter()
            .map(|l| fill_marked(l, &chain, &cx.labels, &cx.values))
            .collect();
        empty_state(&lines, body, frame, theme);
        return;
    }
    // Lines: header, includes, blank, header, excludes.
    enum L<'a> {
        Head(String),
        Note(&'static str),
        Warn(&'static str),
        Blank,
        Rule(usize, &'a ScopeRule),
    }
    let mut lines: Vec<L> = Vec::with_capacity(n + 4);
    lines.push(L::Head(format!("Include ({})", scope.include.len())));
    // T1: the view states the rule; excludes always apply. Disabled
    // includes do not count.
    if scope.include.is_empty() {
        lines.push(L::Note("None · everything not excluded is in scope"));
    } else if scope.is_empty() {
        lines.push(L::Warn(
            "! All disabled · everything not excluded is in scope",
        ));
    }
    lines.extend(scope.include.iter().enumerate().map(|(i, r)| L::Rule(i, r)));
    lines.push(L::Blank);
    lines.push(L::Head(format!("Exclude ({})", scope.exclude.len())));
    let inc = scope.include.len();
    lines.extend(
        scope
            .exclude
            .iter()
            .enumerate()
            .map(|(i, r)| L::Rule(inc + i, r)),
    );
    let head = Style::default().fg(theme.text).add_modifier(Modifier::BOLD);
    for (k, l) in lines
        .iter()
        .skip(t.rules.offset)
        .take(usize::from(body.height))
        .enumerate()
    {
        let r = Rect {
            y: body.y + u16::try_from(k).unwrap_or(0),
            height: 1,
            ..body
        };
        let line = match l {
            L::Head(h) => Line::from(Span::styled(h.clone(), head)),
            L::Note(text) => Line::from(Span::styled(format!("  {text}"), theme.muted())),
            L::Warn(text) => Line::from(Span::styled(
                format!("  {text}"),
                Style::default().fg(theme.warn),
            )),
            L::Blank => Line::raw(""),
            L::Rule(i, rule) => {
                hits.push(
                    r,
                    HitTarget::Row {
                        tool: index,
                        pane: RULES,
                        row: u64::try_from(*i).unwrap_or(u64::MAX),
                    },
                );
                rule_line(rule, t.rules.selected == Some(*i), r.width, theme)
            }
        };
        frame.render_widget(Paragraph::new(line), r);
        // T10: the `[x]` box toggles its rule.
        if let L::Rule(i, _) = l {
            hits.push(
                Rect::new(r.x + 2, r.y, 3.min(r.width.saturating_sub(2)), 1),
                HitTarget::Button(Box::new(Action::Target(TargetCmd::RuleToggleAt(
                    u64::try_from(*i).unwrap_or(u64::MAX),
                )))),
            );
        }
    }
}

// ---- credentials (S6) -------------------------------------------------------

/// The Credentials list: keychain status, toolbar, header, rows.
fn render_creds(
    t: &Target,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let refs = &t.creds.refs;
    let title = match refs.len() {
        0 => "Credentials".to_owned(),
        n => format!("Credentials · {n}"),
    };
    let block = pane_block(&title, focused(t, View::Credentials, CREDS, cx), theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    // QA-182: the list's keys even while a form is open over it.
    let chain = super::base_chain(t, CREDS);
    let content = padded(inner, theme);
    if content.height < 3 || content.width < 10 {
        return;
    }
    // Keychain status: where secrets live, or why they cannot.
    let (status, danger) = super::creds::status_line(t.creds.status.as_ref(), content.width);
    let style = if danger {
        Style::default().fg(theme.danger)
    } else {
        theme.muted()
    };
    frame.render_widget(
        Paragraph::new(Span::styled(status, style)),
        Rect {
            height: 1,
            ..content
        },
    );
    let down = t.creds.unavailable();
    // Toolbar: buttons, each also a palette action.
    let bar = Rect {
        y: content.y + 1,
        height: 1,
        ..content
    };
    let mut x = bar.x;
    let end = bar.x + bar.width;
    let any = t.creds.selected().is_some();
    // While the keychain is unavailable: Add and Test unlock greyed (a click
    // says why), Check again offered first (UX §16.1 fix-now 1).
    let mut buttons: Vec<(&str, TargetCmd, bool)> = Vec::new();
    if down {
        buttons.push(("Check again", TargetCmd::CredRecheck, true));
    }
    buttons.extend([
        ("+ Add", TargetCmd::CredAdd, !down),
        ("Edit", TargetCmd::CredEdit, any),
        ("Test unlock", TargetCmd::CredTest, any && !down),
        ("Delete", TargetCmd::CredDelete, any),
    ]);
    for (label, cmd, on) in buttons {
        let w = u16::try_from(columns::cells(label)).unwrap_or(0);
        if x + w > end {
            break;
        }
        let style = if on {
            Style::default().fg(theme.key).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.text_disabled)
        };
        let r = Rect::new(x, bar.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(label, style)), r);
        // QA-2403: a greyed button still takes the click and its action
        // says why (`Can't add a credential: …`), never a silent no-op.
        hits.push(r, HitTarget::Button(Box::new(Action::Target(cmd))));
        x = x.saturating_add(w).saturating_add(2);
    }
    let body = Rect {
        y: content.y + 3,
        height: content.height.saturating_sub(3),
        ..content
    };
    let teach: Vec<Filled> = super::creds::unavailable_lines(t.creds.status.as_ref())
        .iter()
        .map(|l| fill_marked(l, &chain, &cx.labels, &cx.values))
        .collect();
    if refs.is_empty() {
        hits.note(index, SLOT_CREDS, LayoutNote::Area(body));
        let lines: Vec<Filled> = if down {
            teach
        } else {
            CREDS_PANES[CREDS]
                .empty
                .iter()
                .map(|l| fill_marked(l, &chain, &cx.labels, &cx.values))
                .collect()
        };
        empty_state(&lines, body, frame, theme);
        return;
    }
    // With rows, the teaching lines go under the table when they fit.
    let teach_rows = u16::try_from(teach.len()).unwrap_or(u16::MAX);
    let rows_n = u16::try_from(refs.len().saturating_sub(t.creds.list.offset)).unwrap_or(u16::MAX);
    let body = if down && !teach.is_empty() && body.height >= rows_n.saturating_add(teach_rows + 1)
    {
        let under = Rect {
            y: body.y + body.height - teach_rows,
            height: teach_rows,
            ..body
        };
        empty_state(&teach, under, frame, theme);
        Rect {
            height: body.height - teach_rows - 1,
            ..body
        }
    } else {
        body
    };
    // Columns: label, kind, user, secret, hosts (the rest). Narrow
    // widths drop hosts first, then the kind.
    let w = body.width;
    let label_w: u16 = if w >= 70 { 22 } else { 16 };
    let kind_w: u16 = if w >= 54 { 10 } else { 0 };
    let who_w: u16 = if w >= 70 { 20 } else { 14 };
    let secret_w: u16 = 7;
    let fixed = 2 + label_w + kind_w + who_w + secret_w;
    let hosts_w = w.saturating_sub(fixed + 1);
    let header = Rect {
        y: content.y + 2,
        height: 1,
        ..content
    };
    let head_style = Style::default().fg(theme.text).add_modifier(Modifier::BOLD);
    let cell = |text: &str, width: u16| -> String {
        if width == 0 {
            return String::new();
        }
        let shown = columns::fit(text, width.saturating_sub(1));
        let pad = usize::from(width).saturating_sub(columns::cells(&shown));
        format!("{shown}{}", " ".repeat(pad))
    };
    let mut head = format!(
        "  {}{}{}{}",
        cell("Label", label_w),
        cell("Kind", kind_w),
        cell("User", who_w),
        cell("Secret", secret_w)
    );
    if hosts_w >= 6 {
        head.push_str(&cell("Hosts", hosts_w));
    }
    frame.render_widget(
        Paragraph::new(Span::styled(columns::fit(&head, header.width), head_style)),
        header,
    );
    hits.note(index, SLOT_CREDS, LayoutNote::Area(body));
    let offset = t.creds.list.offset;
    for (k, r) in refs
        .iter()
        .enumerate()
        .skip(offset)
        .take(usize::from(body.height))
    {
        let row = Rect {
            y: body.y + u16::try_from(k - offset).unwrap_or(0),
            height: 1,
            ..body
        };
        let selected = t.creds.list.selected == Some(k);
        let base = if selected {
            theme.selected()
        } else {
            Style::default().fg(theme.text)
        };
        let tint = |c| theme.tint(base, c, selected);
        let [label, kind, who, hosts, secret] = row_cells(r);
        let mut spans = vec![
            Span::styled(
                if selected { "▸ " } else { "  " },
                tint(theme.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(cell(&label, label_w), base),
            Span::styled(cell(&kind, kind_w), tint(theme.text_muted)),
            Span::styled(cell(&who, who_w), base),
            Span::styled(
                cell(&secret, secret_w),
                tint(if r.has_secret {
                    theme.ok
                } else {
                    theme.text_muted
                }),
            ),
        ];
        if hosts_w >= 6 {
            spans.push(Span::styled(cell(&hosts, hosts_w), tint(theme.text_muted)));
        }
        let used: usize = spans.iter().map(|s| s.width()).sum();
        spans.push(Span::styled(
            " ".repeat(usize::from(row.width).saturating_sub(used)),
            base,
        ));
        frame.render_widget(Paragraph::new(Line::from(spans)), row);
        hits.push(
            row,
            HitTarget::Row {
                tool: index,
                pane: CREDS,
                row: u64::try_from(k).unwrap_or(u64::MAX),
            },
        );
    }
}

/// The credential form: one row per field, help, keys, buttons.
fn render_cred_form(
    form: &super::creds::CredForm,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let fields = form.fields();
    let n = u16::try_from(fields.len()).unwrap_or(7);
    // Fields, help, keys, blank, buttons.
    let rows = n + 4;
    let inner = modal_frame(form.title(), area, rows, frame, hits, theme);
    if inner.height < rows || inner.width < 24 {
        return;
    }
    let label_w: u16 = 11;
    for (k, f) in fields.iter().enumerate() {
        let y = inner.y + u16::try_from(k).unwrap_or(0);
        let row = Rect::new(inner.x + 1, y, inner.width.saturating_sub(2), 1);
        let is_focus = form.focus == *f;
        let bad = form.error.as_ref().is_some_and(|(e, _)| e == f);
        let label_style = match (is_focus, bad) {
            (_, true) => Style::default()
                .fg(theme.danger)
                .add_modifier(Modifier::BOLD),
            (true, false) => theme.accented(),
            (false, false) => Style::default().fg(theme.text),
        };
        frame.render_widget(
            Paragraph::new(Span::styled(f.label(form.kind), label_style)),
            Rect {
                width: label_w,
                ..row
            },
        );
        let field = Rect {
            x: row.x + label_w,
            width: row.width.saturating_sub(label_w),
            ..row
        };
        hits.push(
            field,
            HitTarget::Button(Box::new(Action::Target(TargetCmd::FormField(
                u8::try_from(f.index()).unwrap_or(0),
            )))),
        );
        match (f, form.input(*f)) {
            (CredField::Secret, Some(input)) => {
                // Masked: bullets, the caret at the end of them.
                let typed = !input.text().is_empty();
                // QA-2906: after a kind change the empty field says why a
                // new secret is asked for (`warn`; the words carry it in
                // 16 colours and without colour).
                let notice = (!typed).then(|| form.kind_notice()).flatten();
                let shown = notice.clone().unwrap_or_else(|| form.secret_shown());
                let fg = match (typed, notice.is_some()) {
                    (true, _) => theme.text,
                    (false, true) => theme.warn,
                    (false, false) => theme.text_muted,
                };
                let base = Style::default()
                    .fg(fg)
                    .bg(theme.bg)
                    .add_modifier(Modifier::UNDERLINED);
                let text = columns::fit(&shown, field.width.saturating_sub(1));
                let pad = usize::from(field.width).saturating_sub(columns::cells(&text));
                frame.render_widget(
                    Paragraph::new(Line::from(vec![
                        Span::styled(text.clone(), base),
                        Span::styled(" ".repeat(pad), base),
                    ])),
                    field,
                );
                if is_focus {
                    let at = if typed {
                        u16::try_from(columns::cells(&text)).unwrap_or(0)
                    } else {
                        0
                    };
                    frame.set_cursor_position(Position::new(field.x.saturating_add(at), field.y));
                }
            }
            (_, Some(input)) => input_line(input, field, is_focus, None, frame, theme),
            (_, None) => {
                let text = format!("‹ {} ›", form.kind.title());
                let style = if is_focus {
                    Style::default().fg(theme.key).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.text)
                };
                frame.render_widget(Paragraph::new(Span::styled(text, style)), field);
                if is_focus {
                    frame.set_cursor_position(Position::new(field.x.saturating_add(2), field.y));
                }
            }
        }
    }
    let help = Rect::new(inner.x + 1, inner.y + n, inner.width.saturating_sub(2), 1);
    let (text, style) = match (&form.error, form.waiting) {
        (Some((_, e)), _) => (columns::clean(e), Style::default().fg(theme.danger)),
        (None, Some(_)) => ("Saving to the keychain…".to_owned(), theme.muted()),
        (None, None) => (form.help().to_owned(), theme.muted()),
    };
    frame.render_widget(
        Paragraph::new(Span::styled(columns::fit(&text, help.width), style)),
        help,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            columns::fit("Enter saves · Tab next field · Esc cancels", help.width),
            theme.muted(),
        )),
        Rect {
            y: help.y + 1,
            ..help
        },
    );
    buttons(
        "Save",
        inner,
        inner.y + inner.height - 1,
        frame,
        hits,
        theme,
    );
}

// ---- modals -----------------------------------------------------------------

/// A modal frame centred in `area`: dims the tool, swallows clicks.
fn modal_frame(
    title: &str,
    area: Rect,
    rows: u16,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Rect {
    modal_frame_w(title, area, rows, MODAL_MAX_WIDTH, frame, hits, theme)
}

/// [`modal_frame`] at most `max_w` cells wide.
fn modal_frame_w(
    title: &str,
    area: Rect,
    rows: u16,
    max_w: u16,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Rect {
    frame
        .buffer_mut()
        .set_style(area, Style::default().fg(theme.border));
    hits.push(area, HitTarget::Backdrop);
    let w = area.width.saturating_sub(2).min(max_w);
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

/// Widest the path prompt grows to show an error in full (QA-184).
const PATH_ERROR_WIDTH: u16 = 100;

/// An import error (engine text, escaped) word-wrapped to `w` cells in
/// at most `max` lines, the last one cut with `…` when it needs more.
fn path_error_lines(error: &str, w: u16, max: usize) -> Vec<String> {
    let w = w.max(10);
    let mut lines = crate::ui::word_wrap(&columns::clean(error), w);
    if lines.len() > max {
        let rest = lines.split_off(max.saturating_sub(1)).join(" ");
        lines.push(columns::fit(&rest, w));
    }
    lines
}

/// Buttons centred on `y`: release buttons for `Confirm` / `Cancel`.
fn buttons(
    confirm: &str,
    inner: Rect,
    y: u16,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    buttons_with(confirm, "Cancel", inner, y, frame, hits, theme);
}

/// [`buttons`] with the cancel button named `cancel` (`Skip all`).
fn buttons_with(
    confirm: &str,
    cancel: &str,
    inner: Rect,
    y: u16,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let texts = [format!("[ {confirm} ]"), format!("[ {cancel} ]")];
    let gap: u16 = 3;
    let total = texts
        .iter()
        .map(|t| u16::try_from(columns::cells(t)).unwrap_or(0))
        .sum::<u16>()
        + gap;
    let mut x = inner.x + inner.width.saturating_sub(total) / 2;
    for (i, (text, action)) in texts
        .iter()
        .zip([Action::Confirm, Action::Cancel])
        .enumerate()
    {
        let w = u16::try_from(columns::cells(text))
            .unwrap_or(0)
            .min((inner.x + inner.width).saturating_sub(x));
        let r = Rect::new(x, y, w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(text.clone(), theme.button(false, i == 0))),
            r,
        );
        hits.push(r, HitTarget::ReleaseButton(Box::new(action)));
        x = x.saturating_add(w).saturating_add(gap);
    }
}

/// The `Edit command…` modal (L5): the program, one field per argument
/// (a window around the focus when they do not all fit), the `↺ Reset`
/// row, the reason or the help (two rows, wrapped), the keys and
/// `[ Apply ]  [ Cancel ]`. It widens with the terminal up to
/// [`ARGS_MAX_WIDTH`] (L3/L5 review M2).
fn render_args_editor(
    e: &super::args::ArgsEditor,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    use super::args::{ArgsFocus, KEYS, PLACEHOLDERS};
    // Blank, program, fields, reset, help ×2, keys, blank, buttons.
    const FIXED: u16 = 8;
    let n = e.fields.len();
    let room = usize::from(area.height.saturating_sub(2 + FIXED + 2)).max(1);
    let shown = n.min(room);
    let title = format!("Edit command · {}", columns::clean(&e.label));
    let rows = u16::try_from(shown)
        .unwrap_or(u16::MAX)
        .saturating_add(FIXED);
    let inner = modal_frame_w(
        &columns::fit(&title, ARGS_MAX_WIDTH.saturating_sub(8)),
        area,
        rows,
        ARGS_MAX_WIDTH,
        frame,
        hits,
        theme,
    );
    if inner.height < FIXED + 1 || inner.width < 24 {
        return;
    }
    let row = |i: u16| Rect::new(inner.x + 2, inner.y + i, inner.width.saturating_sub(4), 1);
    let focus_field = match e.focus {
        ArgsFocus::Field(k) => k,
        ArgsFocus::Reset => n.saturating_sub(1),
    };
    let start = focus_field
        .saturating_add(1)
        .saturating_sub(shown)
        .min(n.saturating_sub(shown));
    let mut head = format!("Program  {}", columns::clean(&e.program));
    if shown < n {
        head = format!("{head} · {}-{} of {n}", start + 1, (start + shown).min(n));
    }
    frame.render_widget(
        Paragraph::new(Span::styled(
            columns::fit(&head, row(1).width),
            theme.muted(),
        )),
        row(1),
    );
    for (slot, k) in (start..start + shown).enumerate() {
        let Some(input) = e.fields.get(k) else { break };
        let y = 2 + u16::try_from(slot).unwrap_or(0);
        let r = row(y);
        let label = format!("{:>2}  ", k + 1);
        let at_fault = e.error.as_ref().is_some_and(|(f, _)| *f == Some(k));
        let style = if at_fault {
            Style::default().fg(theme.danger)
        } else {
            theme.muted()
        };
        frame.render_widget(
            Paragraph::new(Span::styled(label.clone(), style)),
            Rect { width: 4, ..r },
        );
        let field = Rect {
            x: r.x + 4,
            width: r.width.saturating_sub(4),
            ..r
        };
        let focused = e.focus == ArgsFocus::Field(k);
        let placeholder = (k + 1 == n).then_some("add an argument");
        input_line(input, field, focused, placeholder, frame, theme);
        if let Ok(i) = u8::try_from(k) {
            hits.push(
                r,
                HitTarget::Button(Box::new(Action::Target(TargetCmd::FormField(i)))),
            );
        }
    }
    let after = 2 + u16::try_from(shown).unwrap_or(0);
    let reset = row(after);
    let reset_text = "↺ Reset to the action's command";
    let reset_style = if e.focus == ArgsFocus::Reset {
        theme.button(false, true)
    } else {
        Style::default().fg(theme.accent)
    };
    let w = u16::try_from(columns::cells(reset_text))
        .unwrap_or(0)
        .min(reset.width);
    frame.render_widget(
        Paragraph::new(Span::styled(reset_text, reset_style)),
        Rect { width: w, ..reset },
    );
    hits.push(
        Rect { width: w, ..reset },
        HitTarget::Button(Box::new(Action::Target(TargetCmd::ArgsReset))),
    );
    let width = row(after + 1).width;
    let (text, style) = match (&e.error, &e.warning) {
        (Some((_, why)), _) => (columns::clean(why), Style::default().fg(theme.danger)),
        (None, Some(w)) => (columns::clean(w), Style::default().fg(theme.warn)),
        (None, None) => (PLACEHOLDERS.to_owned(), theme.muted()),
    };
    for (i, line) in two_rows(&text, width).into_iter().enumerate() {
        let y = after + 1 + u16::try_from(i).unwrap_or(0);
        frame.render_widget(Paragraph::new(Span::styled(line, style)), row(y));
    }
    frame.render_widget(
        Paragraph::new(Span::styled(columns::fit(KEYS, width), theme.muted())),
        row(after + 3),
    );
    buttons(
        "Apply",
        inner,
        inner.y + inner.height - 1,
        frame,
        hits,
        theme,
    );
}

/// Widest the `Scan with nmap…` form gets (L9).
const SCAN_MAX_WIDTH: u16 = 96;

/// Cells of the profile names' column in the scan form.
const PROFILE_NAME_W: u16 = 28;

/// The `Scan with nmap…` form (L9): the target field with where it came
/// from, the four profiles with their exact arguments (`▸` on the
/// selected one), the state (an error, `Checking for nmap…`, nmap
/// missing, or what happens next, two rows), the keys and `[ Review ]
/// [ Cancel ]`.
fn render_scan_form(
    f: &super::scan::ScanForm,
    nmap: &super::scan::Nmap,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    use super::scan::{Nmap, ScanFocus, CHECKING, KEYS, NEXT, TITLE};
    use hexe_core::actions::SCAN_PROFILES;
    // Blank, target, source ×2, blank, profiles, blank, state ×2, keys,
    // blank, buttons.
    let profiles = u16::try_from(SCAN_PROFILES.len()).unwrap_or(4);
    let rows = 11 + profiles;
    let inner = modal_frame_w(TITLE, area, rows, SCAN_MAX_WIDTH, frame, hits, theme);
    if inner.height < rows || inner.width < 30 {
        return;
    }
    let row = |i: u16| Rect::new(inner.x + 2, inner.y + i, inner.width.saturating_sub(4), 1);
    let label_w: u16 = 9;
    let r = row(1);
    // UX §15.26 #2: `Target ›` and the caret while the field has the keys,
    // a plain `Target` while the profile list has them.
    let on_field = f.focus == ScanFocus::Target;
    let (label, label_style) = if on_field {
        ("Target ›", theme.accented())
    } else {
        ("Target", theme.muted())
    };
    frame.render_widget(
        Paragraph::new(Span::styled(label, label_style)),
        Rect {
            width: label_w,
            ..r
        },
    );
    let field = Rect {
        x: r.x + label_w,
        width: r.width.saturating_sub(label_w),
        ..r
    };
    input_line(
        &f.target,
        field,
        on_field && !f.waiting,
        Some("host, address or CIDR · space between targets"),
        frame,
        theme,
    );
    let (source, warn) = f.source_line();
    let style = if warn {
        Style::default().fg(theme.warn)
    } else {
        theme.muted()
    };
    let src_w = r.width.saturating_sub(label_w);
    // QA-373: the "N left out" reasons may need a third row; it uses the
    // blank row that sits before the profiles (the layout keeps the same
    // height), so the last reason is no longer cut at 80 columns.
    for (i, line) in wrap_rows(&source, src_w, 3).into_iter().enumerate() {
        let y = r.y + 1 + u16::try_from(i).unwrap_or(0);
        let src = Rect::new(r.x + label_w, y, src_w, 1);
        frame.render_widget(Paragraph::new(Span::styled(line, style)), src);
    }
    for (k, p) in SCAN_PROFILES.iter().enumerate() {
        let y = 5 + u16::try_from(k).unwrap_or(0);
        let r = row(y);
        let selected = k == f.profile;
        // The list's own focus: the selected row highlighted; while the
        // field has the keys only a dimmed `▸` marks it.
        let base = if selected && !on_field {
            theme.selected()
        } else {
            Style::default().fg(theme.text)
        };
        let mark = if selected { "▸ " } else { "  " };
        let mark_style = if selected && on_field {
            theme.muted()
        } else {
            base
        };
        let name_w = usize::from(PROFILE_NAME_W);
        let name = columns::fit(p.name, PROFILE_NAME_W);
        let pad = name_w.saturating_sub(columns::cells(&name));
        let args_room = r.width.saturating_sub(2 + PROFILE_NAME_W);
        let line = Line::from(vec![
            Span::styled(mark, mark_style),
            Span::styled(format!("{name}{}", " ".repeat(pad)), base),
            Span::styled(
                columns::fit(p.args_text(), args_room),
                if selected && !on_field {
                    base
                } else {
                    theme.muted()
                },
            ),
        ]);
        frame.render_widget(Paragraph::new(line).style(base), r);
        if let Ok(k) = u8::try_from(k) {
            hits.push(
                r,
                HitTarget::Button(Box::new(Action::Target(TargetCmd::ScanProfile(k)))),
            );
        }
    }
    let state_y = 6 + profiles;
    let width = row(state_y).width;
    let (text, style) = match (&f.error, f.waiting, nmap) {
        (Some(why), _, _) => (columns::clean(why), Style::default().fg(theme.danger)),
        (None, true, _) => (CHECKING.to_owned(), theme.muted()),
        (None, false, Nmap::Missing(_)) => (
            "nmap is not installed · Enter shows how to install it".to_owned(),
            Style::default().fg(theme.warn),
        ),
        (None, false, _) => (NEXT.to_owned(), theme.muted()),
    };
    for (i, line) in two_rows(&text, width).into_iter().enumerate() {
        let y = state_y + u16::try_from(i).unwrap_or(0);
        frame.render_widget(Paragraph::new(Span::styled(line, style)), row(y));
    }
    frame.render_widget(
        Paragraph::new(Span::styled(columns::fit(KEYS, width), theme.muted())),
        row(state_y + 2),
    );
    buttons(
        "Review",
        inner,
        inner.y + inner.height - 1,
        frame,
        hits,
        theme,
    );
}

/// Widest the `Edit command…` modal gets (M2).
const ARGS_MAX_WIDTH: u16 = 100;

/// `text` word-wrapped into at most two rows of `cells` cells (the second
/// ellipsized when it still does not fit).
/// `text` word-wrapped into at most `max` rows of `cells` cells; when it
/// still overflows, the overflow is folded into the last row and that row
/// is ellipsized (QA-373). `max == 0` is treated as 1.
pub(super) fn wrap_rows(text: &str, cells: u16, max: usize) -> Vec<String> {
    let max = max.max(1);
    let all = crate::ui::word_wrap(text, cells);
    if all.len() <= max {
        return all;
    }
    let mut out: Vec<String> = all[..max - 1].to_vec();
    let rest = all[max - 1..].join(" ");
    out.push(columns::fit(&rest, cells));
    out
}

pub(super) fn two_rows(text: &str, cells: u16) -> Vec<String> {
    let room = usize::from(cells.max(1));
    let mut first = String::new();
    let mut words = text.split(' ').peekable();
    while let Some(w) = words.peek() {
        let need = columns::cells(&first) + usize::from(!first.is_empty()) + columns::cells(w);
        if need > room && !first.is_empty() {
            break;
        }
        if !first.is_empty() {
            first.push(' ');
        }
        first.push_str(w);
        words.next();
    }
    let rest: Vec<&str> = words.collect();
    let mut out = vec![columns::fit(&first, cells)];
    if !rest.is_empty() {
        out.push(columns::fit(&rest.join(" "), cells));
    }
    out
}

fn input_line(
    input: &crate::tools::recast::input::LineInput,
    rect: Rect,
    focused: bool,
    placeholder: Option<&str>,
    frame: &mut Frame,
    theme: &Theme,
) {
    let base = Style::default()
        .fg(theme.text)
        .bg(theme.bg)
        .add_modifier(Modifier::UNDERLINED);
    let (spans, caret) = match placeholder.filter(|_| input.text().is_empty()) {
        Some(ph) => {
            let shown = columns::fit(ph, rect.width);
            let pad = usize::from(rect.width).saturating_sub(columns::cells(&shown));
            let muted = base.fg(theme.text_muted);
            (
                vec![
                    Span::styled(shown, muted),
                    Span::styled(" ".repeat(pad), base),
                ],
                0,
            )
        }
        None => input_spans(input, rect.width, base, theme),
    };
    frame.render_widget(Paragraph::new(Line::from(spans)), rect);
    if focused {
        frame.set_cursor_position(Position::new(rect.x.saturating_add(caret), rect.y));
    }
}

/// Widest the origin checklist grows (L8).
const ORIGINS_WIDTH: u16 = 84;

/// "Add which origins as services?" (L8): one row per origin (`[x]`,
/// URLs, the origin, `· out of scope` in warn), what adding does, the
/// keys and `[ Add N ]` `[ Skip all ]`. A click on a row toggles it.
fn render_origins(
    ask: &super::origins::OriginAsk,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let n = ask.origins.len();
    let warned = ask.warn.iter().any(Option::is_some);
    let capped = ask.total > n;
    // Blank, rows, [count / scroll], blank, note, [warn], keys, blank,
    // buttons. The count row shows when the list scrolls or is capped.
    let room_for = |fixed: u16| usize::from(area.height.saturating_sub(2 + fixed)).max(1);
    let base: u16 = 6 + u16::from(warned);
    let info = capped || n > room_for(base);
    let fixed = base + u16::from(info);
    let shown = n.min(room_for(fixed));
    let top = ask
        .selected
        .saturating_sub(shown.saturating_sub(1))
        .min(n.saturating_sub(shown));
    let rows = fixed + u16::try_from(shown).unwrap_or(1);
    let inner = modal_frame_w(
        super::origins::TITLE,
        area,
        rows,
        ORIGINS_WIDTH,
        frame,
        hits,
        theme,
    );
    if inner.height < fixed || inner.width < 24 {
        return;
    }
    let w = inner.width.saturating_sub(4);
    let urls_w = ask
        .origins
        .iter()
        .map(|o| columns::cells(&o.urls.to_string()))
        .max()
        .unwrap_or(1);
    for (k, i) in (top..top + shown).enumerate() {
        let (Some(o), Some(on)) = (ask.origins.get(i), ask.checked.get(i)) else {
            continue;
        };
        let y = inner.y + 1 + u16::try_from(k).unwrap_or(0);
        let r = Rect::new(inner.x + 2, y, w, 1);
        let mark = if *on { "[x]" } else { "[ ]" };
        let word = if o.urls == 1 { "URL " } else { "URLs" };
        // The cursor is a glyph too, not only a colour (QA-405).
        let cursor = if i == ask.selected { "▸" } else { " " };
        let head = format!("{cursor} {mark} {:>urls_w$} {word}  ", o.urls);
        let tail = ask
            .warn
            .get(i)
            .copied()
            .flatten()
            .map(|why| format!("  · {why}"))
            .unwrap_or_default();
        let room = w.saturating_sub(
            u16::try_from(columns::cells(&head) + columns::cells(&tail)).unwrap_or(w),
        );
        let label = columns::fit(&columns::clean(&o.label()), room.max(4));
        let selected = i == ask.selected;
        let base = if selected {
            theme.selected()
        } else {
            Style::default().fg(theme.text)
        };
        let mut spans = vec![
            Span::styled(head, base),
            Span::styled(label, base),
            Span::styled(
                tail,
                if selected {
                    base
                } else {
                    Style::default().fg(theme.warn)
                },
            ),
        ];
        let used: usize = spans.iter().map(|s| columns::cells(&s.content)).sum();
        spans.push(Span::styled(
            " ".repeat(usize::from(w).saturating_sub(used)),
            base,
        ));
        frame.render_widget(Paragraph::new(Line::from(spans)), r);
        if let Ok(f) = u8::try_from(i) {
            hits.push(
                r,
                HitTarget::Button(Box::new(Action::Target(TargetCmd::FormField(f)))),
            );
        }
    }
    let line = |y: u16, text: String, style: Style, frame: &mut Frame| {
        frame.render_widget(
            Paragraph::new(Span::styled(columns::fit(&text, w), style)),
            Rect::new(inner.x + 2, y, w, 1),
        );
    };
    let mut y = inner.y + 1 + u16::try_from(shown).unwrap_or(0);
    if info {
        // QA-405: where the list is and what was never offered.
        let mut parts = Vec::new();
        if shown < n {
            let up = if top > 0 { "↑ " } else { "" };
            let down = if top + shown < n { " ↓" } else { "" };
            parts.push(format!("{up}{}–{} of {n}{down}", top + 1, top + shown));
        }
        if capped {
            parts.push(format!(
                "showing {n} of {} origins · the rest are skipped",
                ask.total
            ));
        }
        line(y, parts.join(" · "), theme.muted(), frame);
        y += 1;
    }
    y += 1;
    line(
        y,
        "Checked ones get a host and service (ffuf import); the rest are skipped".to_owned(),
        theme.muted(),
        frame,
    );
    y += 1;
    if warned {
        line(
            y,
            "! Marked origins are not in scope · adding them changes no scope".to_owned(),
            Style::default().fg(theme.warn),
            frame,
        );
        y += 1;
    }
    let k = ask.checked_count();
    line(
        y,
        format!("Space toggles · A all · Enter adds {k} · Esc skips all"),
        theme.muted(),
        frame,
    );
    buttons_with(
        &format!("Add {k}"),
        "Skip all",
        inner,
        inner.y + inner.height - 1,
        frame,
        hits,
        theme,
    );
}

fn render_modal(
    m: &Modal,
    nmap: &super::scan::Nmap,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    match m {
        Modal::Cred(form) => render_cred_form(form, area, frame, hits, theme),
        Modal::Args(editor) => render_args_editor(editor, area, frame, hits, theme),
        Modal::Scan(form) => render_scan_form(form, nmap, area, frame, hits, theme),
        Modal::Origins(ask) => render_origins(ask, area, frame, hits, theme),
        Modal::Rule(form) => {
            // Blank, 5 fields, blank, help, keys, blank, buttons.
            let inner = modal_frame(&form.title(), area, 11, frame, hits, theme);
            if inner.height < 11 || inner.width < 20 {
                return;
            }
            let label_w: u16 = 10;
            for (k, f) in Field::ALL.iter().enumerate() {
                let y = inner.y + 1 + u16::try_from(k).unwrap_or(0);
                let row = Rect::new(inner.x + 2, y, inner.width.saturating_sub(4), 1);
                let is_focus = form.focus == *f;
                let bad = form.error.as_ref().is_some_and(|(e, _)| e == f);
                let label_style = match (is_focus, bad) {
                    (_, true) => Style::default()
                        .fg(theme.danger)
                        .add_modifier(Modifier::BOLD),
                    (true, false) => theme.accented(),
                    (false, false) => Style::default().fg(theme.text),
                };
                frame.render_widget(
                    Paragraph::new(Span::styled(f.label(), label_style)),
                    Rect {
                        width: label_w,
                        ..row
                    },
                );
                let field = Rect {
                    x: row.x + label_w,
                    width: row.width.saturating_sub(label_w),
                    ..row
                };
                hits.push(
                    field,
                    HitTarget::Button(Box::new(Action::Target(TargetCmd::FormField(
                        u8::try_from(k).unwrap_or(0),
                    )))),
                );
                match form.input(*f) {
                    Some(input) => input_line(input, field, is_focus, None, frame, theme),
                    None => {
                        let text = format!("‹ {} ›", form.protocol.as_str());
                        let style = if is_focus {
                            Style::default().fg(theme.key).add_modifier(Modifier::BOLD)
                        } else {
                            Style::default().fg(theme.text)
                        };
                        frame.render_widget(Paragraph::new(Span::styled(text, style)), field);
                        if is_focus {
                            frame.set_cursor_position(Position::new(
                                field.x.saturating_add(2),
                                field.y,
                            ));
                        }
                    }
                }
            }
            let help_y = inner.y + 7;
            let help = Rect::new(inner.x + 2, help_y, inner.width.saturating_sub(4), 1);
            let (text, style) = match &form.error {
                Some((_, e)) => (columns::clean(e), Style::default().fg(theme.danger)),
                None if form.warns_every_host() => {
                    (EVERY_HOST.to_owned(), Style::default().fg(theme.warn))
                }
                None => (form.focus.help(form.kind).to_owned(), theme.muted()),
            };
            frame.render_widget(
                Paragraph::new(Span::styled(columns::fit(&text, help.width), style)),
                help,
            );
            let keys = Rect {
                y: help_y + 1,
                ..help
            };
            frame.render_widget(
                Paragraph::new(Span::styled(
                    "Enter saves · Tab next field · Esc cancels",
                    theme.muted(),
                )),
                keys,
            );
            buttons(
                "Save",
                inner,
                inner.y + inner.height - 1,
                frame,
                hits,
                theme,
            );
        }
        Modal::Path(p) => {
            // Blank, field, blank, hint or error (wrapped, QA-184), a
            // blank after an error, keys, blank, buttons. An error widens
            // the prompt up to PATH_ERROR_WIDTH and takes as many rows as
            // the screen has; while the path is edited it stays, muted
            // (L1/L4 UX should-fix 2), and so does the width.
            let max_w = if p.error.is_some() {
                PATH_ERROR_WIDTH
            } else {
                MODAL_MAX_WIDTH
            };
            let text_w = area.width.saturating_sub(2).min(max_w).saturating_sub(6);
            let gap = u16::from(p.error.is_some());
            let room = usize::from(area.height.saturating_sub(2 + 6 + gap)).max(1);
            let error_lines = p
                .error
                .as_deref()
                .map(|e| path_error_lines(e, text_w, room))
                .unwrap_or_default();
            let extra = u16::try_from(error_lines.len().saturating_sub(1)).unwrap_or(0);
            let inner = modal_frame_w(p.title(), area, 7 + extra + gap, max_w, frame, hits, theme);
            if inner.height < 7 || inner.width < 20 {
                return;
            }
            // T7: the `File` label and a placeholder; the error (or
            // `Working…`) replaces the help line, never the keys line.
            let row = Rect::new(inner.x + 2, inner.y + 1, inner.width.saturating_sub(4), 1);
            let label_w: u16 = 6;
            frame.render_widget(
                Paragraph::new(Span::styled("File", Style::default().fg(theme.text))),
                Rect {
                    width: label_w.min(row.width),
                    ..row
                },
            );
            let field = Rect {
                x: row.x + label_w,
                width: row.width.saturating_sub(label_w),
                ..row
            };
            input_line(
                &p.input,
                field,
                p.waiting.is_none(),
                Some(p.placeholder()),
                frame,
                theme,
            );
            // L8 UX review 7: a path scrolled past its start says so.
            let view = p.input.view(field.width);
            if !p.input.text().starts_with(view.shown.as_str()) && field.width > 1 {
                if let Some(cell) = frame.buffer_mut().cell_mut((field.x, field.y)) {
                    cell.set_symbol("…");
                }
            }
            let shown = u16::try_from(error_lines.len()).unwrap_or(1).max(1);
            let help = Rect {
                y: inner.y + 3,
                height: shown.min(inner.height.saturating_sub(4 + gap)),
                ..row
            };
            let (lines, style) = match (&p.error, p.waiting) {
                (Some(_), _) => (
                    error_lines.into_iter().map(Line::from).collect(),
                    if p.stale {
                        theme.muted()
                    } else {
                        Style::default().fg(theme.danger)
                    },
                ),
                (None, Some(_)) => (vec![Line::from("Working…")], theme.muted()),
                // L8: what the last Tab found, until the next edit.
                (None, None) => match &p.matches {
                    Some(m) => (vec![Line::from(m.line(help.width))], theme.muted()),
                    None => (vec![Line::from(p.help().to_owned())], theme.muted()),
                },
            };
            frame.render_widget(
                Paragraph::new(lines)
                    .style(style)
                    .alignment(Alignment::Left),
                help,
            );
            let keys = Rect {
                y: help.y + help.height + gap,
                height: 1,
                ..row
            };
            frame.render_widget(Paragraph::new(Span::styled(p.keys(), theme.muted())), keys);
            buttons(
                p.verb(),
                inner,
                inner.y + inner.height - 1,
                frame,
                hits,
                theme,
            );
        }
    }
}
