//! Drawing the Canary tool (menu-layout §6.1). Pure: reads the tool, writes
//! the frame and records hit regions (token rows, form chips, hit rows, panes).

use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use hexe_core::canary::CanaryHit;
use hexe_core::findings::Side;

use super::{Canary, CanaryCmd, DETAIL, FORMS, HITS, LIST};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::theme::Theme;
use crate::tools::layout::{LayoutTree, LegacyForm, Node, SplitNode};
use crate::tools::tab::TabId;
use crate::tools::{pane_block, Orientation, RenderCx, ToolView};

/// Width of the token list column when side by side.
const LIST_WIDTH: u16 = 30;

/// Layout note: the token rows' area (UA1, CANARY-01).
pub(super) const SLOT_LIST: usize = 0;
/// Layout note: the hit rows' area.
pub(super) const SLOT_HITS: usize = 1;
/// Layout-note slot: the detail viewer's geometry (scroll-into-view).
pub(super) const SLOT_DETAIL: usize = 2;

/// The first of `len` rows drawn in `rows` rows from the tool's `top`:
/// clamped so the window never runs past the last row.
fn window_top(top: usize, len: usize, rows: u16) -> usize {
    top.min(len.saturating_sub(usize::from(rows)))
}

/// `↑ N above · ↓ N more` (short `↑N ↓N` when narrow) in the pane's
/// border while rows are off screen (CONV-14).
fn scroll_cue(top: usize, len: usize, rows: u16, rect: Rect, frame: &mut Frame, theme: &Theme) {
    let more = len.saturating_sub(top + usize::from(rows));
    if top == 0 && more == 0 {
        return;
    }
    let (mut full, mut short) = (Vec::new(), Vec::new());
    if top > 0 {
        full.push(format!("↑ {top} above"));
        short.push(format!("↑{top}"));
    }
    if more > 0 {
        full.push(format!("↓ {more} more"));
        short.push(format!("↓{more}"));
    }
    let full = full.join(" · ");
    // The border keeps a few cells at each end and the title.
    let room = usize::from(rect.width).saturating_sub(8);
    let text = if crate::tools::proxy::columns::cells(&full) <= room {
        full
    } else {
        short.join(" ")
    };
    let line = Line::from(Span::styled(text, theme.muted()));
    crate::tools::border::draw_line(&line, rect, frame.buffer_mut(), theme);
}

/// The token list beside the forms/hits column: [`LIST_WIDTH`] columns, or
/// 5 rows when stacked.
fn list_fit(_top: Rect, axis: Orientation) -> Vec<Constraint> {
    let first = if axis == Orientation::Rows {
        5
    } else {
        LIST_WIDTH
    };
    vec![Constraint::Length(first), Constraint::Min(0)]
}

/// The forms strip (4 rows) over the hits table.
fn forms_fit(_right: Rect, _axis: Orientation) -> Vec<Constraint> {
    vec![Constraint::Length(4), Constraint::Min(0)]
}

/// The Canary's layout tree (PL1): the list beside forms over hits, that row
/// over the detail viewer (62/38, resizable and turnable).
pub(super) fn layout() -> LayoutTree {
    let right = SplitNode::rows(vec![Node::pane(FORMS), Node::pane(HITS)])
        .fit(forms_fit)
        .fixed();
    let top = SplitNode::cols(vec![Node::pane(LIST), Node::split(right)])
        .fit(list_fit)
        .fixed();
    LayoutTree::new(Node::split(
        SplitNode::rows(vec![Node::split(top), Node::pane(DETAIL)]).pct(&[62, 38]),
    ))
    .with_ids(&["canaries", "forms", "hits", "detail"])
    .with_legacy(LegacyForm::Firsts)
}

/// Pane rectangles in order `[LIST, FORMS, HITS, DETAIL]` (the layout
/// tree's).
pub(super) fn pane_rects(tool: &Canary, area: Rect, geo: crate::shell::Geometry) -> Vec<Rect> {
    tool.panes().rects_in(area, geo)
}

