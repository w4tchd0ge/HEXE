//! Drawing Ritual (`docs/ux/ritual.md` §4–§8): the context line, the
//! outline block where the left bar does not carry it ([`super::page`]),
//! then the setup's template and form, or the run's table and messages.
//! Pure: reads state, writes the frame and hit regions,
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

use super::actions::{ResultColumn, ResultFilter, RitualCmd, RitualView, Section};
use super::form::{Field, Look, Row};
use super::results::{lines, payloads_tail_text, payloads_text, words, Pick, SortDir};
use super::setup::thousands;
use super::tree::{Ids, Windows};
use super::{
    page, AttackState, Ritual, Tab, FORM, REQUEST, RESPONSE, SLOT_ONE, SLOT_REQUEST, SLOT_RESPONSE,
    SLOT_ROWS, SLOT_TEMPLATE, TABLE, TEMPLATE,
};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::shell::context_line::{
    ContextLine, Count, Item, Switcher, TabNav, TargetSlot, MENU_MARK,
};
use crate::shell::glyphs::Glyphs;
use crate::theme::Theme;
use crate::tools::lens_tree::{Nodes, Placer};
use crate::tools::proxy::columns::{clean, fit, pad};
use crate::tools::recast::input::{compact_target, LineInput};
use crate::tools::tab::TabId;
use crate::tools::{
    border, fill_marked, pane_block, pane_block_marked, RenderCx, ToolView, RULE_END_INSET,
};
use crate::ui::roles::message;
use crate::ui::{ellipsize, width};
use hexe_core::ritual::shapes::{Outcome, ShapeKind};
use hexe_core::tree::{NodeSpec, Role, TreeText};

/// Longest tab title in the strip (cells).
const MAX_TAB_TITLE: u16 = 24;
/// Label column of the forms.
const LABEL_CELLS: u16 = 14;
/// Narrowest run body with the response in a column of its own.
const WIDE: u16 = 110;
/// Narrowest view with the outline over it that shows two setup panes.
const TWO_PANES: u16 = 100;
/// Fewest rows of the outline block over the panes (its rule included).
const BLOCK_MIN: u16 = 4;

/// The areas a frame splits into.
struct Areas {
    strip: Rect,
    /// The outline over the panes, where the left bar does not carry it.
    block: Option<Rect>,
    /// The shown pane set's rectangles; a pane not shown has an empty one.
    panes: Vec<Rect>,
    /// PL: the area the shown view's resizable splits are laid out over
    /// (the gutters' layout area), and those gutters.
    split: Option<(Rect, Vec<(usize, Rect)>)>,
    /// One results viewer is shown at a time.
    one: bool,
}

/// `on_rail`: the outline is on the left bar.
fn areas(r: &Ritual, area: Rect, geo: crate::shell::Geometry, on_rail: bool) -> Areas {
    let [strip, body] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    let setup = |at: Rect| {
        let p = r.positions_panes();
        (p.rects_in(at, geo), Some((at, p.gutters_in(at, geo))))
    };
    let Some(t) = r.tab() else {
        let (panes, split) = setup(body);
        return Areas {
            strip,
            block: None,
            panes,
            split,
            one: false,
        };
    };
    let (block, body) = if on_rail {
        (None, body)
    } else {
        let rows = u16::try_from(page::lines(t, true).len() + 1).unwrap_or(u16::MAX);
        let h = rows.min((area.height / 3).max(BLOCK_MIN)).min(body.height);
        let [top, rest] =
            Layout::vertical([Constraint::Length(h), Constraint::Fill(1)]).areas(body);
        (Some(top), rest)
    };
    let mut one = false;
    let (panes, split) = if t.view == RitualView::Results {
        let (rects, gutters) = results_layout(r, body, geo);
        one = !results_wide(body);
        (rects, Some((body, gutters)))
    } else if !on_rail && area.width < TWO_PANES {
        // One pane at a time: the form while it (or a row that is no
        // point) is what the user is on.
        let form = if r.page.keys {
            !matches!(t.section, Section::Point(_))
        } else {
            r.panes().focus() == FORM
        };
        let mut rects = vec![Rect::default(); 2];
        if let Some(slot) = rects.get_mut(if form { FORM } else { TEMPLATE }) {
            *slot = body;
        }
        (rects, None)
    } else {
        setup(body)
    };
    Areas {
        strip,
        block,
        panes,
        split,
        one,
    }
}

