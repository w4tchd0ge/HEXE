//! Drawing Findings. Pure: reads the tool, writes the frame and the hit map
//! (rows, headers, chips, detail controls, the viewer's side labels) plus
//! layout feedback. Untrusted text (titles, hosts, notes) is drawn through
//! [`columns::clean`], so it can neither emit escapes nor reorder text.
//!
//! ST5: every click region the lens records is a node of its semantic tree
//! ([`super::tree`]): the frame builds the tree once ([`Nodes`],
//! `tools/lens_tree.rs`) and places
//! each control, row and pane at its rect in the layout map
//! ([`HitMap::place_node`]); what a press does is the node's action as the
//! tree resolves it (a control's `Primary`), or for rows and panes the
//! row / pane press they always had (selection, double click, the editor's
//! gestures). The cells are still drawn here until the list, table and
//! description-list role renderers exist.

use std::time::{SystemTime, UNIX_EPOCH};

use hexe_core::findings::{EvidenceKind, Severity, Side, Status};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use ratatui::Frame;

use super::actions::{self, FindingColumn, FindingsCmd};
use super::detail::{self, Row};
use super::tree::{build as build_tree, Ids};
use super::{
    evidence_line, Findings, Input, Shown, DETAIL, LIST, PANES, SLOT_DETAIL_ROWS, SLOT_LIST_ROWS,
    VIEWER,
};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::theme::{Sev, Theme};
use crate::tools::deck::{self, Slot};
pub(super) use crate::tools::lens_tree::Nodes;
use crate::tools::proxy::columns;
use crate::tools::proxy::render::{empty_state, padded};
use crate::tools::tab::TabId;
use crate::tools::PaneBlock;
use crate::tools::{border, fill_marked, pane_block, Filled, RenderCx, ToolView, FOCUS_MARKER};
use crate::ui::roles::message;
use crate::ui::roles::table::{Align, ColumnLook, Look, Tone};
use hexe_core::tree::{NodeId, NodeKey};

/// Width of the detail label column.
const LABEL: u16 = 12;

/// The node of pane `pane`.
fn pane_node(pane: usize) -> NodeId {
    match pane {
        DETAIL => Ids::detail_pane(),
        VIEWER => Ids::viewer(),
        _ => Ids::list_pane(),
    }
}

/// Draws the three panes.
pub fn render(
    f: &Findings,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let geo = cx.theme.shell.geometry();
    let slots = f.slots_in(area, geo);
    let rects = f.rects_in(area, geo);
    let shown = |r: &Rect| r.width > 0 && r.height > 0;
    let mut built = build_tree(f, true);
    // The columns the list's width sheds stay in the tree, HIDDEN (§18).
    let list_w = padded(pane_block("", false, cx.theme).inner(rects[LIST]), cx.theme).width;
    let kept: Vec<FindingColumn> = column_layout(list_w).iter().map(|(c, _)| *c).collect();
    super::tree::hide_columns(&mut built.spec, &kept);
    let nodes = Nodes::new(built.spec, built.resolve);
    for (pane, rect) in rects.iter().enumerate() {
        if shown(rect) {
            nodes.place_as(
                hits,
                *rect,
                pane_node(pane),
                HitTarget::Pane { tool: index, pane },
            );
        }
    }
    // Resizable split panes: the list/detail divider, above the pane border
    // but below the controls drawn next.
    crate::tools::note_gutters(hits, index, area, &f.gutters(area, geo));
    // Below 80 columns Detail and Viewer share one deck slot.
    let deck = slots.iter().find(|s| s.is_deck());
    let [list, det, view] = rects;
    render_list(f, index, list, frame, hits, &nodes, cx);
    if shown(&det) {
        render_detail(f, index, det, deck, frame, hits, &nodes, cx);
    }
    if shown(&view) {
        render_viewer(f, index, view, deck, frame, hits, &nodes, cx);
    }
    // Lens: the `│` between the list and the Detail/Viewer column.
    for right in [det, view].into_iter().filter(shown) {
        crate::shell::draw_separator(frame.buffer_mut(), list, right, cx.theme);
    }
    if let Some(t) = &f.transfer {
        super::transfer::render(t, area, frame, hits, &nodes, cx);
    }
}

/// The deck's block for `pane`, every member title a button that shows it.
fn deck_block(
    f: &Findings,
    pane: usize,
    slot: &Slot,
    rect: Rect,
    hits: &mut HitMap,
    cx: &RenderCx,
) -> PaneBlock<'static> {
    let titles: Vec<deck::Title> = slot
        .members
        .iter()
        .map(|&m| deck::Title {
            pane: m,
            full: pane_title(f, m),
            short: PANES.get(m).map_or("", |s| s.title).to_owned(),
        })
        .collect();
    deck::block(
        &titles,
        pane,
        focused(f, pane, cx),
        rect,
        hits,
        cx.theme,
        |m| Action::Findings(FindingsCmd::ShowPane(u8::try_from(m).unwrap_or(u8::MAX))),
    )
}

/// A pane's full title as text.
fn pane_title(f: &Findings, pane: usize) -> String {
    match pane {
        DETAIL => detail_title(f),
        VIEWER => viewer_title(f),
        _ => list_title(f, false),
    }
}

