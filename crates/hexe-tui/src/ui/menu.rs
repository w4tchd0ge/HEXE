//! Context menu rendering (E3): a pure function of the [`Menu`] state.
//!
//! The root list opens below its anchor cell (the pointer, or the caret)
//! starting at the anchor's column, and flips above it when there is no
//! room below; a submenu opens beside its row, to the right if it fits,
//! else to the left. Every list is clamped to the screen; a list taller
//! than the screen keeps the page the last frame showed and scrolls only as
//! far as its highlighted row makes it, and its `▾ n more` / `▴ n above`
//! cues scroll it a page on their own (so rows that cannot be highlighted
//! can still be read).
//!
//! Rows read `▸ ✓ Label ······ Ctrl+C`: the `▸` marks the highlighted row
//! (so it survives no-colour terminals), `✓` a toggle that is on, and the
//! right side shows the live full label of the item's first binding in
//! the chain the menu opened from, `▸` for a submenu, or a disabled row's
//! reason. The menu does not dim the screen: what it acts on (the
//! selection) stays readable.

use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use super::{ellipsize, width};
use crate::app::AppState;
use crate::hit::{HitMap, HitTarget};
use crate::keymap::label::Labeler;
use crate::keymap::Context;
use crate::menu::{Entry, Level, Menu};
use crate::tools::FOCUS_MARKER;

/// Widest a menu list gets (border included).
pub const MAX_WIDTH: u16 = 56;
/// Widest a list with run-time reasons gets (QA-TX9-T6: a recipe picker's
/// `not for payloads · step 2: …`), screen allowing.
pub const WIDE_MAX_WIDTH: u16 = 96;
/// Cells of a run-time reason in a list of [`MAX_WIDTH`] / [`WIDE_MAX_WIDTH`].
const WHY_CELLS: (u16, u16) = (32, 60);

/// True when a list shows run-time reasons ([`crate::menu::Item::why`]):
/// it may then grow to [`WIDE_MAX_WIDTH`].
fn wide(entries: &[Entry]) -> bool {
    entries
        .iter()
        .any(|e| matches!(e, Entry::Item(i) if i.why.is_some()))
}
/// Cells between a label and its key.
const GAP: u16 = 3;
/// Check-mark column (`✓ `), only in lists with a toggle.
const CHECK: &str = "✓ ";

/// What one row shows.
struct RowText {
    label: String,
    right: String,
    checked: Option<bool>,
    /// `right` is an [`crate::menu::Item::tag`] (danger, bold).
    tagged: bool,
    /// `right` is an [`crate::menu::Item::note`] (muted).
    noted: bool,
    /// An enabled row's [`crate::menu::Item::cue`], drawn left of `right`.
    cue: Option<&'static str>,
    /// The row's icon (K6), drawn in the list's icon column.
    icon: Option<crate::menu::icons::MenuIcon>,
}

/// True when a list has an icon column: icons are on and a row has one.
/// One column for the whole list, so labels stay aligned. A list of two
/// or more rows that would all carry the same icon (the saved Casts, each
/// a `↻`) has none: the mark would tell no row from another. QA-2982: only
/// the rows that carry an icon count — an icon-less row (a check row beside
/// the saved Casts) does not make one `↻` differ from another.
fn icon_column(entries: &[Entry], on: bool) -> bool {
    if !on {
        return false;
    }
    let icons: Vec<Option<crate::menu::icons::MenuIcon>> = entries
        .iter()
        .filter_map(|e| match e {
            Entry::Item(i) => Some(i.icon),
            Entry::Submenu(s) => Some(s.icon),
            Entry::Header(_) | Entry::Separator => None,
        })
        .collect();
    let bearing: Vec<&crate::menu::icons::MenuIcon> = icons.iter().flatten().collect();
    let same = bearing.len() >= 2 && bearing.iter().all(|i| *i == bearing[0]);
    !bearing.is_empty() && !same
}

/// Cells between a row's cue and its right column.
const CUE_GAP: u16 = 2;
/// Fewest label cells a cue leaves: a narrower row drops its cue.
const CUE_MIN_LABEL: u16 = 12;

/// Cells a row's cue takes with its gap (0 without one).
fn cue_cells(t: &RowText) -> u16 {
    t.cue.map_or(0, |c| width(c).saturating_add(CUE_GAP))
}

fn row_text(entry: &Entry, labels: &Labeler, chain: &[Context], wide: bool) -> RowText {
    let why_cells = if wide { WHY_CELLS.1 } else { WHY_CELLS.0 };
    match entry {
        Entry::Item(i) => RowText {
            label: i.label.clone(),
            right: match (i.disabled, i.tag, i.note.as_deref()) {
                // A reason known only at run time (a plugin's) is cut: it
                // must not push the label out of the row. Otherwise a note
                // (the reason with its fix and live key) replaces the short
                // reason.
                (Some(reason), _, note) => i.why.as_ref().map_or_else(
                    || note.unwrap_or(reason).to_owned(),
                    |why| crate::ui::ellipsize(why, why_cells),
                ),
                (None, Some(tag), _) => tag.to_owned(),
                (None, None, Some(note)) => note.to_owned(),
                (None, None, None) => {
                    let keyed = i.chord.as_deref().unwrap_or(&i.action);
                    labels.primary_full(keyed, chain).unwrap_or_default()
                }
            },
            checked: i.checked,
            tagged: i.disabled.is_none() && i.tag.is_some(),
            noted: i.disabled.is_none() && i.tag.is_none() && i.note.is_some(),
            cue: i.cue.filter(|_| i.disabled.is_none()),
            icon: i.icon,
        },
        Entry::Submenu(s) => RowText {
            label: s.label.clone(),
            right: match (s.disabled, s.note.as_deref()) {
                (Some(reason), _) => reason.to_owned(),
                (None, Some(note)) => format!("{note}  ▸"),
                (None, None) => "▸".to_owned(),
            },
            checked: None,
            tagged: false,
            noted: s.disabled.is_none() && s.note.is_some(),
            cue: None,
            icon: s.icon,
        },
        Entry::Header(h) => RowText {
            label: h.clone(),
            right: String::new(),
            checked: None,
            tagged: false,
            noted: false,
            cue: None,
            icon: None,
        },
        Entry::Separator => RowText {
            label: String::new(),
            right: String::new(),
            checked: None,
            tagged: false,
            noted: false,
            cue: None,
            icon: None,
        },
    }
}

