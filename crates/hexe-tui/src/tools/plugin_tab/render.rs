//! Drawing a plugin tab (`docs/ux/plugin-views.md` sections 2 to 5.1).
//! Pure: it reads the tab's cached model and state, writes cells and
//! records hit regions and layout notes; no I/O, no clock.
//!
//! Row 0 is the tab's own: the lens context line (`◇ Title`, the plugin id, the status, the buttons, the
//! row count). Below it the body: the error pane while the plugin is
//! faulted, the loading text before the first model, else one pane per
//! declared pane.
//!
//! A button is hexe's: its brackets, its label cut and cleaned, its hit
//! region a [`HitTarget::Button`] running the one [`Action::PluginView`]
//! (or opening the actions menu). The plugin names an action; it places
//! and draws nothing.

use hexe_core::plugin::view::{
    Align, Column, PaneModel, RowDecl, RowRejects, StyleRole, StyledLine, Truncation, MAX_COLUMNS,
    MAX_ROWS,
};
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};
use ratatui::Frame;

use super::text::{self, Cell};
use super::tree::{Ids, Window};
use super::{marker, PluginTab, BUTTON_CELLS, TITLE_CELLS};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::shell::levels::Level;
use crate::theme::{Depth, Theme};
use crate::tools::lens_tree::Nodes;
use crate::tools::tab::TabId;
use crate::tools::{note_pane_gutters, pane_block, RenderCx, ToolView};
use crate::ui::{ellipsize, width};

/// The frame's tree (ST6.1): every press the tab draws is placed as its
/// node.
struct Placed {
    nodes: Nodes,
    ids: Ids,
}

impl Placed {
    /// Node `id` at `rect` with the press it always had.
    fn at(&self, hits: &mut HitMap, rect: Rect, id: hexe_core::tree::NodeId, press: HitTarget) {
        self.nodes.place_as(hits, rect, id, press);
    }
}

/// The cells of one row of a list or a table, whatever pane holds it: a v1
/// list row is one line, a v1 table row its cells, a `Rows` row (API 1.9)
/// its declared cells. The row is drawn the same either way.
pub(super) trait RowCells {
    /// The row's cells, in column order.
    fn row_cells(&self) -> &[StyledLine];

    /// The first cell (a list row's one line); an empty line when none.
    fn first_cell(&self) -> &StyledLine {
        self.row_cells().first().unwrap_or(&EMPTY_LINE)
    }
}

/// A row without a cell draws as an empty line.
static EMPTY_LINE: StyledLine = StyledLine { spans: Vec::new() };

impl RowCells for StyledLine {
    fn row_cells(&self) -> &[StyledLine] {
        std::slice::from_ref(self)
    }
}

impl RowCells for Vec<StyledLine> {
    fn row_cells(&self) -> &[StyledLine] {
        self
    }
}

impl RowCells for RowDecl {
    fn row_cells(&self) -> &[StyledLine] {
        &self.cells
    }
}

/// What HEXE fixed in a `Rows` pane, in its words (`2 rows without a
/// usable key · 1 bad link`); `None` when nothing was.
pub(super) fn rejects_text(r: &RowRejects) -> Option<String> {
    if r.is_empty() {
        return None;
    }
    let plural = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    let mut parts = Vec::new();
    if r.keys > 0 {
        parts.push(plural(
            r.keys,
            "row without a usable key",
            "rows without a usable key",
        ));
    }
    if r.entities > 0 {
        parts.push(plural(r.entities, "bad link", "bad links"));
    }
    if r.actions > 0 {
        parts.push(plural(
            r.actions,
            "unknown row action",
            "unknown row actions",
        ));
    }
    Some(parts.join(" · "))
}

/// The fixed notice a pane ends in: what the clamp cut, else what it fixed
/// in a `Rows` pane.
pub(super) fn pane_notice(pane: &PaneModel) -> Option<String> {
    let cut = pane.truncated().map(truncation_text);
    let fixed = match pane {
        PaneModel::Rows(r) => rejects_text(&r.rejected),
        _ => None,
    };
    match (cut, fixed) {
        (Some(c), Some(f)) => Some(format!("{c} · {f}")),
        (c, f) => c.or(f),
    }
}

/// Cells between two table columns, and between a label and its value.
const GAP: u16 = 2;
/// The widest a table column is sized to.
const MAX_COL: u16 = 40;
/// The narrowest a table column is shrunk to before columns drop.
const MIN_COL: u16 = 6;
/// Rows a table's column widths are measured from (so they do not jump
/// while scrolling).
const MEASURED_ROWS: usize = 200;
/// The widest a key/value label column gets.
const MAX_LABEL: u16 = 24;
/// The fewest cells a status keeps before it is dropped whole.
const MIN_STATUS: u16 = 12;
/// The same under the lens shell.
const MIN_ROWS_LENS: u16 = 4;
/// Lines of fault text the error pane shows.
const FAULT_LINES: usize = 3;

