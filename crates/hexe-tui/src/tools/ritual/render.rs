//! Drawing Ritual: tab strip, view strip with the attack controls, and
//! the four views. Pure: reads state, writes the frame and hit regions,
//! and notes editor geometry and list row areas in the hit map for
//! [`ToolView::on_layout`](crate::tools::ToolView::on_layout).
//!
//! Everything that comes from traffic or the user (payloads, extracted
//! values, errors, names, targets) goes through `clean` before it is drawn,
//! so a hostile response cannot emit escapes or reorder text.

use hexe_core::ritual::AttackEnd;
use ratatui::layout::{Alignment, Constraint, Layout, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};
use ratatui::Frame;

use super::actions::{ResultColumn, ResultFilter, RitualCmd, RitualView};
use super::form::{Field, Look, Row};
use super::results::{lines, payloads_tail_text, payloads_text, words, SortDir};
use super::setup::thousands;
use super::tree::{Ids, Windows};
use super::{
    encode_all, point_parts, AttackState, Ritual, Tab, FIRST_POINT, FORM, POINTS, REQUEST,
    RESPONSE, ROW_ENCODE, SLOT_REQUEST, SLOT_RESPONSE, SLOT_ROWS, SLOT_TEMPLATE, TABLE, TEMPLATE,
};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::shell::context_line::{ContextLine, Count, Item, Switcher, TabNav};
use crate::shell::glyphs::Glyphs;
use crate::theme::Theme;
use crate::tools::lens_tree::{Nodes, Placer};
use crate::tools::proxy::columns::{clean, fit, pad};
use crate::tools::recast::input::{target_label, LineInput};
use crate::tools::tab::TabId;
use crate::tools::{
    border, fill_marked, pane_block, pane_block_marked, RenderCx, ToolView, STACK_BELOW,
};
use crate::ui::roles::message;
use crate::ui::{ellipsize, width};
use hexe_core::tree::{NodeKey, NodeSpec, NodeState, Role, TreeText};

/// Longest tab title in the strip (cells).
const MAX_TAB_TITLE: u16 = 24;
/// Label column of the forms.
const LABEL_CELLS: u16 = 14;
/// Progress bar cells.
const BAR_CELLS: u16 = 10;

/// The areas a frame splits into.
struct Areas {
    strip: Rect,
    views: Option<Rect>,
    target: Option<Rect>,
    panes: Vec<Rect>,
    /// PL: the area the shown view's resizable splits are laid out over
    /// (the gutters' layout area), and those gutters.
    split: Option<(Rect, Vec<(usize, Rect)>)>,
}

fn areas(r: &Ritual, area: Rect, geo: crate::shell::Geometry) -> Areas {
    let [strip, rest] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    let positions = |at: Rect| {
        // The template │ positions split, shared by the no-tab placeholder
        // and every tab's Positions view (one layout, one `[layout.ritual]`).
        r.views.first().map_or_else(
            || (Vec::new(), None),
            |p| (p.rects_in(at, geo), Some((at, p.gutters_in(at, geo)))),
        )
    };
    let Some(t) = r.tab() else {
        let (panes, split) = positions(rest);
        return Areas {
            strip,
            views: None,
            target: None,
            panes,
            split,
        };
    };
    let [views, body] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(rest);
    let (target, panes, split) = match t.view {
        RitualView::Positions => {
            let [target, panes] =
                Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(body);
            let (rects, split) = positions(panes);
            (Some(target), rects, split)
        }
        RitualView::Payloads | RitualView::Options => (None, vec![body], None),
        RitualView::Results => {
            let (rects, gutters) = results_layout(r, body, geo);
            (None, rects, Some((body, gutters)))
        }
    };
    Areas {
        strip,
        views: Some(views),
        target,
        panes,
        split,
    }
}

/// True when the Results request and response stack (a narrow body).
pub(super) fn results_rr_stacked(body: Rect) -> bool {
    body.width < STACK_BELOW
}

/// PL: the Results view's `[table, request, response]` inside `body`
/// (the table over the request and response, side by side from
/// [`STACK_BELOW`] cells, stacked under it) and its two gutters: boundary
/// 0 between the table and the messages, boundary 1 between the request
/// and the response.
pub(super) fn results_layout(
    r: &Ritual,
    body: Rect,
    geo: crate::shell::Geometry,
) -> (Vec<Rect>, Vec<(usize, Rect)>) {
    let top = r.results_split.pct();
    let [table, bottom] =
        Layout::vertical([Constraint::Percentage(top), Constraint::Fill(1)]).areas(body);
    let rr = r.rr_split.pct();
    let stacked = results_rr_stacked(bottom);
    let [a, b] = if stacked {
        Layout::vertical([Constraint::Percentage(rr), Constraint::Fill(1)]).areas(bottom)
    } else {
        let mut cols: [Rect; 2] =
            Layout::horizontal([Constraint::Percentage(rr), Constraint::Fill(1)]).areas(bottom);
        geo.carve_cols(&mut cols);
        cols
    };
    let mut gutters = Vec::new();
    if table.height > 0 && a.height > 0 {
        let y = geo.hgutter_y(table, a);
        gutters.push((0, Rect::new(table.x, y, table.width, 1)));
    }
    if a.area() > 0 && b.area() > 0 {
        let g = if stacked {
            Rect::new(a.x, geo.hgutter_y(a, b), a.width, 1)
        } else {
            geo.vgutter(a, b)
        };
        gutters.push((1, g));
    }
    (vec![table, a, b], gutters)
}

/// Pane rectangles of the shown view inside `area`.
pub fn pane_rects(r: &Ritual, area: Rect) -> Vec<Rect> {
    if area.height < 3 || area.width < 4 {
        return Vec::new();
    }
    areas(r, area, crate::shell::Geometry::Flush).panes
}

/// Draws Ritual into `area`: the frame's tree ([`super::tree::build`]
/// with the rows and columns this frame shows), then every pane from its
/// nodes, each click region placed as its node.
pub fn render(
    r: &Ritual,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if area.height < 3 || area.width < 4 {
        return;
    }
    let a = areas(r, area, cx.theme.shell.geometry());
    let plain = cx.theme.glyphs == Glyphs::Plain;
    let windows = frame_windows(r, &a, cx.theme, plain);
    let built = super::tree::build(r, &windows, cx.show_focus);
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(built.spec);
    let nodes = Nodes::new(root, built.resolve);
    let hits = &mut Placer {
        map: hits,
        nodes: &nodes,
    };
    // Lens (U2): the attack strip's row is the context line, except while a
    // tab is renamed there (the field owns the row, `context_line`).
    if r.rename.is_some() {
        render_rename(r, a.strip, frame, hits, cx);
    }
    let focus = r.panes().focus();
    let typing = r.target_edit.is_some() || r.rename.is_some();
    let focused = |i: usize| cx.show_focus && !typing && focus == i;
    let Some(t) = r.tab() else {
        // No attack: the shared Bench empty state (the shell draws it
        // itself in place of this render).
        if let Some(d) = crate::shell::bench::descriptor(crate::tools::ToolId::Ritual) {
            let top = a.strip.bottom().min(area.bottom());
            let body = Rect {
                y: top,
                height: area.bottom().saturating_sub(top),
                ..area
            };
            crate::shell::bench::render_empty(d, &r.focus_chain(), body, frame, hits, cx);
        }
        return;
    };
    if let Some(v) = a.views {
        render_views(r, t, v, frame, hits, cx);
    }
    for (i, rect) in a.panes.iter().enumerate() {
        hits.node(
            *rect,
            Ids::pane(t.view, i),
            HitTarget::Pane {
                tool: index,
                pane: i,
            },
        );
    }
    // A pane's title is its region's (its value when it says more).
    let title = |pane: usize| -> String {
        nodes
            .get(Ids::pane(t.view, pane))
            .map(|n| {
                n.value
                    .as_ref()
                    .map_or_else(|| n.label.text.clone(), |v| v.text.clone())
            })
            .unwrap_or_default()
    };
    match t.view {
        RitualView::Positions => {
            if let Some(tr) = a.target {
                render_target(r, t, tr, frame, hits, cx);
            }
            if let Some(rect) = a.panes.get(TEMPLATE) {
                if let Some(v) = editor_pane(
                    &t.template,
                    &title(TEMPLATE),
                    *rect,
                    focused(TEMPLATE),
                    Some((&t.find, super::tree::template_meta(t))),
                    frame,
                    hits,
                    cx,
                ) {
                    hits.note(index, SLOT_TEMPLATE, LayoutNote::Editor(v));
                }
            }
            if let Some(rect) = a.panes.get(POINTS) {
                render_points(
                    r,
                    t,
                    index,
                    *rect,
                    &title(POINTS),
                    focused(POINTS),
                    frame,
                    hits,
                    cx,
                );
            }
        }
        RitualView::Payloads | RitualView::Options => {
            if let Some(rect) = a.panes.first() {
                render_form(
                    r,
                    t,
                    index,
                    *rect,
                    &title(FORM),
                    focused(FORM),
                    frame,
                    hits,
                    cx,
                );
            }
        }
        RitualView::Results => {
            if let Some(rect) = a.panes.get(TABLE) {
                render_results(
                    r,
                    t,
                    index,
                    *rect,
                    &title(TABLE),
                    focused(TABLE),
                    frame,
                    hits,
                    cx,
                );
            }
            for (pane, slot) in [(REQUEST, SLOT_REQUEST), (RESPONSE, SLOT_RESPONSE)] {
                let Some(rect) = a.panes.get(pane) else {
                    continue;
                };
                let title = title(pane);
                let shown = if pane == REQUEST {
                    &t.request
                } else {
                    &t.response
                };
                let ed = shown.editor();
                if ed.message().is_empty() {
                    let block = pane_block(&title, focused(pane), cx.theme);
                    let inner = block.inner(*rect);
                    frame.render_widget(block, *rect);
                    let note = super::tree::empty_note(t);
                    centered(vec![Line::styled(note, cx.theme.muted())], inner, frame);
                    continue;
                }
                // The message role draws it: the view switch in the pane's
                // rule, the brief view or the bytes with the caret, and the
                // status and caveat (the 256 KiB cut, a decoded view).
                let caveat = shown.caveat().is_some() || border::has_caveat(&ed.status(), &[]);
                let block = pane_block_marked(&title, focused(pane), caveat, cx.theme);
                let inner = block.inner(*rect);
                frame.render_widget(block, *rect);
                let Some(node) = nodes.get(Ids::viewer(pane)) else {
                    continue;
                };
                if !inner.is_empty() {
                    if let Some(v) = message::draw_pane(
                        nodes.tree(),
                        node,
                        shown,
                        inner,
                        frame,
                        hits.map,
                        cx.theme,
                    ) {
                        hits.note(index, slot, LayoutNote::Editor(v));
                    }
                }
                message::draw_status(node, shown, *rect, frame, hits.map, cx.theme);
                message::draw_switch(
                    nodes.tree(),
                    node,
                    &nodes.actions(),
                    *rect,
                    frame,
                    hits.map,
                    cx.theme,
                );
            }
        }
    }
    crate::shell::draw_separators(frame.buffer_mut(), &a.panes, cx.theme);
    note_split(&a, index, hits);
}

