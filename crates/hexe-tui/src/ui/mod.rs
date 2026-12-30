//! Rendering. Pure functions of [`AppState`]: no I/O, no blocking.
//!
//! [`render`] returns the frame's [`HitMap`] so mouse input can be resolved
//! against exactly what is on screen. Layout, top to bottom: the top bar's
//! panel (one to three rows by the screen's height, `shell::top_panel`), the
//! context line (one row, U2), the active tool, status bar (one row); modal
//! overlays on top.
//! Below [`MIN_WIDTH`]×[`MIN_HEIGHT`] a "terminal too small" notice
//! replaces everything but overlays.
//!
//! Hover (E5) is a last pass over the finished frame: the control under
//! the pointer in *this* frame's map ([`HitMap::hover_at`]) is restyled
//! with [`crate::theme::Theme::hovered`]. Widgets know nothing about it,
//! and the highlight always sits on what is drawn, even right after a
//! layout change the pointer has not moved since.

pub mod cast_form;
pub mod consent;
pub mod entity_edit;
pub mod escape;
pub mod field_editor;
pub mod findings_menu;
pub mod help;
pub mod kit;
pub mod live;
pub mod menu;
pub mod messages;
pub mod onboarding;
pub(crate) mod overlay;
pub mod port_prompt;
pub mod quick_menu;
pub mod roles;
pub mod scan_params;
pub mod setup;
mod start;
pub(crate) mod status_bar;
mod strip;
pub(crate) mod target_text;
pub mod tutorial;

pub use start::{render_startup, start_geom};

/// The verbs of the status line's hints for `state` (tests outside `ui`).
#[cfg(test)]
pub(crate) fn status_hint_verbs(state: &AppState) -> Vec<&'static str> {
    status_bar::hints(state).iter().map(|h| h.verb).collect()
}

#[cfg(test)]
mod dim_tests;
#[cfg(test)]
mod hover_tests;
#[cfg(test)]
mod menu_icon_tests;
#[cfg(test)]
mod scroll_bar_tests;
#[cfg(test)]
mod selection_tests;
#[cfg(test)]
mod ux02_tests;
#[cfg(test)]
mod ux03_tests;

use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Constraint, Layout, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph, Wrap};
use ratatui::Frame;

use crate::action::Action;
use crate::app::{AppState, Overlay};
use crate::hit::{HitMap, HitTarget};
use crate::tools::tab::TabId;

/// The overflow window of a tab strip (Recast's tab strip).
pub(crate) use strip::strip;

/// Narrowest terminal the full layout is drawn at.
pub const MIN_WIDTH: u16 = 60;
/// Shortest terminal the full layout is drawn at.
pub const MIN_HEIGHT: u16 = 16;

/// The layout note slot carrying the frame's size ([`AppState::drawn`]).
pub const SCREEN_NOTE: usize = usize::MAX - 1;

/// The [`SCREEN_NOTE`] slot carrying the status line's rect (UX-03-01:
/// [`AppState::drawn`] keys its buttons for the settle rule).
pub const STATUS_SLOT: usize = 1;

/// Draws the rail (the left bar) into `area`: the places page, or the
/// shown view's own page (F9, §8.2) with the places entries placed at the
/// bottom. The page's entries draw from their nodes in the window's tree.
fn render_rail(state: &AppState, area: Rect, buf: &mut ratatui::buffer::Buffer, hits: &mut HitMap) {
    let model = state.rail_model();
    let page = state.side_page();
    let (Some(page), Some(tool)) = (page, state.active_tool()) else {
        crate::shell::rail::render(&model, &state.bars, None, area, buf, hits, &state.theme);
        return;
    };
    let view = crate::shell::tree::side_nodes(state).map(|side| {
        crate::dispatch::View::ported(crate::dispatch::LensTree {
            spec: hexe_core::tree::NodeSpec::new(
                hexe_core::tree::NodeKey::slot("side"),
                hexe_core::tree::Role::Group,
                hexe_core::tree::TreeText::hexe(""),
            ),
            resolve: Vec::new(),
        })
        .with_shell(side)
    });
    // The page draws as the view's panes do: unfocused under an overlay.
    let mut cx = state.render_cx(state.overlay.is_none() && state.scry.is_none());
    cx.level = crate::shell::levels::Level::of(state.screen.map_or(0, |r| r.width));
    cx.side_page = true;
    let mut items = Vec::new();
    if let Some(view) = &view {
        for def in &page.entries {
            let id = crate::shell::bars::entry_id(hexe_core::tree::BarEdge::Left, def.id);
            let Some(node) = view.tree().get(id) else {
                continue;
            };
            if let Some(item) = tool.side_item(def.id, node, view, &cx) {
                items.push((*def, item));
            }
        }
    }
    crate::shell::rail::render(
        &model,
        &state.bars,
        Some(items),
        area,
        buf,
        hits,
        &state.theme,
    );
}