/// The viewer's title as text (`Description •`, `Evidence 2 · Response`).
fn viewer_title(f: &Findings) -> String {
    match f.viewer.shown {
        Some(Shown::Text(t)) => {
            let dot = if f.viewer.dirty { " •" } else { "" };
            format!("{}{dot}", t.label())
        }
        Some(Shown::Evidence(i, side)) => {
            let kind = f
                .open
                .as_ref()
                .and_then(|o| o.evidence.as_ref())
                .and_then(|e| e.get(i))
                .map(|ev| match (&ev.kind, side) {
                    (EvidenceKind::Exchange(x), Side::Request) if side_truncated(x, side) => {
                        "Request · truncated"
                    }
                    (EvidenceKind::Exchange(_), Side::Request) => "Request",
                    (EvidenceKind::Exchange(x), Side::Response) if side_truncated(x, side) => {
                        "Response · truncated"
                    }
                    (EvidenceKind::Exchange(_), Side::Response) => "Response",
                    (EvidenceKind::Note { .. }, _) => "Note",
                    (EvidenceKind::Attachment { .. }, _) => "Attachment",
                    (EvidenceKind::JobRun { .. }, _) => "Job",
                })
                .unwrap_or("Evidence");
            format!("Evidence {} · {kind}", i + 1)
        }
        None => PANES[VIEWER].title.to_owned(),
    }
}

/// True if `side` of `x` was pinned cut short.
fn side_truncated(x: &hexe_core::findings::Exchange, side: Side) -> bool {
    match side {
        Side::Request => x.request_truncated,
        Side::Response => x.response_truncated,
    }
}

fn focused(f: &Findings, pane: usize, cx: &RenderCx) -> bool {
    cx.show_focus && f.panes.focus() == pane
}

/// The style of a severity word.
pub fn severity_style(s: Severity, theme: &Theme) -> Style {
    match s {
        Severity::Critical => theme
            .severity
            .get(Sev::High)
            .add_modifier(Modifier::UNDERLINED),
        Severity::High => theme.severity.get(Sev::High),
        Severity::Medium => theme.severity.get(Sev::Medium),
        Severity::Low => theme.severity.get(Sev::Low),
        Severity::Info | Severity::None => theme.severity.get(Sev::Info),
    }
}

