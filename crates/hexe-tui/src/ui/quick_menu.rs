//! Draws a quick menu (Q1, `docs/ux/shell.md` L19; mocks 1 and 2 of
//! `docs/design/lens-shell-additions.md`): `surface` ground, a thick
//! `border_focus` frame with the title in its top edge, one or two columns
//! of rows. Each row's key is drawn inside its name (`accent`, bold,
//! underlined, so it survives `color = "none"`) or, when the key is not a
//! letter of the name, as a leading key cell in the same style. The
//! selected row is `selected()` with a `▸` in `text` (the letter is the
//! menu's only accent mark). Every row records a hit region that runs it.
//!
//! Pure: the rows come from [`AppState::quick_rows`], built from state.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use super::{ellipsize, width};
use crate::app::AppState;
use crate::eyecandy::motion::Thing;
use crate::hit::{HitMap, HitTarget};
use crate::shell::quick_menu::{key_char, letter_at, Menu, QuickKind, QuickMenu, Row, Trail};
use crate::theme::Theme;

/// Cells of the selection cue (`▸ `) before a row's name.
const CUE: u16 = 2;
/// Blank cells between the two columns of the navigation menu (mock 1).
const COLUMN_GAP: u16 = 5;
/// Narrowest content of the navigation menu's left column (mock 1).
const LEFT_MIN: u16 = 19;
/// Narrowest content of its right column (mock 1).
const RIGHT_MIN: u16 = 24;
/// Narrowest quick menu, frame included (L19).
const MIN_WIDTH: u16 = 40;
/// The gap between a mode row's name and its description (mock 2).
const NAME_GAP: u16 = 3;
/// The gap before a mode row's direct chord (mock 2).
const CHORD_GAP: u16 = 5;

/// One line of a column: a heading, a blank, a row, or a muted note.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Cell {
    Heading(String),
    Blank,
    Row(usize),
    Note(String),
}

/// The lines of each column, top to bottom.
fn columns(kind: QuickKind, menu: &Menu) -> Vec<Vec<Cell>> {
    let mut cols: Vec<Vec<Cell>> = Vec::new();
    for c in 0..menu.columns() {
        let mut lines = Vec::new();
        if kind == QuickKind::Mode {
            lines.push(Cell::Blank);
        }
        if let Some(h) = menu.headings.get(usize::from(c)) {
            lines.push(Cell::Heading(h.clone()));
        }
        let rows: Vec<usize> = menu.column(c).map(|(i, _)| i).collect();
        let inner = menu.inner_heading.as_ref().filter(|_| c == 1);
        let left = menu.left_heading.as_ref().filter(|_| c == 0);
        for i in &rows {
            if let Some((title, at)) = left {
                if at == i {
                    lines.push(Cell::Blank);
                    lines.push(Cell::Heading(title.clone()));
                }
            }
            if let Some((title, at)) = inner {
                if at == i {
                    lines.push(Cell::Blank);
                    lines.push(Cell::Heading(title.clone()));
                }
            }
            for (_, _, title) in menu
                .group_headings
                .iter()
                .filter(|(col, at, _)| *col == c && at == i)
            {
                lines.push(Cell::Blank);
                lines.push(Cell::Heading(title.clone()));
            }
            lines.push(Cell::Row(*i));
        }
        cols.push(lines);
    }
    let first = cols.first_mut();
    if let (Some(col), Some(foot)) = (first, &menu.foot) {
        col.push(Cell::Blank);
        col.push(Cell::Note(foot.clone()));
    }
    // The navigation menu keeps a blank row under its rows (mock 1).
    if kind == QuickKind::Go {
        let tallest = cols.iter().map(Vec::len).max().unwrap_or(0);
        if let Some(col) = cols.iter_mut().find(|c| c.len() == tallest) {
            col.push(Cell::Blank);
        }
    }
    cols
}

/// The Space menu's lines of each column: its rows, and before a row that
/// starts a group (TV5: a plugin view's actions) a blank line and the
/// group's muted heading.
fn space_lines(menu: &Menu) -> Vec<Vec<Cell>> {
    let lines_of = |c: u8| -> Vec<Cell> {
        let mut lines = Vec::new();
        for (i, _) in menu.column(c) {
            for (_, _, title) in menu
                .group_headings
                .iter()
                .filter(|(col, at, _)| *col == c && *at == i)
            {
                lines.push(Cell::Blank);
                lines.push(Cell::Heading(title.clone()));
            }
            lines.push(Cell::Row(i));
        }
        lines
    };
    (0..menu.columns().max(1)).map(lines_of).collect()
}