/// The rows and columns this frame draws (the frame's tree holds those).
fn frame_windows(r: &Ritual, a: &Areas, theme: &Theme, plain: bool) -> Windows {
    let mut w = Windows {
        plain,
        ..Windows::default()
    };
    let Some(t) = r.tab() else {
        return w;
    };
    match t.view {
        RitualView::Payloads | RitualView::Options => {
            let fi = usize::from(t.view == RitualView::Options);
            if let (Some(rect), Some(st)) = (a.panes.first(), t.forms.get(fi)) {
                let inner = padded(pane_block("", false, theme).inner(*rect), theme);
                let rows = t.rows().len();
                w.form = (
                    st.offset.min(rows.saturating_sub(1)),
                    usize::from(inner.height),
                );
            }
        }
        RitualView::Results => {
            if let Some(rect) = a.panes.get(TABLE) {
                let inner = padded(pane_block("", false, theme).inner(*rect), theme);
                w.results = (
                    t.results.offset(),
                    usize::from(inner.height.saturating_sub(2)),
                );
                let shown = if inner.height < 2 || inner.width < 20 {
                    Vec::new()
                } else {
                    columns(t, inner.width.saturating_sub(LEAD))
                        .into_iter()
                        .map(|(c, _)| c)
                        .collect()
                };
                w.columns = Some(shown);
            }
        }
        RitualView::Positions => {}
    }
    w
}

/// PL: records the shown view's split gutters (and their layout area) after
/// the panes drew, beneath the controls on their rows.
fn note_split(a: &Areas, index: TabId, hits: &mut HitMap) {
    if let Some((area, gutters)) = &a.split {
        crate::tools::note_gutters_late(hits, index, *area, gutters);
    }
}

/// A bordered read/write editor pane; returns its geometry. `bar`: the
/// message role's bottom bar (the template's find and replace) on its
/// last rows.
#[allow(clippy::too_many_arguments)]
fn editor_pane(
    ed: &crate::editor::Editor,
    title: &str,
    rect: Rect,
    focused: bool,
    bar: Option<(&message::find::Find, message::find::Meta)>,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) -> Option<crate::editor::EditorView> {
    let status = ed.status();
    let caveat = border::has_caveat(&status, &[]);
    let block = pane_block_marked(title, focused, caveat, cx.theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.is_empty() {
        return None;
    }
    let typing = bar.is_some_and(|(f, _)| f.typing());
    let inner = match bar {
        Some((find, meta)) => {
            let look = message::find::Look {
                meta,
                editable: true,
                response: false,
                focused,
                past_view: false,
            };
            message::find::draw(find, Ids::template(), &look, inner, frame, hits, cx.theme)
        }
        None => inner,
    };
    // The caret is the bar's while one of its fields has the keys.
    let focused = focused && !typing;
    let view = ed.render(inner, frame.buffer_mut(), cx.theme, focused);
    border::editor_status(
        &status,
        None,
        focused,
        rect,
        frame.buffer_mut(),
        hits,
        cx.theme,
    );
    if focused {
        if let Some(p) = view.cursor {
            frame.set_cursor_position(p);
        }
    }
    Some(view)
}

/// The rename field on the strip's row (the tabs themselves are the
/// shell's context line, [`context_line`]).
fn render_rename(r: &Ritual, area: Rect, frame: &mut Frame, hits: &mut Placer, cx: &RenderCx) {
    let theme = cx.theme;
    frame.render_widget(Block::default().style(theme.base()), area);
    let Some(input) = &r.rename else {
        return;
    };
    let label = " Rename ";
    let help = "  Enter renames · Esc cancels ";
    let lw = width(label);
    let hw = if area.width > lw + width(help) + 12 {
        width(help)
    } else {
        0
    };
    let field = area.width.saturating_sub(lw + hw);
    let (spans, caret) = input_spans(input, field, theme);
    let mut line = vec![Span::styled(label, theme.accented())];
    line.extend(spans);
    if hw > 0 {
        line.push(Span::styled(help, theme.muted()));
    }
    frame.render_widget(Paragraph::new(Line::from(line)), area);
    if cx.show_focus {
        frame.set_cursor_position(Position::new(area.x + lw + caret, area.y));
    }
    hits.node(area, Ids::input(), HitTarget::Overlay);
}

/// Ritual's lens context line (U2, by analogy with Recast's line): the
/// chip and the attack tabs (state markers, `+` pinned after them, the
/// tab-bar window algorithm). The view strip below, with the attack
/// controls, stays a view-owned row (shell.md L7 "bars the brief does not
/// name stay as built"). While a tab is renamed the strip's field owns the
/// row.
pub(super) fn context_line(r: &Ritual) -> ContextLine<'_> {
    use crate::shell::context_line::Marker;
    let mut line = ContextLine::chip(crate::tools::ToolId::Ritual.title());
    line.owned = r.rename.is_some();
    let items = r
        .tabs
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let marker = match &t.attack {
                AttackState::Running { paused: true, .. } => Some(Marker::Paused),
                AttackState::Running { .. } | AttackState::Starting(_) => Some(Marker::Sending),
                AttackState::Confirming(_) => Some(Marker::Asking),
                AttackState::Ended {
                    end: AttackEnd::Failed(_),
                    ..
                }
                | AttackState::Rejected(_) => Some(Marker::Failed),
                _ => None,
            };
            Item::view(
                format!("{} {}", t.id, ellipsize(&clean(&t.title()), MAX_TAB_TITLE)),
                i == r.active,
                Action::Ritual(RitualCmd::SelectTab(i)),
            )
            .marked(marker)
            .tab(
                Action::Ritual(RitualCmd::TabRename),
                Action::Ritual(RitualCmd::CloseTabAt(i)),
            )
        })
        .collect();
    line.switcher = Some(Switcher {
        items,
        tabs: Some(TabNav {
            prev: Action::Ritual(RitualCmd::TabPrev),
            next: Action::Ritual(RitualCmd::TabNext),
        }),
        plus: Some(Action::Ritual(RitualCmd::TabNew)),
        late: false,
    });
    if let Some(t) = r.tab() {
        let n = t.results.requests() as u64;
        if n > 0 {
            line.count = Some(Count::of(n, "results"));
        }
    }
    line
}