/// Width and height a level wants (border included), before clamping.
fn size(level: &Level, labels: &Labeler, chain: &[Context], icons: bool) -> (u16, u16) {
    let icon_w = if icon_column(&level.entries, icons) {
        crate::menu::icons::COLUMN
    } else {
        0
    };
    let checks = level
        .entries
        .iter()
        .any(|e| matches!(e, Entry::Item(i) if i.checked.is_some()));
    let check_w = if checks { width(CHECK) } else { 0 };
    let wide = wide(&level.entries);
    // The icon column is extra (K6): it never costs a label two cells.
    let cap = if wide { WIDE_MAX_WIDTH } else { MAX_WIDTH }.saturating_add(icon_w);
    let inner = level
        .entries
        .iter()
        .map(|e| {
            let t = row_text(e, labels, chain, wide);
            let right = width(&t.right);
            let gap = if right > 0 { GAP } else { 0 };
            width(FOCUS_MARKER)
                .saturating_add(check_w)
                .saturating_add(icon_w)
                .saturating_add(width(&t.label))
                .saturating_add(gap)
                .saturating_add(cue_cells(&t))
                .saturating_add(right)
                .saturating_add(1)
        })
        .max()
        .unwrap_or(0);
    let rows = u16::try_from(level.entries.len()).unwrap_or(u16::MAX);
    (inner.saturating_add(2).min(cap), rows.saturating_add(2))
}

/// Where a pointer-opened root list goes (QA-2170): its row `row` under
/// the pointer cell `a`, the pointer on the row's first inner cell (the
/// `▸` column), so a click without moving lands on that row and never on
/// the backdrop. Shifted, not flipped, to stay on screen: near the right
/// or bottom edge the pointer lands on a later cell or row of the list.
fn place_under_pointer(area: Rect, (w, h): (u16, u16), a: Position, row: usize) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    let a = Position::new(
        a.x.clamp(area.x, area.right().saturating_sub(1).max(area.x)),
        a.y.clamp(area.y, area.bottom().saturating_sub(1).max(area.y)),
    );
    // The row lies inside the border; past the shown rows it is the last.
    let row = u16::try_from(row)
        .unwrap_or(u16::MAX)
        .min(h.saturating_sub(3));
    let x =
        a.x.saturating_sub(1)
            .min(area.right().saturating_sub(w))
            .max(area.x);
    let y =
        a.y.saturating_sub(1)
            .saturating_sub(row)
            .min(area.bottom().saturating_sub(h))
            .max(area.y);
    Rect::new(x, y, w, h)
}

/// Where the root list goes: below `anchor` from its column, above it if
/// it does not fit below; if neither, beside it (one column right, so the
/// cell that was clicked stays visible) as low as it fits. Clamped to
/// `area`.
fn place_root(area: Rect, (w, h): (u16, u16), anchor: Option<Position>) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    let Some(a) = anchor else {
        return Rect::new(
            area.x + (area.width - w) / 2,
            area.y + (area.height - h) / 3,
            w,
            h,
        );
    };
    // The anchor was recorded in an earlier frame: after a resize it can
    // lie outside the screen, and a list placed there is clipped away: an
    // invisible modal that still traps every key. Pull it back onto the
    // last row and column first.
    let a = Position::new(
        a.x.clamp(area.x, area.right().saturating_sub(1).max(area.x)),
        a.y.clamp(area.y, area.bottom().saturating_sub(1).max(area.y)),
    );
    let fit_x = |x: u16| x.min(area.right().saturating_sub(w)).max(area.x);
    let below = a.y.saturating_add(1);
    let (x, y) = if below.saturating_add(h) <= area.bottom() {
        (fit_x(a.x), below)
    } else if a.y >= area.y.saturating_add(h) {
        (fit_x(a.x), a.y - h)
    } else {
        (
            fit_x(a.x.saturating_add(1)),
            area.bottom().saturating_sub(h).max(area.y),
        )
    };
    Rect::new(x, y, w, h)
}