/// Draws the whole UI for `state` into `frame` and returns its hit regions.
pub fn render(state: &AppState, frame: &mut Frame) -> HitMap {
    let mut hits = HitMap::new();
    let area = frame.area();
    hits.note(SCREEN_NOTE, 0, crate::hit::LayoutNote::Area(area));
    frame.render_widget(Block::default().style(state.theme.base()), area);
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        render_too_small(state, area, frame);
    } else {
        // Q8: a live tip is a strip above the status line, in the layout
        // (the panes give up its rows, so nothing is covered).
        let strip_rows = if state.tip_up() { live::STRIP_ROWS } else { 0 };
        // The top bar's panel (one to three rows); the rail, the context
        // line and the body start below it.
        let bar_rows = crate::shell::top_panel::rows(area.height).min(area.height);
        let bar = Rect {
            height: bar_rows,
            ..area
        };
        let area = Rect {
            y: area.y.saturating_add(bar_rows),
            height: area.height - bar_rows,
            ..area
        };
        // What waits in a project opened again: a row of its own above
        // the rail and the context line, so it covers nothing.
        let area = match state.waiting_line() {
            Some(line) => {
                let row = Rect { height: 1, ..area };
                crate::shell::waiting::render(
                    &line,
                    row,
                    frame.buffer_mut(),
                    &mut hits,
                    &state.theme,
                );
                hits.name(row, crate::tutorial::anchor::Region::Waiting);
                Rect {
                    y: area.y.saturating_add(1),
                    height: area.height.saturating_sub(1),
                    ..area
                }
            }
            None => area,
        };
        let [tabs, body, tip_strip, status] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(strip_rows),
            Constraint::Length(1),
        ])
        .areas(area);
        crate::shell::stats_bar::render(
            &state.stats_bar_model(),
            &state.bars,
            bar,
            frame.buffer_mut(),
            &mut hits,
            &state.theme,
        );
        // U5 (L3, L10): from 100 cells the rail takes the left columns and
        // its `│`, rows 0..h-2; the tool and its context line get the rest.
        // Its width is the shell's, the same in every view; collapsed, only
        // its edge is left.
        let rail_on = state.rail_shown_at(area.width);
        let cols = state.panel_cols(area.width);
        let rows = area.height.saturating_sub(1 + strip_rows);
        let edge = (cols > 0).then(|| crate::shell::panel_edge::Edge {
            rect: Rect::new(area.x + cols - 1, area.y, 1, rows),
            collapsed: !rail_on,
        });
        let (tabs, body) = if let Some(edge) = edge {
            let carve = |r: Rect| Rect {
                x: r.x.saturating_add(cols),
                width: r.width.saturating_sub(cols),
                ..r
            };
            let rail = Rect::new(area.x, area.y, cols - 1, rows);
            if rail_on {
                render_rail(state, rail, frame.buffer_mut(), &mut hits);
                let with_edge = Rect {
                    width: cols,
                    ..rail
                };
                hits.opens(crate::eyecandy::motion::Thing::Panel, with_edge);
            }
            // A page's focused text field says where its caret is.
            let caret =
                hits.notes_for(crate::shell::rail::RAIL_NOTE)
                    .find_map(|(slot, n)| match n {
                        crate::hit::LayoutNote::Area(r)
                            if slot == crate::shell::rail::CARET_SLOT =>
                        {
                            Some(r)
                        }
                        _ => None,
                    });
            if let Some(r) = caret {
                frame.set_cursor_position((r.x, r.y));
            }
            crate::shell::panel_edge::render(
                edge,
                state.edge_hovered(),
                frame.buffer_mut(),
                &mut hits,
                &state.theme,
            );
            (carve(tabs), carve(body))
        } else {
            (tabs, body)
        };
        let mut left = None;
        let mut left_lens = None;
        // L12 (U6 review): the bare left segment, the lens's name.
        let mut lens_name = None;
        if let Some(tool) = state.active_tool() {
            // An open overlay owns focus; the panes under it render
            // unfocused (shell spec section 3); so does a focused rail
            // (exactly one focus cue, L6).
            let rail_focus = rail_on && state.rail.focused;
            let held = matches!(state.jump, Some(crate::jump::Jump::Held(_)));
            let mut cx = state
                .render_cx(state.overlay.is_none() && state.scry.is_none() && !rail_focus && !held);
            cx.level = crate::shell::levels::Level::of(area.width);
            cx.side_page = rail_on && state.side_page().is_some();
            cx.rail = rail_on;
            let cx = cx;
            // Lens (U2): a tool whose first row is a sub-tab strip draws
            // from the context line's row, so its layout is the classic
            // one; it leaves that row to the context line.
            let tool_area = if tool.lens_data().is_some_and(|l| l.strip_row()) {
                Rect {
                    y: tabs.y,
                    height: body.height.saturating_add(1),
                    ..body
                }
            } else {
                body
            };
            // An empty Bench tool: the shell draws the shared empty state
            // in the body, in both shells, and the tool's own render is not
            // called (under the lens row 0 stays the context line's).
            match state.bench_empty() {
                Some(d) => crate::shell::bench::render_empty(
                    d,
                    &tool.focus_chain(),
                    body,
                    frame,
                    &mut hits,
                    &cx,
                ),
                None => tool.render(state.active, tool_area, frame, &mut hits, &cx),
            }
            // Q8: a first-visit tour's `region:tool` anchor.
            hits.name(tool_area, crate::tutorial::anchor::Region::Tool);
            // M6: insertion-reveal mode draws over the host editor (the
            // candidate overlays are already on it): record the point hit
            // regions and the legend row. Pure — reads the just-rendered
            // editor view, writes the frame and the hit map (rule 4).
            render_insertion(state, tool_area, frame, &mut hits);
            // K5: the panes without focus, one step muted. Before the
            // modes' marks and every overlay, from this frame's panes.
            if state.bench_empty().is_none() {
                crate::shell::dim::dim_unfocused(
                    frame.buffer_mut(),
                    &hits,
                    state.active,
                    tool.panes().focus(),
                    tool_area,
                    &state.theme,
                );
            }
            // Q1: the marked rows' `+` and the active split's heavy gutter.
            render_modes(state, frame.buffer_mut(), &hits);
            // Lens: a stacked splitter drags from its rule fill only; the
            // title and rule text keep their press (focus the pane).
            hits.trim_rule_gutters(frame.buffer_mut());
            // Row 0 is the context line (shell.md L7): one per column
            // (U5): the tool's over its list column, the exchange
            // header over the exchange column (or, opened, over both).
            let mut line = crate::tools::context_line_of(tool, &cx);
            // With a rail its first row is the view's title: no chip (L7).
            line.rail = rail_on;
            // TV5: a plugin view that asks for this lens is listed
            // last in its view switcher (`◇ Title`).
            if let Some(lens) = line.lens.filter(|_| !line.owned) {
                let hinted = state.hinted_views(lens);
                if !hinted.is_empty() {
                    match &mut line.switcher {
                        // Views only: a strip of the tool's own tabs
                        // (Recast items) is no view switcher.
                        Some(sw) if sw.tabs.is_none() => sw.items.extend(hinted),
                        Some(_) => {}
                        None => {
                            // A lens with one view of its own shows it
                            // as the active item beside the plugin's.
                            let mut items = vec![crate::shell::context_line::Item::view(
                                lens.title().to_ascii_lowercase(),
                                true,
                                lens.go_action(),
                            )];
                            items.extend(hinted);
                            line.switcher =
                                Some(crate::shell::context_line::Switcher::views(items));
                        }
                    }
                }
            }
            // QA-2052: a chip the tutorial step lights stays on.
            for chip in &mut line.chips {
                if state.tutorial_lights(&chip.action) {
                    chip.held = true;
                }
            }
            left = Some(status_bar::lens_left(state, &line));
            lens_name = line.lens.map(crate::shell::lens::Lens::title);
            // L12: with a rail the left reads `Traffic › 11/20`.
            left_lens = line
                .lens
                .filter(|_| rail_on && line.position.is_some())
                .map(crate::shell::lens::Lens::title);
            let (list_col, exchange_col) = context_columns(&hits, state.active, tabs);
            // Q6: the tutorial's `region:context line` anchor.
            hits.name(tabs, crate::tutorial::anchor::Region::ContextLine);
            if let Some(rect) = list_col.filter(|_| !line.owned) {
                let caret = crate::shell::context_line::render(
                    &line,
                    rect,
                    frame.buffer_mut(),
                    &mut hits,
                    &state.theme,
                );
                if let Some(c) = caret.filter(|_| cx.show_focus) {
                    frame.set_cursor_position(c);
                }
            }
            if let Some(rect) = exchange_col {
                if let Some(mut ex) = tool.lens_data().and_then(|l| l.exchange_line(cx.now)) {
                    // An opened exchange with no rail: the line stands
                    // alone and names the lens (mock 5, L7).
                    if list_col.is_none() && !rail_on {
                        ex.chip = line.lens.map(|l| l.title().to_owned());
                    }
                    // UX-01-03: an opened exchange shows a clickable
                    // way back.
                    if list_col.is_none() && tool.lens_data().is_some_and(|l| l.drilled_in()) {
                        ex.back = Some(Action::Shell(crate::shell::quick_menu::ShellCmd::Back));
                    }
                    // §19: the words name their live keys.
                    let chain = tool.pane_chain(0);
                    for w in &mut ex.words {
                        w.key = cx.labels.primary_compact(&w.action, &chain);
                    }
                    crate::shell::exchange_line::render(
                        &ex,
                        rect,
                        frame.buffer_mut(),
                        &mut hits,
                        &state.theme,
                    );
                }
                // The column separator crosses the context line's row.
                if let Some(l) = list_col {
                    crate::shell::draw_separator(frame.buffer_mut(), l, rect, &state.theme);
                }
            }
        }
        hits.note(
            SCREEN_NOTE,
            STATUS_SLOT,
            crate::hit::LayoutNote::Area(status),
        );
        let status = status_bar::row(state, status);
        status_bar::render(
            state,
            status,
            frame,
            &mut hits,
            status_bar::Left {
                text: left.flatten(),
                lens: left_lens,
                name: lens_name,
            },
        );
        // Q8: a first-visit tour's `region:status line` anchor.
        hits.name(status, crate::tutorial::anchor::Region::StatusLine);
        if strip_rows > 0 {
            live::draw_tip(state, tip_strip, frame.buffer_mut(), &mut hits);
        }
    }
    // QA-195: a context menu (and the palette/help browsers) make no sense
    // drawn over the "terminal too small" notice — they are anchored to a
    // layout that is not there. A Dialog still shows: it may need an answer
    // (a quit confirm). The menu returns when the terminal grows back; so
    // does the Apprentice window, its state kept (AP2).
    let too_small = area.width < MIN_WIDTH || area.height < MIN_HEIGHT;
    // A3: the editors' scroll bars become hit regions on their panes,
    // beneath every overlay drawn from here on.
    hits.place_editor_bars();
    // A motion starts from the screen as it is under the overlays.
    state
        .eyecandy
        .keep_base(&state.theme, &hits, frame.buffer_mut());
    // The Scry overlay sits over the tool; dialogs, the palette and help
    // open on top of it.
    if let (Some(scry), false) = (&state.scry, too_small) {
        crate::scry::render::render(scry, area, frame, &mut hits, &state.theme, &state.labeler());
    }
    if let Some(overlay) = &state.overlay {
        // QA-195: a context menu (and the palette/help browsers) make no
        // sense drawn over the "terminal too small" notice — they are
        // anchored to a layout that is not there. A Dialog still shows: it
        // may need an answer (a quit confirm). The menu returns when the
        // terminal grows back; so does the Apprentice window, its state
        // kept (AP2).
        let hide = too_small && overlay.hidden_when_too_small();
        if !hide {
            overlay::render(state, overlay, area, frame, &mut hits);
        }
    }
    hits.flush_on_top();
    // Q6: the tutorial's layer (anchor lit, the rest dimmed, the callout)
    // over everything, resolved from this frame's hit map.
    tutorial::render(state, frame, &mut hits);
    // Q8: a first-visit tour step over the finished frame (no dimming).
    if !too_small && state.tour_up() {
        live::draw_tour(state, frame, &mut hits);
    }
    paint_hover(state, &hits, frame.buffer_mut());
    // Jump mode finds its places before anything moves in the frame, and
    // draws its labels when everything has.
    let places = crate::jump::places(state, &hits, frame);
    // Eye candy: the post-pass over the finished frame (visual only; a
    // no-op while it is off or nothing is alive).
    state
        .eyecandy
        .post_pass(&state.theme, &hits, frame.buffer_mut());
    if let (Some(places), false) = (places, too_small) {
        crate::jump::render(state, places, frame, &mut hits);
    }
    status_bar::draw_control(state, frame.area(), frame.buffer_mut());
    hits
}