/// Draws the whole tool.
pub(super) fn render(
    tool: &Canary,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let geo = cx.theme.shell.geometry();
    let rects = pane_rects(tool, area, geo);
    let focus = tool.panes().focus();
    // Pane hits first, then the resize gutter, then the pane controls.
    for (pane, rect) in rects.iter().enumerate() {
        hits.push(*rect, HitTarget::Pane { tool: index, pane });
    }
    let fitted = tool.panes().fit(area, geo);
    crate::tools::note_gutters(hits, index, area, &fitted.gutter_rects());
    for (pane, rect) in rects.iter().enumerate() {
        let focused = cx.show_focus && pane == focus;
        if pane_empty(tool, pane) {
            let chain = super::pane_keys(pane);
            crate::tools::render_placeholder_pane(tool.panes(), pane, &chain, *rect, frame, cx);
            continue;
        }
        match pane {
            LIST => draw_list(tool, index, *rect, frame, hits, cx, focused),
            FORMS => draw_forms(tool, *rect, frame, hits, cx, focused),
            HITS => draw_hits(tool, index, *rect, frame, hits, cx, focused),
            DETAIL => draw_detail(tool, index, *rect, frame, hits, cx, focused),
            _ => {}
        }
    }
    // Lens: the `│` between the token list and the forms/hits column (every
    // side-by-side boundary).
    fitted.draw_separators(frame.buffer_mut(), cx.theme);
    if tool.field.is_some() {
        draw_field(tool, area, frame, hits, cx);
    }
}

/// Whether pane `pane` has nothing but its empty state to show.
fn pane_empty(tool: &Canary, pane: usize) -> bool {
    match pane {
        LIST => tool.canaries.is_empty(),
        FORMS => tool.form_chips().is_empty(),
        HITS => tool.filtered_hits().is_empty(),
        DETAIL => tool.detail_txn.is_none(),
        _ => true,
    }
}

fn draw_list(
    tool: &Canary,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let title = if tool.unseen() > 0 {
        format!("Canaries · {} new", tool.unseen())
    } else {
        "Canaries".to_owned()
    };
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.note(index, SLOT_LIST, LayoutNote::Area(inner));
    let top = window_top(tool.list_top, tool.canaries.len(), inner.height);
    scroll_cue(top, tool.canaries.len(), inner.height, rect, frame, theme);
    for (k, c) in tool.canaries.iter().skip(top).enumerate() {
        let i = top + k;
        let y = inner.y + u16::try_from(k).unwrap_or(u16::MAX);
        if y >= inner.y + inner.height {
            break;
        }
        let selected = i == tool.sel_canary;
        let dot = if c.active { "●" } else { "○" };
        let dot_style = if c.active {
            Style::default().fg(theme.ok)
        } else {
            theme.muted()
        };
        let base = if selected {
            theme.selected()
        } else {
            theme.base()
        };
        let line = Line::from(vec![
            Span::styled(format!(" {dot} "), dot_style.patch(base)),
            Span::styled(fit(c.id.as_str(), 16), base),
            Span::styled(
                format!(" {}", fit(&c.label, 10)),
                theme.tint(base, theme.accent, selected),
            ),
        ]);
        let row = Rect::new(inner.x, y, inner.width, 1);
        frame.render_widget(Paragraph::new(line).style(base), row);
        hits.push(
            row,
            HitTarget::Row {
                tool: index,
                pane: LIST,
                row: i as u64,
            },
        );
    }
    // A3: the list's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane_left(
        inner,
        (index, LIST),
        tool.canaries.len() as u64,
        top as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

fn draw_forms(
    tool: &Canary,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let block = pane_block("Forms", focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let chips = tool.form_chips();
    let counts = form_counts(&tool.hits, tool);
    let mut x = inner.x;
    let mut y = inner.y;
    for (label, idx, on) in chips {
        let count = counts.get(idx).copied().unwrap_or(0);
        let mark = if on { "x" } else { " " };
        let text = format!("[{mark}]{label}·{count} ");
        let w = u16::try_from(text.chars().count()).unwrap_or(u16::MAX);
        if x + w > inner.x + inner.width {
            x = inner.x;
            y += 1;
        }
        if y >= inner.y + inner.height {
            break;
        }
        let style = if on {
            theme.base().add_modifier(Modifier::BOLD)
        } else {
            theme.muted()
        };
        let chip = Rect::new(x, y, w.min(inner.x + inner.width - x), 1);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), chip);
        // Only the first nine forms have a digit chord, but every chip clicks.
        if idx < usize::from(super::actions::MAX_FORM_DIGIT) {
            let n = u8::try_from(idx + 1).unwrap_or(1);
            hits.push(
                chip,
                HitTarget::Button(Box::new(Action::Canary(CanaryCmd::FormToggle(n)))),
            );
        }
        x += w;
    }
}