/// `37/300`.
fn counts(done: u64, total: u64) -> String {
    format!("{}/{}", thousands(done), thousands(total))
}

/// The view strip: sub-tabs on the left, attack state and controls right.
/// The attack bar's state text, its look and its buttons (label, command).
pub(super) struct Bar {
    /// `37/300 · paused`, `Starting…`, the estimate.
    pub state: String,
    /// The state drawn in `text` (a running attack) rather than muted.
    pub live: bool,
    /// The buttons, left to right.
    pub buttons: Vec<(&'static str, RitualCmd)>,
}

/// The attack bar of tab `t`.
pub(super) fn attack_bar(t: &Tab) -> Bar {
    match &t.attack {
        AttackState::Starting(_) => Bar {
            state: "Starting…".into(),
            live: false,
            buttons: Vec::new(),
        },
        AttackState::Confirming(_) => Bar {
            state: "Confirm the target".into(),
            live: false,
            buttons: Vec::new(),
        },
        AttackState::Running {
            total,
            progress,
            paused,
            ..
        } => {
            let state = if *paused { " · paused" } else { "" };
            Bar {
                state: format!("{}{state}", counts(progress.done, *total)),
                live: true,
                buttons: vec![
                    (
                        if *paused { "Resume" } else { "Pause" },
                        RitualCmd::PauseResume,
                    ),
                    ("Cancel", RitualCmd::Cancel),
                ],
            }
        }
        other => {
            let state = match other {
                AttackState::Ended { end, progress } => {
                    let what = match end {
                        AttackEnd::Finished => "finished",
                        AttackEnd::Cancelled => "cancelled",
                        AttackEnd::Failed(_) => "failed",
                    };
                    format!("{} {what}", counts(progress.done, progress.total))
                }
                AttackState::Rejected(_) => "not started".into(),
                _ => t.setup.estimate(t.points.len()).label(),
            };
            Bar {
                state,
                live: false,
                buttons: vec![("Start", RitualCmd::Start)],
            }
        }
    }
}

fn render_views(
    r: &Ritual,
    t: &Tab,
    area: Rect,
    frame: &mut Frame,
    hits: &mut Placer,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let tree = hits.nodes.tree();
    frame.render_widget(Block::default().style(theme.base()), area);
    let mut x = area.x;
    for v in RitualView::ALL {
        let id = Ids::view(v);
        let Some(node) = tree.get(id) else {
            continue;
        };
        let label = match &node.value {
            Some(n) => format!(" {} {} ", node.label.text, n.text),
            None => format!(" {} ", node.label.text),
        };
        let w = width(&label).min(area.right().saturating_sub(x));
        if w == 0 {
            break;
        }
        let style = if node.state.contains(NodeState::SELECTED) {
            theme.active_subtab()
        } else {
            theme.muted()
        };
        let rect = Rect::new(x, area.y, w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(ellipsize(&label, w), style)),
            rect,
        );
        hits.node(
            rect,
            id,
            HitTarget::Button(Box::new(Action::Ritual(RitualCmd::Show(v)))),
        );
        x = x.saturating_add(w);
    }
    // Right side: state text, then buttons.
    let chain = r.pane_chain(r.panes().focus());
    let key = |a: RitualCmd| {
        cx.labels
            .primary_compact(&Action::Ritual(a), &chain)
            .map(|k| format!(" {k}"))
            .unwrap_or_default()
    };
    let bar = attack_bar(t);
    let state = tree
        .get(
            Ids::place()
                .child(&NodeKey::slot("attack"))
                .child(&NodeKey::slot("state")),
        )
        .and_then(|n| n.value.as_ref())
        .map_or_else(|| bar.state.clone(), |v| v.text.clone());
    let state_style = if bar.live {
        Style::default().fg(theme.text)
    } else {
        theme.muted()
    };
    let buttons: Vec<(String, RitualCmd, Style)> = bar
        .buttons
        .iter()
        .map(|(label, cmd)| {
            let (glyph, style) = match (cmd, *label) {
                (RitualCmd::Cancel, _) => ("■", Style::default().fg(theme.danger)),
                (RitualCmd::PauseResume, "Pause") => ("⏸", theme.accented()),
                _ => ("▶", theme.accented()),
            };
            (format!("{glyph} {label}{}", key(*cmd)), *cmd, style)
        })
        .collect();
    let texts: Vec<String> = buttons.iter().map(|(l, ..)| format!(" {l} ")).collect();
    let bw: u16 = texts.iter().map(|s| width(s)).sum();
    let room = area.right().saturating_sub(x).saturating_sub(1);
    if bw > room {
        return;
    }
    let mut bx = area.right().saturating_sub(bw);
    let state_room = room.saturating_sub(bw).saturating_sub(1);
    if state_room >= 6 {
        let s = ellipsize(&clean(&state), state_room);
        let sw = width(&s);
        frame.render_widget(
            Paragraph::new(Span::styled(s, state_style)),
            Rect::new(bx.saturating_sub(sw + 1), area.y, sw, 1),
        );
    }
    for ((_, cmd, style), text) in buttons.into_iter().zip(texts) {
        let w = width(&text);
        let rect = Rect::new(bx, area.y, w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(text, style.add_modifier(Modifier::BOLD))),
            rect,
        );
        hits.node(
            rect,
            Ids::bar_button(cmd),
            HitTarget::Button(Box::new(Action::Ritual(cmd))),
        );
        bx = bx.saturating_add(w);
    }
}

/// A [`LineInput`] in `cells` columns, underlined, with the caret column.
fn input_spans(input: &LineInput, cells: u16, theme: &Theme) -> (Vec<Span<'static>>, u16) {
    let base = Style::default()
        .fg(theme.text)
        .bg(theme.surface)
        .add_modifier(Modifier::UNDERLINED);
    let view = input.view(cells);
    let selected = theme.on_selection(base.fg(theme.selection_fg));
    let shown = clean(&view.shown);
    let mut spans = Vec::with_capacity(4);
    match view.selected {
        Some((s, e)) => {
            let take = |a: usize, b: usize| -> String {
                shown.chars().skip(a).take(b.saturating_sub(a)).collect()
            };
            spans.push(Span::styled(take(0, s), base));
            spans.push(Span::styled(take(s, e), selected));
            spans.push(Span::styled(take(e, usize::MAX), base));
        }
        None => spans.push(Span::styled(shown.clone(), base)),
    }
    let pad = cells.saturating_sub(width(&shown));
    spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
    (spans, view.caret)
}

fn render_target(
    r: &Ritual,
    t: &Tab,
    area: Rect,
    frame: &mut Frame,
    hits: &mut Placer,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    frame.render_widget(Block::default().style(theme.base()), area);
    let label = " Target ";
    let lw = width(label);
    let mut spans = vec![Span::styled(label, theme.muted())];
    if let Some(input) = &r.target_edit {
        let help = "  Enter sets · Esc cancels ";
        let hw = if area.width > lw + width(help) + 16 {
            width(help)
        } else {
            0
        };
        let field = area.width.saturating_sub(lw + hw + 1);
        let (fs, caret) = input_spans(input, field, theme);
        spans.extend(fs);
        if hw > 0 {
            spans.push(Span::styled(help, theme.muted()));
        }
        if cx.show_focus {
            frame.set_cursor_position(Position::new(area.x + lw + caret, area.y));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), area);
        return;
    }
    let chain = r.pane_chain(TEMPLATE);
    let action = Action::Ritual(RitualCmd::EditTarget);
    let edit = cx
        .labels
        .compact_preferring(&action, &chain, None)
        .map(|k| format!(" {k} edit "));
    let rest = area.width.saturating_sub(lw);
    let edit = edit.filter(|e| width(e).saturating_add(12) <= rest);
    let ew = edit.as_deref().map_or(0, width);
    let room = rest.saturating_sub(ew);
    match &t.target {
        Some(target) => spans.push(Span::styled(
            fit(&clean(&target_label(target)), room),
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        )),
        None => {
            let text = match cx.labels.primary_full(&action, &chain) {
                Some(k) => format!("not set · {k} or click to set it"),
                None => "not set · click here to set it".to_owned(),
            };
            spans.push(Span::styled(
                ellipsize(&text, room),
                Style::default().fg(theme.warn),
            ));
        }
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
    if let Some(edit) = edit {
        frame.render_widget(
            Paragraph::new(Span::styled(edit, theme.muted())),
            Rect::new(area.right().saturating_sub(ew), area.y, ew, 1),
        );
    }
    hits.node(area, Ids::target(), HitTarget::Button(Box::new(action)));
}