/// Where a submenu goes: beside `row_y` of `parent`, right if it fits,
/// else left, clamped to `area`.
fn place_sub(area: Rect, (w, h): (u16, u16), parent: Rect, row_y: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    let beside =
        parent.right().saturating_add(w) <= area.right() || parent.x >= area.x.saturating_add(w);
    let x = if parent.right().saturating_add(w) <= area.right() {
        parent.right()
    } else if parent.x >= area.x.saturating_add(w) {
        parent.x - w
    } else {
        area.right().saturating_sub(w).max(area.x)
    };
    // The submenu's first row lines up with the row that opened it. When
    // it fits on neither side it must cover part of the parent: it then
    // hangs below that row, so the row and the parent's rows above stay
    // in view (L9 UX §15.26 #3).
    let top = if beside {
        row_y.saturating_sub(1)
    } else {
        row_y.saturating_add(1)
    };
    let y = top.min(area.bottom().saturating_sub(h)).max(area.y);
    Rect::new(x, y, w, h)
}

/// First visible row of a level drawn in `rows` rows: its page
/// ([`Level::drawn`]: what the last frame showed, or a cue asked for),
/// moved only as far as the highlight makes it; clamped so the last page is
/// full. So no row moves under the pointer (QA-MENU-1), and the highlight
/// is always in view (QA-MENU-3). Before its first frame a list starts at
/// its top, or around the row the tutorial's step lights (`lit`), which
/// stays in sight while one page holds it and the highlight.
fn scroll_offset(level: &Level, rows: u16, lit: Option<usize>) -> usize {
    let visible = usize::from(rows).max(1);
    let max = level.entries.len().saturating_sub(visible);
    let opens = lit.map_or(0, |l| l.saturating_sub(visible / 2));
    let from = level.drawn.map_or(opens, |(top, _)| top);
    let top = level.selected.map_or(from, |row| {
        // Never past `row`: a page holds at least one row.
        from.clamp((row + 1).saturating_sub(visible), row)
    });
    top.min(max)
}

/// The rows of a level drawn in `rows` rows from `offset`: a page, less
/// one when it would end on a separator right above the `▾ n more` cue
/// (findings.md section 14 fold 14).
fn shown_rows(level: &Level, rows: u16, offset: usize) -> usize {
    let visible = usize::from(rows);
    let end = offset.saturating_add(visible);
    let cut = end < level.entries.len()
        && end
            .checked_sub(1)
            .and_then(|last| level.entries.get(last))
            .is_some_and(|e| matches!(e, Entry::Separator | Entry::Header(_)));
    if cut {
        visible.saturating_sub(1)
    } else {
        visible
    }
}

/// Where one open level is drawn and which of its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Placed {
    /// The list, border included.
    rect: Rect,
    /// Which rows are drawn.
    page: Page,
}

/// Every open level placed, root first. A clamped page that would end on
/// a separator right above the `▾ n more` cue draws one row less *and*
/// is one row shorter, so its last row is an item and the cue sits right
/// under it (QA-137), never under a blank row. `lit` is the root row the
/// tutorial's step lights ([`scroll_offset`]).
fn place(
    menu: &Menu,
    area: Rect,
    lit: Option<usize>,
    labels: &Labeler,
    icons: bool,
) -> Vec<Placed> {
    let mut out: Vec<Placed> = Vec::new();
    for (i, level) in menu.levels().iter().enumerate() {
        let mut want = size(level, labels, &menu.chain, icons);
        if let (0, Some(rows)) = (i, menu.max_rows) {
            want.1 = want.1.min(rows.saturating_add(2));
        }
        // A titled root is wide enough for its title (` title ` + corners).
        if let (0, Some(t)) = (i, menu.title.as_deref()) {
            let note = menu
                .title_note
                .as_deref()
                .map_or(0, |n| super::width(n).saturating_add(1));
            want.0 = want
                .0
                .max(super::width(t).saturating_add(note).saturating_add(4))
                .min(area.width);
        }
        // So is a root with a footer.
        if let (0, Some(f)) = (i, menu.footer.as_deref()) {
            want.0 = want
                .0
                .max(super::width(f).saturating_add(4))
                .min(area.width);
        }
        let mut rect = match (out.last(), i) {
            (Some(parent), 1..) => {
                let shown = level.parent_row.saturating_sub(parent.page.offset);
                let row_y = parent
                    .rect
                    .y
                    .saturating_add(1)
                    .saturating_add(u16::try_from(shown).unwrap_or(u16::MAX));
                place_sub(area, want, parent.rect, row_y)
            }
            // UA2 (MENU-04): the whole list is shown whenever the screen has
            // the height. Rows that landed above the row under the pointer
            // (pivots) grow the list upward while there is room; against the
            // top edge the list stays whole and that row moves down. Nothing
            // scrolls away behind `▴ n above` (a row that moved is unseen for
            // a moment, QA-2262).
            _ => match (menu.anchor, menu.under_pointer) {
                (Some(a), Some(row)) => place_under_pointer(area, want, a, row),
                (anchor, _) => place_root(area, want, anchor),
            },
        };
        let rows = rect.height.saturating_sub(2);
        let offset = scroll_offset(level, rows, lit.filter(|_| i == 0));
        let shown = shown_rows(level, rows, offset);
        let unused = usize::from(rows).saturating_sub(shown);
        rect.height = rect
            .height
            .saturating_sub(u16::try_from(unused).unwrap_or(0));
        out.push(Placed {
            rect,
            page: Page {
                offset,
                shown,
                visible: usize::from(rows),
            },
        });
    }
    out
}

/// Rects of every open level, root first (tests).
#[cfg(test)]
fn rects(menu: &Menu, area: Rect, labels: &Labeler) -> Vec<Rect> {
    place(menu, area, None, labels, false)
        .into_iter()
        .map(|p| p.rect)
        .collect()
}