/// Draws the tab into `area`.
pub(super) fn render(
    tab: &PluginTab,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if area.is_empty() {
        return;
    }
    let strip = Rect { height: 1, ..area };
    let body = Rect {
        y: area.y.saturating_add(1),
        height: area.height.saturating_sub(1),
        ..area
    };
    // The frame's tree: the panes' windows as drawn below (ST6.1).
    let laid = (tab.fault().is_none()
        && tab.model().is_some_and(|m| !m.panes.is_empty())
        && !body.is_empty())
    .then(|| pane_rects(tab, body, cx));
    let windows = laid
        .as_ref()
        .map(|(rects, ..)| windows_of(tab, rects, cx))
        .unwrap_or_default();
    let built = super::tree::build(tab, &windows, cx.show_focus);
    let root = hexe_core::tree::NodeSpec::new(
        crate::dispatch::root_key(),
        hexe_core::tree::Role::Window,
        hexe_core::tree::TreeText::hexe("HEXE"),
    )
    .child(built.spec);
    let placed = Placed {
        nodes: Nodes::new(root, built.resolve),
        ids: Ids::of(tab),
    };
    // The tab's own row: who owns the view (first-visit tours light it).
    hits.name(strip, crate::tutorial::anchor::Region::PluginStrip);
    context_row(tab, strip, frame, hits, &placed, cx);
    if body.is_empty() {
        return;
    }
    if let Some(fault) = tab.fault() {
        error_pane(tab, fault, index, body, frame, hits, &placed, cx);
        return;
    }
    if tab.model().is_none() {
        // No model yet: one block, whatever the view declares, so the
        // text is not squeezed into its first pane.
        let title = tab.tab_title.clone();
        let inner = framed(&title, index, 0, false, body, frame, hits, &placed, cx);
        let second = if tab.is_waiting() {
            Line::styled(
                format!("waiting for {}…", tab.plugin_short()),
                Style::default().fg(cx.theme.warn),
            )
        } else {
            muted(
                format!("{} has not sent this view yet", tab.plugin_short()),
                cx.theme,
            )
        };
        notice(
            inner,
            &[
                headline(&format!("Loading {}", tab.tab_title), cx.theme),
                second,
            ],
            frame,
        );
        return;
    }
    if tab.model().is_some_and(|m| m.panes.is_empty()) {
        let title = tab.tab_title.clone();
        let inner = framed(&title, index, 0, false, body, frame, hits, &placed, cx);
        notice(
            inner,
            &[
                headline("Nothing to show", cx.theme),
                muted(
                    format!("{} sent an empty view", tab.plugin_short()),
                    cx.theme,
                ),
            ],
            frame,
        );
        return;
    }
    let Some((rects, solo, narrow)) = laid else {
        return;
    };
    panes(
        tab,
        index,
        body,
        (rects, solo, narrow),
        frame,
        hits,
        &placed,
        cx,
    );
}

/// What each pane shows in this frame (the tree's windows): a list's or
/// table's first row and body height, a text or key/value pane's first
/// line and height; a pane the frame does not draw is hidden.
fn windows_of(tab: &PluginTab, rects: &[Rect], cx: &RenderCx) -> Vec<Window> {
    let focus = tab.panes().focus();
    rects
        .iter()
        .enumerate()
        .map(|(i, rect)| {
            if rect.is_empty() {
                return Window {
                    hidden: true,
                    ..Window::default()
                };
            }
            let inner = pane_block("", cx.show_focus && focus == i, cx.theme).inner(*rect);
            let body = body_of(tab.pane(i), inner);
            let rows = usize::from(body.height);
            let first = if tab.selectable(i) {
                let len = tab.pane(i).map_or(0, PaneModel::len);
                tab.list_top(i, len, rows)
            } else {
                tab.pos(i, body.height, body.width).line
            };
            Window {
                first,
                count: rows,
                hidden: false,
            }
        })
        .collect()
}

/// The model's status as cells, or the waiting notice in its place. Once
/// the plugin has been silent for half a minute the notice names the way
/// out: Extensions, where it can be disabled (a call that never returns
/// cannot be stopped from here).
fn status_cells(tab: &PluginTab, cx: &RenderCx) -> Vec<Cell> {
    if tab.fault().is_some() {
        return Vec::new();
    }
    if tab.is_waiting() {
        let mut text = format!("waiting for {}…", tab.plugin_short());
        if tab.waiting_long() {
            let show = Action::Shell(crate::shell::quick_menu::ShellCmd::Extensions);
            match cx.labels.primary_full(&show, &tab.focus_chain()) {
                Some(key) => text.push_str(&format!(" · {key} opens Extensions to disable it")),
                None => text.push_str(" · open Extensions to disable it"),
            }
        }
        return text::plain_cells(&text, StyleRole::Warn);
    }
    tab.model()
        .and_then(|m| m.status.as_ref())
        .map(text::cells)
        .unwrap_or_default()
}

/// One button of the tab's row.
struct Button {
    /// What it says between the brackets.
    label: String,
    /// What a click runs.
    action: Action,
    /// Drawn as unavailable (a click says why).
    disabled: bool,
    /// Its node in the frame's tree.
    node: hexe_core::tree::NodeId,
}

impl Button {
    /// Cells it takes: `[ label ]`.
    fn width(&self) -> u16 {
        width(&self.label).saturating_add(4)
    }
}

/// The glyph of the button that opens the actions menu.
fn more_glyph(theme: &Theme) -> &'static str {
    if theme.glyphs == crate::shell::glyphs::Glyphs::Plain {
        "..."
    } else {
        "⋯"
    }
}

/// The view's action buttons that fit in `room` cells, and the `[ ⋯ ]`
/// button after them: buttons give way whole, from the right; `[ ⋯ ]`
/// stays while the view has any action (it opens the menu that lists
/// them all).
fn buttons(tab: &PluginTab, room: u16, theme: &Theme) -> Vec<Button> {
    let actions = tab.actions();
    if actions.is_empty() {
        return Vec::new();
    }
    let ids = Ids::of(tab);
    let more = Button {
        label: more_glyph(theme).to_owned(),
        action: Action::PluginViewActions,
        disabled: false,
        node: ids.more(),
    };
    let mut out: Vec<Button> = Vec::new();
    let mut used = more.width();
    for a in actions {
        let Some(action) = tab.run_action(&a.id) else {
            continue;
        };
        let b = Button {
            label: ellipsize(&a.label, BUTTON_CELLS),
            action,
            disabled: a.blocked.is_some(),
            node: ids.button(&a.id),
        };
        // One cell between two buttons.
        let need = b.width().saturating_add(1);
        if used.saturating_add(need) > room {
            break;
        }
        used = used.saturating_add(need);
        out.push(b);
    }
    out.push(more);
    out
}

/// Cells `buttons` take side by side.
fn buttons_width(buttons: &[Button]) -> u16 {
    let gaps = u16::try_from(buttons.len().saturating_sub(1)).unwrap_or(u16::MAX);
    buttons
        .iter()
        .fold(gaps, |w, b| w.saturating_add(b.width()))
}