/// `rect` without its content padding (see
/// [`crate::tools::proxy::render::padded`]).
fn padded(rect: Rect, theme: &Theme) -> Rect {
    crate::tools::proxy::render::padded(rect, theme)
}

/// A selectable list line: `▸` and the selection style when selected.
fn list_line(text: Vec<Span<'static>>, selected: bool, theme: &Theme, w: u16) -> Line<'static> {
    let base = if selected {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    let mut spans = vec![Span::styled(if selected { "▸" } else { " " }, base)];
    let mut used = 1u16;
    for s in text {
        let room = w.saturating_sub(used);
        let content = ellipsize(&s.content, room);
        used = used.saturating_add(width(&content));
        let style = if selected { base } else { s.style };
        spans.push(Span::styled(content, style));
    }
    if selected {
        spans.push(Span::styled(
            " ".repeat(usize::from(w.saturating_sub(used))),
            base,
        ));
    }
    Line::from(spans)
}

/// The label of the whole-attack encoding switch (K2).
pub(super) const ENCODE_ALL: &str = "Encode payloads";
/// The label of a point's encoding control (K2).
const ENCODE_POINT: &str = "encode";
/// [`ENCODE_POINT`] where the row has no room for it.
const ENCODE_POINT_SHORT: &str = "enc";

#[allow(clippy::too_many_arguments)]
fn render_points(
    r: &Ritual,
    t: &Tab,
    index: TabId,
    rect: Rect,
    title: &str,
    focused: bool,
    frame: &mut Frame,
    hits: &mut Placer,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let block = pane_block(title, focused, theme);
    let inner = padded(block.inner(rect), theme);
    frame.render_widget(block, rect);
    if inner.height == 0 || inner.width < 6 {
        return;
    }
    let mut y = inner.y;
    let row_rect = |y: u16| Rect::new(inner.x, y, inner.width, 1);
    // Row 0: the attack type.
    let sel = |row: usize| focused && t.point_row == row;
    let line = list_line(
        vec![
            Span::styled("Attack ", theme.muted()),
            Span::styled(
                format!("‹ {} ›", t.setup.attack_type.label()),
                theme.accented(),
            ),
        ],
        sel(0),
        theme,
        inner.width,
    );
    frame.render_widget(Paragraph::new(line), row_rect(y));
    hits.node(
        row_rect(y),
        Ids::point_row(t, 0),
        HitTarget::Row {
            tool: index,
            pane: POINTS,
            row: 0,
        },
    );
    let attack = format!("‹ {} ›", t.setup.attack_type.label());
    let ax = inner.x.saturating_add(1).saturating_add(width("Attack "));
    for (rect, fwd) in step_marks(&attack, ax, y, inner.right()) {
        let cmd = RitualCmd::AttackStep(fwd);
        hits.node(
            rect,
            Ids::point_step(t, 0, fwd),
            HitTarget::Button(Box::new(Action::Ritual(cmd))),
        );
    }
    y += 1;
    if y >= inner.bottom() {
        return;
    }
    // Row 1 (K2): the encoding of every point at once. Where a step
    // could change nothing (no points, only layered points, raw is every
    // point's default) it is a plain muted word without the marks: what
    // is in effect, not a choice (QA-2915).
    let state = encode_all(&t.points);
    let steps = state.fixed_why().is_none();
    let (all, all_style) = if steps {
        (format!("‹ {} ›", state.label()), theme.accented())
    } else {
        (state.label().to_owned(), theme.muted())
    };
    let line = list_line(
        vec![
            Span::styled(format!("{ENCODE_ALL} "), theme.muted()),
            Span::styled(all.clone(), all_style),
        ],
        sel(ROW_ENCODE),
        theme,
        inner.width,
    );
    frame.render_widget(Paragraph::new(line), row_rect(y));
    hits.node(
        row_rect(y),
        Ids::point_row(t, ROW_ENCODE),
        HitTarget::Row {
            tool: index,
            pane: POINTS,
            row: ROW_ENCODE as u64,
        },
    );
    let ex = inner
        .x
        .saturating_add(1)
        .saturating_add(width(ENCODE_ALL) + 1);
    if steps {
        for (rect, fwd) in step_marks(&all, ex, y, inner.right()) {
            let cmd = RitualCmd::EncodeAllStep(fwd);
            hits.node(
                rect,
                Ids::point_step(t, ROW_ENCODE, fwd),
                HitTarget::Button(Box::new(Action::Ritual(cmd))),
            );
        }
    }
    y += 1;
    if y >= inner.bottom() {
        return;
    }
    // Buttons; one that does not fit the row starts the next one.
    let left = inner.x + 1;
    let mut x = left;
    for (label, cmd) in [
        ("Add point", RitualCmd::AddPoint),
        ("Clear points", RitualCmd::ClearPoints),
        ("Auto points", RitualCmd::AutoPoints),
    ] {
        let text = format!("[{label}]");
        if x > left && x.saturating_add(width(&text)) > inner.right() {
            x = left;
            y += 1;
            if y >= inner.bottom() {
                return;
            }
        }
        let w = width(&text).min(inner.right().saturating_sub(x));
        if w == 0 {
            break;
        }
        let b = Rect::new(x, y, w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(ellipsize(&text, w), theme.accented())),
            b,
        );
        hits.node(
            b,
            Ids::point_button(cmd),
            HitTarget::Button(Box::new(Action::Ritual(cmd))),
        );
        x = x.saturating_add(w + 1);
    }
    y += 1;
    let footer = t
        .pos_error
        .as_ref()
        .map(|e| (clean(e), Style::default().fg(theme.danger)))
        .or_else(|| {
            let hint = match t.point_row {
                ROW_ENCODE => state
                    .fixed_hint()
                    .unwrap_or("←/→ or Enter: every point default / none"),
                r if r >= FIRST_POINT => "←/→ or a click on ‹ › sets the encoding · Del removes",
                _ => return None,
            };
            focused.then(|| (hint.to_owned(), theme.muted()))
        });
    let bottom = if footer.is_some() {
        inner.bottom().saturating_sub(1)
    } else {
        inner.bottom()
    };
    let body = Rect::new(inner.x, y, inner.width, bottom.saturating_sub(y));
    if focused {
        hits.note(index, SLOT_ROWS, LayoutNote::Area(body));
    }
    if t.points.is_empty() && body.height > 0 {
        let chain = r.pane_chain(TEMPLATE);
        let lines: Vec<Line> = [
            "No positions yet",
            "Select text in the template",
            "and press {ritual.add_point}",
            "or {ritual.auto_points} marks every parameter",
        ]
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let style = if i == 0 {
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
            } else {
                theme.muted()
            };
            fill_marked(s, &chain, &cx.labels, &cx.values).line(style, theme)
        })
        .collect();
        centered(lines, body, frame);
    } else {
        let page = usize::from(body.height).max(1);
        let sel_point = t.point_row.checked_sub(FIRST_POINT);
        let offset = sel_point.map_or(0, |s| s.saturating_sub(page - 1));
        for (k, p) in t.points.iter().enumerate().skip(offset).take(page) {
            let ry = body.y + u16::try_from(k - offset).unwrap_or(0);
            let (name, place, encoding) = point_parts(p);
            // K2: the point's encoding as a labelled control, `encode
            // ‹ URL (form) ›`; its marks step it on a click. The control
            // never drops: a narrow pane loses the place (`JSON ·`)
            // first, then shortens the label to `enc` (80×24 keeps `enc
            // ‹ … ›`), and only then drops the label (the marks still
            // say it is a choice).
            let control = encoding.map(|e| format!("‹ {e} ›"));
            let number = format!("{} ", k + 1);
            let room = body.width.saturating_sub(2);
            let fits = |place: &str, label: &str| {
                let c = control.as_deref().map_or(0, width);
                width(&number) + width(&name) + 1 + width(place) + width(label) + c <= room
            };
            let label = format!(" · {ENCODE_POINT} ");
            let bare = format!("{ENCODE_POINT} ");
            let short = format!("{ENCODE_POINT_SHORT} ");
            let (place, label) = match &control {
                None => (place, String::new()),
                Some(_) if fits(&place, &label) => (place, label),
                Some(_) if fits("", &bare) => (String::new(), bare),
                Some(_) if fits("", &short) => (String::new(), short),
                Some(_) => (String::new(), String::new()),
            };
            let mut spans = vec![
                Span::styled(number, theme.muted()),
                Span::styled(format!("{name} "), Style::default().fg(theme.text)),
                Span::styled(place, theme.muted()),
            ];
            let lead: u16 = spans.iter().map(|s| width(&s.content)).sum();
            if let Some(c) = &control {
                spans.push(Span::styled(label.clone(), theme.muted()));
                spans.push(Span::styled(c.clone(), theme.accented()));
            }
            let line = list_line(spans, sel(k + FIRST_POINT), theme, body.width);
            frame.render_widget(Paragraph::new(line), row_rect(ry));
            hits.node(
                row_rect(ry),
                Ids::point_row(t, k + FIRST_POINT),
                HitTarget::Row {
                    tool: index,
                    pane: POINTS,
                    row: (k + FIRST_POINT) as u64,
                },
            );
            if let Some(c) = &control {
                let cx_ = inner
                    .x
                    .saturating_add(1)
                    .saturating_add(lead)
                    .saturating_add(width(&label));
                for (rect, fwd) in step_marks(c, cx_, ry, inner.right()) {
                    let cmd = RitualCmd::EncodingStep(k, fwd);
                    hits.node(
                        rect,
                        Ids::point_step(t, k + FIRST_POINT, fwd),
                        HitTarget::Button(Box::new(Action::Ritual(cmd))),
                    );
                }
            }
        }
    }
    if let Some((text, style)) = footer {
        frame.render_widget(
            Paragraph::new(Span::styled(fit(&text, inner.width), style)),
            row_rect(inner.bottom().saturating_sub(1)),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_form(
    r: &Ritual,
    t: &Tab,
    index: TabId,
    rect: Rect,
    title: &str,
    focused: bool,
    frame: &mut Frame,
    hits: &mut Placer,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let block = pane_block(title, focused, theme);
    let inner = padded(block.inner(rect), theme);
    frame.render_widget(block, rect);
    if inner.height == 0 || inner.width < 10 {
        return;
    }
    let rows: Vec<Row> = t.rows();
    let fi = usize::from(t.view == RitualView::Options);
    let Some(state) = t.forms.get(fi) else {
        return;
    };
    hits.note(index, SLOT_ROWS, LayoutNote::Area(inner));
    let label_w = LABEL_CELLS.min(inner.width / 3);
    let page = usize::from(inner.height);
    // The selection is kept visible by the tool; clamp defensively.
    let offset = state.offset.min(rows.len().saturating_sub(1));
    let typing = r.target_edit.is_some() || r.rename.is_some();
    for (k, row) in rows.iter().enumerate().skip(offset).take(page) {
        let y = inner.y + u16::try_from(k - offset).unwrap_or(0);
        let rr = Rect::new(inner.x, y, inner.width, 1);
        let selected = focused && state.selected == k && row.selectable();
        let editing = state
            .edit
            .as_ref()
            .filter(|(f, _)| selected && *f == row.field);
        if row.look == Look::Header {
            let line = Line::styled(
                fit(&row.label, inner.width),
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            );
            frame.render_widget(Paragraph::new(line), rr);
            continue;
        }
        if row.field == Field::Note {
            let style = match row.look {
                Look::Danger => Style::default().fg(theme.danger),
                Look::Warn => Style::default().fg(theme.warn),
                Look::Normal => Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                _ => theme.muted(),
            };
            let text = format!(" {}", " ".repeat(usize::from(label_w)));
            let room = inner.width.saturating_sub(label_w + 1);
            let value = if row.look == Look::Keys {
                // A static template: fill the live key labels.
                let chain = r.pane_chain(FORM);
                let filled = fill_marked(&row.value, &chain, &cx.labels, &cx.values);
                if width(&filled.text) <= room {
                    filled.line(style, theme).spans
                } else {
                    vec![Span::styled(fit(&filled.text, room), style)]
                }
            } else {
                vec![Span::styled(fit(&row.value, room), style)]
            };
            let mut spans = vec![Span::raw(text)];
            spans.extend(value);
            let line = Line::from(spans);
            frame.render_widget(Paragraph::new(line), rr);
            continue;
        }
        hits.node(
            rr,
            Ids::form_row(t.view, row.field, k),
            HitTarget::Row {
                tool: index,
                pane: FORM,
                row: k as u64,
            },
        );
        let label = pad(&clean(&row.label), label_w, false);
        if let Some((_, input)) = editing {
            let vx = inner.x + 1 + label_w;
            let field_w = inner.right().saturating_sub(vx);
            let (spans, caret) = input_spans(input, field_w, theme);
            let mut line = vec![Span::styled(format!("▸{label}"), theme.selected())];
            line.extend(spans);
            // QA-TX9-T2: an empty `+ Add rule` value names what it asks
            // for (`Recipe (library name)`), muted after the caret.
            if row.field == Field::RuleAdd && input.text().is_empty() {
                if let Some(prompt) = super::setup::RuleKind::ALL
                    .iter()
                    .find(|k| row.value == format!("+ ‹ {} ›", k.label()))
                    .and_then(|k| k.prompt())
                {
                    line.push(Span::styled(format!(" {prompt}"), theme.muted()));
                }
            }
            frame.render_widget(Paragraph::new(Line::from(line)), rr);
            if cx.show_focus && !typing {
                frame.set_cursor_position(Position::new(vx + caret, y));
            }
            continue;
        }
        let value_style = match row.look {
            Look::Danger => Style::default().fg(theme.danger),
            Look::Warn => Style::default().fg(theme.warn),
            Look::Muted => theme.muted(),
            _ if matches!(
                row.field,
                Field::ItemAdd
                    | Field::RuleAdd
                    | Field::MatchAdd
                    | Field::ExtractAdd
                    | Field::ItemsClear
            ) =>
            {
                theme.accented()
            }
            _ => Style::default().fg(theme.text),
        };
        let line = list_line(
            vec![
                Span::styled(label, theme.muted()),
                Span::styled(row.value.clone(), value_style),
            ],
            selected,
            theme,
            inner.width,
        );
        frame.render_widget(Paragraph::new(line), rr);
        // UX-02-01: a value row's `‹` / `›` step back and forward (wrap).
        let vx = inner.x.saturating_add(1).saturating_add(label_w);
        for (rect, fwd) in step_marks(&row.value, vx, y, inner.right()) {
            let cmd = RitualCmd::FormStep(k, fwd);
            hits.node(
                rect,
                Ids::form_step(t.view, row.field, k, fwd),
                HitTarget::Button(Box::new(Action::Ritual(cmd))),
            );
        }
    }
    // A3: the form's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        inner,
        (index, FORM),
        rows.len() as u64,
        offset as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// The cells of a `‹ value ›` choice's two arrows, drawn from `x` on row
/// `y` (clipped at `right`): `(rect, forward)` for each (UX-02-01).
fn step_marks(value: &str, x: u16, y: u16, right: u16) -> Vec<(Rect, bool)> {
    let mut out = Vec::new();
    let (Some(open), Some(close)) = (value.find('‹'), value.rfind('›')) else {
        return out;
    };
    if close <= open {
        return out;
    }
    for (at, fwd) in [(open, false), (close, true)] {
        let cx = x.saturating_add(width(value.get(..at).unwrap_or_default()));
        if cx < right {
            out.push((Rect::new(cx, y, 1, 1), fwd));
        }
    }
    out
}

/// A results column: what it shows and its width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Col {
    Index,
    Payload,
    Status,
    Length,
    Words,
    Lines,
    Diff,
    Signal,
    Time,
    Error,
    Grep(usize),
    Extract,
    Interactions,
}

impl Col {
    pub(super) fn sort(self) -> ResultColumn {
        match self {
            Col::Index => ResultColumn::Index,
            Col::Payload => ResultColumn::Payload,
            Col::Status => ResultColumn::Status,
            Col::Length => ResultColumn::Length,
            Col::Words => ResultColumn::Words,
            Col::Lines => ResultColumn::Lines,
            Col::Diff => ResultColumn::Diff,
            Col::Signal => ResultColumn::Signal,
            Col::Time => ResultColumn::Time,
            Col::Error => ResultColumn::Error,
            Col::Grep(_) => ResultColumn::Matched,
            Col::Extract => ResultColumn::Extract,
            Col::Interactions => ResultColumn::Interactions,
        }
    }

    fn right(self) -> bool {
        matches!(
            self,
            Col::Index | Col::Length | Col::Time | Col::Words | Col::Lines
        )
    }

    /// Left-to-right place in the table (columns are fitted by priority,
    /// then drawn in this order).
    fn place(self) -> usize {
        match self {
            Col::Index => 0,
            Col::Payload => 1,
            Col::Status => 2,
            Col::Length => 3,
            Col::Words => 4,
            Col::Lines => 5,
            Col::Diff => 6,
            Col::Signal => 7,
            Col::Interactions => 8,
            Col::Time => 9,
            Col::Grep(g) => 10 + g,
            Col::Error => 10_000,
            Col::Extract => 10_001,
        }
    }
}

/// Cells before the first column: the selection / outlier marker and the
/// Scry mark (`▸`/`▌`, then `A`/`B`).
const LEAD: u16 = 2;

/// Grep header labels (the pattern, cut).
pub(super) fn grep_headers(t: &Tab) -> Vec<String> {
    t.setup
        .grep_match
        .iter()
        .map(|m| fit(&clean(&m.pattern), 10))
        .collect()
}

/// Column widths for `w` cells: required columns first, optional ones
/// while they fit (in priority order: Time, W, L, grep, Error, Extract, so
/// a narrow table drops Extract first), the payload takes the rest; then
/// drawn in [`Col::place`] order. Required: `#`, Payload, Status, Length,
/// `Δ` and `◆` (and Interactions in an Oracle attack). Everything hidden
/// stays sortable and filterable, and the Response pane's title carries
/// the row's W / L / `Δ` / reflection / outlier detail (QC3).
pub(super) fn columns(t: &Tab, w: u16) -> Vec<(Col, u16)> {
    let digits = t.results.total().max(1).to_string().len();
    // Room for the sort arrow after `#`.
    let idx = u16::try_from(digits).unwrap_or(5).max(2);
    let mut cols: Vec<(Col, u16)> = vec![
        (Col::Index, idx),
        // `Status▼`: room for the sort arrow (QA-2421).
        (Col::Status, 7),
        (Col::Length, 7),
        (Col::Diff, 2),
        (Col::Signal, 2),
    ];
    // K6: an attack with Oracle payloads always shows its hits.
    if t.results.oracle() {
        cols.push((Col::Interactions, INTERACTIONS_W));
    }
    let used = |c: &[(Col, u16)]| -> u16 {
        c.iter().map(|(_, w)| *w).sum::<u16>() + u16::try_from(c.len()).unwrap_or(0)
    };
    let min_payload = 10;
    let mut optional: Vec<(Col, u16)> = vec![(Col::Time, 6), (Col::Words, 6), (Col::Lines, 5)];
    for (i, h) in grep_headers(t).iter().enumerate() {
        optional.push((Col::Grep(i), width(h).max(3)));
    }
    optional.push((Col::Error, 14));
    if !t.setup.grep_extract.is_empty() {
        optional.push((Col::Extract, 16));
    }
    for c in optional {
        let mut next = cols.clone();
        next.push(c);
        if used(&next) + min_payload <= w {
            cols = next;
        }
    }
    let mut payload = w.saturating_sub(used(&cols)).max(1);
    // A wide table gives errors room to say what went wrong.
    if payload > 48 {
        if let Some(e) = cols.iter_mut().find(|(c, _)| *c == Col::Error) {
            let give = (payload - 48).min(16);
            e.1 += give;
            payload -= give;
        }
    }
    // Payload goes second; extract (if any) takes up to half the slack.
    let (payload, extra) = match cols.iter().position(|(c, _)| *c == Col::Extract) {
        Some(_) if payload > 30 => {
            let give = (payload - 20).min(24);
            (payload - give, give)
        }
        _ => (payload, 0),
    };
    if let Some(e) = cols.iter_mut().find(|(c, _)| *c == Col::Extract) {
        e.1 += extra;
    }
    cols.push((Col::Payload, payload));
    cols.sort_by_key(|(c, _)| c.place());
    cols
}

/// Width of the Interactions column (`Interactions▼`, `12 DNS HTTP SMTP`;
/// `ritual.md` §8.1, K6 review request 4).
pub(super) const INTERACTIONS_W: u16 = 16;

fn status_style(s: Option<u16>, theme: &Theme) -> Style {
    let fg = match s {
        Some(200..=299) => theme.ok,
        Some(300..=399) => theme.info,
        Some(400..=499) => theme.warn,
        Some(500..=599) | None => theme.danger,
        Some(_) => theme.text_muted,
    };
    Style::default().fg(fg)
}

fn time_text(ms: Option<u64>) -> String {
    match ms {
        None => String::new(),
        Some(ms) if ms < 10_000 => format!("{ms}ms"),
        Some(ms) => format!("{}s", ms / 1000),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_results(
    r: &Ritual,
    t: &Tab,
    index: TabId,
    rect: Rect,
    title: &str,
    focused: bool,
    frame: &mut Frame,
    hits: &mut Placer,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let res = &t.results;
    let mut block = pane_block(title, focused, theme);
    // QC3 review U10: what the `Δ` glyphs mean, muted on the bottom border
    // from 100 columns (at 80 the Response title names the selected row's).
    let plain = theme.glyphs == Glyphs::Plain;
    if rect.width >= DIFF_LEGEND_COLS && res.baseline_row().is_some() {
        block = block.title_bottom(Line::from(Span::styled(
            format!(" {} ", diff_legend(plain)),
            Style::default().fg(theme.text_muted),
        )));
    }
    let inner = padded(block.inner(rect), theme);
    frame.render_widget(block, rect);
    if inner.height < 2 || inner.width < 20 {
        return;
    }
    let bar = Rect { height: 1, ..inner };
    render_progress(t, bar, frame, hits, cx);
    if inner.height < 3 {
        return;
    }
    let header = Rect {
        y: inner.y + 1,
        height: 1,
        ..inner
    };
    let body = Rect {
        y: inner.y + 2,
        height: inner.height - 2,
        ..inner
    };
    hits.note(index, SLOT_ROWS, LayoutNote::Area(body));
    let cols = columns(t, inner.width.saturating_sub(LEAD));
    render_header(t, &cols, header, frame, hits, theme);
    if res.shown() == 0 {
        let chain = r.pane_chain(TABLE);
        let lines: Vec<Line> = if res.total() > 0 {
            vec![
                Line::styled(
                    "No matching results",
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                ),
                fill_marked(
                    &format!(
                        "{} hidden · {{ritual.filter.clear}} clears filters",
                        thousands(res.total() as u64)
                    ),
                    &chain,
                    &cx.labels,
                    &cx.values,
                )
                .line(theme.muted(), theme),
            ]
        } else {
            let (head, rest) = match &t.attack {
                AttackState::Rejected(why) => ("Not started".to_owned(), clean(why)),
                AttackState::Running { .. } | AttackState::Starting(_) => {
                    ("Waiting for the first response".to_owned(), String::new())
                }
                AttackState::Confirming(_) => {
                    ("Confirm the target to start".to_owned(), String::new())
                }
                _ => (
                    "No results yet".to_owned(),
                    "{ritual.start} starts the attack".to_owned(),
                ),
            };
            vec![
                Line::styled(
                    head,
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                ),
                fill_marked(&rest, &chain, &cx.labels, &cx.values).line(theme.muted(), theme),
            ]
        };
        centered(lines, body, frame);
        return;
    }
    let page = usize::from(body.height);
    for k in 0..page {
        let pos = res.offset() + k;
        let Some(row) = res.row(pos) else {
            break;
        };
        let rr = Rect::new(
            body.x,
            body.y + u16::try_from(k).unwrap_or(0),
            body.width,
            1,
        );
        hits.node(
            rr,
            Ids::result(row),
            HitTarget::Row {
                tool: index,
                pane: TABLE,
                row: pos as u64,
            },
        );
        let selected = res.selected() == Some(pos);
        // QC3: an outlier row is bold with a `▌` before it (never colour
        // alone); the selection's `▸` takes the cell, the bold stays.
        let odd = res.outlier_at(pos);
        let mut base = if selected {
            theme.selected()
        } else {
            Style::default().fg(theme.text)
        };
        if !odd.is_empty() {
            base = base.add_modifier(Modifier::BOLD);
        }
        let tint = |c| theme.tint(base, c, selected);
        let lead = match (selected, odd.is_empty()) {
            (true, _) => "▸",
            (false, false) => qc3_glyph("▌", plain),
            (false, true) => " ",
        };
        let lead_style = if selected || odd.is_empty() {
            tint(theme.accent).add_modifier(Modifier::BOLD)
        } else {
            tint(theme.warn).add_modifier(Modifier::BOLD)
        };
        // A selected outlier keeps its `▌` beside the `▸` (U10), unless an
        // A / B mark takes the cell.
        let mark = match (res.mark_at(pos), selected && !odd.is_empty()) {
            (Some(s), _) => s.label(),
            (None, true) => qc3_glyph("▌", plain),
            (None, false) => " ",
        };
        let mut spans = vec![
            Span::styled(lead, lead_style),
            Span::styled(
                mark,
                if res.mark_at(pos).is_none() && !odd.is_empty() {
                    tint(theme.warn).add_modifier(Modifier::BOLD)
                } else {
                    tint(theme.key).add_modifier(Modifier::BOLD)
                },
            ),
        ];
        let mut x = rr.x + LEAD;
        for (i, (c, w)) in cols.iter().enumerate() {
            if i > 0 {
                spans.push(Span::styled(" ", base));
                x = x.saturating_add(1);
            }
            let cell_x = x;
            x = x.saturating_add(*w);
            let text = cell_text(t, row, pos, *c, *w, plain);
            let style = match c {
                Col::Index | Col::Words | Col::Lines | Col::Time => tint(theme.text_muted),
                Col::Payload if row.baseline => tint(theme.text_muted),
                Col::Status => match status_style(row.status, theme).fg {
                    Some(fg) => tint(fg),
                    None => base,
                },
                Col::Diff => diff_cell(row, theme, &tint).1,
                Col::Signal => {
                    if res.canary_at(pos) {
                        tint(theme.accent).add_modifier(Modifier::BOLD)
                    } else {
                        tint(theme.warn).add_modifier(Modifier::BOLD)
                    }
                }
                Col::Error => tint(theme.danger),
                Col::Grep(_) => tint(theme.ok).add_modifier(Modifier::BOLD),
                Col::Interactions => {
                    if !res.hits_at(pos).is_empty() {
                        // A click on the count opens them in Oracle.
                        let cell = Rect::new(cell_x, rr.y, *w, 1).intersection(rr);
                        hits.node(
                            cell,
                            Ids::interactions(row),
                            HitTarget::Button(Box::new(Action::Ritual(
                                RitualCmd::ShowInteractionsAt(pos),
                            ))),
                        );
                    }
                    tint(theme.accent).add_modifier(Modifier::BOLD)
                }
                Col::Payload | Col::Length | Col::Extract => base,
            };
            spans.push(Span::styled(pad(&text, *w, c.right()), style));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), rr);
    }
    // A3: the table's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        body,
        (index, TABLE),
        res.shown() as u64,
        res.offset() as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// The text of results column `c` for `row` at shown position `pos`, in
/// `w` cells where the column fits its text (the payloads).
pub(super) fn cell_text(
    t: &Tab,
    row: &hexe_core::ritual::AttackResult,
    pos: usize,
    c: Col,
    w: u16,
    plain: bool,
) -> String {
    let res = &t.results;
    match c {
        // 1-based (where #0 is the unmodified base request).
        Col::Index => {
            if row.baseline {
                "0".to_owned()
            } else {
                row.index.saturating_add(1).to_string()
            }
        }
        Col::Payload if row.baseline => "baseline".to_owned(),
        Col::Payload if res.oracle() => payloads_tail_text(row, w),
        Col::Payload => payloads_text(row, usize::from(w) + 1),
        Col::Status => row.status.map_or_else(|| "—".to_owned(), |s| s.to_string()),
        Col::Length => row.length.map_or_else(String::new, |n| n.to_string()),
        Col::Words => words(row).map_or_else(String::new, |n| n.to_string()),
        Col::Lines => lines(row).map_or_else(String::new, |n| n.to_string()),
        Col::Diff => row
            .diff
            .map(|d| qc3_glyph(d.class.glyph(), plain).to_owned())
            .unwrap_or_default(),
        Col::Signal => format!(
            "{}{}",
            if res.canary_at(pos) {
                qc3_glyph("◆", plain)
            } else {
                " "
            },
            if row.reflected.any() { "r" } else { " " }
        ),
        Col::Time => time_text(row.time_ms),
        Col::Error => match (&row.error, row.timed_out) {
            (_, true) => "timed out".to_owned(),
            (Some(e), _) => clean(e.lines().next().unwrap_or_default()),
            (None, _) => String::new(),
        },
        Col::Grep(g) => {
            if row.matched_grep.get(g).copied().unwrap_or(false) {
                "✓".to_owned()
            } else {
                String::new()
            }
        }
        Col::Extract => row
            .extracted
            .iter()
            .map(|e| clean(&e.chars().take(256).collect::<String>()))
            .collect::<Vec<_>>()
            .join(" | "),
        Col::Interactions => res.hits_at(pos).label(),
    }
}

/// The `Δ` cell: the class glyph (`·` baseline, `=` `~` `≠`, `?` no
/// baseline response; blank without a baseline). `≠` is bold `warn`, so
/// the glyph carries the meaning with or without colour.
fn diff_cell(
    row: &hexe_core::ritual::AttackResult,
    theme: &Theme,
    tint: &dyn Fn(ratatui::style::Color) -> Style,
) -> (String, Style) {
    use hexe_core::ritual::metrics::DiffClass;
    let Some(d) = row.diff else {
        return (String::new(), tint(theme.text_muted));
    };
    let style = match d.class {
        DiffClass::Differs => tint(theme.warn).add_modifier(Modifier::BOLD),
        DiffClass::Slight => tint(theme.text),
        _ => tint(theme.text_muted),
    };
    let plain = theme.glyphs == Glyphs::Plain;
    (qc3_glyph(d.class.glyph(), plain).to_owned(), style)
}

/// Narrowest Results pane that carries the `Δ` legend on its border.
const DIFF_LEGEND_COLS: u16 = 100;

/// `= same · ~ close · ≠ differs · ? no baseline` (`#` for `≠` in plain
/// glyphs).
pub(super) fn diff_legend(plain: bool) -> String {
    format!(
        "Δ: = same · ~ close · {} differs · ? no baseline",
        qc3_glyph("≠", plain)
    )
    .replace('Δ', qc3_glyph("Δ", plain))
}

/// The word for a `Δ` class in the Response title (`differs`).
fn diff_word(class: hexe_core::ritual::metrics::DiffClass) -> &'static str {
    use hexe_core::ritual::metrics::DiffClass;
    match class {
        DiffClass::Same => "same",
        DiffClass::Slight => "close",
        DiffClass::Differs => "differs",
        DiffClass::Unknown => "no baseline",
        DiffClass::Baseline => "baseline",
    }
}

/// QC3's glyphs in `[ui] glyphs = "plain"`: `▌` → `!`, `◆` → `*`, `≠` →
/// `#`, `·` → `.`, `Δ` → `D` (each still one cell).
fn qc3_glyph(g: &'static str, plain: bool) -> &'static str {
    if !plain {
        return g;
    }
    match g {
        "▌" => "!",
        "◆" => "*",
        "≠" => "#",
        "·" => ".",
        "Δ" => "D",
        other => other,
    }
}

/// The selected row's detail for the Response pane's title (QC3): what
/// narrow tables hide. `Response · 312 W · 14 L · Δ ~ 96% · reflected ·
/// ◆ canary · outlier: time`.
pub(super) fn response_detail(t: &Tab, plain: bool) -> String {
    use hexe_core::ritual::metrics::DiffClass;
    let res = &t.results;
    let Some(row) = res.selected_row() else {
        return "Response".to_owned();
    };
    let mut out = "Response".to_owned();
    // `Δ` first, its glyph named (U10: the legend at 80 columns).
    if let Some(d) = row.diff.filter(|d| d.class != DiffClass::Baseline) {
        out.push_str(&format!(
            " · {} {} {}",
            qc3_glyph("Δ", plain),
            qc3_glyph(d.class.glyph(), plain),
            diff_word(d.class)
        ));
        if let Some(s) = d.similarity {
            out.push_str(&format!(" {}%", s / 10));
        }
    }
    if let Some(m) = row.metrics {
        out.push_str(&format!(" · {} W · {} L", m.words, m.lines));
    }
    if row.reflected.any() {
        out.push_str(" · reflected");
    }
    let pos = res.selected().unwrap_or(usize::MAX);
    if res.canary_at(pos) {
        out.push_str(&format!(" · {} canary", qc3_glyph("◆", plain)));
    }
    let odd = res.outlier_at(pos);
    if !odd.is_empty() {
        out.push_str(&format!(" · outlier: {}", odd.label()));
    }
    // The Error column is the first to go at 80 columns.
    if row.timed_out {
        out.push_str(" · timed out");
    } else if let Some(e) = &row.error {
        out.push_str(&format!(
            " · ✗ {}",
            clean(e.lines().next().unwrap_or_default())
        ));
    }
    out
}

fn render_header(
    t: &Tab,
    cols: &[(Col, u16)],
    header: Rect,
    frame: &mut Frame,
    hits: &mut Placer,
    theme: &Theme,
) {
    let (sorted, dir) = t.results.sort();
    let style = Style::default()
        .fg(theme.text_muted)
        .add_modifier(Modifier::BOLD);
    let greps = grep_headers(t);
    let mut x = header.x + LEAD;
    let mut spans = vec![Span::raw(" ".repeat(usize::from(LEAD)))];
    for (i, (c, w)) in cols.iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw(" "));
            x += 1;
        }
        let name = match c {
            Col::Grep(g) => greps.get(*g).cloned().unwrap_or_default(),
            other => qc3_glyph(other.sort().header(), theme.glyphs == Glyphs::Plain).to_owned(),
        };
        let arrow = if c.sort() == sorted && !matches!(c, Col::Grep(g) if *g > 0) {
            match dir {
                SortDir::Asc => "▲",
                SortDir::Desc => "▼",
            }
        } else {
            ""
        };
        let cell_style = if c.sort() == sorted {
            style.fg(theme.text)
        } else {
            style
        };
        spans.push(Span::styled(
            pad(&format!("{name}{arrow}"), *w, c.right()),
            cell_style,
        ));
        hits.node(
            Rect::new(x, header.y, *w, 1),
            Ids::heading(*c),
            HitTarget::Button(Box::new(Action::Ritual(RitualCmd::SortBy(c.sort())))),
        );
        x += w;
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), header);
}