/// `YYYY-MM-DD` (UTC) of `t`.
pub fn date(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    // Civil date from days since 1970-01-01 (H. Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

// ---- list -------------------------------------------------------------------

fn list_title(f: &Findings, chips_hidden: bool) -> String {
    let mut s = match (f.total, f.everything) {
        (Some(n), Some(m)) if f.filter.is_active() => format!("Findings · {n} of {m}"),
        (Some(n), _) if f.filter.is_active() => format!("Findings · {n} shown"),
        (Some(n), _) if n > 0 => format!("Findings · {n}"),
        _ => "Findings".to_owned(),
    };
    if f.list_req.is_some() && f.total.is_none() {
        s.push_str(" · loading");
    }
    // Chip filters stay visible when the chip rows are not.
    if chips_hidden && !(f.filter.severities.is_empty() && f.filter.statuses.is_empty()) {
        s.push_str(" · filtered");
    }
    s
}

/// Column widths for a row `width` cells wide: `#`, severity and title
/// always; updated, host, CVSS and status dropped in that order.
pub fn column_layout(width: u16) -> Vec<(FindingColumn, u16)> {
    let fixed = |c: FindingColumn| -> u16 {
        match c {
            FindingColumn::Seq => 6,
            FindingColumn::Severity => 8,
            FindingColumn::Status => 14,
            FindingColumn::Cvss => 4,
            FindingColumn::Host => 16,
            FindingColumn::Updated => 10,
            FindingColumn::Title => 12,
        }
    };
    let mut cols: Vec<FindingColumn> = FindingColumn::ALL.to_vec();
    let need =
        |cols: &[FindingColumn]| -> u16 { cols.iter().map(|c| fixed(*c) + 1).sum::<u16>() + 2 };
    for drop in [
        FindingColumn::Updated,
        FindingColumn::Host,
        FindingColumn::Cvss,
        FindingColumn::Status,
    ] {
        if need(&cols) <= width {
            break;
        }
        cols.retain(|c| *c != drop);
    }
    let spare = width.saturating_sub(need(&cols));
    cols.into_iter()
        .map(|c| {
            let w = fixed(c);
            (
                c,
                if c == FindingColumn::Title {
                    w + spare
                } else {
                    w
                },
            )
        })
        .collect()
}

/// A chip of the filter bar: label, action, on.
struct Chip {
    label: &'static str,
    action: FindingsCmd,
    on: bool,
}

/// The severity group, the status group and the `clear` chip (while a
/// filter is on).
fn chip_groups(f: &Findings) -> (Vec<Chip>, Vec<Chip>, Option<Chip>) {
    let sev = actions::SEVERITY_CHIPS
        .into_iter()
        .map(|s| Chip {
            label: actions::severity_chip(s),
            action: FindingsCmd::FilterSeverity(s),
            on: f.filter.severities.contains(&s),
        })
        .collect();
    let st = Status::ALL
        .into_iter()
        .map(|s| Chip {
            label: actions::status_chip(s),
            action: FindingsCmd::FilterStatus(s),
            on: f.filter.statuses.contains(&s),
        })
        .collect();
    let clear = f.filter.is_active().then_some(Chip {
        label: "clear",
        action: FindingsCmd::ClearFilters,
        on: false,
    });
    (sev, st, clear)
}

/// Cells of a chip label.
fn label_w(c: &Chip) -> u16 {
    u16::try_from(c.label.len()).unwrap_or(u16::MAX)
}

/// Cells a chip run takes (one space between chips).
fn run_width(chips: &[Chip]) -> u16 {
    let w: u16 = chips.iter().map(|c| label_w(c).saturating_add(1)).sum();
    w.saturating_sub(1)
}

/// One item of a filter bar row.
enum BarItem {
    Chip(Chip),
    /// The `│` between the groups.
    Sep,
}

/// The filter bar (section 4): its rows (the first also holds the text
/// field) and whether the chip rows are hidden. One row when the field
/// and both groups fit; else the field row, then one row per group (a
/// group never breaks; chips that do not fit drop from its end). No chip
/// rows when there are no findings at all, or when the list would keep
/// fewer than 6 content rows.
fn bar_layout(f: &Findings, body: Rect, field_w: u16) -> (Vec<Vec<BarItem>>, bool) {
    let (sev, st, clear) = chip_groups(f);
    if f.total.unwrap_or(0) == 0 && f.rows.is_empty() && !f.filter.is_active() {
        return (vec![Vec::new()], false);
    }
    let clear_w = clear.as_ref().map_or(0, |c| label_w(c).saturating_add(1));
    let one = field_w
        .saturating_add(2)
        .saturating_add(run_width(&sev))
        .saturating_add(3)
        .saturating_add(run_width(&st))
        .saturating_add(clear_w);
    if one <= body.width {
        let mut row: Vec<BarItem> = sev.into_iter().map(BarItem::Chip).collect();
        row.push(BarItem::Sep);
        row.extend(st.into_iter().map(BarItem::Chip));
        row.extend(clear.map(BarItem::Chip));
        return (vec![row], false);
    }
    let first: Vec<BarItem> = clear.into_iter().map(BarItem::Chip).collect();
    // The field row, two chip rows, the header and 6 list rows.
    if body.height < 3 + 1 + 6 {
        return (vec![first], true);
    }
    let fit = |group: Vec<Chip>| -> Vec<BarItem> {
        let mut used = 0u16;
        group
            .into_iter()
            .take_while(|c| {
                used = used
                    .saturating_add(label_w(c))
                    .saturating_add(u16::from(used > 0));
                used <= body.width
            })
            .map(BarItem::Chip)
            .collect()
    };
    (vec![first, fit(sev), fit(st)], false)
}

fn render_list(
    f: &Findings,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    nodes: &Nodes,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let is_focused = focused(f, LIST, cx);
    let body = padded(pane_block("", is_focused, theme).inner(rect), theme);
    let chain = f.pane_chain(LIST);
    let x = body.x;
    let y = body.y;
    let end = body.x + body.width;
    let editing = matches!(f.input, Some(Input::Filter(_)));
    let (field, field_style) = match &f.input {
        Some(Input::Filter(l)) => (format!("/ {}", columns::clean(l.text())), theme.base()),
        _ if !f.filter.text.is_empty() => (
            format!("/ {}", columns::clean(&f.filter.text)),
            Style::default().fg(theme.text),
        ),
        _ => ("/ filter".to_owned(), theme.muted()),
    };
    let field_w = u16::try_from(columns::cells(&field))
        .unwrap_or(u16::MAX)
        .min(body.width);
    let field_w = if editing {
        field_w.max(body.width.min(24))
    } else {
        field_w
    };
    let (bar, chips_hidden) = bar_layout(f, body, field_w);
    let title = list_title(f, chips_hidden);
    let block = pane_block(&title, is_focused, theme);
    frame.render_widget(block, rect);
    if body.width < 4 || body.height == 0 {
        return;
    }
    let bar_rows = u16::try_from(bar.len()).unwrap_or(1).max(1);
    let field_text = columns::pad(&field, field_w, false);
    frame
        .buffer_mut()
        .set_string(x, y, &field_text, field_style);
    if editing && is_focused {
        if let Some(Input::Filter(l)) = &f.input {
            let before: String = l.text().chars().take(l.caret()).collect();
            let cx_ = x.saturating_add(2).saturating_add(
                u16::try_from(columns::cells(&columns::clean(&before))).unwrap_or(0),
            );
            frame.set_cursor_position((cx_.min(end.saturating_sub(1)), y));
            // Ctrl+A (E8): the selected text wears the selection tokens.
            crate::line_input::paint_selection(
                l,
                0,
                x.saturating_add(2),
                y,
                x.saturating_add(field_w),
                theme,
                frame.buffer_mut(),
            );
        }
    }
    nodes.place(hits, Rect::new(x, y, field_w, 1), Ids::filter());
    for (r, items) in bar.iter().enumerate() {
        let cy = y.saturating_add(u16::try_from(r).unwrap_or(u16::MAX));
        if cy >= body.y + body.height {
            break;
        }
        let mut at = if r == 0 {
            x.saturating_add(field_w).saturating_add(2)
        } else {
            body.x
        };
        for item in items {
            match item {
                BarItem::Sep => {
                    if at.saturating_add(2) <= end {
                        frame.buffer_mut().set_string(
                            at,
                            cy,
                            "│",
                            Style::default().fg(theme.border),
                        );
                    }
                    at = at.saturating_add(2);
                }
                BarItem::Chip(chip) => {
                    let w = label_w(chip);
                    if at.saturating_add(w) > end {
                        break;
                    }
                    let style = if chip.on {
                        theme.active_subtab()
                    } else if chip.action == FindingsCmd::ClearFilters {
                        theme.key_label()
                    } else {
                        theme.muted()
                    };
                    frame.buffer_mut().set_string(at, cy, chip.label, style);
                    if let Some(id) = Ids::chip(chip.action) {
                        nodes.place(hits, Rect::new(at, cy, w, 1), id);
                    }
                    at = at.saturating_add(w).saturating_add(1);
                }
            }
        }
    }
    let header_y = body.y + bar_rows;
    if header_y >= body.y + body.height {
        return;
    }
    let rows_area = Rect::new(
        body.x,
        header_y + 1,
        body.width,
        (body.y + body.height).saturating_sub(header_y + 1),
    );
    hits.note(index, SLOT_LIST_ROWS, LayoutNote::Area(rows_area));

    let empty = f.total.unwrap_or(0) == 0 && f.rows.is_empty();
    if empty {
        let lines: Vec<Filled> = if f.filter.is_active() {
            vec![
                "No matching findings".into(),
                fill_marked(
                    "{findings.filter.clear} clears the filters",
                    &chain,
                    &cx.labels,
                    &cx.values,
                ),
            ]
        } else if f.list_req.is_some() {
            vec!["Loading findings…".into()]
        } else {
            PANES[LIST]
                .empty
                .iter()
                .map(|t| fill_marked(t, &chain, &cx.labels, &cx.values))
                .collect()
        };
        let area = Rect::new(body.x, header_y, body.width, body.height - bar_rows);
        empty_state(&lines, area, frame, theme);
        return;
    }

    // The table role draws the header and the rows on screen (ST5).
    let cols = column_layout(body.width);
    let look = Look {
        lead: 2,
        columns: cols
            .iter()
            .map(|(c, w)| ColumnLook {
                width: *w,
                align: if matches!(c, FindingColumn::Cvss) {
                    Align::Right
                } else {
                    Align::Left
                },
                heading: None,
                tone: match c {
                    FindingColumn::Updated | FindingColumn::Host => Tone::Muted,
                    _ => Tone::Text,
                },
            })
            .collect(),
        tones: f
            .rows
            .iter()
            .map(|r| {
                let at = Ids::row(r.id).child(&NodeKey::slot("severity"));
                (at, Tone::Status(severity_style(r.severity, theme).fg))
            })
            .collect(),
        owner: Some((index, LIST)),
        ..Look::default()
    };
    nodes.table(
        Ids::rows(),
        &look,
        Rect::new(body.x, header_y, body.width, rows_area.height + 1),
        frame,
        hits,
        theme,
    );
    // A3: the list's scroll bar, over its last column.
    let total = f.total.unwrap_or(0).max(f.rows.len() as u64);
    crate::ui::kit::scrollbar::pane_left(
        rows_area,
        (index, LIST),
        total,
        f.top as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

// ---- detail -----------------------------------------------------------------

/// Cells a lens header rule spends around its title and a rule text
/// (`━ ▸ ` … ` ━ ` … ` ━`).
const RULE_CHROME: u16 = 9;

fn detail_title(f: &Findings) -> String {
    match &f.open {
        Some(o) => {
            let mut s = format!("Detail · {} · v{}", o.finding.label(), o.finding.version);
            if o.saving.is_some() {
                s.push_str(" · saving…");
            }
            s
        }
        None => "Detail".to_owned(),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_detail(
    f: &Findings,
    index: TabId,
    rect: Rect,
    deck: Option<&Slot>,
    frame: &mut Frame,
    hits: &mut HitMap,
    nodes: &Nodes,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let is_focused = focused(f, DETAIL, cx);
    let title = detail_title(f);
    let block = match deck {
        Some(slot) => deck_block(f, DETAIL, slot, rect, hits, cx),
        None => pane_block(&title, is_focused, theme),
    };
    let inner = block.inner(rect);
    let body = padded(inner, theme);
    let (block, rule_text) = detail_status(f, block, body.height, rect.width, theme);
    // QA-2756: under the lens the rule drops `· F-3 · v1` before it cuts
    // the metric's name (the label is on the list row and the context
    // line); where even `Detail` leaves it no room, the metric being picked
    // is the rule's title (`━ ▸ AV Attack Vector: Network ━`).
    let rule_w = |s: &str| u16::try_from(columns::cells(s)).unwrap_or(u16::MAX);
    let lens_rule = deck.is_none();
    let needs = |t: &str, line: &Line| {
        rule_w(t)
            .saturating_add(u16::try_from(line.width()).unwrap_or(u16::MAX))
            .saturating_add(RULE_CHROME)
    };
    let mut rule_text = rule_text;
    let metric_title: Option<String> = match &rule_text {
        Some(line) if lens_rule && needs(&title, line) > rect.width => {
            if needs("Detail", line) <= rect.width {
                Some("Detail".to_owned())
            } else {
                let text: Vec<String> = line
                    .spans
                    .iter()
                    .map(|sp| sp.content.trim().to_owned())
                    .filter(|t| !t.is_empty())
                    .collect();
                rule_text = None;
                Some(text.join(" · "))
            }
        }
        _ => None,
    };
    let block = match &metric_title {
        Some(t) => pane_block(t, is_focused, theme),
        None => block,
    };
    frame.render_widget(block, rect);
    // Lens shell (no bottom border): the metric and the scroll cue go into
    // the header rule's free run.
    if let Some(line) = rule_text {
        border::draw_line(&line, rect, frame.buffer_mut(), theme);
    }
    if body.width < 4 || body.height == 0 {
        return;
    }
    hits.note(index, SLOT_DETAIL_ROWS, LayoutNote::Area(body));
    let Some(o) = &f.open else {
        let lines: Vec<Filled> = if f.selected_id.is_some() {
            vec!["Loading finding…".into()]
        } else {
            PANES[DETAIL]
                .empty
                .iter()
                .map(|t| Filled::from(*t))
                .collect()
        };
        empty_state(&lines, body, frame, theme);
        return;
    };
    let rows = f.detail_rows();
    for screen in 0..body.height {
        let i = f.detail_top + usize::from(screen);
        let Some(row) = rows.get(i) else { break };
        let y = body.y + screen;
        let selected = f.detail_row == i;
        let base = if selected {
            theme.selected()
        } else {
            Style::default().fg(theme.text)
        };
        let line_rect = Rect::new(body.x, y, body.width, 1);
        frame.render_widget(Paragraph::new("").style(base), line_rect);
        let press = HitTarget::Row {
            tool: index,
            pane: DETAIL,
            row: i as u64,
        };
        match Ids::detail_row(f, *row) {
            Some(id) => nodes.place_as(hits, line_rect, id, press),
            None => hits.push(line_rect, press),
        }
        let (label, label_style) = row_label(*row);
        frame.buffer_mut().set_string(
            body.x,
            y,
            columns::pad(&label, LABEL, false),
            theme
                .tint(base, theme.text_muted, selected)
                .patch(label_style),
        );
        let content = Rect::new(
            body.x + LABEL.min(body.width),
            y,
            body.width.saturating_sub(LABEL),
            1,
        );
        if content.width == 0 {
            continue;
        }
        // An open field replaces the row's content.
        if let Some(Input::Field(r, l)) = &f.input {
            if r == row {
                let text = columns::clean(l.text());
                frame.buffer_mut().set_string(
                    content.x,
                    y,
                    columns::pad(&text, content.width, false),
                    theme.base(),
                );
                if is_focused {
                    let before: String = l.text().chars().take(l.caret()).collect();
                    let w = u16::try_from(columns::cells(&columns::clean(&before))).unwrap_or(0);
                    let cx_ = content
                        .x
                        .saturating_add(w)
                        .min(content.x + content.width - 1);
                    frame.set_cursor_position((cx_, y));
                }
                // Ctrl+A (E8): the selected text wears the selection tokens.
                crate::line_input::paint_selection(
                    l,
                    0,
                    content.x,
                    y,
                    content.right(),
                    theme,
                    frame.buffer_mut(),
                );
                continue;
            }
        }
        draw_row(
            f, o, *row, content, base, selected, frame, hits, nodes, theme,
        );
    }
    // A3: the detail's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        body,
        (index, DETAIL),
        rows.len() as u64,
        f.detail_top as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// Detail's bottom border: the selected metric in full on the left
/// (`AV Attack Vector: Network`), the scroll cue on the right
/// (`↑ 3 above · ↓ 7 more`). Under the lens shell (no bottom border) the
/// block is returned as it is and the text comes back as one line for the
/// header rule ([`border::draw_line`]).
fn detail_status<'a>(
    f: &Findings,
    block: PaneBlock<'a>,
    view: u16,
    width: u16,
    theme: &Theme,
) -> (PaneBlock<'a>, Option<Line<'static>>) {
    let mut parts: Vec<Line<'static>> = Vec::new();
    let block = detail_status_parts(f, block, view, width, theme, &mut parts);
    if parts.is_empty() {
        return (block, None);
    }
    let mut spans = Vec::new();
    for (i, p) in parts.into_iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw("   "));
        }
        spans.extend(p.spans.into_iter().map(|s| {
            let text = s.content.trim().to_owned();
            Span::styled(text, s.style)
        }));
    }
    (block, Some(Line::from(spans)))
}

/// The bottom-border titles of [`detail_status`]: added to `block` under the
/// classic shell, pushed to `lens` (left first) under the lens shell.
fn detail_status_parts<'a>(
    f: &Findings,
    block: PaneBlock<'a>,
    view: u16,
    width: u16,
    theme: &Theme,
    lens: &mut Vec<Line<'static>>,
) -> PaneBlock<'a> {
    if f.open.is_none() {
        return block;
    }
    let rows = f.detail_rows();
    let above = f.detail_top.min(rows.len());
    let more = rows
        .len()
        .saturating_sub(f.detail_top + usize::from(view.max(1)));
    // The cue in full (`↑ 2 above · ↓ 8 more`), else short (`↑2 ↓8`).
    let (mut full, mut short) = (Vec::new(), Vec::new());
    if above > 0 {
        full.push(format!("↑ {above} above"));
        short.push(format!("↑{above}"));
    }
    if more > 0 {
        full.push(format!("↓ {more} more"));
        short.push(format!("↓{more}"));
    }
    let cues = [full.join(" · "), short.join(" ")];
    let room = usize::from(width).saturating_sub(4);
    let padded_w = |s: &str| {
        if s.is_empty() {
            0
        } else {
            columns::cells(s) + 2
        }
    };
    // The selected metric in full comes first; the cue takes what is left.
    let mut left_w = 0;
    if let Some(Row::Metric(i)) = rows.get(f.detail_row) {
        if let (Some(def), Some(c)) = (detail::metric_def(*i), f.shown_cvss()) {
            let value = def
                .values
                .get(detail::value_index(c, def))
                .map_or("", |v| v.1);
            let text = format!("{} {}: {value}", def.key, def.name);
            let short_cue = padded_w(&cues[1]);
            let max = room
                .saturating_sub(if short_cue > 0 { short_cue + 1 } else { 0 })
                .saturating_sub(2);
            if max >= 8 {
                let text = columns::fit(&text, u16::try_from(max).unwrap_or(0));
                left_w = columns::cells(&text) + 3;
                let line = Line::styled(format!(" {text} "), Style::default().fg(theme.text));
                lens.push(line);
            }
        }
    }
    if let Some(cue) = cues
        .iter()
        .find(|c| !c.is_empty() && left_w + padded_w(c) <= room)
    {
        let line = Line::styled(format!(" {cue} "), theme.muted());
        lens.push(line);
    }
    block
}