/// The rectangle just right of `sep` that [`crate::shell::draw_separator`]
/// draws the `│` before (the rail's separator, which has no pane right of
/// it when the tool is narrower).
/// Where the context lines go on row `tabs` (U5): the tool's line over its
/// list column and the exchange header over its exchange column, as the
/// tool noted them ([`crate::shell::levels::LINE_SLOT`] /
/// [`crate::shell::levels::EXCHANGE_SLOT`]); with neither noted the tool's
/// line takes the whole row; an exchange column alone (an opened exchange)
/// takes it all.
fn context_columns(hits: &HitMap, tool: TabId, tabs: Rect) -> (Option<Rect>, Option<Rect>) {
    use crate::shell::levels::{EXCHANGE_SLOT, LINE_SLOT};
    let on_row = |r: Rect| {
        let x = r.x.max(tabs.x);
        let right = r.right().min(tabs.right());
        Rect::new(x, tabs.y, right.saturating_sub(x), tabs.height.min(1))
    };
    let mut list = None;
    let mut exchange = None;
    for (slot, note) in hits.notes_for(tool) {
        if let crate::hit::LayoutNote::Area(r) = note {
            match slot {
                LINE_SLOT => list = Some(on_row(r)),
                EXCHANGE_SLOT => exchange = Some(on_row(r)),
                _ => {}
            }
        }
    }
    match (list, exchange) {
        (None, None) => (Some(tabs), None),
        other => other,
    }
}