/// Draws `buttons` ending at `right` on `row` and records each as a hit
/// target; the leftmost cell they take.
#[allow(clippy::too_many_arguments)] // one draw call per row of buttons
fn draw_buttons(
    buttons: &[Button],
    row: Rect,
    right: u16,
    bar: Style,
    frame: &mut Frame,
    hits: &mut HitMap,
    placed: &Placed,
    theme: &Theme,
) -> u16 {
    let total = buttons_width(buttons);
    let mut x = right.saturating_sub(total).max(row.x);
    let left = x;
    for b in buttons {
        let w = b.width().min(row.right().saturating_sub(x));
        if w == 0 {
            break;
        }
        let rect = Rect { x, width: w, ..row };
        let text = if b.disabled {
            bar.fg(theme.text_disabled)
        } else {
            bar.fg(theme.text)
        };
        let edge = bar.fg(theme.border);
        let line = Line::from(vec![
            Span::styled("[ ", edge),
            Span::styled(b.label.clone(), text),
            Span::styled(" ]", edge),
        ]);
        frame.render_widget(Paragraph::new(line).style(bar), rect);
        placed.at(
            hits,
            rect,
            b.node,
            HitTarget::Button(Box::new(b.action.clone())),
        );
        x = x.saturating_add(w).saturating_add(1);
    }
    left
}

/// `status` cut to `room` cells; nothing when fewer than [`MIN_STATUS`]
/// would be left of a longer one.
fn fit_status(status: &[Cell], room: u16) -> Vec<Cell> {
    if text::width(status) > room && room < MIN_STATUS {
        return Vec::new();
    }
    text::fit(status, room)
}

/// The row count the lens context line ends in: the first list or table.
fn count_text(tab: &PluginTab) -> Option<String> {
    match tab.model()?.panes.first()? {
        pane @ (PaneModel::List { .. } | PaneModel::Table { .. } | PaneModel::Rows(_)) => {
            Some(bare_count(pane.len(), pane.truncated()))
        }
        _ => None,
    }
}

/// `N`, or `N+` when the engine dropped rows: the bare number the lens
/// context line and the position cue show (the pane meta has the noun).
fn bare_count(len: usize, truncated: Option<Truncation>) -> String {
    match truncated {
        Some(Truncation::Rows) => format!("{len}+"),
        _ => len.to_string(),
    }
}

/// `5 rows`, `1 row`, `5000+ rows`.
fn rows_text(len: usize, truncated: Option<Truncation>) -> String {
    match (len, truncated) {
        (n, Some(Truncation::Rows)) => format!("{n}+ rows"),
        (1, _) => "1 row".to_owned(),
        (n, _) => format!("{n} rows"),
    }
}

/// The crumb of a view its `lens_hint` placed under a lens: `in <Lens>`.
/// The tab's context line is its own (no lens switcher), so this is the
/// way back on screen: a click runs the lens's `Go to <Lens>` action.
fn lens_crumb(tab: &PluginTab) -> Option<(String, Action)> {
    let lens = tab.lens()?;
    Some((format!("in {}", lens.title()), lens.go_action()))
}

/// The lens context line: the chip ` ◇ Title `, the crumb `in <Lens>` of
/// a hinted view, the plugin id, the status, the action buttons and the
/// count at the right edge. Give-way: the status, then the plugin id,
/// then the buttons from the right (down to `[ ⋯ ]`), then the lens
/// crumb, then `[ ⋯ ]`; the chip and the count stay.
fn context_row(
    tab: &PluginTab,
    row: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    placed: &Placed,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let bar = Style::default().bg(theme.surface).fg(theme.text);
    frame.render_widget(Block::default().style(bar), row);
    // The view's title, unless the left panel carries it.
    let title = format!("{} {}", marker(theme), tab.tab_title);
    let title = Line::from(if cx.rail {
        Vec::new()
    } else {
        crate::shell::context_line::title_spans(&title, row.width.min(TITLE_CELLS + 5), theme)
    });
    let chip_w = u16::try_from(title.width()).map_or(row.width, |w| w.min(row.width));
    let chip_rect = Rect {
        width: chip_w,
        ..row
    };
    if !cx.rail {
        frame.render_widget(Paragraph::new(title), chip_rect);
        hits.push(chip_rect, crate::shell::context_line::title_press());
        crate::shell::rail::place_title(chip_rect, hits);
        hits.note(
            crate::shell::context_line::CONTEXT_NOTE,
            crate::shell::context_line::CHIP_SLOT,
            LayoutNote::Area(chip_rect),
        );
    }

    let count = count_text(tab).filter(|_| tab.fault().is_none());
    let count_w = count.as_ref().map_or(0, |c| width(c) + 2);
    if let Some(count) = &count {
        let w = width(count).min(row.width.saturating_sub(chip_w));
        let rect = Rect {
            x: row.right().saturating_sub(w.saturating_add(1)),
            width: w,
            ..row
        };
        if rect.x >= chip_rect.right() {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    count.clone(),
                    bar.add_modifier(Modifier::BOLD),
                )),
                rect,
            );
        }
    }
    let gap = 3u16;
    let mut room = row
        .width
        .saturating_sub(chip_w)
        .saturating_sub(count_w)
        .saturating_sub(gap);
    // A hinted view names its lens right after the chip (the chip's own
    // padding and one blank part them). It is kept while it fits whole
    // and leaves the view's actions their `[ ⋯ ]`.
    let mut left_edge = chip_rect.right();
    if let Some((text, go)) = lens_crumb(tab) {
        let w = width(&text).saturating_add(1);
        // `[ ⋯ ]` alone (what `buttons` answers with no room), and one
        // cell before it; nothing for a view without actions.
        let more = match buttons_width(&buttons(tab, 0, theme)) {
            0 => 0,
            n => n.saturating_add(1),
        };
        let fits = w.saturating_add(more) <= room;
        if fits {
            let rect = Rect {
                x: chip_rect.right().saturating_add(1),
                width: w.saturating_sub(1),
                ..row
            };
            let (word, name) = text.split_at("in ".len().min(text.len()));
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(word.to_owned(), bar.fg(theme.text_muted)),
                    Span::styled(name.to_owned(), bar),
                ])),
                rect,
            );
            placed.at(
                hits,
                rect,
                placed.ids.crumb(),
                HitTarget::Button(Box::new(go)),
            );
            left_edge = rect.right();
            room = room.saturating_sub(w);
        }
    }
    // The buttons sit before the count and outlast the crumb and the
    // status, except while the plugin is not answering: then the notice
    // (and the way out it names) keeps its room and the buttons, which
    // cannot run, give way to `[ ⋯ ]`.
    let for_buttons = if tab.is_waiting() {
        room.saturating_sub(width(tab.plugin()))
            .saturating_sub(text::width(&status_cells(tab, cx)))
            .saturating_sub(5)
    } else {
        room
    };
    let buttons = buttons(tab, for_buttons, theme);
    if !buttons.is_empty() {
        let right = row.right().saturating_sub(count_w.max(1));
        let left = draw_buttons(&buttons, row, right, bar, frame, hits, placed, theme);
        room = left
            .saturating_sub(left_edge)
            .saturating_sub(gap)
            .saturating_sub(1);
    }
    let crumb = tab.plugin().to_owned();
    let crumb_w = width(&crumb);
    if crumb_w > room || room == 0 {
        return;
    }
    let mut spans = vec![Span::styled(crumb, bar.fg(theme.text_muted))];
    let sep = " · ";
    let status = status_cells(tab, cx);
    let status = fit_status(
        &status,
        room.saturating_sub(crumb_w).saturating_sub(width(sep)),
    );
    if !status.is_empty() {
        spans.push(Span::styled(sep, bar.fg(theme.border)));
        spans.extend(text::spans(&status, bar, theme, false));
    }
    let rect = Rect {
        x: left_edge.saturating_add(gap),
        width: room,
        ..row
    };
    frame.render_widget(Paragraph::new(Line::from(spans)).style(bar), rect);
}