/// The part of the screen a menu may cover: all of it but the status bar
/// (QA-137), whose hints (`Enter run · Esc close`) stay readable.
fn menu_area(area: Rect) -> Rect {
    if area.width < super::MIN_WIDTH || area.height < super::MIN_HEIGHT {
        return area;
    }
    Rect {
        height: area.height.saturating_sub(1),
        ..area
    }
}

/// Draws `menu` over `area` and records its rows.
pub fn render(state: &AppState, menu: &Menu, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let labels = state.labeler();
    // While a tutorial step is on, a list leaves the callout its rows and
    // keeps the row the step lights in sight: neither covers the other,
    // however many rows the list has (`tour.md` §5.3).
    let lit = state.tutorial_lit_row(menu);
    let mut room = menu_area(area);
    if state.tutorial_live() {
        let callout = super::tutorial::callout_rows(frame.area().height, lit.is_some());
        room.height = room.height.saturating_sub(callout);
    }
    let placed = place(menu, room, lit, &labels, theme.menu_icons);
    for (li, (level, p)) in menu.levels().iter().zip(placed).enumerate() {
        let rect = p.rect;
        frame.render_widget(Clear, rect);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Thick)
            .border_style(Style::default().fg(theme.border_focus))
            .style(Style::default().bg(theme.surface).fg(theme.text));
        let block = match (li, menu.title.as_deref()) {
            (0, Some(t)) => {
                let room = rect.width.saturating_sub(4);
                let title = crate::tools::proxy::columns::fit(t, room);
                let mut spans = vec![Span::raw(format!(" {title} "))];
                // The chip only where it fits whole after the title.
                if let Some(n) = menu.title_note.as_deref() {
                    if width(&title).saturating_add(width(n)).saturating_add(1) <= room {
                        spans.push(Span::styled(
                            format!("{n} "),
                            Style::default().fg(theme.text_muted),
                        ));
                    }
                }
                block.title(Line::from(spans))
            }
            _ => block,
        };
        let block = match (li, menu.footer.as_deref()) {
            (0, Some(f)) => block.title_bottom(Line::from(Span::styled(
                format!(
                    " {} ",
                    crate::tools::proxy::columns::fit(f, rect.width.saturating_sub(4))
                ),
                Style::default().fg(theme.text_muted),
            ))),
            _ => block,
        };
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        hits.push(rect, HitTarget::Overlay);
        if inner.width == 0 || inner.height == 0 {
            continue;
        }
        let checks = level
            .entries
            .iter()
            .any(|e| matches!(e, Entry::Item(i) if i.checked.is_some()));
        let icons = icon_column(&level.entries, theme.menu_icons);
        let page = p.page;
        let (offset, shown_n) = (page.offset, page.shown);
        overflow_cue(level, li, page, rect, frame, hits, theme);
        // Below the rows (recorded first), above the frame.
        if li == 0 {
            border_under_pointer(menu, level, rect, inner, page, hits);
        }
        for (shown, (ri, entry)) in level
            .entries
            .iter()
            .enumerate()
            .skip(offset)
            .take(shown_n)
            .enumerate()
        {
            let y = inner
                .y
                .saturating_add(u16::try_from(shown).unwrap_or(u16::MAX));
            let row = Rect::new(inner.x, y, inner.width, 1);
            if *entry == Entry::Separator {
                let rule = "─".repeat(usize::from(inner.width));
                frame.render_widget(
                    Paragraph::new(Span::styled(rule, Style::default().fg(theme.border))),
                    row,
                );
                continue;
            }
            if let Entry::Header(h) = entry {
                // A muted, non-selectable group label (QA-1266): indented past
                // the focus-marker column so its rows read as its members, and
                // never a hit target, so a click on it is inert.
                let indent = usize::from(width(FOCUS_MARKER));
                let text = format!("{}{}", " ".repeat(indent), h);
                // A group label starts at the marker column, left of the
                // icons: it names the rows, it is not one of them.
                let style = Style::default()
                    .fg(theme.text_muted)
                    .add_modifier(Modifier::BOLD);
                frame.render_widget(
                    Paragraph::new(Span::styled(ellipsize(&text, inner.width), style)),
                    row,
                );
                continue;
            }
            let selected = level.selected == Some(ri);
            let enabled = entry.enabled();
            // theme.md §5: `selection_fg` on `selection`, or reverse video
            // in 16 colours and no-colour mode (where `selection` is no
            // colour at all), bold either way.
            let base = match (selected, enabled) {
                (true, _) => theme.selected().add_modifier(Modifier::BOLD),
                (false, true) => Style::default().fg(theme.text),
                (false, false) => Style::default().fg(theme.text_disabled),
            };
            let t = row_text(entry, &labels, &menu.chain, wide(&level.entries));
            let right_style = if t.tagged {
                Style::default()
                    .fg(theme.danger)
                    .add_modifier(Modifier::BOLD)
            } else if t.noted {
                Style::default().fg(theme.text_muted)
            } else if enabled {
                Style::default().fg(theme.key)
            } else {
                Style::default().fg(theme.text_disabled)
            };
            // QA-TX9-T6: the reason gives way before the label does (down
            // to 8 cells); the status line shows it whole when highlighted.
            let lead = width(FOCUS_MARKER)
                .saturating_add(if checks { width(CHECK) } else { 0 })
                .saturating_add(if icons { crate::menu::icons::COLUMN } else { 0 });
            let label_need = lead
                .saturating_add(width(&t.label))
                .saturating_add(GAP.min(2))
                .saturating_add(1);
            let right_full = width(&t.right);
            // Only in a list with run-time reasons; other lists keep their
            // reasons whole and cut the label (QA-1155).
            let right_w = if wide(&level.entries) {
                right_full.min(
                    inner
                        .width
                        .saturating_sub(label_need)
                        .max(right_full.min(8)),
                )
            } else {
                right_full
            }
            .min(inner.width.saturating_sub(1));
            let right = ellipsize(&t.right, right_w);
            let mut left = vec![if selected {
                // `▸` in `accent`; in reverse video the row's one colour.
                Span::styled(FOCUS_MARKER, theme.tint(base, theme.accent, true))
            } else {
                Span::raw(" ".repeat(usize::from(width(FOCUS_MARKER))))
            }];
            if icons {
                // K6: before the check column, so `✓` stays by its label.
                // One cell and a space; muted, so the label stays the
                // thing read (a selected or disabled row keeps its style).
                let style = if selected || !enabled {
                    Style::default()
                } else {
                    Style::default().fg(theme.text_muted)
                };
                left.push(match t.icon {
                    Some(i) => Span::styled(format!("{} ", i.symbol(theme.glyphs)), style),
                    None => Span::raw(" ".repeat(usize::from(crate::menu::icons::COLUMN))),
                });
            }
            if checks {
                left.push(Span::raw(match t.checked {
                    Some(true) => CHECK.to_owned(),
                    _ => " ".repeat(usize::from(width(CHECK))),
                }));
            }
            let used = left
                .iter()
                .map(|s| width(&s.content))
                .fold(0u16, u16::saturating_add);
            let gap = if right_w > 0 { GAP.min(2) } else { 0 };
            let room = inner
                .width
                .saturating_sub(used)
                .saturating_sub(right_w)
                .saturating_sub(gap)
                .saturating_sub(1);
            // The cue sits left of the right column; the label gives way to
            // it, down to `CUE_MIN_LABEL` cells (then the cue is dropped).
            let cue = t.cue.filter(|_| {
                room.saturating_sub(cue_cells(&t)) >= CUE_MIN_LABEL.min(width(&t.label))
            });
            let room = room.saturating_sub(if cue.is_some() { cue_cells(&t) } else { 0 });
            left.push(Span::raw(ellipsize(&t.label, room)));
            frame.render_widget(Paragraph::new(Line::from(left)).style(base), row);
            if let Some(cue) = cue {
                let w = width(cue);
                let x = inner
                    .x
                    .saturating_add(inner.width)
                    .saturating_sub(1)
                    .saturating_sub(right_w)
                    .saturating_sub(CUE_GAP)
                    .saturating_sub(w);
                // `accent`; a selected row keeps its one style (reverse
                // video in 16 colours and no-colour mode).
                let style = if selected {
                    base
                } else {
                    base.patch(Style::default().fg(theme.accent))
                };
                frame.render_widget(
                    Paragraph::new(Span::styled(cue, style)),
                    Rect::new(x, y, w, 1),
                );
            }
            if right_w > 0 && right_w < inner.width {
                let kr = Rect::new(inner.x + inner.width - right_w - 1, y, right_w, 1);
                let style = if selected {
                    base
                } else {
                    base.patch(right_style)
                };
                frame.render_widget(Paragraph::new(Span::styled(right, style)), kr);
            }
            hits.push(row, HitTarget::MenuRow { level: li, row: ri });
        }
        // A3: a list taller than the screen gets a scroll bar on its frame
        // (its part is the level).
        crate::ui::kit::scrollbar::overlay(
            rect,
            Rect {
                height: u16::try_from(page.visible)
                    .unwrap_or(u16::MAX)
                    .min(inner.height),
                ..inner
            },
            li,
            level.entries.len(),
            offset,
            frame.buffer_mut(),
            hits,
            theme,
        );
    }
}