/// Why a finding may be a duplicate (`similar title, 92 %`).
pub(super) fn duplicate_reason(reason: &hexe_core::findings::DuplicateReason) -> String {
    match reason {
        hexe_core::findings::DuplicateReason::SameCwe { cwe, .. } => {
            format!("same host, CWE-{cwe}")
        }
        hexe_core::findings::DuplicateReason::SimilarTitle { similarity, .. } => {
            format!("similar title, {:.0} %", similarity * 100.0)
        }
    }
}

fn row_label(row: Row) -> (String, Style) {
    let none = Style::default();
    let (label, style): (&str, Style) = match row {
        Row::Notice | Row::Duplicate(_) | Row::MoreDuplicates => ("Notice", none),
        Row::Title => ("Title", none),
        Row::Status => ("Status", none),
        Row::Severity => ("Severity", none),
        Row::Cvss => ("CVSS 4.0", none),
        Row::Metric(i) => {
            let key = detail::metric_def(i).map_or("", |d| d.key);
            return (format!("  {key}"), none);
        }
        Row::MoreMetrics => ("", none),
        Row::Asset(_) => ("Asset", none),
        Row::Reference(_) => ("Reference", none),
        Row::AddAsset | Row::AddReference => ("", none),
        Row::Tags => ("Tags", none),
        Row::Text(t) => (t.label(), none),
        Row::Evidence(_) => ("Evidence", none),
    };
    (label.to_owned(), style)
}