/// A bold headline in `text`.
fn headline(text: &str, theme: &Theme) -> Line<'static> {
    Line::styled(
        text.to_owned(),
        Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
    )
}

/// A muted line.
fn muted(text: String, theme: &Theme) -> Line<'static> {
    Line::styled(text, theme.muted())
}

/// Draws `lines` as a state notice: one row down and one cell in from the
/// pane's corner, as the mockups place it.
fn notice(inner: Rect, lines: &[Line<'static>], frame: &mut Frame) {
    let area = Rect {
        x: inner.x.saturating_add(1),
        y: inner.y.saturating_add(1),
        width: inner.width.saturating_sub(2),
        height: inner.height.saturating_sub(1),
    };
    if area.is_empty() {
        return;
    }
    frame.render_widget(
        Paragraph::new(lines.to_vec()).wrap(Wrap { trim: false }),
        area,
    );
}

/// Draws a pane's chrome and records its hit region; the area inside.
#[allow(clippy::too_many_arguments)]
fn framed(
    title: &str,
    index: TabId,
    pane: usize,
    focused: bool,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    placed: &Placed,
    cx: &RenderCx,
) -> Rect {
    placed.at(
        hits,
        rect,
        placed.ids.pane(pane),
        HitTarget::Pane { tool: index, pane },
    );
    let block = pane_block(title, focused, cx.theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    inner
}

/// The error pane: the whole body while the plugin is faulted. Its two
/// buttons are the ways out: reload the plugin here, or open Extensions
/// (where the whole fault text is).
#[allow(clippy::too_many_arguments)] // one draw call, all inputs
fn error_pane(
    tab: &PluginTab,
    fault: &str,
    index: TabId,
    body: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    placed: &Placed,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let inner = framed(
        &tab.tab_title,
        index,
        0,
        false,
        body,
        frame,
        hits,
        placed,
        cx,
    );
    let glyph = if theme.glyphs == crate::shell::glyphs::Glyphs::Plain {
        "x"
    } else {
        "✗"
    };
    let mut lines = vec![Line::styled(
        format!("{glyph} {} failed", tab.plugin_short()),
        Style::default()
            .fg(theme.danger)
            .add_modifier(Modifier::BOLD),
    )];
    // The fault text: escaped, three lines of the pane at most.
    let cols = inner.width.saturating_sub(2).max(1);
    let cells = text::plain_cells(fault, StyleRole::Muted);
    let rows = text::wrap(&cells, cols);
    let more = rows.len() > FAULT_LINES;
    for (n, range) in rows.into_iter().take(FAULT_LINES).enumerate() {
        let row = cells.get(range).unwrap_or_default();
        let mut spans = if more && n + 1 == FAULT_LINES {
            let mut cut = text::fit(row, cols.saturating_sub(1));
            cut.extend(text::plain_cells("…", StyleRole::Muted));
            text::spans(&cut, theme.base(), theme, false)
        } else {
            text::spans(row, theme.base(), theme, false)
        };
        if spans.is_empty() {
            spans.push(Span::raw(""));
        }
        lines.push(Line::from(spans));
    }
    lines.push(Line::default());
    // How to get out of it. A key is named only when one is bound; the
    // buttons below work either way.
    let reload = Action::PluginViewReload;
    let show = Action::Shell(crate::shell::quick_menu::ShellCmd::Extensions);
    let chain = tab.focus_chain();
    let mut keys: Vec<Span<'static>> = Vec::new();
    for (action, does) in [(&reload, " reloads it"), (&show, " opens Extensions")] {
        if let Some(key) = cx.labels.primary_full(action, &chain) {
            if !keys.is_empty() {
                keys.push(Span::styled(" · ", theme.muted()));
            }
            keys.push(Span::styled(key, theme.key_label()));
            keys.push(Span::styled(does, theme.muted()));
        }
    }
    if !keys.is_empty() {
        lines.push(Line::from(keys));
    }
    // The buttons' row: drawn below, where the hit regions go.
    let at = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    notice(inner, &lines, frame);
    let row = Rect {
        x: inner.x.saturating_add(1),
        y: inner.y.saturating_add(1).saturating_add(at),
        width: inner.width.saturating_sub(2),
        height: 1,
    };
    if row.y >= inner.bottom() || row.width == 0 {
        return;
    }
    let buttons = [
        Button {
            label: "Reload plugin".to_owned(),
            action: reload,
            disabled: false,
            node: placed.ids.reload(),
        },
        Button {
            label: "Open Extensions".to_owned(),
            action: show,
            disabled: false,
            node: placed.ids.extensions(),
        },
    ];
    let right = row
        .x
        .saturating_add(buttons_width(&buttons))
        .min(row.right());
    draw_buttons(
        &buttons,
        row,
        right,
        theme.base(),
        frame,
        hits,
        placed,
        theme,
    );
}

/// Where the panes go in `body`, and whether only the focused one shows.
/// Under the lens shell below 100 cells the panes stack; a stack whose
/// panes would be too short shows one pane at a time.
fn pane_rects(tab: &PluginTab, body: Rect, cx: &RenderCx) -> (Vec<Rect>, bool, bool) {
    let geo = cx.theme.shell.geometry();
    let narrow = cx.level == Level::One;
    let n = tab.pane_count();
    let mut rects = if narrow {
        tab.stacked.fit(body, geo).rects
    } else {
        tab.panes().rects_in(body, geo)
    };
    rects.resize(n, Rect::default());
    let stacked = rects
        .windows(2)
        .any(|w| matches!(w, [a, b] if a.x == b.x && a.y != b.y));
    let (chrome, min) = (1, MIN_ROWS_LENS);
    let short = rects.iter().any(|r| r.height.saturating_sub(chrome) < min);
    if stacked && short && n > 1 {
        let focus = tab.panes().focus();
        for (i, r) in rects.iter_mut().enumerate() {
            *r = if i == focus { body } else { Rect::default() };
        }
        return (rects, true, narrow);
    }
    (rects, false, narrow)
}

/// The panes of the view, laid out by [`pane_rects`].
#[allow(clippy::too_many_arguments)] // one draw call, all inputs
fn panes(
    tab: &PluginTab,
    index: TabId,
    body: Rect,
    (rects, solo, narrow): (Vec<Rect>, bool, bool),
    frame: &mut Frame,
    hits: &mut HitMap,
    placed: &Placed,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let focus = tab.panes().focus();
    for (i, rect) in rects.iter().copied().enumerate() {
        if rect.is_empty() {
            continue;
        }
        let focused = cx.show_focus && focus == i;
        placed.at(
            hits,
            rect,
            placed.ids.pane(i),
            HitTarget::Pane {
                tool: index,
                pane: i,
            },
        );
        // The chrome's inner area does not depend on the title, so the
        // meta (which needs the body's size) can be worked out first.
        let inner = pane_block("", focused, theme).inner(rect);
        let body_rect = body_of(tab.pane(i), inner);
        let mut meta: Vec<String> = Vec::new();
        let mut cue = None;
        match tab.pane(i) {
            Some(
                pane @ (PaneModel::List { .. } | PaneModel::Table { .. } | PaneModel::Rows(_)),
            ) => {
                meta.push(rows_text(pane.len(), pane.truncated()));
                let rows = usize::from(body_rect.height);
                if pane.len() > rows && rows > 0 {
                    cue = Some(format!(
                        " {}/{} ",
                        tab.selected(i) + 1,
                        bare_count(pane.len(), pane.truncated())
                    ));
                }
            }
            Some(pane @ PaneModel::Text { .. }) => {
                let pos = tab.pos(i, body_rect.height, body_rect.width);
                if pos != super::Pos::default() {
                    let max = tab.max_pos(i, body_rect.height, body_rect.width);
                    let pct = if pos >= max {
                        100
                    } else {
                        pos.line.saturating_mul(100) / pane.len().max(1)
                    };
                    meta.push(format!("{pct}%"));
                }
            }
            _ => {}
        }
        if solo {
            let chain = tab.pane_chain(i);
            let next = cx
                .labels
                .primary_full(&Action::FocusNext, &chain)
                .map_or_else(String::new, |k| format!(" · {k}"));
            meta.push(format!("pane {} of {}{next}", i + 1, rects.len()));
        }
        if tab.is_waiting() && tab.model().is_some() {
            meta.push("stale".to_owned());
        }
        // The title is the pane's node's (the plugin's, or `Pane N`).
        let mut title = placed
            .nodes
            .get(placed.ids.pane(i))
            .map_or_else(|| tab.pane_title(i).to_owned(), |n| n.label.text.clone());
        if !meta.is_empty() {
            title = format!("{title} · {}", meta.join(" · "));
        }
        let mut block = pane_block(&title, focused, theme);
        if let Some(cue) = cue {
            let line = Line::styled(cue, theme.muted()).alignment(Alignment::Right);
            block = block.title(line);
        }
        frame.render_widget(block, rect);
        pane_body(tab, index, i, inner, focused, frame, hits, placed, cx);
    }
    if !solo {
        crate::shell::draw_separators(frame.buffer_mut(), &rects, theme);
        if narrow {
            // The stack has its own tree and its own gutters (under the
            // lens shell the lower pane's header rule): the frame says
            // which form it drew, so a drag resizes what is on screen.
            hits.note(index, super::STACKED_NOTE, LayoutNote::Area(body));
            crate::tools::note_gutters(
                hits,
                index,
                body,
                &tab.stacked.fit(body, theme.shell.geometry()).gutter_rects(),
            );
        } else {
            // The view's own split. The one-pane form has no gutter.
            note_pane_gutters(hits, index, tab.panes(), body);
        }
    }
}

/// The rows of `inner` a pane's content scrolls in: without the fixed
/// truncation notice, a table's header, and the text panes' one-cell
/// margin.
fn body_of(pane: Option<&PaneModel>, inner: Rect) -> Rect {
    let Some(pane) = pane else {
        return inner;
    };
    let mut body = inner;
    if pane_notice(pane).is_some() && body.height > 1 {
        body.height -= 1;
    }
    match pane {
        PaneModel::Rows(r) if r.is_table() => {
            body.y = body.y.saturating_add(1);
            body.height = body.height.saturating_sub(1);
        }
        PaneModel::Table { .. } => {
            body.y = body.y.saturating_add(1);
            body.height = body.height.saturating_sub(1);
        }
        PaneModel::Text { .. } | PaneModel::KeyValue { .. } => {
            body.x = body.x.saturating_add(1);
            body.width = body.width.saturating_sub(2);
        }
        _ => {}
    }
    body
}

/// The fixed notice a clamped pane ends in (`plugin-views.md` 4.6).
pub(super) fn truncation_text(t: Truncation) -> String {
    match t {
        Truncation::Rows => format!("first {MAX_ROWS} rows shown"),
        Truncation::Text => "cut at 256 KiB".to_owned(),
        Truncation::Columns => format!("first {MAX_COLUMNS} columns shown"),
        Truncation::Cells => "long cells cut".to_owned(),
    }
}

/// What the plugin did not send, for the empty-pane text.
fn empty_noun(pane: Option<&PaneModel>) -> &'static str {
    match pane {
        Some(PaneModel::Text { .. }) => "text",
        Some(PaneModel::KeyValue { .. }) => "details",
        _ => "rows",
    }
}

/// One pane's content inside its chrome.
#[allow(clippy::too_many_arguments)]
fn pane_body(
    tab: &PluginTab,
    index: TabId,
    i: usize,
    inner: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    placed: &Placed,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    if inner.is_empty() {
        return;
    }
    let Some(model) = tab.model() else {
        return;
    };
    let pane = model.panes.get(i);
    if let Some(PaneModel::Unsupported { .. }) = pane {
        notice(
            inner,
            &[
                headline("Unsupported widget", theme),
                muted("needs a newer hexe".to_owned(), theme),
            ],
            frame,
        );
        return;
    }
    if pane.is_none_or(PaneModel::is_empty) {
        // A `Rows` pane may say what its empty state means (its words,
        // escaped as every plugin line); else HEXE says who sent nothing.
        let said = match pane {
            Some(PaneModel::Rows(r)) => r.empty.as_ref().filter(|l| !l.is_empty()),
            _ => None,
        };
        let second = match said {
            Some(line) => {
                let cells = text::fit(&text::row_cells(line), inner.width);
                Line::from(text::spans(&cells, theme.muted(), theme, false))
            }
            None => muted(
                format!(
                    "{} sent no {} for this pane",
                    tab.plugin_short(),
                    empty_noun(pane)
                ),
                theme,
            ),
        };
        notice(inner, &[headline("Nothing to show", theme), second], frame);
        return;
    }
    let Some(pane) = pane else {
        return;
    };
    let body = body_of(Some(pane), inner);
    hits.note(index, i, LayoutNote::Area(body));
    if let Some(said) = pane_notice(pane).filter(|_| inner.height > 1) {
        let row = Rect {
            y: inner.bottom().saturating_sub(1),
            height: 1,
            ..inner
        };
        let line = Line::from(vec![
            Span::styled(" ! ", Style::default().fg(theme.warn)),
            Span::styled(said, theme.muted()),
        ]);
        frame.render_widget(Paragraph::new(line), row);
    }
    match pane {
        PaneModel::List { rows, .. } => {
            list(tab, index, i, rows, body, focused, frame, hits, placed, cx)
        }
        PaneModel::Table { columns, rows, .. } => {
            table(
                tab, index, i, columns, rows, inner, body, focused, frame, hits, placed, cx,
            );
        }
        PaneModel::Text { lines, .. } => {
            text_pane(tab, i, lines, body, frame, cx);
            wrapped_bar(tab, index, i, lines.len(), body, frame, hits, theme);
        }
        PaneModel::KeyValue { pairs, .. } => {
            key_value(tab, i, pairs, body, frame, cx);
            wrapped_bar(tab, index, i, pairs.len(), body, frame, hits, theme);
        }
        // API 1.9: a `Rows` pane draws as the list or the table it is.
        PaneModel::Rows(r) if r.is_table() => {
            table(
                tab, index, i, &r.columns, &r.rows, inner, body, focused, frame, hits, placed, cx,
            );
        }
        PaneModel::Rows(r) => list(
            tab, index, i, &r.rows, body, focused, frame, hits, placed, cx,
        ),
        // Handled above; a variant a newer core adds draws the same way.
        _ => notice(
            inner,
            &[
                headline("Unsupported widget", theme),
                muted("needs a newer hexe".to_owned(), theme),
            ],
            frame,
        ),
    }
}

/// The style of a list or table row and of its marker.
fn row_styles(selected: bool, focused: bool, theme: &Theme) -> (Style, Style, bool) {
    // Unfocused, 16 colours and no colour keep the marker only: a second
    // reversed bar would read as a second focus.
    let lit = selected && (focused || !theme.reverse_states());
    let base = if lit { theme.selected() } else { theme.base() };
    let mark = if selected && focused {
        base.add_modifier(Modifier::BOLD)
    } else if selected && !lit {
        theme.muted()
    } else {
        base
    };
    (base, mark, lit)
}

/// The selection marker of a row.
fn mark_text(selected: bool) -> &'static str {
    if selected {
        crate::tools::FOCUS_MARKER
    } else {
        "  "
    }
}