/// The row a scroll bar selects in `kind`'s menu (playtest A3). The menu
/// shows the lines that end at its selection, so the bar moves the
/// selection (as the palette's does): to show lines from `offset`, `view`
/// of them, the selection's column selects its last enabled row at or
/// above the view's last line; a selection already in view at the top
/// stays.
pub fn select_for_view(
    kind: QuickKind,
    menu: &Menu,
    sel: Option<usize>,
    offset: usize,
    view: usize,
) -> Option<usize> {
    let cols = if kind == QuickKind::Space {
        space_lines(menu)
    } else {
        columns(kind, menu)
    };
    let col = sel
        .and_then(|s| menu.rows.get(s))
        .map_or(0, |r| usize::from(r.column));
    let view = view.max(1);
    let line_of = |i: usize| {
        cols.get(col)
            .and_then(|lines| lines.iter().position(|l| *l == Cell::Row(i)))
    };
    if offset == 0 && sel.and_then(line_of).is_some_and(|l| l < view) {
        return sel;
    }
    let last = offset.saturating_add(view - 1);
    // The last enabled row of a column at or above `last`, and its line.
    let pick = |lines: &Vec<Cell>| {
        lines
            .iter()
            .enumerate()
            .take(last.saturating_add(1))
            .rev()
            .find_map(|(n, c)| match c {
                Cell::Row(i) if menu.rows.get(*i).is_some_and(Row::enabled) => Some((n, *i)),
                _ => None,
            })
    };
    // The selection's column when its row there brings the view to
    // `offset` (the view ends at the selected line); else the column that
    // comes nearest (a short column cannot scroll the menu).
    let own = cols.get(col).and_then(pick);
    if own.is_some_and(|(n, _)| (n + 1).saturating_sub(view) >= offset) {
        return own.map(|(_, i)| i);
    }
    cols.iter()
        .filter_map(pick)
        .max_by_key(|(n, _)| *n)
        .filter(|(n, _)| own.is_none_or(|(o, _)| *n > o))
        .or(own)
        .map(|(_, i)| i)
        .or(sel)
}

/// The key label a row shows before its name, when its key is not a letter
/// of the name (a digit, a symbol, a rebound letter); `None` when the key
/// is highlighted inside the name, or there is no key.
fn lead(row: &Row, labels: crate::keymap::label::KeyLabels) -> Option<String> {
    lead_label(&row.name, &row.key?, labels)
}

/// The key cell drawn before `name` when `key` is not a letter of it (a
/// digit, a symbol, a letter the name has not got); `None` when the key
/// is highlighted inside the name ([`lettered`]).
pub fn lead_label(
    name: &str,
    key: &crate::keymap::KeyChord,
    labels: crate::keymap::label::KeyLabels,
) -> Option<String> {
    match key_char(key) {
        Some(c) if letter_at(name, c).is_some() => None,
        _ => Some(crate::keymap::label::compact(key, labels)),
    }
}

/// Cells a row's name takes (its lead cell included).
fn name_w(row: &Row, labels: crate::keymap::label::KeyLabels) -> u16 {
    let lead = lead(row, labels).map_or(0, |l| width(&l).saturating_add(1));
    lead.saturating_add(width(&row.name))
}

/// Cells of a row's trail.
fn trail_w(row: &Row) -> u16 {
    match &row.trail {
        Trail::None => 0,
        Trail::Count(s, _) | Trail::Chord(s) => width(s),
    }
}

/// A row's description as drawn (the reason when disabled, `● on` when its
/// mode is on).
fn description(row: &Row, theme: &Theme) -> Option<String> {
    if let Some(why) = &row.disabled {
        return Some(why.clone());
    }
    let on = if theme.depth() == crate::theme::Depth::None {
        "on"
    } else {
        "● on"
    };
    match (&row.description, row.on) {
        (Some(d), true) => Some(format!("{d} · {on}")),
        (Some(d), false) => Some(d.clone()),
        (None, true) => Some(on.to_owned()),
        (None, false) => None,
    }
}