/// Records the insertion-point hit regions over the host editor and draws the
/// legend row (M6). Does nothing when insertion mode is off or its host tool is
/// not the active one.
fn render_insertion(state: &AppState, body: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let Some(view) = &state.insertion else {
        return;
    };
    if view.tool() != state.active {
        return;
    }
    let Some(fe) = state.active_tool().and_then(|t| t.focused_editor()) else {
        return;
    };
    // The legend names the hot point's taxonomy label and value, so users learn
    // the vocabulary the checks use (menu-layout §4.4). It replaces the host
    // editor's own status row — inside the pane border — so it never paints
    // over the pane's bottom edge (QA-1153). A tiny editor with no status row
    // falls back to the last text row.
    let ev = fe.editor.view();
    insertion_rule_count(view, ev.area, body, &state.theme, frame.buffer_mut());
    // SC4: the editor's reserved footer holds the Structural strip on its
    // first row and, for an editor without a status row, the legend on its
    // second (text · strip · legend).
    // SC7: the Inside strip goes under the Structural one (or in its
    // place), so the order is text · strips · legend.
    let footer = ev.footer;
    let n_struct = u16::from(!view.chips().is_empty());
    let n_inside = u16::from(!view.layered().is_empty());
    let strips = n_struct + n_inside;
    let footer_legend = footer
        .filter(|f| f.height > strips && ev.status.is_none())
        .map(|f| Rect::new(f.x, f.y.saturating_add(strips), f.width, 1));
    let row = ev
        .status
        .or(footer_legend)
        .unwrap_or_else(|| {
            let t = ev.text;
            Rect::new(t.x, t.bottom().saturating_sub(1), t.width, t.height.min(1))
        })
        .intersection(body);
    if row.height >= 1 && row.width >= 1 {
        hits.name(row, crate::tutorial::anchor::Region::InsertionLegend);
        let bar = state.theme.base().bg(state.theme.surface);
        frame.render_widget(Block::default().style(bar), row);
        frame.render_widget(
            Paragraph::new(view.legend_line_fit(&state.theme, row.width)).style(bar),
            row,
        );
        // The pane hit under the legend, pushed BEFORE the point hits so a
        // click on a point that happens to sit on this row still wins (later
        // pushes are topmost, QA-1153).
        hits.push(
            row,
            HitTarget::Pane {
                tool: state.active,
                pane: view.pane(),
            },
        );
    }
    // Point hit regions last, so they beat the legend/pane fill underneath.
    view.record_hits(fe.editor, hits);
    // SC4: the Structural strip in the row the editor reserved under its
    // text; its chips are pushed after the text's points (topmost).
    if let Some(strip) = footer.map(|f| Rect::new(f.x, f.y, f.width, 1).intersection(body)) {
        view.render_strip(
            strip,
            state.structural_compact(),
            &state.theme,
            frame.buffer_mut(),
            hits,
        );
    }
    let inside_row = footer
        .filter(|f| n_inside > 0 && f.height > n_struct)
        .map(|f| Rect::new(f.x, f.y.saturating_add(n_struct), f.width, 1).intersection(body));
    if let Some(row) = inside_row {
        view.render_inside_strip(
            row,
            state.structural_compact(),
            &state.theme,
            frame.buffer_mut(),
            hits,
        );
    }
}