/// True when the run's body has a column for the response.
pub(super) fn results_wide(body: Rect) -> bool {
    body.width >= WIDE
}

/// PL: the run's `[table, request, response]` inside `body` and its
/// gutters. Wide: the table over the request, the response beside them
/// (boundary 0 under the table, 1 before the response). Else the table over
/// one message (boundary 0), the other's rectangle empty.
pub(super) fn results_layout(
    r: &Ritual,
    body: Rect,
    geo: crate::shell::Geometry,
) -> (Vec<Rect>, Vec<(usize, Rect)>) {
    let wide = results_wide(body);
    let (left, right) = if wide {
        let mut cols: [Rect; 2] = Layout::horizontal([
            Constraint::Percentage(r.rr_split.pct()),
            Constraint::Fill(1),
        ])
        .areas(body);
        geo.carve_cols(&mut cols);
        (cols[0], cols[1])
    } else {
        (body, Rect::default())
    };
    let [table, under] = Layout::vertical([
        Constraint::Percentage(r.results_split.pct()),
        Constraint::Fill(1),
    ])
    .areas(left);
    let mut gutters = Vec::new();
    if table.height > 0 && under.height > 0 {
        let y = geo.hgutter_y(table, under);
        gutters.push((0, Rect::new(table.x, y, table.width, 1)));
    }
    if wide {
        gutters.push((1, geo.vgutter(left, right)));
        (vec![table, under, right], gutters)
    } else if r.shown_message() {
        (vec![table, Rect::default(), under], gutters)
    } else {
        (vec![table, under, Rect::default()], gutters)
    }
}