/// The progress line's parts: requests done of total, the state word and
/// the text after the bar.
pub(super) struct Progress {
    pub done: u64,
    pub total: u64,
    pub state: &'static str,
    pub text: String,
}

/// The Results progress line of tab `t`.
pub(super) fn progress(t: &Tab) -> Progress {
    let res = &t.results;
    let (done, total, state) = match &t.attack {
        AttackState::Running {
            total,
            progress,
            paused,
            ..
        } => (
            progress.done,
            *total,
            if *paused { "paused" } else { "running" },
        ),
        AttackState::Ended { end, progress } => (
            progress.done,
            progress.total,
            match end {
                AttackEnd::Finished => "finished",
                AttackEnd::Cancelled => "cancelled",
                AttackEnd::Failed(_) => "failed",
            },
        ),
        AttackState::Starting(_) => (0, 0, "starting"),
        AttackState::Confirming(_) => (0, 0, "waiting"),
        _ => (0, 0, "idle"),
    };
    let errors = match &t.attack {
        AttackState::Running { progress, .. } | AttackState::Ended { progress, .. } => {
            progress.errors
        }
        _ => 0,
    };
    // F-KC-15 (ux-loop iter 2): an idle tab that still shows old rows (a
    // declined start keeps them) says so instead of `0/0 · idle`.
    let kept = res.requests();
    let mut text = if matches!(t.attack, AttackState::Idle) && kept > 0 {
        let n = kept as u64;
        format!(
            " not started · {} result{} kept",
            thousands(n),
            if n == 1 { "" } else { "s" }
        )
    } else {
        format!(" {} · {state}", counts(done, total))
    };
    if errors > 0 {
        text.push_str(&format!(" · {} err", thousands(errors)));
    }
    if res.skipped() > 0 {
        text.push_str(&format!(" · {} skipped", thousands(res.skipped())));
    }
    if res.unkept() > 0 {
        text.push_str(&format!(" · {} not kept", thousands(res.unkept())));
    }
    match res.outlier_count() {
        0 => {}
        1 => text.push_str(" · 1 outlier"),
        n => text.push_str(&format!(" · {} outliers", thousands(n as u64))),
    }
    Progress {
        done,
        total,
        state,
        text,
    }
}