/// Draws chips left to right from `x`; returns where the next one goes.
#[allow(clippy::too_many_arguments)]
fn chip_run(
    items: &[(String, bool, Option<NodeId>)],
    mut x: u16,
    y: u16,
    end: u16,
    base: Style,
    selected: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    nodes: &Nodes,
    theme: &Theme,
) -> u16 {
    for (label, on, action) in items {
        let text = if *on {
            format!("[{label}]")
        } else {
            format!(" {label} ")
        };
        let w = u16::try_from(columns::cells(&text)).unwrap_or(u16::MAX);
        if x + w > end {
            break;
        }
        let style = if *on {
            base.add_modifier(Modifier::BOLD)
        } else {
            theme.tint(base, theme.text_muted, selected)
        };
        frame.buffer_mut().set_string(x, y, &text, style);
        if let Some(id) = action {
            nodes.place(hits, Rect::new(x, y, w, 1), *id);
        }
        x += w;
    }
    x
}

#[allow(clippy::too_many_arguments)]
fn draw_row(
    f: &Findings,
    o: &super::Open,
    row: Row,
    area: Rect,
    base: Style,
    selected: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    nodes: &Nodes,
    theme: &Theme,
) {
    let d = &o.draft;
    let button = |key: &'static str| Ids::detail_button(f, row, &NodeKey::slot(key));
    let end = area.x + area.width;
    let muted = theme.tint(base, theme.text_muted, selected);
    let put = |frame: &mut Frame, text: &str, style: Style| {
        frame.buffer_mut().set_string(
            area.x,
            area.y,
            columns::fit(&columns::clean(text), area.width),
            style,
        );
    };
    match row {
        Row::Notice => {
            let text = o.notice.clone().unwrap_or_default();
            put(frame, &text, theme.tint(base, theme.warn, selected));
        }
        Row::MoreDuplicates => {
            let n = f
                .hints
                .get(&o.finding.id)
                .map_or(0, |h| h.len().saturating_sub(detail::SHOWN_HINTS));
            // QA-168: singular for one.
            let text = match n {
                1 => "+ 1 more possible duplicate".to_owned(),
                n => format!("+ {n} more possible duplicates"),
            };
            // A link: a click lists them all (QA-131).
            let style = theme
                .tint(base, theme.accent, selected)
                .add_modifier(Modifier::UNDERLINED);
            put(frame, &text, style);
            let w = u16::try_from(columns::cells(&text))
                .unwrap_or(u16::MAX)
                .min(area.width);
            if let Some(id) = button("list") {
                nodes.place(hits, Rect::new(area.x, area.y, w, 1), id);
            }
        }
        Row::Duplicate(i) => {
            let Some(h) = f.hints.get(&o.finding.id).and_then(|h| h.get(i)) else {
                return;
            };
            let why = duplicate_reason(&h.reason);
            let link = format!("F-{}", h.seq);
            // A narrow Detail shortens the lead so the link stays visible
            // (§16 fold 11, first step).
            let lead = if "Possible duplicate of ".len() + link.len() <= usize::from(area.width) {
                "Possible duplicate of "
            } else {
                "Duplicate? "
            };
            let text = format!("{lead}{link} ({why})");
            put(frame, &text, theme.tint(base, theme.warn, selected));
            // The finding's number is a link to it.
            let x = area.x + u16::try_from(lead.len()).unwrap_or(u16::MAX);
            let w = u16::try_from(link.len()).unwrap_or(0);
            if x + w <= area.x + area.width {
                // A link: accent, underlined. A click on it opens; a click
                // elsewhere on the row only selects it.
                frame.buffer_mut().set_string(
                    x,
                    area.y,
                    &link,
                    theme
                        .tint(base, theme.accent, selected)
                        .add_modifier(Modifier::UNDERLINED),
                );
                if let Some(id) = button("open") {
                    nodes.place(hits, Rect::new(x, area.y, w, 1), id);
                }
            }
            // Merge and Dismiss as links at the right, when they fit after
            // the text (else the menu, `m` and Del do it).
            let links = [("merge", button("merge")), ("dismiss", button("dismiss"))];
            let links_w: u16 = links.iter().map(|(t, _)| t.len() as u16 + 2).sum();
            let text_w = u16::try_from(columns::cells(&text)).unwrap_or(u16::MAX);
            if text_w.saturating_add(links_w) < area.width {
                let mut lx = end - links_w;
                for (t, cmd) in links {
                    let w = t.len() as u16;
                    lx += 2;
                    frame.buffer_mut().set_string(
                        lx,
                        area.y,
                        t,
                        theme
                            .tint(base, theme.accent, selected)
                            .add_modifier(Modifier::UNDERLINED),
                    );
                    if let Some(id) = cmd {
                        nodes.place(hits, Rect::new(lx, area.y, w, 1), id);
                    }
                    lx += w;
                }
            }
        }
        Row::Title => put(frame, &d.title, base.add_modifier(Modifier::BOLD)),
        Row::Status => {
            let items: Vec<_> = Status::ALL
                .into_iter()
                .map(|s| {
                    (
                        s.label().to_owned(),
                        s == d.status,
                        button(actions::status_chip(s)),
                    )
                })
                .collect();
            chip_run(
                &items, area.x, area.y, end, base, selected, frame, hits, nodes, theme,
            );
        }
        Row::Severity => {
            if let Some(c) = &d.cvss {
                let text = format!("follows CVSS ({})", c.severity().label());
                put(frame, &text, muted);
            } else {
                let items: Vec<_> = Severity::ALL
                    .into_iter()
                    .map(|s| {
                        (
                            s.label().to_owned(),
                            s == d.severity,
                            button(actions::severity_chip(s)),
                        )
                    })
                    .collect();
                chip_run(
                    &items, area.x, area.y, end, base, selected, frame, hits, nodes, theme,
                );
            }
        }
        Row::Cvss => match &d.cvss {
            Some(c) => {
                let sev = c.severity();
                let score = format!("{:.1} ", c.score());
                let open = if f.cvss_open { "▾ " } else { "▸ " };
                let spans = vec![
                    Span::styled(open, muted),
                    Span::styled(score, base.add_modifier(Modifier::BOLD)),
                    Span::styled(
                        format!("{} ", sev.label()),
                        if selected && theme.reverse_states() {
                            base
                        } else {
                            base.patch(severity_style(sev, theme))
                        },
                    ),
                    Span::styled(c.vector().to_owned(), muted),
                ];
                frame.render_widget(Paragraph::new(Line::from(spans)), area);
            }
            None => put(frame, "not set · Enter sets one", muted),
        },
        Row::Metric(i) => {
            let (Some(def), Some(c)) = (detail::metric_def(i), f.shown_cvss()) else {
                return;
            };
            let at = detail::value_index(c, def);
            // The value chips start at the content column in every metric
            // row; the long name follows, muted and cut with `…`.
            let items: Vec<_> = def
                .values
                .iter()
                .enumerate()
                .map(|(v, (k, _))| ((*k).to_owned(), v == at, button(k)))
                .collect();
            let x = chip_run(
                &items, area.x, area.y, end, base, selected, frame, hits, nodes, theme,
            );
            let name_x = x.saturating_add(2);
            if name_x < end {
                frame.buffer_mut().set_string(
                    name_x,
                    area.y,
                    columns::fit(def.name, end - name_x),
                    muted,
                );
            }
        }
        Row::MoreMetrics => {
            let text = if f.cvss_more {
                "▾ Fewer metrics"
            } else {
                "▸ More metrics (threat, environmental, supplemental)"
            };
            put(frame, text, muted);
        }
        Row::Asset(i) => {
            let text = d.assets.get(i).map(detail::asset_text).unwrap_or_default();
            put(frame, &text, base);
        }
        Row::AddAsset => put(frame, "+ add asset", muted),
        Row::Reference(i) => {
            let text = d
                .references
                .get(i)
                .map(ToString::to_string)
                .unwrap_or_default();
            put(frame, &text, base);
        }
        Row::AddReference => put(frame, "+ add reference", muted),
        Row::Tags => {
            if d.tags.is_empty() {
                put(frame, "none", muted);
            } else {
                put(frame, &detail::tags_text(&d.tags), base);
            }
        }
        Row::Text(t) => {
            let text = t.get(d);
            let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            if first.is_empty() {
                put(frame, "empty · Enter writes it", muted);
            } else {
                let n = text.lines().count();
                let more = if n > 1 {
                    format!(" · {n} lines")
                } else {
                    String::new()
                };
                let w = area
                    .width
                    .saturating_sub(u16::try_from(more.len()).unwrap_or(0));
                let shown = columns::fit(&columns::clean(first), w);
                let spans = vec![Span::styled(shown, base), Span::styled(more, muted)];
                frame.render_widget(Paragraph::new(Line::from(spans)), area);
            }
        }
        Row::Evidence(i) => {
            let Some(ev) = o.evidence.as_ref().and_then(|e| e.get(i)) else {
                return;
            };
            put(frame, &evidence_line(ev, i, &f.blobs), base);
        }
    }
}