/// Lens shell (insertion-structural.md §3, UX should-fix 4): the host
/// pane's header rule gains `· INSERTION · N + M points` (value +
/// structural) right after its title. Written over the rule's own run of
/// rule glyphs only, so the view switcher on the right is never covered;
/// when the long form does not fit, the count alone stays (never dropped
/// while it fits at all).
fn insertion_rule_count(
    view: &crate::tools::insertion::InsertionView,
    area: Rect,
    body: Rect,
    theme: &crate::theme::Theme,
    buf: &mut Buffer,
) {
    let Some(y) = area.y.checked_sub(1) else {
        return;
    };
    if y < body.y || area.width < 3 {
        return;
    }
    let symbol = |x: u16| buf.cell((x, y)).map(|c| c.symbol().to_owned());
    let is_rule = |s: &Option<String>| {
        matches!(
            s.as_deref(),
            Some(crate::shell::RULE | crate::shell::RULE_FOCUS)
        )
    };
    let right = area.right().min(body.right());
    // The title ends at its trailing space, the first space followed by a
    // rule glyph after the leading glyph.
    let mut start = None;
    let mut x = area.x.saturating_add(2);
    while x.saturating_add(1) < right {
        if symbol(x).as_deref() == Some(" ") && is_rule(&symbol(x.saturating_add(1))) {
            start = Some(x);
            break;
        }
        x = x.saturating_add(1);
    }
    let Some(start) = start else {
        return;
    };
    // The free run of rule glyphs after the title (keep one glyph before
    // whatever follows).
    let mut end = start.saturating_add(1);
    while end < right && is_rule(&symbol(end)) {
        end = end.saturating_add(1);
    }
    // A note between the title and the view switcher (Recast's length cue,
    // QA-2759) gives way to the mode's count: the rule is drawn back over
    // it up to the switcher (the last text on the rule).
    let mut runs: Vec<u16> = Vec::new();
    let mut x = start.saturating_add(1);
    let mut in_text = false;
    while x < right {
        let text = !is_rule(&symbol(x));
        if text && !in_text {
            runs.push(x);
        }
        in_text = text;
        x = x.saturating_add(1);
    }
    if let (true, Some(&last)) = (runs.len() >= 2, runs.last()) {
        let glyph = buf
            .cell((start.saturating_add(1), y))
            .map(|c| (c.symbol().to_owned(), c.style()));
        if let Some((glyph, style)) = glyph {
            let stop = last.saturating_sub(1);
            for x in start.saturating_add(1)..stop {
                if let Some(cell) = buf.cell_mut((x, y)) {
                    cell.set_symbol(&glyph);
                    cell.set_style(style);
                }
            }
            end = stop.max(end);
        }
    }
    let room = end.saturating_sub(start).saturating_sub(1);
    let count = if view.layered().is_empty() {
        format!(
            "{} + {} points ",
            view.points().len(),
            view.structural().len()
        )
    } else {
        format!(
            "{} + {} + {} points ",
            view.points().len(),
            view.structural().len(),
            view.layered().len()
        )
    };
    let long = width(" · INSERTION · ").saturating_add(width(&count));
    let short = width(" · ").saturating_add(width(&count));
    let spans = if long <= room {
        vec![
            ratatui::text::Span::styled(" · ", theme.muted()),
            ratatui::text::Span::styled("INSERTION", theme.accented().add_modifier(Modifier::BOLD)),
            ratatui::text::Span::styled(format!(" · {count}"), theme.muted()),
        ]
    } else if short <= room {
        vec![ratatui::text::Span::styled(
            format!(" · {count}"),
            theme.muted(),
        )]
    } else {
        return;
    };
    buf.set_line(start, y, &Line::from(spans), room);
}