/// The content widths of the columns and the menu's inner width.
fn layout(
    kind: QuickKind,
    menu: &Menu,
    labels: crate::keymap::label::KeyLabels,
    theme: &Theme,
) -> (Vec<u16>, u16) {
    match kind {
        QuickKind::Go | QuickKind::Space => {
            let col_w = |c: u8, min: u16| {
                let rows = menu.column(c).map(|(_, r)| {
                    let t = trail_w(r);
                    name_w(r, labels).saturating_add(if t > 0 { t + 2 } else { 0 })
                });
                let heads = menu.headings.get(usize::from(c)).map(|h| width(h));
                rows.chain(heads).max().unwrap_or(0).max(min)
            };
            let left = col_w(0, LEFT_MIN);
            if menu.columns() < 2 {
                return (vec![left], CUE + left + CUE);
            }
            let right = col_w(1, RIGHT_MIN);
            (vec![left, right], CUE + left + COLUMN_GAP + right)
        }
        QuickKind::Mode => {
            let name = menu
                .rows
                .iter()
                .map(|r| name_w(r, labels))
                .max()
                .unwrap_or(0)
                .saturating_add(NAME_GAP);
            let desc = menu
                .rows
                .iter()
                .filter_map(|r| description(r, theme))
                .map(|d| width(&d))
                .max()
                .unwrap_or(0);
            let chord = menu.rows.iter().map(trail_w).max().unwrap_or(0);
            let foot = menu.foot.as_deref().map_or(0, width);
            let body = (name + desc + CHORD_GAP + chord).max(foot);
            (vec![body], CUE + body + 1)
        }
    }
}

/// The frame of a `w`×`h` quick menu in `area` (L19): centred horizontally,
/// its vertical centre at row ⌊0.42·H⌋, clamped to rows 1..H−2.
pub fn place(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height.saturating_sub(2)).max(1);
    let centre = u16::try_from(u32::from(area.height) * 42 / 100).unwrap_or(0);
    let top = centre.saturating_sub(h / 2);
    let max_top = area.height.saturating_sub(1).saturating_sub(h).max(1);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + top.clamp(1, max_top),
        width: w,
        height: h,
    }
}