/// Hits table widths (UA2, CANARY-04): ` #id`, source, side and form are
/// sized to the rows shown (capped), the exchange (`METHOD host/path`)
/// takes the rest, the time the last [`HIT_TIME`] cells once the pane is
/// wide enough.
#[derive(Debug, Clone, Copy)]
struct HitCols {
    id: u16,
    source: u16,
    form: u16,
    exchange: u16,
    time: u16,
}

/// The side column: `resp `.
const HIT_SIDE: u16 = 5;
/// The time column: ` 05:01:01`.
const HIT_TIME: u16 = 9;
/// Narrowest pane that still shows the time (a 120-column screen's).
const HIT_TIME_FROM: u16 = 72;
/// The widest source (`Apprentice `) and form label columns.
const HIT_SOURCE_MAX: u16 = 11;
const HIT_FORM_MAX: u16 = 15;
/// Below this pane width the form column is capped tighter, so the
/// exchange keeps room.
const HIT_NARROW: u16 = 60;

impl HitCols {
    fn new(shown: &[&CanaryHit], width: u16) -> Self {
        use crate::tools::proxy::columns::cells;
        let w = |s: &str| u16::try_from(cells(s)).unwrap_or(u16::MAX);
        let id = shown
            .iter()
            .map(|h| w(&h.txn.0.to_string()))
            .max()
            .unwrap_or(1)
            .saturating_add(3);
        let source = shown
            .iter()
            .map(|h| w(&h.source.to_string()))
            .chain([w("Source")])
            .max()
            .unwrap_or(0)
            .saturating_add(1)
            .min(HIT_SOURCE_MAX);
        let form_max = if width < HIT_NARROW { 9 } else { HIT_FORM_MAX };
        let form = shown
            .iter()
            .map(|h| w(&h.form_label))
            .chain([w("Form")])
            .max()
            .unwrap_or(0)
            .saturating_add(1)
            .min(form_max);
        let time = if width >= HIT_TIME_FROM { HIT_TIME } else { 0 };
        let lead = id + source + HIT_SIDE + form + time;
        Self {
            id,
            source,
            form,
            exchange: width.saturating_sub(lead),
            time,
        }
    }
}

/// The exchange cell: `GET 127.0.0.1:23651/wide/cnry_…`, cleaned (the path
/// is target-controlled).
fn hit_exchange(hit: &CanaryHit) -> String {
    use crate::tools::proxy::columns::clean;
    let ex = &hit.exchange;
    if ex.method.is_empty() {
        clean(&format!("{}{}", ex.host, ex.path))
    } else {
        clean(&format!("{} {}{}", ex.method, ex.host, ex.path))
    }
}