/// Q1 mode cues over the drawn tool (pure; reads this frame's hit map):
/// Mark rows puts a bold `+` in the marker's second cell of every marked row
/// (`info` in colour; the glyph is the cue in 16 colours and `none`,
/// shell.md L22); Resize panes draws the active split's gutter heavy in
/// `border_focus` (`┃`, `━`; L23).
fn render_modes(state: &AppState, buf: &mut Buffer, hits: &HitMap) {
    use crate::shell::quick_menu::ShellMode;
    let theme = &state.theme;
    let Some(tool) = state.active_tool() else {
        return;
    };
    let active = state.active;
    if crate::tools::marks_of(tool).marked_count() > 0 {
        let colour = !theme.reverse_states();
        for (rect, target) in hits.regions() {
            let HitTarget::Row { tool: t, pane, row } = target else {
                continue;
            };
            if *t != active
                || !crate::tools::marks_of(tool).is_marked_row(*pane, *row)
                || rect.width < 2
            {
                continue;
            }
            if let Some(cell) = buf.cell_mut(Position::new(rect.x.saturating_add(1), rect.y)) {
                cell.set_symbol("+");
                let mut st = cell.style().add_modifier(Modifier::BOLD);
                if colour {
                    st = st.fg(theme.info);
                }
                cell.set_style(st);
            }
        }
    }
    if let Some(ShellMode::Resize { boundary, .. }) = state.mode {
        for (rect, target) in hits.regions() {
            if target.gutter() != Some((active, boundary)) {
                continue;
            }
            let r = rect.intersection(buf.area);
            for y in r.top()..r.bottom() {
                for x in r.left()..r.right() {
                    if let Some(cell) = buf.cell_mut(Position::new(x, y)) {
                        let heavy = match cell.symbol() {
                            "│" | "┃" => "┃",
                            "─" | "━" => "━",
                            _ => continue,
                        };
                        cell.set_symbol(heavy);
                        cell.set_style(
                            cell.style()
                                .fg(theme.border_focus)
                                .remove_modifier(Modifier::DIM),
                        );
                    }
                }
            }
        }
    }
}

/// Restyles the control under the pointer (see the module docs). A
/// disabled menu row never lights up: it cannot run.
fn paint_hover(state: &AppState, hits: &HitMap, buf: &mut Buffer) {
    let Some(p) = &state.pointer else { return };
    let Some(region) = hits.hover_at(p.column, p.row) else {
        return;
    };
    if let (HitTarget::MenuRow { level, row }, Some(Overlay::Menu(m))) =
        (&region.target, &state.overlay)
    {
        let enabled = m
            .levels()
            .get(*level)
            .and_then(|l| l.entries.get(*row))
            .is_some_and(crate::menu::Entry::selectable);
        if !enabled {
            return;
        }
    }
    // QA-2740: a menu row's region can reach its frame (a menu opened at
    // column 0 is pushed right onto its border): the hover stays inside.
    let menu_row = matches!(region.target, HitTarget::MenuRow { .. });
    // An entry of the top bar lights over the panel's rows, in its colours.
    let top = state.overlay.is_none() && state.scry.is_none();
    if let Some(panel) = crate::shell::top_panel::of(hits).filter(|_| top) {
        if region.rect.intersection(panel) == region.rect {
            crate::shell::top_panel::paint_hover(panel, region.rect, buf, &state.theme);
            return;
        }
    }
    let rect = region.rect.intersection(buf.area);
    for y in rect.top()..rect.bottom() {
        for x in rect.left()..rect.right() {
            if let Some(cell) = buf.cell_mut(Position::new(x, y)) {
                let edge = x == rect.left() || x.saturating_add(1) == rect.right();
                if menu_row && edge && is_frame_glyph(cell.symbol()) {
                    continue;
                }
                let st = state.theme.hovered(cell.style());
                cell.set_style(st);
            }
        }
    }
}