/// A pointer-opened list held against the screen's top or left edge has
/// its border under the pointer (QA-2170). That one cell is the nearest
/// shown row too, so a click without moving is never a no-op on the frame.
fn border_under_pointer(
    menu: &Menu,
    level: &Level,
    rect: Rect,
    inner: Rect,
    page: Page,
    hits: &mut HitMap,
) {
    let (Some(a), Some(_)) = (menu.anchor, menu.under_pointer) else {
        return;
    };
    if !rect.contains(a) || inner.contains(a) || page.shown == 0 || inner.width == 0 {
        return;
    }
    let shown = usize::from(a.y.saturating_sub(inner.y)).min(page.shown.saturating_sub(1));
    let ri = page.offset.saturating_add(shown);
    if level
        .entries
        .get(ri)
        .is_some_and(|e| !matches!(e, Entry::Separator | Entry::Header(_)))
    {
        hits.push(
            Rect::new(a.x, a.y, 1, 1),
            HitTarget::MenuRow { level: 0, row: ri },
        );
    }
}

/// Which rows of a level are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Page {
    /// The first shown row.
    offset: usize,
    /// How many rows are drawn (a separator above the cue is not).
    shown: usize,
    /// How many rows fit.
    visible: usize,
}

/// A clamped list's overflow cue (findings.md section 13 request 6,
/// interaction.md section 9 #6): `▴ n above` at the right of the top
/// border, `▾ n more` at the right of the bottom one. A click on either
/// scrolls a page, independently of the highlight (section 14 fold 14),
/// so rows that cannot be highlighted can still be read.
fn overflow_cue(
    level: &Level,
    li: usize,
    page: Page,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &crate::theme::Theme,
) {
    let Page {
        offset,
        shown,
        visible,
    } = page;
    let n = level.entries.len();
    if visible == 0 || n <= visible || rect.height < 2 {
        return;
    }
    let more = n.saturating_sub(offset.saturating_add(shown));
    let style = Style::default().fg(theme.text_muted).bg(theme.surface);
    let mut put = |text: String, short: String, y: u16, top: usize| {
        // A list too narrow for the words keeps the arrow and the number.
        let fits = |t: &String| width(t).saturating_add(2) <= rect.width;
        let Some(text) = [text, short].into_iter().find(fits) else {
            return;
        };
        let w = width(&text);
        let x = rect.right().saturating_sub(1 + w);
        frame.buffer_mut().set_string(x, y, &text, style);
        hits.push(
            Rect::new(x, y, w, 1),
            HitTarget::Button(Box::new(crate::action::Action::MenuPage {
                level: li,
                top,
                visible,
            })),
        );
    };
    if offset > 0 {
        put(
            format!(" ▴ {offset} above "),
            format!(" ▴ {offset} "),
            rect.y,
            offset.saturating_sub(visible),
        );
    }
    if more > 0 {
        // The next page starts after the last shown row, past a separator.
        let next = offset.saturating_add(shown);
        let next = match level.entries.get(next) {
            Some(Entry::Separator) => next.saturating_add(1),
            _ => next,
        };
        put(
            format!(" ▾ {more} more "),
            format!(" ▾ {more} "),
            rect.bottom().saturating_sub(1),
            next,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// K6 follow-up: a list whose rows would all carry one icon has no
    /// icon column (the saved Casts); a mixed list keeps it.
    #[test]
    fn a_list_of_one_and_the_same_icon_has_no_icon_column() {
        use crate::action::Action;
        use crate::menu::Item;
        let item = |a: Action| Entry::Item(Item::new(a));
        let casts = [
            item(Action::QuickCastRun { cast: "a".into() }),
            item(Action::QuickCastRun { cast: "b".into() }),
        ];
        assert!(!icon_column(&casts, true), "every row the same `↻`");
        assert!(icon_column(&casts[..1], true), "one row keeps its icon");
        let mixed = [item(Action::Copy), item(Action::Paste(String::new()))];
        assert!(icon_column(&mixed, true));
        let some = [item(Action::Copy), item(Action::Undo)];
        assert!(icon_column(&some, true));
        assert!(!icon_column(&mixed, false), "switched off");
    }

    /// QA-2982: the same-icon test looks only at the rows that carry an
    /// icon — a checks menu whose saved-Cast rows all carry `↻` beside
    /// icon-less check rows has no icon column.
    #[test]
    fn icon_less_rows_do_not_count_in_the_same_icon_test() {
        use crate::action::Action;
        use crate::menu::Item;
        let item = |a: Action| Entry::Item(Item::new(a));
        let menu = [
            item(Action::Insertion(crate::action::InsertionCmd::Open)),
            item(Action::QuickCastRun { cast: "a".into() }),
            item(Action::QuickCastRun { cast: "b".into() }),
        ];
        assert!(
            !icon_column(&menu, true),
            "the icon-less check row counts for nothing"
        );
    }

    #[test]
    fn root_opens_below_the_anchor_and_flips_above_at_the_bottom() {
        let area = Rect::new(0, 0, 80, 24);
        let r = place_root(area, (20, 8), Some(Position::new(10, 5)));
        assert_eq!(r, Rect::new(10, 6, 20, 8));
        // No room below: the list ends on the row above the anchor.
        let r = place_root(area, (20, 8), Some(Position::new(10, 20)));
        assert_eq!(r, Rect::new(10, 12, 20, 8));
        // Right edge: shifted left to fit.
        let r = place_root(area, (20, 8), Some(Position::new(75, 2)));
        assert_eq!(r, Rect::new(60, 3, 20, 8));
        // Taller than either side: clamped to the screen, covering it.
        let r = place_root(area, (20, 20), Some(Position::new(0, 10)));
        assert_eq!(r, Rect::new(1, 4, 20, 20), "beside the pointer");
        let r = place_root(area, (100, 40), Some(Position::new(79, 23)));
        assert_eq!(r, area);
        // No anchor: centred near the top third.
        let r = place_root(area, (20, 6), None);
        assert_eq!(r, Rect::new(30, 6, 20, 6));
    }

    /// QA-2170: a right-press menu puts its first enabled row under the
    /// pointer, clamped to the screen, so a click without moving is on a
    /// row, never the backdrop.
    #[test]
    fn a_pointer_menu_puts_its_first_enabled_row_under_the_pointer() {
        let area = Rect::new(0, 0, 80, 23);
        let inside = |r: Rect, a: Position, row: u16| {
            let row_y = r.y + 1 + row;
            assert!(a.x > r.x && a.x < r.right() - 1, "{r:?} {a:?}");
            assert_eq!(row_y, a.y, "{r:?} {a:?}");
        };
        let a = Position::new(10, 5);
        let r = place_under_pointer(area, (20, 8), a, 0);
        assert_eq!(r, Rect::new(9, 4, 20, 8));
        inside(r, a, 0);
        // A leading header (row 0) is skipped: row 1 is under the pointer.
        let r = place_under_pointer(area, (20, 8), a, 1);
        inside(r, a, 1);
        // Right edge: shifted left, the pointer still on the row.
        let a = Position::new(79, 5);
        let r = place_under_pointer(area, (20, 8), a, 0);
        assert_eq!(r.right(), 80);
        assert_eq!(r.y + 1, a.y);
        // Bottom: shifted up, the pointer lands on a later row, not a border.
        let a = Position::new(10, 20);
        let r = place_under_pointer(area, (20, 8), a, 0);
        assert_eq!(r.bottom(), 23);
        assert!(a.y > r.y && a.y < r.bottom() - 1, "{r:?}");
        // Top-left corner: the list starts at the screen's edge.
        let r = place_under_pointer(area, (20, 8), Position::new(0, 0), 0);
        assert_eq!((r.x, r.y), (0, 0));
        // Off screen and oversized: still inside.
        for (want, a) in [
            ((100, 40), Position::new(u16::MAX, u16::MAX)),
            ((1, 1), Position::new(0, 0)),
        ] {
            let r = place_under_pointer(area, want, a, usize::MAX);
            assert_eq!(r.intersection(area), r);
        }
    }

    /// Regression: a menu stays open across a resize, so its anchor (and a
    /// submenu's parent) can lie outside the new screen. Every rect must
    /// stay inside it, down to 1×1, or the menu is clipped away while it
    /// still traps input.
    #[test]
    fn rects_stay_on_screen_when_the_anchor_is_off_screen() {
        let sizes = [(1u16, 1u16), (2, 2), (20, 8), (80, 24)];
        let wants = [(1u16, 1u16), (10, 3), (20, 8), (56, 30)];
        let anchors = [
            Position::new(0, 0),
            Position::new(79, 23),
            Position::new(199, 59),
            Position::new(u16::MAX, u16::MAX),
        ];
        for (aw, ah) in sizes {
            for origin in [Position::new(0, 0), Position::new(3, 2)] {
                let area = Rect::new(origin.x, origin.y, aw, ah);
                for want in wants {
                    for a in anchors {
                        let r = place_root(area, want, Some(a));
                        assert_eq!(r.intersection(area), r, "{area:?} {want:?} {a:?}");
                        let sub = place_sub(area, want, r, a.y);
                        assert_eq!(sub.intersection(area), sub, "{area:?} {want:?} {a:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn submenus_open_right_then_left_and_stay_on_screen() {
        let area = Rect::new(0, 0, 80, 24);
        let parent = Rect::new(10, 4, 30, 10);
        assert_eq!(place_sub(area, (20, 6), parent, 7), Rect::new(40, 6, 20, 6));
        let parent = Rect::new(50, 4, 25, 10);
        assert_eq!(place_sub(area, (20, 6), parent, 7), Rect::new(30, 6, 20, 6));
        // Near the bottom: pushed up to fit.
        assert_eq!(place_sub(area, (20, 12), parent, 22).bottom(), 24);
        // Neither side fits: clamped to the right edge.
        let wide = Rect::new(10, 0, 65, 10);
        assert_eq!(place_sub(area, (20, 6), wide, 3).right(), 80);
        // ... and hangs below the row that opened it (L9 UX §15.26 #3).
        assert_eq!(place_sub(area, (20, 6), wide, 3).y, 4);
    }

    fn level(entries: Vec<Entry>) -> Level {
        match Menu::new(entries).levels().first() {
            Some(l) => l.clone(),
            None => panic!("no root"),
        }
    }

    fn row(label: &str) -> Entry {
        crate::menu::Item::new(crate::action::Action::Copy)
            .label(label)
            .into()
    }

    /// findings.md section 14 fold 14: a page asked for with nothing lit
    /// (a cue past the last enabled row) is shown, clamped so the last page
    /// is full. With a row lit the page is the nearest one that shows it
    /// (QA-MENU-3: a terminal that got smaller, a submenu opened by its
    /// letter).
    #[test]
    fn a_page_is_clamped_to_the_content_and_always_shows_the_lit_row() {
        let mut l = level((0..10).map(|i| row(&format!("r{i}"))).collect());
        l.selected = Some(0);
        assert_eq!(scroll_offset(&l, 4, None), 0);
        l.selected = Some(7);
        assert_eq!(scroll_offset(&l, 4, None), 4, "follows the highlight");
        l.drawn = Some((2, 4));
        assert_eq!(scroll_offset(&l, 4, None), 4, "as far as it needs");
        assert_eq!(scroll_offset(&l, 3, None), 5, "in a smaller list too");
        l.selected = None;
        assert_eq!(scroll_offset(&l, 4, None), 2, "a page of its own");
        assert_eq!(scroll_offset(&l, 4, Some(9)), 2, "whatever a tour lights");
        l.drawn = Some((99, 4));
        assert_eq!(scroll_offset(&l, 4, None), 6, "clamped to the content");
        assert_eq!(scroll_offset(&l, 20, None), 0, "everything fits");
    }

    /// The row a tutorial step lights sets the page: it is in sight as long
    /// as one page can hold it and the highlight, and no row moves while
    /// the highlight (a key, the pointer) stays on the page the list opened
    /// with.
    #[test]
    fn a_lit_row_sets_the_page_and_holds_it() {
        for (n, rows) in [(18_usize, 1_u16), (18, 10), (22, 5), (22, 11), (40, 30)] {
            let mut l = level((0..n).map(|i| row(&format!("r{i}"))).collect());
            let page = |top: usize| top..top + usize::from(rows);
            for lit in [0, n / 2, n - 2, n - 1] {
                l.selected = None;
                let opened = scroll_offset(&l, rows, Some(lit));
                for at in 0..n {
                    l.selected = Some(at);
                    let top = scroll_offset(&l, rows, Some(lit));
                    let case = format!("{rows} of {n} rows, lit {lit}, on {at}: from {top}");
                    assert!(page(top).contains(&at), "the highlight is off: {case}");
                    if page(opened).contains(&at) {
                        assert_eq!(top, opened, "the rows moved: {case}");
                    }
                    if at.abs_diff(lit) < usize::from(rows) {
                        assert!(page(top).contains(&lit), "the lit row is off: {case}");
                    }
                }
            }
        }
    }

    /// findings.md section 14 fold 14: a clamped page never ends on a
    /// separator right above the `▾ n more` cue; the last page may.
    #[test]
    fn a_page_does_not_end_on_a_separator_above_the_cue() {
        let mut entries: Vec<Entry> = (0..3).map(|i| row(&format!("a{i}"))).collect();
        entries.push(Entry::Separator);
        entries.extend((0..3).map(|i| row(&format!("b{i}"))));
        let l = level(entries);
        assert_eq!(shown_rows(&l, 4, 0), 3, "row 3 is the separator");
        assert_eq!(shown_rows(&l, 3, 0), 3);
        assert_eq!(shown_rows(&l, 5, 0), 5);
        assert_eq!(shown_rows(&l, 4, 3), 4, "a separator on top is fine");
        // Nothing follows: no cue, so the page stays whole.
        assert_eq!(shown_rows(&l, 7, 0), 7);
    }

    fn labeler(km: &crate::keymap::Keymap) -> Labeler<'_> {
        Labeler::new(km, false, crate::keymap::label::KeyLabels::Physical)
    }

    /// QA-137: a page that would end on a separator above the cue is one
    /// row shorter, so its last row is an item (no blank row under it).
    #[test]
    fn a_cut_page_shrinks_to_its_last_item() {
        let km = crate::keymap::Keymap::defaults().unwrap_or_else(|e| panic!("{e}"));
        let mut entries: Vec<Entry> = (0..3).map(|i| row(&format!("a{i}"))).collect();
        entries.push(Entry::Separator);
        entries.extend((0..3).map(|i| row(&format!("b{i}"))));
        let menu = Menu::new(entries).at(Position::new(0, 0));
        // Six rows of screen: four list rows, the fourth the separator.
        let area = Rect::new(0, 0, 40, 6);
        let placed = place(&menu, area, None, &labeler(&km), false);
        let p = placed.first().copied().unwrap_or_else(|| panic!("root"));
        assert_eq!(p.page.shown, 3);
        assert_eq!(p.page.visible, 4, "pages keep their size");
        assert_eq!(p.rect.height, 5, "three rows and the borders");
        assert_eq!(rects(&menu, area, &labeler(&km)), vec![p.rect]);
        // With room for all, nothing shrinks.
        let p = place(&menu, Rect::new(0, 0, 40, 12), None, &labeler(&km), false);
        assert_eq!(p.first().map(|p| p.rect.height), Some(9));
    }

    /// UA2 (MENU-04): pivots that land above the row under the pointer of
    /// a menu opened near the top grow it downward: every row is shown
    /// (the title's first row is the first pivot), no `▴ n above`.
    #[test]
    fn rows_landing_above_the_pointer_row_stay_on_screen() {
        let km = crate::keymap::Keymap::defaults().unwrap_or_else(|e| panic!("{e}"));
        let tool: Vec<Entry> = (0..4).map(|i| row(&format!("tool{i}"))).collect();
        let mut menu = Menu::new(tool.clone());
        menu.at_pointer(Position::new(10, 2));
        let mut grown: Vec<Entry> = (0..5).map(|i| row(&format!("pivot{i}"))).collect();
        grown.push(Entry::Separator);
        grown.extend(tool);
        assert!(menu.refresh(Menu::new(grown)));
        assert_eq!(menu.under_pointer, Some(6), "follows tool0");
        let area = Rect::new(0, 0, 80, 23);
        let p = place(&menu, area, None, &labeler(&km), false);
        let p = p.first().copied().unwrap_or_else(|| panic!("root"));
        assert_eq!(p.page.offset, 0, "nothing scrolled away");
        assert_eq!(p.page.shown, 10, "every row");
        assert_eq!(p.rect.y, 0, "held at the top edge");
        // Lower down there is room: the pointer row stays under the pointer.
        let mut menu2 = menu.clone();
        menu2.anchor = Some(Position::new(10, 15));
        let p = place(&menu2, area, None, &labeler(&km), false);
        let p = p.first().copied().unwrap_or_else(|| panic!("root"));
        assert_eq!(p.page.shown, 10);
        assert_eq!(p.rect.y + 1 + 6, 15, "tool0 under the pointer");
    }

    /// QA-137: menus never cover the status bar row.
    #[test]
    fn menus_stay_above_the_status_bar() {
        let area = Rect::new(0, 0, 80, 24);
        assert_eq!(menu_area(area), Rect::new(0, 0, 80, 23));
        // Too small for the full layout: there is no status bar.
        let tiny = Rect::new(0, 0, 40, 10);
        assert_eq!(menu_area(tiny), tiny);
    }
}