/// The filter chips tab `t` offers (`None`: clear), before the width
/// drops any.
pub(super) fn chips(t: &Tab) -> Vec<(Option<ResultFilter>, &'static str)> {
    let res = &t.results;
    let mut chips: Vec<(Option<ResultFilter>, &str)> = ResultFilter::CHIPS
        .iter()
        .filter(|f| **f != ResultFilter::Interactions || res.oracle())
        .map(|f| (Some(*f), f.label()))
        .collect();
    if res.filtered() {
        chips.push((None, "clear"));
    }
    chips
}

/// Progress bar and counts left, filter chips right.
fn render_progress(t: &Tab, bar: Rect, frame: &mut Frame, hits: &mut Placer, cx: &RenderCx) {
    let theme = cx.theme;
    let res = &t.results;
    let p = progress(t);
    let (done, total, state) = (p.done, p.total, p.state);
    // The text is the progress node's (the frame's tree), as drawn.
    let text = hits
        .nodes
        .get(Ids::pane(RitualView::Results, TABLE).child(&NodeKey::slot("progress")))
        .and_then(|n| n.value.as_ref())
        .map_or(p.text.clone(), |v| format!(" {}", v.text));
    let filled = if total == 0 {
        0
    } else {
        u16::try_from(u128::from(done) * u128::from(BAR_CELLS) / u128::from(total))
            .unwrap_or(BAR_CELLS)
            .min(BAR_CELLS)
    };
    // Chips (right-aligned) leave the progress text its room first (QC3:
    // `· N outliers` stays readable at 80 columns), then drop from the end.
    let mut chips = chips(t);
    let chips_w =
        |c: &[(Option<ResultFilter>, &str)]| -> u16 { c.iter().map(|(_, l)| width(l) + 1).sum() };
    let reserve = (width(&text) + 1 + BAR_CELLS).min(bar.width / 2).max(24);
    while !chips.is_empty() && chips_w(&chips) + reserve > bar.width {
        // Drop from the end of the status group, never `clear`.
        let drop = chips.iter().rposition(|(f, _)| f.is_some());
        match drop {
            Some(i) => {
                chips.remove(i);
            }
            None => break,
        }
    }
    let cw = chips_w(&chips).min(bar.width);
    let mut x = bar.right().saturating_sub(cw);
    for (f, label) in &chips {
        x += 1;
        let w = width(label);
        let r = Rect::new(x, bar.y, w.min(bar.right().saturating_sub(x)), 1);
        let (style, action) = match f {
            Some(f) => (
                if res.is_on(*f) {
                    Style::default()
                        .fg(theme.key)
                        .add_modifier(Modifier::BOLD | Modifier::REVERSED)
                } else {
                    theme.muted()
                },
                RitualCmd::Filter(*f),
            ),
            None => (
                Style::default().fg(theme.key).add_modifier(Modifier::BOLD),
                RitualCmd::FilterClear,
            ),
        };
        frame.render_widget(Paragraph::new(Span::styled(*label, style)), r);
        hits.node(
            r,
            Ids::chip(*f),
            HitTarget::Button(Box::new(Action::Ritual(action))),
        );
        x += w;
    }
    let room = bar.width.saturating_sub(cw).saturating_sub(1);
    let mut spans = Vec::new();
    // The bar only where the counts fit beside it.
    if room > BAR_CELLS + 12 && room >= width(&text) + BAR_CELLS {
        spans.push(Span::styled(
            "█".repeat(usize::from(filled)),
            Style::default().fg(theme.accent),
        ));
        spans.push(Span::styled(
            "░".repeat(usize::from(BAR_CELLS - filled)),
            Style::default().fg(theme.border),
        ));
    }
    let used: u16 = spans.iter().map(|s| width(&s.content)).sum();
    let style = match state {
        "failed" => Style::default().fg(theme.danger),
        "paused" => Style::default().fg(theme.warn),
        _ => Style::default().fg(theme.text),
    };
    spans.push(Span::styled(
        ellipsize(&text, room.saturating_sub(used)),
        style,
    ));
    frame.render_widget(
        Paragraph::new(Line::from(spans)),
        Rect { width: room, ..bar },
    );
}

/// Centred, word-wrapped lines.
fn centered(lines: Vec<Line>, inner: Rect, frame: &mut Frame) {
    let rows = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    let top = inner.height.saturating_sub(rows) / 2;
    let body = Rect {
        y: inner.y.saturating_add(top),
        height: inner.height.saturating_sub(top),
        ..inner
    };
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        body,
    );
}