/// True for a vertical frame cell, in any glyph set (QA-2740).
fn is_frame_glyph(symbol: &str) -> bool {
    matches!(symbol, "│" | "┃" | "║" | "|")
}

/// The notice shown when the terminal is below the minimum size.
fn render_too_small(state: &AppState, area: Rect, frame: &mut Frame) {
    let theme = &state.theme;
    let quit = state
        .labeler()
        .primary_full(&Action::Quit, &state.chain())
        .unwrap_or_else(|| "Ctrl+Q".to_owned());
    let lines = vec![
        Line::styled(
            "Terminal too small",
            Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
        ),
        Line::styled(
            format!(
                "{}×{} · hexe needs at least {MIN_WIDTH}×{MIN_HEIGHT}",
                area.width, area.height
            ),
            Style::default().fg(theme.text),
        ),
        Line::styled("Enlarge the window or reduce the font size.", theme.muted()),
        Line::styled(format!("{quit} quits"), theme.muted()),
    ];
    let rows = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    let top = area.height.saturating_sub(rows) / 2;
    let body = Rect {
        y: area.y.saturating_add(top),
        height: area.height.saturating_sub(top),
        ..area
    };
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        body,
    );
}

/// A count in few cells (playtest E4, the user's answer of 2026-12-13):
/// exact below 10,000, then `10.0k`–`99.9k`, `100k`–`999k`, `1.0M`–`99.9M`,
/// `100M`–`999M`, and on through `B` and `T`. The decimal mark is a dot.
///
/// **Truncated, never rounded**: 99,999 reads `99.9k` and 999,999 reads
/// `999k`, so a count never reads higher than it is and never crosses into
/// the next unit early (no `100.0k`, no `1000k`). From 1,000 T up the
/// number of `T` is written whole.
pub(crate) fn compact_count(n: u64) -> String {
    const UNITS: [(u64, &str); 4] = [
        (1_000, "k"),
        (1_000_000, "M"),
        (1_000_000_000, "B"),
        (1_000_000_000_000, "T"),
    ];
    if n < 10_000 {
        return n.to_string();
    }
    // The largest unit that leaves at least one whole (ten for `k`, whose
    // range starts at 10,000).
    let (unit, suffix) = UNITS
        .iter()
        .rev()
        .find(|(u, _)| n >= *u)
        .copied()
        .unwrap_or((1_000, "k"));
    let whole = n / unit;
    if whole >= 100 {
        return format!("{whole}{suffix}");
    }
    // One decimal, cut off: tenths of the unit that fit in the rest.
    let tenth = (n % unit) / (unit / 10);
    format!("{whole}.{tenth}{suffix}")
}

/// A list position, `12/20`: the row's own number stays exact (it is how
/// one row is told from the next), the total is a [`compact_count`]
/// (`12345/23.4k`).
pub(crate) fn position(at: u64, of: u64) -> String {
    format!("{at}/{}", compact_count(of))
}

/// Display width of `s` in cells.
pub(crate) fn width(s: &str) -> u16 {
    u16::try_from(Line::raw(s).width()).unwrap_or(u16::MAX)
}