/// A list: one row, one line.
#[allow(clippy::too_many_arguments)]
fn list<R: RowCells>(
    tab: &PluginTab,
    index: TabId,
    i: usize,
    rows: &[R],
    body: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    placed: &Placed,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let shown = usize::from(body.height);
    let top = tab.list_top(i, rows.len(), shown);
    let sel = tab.selected(i);
    // The bar's cell stays free while the list scrolls (scroll-bar.md §2).
    let bar = u16::from(crate::ui::kit::scrollbar::needed(
        rows.len() as u64,
        shown as u64,
    ));
    for (n, row) in rows.iter().enumerate().skip(top).take(shown) {
        let rect = Rect {
            y: body.y.saturating_add(u16::try_from(n - top).unwrap_or(0)),
            height: 1,
            ..body
        };
        let selected = n == sel;
        let (base, mark, lit) = row_styles(selected, focused, theme);
        let cells = text::fit(
            &text::row_cells(row.first_cell()),
            body.width.saturating_sub(2).saturating_sub(bar),
        );
        let mut spans = vec![Span::styled(mark_text(selected), mark)];
        spans.extend(text::spans(&cells, base, theme, lit));
        frame.render_widget(Paragraph::new(Line::from(spans)).style(base), rect);
        placed.at(
            hits,
            rect,
            placed.ids.row_for(tab, i, n),
            HitTarget::Row {
                tool: index,
                pane: i,
                row: u64::try_from(n).unwrap_or(u64::MAX),
            },
        );
    }
    // A3: the list's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        body,
        (index, i),
        rows.len() as u64,
        top as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// The widths a table's columns get in `avail` cells and how many of the
/// last columns were dropped: natural widths (at most [`MAX_COL`]) if they
/// fit, the last taking the spare room; else the widest shrink first, down
/// to [`MIN_COL`]; else columns drop whole from the right, never the first.
pub(super) fn table_widths(natural: &[u16], avail: u16) -> (Vec<u16>, usize) {
    let n = natural.len();
    let mut keep = n;
    loop {
        let dropped = n - keep;
        let reserve = if dropped > 0 {
            width(&more_cols(dropped)).saturating_add(GAP)
        } else {
            0
        };
        let room = avail.saturating_sub(reserve);
        let mut widths: Vec<u16> = natural
            .iter()
            .take(keep)
            .map(|w| (*w).clamp(1, MAX_COL))
            .collect();
        let gaps = GAP.saturating_mul(u16::try_from(keep.saturating_sub(1)).unwrap_or(u16::MAX));
        let total = |w: &[u16]| w.iter().fold(gaps, |a, b| a.saturating_add(*b));
        while total(&widths) > room {
            let Some(widest) = widths
                .iter_mut()
                .filter(|w| **w > MIN_COL)
                .max_by_key(|w| **w)
            else {
                break;
            };
            *widest -= 1;
        }
        if total(&widths) <= room {
            if dropped == 0 {
                let spare = room - total(&widths);
                if let Some(last) = widths.last_mut() {
                    *last = last.saturating_add(spare);
                }
            }
            return (widths, dropped);
        }
        if keep <= 1 {
            // The first column never drops: it takes what there is.
            return (vec![room.max(1); keep], dropped);
        }
        keep -= 1;
    }
}

/// `+2 cols`.
fn more_cols(dropped: usize) -> String {
    format!("+{dropped} cols")
}

/// The width of a cell's text, counted no further than `cap`.
fn capped_width(line: &StyledLine, cap: u16) -> u16 {
    let mut w = 0u16;
    for c in text::row_cells(line) {
        w = w.saturating_add(c.width);
        if w >= cap {
            return cap;
        }
    }
    w
}

/// `cells` cut to `w` cells and padded to it, to the left or the right.
fn aligned(cells: &[Cell], w: u16, align: Option<Align>) -> Vec<Cell> {
    let mut cut = text::fit(cells, w);
    let pad = w.saturating_sub(text::width(&cut));
    let blank = Cell {
        text: " ".repeat(usize::from(pad)),
        width: pad,
        role: StyleRole::Plain,
        escape: false,
        space: true,
    };
    if pad == 0 {
        cut
    } else if align == Some(Align::Right) {
        let mut out = vec![blank];
        out.append(&mut cut);
        out
    } else {
        cut.push(blank);
        cut
    }
}

/// A table: a fixed header, then rows.
#[allow(clippy::too_many_arguments)]
fn table<R: RowCells>(
    tab: &PluginTab,
    index: TabId,
    i: usize,
    columns: &[Column],
    rows: &[R],
    inner: Rect,
    body: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    placed: &Placed,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let natural: Vec<u16> = columns
        .iter()
        .enumerate()
        .map(|(c, col)| {
            let header = text::width(&text::plain_cells(&col.header, StyleRole::Plain));
            rows.iter()
                .take(MEASURED_ROWS)
                .filter_map(|r| r.row_cells().get(c))
                .map(|cell| capped_width(cell, MAX_COL))
                .fold(header.min(MAX_COL), u16::max)
        })
        .collect();
    // The marker column, and the scroll bar's cell while the rows do not
    // fit (the bar covers the last cell; a cut column keeps its `…`).
    let pad = u16::from(crate::ui::kit::scrollbar::needed(
        rows.len() as u64,
        u64::from(body.height),
    ));
    let (widths, dropped) = table_widths(&natural, inner.width.saturating_sub(2 + pad));
    let gap = || Span::raw(" ".repeat(usize::from(GAP)));

    // The header: muted bold (underlined too where there is no colour).
    let mut head = theme.muted().add_modifier(Modifier::BOLD);
    if theme.depth() == Depth::None {
        head = head.add_modifier(Modifier::UNDERLINED);
    }
    let mut spans = vec![Span::raw("  ")];
    for (c, w) in widths.iter().enumerate() {
        if c > 0 {
            spans.push(gap());
        }
        let col = columns.get(c);
        let cells = text::plain_cells(col.map_or("", |c| c.header.as_str()), StyleRole::Plain);
        let cells = aligned(&cells, *w, col.and_then(|c| c.align));
        for cell in cells {
            spans.push(Span::styled(cell.text, head));
        }
    }
    if dropped > 0 {
        spans.push(gap());
        spans.push(Span::styled(more_cols(dropped), theme.muted()));
    }
    let header = Rect { height: 1, ..inner };
    frame.render_widget(Paragraph::new(Line::from(spans)), header);

    let shown = usize::from(body.height);
    let top = tab.list_top(i, rows.len(), shown);
    let sel = tab.selected(i);
    for (n, row) in rows.iter().enumerate().skip(top).take(shown) {
        let rect = Rect {
            y: body.y.saturating_add(u16::try_from(n - top).unwrap_or(0)),
            height: 1,
            ..body
        };
        let selected = n == sel;
        let (base, mark, lit) = row_styles(selected, focused, theme);
        let mut spans = vec![Span::styled(mark_text(selected), mark)];
        for (c, w) in widths.iter().enumerate() {
            if c > 0 {
                spans.push(Span::styled(" ".repeat(usize::from(GAP)), base));
            }
            let cells = row
                .row_cells()
                .get(c)
                .map(text::row_cells)
                .unwrap_or_default();
            let cells = aligned(&cells, *w, columns.get(c).and_then(|c| c.align));
            spans.extend(text::spans(&cells, base, theme, lit));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)).style(base), rect);
        placed.at(
            hits,
            rect,
            placed.ids.row_for(tab, i, n),
            HitTarget::Row {
                tool: index,
                pane: i,
                row: u64::try_from(n).unwrap_or(u64::MAX),
            },
        );
    }
    // A3: the list's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        body,
        (index, i),
        rows.len() as u64,
        top as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// Read-only text, word-wrapped, from the tab's scroll position.