/// Draws `q` over `area`.
pub fn render(state: &AppState, q: &QuickMenu, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    if q.kind == QuickKind::Space {
        return render_space(state, q, area, frame, hits);
    }
    let theme = &state.theme;
    let labels = state.key_labels;
    let menu = state.quick_rows(q.kind);
    let selected = menu.clamp(q.selected);
    let cols = columns(q.kind, &menu);
    let (widths, inner_w) = layout(q.kind, &menu, labels, theme);
    let lines = cols.iter().map(Vec::len).max().unwrap_or(0);
    let want_w = inner_w
        .saturating_add(2)
        .max(MIN_WIDTH)
        .min(area.width.saturating_sub(4).max(1));
    let want_h = u16::try_from(lines).unwrap_or(u16::MAX).saturating_add(2);
    let rect = place(area, want_w, want_h);
    frame.render_widget(Clear, rect);
    let block = super::overlay::overlay_block(state, q.kind.title());
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    hits.opens(Thing::Menu(q.kind), rect);
    if q.kind == QuickKind::Go {
        hits.name(rect, crate::tutorial::anchor::Region::GoMenu);
    }
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    // Rows that do not fit scroll, the selection first.
    let visible = usize::from(inner.height);
    let sel_line = selected.and_then(|s| {
        cols.iter()
            .find_map(|c| c.iter().position(|l| *l == Cell::Row(s)))
    });
    let offset = sel_line.map_or(0, |l| (l + 1).saturating_sub(visible));
    // Column x offsets inside `inner` (the cue cells first).
    let mut x = inner.x;
    let mut col_x = Vec::new();
    for (i, w) in widths.iter().enumerate() {
        col_x.push(x);
        x = x.saturating_add(CUE).saturating_add(*w);
        if i + 1 < widths.len() {
            x = x.saturating_add(COLUMN_GAP.saturating_sub(CUE));
        }
    }
    let right = inner.x.saturating_add(inner.width);
    // Mode menu: where the descriptions start (mock 2).
    let name_col = menu
        .rows
        .iter()
        .map(|r| name_w(r, labels))
        .max()
        .unwrap_or(0)
        .saturating_add(NAME_GAP)
        .saturating_add(CUE);
    for (c, lines) in cols.iter().enumerate() {
        let Some(cx) = col_x.get(c).copied() else {
            continue;
        };
        // A column runs to the next one's cue (or the inner edge).
        let end = col_x.get(c + 1).copied().unwrap_or(right).min(right);
        let cw = end.saturating_sub(cx);
        for (n, cell) in lines.iter().enumerate().skip(offset).take(visible) {
            let y = inner.y + u16::try_from(n - offset).unwrap_or(0);
            let r = Rect::new(cx, y, cw, 1);
            match cell {
                Cell::Blank => {}
                Cell::Heading(h) => frame.render_widget(
                    Paragraph::new(Span::styled(
                        ellipsize(h, cw.saturating_sub(CUE)),
                        theme.muted(),
                    )),
                    Rect::new(cx.saturating_add(CUE), y, cw.saturating_sub(CUE), 1),
                ),
                Cell::Note(t) => frame.render_widget(
                    Paragraph::new(Span::styled(
                        ellipsize(t, cw.saturating_sub(CUE)),
                        if q.kind == QuickKind::Mode {
                            theme.muted()
                        } else {
                            Style::default().fg(theme.text_disabled)
                        },
                    )),
                    Rect::new(cx.saturating_add(CUE), y, cw.saturating_sub(CUE), 1),
                ),
                Cell::Row(i) => {
                    let Some(row) = menu.rows.get(*i) else {
                        continue;
                    };
                    let sel = selected == Some(*i);
                    let edge = match q.kind {
                        QuickKind::Go | QuickKind::Space => widths.get(c).copied().unwrap_or(0),
                        QuickKind::Mode => name_col,
                    };
                    let line = row_line(q.kind, row, sel, cw, edge, state);
                    frame.render_widget(Paragraph::new(line), r);
                    // A row is a button carrying its own action, so a click
                    // runs exactly what its key runs (and a tutorial anchor
                    // can name it).
                    hits.push(r, HitTarget::Button(Box::new(row.action.clone())));
                }
            }
        }
    }
    // A3: the menu's scroll bar, on its right border, when it is taller
    // than the screen; it moves the selection (`select_for_view`).
    crate::ui::kit::scrollbar::overlay(
        rect,
        inner,
        0,
        lines,
        offset,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// The style of a row's key: `accent`, bold, underlined; plain-underlined
/// on a disabled row.
fn key_style(base: Style, row: &Row, theme: &Theme, sel: bool) -> Style {
    letter_style(base, theme, sel, row.enabled())
}

/// The style of a row's key letter (L19) over `base`: `accent`, bold and
/// underlined, so it still reads in 16 colours and with `color = "none"`;
/// a disabled row keeps only the underline. Shared by every list that
/// draws letters this way (the quick menus, Settings' Sections list).
pub fn letter_style(base: Style, theme: &Theme, sel: bool, enabled: bool) -> Style {
    if enabled {
        theme
            .tint(base, theme.accent, sel)
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
    } else {
        base.add_modifier(Modifier::UNDERLINED)
    }
}

/// `name` as spans in `base`, with the letter `key` types (where
/// [`letter_at`] finds it) in `mark`; `None` draws it plain.
pub fn lettered(name: &str, key: Option<char>, base: Style, mark: Style) -> Vec<Span<'static>> {
    let at = key.and_then(|c| letter_at(name, c));
    name.chars()
        .enumerate()
        .map(|(n, ch)| Span::styled(ch.to_string(), if Some(n) == at { mark } else { base }))
        .collect()
}

/// One row as drawn in `cw` cells: cue, name with its key, then the
/// description and trail (mode menu) or the count (navigation menu).
fn row_line(
    kind: QuickKind,
    row: &Row,
    sel: bool,
    cw: u16,
    edge: u16,
    state: &AppState,
) -> Line<'static> {
    let theme = &state.theme;
    let labels = state.key_labels;
    let base = if sel {
        theme.selected().add_modifier(Modifier::BOLD)
    } else if row.enabled() {
        Style::default().fg(theme.text)
    } else {
        Style::default().fg(theme.text_disabled)
    };
    let mut spans: Vec<Span<'static>> = Vec::new();
    // `▸` is `text` bold, never accent (L19).
    let cue = if sel {
        Span::styled(
            "▸ ",
            theme
                .tint(base, theme.text, sel)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled("  ", base)
    };
    spans.push(cue);
    let mut used = CUE;
    if let Some(l) = lead(row, labels) {
        used = used.saturating_add(width(&l)).saturating_add(1);
        spans.push(Span::styled(l, key_style(base, row, theme, sel)));
        spans.push(Span::styled(" ", base));
    }
    let name_room = cw.saturating_sub(used).saturating_sub(trail_w(row) + 1);
    let name = ellipsize(&row.name, name_room);
    used = used.saturating_add(width(&name));
    let key = row
        .key
        .as_ref()
        .and_then(key_char)
        .filter(|_| lead(row, labels).is_none());
    spans.extend(lettered(&name, key, base, key_style(base, row, theme, sel)));
    let trail = match &row.trail {
        Trail::None => None,
        Trail::Count(s, zero) => Some((
            s.clone(),
            if *zero && !sel {
                Style::default().fg(theme.text_disabled)
            } else {
                base
            },
        )),
        Trail::Chord(s) => Some((s.clone(), theme.tint(base, theme.text_muted, sel))),
    };
    if kind == QuickKind::Mode {
        // Description at the name column's end (mock 2; `edge`).
        if let Some(d) = description(row, theme) {
            let pad = edge.saturating_sub(used);
            spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
            used = used.saturating_add(pad);
            let room = cw
                .saturating_sub(used)
                .saturating_sub(trail.as_ref().map_or(0, |(t, _)| width(t) + 2));
            let d = ellipsize(&d, room);
            let muted = if row.enabled() {
                theme.tint(base, theme.text_muted, sel)
            } else {
                base
            };
            // Intercept's live state reads `warn` + bold when on.
            match d.split_once(" · now ") {
                Some((head, state_word)) if row.warn => {
                    spans.push(Span::styled(format!("{head} · "), muted));
                    spans.push(Span::styled(
                        format!("now {state_word}"),
                        theme
                            .tint(base, theme.warn, sel)
                            .add_modifier(Modifier::BOLD),
                    ));
                }
                _ => spans.push(Span::styled(d.clone(), muted)),
            }
            used = used.saturating_add(width(&d));
        }
    }
    let end = match kind {
        // The count ends at the column's content edge (mock 1).
        QuickKind::Go | QuickKind::Space => CUE.saturating_add(edge).min(cw),
        // The chord ends one cell from the frame (mock 2).
        QuickKind::Mode => cw.saturating_sub(1),
    };
    if let Some((t, st)) = trail {
        let tw = width(&t);
        let pad = end.saturating_sub(used).saturating_sub(tw);
        if used.saturating_add(pad).saturating_add(tw) <= cw {
            spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
            spans.push(Span::styled(t, st));
            used = used.saturating_add(pad).saturating_add(tw);
        }
    }
    // The selection band runs to the column's edge.
    if sel {
        spans.push(Span::styled(
            " ".repeat(usize::from(cw.saturating_sub(used))),
            base,
        ));
    }
    Line::from(spans)
}

// ---- the Space menu (U6, shell.md L11/L24, mock 7) -------------------------

/// Widest Space menu (L11: `min(W, 100)` at column 0).
pub(crate) const SPACE_MAX_WIDTH: u16 = 100;
/// Cells between a Space row's last text and its column's right edge.
const SPACE_TRAIL_GAP: u16 = 2;
/// Below this column width a Space row ends one cell before the edge.
const SPACE_NARROW_COLUMN: u16 = 18;

/// The rect a Space-menu-style overlay of `rows` content rows takes in
/// `area`: column 0, `min(W, 100)` wide, its last row just above the status
/// line (the top edge included in the height), never above row 0.
pub fn above_status(area: Rect, rows: u16) -> Rect {
    let w = area.width.min(SPACE_MAX_WIDTH);
    let room = area.height.saturating_sub(1);
    let h = rows.saturating_add(1).min(room);
    Rect {
        x: area.x,
        y: area.y + room.saturating_sub(h),
        width: w,
        height: h,
    }
}

/// Draws the top edge `━ Title ━━━…` of a Space-menu-style overlay in
/// `border_focus`, the title bold accent.
fn top_edge(state: &AppState, title: &str, rect: Rect, frame: &mut Frame) {
    let theme = &state.theme;
    let edge = Style::default().fg(theme.border_focus).bg(theme.surface);
    let label = format!(" {title} ");
    let rest = rect.width.saturating_sub(1).saturating_sub(width(&label));
    let line = Line::from(vec![
        Span::styled("━", edge),
        Span::styled(label, theme.accented().bg(theme.surface)),
        Span::styled("━".repeat(usize::from(rest)), edge),
    ]);
    frame.render_widget(Paragraph::new(line), Rect { height: 1, ..rect });
}

/// Draws the Space menu: above the status line on `surface`, four equal
/// columns (Go, Act on, Find, App), each a muted title over its rows.
fn render_space(state: &AppState, q: &QuickMenu, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let menu = state.quick_rows(q.kind);
    let selected = menu.clamp(q.selected);
    let cols = menu.columns().max(1);
    let columns = space_lines(&menu);
    let depth = columns.iter().map(Vec::len).max().unwrap_or(0);
    let rows = u16::try_from(depth).unwrap_or(u16::MAX).saturating_add(1);
    let rect = above_status(area, rows);
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new("").style(Style::default().bg(theme.surface).fg(theme.text)),
        rect,
    );
    hits.push(rect, HitTarget::Overlay);
    hits.opens(Thing::Menu(q.kind), rect);
    hits.name(rect, crate::tutorial::anchor::Region::SpaceMenu);
    top_edge(state, q.kind.title(), rect, frame);
    if rect.height < 2 || rect.width == 0 {
        return;
    }
    // Rows that do not fit scroll, the selection first.
    let visible = usize::from(rect.height.saturating_sub(2));
    let sel_depth = selected.and_then(|s| {
        let col = menu.rows.get(s)?.column;
        columns
            .get(usize::from(col))?
            .iter()
            .position(|l| *l == Cell::Row(s))
    });
    let offset = sel_depth.map_or(0, |d| (d + 1).saturating_sub(visible));
    let cw = rect.width / u16::from(cols);
    let titles_y = rect.y + 1;
    for c in 0..cols {
        let cx = rect.x + cw * u16::from(c);
        // The last column takes the remainder.
        let w = if c + 1 == cols {
            rect.x + rect.width - cx
        } else {
            cw
        };
        if let Some(h) = menu.headings.get(usize::from(c)) {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    ellipsize(h, w.saturating_sub(CUE)),
                    theme.muted().bg(theme.surface),
                )),
                Rect::new(cx.saturating_add(CUE), titles_y, w.saturating_sub(CUE), 1),
            );
        }
        let lines = columns.get(usize::from(c)).map_or(&[][..], Vec::as_slice);
        for (n, cell) in lines.iter().enumerate().skip(offset).take(visible) {
            let y = titles_y + 1 + u16::try_from(n - offset).unwrap_or(0);
            let r = Rect::new(cx, y, w, 1);
            match cell {
                Cell::Row(i) => {
                    let Some(row) = menu.rows.get(*i) else {
                        continue;
                    };
                    let line = space_row_line(row, selected == Some(*i), w, state);
                    frame.render_widget(Paragraph::new(line), r);
                    hits.push(r, HitTarget::Button(Box::new(row.action.clone())));
                }
                Cell::Heading(h) => frame.render_widget(
                    Paragraph::new(Span::styled(
                        ellipsize(h, w.saturating_sub(CUE)),
                        theme.muted().bg(theme.surface),
                    )),
                    Rect::new(cx.saturating_add(CUE), y, w.saturating_sub(CUE), 1),
                ),
                Cell::Blank | Cell::Note(_) => {}
            }
        }
    }
    // A3: the menu's scroll bar, over the last cell of its rows (a row
    // ends two cells before its column's edge), when it is taller than
    // the screen; it moves the selection (`select_for_view`).
    crate::ui::kit::scrollbar::overlay(
        rect,
        Rect::new(
            rect.x,
            titles_y + 1,
            rect.width,
            rect.height.saturating_sub(2),
        ),
        0,
        depth,
        offset,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// One Space-menu row in `cw` cells: cue, the name with its key (inside
/// the name, or a leading key cell), then the count (`text_muted`, a zero
/// `text_disabled`) or a disabled row's reason, ending two cells before the
/// column's edge.
fn space_row_line(row: &Row, sel: bool, cw: u16, state: &AppState) -> Line<'static> {
    let theme = &state.theme;
    let labels = state.key_labels;
    let base = if sel {
        theme.selected().add_modifier(Modifier::BOLD)
    } else if row.enabled() && row.dim {
        Style::default().fg(theme.text_muted).bg(theme.surface)
    } else if row.enabled() {
        Style::default().fg(theme.text).bg(theme.surface)
    } else {
        Style::default().fg(theme.text_disabled).bg(theme.surface)
    };
    let mut spans: Vec<Span<'static>> = Vec::new();
    spans.push(if sel {
        Span::styled(
            "▸ ",
            theme
                .tint(base, theme.text, sel)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled("  ", base)
    });
    let mut used = CUE;
    if let Some(l) = lead(row, labels) {
        used = used.saturating_add(width(&l)).saturating_add(1);
        spans.push(Span::styled(l, key_style(base, row, theme, sel)));
        spans.push(Span::styled(" ", base));
    }
    // A narrow column (60 cells: 15 each) keeps one cell before its edge,
    // the next column's cue still parts them (U6 review).
    let gap = if cw < SPACE_NARROW_COLUMN {
        1
    } else {
        SPACE_TRAIL_GAP
    };
    let end = cw.saturating_sub(gap);
    let (trail, trail_style) = match (&row.disabled, &row.trail) {
        (Some(why), _) => (Some(why.clone()), base),
        (None, Trail::Count(s, zero)) => (
            Some(s.clone()),
            if *zero {
                theme.tint(base, theme.text_disabled, sel)
            } else {
                theme.tint(base, theme.text_muted, sel)
            },
        ),
        (None, Trail::Chord(s)) => (Some(s.clone()), theme.tint(base, theme.text_muted, sel)),
        (None, Trail::None) => (None, base),
    };
    // A count always fits whole; a reason gives way to the name.
    let count_w = match (&row.disabled, &trail) {
        (None, Some(t)) => width(t).saturating_add(1),
        _ => 0,
    };
    let room = end.saturating_sub(used).saturating_sub(count_w);
    // A name that does not fit takes its short form (the letter stays
    // inside the name) before it is cut.
    let short_name = crate::shell::quick_menu::space_short_name(&row.name);
    let mut name = match short_name {
        Some(short) if width(&row.name) > room => short,
        _ => row.name.as_str(),
    };
    // A reason is drawn whole or not at all (a cut one reads as noise): the
    // whole reason, else its short form (`not for a host` → `not here`, U6
    // review); and before a row is left dimmed without a word, its name
    // takes the short form to make the room (CQ-17). The row's disabled
    // colour, its plain-underlined letter and `Enter` (or the letter)
    // toasting the whole reason remain either way. Name and reason are
    // always two cells apart, or they read as one phrase.
    let mut reason = None;
    if let Some(why) = &row.disabled {
        let short_why = crate::shell::quick_menu::space_short_reason(why);
        let shortest = crate::shell::quick_menu::space_shortest_name(&row.name);
        let names = [Some(row.name.as_str()), short_name, shortest];
        'fit: for n in names.into_iter().flatten() {
            for w in [Some(why.as_str()), short_why].into_iter().flatten() {
                if width(n).saturating_add(2).saturating_add(width(w)) <= room {
                    name = n;
                    reason = Some(w.to_owned());
                    break 'fit;
                }
            }
        }
    }
    let name = ellipsize(name, room);
    let key = row
        .key
        .as_ref()
        .and_then(key_char)
        .filter(|_| lead(row, labels).is_none());
    spans.extend(lettered(&name, key, base, key_style(base, row, theme, sel)));
    used = used.saturating_add(width(&name));
    if let Some(t) = trail {
        let t = if row.disabled.is_some() {
            reason.unwrap_or_default()
        } else {
            t
        };
        let tw = width(&t);
        if tw > 0 && used.saturating_add(1).saturating_add(tw) <= end {
            let pad = end.saturating_sub(used).saturating_sub(tw);
            spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
            spans.push(Span::styled(t, trail_style));
            used = end;
        }
    }
    // The selection band runs to the column's edge.
    let fill = if sel {
        base
    } else {
        Style::default().bg(theme.surface)
    };
    spans.push(Span::styled(
        " ".repeat(usize::from(cw.saturating_sub(used))),
        fill,
    ));
    Line::from(spans)
}