/// `s` word-wrapped to lines of at most `max` cells, breaking at spaces;
/// a word wider than `max` is split between characters. Nothing is
/// dropped or replaced with `…` (only the spaces a line breaks at).
pub(crate) fn word_wrap(s: &str, max: u16) -> Vec<String> {
    use unicode_width::UnicodeWidthChar;
    let max = usize::from(max.max(1));
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0usize;
    for word in s.split(' ').filter(|w| !w.is_empty()) {
        let w = usize::from(width(word));
        let gap = usize::from(!line.is_empty());
        if used + gap + w <= max {
            if gap == 1 {
                line.push(' ');
            }
            line.push_str(word);
            used += gap + w;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
            used = 0;
        }
        // On its own line; split it if it is still too wide.
        for c in word.chars() {
            let cw = c.width().unwrap_or(0);
            if used + cw > max && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            line.push(c);
            used += cw;
        }
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

/// Why a TOML file did not load, on one line: a `toml` error's position
/// and message without its source excerpt (the `|`, `3 | oops = 1` and
/// caret rows), the lines joined with ` · ` (`TOML parse error at line 3,
/// column 8 · invalid type: …`).
pub(crate) fn one_line_reason(why: &str) -> String {
    why.lines()
        .map(str::trim)
        .filter(|l| {
            let gutter = l
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .trim_start();
            !l.is_empty() && !gutter.starts_with('|')
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// `s` cut **from the left** to at most `max` cells, starting with `…`
/// when cut (`…/eng/acme`: for paths, whose tail is what the user typed).
pub(crate) fn ellipsize_left(s: &str, max: u16) -> String {
    use unicode_width::UnicodeWidthChar;
    if width(s) <= max {
        return s.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let room = usize::from(max) - 1;
    let mut used = 0usize;
    let mut start = s.len();
    for (i, c) in s.char_indices().rev() {
        let w = c.width().unwrap_or(1);
        if used + w > room {
            break;
        }
        used += w;
        start = i;
    }
    let out = format!("…{}", s.get(start..).unwrap_or_default());
    // Clusters can measure wider than their chars: never overflow.
    if width(&out) <= max {
        out
    } else {
        ellipsize(s, max)
    }
}

/// A row `cells` wide: `left` from the left edge and `right` flush at the
/// other end, `fill` between them. `right` (a count, a badge, a mark) keeps
/// its cells; `left` is cut to what remains and ends in `…`.
pub(crate) fn two_ends(
    left: Vec<ratatui::text::Span<'static>>,
    right: Vec<ratatui::text::Span<'static>>,
    cells: u16,
    fill: Style,
) -> Line<'static> {
    // Saturating: a name from a target can be longer than a `u16` of cells.
    let cells_of = |spans: &[ratatui::text::Span<'static>]| {
        spans
            .iter()
            .fold(0u16, |n, s| n.saturating_add(width(&s.content)))
    };
    let taken = cells_of(&right);
    let mut room = cells.saturating_sub(taken.saturating_add(u16::from(taken > 0)));
    let mut rest = cells_of(&left);
    let mut out = Vec::with_capacity(left.len() + right.len() + 1);
    for s in left {
        let own = width(&s.content);
        rest = rest.saturating_sub(own);
        // What follows does not fit: this part ends in the `…` for it all.
        let cut = own == room && rest > 0;
        let text = if cut {
            ellipsize(&format!("{}…", s.content), room)
        } else {
            ellipsize(&s.content, room)
        };
        room -= width(&text).min(room);
        let done = cut || own > width(&text);
        out.push(ratatui::text::Span::styled(text, s.style));
        if done {
            break;
        }
    }
    let used = cells_of(&out);
    let pad = cells.saturating_sub(used.saturating_add(taken));
    out.push(ratatui::text::Span::styled(" ".repeat(pad.into()), fill));
    out.extend(right);
    Line::from(out)
}

/// `s` cut to at most `max` cells, ending in `…` when cut.
///
/// One pass with a running width, so it stays linear on long runs of
/// zero-width characters (the old prefix-rewidth loop was quadratic).
pub(crate) fn ellipsize(s: &str, max: u16) -> String {
    use unicode_width::UnicodeWidthChar;
    if width(s) <= max {
        return s.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    // Keep one cell for the ellipsis.
    let room = usize::from(max) - 1;
    let mut out = String::new();
    let mut used = 0usize;
    for c in s.chars() {
        let w = c.width().unwrap_or(0);
        if used + w > room {
            break;
        }
        used += w;
        out.push(c);
    }
    // The per-char sum can under-count what `width` measures (a control
    // char is a cell there, an emoji + VS16 two): then keep the longest
    // prefix that fits, found by bisection so it stays O(n log n).
    if usize::from(width(&out)) > room {
        let ends: Vec<usize> = out
            .char_indices()
            .map(|(i, _)| i)
            .skip(1)
            .chain(std::iter::once(out.len()))
            .collect();
        let fits = |k: usize| {
            let end = if k == 0 {
                0
            } else {
                ends.get(k - 1).copied().unwrap_or(0)
            };
            usize::from(width(out.get(..end).unwrap_or_default())) <= room
        };
        let (mut lo, mut hi) = (0, ends.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if fits(mid) {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let end = if lo == 0 {
            0
        } else {
            ends.get(lo - 1).copied().unwrap_or(0)
        };
        out.truncate(end);
    }
    out.push('…');
    out
}

/// A project name for display: hidden characters as `·`, cut to `max`
/// cells with `…`.
pub fn project_name(name: &str, max: u16) -> String {
    let clean: String = name
        .chars()
        .take(usize::from(max) + 1)
        .map(|c| {
            if hexe_core::http::display::is_hidden_char(c) {
                '·'
            } else {
                c
            }
        })
        .collect();
    ellipsize(&clean, max)
}

#[cfg(test)]
mod tests;