fn text_pane(
    tab: &PluginTab,
    i: usize,
    lines: &[StyledLine],
    body: Rect,
    frame: &mut Frame,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let pos = tab.pos(i, body.height, body.width);
    let mut y = body.y;
    let mut skip = pos.sub;
    for line in lines.iter().skip(pos.line) {
        if y >= body.bottom() {
            break;
        }
        let cells = text::cells(line);
        for range in text::wrap(&cells, body.width).into_iter().skip(skip) {
            if y >= body.bottom() {
                break;
            }
            let row = cells.get(range).unwrap_or_default();
            let spans = text::spans(row, theme.base(), theme, false);
            frame.render_widget(
                Paragraph::new(Line::from(spans)),
                Rect {
                    y,
                    height: 1,
                    ..body
                },
            );
            y = y.saturating_add(1);
        }
        skip = 0;
    }
}

/// A3: the scroll bar of a text or key/value pane, in the right padding
/// cell beside `body` (the text never reaches it), in lines (pairs): the
/// last screenful starts at the line of the furthest position.
#[allow(clippy::too_many_arguments)] // one draw call per bar, all inputs
fn wrapped_bar(
    tab: &PluginTab,
    index: TabId,
    i: usize,
    len: usize,
    body: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let end = tab.max_pos(i, body.height, body.width).line;
    let at = tab.pos(i, body.height, body.width);
    // A single line taller than the pane has no line to move to: no bar
    // (the wheel and the keys scroll its rows).
    let view = len.saturating_sub(end).max(1);
    crate::ui::kit::scrollbar::pane_with_view(
        Rect {
            width: body.width.saturating_add(1),
            ..body
        },
        (index, i),
        len as u64,
        view as u64,
        at.line as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// The label and value column widths of a key/value pane `cols` cells
/// wide: the label column is the longest label (of the first
/// [`MEASURED_ROWS`]), at most [`MAX_LABEL`] and a third of the pane, at
/// least [`MIN_COL`].
pub(super) fn key_value_widths(pairs: &[(String, StyledLine)], cols: u16) -> (u16, u16) {
    let longest = pairs
        .iter()
        .take(MEASURED_ROWS)
        .map(|(k, _)| text::width(&text::plain_cells(k, StyleRole::Muted)))
        .max()
        .unwrap_or(0);
    let label = longest
        .min(MAX_LABEL)
        .min((cols / 3).max(MIN_COL))
        .max(MIN_COL)
        .min(cols);
    let value = cols.saturating_sub(label).saturating_sub(GAP).max(1);
    (label, value)
}

/// A value's cells; an empty value reads `–`.
pub(super) fn value_cells(value: &StyledLine) -> Vec<Cell> {
    if value.is_empty() {
        return text::plain_cells("–", StyleRole::Muted);
    }
    text::cells(value)
}

/// Label and value pairs; a value wraps under its own column.
fn key_value(
    tab: &PluginTab,
    i: usize,
    pairs: &[(String, StyledLine)],
    body: Rect,
    frame: &mut Frame,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let (label_w, value_w) = key_value_widths(pairs, body.width);
    let pos = tab.pos(i, body.height, body.width);
    let mut y = body.y;
    let mut skip = pos.sub;
    for (label, value) in pairs.iter().skip(pos.line) {
        if y >= body.bottom() {
            break;
        }
        let empty = value.is_empty();
        let cells = value_cells(value);
        let label_cells = text::fit(&text::plain_cells(label, StyleRole::Muted), label_w);
        for (n, range) in text::wrap(&cells, value_w)
            .into_iter()
            .enumerate()
            .skip(skip)
        {
            if y >= body.bottom() {
                break;
            }
            let mut spans = if n == 0 {
                text::spans(&label_cells, theme.base(), theme, false)
            } else {
                Vec::new()
            };
            let lead = if n == 0 { text::width(&label_cells) } else { 0 };
            let pad = label_w.saturating_add(GAP).saturating_sub(lead);
            spans.push(Span::raw(" ".repeat(usize::from(pad))));
            let row = cells.get(range).unwrap_or_default();
            if empty {
                spans.push(Span::styled("–", Style::default().fg(theme.text_disabled)));
            } else {
                spans.extend(text::spans(row, theme.base(), theme, false));
            }
            frame.render_widget(
                Paragraph::new(Line::from(spans)),
                Rect {
                    y,
                    height: 1,
                    ..body
                },
            );
            y = y.saturating_add(1);
        }
        skip = 0;
    }
}