/// The save prompt's two lines (E7): the path with its caret, scrolled so
/// the caret (the file name's end) is on screen, then the note.
fn render_path_prompt(
    state: &AppState,
    p: &crate::shell::quick_menu::GoToPrompt,
    rect: Rect,
    frame: &mut Frame,
) {
    let theme = &state.theme;
    let bg = Style::default().bg(theme.surface);
    let text = Style::default().fg(theme.text).bg(theme.surface);
    let sigil = p.kind.sigil();
    let room = usize::from(rect.width.saturating_sub(width(sigil) + 1));
    let chars: Vec<char> = p.input.text().chars().collect();
    let caret = p.input.caret().min(chars.len());
    // One cell for the caret past the end; `…` marks a cut start.
    let start = (caret + 1).saturating_sub(room);
    let mut spans = vec![Span::styled(sigil, theme.key_label().bg(theme.surface))];
    let caret_style = text.add_modifier(Modifier::REVERSED);
    if chars.is_empty() {
        spans.push(Span::styled(" ", caret_style));
        spans.push(Span::styled(
            p.kind.placeholder(),
            Style::default().fg(theme.text_disabled).bg(theme.surface),
        ));
    } else {
        let shown: Vec<char> = chars.iter().skip(start).take(room).copied().collect();
        let at = caret - start;
        let mut before: String = shown.iter().take(at).collect();
        if start > 0 {
            before = std::iter::once('…').chain(before.chars().skip(1)).collect();
        }
        let cur: String = shown.get(at).map_or(" ".to_owned(), char::to_string);
        let after: String = shown.iter().skip(at + 1).collect();
        spans.push(Span::styled(before, text));
        spans.push(Span::styled(cur, caret_style));
        spans.push(Span::styled(after, text));
    }
    frame.render_widget(
        Paragraph::new(clip(Line::from(spans), rect.width)).style(bg),
        Rect::new(rect.x, rect.y + 1, rect.width, 1),
    );
    if rect.height < 3 {
        return;
    }
    if let Some(e) = &p.error {
        let style = if p.quiet {
            Style::default().fg(theme.text_muted).bg(theme.surface)
        } else {
            Style::default()
                .fg(theme.warn)
                .bg(theme.surface)
                .add_modifier(Modifier::BOLD)
        };
        let line = Line::from(vec![
            Span::styled(" ".repeat(usize::from(width(sigil))), bg),
            Span::styled(e.clone(), style),
        ]);
        frame.render_widget(
            Paragraph::new(clip(line, rect.width)).style(bg),
            Rect::new(rect.x, rect.y + 2, rect.width, 1),
        );
    }
}