fn draw_hits(
    tool: &Canary,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    focused: bool,
) {
    use crate::tools::proxy::columns::{clean, clock, pad};
    let theme = cx.theme;
    let shown = tool.filtered_hits();
    let src = super::SOURCES
        .get(tool.source)
        .and_then(Clone::clone)
        .map_or("all".to_owned(), |s| s.to_string().to_lowercase());
    let title = format!("Hits ({}) · src {src}", shown.len());
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    // The bar's cell stays free while the rows scroll (scroll-bar.md §2).
    let rows_h = inner.height.saturating_sub(u16::from(inner.height > 1));
    let bar = u16::from(crate::ui::kit::scrollbar::needed(
        shown.len() as u64,
        u64::from(rows_h),
    ));
    let c = HitCols::new(&shown, inner.width.saturating_sub(bar));
    // A muted header names the columns (UA2, CANARY-04); the rows go under.
    if inner.height > 1 {
        let mut head = vec![
            pad(" #", c.id, false),
            pad("Source", c.source, false),
            pad("Side", HIT_SIDE, false),
            pad("Form", c.form, false),
            pad("Request", c.exchange, false),
        ];
        if c.time > 0 {
            head.push(pad("Time", c.time, true));
        }
        let row = Rect::new(inner.x, inner.y, inner.width, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(head.concat(), theme.muted())),
            row,
        );
    }
    let skip = u16::from(inner.height > 1);
    let rows = Rect::new(
        inner.x,
        inner.y + skip,
        inner.width,
        inner.height.saturating_sub(skip),
    );
    hits.note(index, SLOT_HITS, LayoutNote::Area(rows));
    let top = window_top(tool.hits_top, shown.len(), rows.height);
    scroll_cue(top, shown.len(), rows.height, rect, frame, theme);
    for (k, hit) in shown.iter().skip(top).enumerate() {
        let i = top + k;
        let y = rows.y + u16::try_from(k).unwrap_or(u16::MAX);
        if y >= rows.y + rows.height {
            break;
        }
        let selected = i == tool.sel_hit;
        let base = if selected {
            theme.selected()
        } else {
            theme.base()
        };
        let side = match hit.side {
            Side::Request => "req",
            Side::Response => "resp",
        };
        let mut spans = vec![
            Span::styled(pad(&format!(" #{}", hit.txn.0), c.id, false), base),
            Span::styled(
                pad(&hit.source.to_string(), c.source, false),
                theme.tint(base, theme.info, selected),
            ),
            Span::styled(pad(side, HIT_SIDE, false), base),
            Span::styled(
                pad(&clean(&hit.form_label), c.form, false),
                theme.tint(base, theme.accent, selected),
            ),
            Span::styled(pad(&hit_exchange(hit), c.exchange, false), base),
        ];
        if c.time > 0 {
            let seen = hit.exchange.seen.or_else(|| tool.seen_at(hit));
            let time = seen.map(clock).unwrap_or_default();
            spans.push(Span::styled(
                pad(&time, c.time, true),
                theme.tint(base, theme.text_muted, selected),
            ));
        }
        let row = Rect::new(rows.x, y, rows.width, 1);
        frame.render_widget(Paragraph::new(Line::from(spans)).style(base), row);
        hits.push(
            row,
            HitTarget::Row {
                tool: index,
                pane: HITS,
                row: i as u64,
            },
        );
    }
    // A3: the list's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        rows,
        (index, HITS),
        shown.len() as u64,
        top as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

fn draw_detail(
    tool: &Canary,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    focused: bool,
) {
    let theme = cx.theme;
    let side = match tool.shown_side {
        Side::Request => "request",
        Side::Response => "response",
    };
    // A hit past the viewer's cap cannot be shown; say so instead of
    // leaving the caret at the end with no reason (UA2 review).
    let title = if tool.past_cap {
        format!(
            "Hit detail · {side} · match past the first {} KiB shown",
            super::VIEW_CAP / 1024
        )
    } else {
        format!("Hit detail · {side}")
    };
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let view = tool
        .detail
        .render(inner, frame.buffer_mut(), theme, focused);
    hits.note(index, SLOT_DETAIL, LayoutNote::Editor(view));
}