/// Pane rectangles of the shown view inside `area`.
pub fn pane_rects(r: &Ritual, area: Rect) -> Vec<Rect> {
    if area.height < 3 || area.width < 4 {
        return Vec::new();
    }
    areas(r, area, crate::shell::Geometry::Flush, r.page.on_rail).panes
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
    let on_rail = cx.side_page && !r.tabs.is_empty();
    let a = areas(r, area, cx.theme.shell.geometry(), on_rail);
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
    let focused = |i: usize| cx.show_focus && !typing && !r.page.keys && focus == i;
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
    if let Some(rect) = a.block {
        render_block(r, t, rect, frame, hits, cx);
    }
    for (i, rect) in a.panes.iter().enumerate() {
        hits.node(
            *rect,
            Ids::pane(t, i),
            HitTarget::Pane {
                tool: index,
                pane: i,
            },
        );
    }
    // A pane's title is its region's (its value when it says more).
    let title = |pane: usize| -> String {
        nodes
            .get(Ids::pane(t, pane))
            .map(|n| {
                n.value
                    .as_ref()
                    .map_or_else(|| n.label.text.clone(), |v| v.text.clone())
            })
            .unwrap_or_default()
    };
    let shown = |pane: usize| a.panes.get(pane).copied().filter(|p| !p.is_empty());
    match t.view {
        RitualView::Positions | RitualView::Payloads | RitualView::Options => {
            if let Some(rect) = shown(TEMPLATE) {
                if let Some(v) = editor_pane(
                    &t.template,
                    &title(TEMPLATE),
                    rect,
                    focused(TEMPLATE),
                    Some((&t.find, super::tree::template_meta(t))),
                    frame,
                    hits,
                    cx,
                ) {
                    hits.note(index, SLOT_TEMPLATE, LayoutNote::Editor(v));
                }
            }
            if let Some(rect) = shown(FORM) {
                render_form(
                    r,
                    t,
                    index,
                    rect,
                    &title(FORM),
                    focused(FORM),
                    frame,
                    hits,
                    cx,
                );
            }
        }
        RitualView::Results => {
            if let Some(rect) = shown(TABLE) {
                render_results(
                    r,
                    t,
                    index,
                    rect,
                    &title(TABLE),
                    focused(TABLE),
                    frame,
                    hits,
                    cx,
                );
            }
            if a.one {
                hits.note(index, SLOT_ONE, LayoutNote::Area(a.strip));
            }
            for (pane, slot) in [(REQUEST, SLOT_REQUEST), (RESPONSE, SLOT_RESPONSE)] {
                let Some(rect) = shown(pane) else {
                    continue;
                };
                // Where one fits, its rule names both.
                let title = if a.one {
                    message::pair::title(&title(pane))
                } else {
                    title(pane)
                };
                let switch = |frame: &mut Frame, hits: &mut Placer| {
                    if a.one {
                        message::pair::draw(
                            nodes.tree(),
                            Ids::place().child(&message::pair::key()),
                            &nodes.actions(),
                            focused(pane),
                            rect,
                            frame,
                            hits.map,
                            cx.theme,
                        );
                    }
                };
                let shown = if pane == REQUEST {
                    &t.request
                } else {
                    &t.response
                };
                let ed = shown.editor();
                if ed.message().is_empty() {
                    let block = pane_block(&title, focused(pane), cx.theme);
                    let inner = block.inner(rect);
                    frame.render_widget(block, rect);
                    switch(frame, hits);
                    let note = super::tree::empty_note(t);
                    centered(vec![Line::styled(note, cx.theme.muted())], inner, frame);
                    continue;
                }
                // The message role draws it: the view switch in the pane's
                // rule, the brief view or the bytes with the caret, and the
                // status and caveat (the 256 KiB cut, a decoded view).
                let caveat = shown.caveat().is_some() || border::has_caveat(&ed.status(), &[]);
                let block = pane_block_marked(&title, focused(pane), caveat, cx.theme);
                let mut inner = block.inner(rect);
                frame.render_widget(block, rect);
                // What `▎` before a line means, under the text.
                let differs = ed.line_marks().is_some_and(|m| !m.is_empty());
                if pane == RESPONSE && differs && inner.height >= LEGEND_ROWS {
                    inner.height -= 1;
                    let mark = if plain { "*" } else { "▎" };
                    let legend = Line::from(vec![
                        Span::styled(format!(" {mark} "), Style::default().fg(cx.theme.warn)),
                        Span::styled("not in the baseline's response", cx.theme.muted()),
                    ]);
                    frame.render_widget(
                        Paragraph::new(legend),
                        Rect::new(inner.x, inner.bottom(), inner.width, 1),
                    );
                }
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
                message::draw_status(node, shown, rect, frame, hits.map, cx.theme);
                message::draw_switch(
                    nodes.tree(),
                    node,
                    &nodes.actions(),
                    rect,
                    frame,
                    hits.map,
                    cx.theme,
                );
                switch(frame, hits);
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
        block: a.block.is_some(),
        one: a.one,
        ..Windows::default()
    };
    let Some(t) = r.tab() else {
        return w;
    };
    match t.view {
        RitualView::Positions | RitualView::Payloads | RitualView::Options => {
            if let (Some(rect), Some(st)) = (a.panes.get(FORM), t.forms.get(t.form_index())) {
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
                let inner = above_legend(t, inner);
                w.results = (
                    t.results.offset(),
                    usize::from(inner.height.saturating_sub(1)),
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
                side: (false).into(),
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
        if let Some(p) = view.terminal_caret() {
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
    hits.map.text_field(area);
}

/// The outline over the panes (`docs/ux/ritual.md` §4): a pane like the
/// others, its rule named after what it lists.
fn render_block(
    r: &Ritual,
    t: &Tab,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut Placer,
    cx: &RenderCx,
) {
    let nodes = hits.nodes;
    let Some(node) = nodes.get(Ids::outline()) else {
        return;
    };
    let keys = cx.show_focus && r.page.keys && !r.editing();
    let block = pane_block(&node.label.text, keys, cx.theme);
    let inner = padded(block.inner(rect), cx.theme);
    frame.render_widget(block, rect);
    // Kinds of answer below the edge are said on the rule.
    let more = page::more_below(r, t, inner.height);
    if more > 0 {
        let down = if cx.theme.glyphs == Glyphs::Plain {
            "v"
        } else {
            "↓"
        };
        let text = format!(" {down} {more} more ");
        let w = width(&text).min(rect.width);
        let at = Rect::new(rect.right().saturating_sub(w + 1).max(rect.x), rect.y, w, 1);
        frame.render_widget(
            Paragraph::new(Line::styled(text, cx.theme.muted())),
            at.intersection(rect),
        );
    }
    let look = page::Look {
        block: true,
        show_focus: cx.show_focus,
    };
    page::draw(
        r,
        t,
        node,
        nodes.tree(),
        nodes.actions(),
        look,
        inner,
        frame.buffer_mut(),
        hits.map,
        cx.theme,
    );
}

/// What a run left out, for the outline: errors, skipped payloads, rows the
/// table did not keep.
pub(super) fn run_notes(t: &Tab) -> Option<String> {
    let errors = match &t.attack {
        AttackState::Running { progress, .. } | AttackState::Ended { progress, .. } => {
            progress.errors
        }
        _ => 0,
    };
    let mut out = Vec::new();
    match errors {
        0 => {}
        1 => out.push("1 error".to_owned()),
        n => out.push(format!("{} errors", thousands(n))),
    }
    if t.results.skipped() > 0 {
        out.push(format!("{} skipped", thousands(t.results.skipped())));
    }
    if t.results.unkept() > 0 {
        out.push(format!("{} not kept", thousands(t.results.unkept())));
    }
    (!out.is_empty()).then(|| out.join(" · "))
}

/// Ritual's lens context line (U2, by analogy with Recast's line): the
/// chip, the attack tabs unless the left bar's page names them
/// (`on_rail`), and the target, edited in place. While a tab is renamed the
/// strip's field owns the row.
pub(super) fn context_line(r: &Ritual, on_rail: bool, show_focus: bool) -> ContextLine<'_> {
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
    let switcher = Switcher {
        items,
        tabs: Some(TabNav {
            prev: Action::Ritual(RitualCmd::TabPrev),
            next: Action::Ritual(RitualCmd::TabNext),
        }),
        plus: Some(Action::Ritual(RitualCmd::TabNew)),
        late: false,
    };
    if !on_rail || r.tabs.is_empty() {
        line.switcher = Some(switcher);
    }
    if let Some(t) = r.tab() {
        let (scheme, authority) = t
            .target
            .as_ref()
            .map(compact_target)
            .map(|(s, a)| (clean(&s), clean(&a)))
            .unwrap_or_default();
        line.target = Some(TargetSlot {
            scheme,
            authority,
            path: String::new(),
            unset: t
                .target
                .is_none()
                .then(|| "not set · click sets it".to_owned()),
            editing: r
                .target_edit
                .as_ref()
                .map(crate::shell::context_line::Field::Line),
            focused: show_focus && r.target_edit.is_some(),
            action: Action::Ritual(RitualCmd::EditTarget),
        });
        let n = t.results.requests() as u64;
        if n > 0 {
            line.count = Some(Count::of(n, "results"));
        }
    }
    line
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
    let Some(state) = t.forms.get(t.form_index()) else {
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
            // A fact has a label; a note's column is normally blank, but a
            // plain note too long for the space after that gutter spans the
            // full width so a payload description reads whole
            // (picking_a_cast_opens_a_started_ritual_tab_preloaded_from_it).
            let indented = inner.width.saturating_sub(label_w + 1);
            let full = row.look != Look::Keys && width(&row.value) > indented;
            let text = if full {
                String::new()
            } else {
                format!(" {}", pad(&row.label, label_w, false))
            };
            let room = if full { inner.width } else { indented };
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
            let mut spans = vec![Span::styled(text, theme.muted())];
            spans.extend(value);
            let line = Line::from(spans);
            frame.render_widget(Paragraph::new(line), rr);
            continue;
        }
        hits.node(
            rr,
            Ids::form_row(t, row.field, k),
            HitTarget::Row {
                tool: index,
                pane: FORM,
                row: k as u64,
            },
        );
        let label = pad(&clean(&row.label), label_w, false);
        if let Some((_, input)) = editing {
            hits.map.text_field(rr);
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
                    | Field::Auto
                    | Field::AutoHeaders
                    | Field::PointsClear
                    | Field::ScopeRules
            ) =>
            {
                theme.accented()
            }
            _ => Style::default().fg(theme.text),
        };
        // B7: a value-only row (blank label) whose value would be cut after
        // the label gutter spans the full width instead, so a long switch or
        // checkbox (`[x] Fix Content-Length per payload`) shows whole; short
        // items keep the gutter so they line up under the labelled values.
        let label = if row.label.is_empty()
            && width(&row.value) > inner.width.saturating_sub(label_w + 1)
        {
            String::new()
        } else {
            label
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
        // UX-02-01: a stepper's `‹` / `›` step back and forward (wrap). A
        // value that merely contains the glyphs (a reflected payload or
        // pattern) is not a stepper (rule 12), so the flag gates the hit
        // regions, never the text.
        if row.stepped {
            let vx = inner.x.saturating_add(1).saturating_add(label_w);
            for (rect, fwd) in step_marks(&row.value, vx, y, inner.right()) {
                let cmd = RitualCmd::FormStep(k, fwd);
                hits.node(
                    rect,
                    Ids::form_step(t, row.field, k, fwd),
                    HitTarget::Button(Box::new(Action::Ritual(cmd))),
                );
            }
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
            Col::Index | Col::Length | Col::Diff | Col::Time | Col::Words | Col::Lines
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

/// Fewest rows of a response pane that carries the `▎` legend.
const LEGEND_ROWS: u16 = 8;

/// Cells before the first column: the selection / outlier marker and the
/// Scry mark (`▸`/`▌`, then `A`/`B`).
const LEAD: u16 = 2;

/// Grep header labels (the pattern, cut).
pub(super) fn grep_headers(t: &Tab) -> Vec<String> {
    t.checks().iter().map(|p| fit(&clean(p), 10)).collect()
}

/// Column widths for `w` cells: required columns first, optional ones
/// while they fit (in priority order: Time, Why, grep, W, L, Extract, so a
/// narrow table drops Extract first), the payload takes the rest; then
/// drawn in [`Col::place`] order. Required: `#`, Payload, Length, `◆`, the
/// status unless the picked shape says it, `± B` when there is a baseline
/// to differ from (and Interactions in an Oracle attack). `Why` is there
/// once a row has a reason. Everything hidden stays sortable and
/// filterable, and the Response pane's title carries the row's W / L /
/// difference / reflection / outlier detail (QC3).
pub(super) fn columns(t: &Tab, w: u16) -> Vec<(Col, u16)> {
    let res = &t.results;
    let digits = res.total().max(1).to_string().len();
    // Room for the sort arrow after `#`.
    let idx = u16::try_from(digits).unwrap_or(5).max(2);
    let mut cols: Vec<(Col, u16)> = vec![(Col::Index, idx)];
    let own_status = matches!(
        res.pick(),
        Pick::Shape(s) if matches!(s.kind, ShapeKind::Answer { outcome: Outcome::Status(_), .. })
    );
    if !own_status {
        // `Status▼`: room for the sort arrow (QA-2421).
        cols.push((Col::Status, 7));
    }
    cols.push((Col::Length, 7));
    if t.setup.options.baseline || res.baseline_row().is_some() {
        cols.push((Col::Diff, 7));
    }
    cols.push((Col::Signal, 2));
    // K6: an attack with Oracle payloads always shows its hits.
    if res.oracle() {
        cols.push((Col::Interactions, INTERACTIONS_W));
    }
    let used = |c: &[(Col, u16)]| -> u16 {
        c.iter().map(|(_, w)| *w).sum::<u16>() + u16::try_from(c.len()).unwrap_or(0)
    };
    // P-DE-19: under a non-index sort the baseline row's `baseline · not
    // sorted` note needs the Payload column whole, so it is the floor there.
    let baseline = t.setup.options.baseline || res.baseline_row().is_some();
    let min_payload = if baseline && res.sort() != (ResultColumn::Index, SortDir::Asc) {
        width("baseline · not sorted")
    } else {
        10
    };
    // K6/QC3: an Oracle attack identifies its rows by the OAST subdomain at
    // the end of the payload (ritual.md §8.1); the Interactions column crowds
    // it, so Time and W / L yield to keep that tail whole.
    let mut optional: Vec<(Col, u16)> = if res.oracle() {
        Vec::new()
    } else {
        vec![(Col::Time, 6)]
    };
    if has_reasons(t) {
        optional.push((Col::Error, 14));
    }
    for (i, h) in grep_headers(t).iter().enumerate() {
        optional.push((Col::Grep(i), width(h).max(3)));
    }
    // W / L also yield where a held redirect needs the Why column whole for
    // `not followed: …` (a_redirect_not_followed_says_why_on_the_row).
    if !res.oracle() && !res.any_held() {
        optional.extend([(Col::Words, 6), (Col::Lines, 5)]);
    }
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
    let (mut payload, extra) = match cols.iter().position(|(c, _)| *c == Col::Extract) {
        Some(_) if payload > 30 => {
            let give = (payload - 20).min(24);
            (payload - give, give)
        }
        _ => (payload, 0),
    };
    if let Some(e) = cols.iter_mut().find(|(c, _)| *c == Col::Extract) {
        e.1 += extra;
    }
    // `not followed: out of scope` in full where the payload can spare it:
    // widen the Why column toward HELD_W by as much as the payload can give
    // above its minimum, so a narrow table still shows the reason whole
    // instead of the all-or-nothing jump leaving it cut
    // (a_redirect_not_followed_says_why_on_the_row).
    if t.results.any_held() {
        if let Some(e) = cols.iter_mut().find(|(c, _)| *c == Col::Error) {
            let want = HELD_W.saturating_sub(e.1);
            let give = want.min(payload.saturating_sub(min_payload));
            e.1 += give;
            payload -= give;
        }
    }
    cols.push((Col::Payload, payload));
    cols.sort_by_key(|(c, _)| c.place());
    cols
}

/// Width of `not followed: excluded from scope`.
const HELD_W: u16 = 33;

/// Whether a row can have something in the `Why` column.
fn has_reasons(t: &Tab) -> bool {
    let errors = match &t.attack {
        AttackState::Running { progress, .. } | AttackState::Ended { progress, .. } => {
            progress.errors
        }
        _ => 0,
    };
    errors > 0
        || t.results.outlier_count() > 0
        || t.results.any_held()
        || t.results.selected_row().is_some_and(|r| r.error.is_some())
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
    let plain = theme.glyphs == Glyphs::Plain;
    let block = pane_block(title, focused, theme);
    let inner = padded(block.inner(rect), theme);
    frame.render_widget(block, rect);
    render_filter(t, title, rect, frame, hits, theme);
    let whole = inner;
    let inner = above_legend(t, whole);
    if inner.height < whole.height {
        let line = Line::styled(fit(&diff_legend(plain), whole.width), theme.muted());
        let at = Rect::new(whole.x, inner.bottom(), whole.width, 1);
        frame.render_widget(Paragraph::new(line), at);
    }
    if inner.height < 2 || inner.width < 20 {
        return;
    }
    let header = Rect { height: 1, ..inner };
    let body = Rect {
        y: inner.y + 1,
        height: inner.height - 1,
        ..inner
    };
    hits.note(index, SLOT_ROWS, LayoutNote::Area(body));
    let cols = columns(t, inner.width.saturating_sub(LEAD));
    render_header(t, &cols, header, frame, hits, theme);
    if res.shown() == 0 {
        let chain = r.pane_chain(TABLE);
        let lines: Vec<Line> = if res.total() > 0 && !res.busy() && !res.filtered() {
            // Only the picked kind of answer hides them.
            vec![
                Line::styled(
                    "No results of this kind",
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                ),
                Line::styled("All lists every result", theme.muted()),
            ]
        } else if res.total() > 0 {
            vec![
                Line::styled(
                    if res.busy() {
                        "Sorting the results…"
                    } else {
                        "No matching results"
                    },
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
                _ if row.baseline => tint(theme.text_muted),
                Col::Index | Col::Words | Col::Lines | Col::Time => tint(theme.text_muted),
                // The herd steps back once something stands out.
                Col::Payload if odd.is_empty() && res.outlier_count() > 0 => tint(theme.text_muted),
                Col::Status => match status_style(row.status, theme).fg {
                    Some(fg) => tint(fg),
                    None => base,
                },
                Col::Diff => diff_style(row, &tint, theme),
                Col::Signal => {
                    if res.canary_at(pos) {
                        tint(theme.accent).add_modifier(Modifier::BOLD)
                    } else {
                        tint(theme.warn).add_modifier(Modifier::BOLD)
                    }
                }
                Col::Error if row.error.is_some() || row.timed_out => tint(theme.danger),
                Col::Error => tint(theme.warn),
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
        // The baseline stays on top of every sort: a line under it, so it
        // does not read as the first result (P-DE-19).
        if row.baseline {
            let rule = Style::default().add_modifier(Modifier::UNDERLINED);
            frame.buffer_mut().set_style(rr, rule);
        }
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
        Col::Payload if row.baseline => {
            if t.results.sort() == (ResultColumn::Index, SortDir::Asc) {
                "baseline".to_owned()
            } else {
                "baseline · not sorted".to_owned()
            }
        }
        Col::Payload if res.oracle() => payloads_tail_text(row, w),
        Col::Payload => payloads_text(row, usize::from(w) + 1),
        Col::Status => row.status.map_or_else(|| "—".to_owned(), |s| s.to_string()),
        Col::Length => row.length.map_or_else(String::new, |n| n.to_string()),
        Col::Words => words(row).map_or_else(String::new, |n| n.to_string()),
        Col::Lines => lines(row).map_or_else(String::new, |n| n.to_string()),
        Col::Diff => diff_text(t, row, plain),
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
            // A redirect that stayed a 3xx (P-DE-21): the reason alone
            // where the column is narrow.
            (None, _) if row.held.is_some() => row.held.as_ref().map_or_else(String::new, |h| {
                let full = format!("not followed: {}", h.reason.label());
                if width(&full) <= w {
                    full
                } else {
                    h.reason.label().to_owned()
                }
            }),
            // Not an error: how the row stands out.
            (None, _) => res.outlier_at(pos).label(),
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

/// Fewest rows of a table (its header with them) that gives one to the
/// `± B` legend, and the cells the legend takes.
const LEGEND_MIN: (u16, u16) = (10, 52);

/// What is left of the table's `inner` above the `± B` legend, which is
/// there with a baseline to differ from and room for both.
fn above_legend(t: &Tab, inner: Rect) -> Rect {
    let legend = t.results.baseline_row().is_some()
        && inner.height >= LEGEND_MIN.0
        && inner.width >= LEGEND_MIN.1;
    Rect {
        height: inner.height - u16::from(legend),
        ..inner
    }
}

/// What the signs of `± B` mean (`#` for `≠` in plain glyphs).
fn diff_legend(plain: bool) -> String {
    format!(
        "± B: = same · ~ close · {} differs · ? no baseline",
        qc3_glyph("≠", plain)
    )
}

/// The `± B` cell: how much longer or shorter than the baseline's answer
/// (`+69`, `-1204`); at the same length what its content says (`=` same,
/// `~` close, `≠` differs); `·` on the baseline, `?` when it got none.
fn diff_text(t: &Tab, row: &hexe_core::ritual::AttackResult, plain: bool) -> String {
    use hexe_core::ritual::metrics::DiffClass;
    let Some(d) = row.diff else {
        return String::new();
    };
    let glyph = || qc3_glyph(d.class.glyph(), plain).to_owned();
    if matches!(d.class, DiffClass::Baseline | DiffClass::Unknown) {
        return glyph();
    }
    let base = t.results.baseline_row().and_then(|b| b.length);
    let (Some(a), Some(b)) = (row.length, base) else {
        return glyph();
    };
    let sign = match a.cmp(&b) {
        std::cmp::Ordering::Equal => return glyph(),
        std::cmp::Ordering::Greater => '+',
        std::cmp::Ordering::Less => '-',
    };
    match a.abs_diff(b) {
        n if n < 100_000 => format!("{sign}{n}"),
        n if n < 100_000_000 => format!("{sign}{}K", n / 1024),
        n => format!("{sign}{}M", n / (1024 * 1024)),
    }
}

/// The look of the `± B` cell: bold `warn` where the answer differs, so it
/// stands out with or without colour.
fn diff_style(
    row: &hexe_core::ritual::AttackResult,
    tint: &dyn Fn(ratatui::style::Color) -> Style,
    theme: &Theme,
) -> Style {
    use hexe_core::ritual::metrics::DiffClass;
    match row.diff.map(|d| d.class) {
        Some(DiffClass::Differs) => tint(theme.warn).add_modifier(Modifier::BOLD),
        Some(DiffClass::Slight) => tint(theme.text),
        _ => tint(theme.text_muted),
    }
}

/// The word for a difference class in the Response title (`differs`).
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
/// `#`, `·` → `.` (each still one cell).
fn qc3_glyph(g: &'static str, plain: bool) -> &'static str {
    if !plain {
        return g;
    }
    match g {
        "▌" => "!",
        "◆" => "*",
        "≠" => "#",
        "·" => ".",
        other => other,
    }
}

/// The selected row's detail for the Response pane's title (QC3): what
/// narrow tables hide. `Response · ~ close 96% · 312 W · 14 L · reflected ·
/// ◆ canary · outlier: time`.
pub(super) fn response_detail(t: &Tab, plain: bool) -> String {
    use hexe_core::ritual::metrics::DiffClass;
    let res = &t.results;
    // The picked row, or the first one shown where none is picked yet, so a
    // run opened from another view still reads its top row's answer
    // (a_redirect_not_followed_says_why_on_the_row).
    let pos = res.selected().unwrap_or(0);
    let Some(row) = res.selected_row().or_else(|| res.row(pos)) else {
        return "Response".to_owned();
    };
    let mut out = "Response".to_owned();
    // Why a 3xx was left as it is, and where it points: the server's text.
    if let Some(h) = &row.held {
        out.push_str(&format!(" · not followed: {}", h.reason.label()));
        if let Some(to) = &h.target {
            out.push_str(&format!(" ({})", fit(&clean(to), 48)));
        }
    }
    // The difference first, its glyph named (U10: the table's legend).
    if let Some(d) = row.diff.filter(|d| d.class != DiffClass::Baseline) {
        out.push_str(&format!(
            " · {} {}",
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
            Col::Diff if theme.glyphs == Glyphs::Plain => "+/- B".to_owned(),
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

/// The filters turned on, by their short names.
pub(super) fn filters_on(t: &Tab) -> Vec<&'static str> {
    ResultFilter::CHIPS
        .iter()
        .filter(|f| t.results.is_on(**f))
        .map(|f| f.label())
        .collect()
}

/// The table's filter control, right in its rule: `filter ▾`, what is on
/// (`filter: 2xx, differs ▾`) and `clear`. It gives way to the title, the
/// names first.
fn render_filter(
    t: &Tab,
    title: &str,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut Placer,
    theme: &Theme,
) {
    let on = filters_on(t);
    let mark = if theme.glyphs == Glyphs::Plain {
        "v"
    } else {
        MENU_MARK
    };
    let bare = format!(" filter {mark} ");
    let named = format!(" filter: {} {mark} ", on.join(", "));
    let room = rect.width.saturating_sub(width(title) + 6 + RULE_END_INSET);
    let clear = if on.is_empty() { "" } else { "clear " };
    let text = if !on.is_empty() && width(&named) + width(clear) <= room {
        named
    } else {
        bare
    };
    if width(&text) + width(clear) > room {
        return;
    }
    let mut x = rect
        .right()
        .saturating_sub(RULE_END_INSET + width(&text) + width(clear));
    let style = if on.is_empty() {
        theme.muted()
    } else {
        Style::default().fg(theme.key).add_modifier(Modifier::BOLD)
    };
    for (text, style, id, cmd) in [
        (text.as_str(), style, Ids::filter(), RitualCmd::FilterMenu),
        (
            clear,
            theme.accented(),
            Ids::filter_clear(),
            RitualCmd::FilterClear,
        ),
    ] {
        let w = width(text);
        if w == 0 {
            continue;
        }
        let at = Rect::new(x, rect.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(text.to_owned(), style)), at);
        hits.node(at, id, HitTarget::Button(Box::new(Action::Ritual(cmd))));
        x = x.saturating_add(w);
    }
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