// ---- viewer -----------------------------------------------------------------

/// A pane block whose title is `spans` (the viewer's side labels). Under
/// the lens shell the header rule only, the labels one rule cell in, where
/// the classic border puts them (shell.md L5).
fn viewer_block<'a>(mut spans: Vec<Span<'a>>, focused: bool, theme: &Theme) -> PaneBlock<'a> {
    let (border_type, border_style) = if focused {
        (BorderType::Thick, Style::default().fg(theme.border_focus))
    } else {
        (BorderType::Plain, Style::default().fg(theme.border))
    };
    let glyph = if focused {
        crate::shell::RULE_FOCUS
    } else {
        crate::shell::RULE
    };
    // Cut to fit at render time (`…`, shell.md L5); the rule cell and
    // the lead (the first label span) are kept.
    let lead = crate::ui::width(glyph)
        .saturating_add(spans.first().map_or(0, |s| crate::ui::width(&s.content)));
    spans.insert(0, Span::styled(glyph, border_style));
    let block = Block::default()
        .borders(Borders::TOP)
        .border_type(border_type)
        .border_style(border_style)
        .style(theme.base());
    PaneBlock::rule(block, Line::from(spans), lead)
}

#[allow(clippy::too_many_arguments)]
fn render_viewer(
    f: &Findings,
    index: TabId,
    rect: Rect,
    deck: Option<&Slot>,
    frame: &mut Frame,
    hits: &mut HitMap,
    nodes: &Nodes,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let is_focused = focused(f, VIEWER, cx);
    let title_style = if is_focused {
        theme.accented()
    } else {
        Style::default().fg(theme.text)
    };
    let lead = if is_focused {
        format!(" {FOCUS_MARKER}")
    } else {
        " ".to_owned()
    };
    // Title pieces: (text, style, button).
    let mut parts: Vec<(String, Style, Option<NodeId>)> = Vec::new();
    let shown_ev = match f.viewer.shown {
        Some(Shown::Evidence(i, side)) => f
            .open
            .as_ref()
            .and_then(|o| o.evidence.as_ref())
            .and_then(|e| e.get(i))
            .map(|ev| (i, side, ev)),
        _ => None,
    };
    match (f.viewer.shown, shown_ev) {
        (Some(Shown::Text(t)), _) => {
            parts.push((t.label().to_owned(), title_style, None));
            if f.viewer.dirty {
                parts.push((" •".to_owned(), Style::default().fg(theme.warn), None));
            }
        }
        (_, Some((i, side, ev))) => {
            parts.push((format!("Evidence {} · ", i + 1), title_style, None));
            match &ev.kind {
                EvidenceKind::Exchange(x) => {
                    let pick = |s: Side| {
                        if s == side {
                            title_style
                        } else {
                            theme.muted()
                        }
                    };
                    parts.push((
                        "Request".to_owned(),
                        pick(Side::Request),
                        Some(Ids::side(Side::Request)),
                    ));
                    if x.response.is_some() {
                        parts.push((" │ ".to_owned(), theme.muted(), None));
                        parts.push((
                            "Response".to_owned(),
                            pick(Side::Response),
                            Some(Ids::side(Side::Response)),
                        ));
                    }
                    // The shown message is a recorded prefix (QA-136).
                    if side_truncated(x, side) {
                        parts.push((
                            " · truncated".to_owned(),
                            Style::default().fg(theme.warn),
                            None,
                        ));
                    }
                }
                EvidenceKind::Note { .. } => parts.push(("Note".to_owned(), title_style, None)),
                EvidenceKind::Attachment { .. } => {
                    parts.push(("Attachment".to_owned(), title_style, None));
                }
                EvidenceKind::JobRun { .. } => parts.push(("Job".to_owned(), title_style, None)),
            }
        }
        _ => parts.push((PANES[VIEWER].title.to_owned(), title_style, None)),
    }
    let block = if let Some(slot) = deck {
        deck_block(f, VIEWER, slot, rect, hits, cx)
    } else {
        let mut spans = vec![Span::styled(lead.clone(), title_style)];
        let mut tx = rect.x + 1 + u16::try_from(columns::cells(&lead)).unwrap_or(0);
        let max_x = rect.x + rect.width.saturating_sub(2);
        for (text, style, action) in &parts {
            let w = u16::try_from(columns::cells(text)).unwrap_or(0);
            if let Some(a) = action {
                if tx + w <= max_x {
                    nodes.place(hits, Rect::new(tx, rect.y, w, 1), *a);
                }
            }
            tx += w;
            spans.push(Span::styled(text.clone(), *style));
        }
        spans.push(Span::styled(" ", title_style));
        viewer_block(spans, is_focused, theme)
    };
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.width < 2 || inner.height == 0 {
        return;
    }
    let content = Rect {
        x: inner.x.saturating_add(1),
        width: inner.width.saturating_sub(1),
        ..inner
    };
    if let Some(p) = &f.viewer.pane {
        // An exchange side: the message role draws the view switch in the
        // rule, the bytes and the status.
        if let Some(node) = nodes.tree().get(Ids::evidence()) {
            message::draw_switch(
                nodes.tree(),
                node,
                &nodes.actions(),
                rect,
                frame,
                hits,
                theme,
            );
            if let Some(view) =
                message::draw_pane(nodes.tree(), node, p, content, frame, hits, theme)
            {
                hits.note(index, VIEWER, LayoutNote::Editor(view));
            }
            message::draw_status(node, p, rect, frame, hits, theme);
        }
        return;
    }
    if let Some(ed) = &f.viewer.editor {
        let view = ed.render(content, frame.buffer_mut(), theme, is_focused);
        if is_focused {
            if let Some(pos) = view.cursor {
                frame.set_cursor_position(pos);
            }
        }
        hits.note(index, VIEWER, LayoutNote::Editor(view));
        if matches!(f.viewer.shown, Some(Shown::Evidence(..))) {
            border::editor_status(
                &ed.status(),
                None,
                is_focused,
                rect,
                frame.buffer_mut(),
                hits,
                theme,
            );
        }
        return;
    }
    let lines: Vec<Filled> = match (f.viewer.shown, shown_ev) {
        (_, Some((_, _, ev))) => match &ev.kind {
            EvidenceKind::Attachment {
                name,
                media_type,
                blob,
            } => {
                let mut v: Vec<Filled> = vec![
                    columns::clean(name).into(),
                    format!(
                        "{} · {}",
                        columns::clean(media_type),
                        columns::size(blob.len)
                    )
                    .into(),
                ];
                if let Some(c) = &ev.caption {
                    v.push(columns::clean(c).into());
                }
                v
            }
            EvidenceKind::JobRun { job_id } => {
                vec![format!("Job {}", columns::clean(job_id)).into()]
            }
            _ => vec!["Loading evidence…".into()],
        },
        (Some(_), None) if f.open.is_some() => vec!["Loading evidence…".into()],
        _ => PANES[VIEWER]
            .empty
            .iter()
            .map(|t| Filled::from(*t))
            .collect(),
    };
    empty_state(&lines, padded(inner, theme), frame, theme);
}