/// Draws the `go to id…` prompt (U6): `━ Go to id ━━━` above the status
/// line, then `#` and the field with its caret, and the last `Enter`'s
/// reason (`warn`) when it did not go.
pub fn render_go_to_id(
    state: &AppState,
    p: &crate::shell::quick_menu::GoToPrompt,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    // E7: a path fills the line, so its note has the line under it.
    let two = p.kind == crate::shell::quick_menu::PromptKind::SaveFile;
    let rect = above_status(area, if two { 2 } else { 1 });
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new("").style(Style::default().bg(theme.surface).fg(theme.text)),
        rect,
    );
    hits.push(rect, HitTarget::Overlay);
    top_edge(state, p.kind.title(), rect, frame);
    if rect.height < 2 {
        return;
    }
    hits.text_field(Rect {
        y: rect.y + 1,
        height: 1,
        ..rect
    });
    if two {
        render_path_prompt(state, p, rect, frame);
        return;
    }
    let bg = Style::default().bg(theme.surface);
    let text = Style::default().fg(theme.text).bg(theme.surface);
    let mut spans = vec![Span::styled(
        p.kind.sigil(),
        theme.key_label().bg(theme.surface),
    )];
    let chars: Vec<char> = p.input.text().chars().collect();
    let caret = p.input.caret().min(chars.len());
    let caret_style = text.add_modifier(Modifier::REVERSED);
    if chars.is_empty() {
        spans.push(Span::styled(" ", caret_style));
        spans.push(Span::styled(
            p.kind.placeholder(),
            Style::default().fg(theme.text_disabled).bg(theme.surface),
        ));
    } else {
        let before: String = chars.iter().take(caret).collect();
        let at: String = chars.get(caret).map_or(" ".to_owned(), char::to_string);
        let after: String = chars.iter().skip(caret + 1).collect();
        spans.push(Span::styled(before, text));
        spans.push(Span::styled(at, caret_style));
        spans.push(Span::styled(after, text));
    }
    if let Some(e) = &p.error {
        spans.push(Span::styled("   ", bg));
        // A running command (P0.4) is news, not a problem: muted.
        let style = if p.busy {
            Style::default().fg(theme.text_muted).bg(theme.surface)
        } else {
            Style::default()
                .fg(theme.warn)
                .bg(theme.surface)
                .add_modifier(Modifier::BOLD)
        };
        spans.push(Span::styled(e.clone(), style));
    }
    let line = clip(Line::from(spans), rect.width);
    frame.render_widget(
        Paragraph::new(line).style(bg),
        Rect::new(rect.x, rect.y + 1, rect.width, 1),
    );
    // Ctrl+A (E8): the selected text wears the selection tokens.
    crate::line_input::paint_selection(
        &p.input,
        0,
        rect.x.saturating_add(width(p.kind.sigil())),
        rect.y + 1,
        rect.right(),
        theme,
        frame.buffer_mut(),
    );
}

/// `line` cut to `w` cells (a long id or reason never wraps).
fn clip(line: Line<'static>, w: u16) -> Line<'static> {
    let mut left = w;
    let mut out = Vec::new();
    for s in line.spans {
        if left == 0 {
            break;
        }
        let sw = width(&s.content);
        if sw <= left {
            left -= sw;
            out.push(s);
        } else {
            out.push(Span::styled(ellipsize(&s.content, left), s.style));
            left = 0;
        }
    }
    Line::from(out)
}