/// UX-03-08 #3: the new / rename / add-form field as a framed dialog
/// (`┏ New canary`), its field, `[ Create ]` `[ Cancel ]` and its keys; a
/// click outside cancels visibly (`Canary::field_action`).
fn draw_field(tool: &Canary, area: Rect, frame: &mut Frame, hits: &mut HitMap, cx: &RenderCx) {
    use ratatui::widgets::{Block, BorderType, Borders, Clear};
    let Some(field) = &tool.field else {
        return;
    };
    let theme = cx.theme;
    let w = area.width.min(56);
    let h = area.height.min(6);
    if w < 20 || h < 5 {
        return;
    }
    let x = area.x + (area.width - w) / 2;
    let y = area.y + (area.height - h) / 2;
    let rect = Rect::new(x, y, w, h);
    frame.render_widget(Clear, rect);
    let base = theme.base().bg(theme.surface);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus).bg(theme.surface))
        .title(Span::styled(
            format!(" {} ", field.title()),
            theme
                .accented()
                .bg(theme.surface)
                .add_modifier(Modifier::BOLD),
        ))
        .style(base);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    // The whole dialog swallows a click (only outside cancels).
    hits.push(rect, HitTarget::Overlay);
    // The field: the text with a caret, the tail kept when it is long.
    let line = Line::from(vec![Span::styled(
        format!(" {}: ", field.prompt()),
        theme.muted().bg(theme.surface),
    )]);
    frame.render_widget(
        Paragraph::new(line),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
    crate::line_input::render_row(
        &field.text,
        Span::styled(" ", base),
        "",
        Rect::new(inner.x, inner.y + 1, inner.width.saturating_sub(1), 1),
        base.add_modifier(Modifier::UNDERLINED),
        true,
        theme,
        frame,
    );
    // Buttons and keys on the last inner row.
    let by = inner.y + inner.height.saturating_sub(1);
    let mut bx = inner.x + 1;
    for (label, action) in [
        (format!("[ {} ]", field.verb()), Action::Confirm),
        ("[ Cancel ]".to_owned(), Action::Cancel),
    ] {
        let bw = u16::try_from(label.chars().count()).unwrap_or(u16::MAX);
        if bx.saturating_add(bw) > inner.right() {
            break;
        }
        let r = Rect::new(bx, by, bw, 1);
        let style = if action == Action::Confirm {
            theme
                .accented()
                .bg(theme.surface)
                .add_modifier(Modifier::BOLD)
        } else {
            base
        };
        frame.render_widget(Paragraph::new(Span::styled(label, style)), r);
        hits.push(r, HitTarget::Button(Box::new(action)));
        bx = bx.saturating_add(bw).saturating_add(2);
    }
    let keys = format!("Enter {} · Esc cancel", field.verb().to_lowercase());
    let kw = u16::try_from(keys.chars().count()).unwrap_or(u16::MAX);
    if bx.saturating_add(kw) < inner.right() {
        let kx = inner.right().saturating_sub(kw + 1);
        frame.render_widget(
            Paragraph::new(Span::styled(keys, theme.muted().bg(theme.surface))),
            Rect::new(kx, by, kw, 1),
        );
    }
}

/// Per-form hit counts for the selected canary (index → count).
fn form_counts(hits: &[CanaryHit], tool: &Canary) -> Vec<usize> {
    let Some(canary) = tool.selected() else {
        return Vec::new();
    };
    let mut counts = vec![0usize; canary.forms.len()];
    for h in hits {
        if h.canary == canary.id {
            if let Some(c) = counts.get_mut(h.form_index) {
                *c += 1;
            }
        }
    }
    counts
}

/// Truncates `s` to `width` display columns (ASCII-ish), padding with spaces.
fn fit(s: &str, width: usize) -> String {
    let mut out: String = s.chars().take(width).collect();
    let len = out.chars().count();
    if len < width {
        out.extend(std::iter::repeat_n(' ', width - len));
    }
    out
}
