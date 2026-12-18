//! The one scroll bar (playtest A3): a track with a thumb sized to the part
//! in view, drawn over the last column (or row) of what it scrolls, and the
//! arithmetic of dragging it.
//!
//! **Where it sits (decided once).** A bar is drawn only when the content
//! does not fit, over the *last cell* of the scrolled area: lists, tables
//! and read-only text never reflow for it (their rows are cut one cell
//! earlier). A wrapping editor is the exception, because there the bar would
//! hide a byte: it gives the bar a column of its own as soon as its content
//! can overflow (`editor::Editor::geometry`).
//!
//! **No per-row work.** Everything here is computed from three numbers
//! (`total`, `view`, `offset`) in the owner's unit, so a list of a hundred
//! thousand rows costs what a list of ten does.
//!
//! **Mouse.** Rendering records the track as one
//! [`HitTarget::ScrollBar`]; the app (`app::scroll_bar`) turns a press on
//! the thumb into a drag that keeps its grab offset and follows the pointer
//! until release wherever it goes, and a press on the track into one page
//! toward the pointer. The wheel over a bar scrolls what the bar is on
//! ([`HitMap::wheel_target`]).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use crate::hit::{HitMap, HitTarget, ScrollAxis, ScrollBar, ScrollOwner};
use crate::shell::glyphs::Glyph;
use crate::theme::{Depth, Theme};
use crate::tools::tab::TabId;

/// Where the thumb sits on a track, in cells from the track's start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thumb {
    /// First cell of the thumb.
    pub pos: u16,
    /// Cells the thumb takes (at least one).
    pub len: u16,
}

/// True when content of `total` does not fit a view of `view`.
pub fn needed(total: u64, view: u64) -> bool {
    view > 0 && total > view
}

/// The furthest offset: the view's start when its end is the content's.
pub fn max_offset(total: u64, view: u64) -> u64 {
    total.saturating_sub(view)
}

/// `a * b / c`, rounded to nearest, without overflow (`c` > 0).
fn scale(a: u64, b: u64, c: u64) -> u64 {
    let c = u128::from(c.max(1));
    let v = (u128::from(a) * u128::from(b) + c / 2) / c;
    u64::try_from(v).unwrap_or(u64::MAX)
}

/// The thumb on a track of `track` cells; `None` when no bar is needed or
/// there is no track. The thumb's length is the visible fraction (at least
/// one cell); it touches an end of the track only when the view does.
pub fn thumb(track: u16, total: u64, view: u64, offset: u64) -> Option<Thumb> {
    if track == 0 || !needed(total, view) {
        return None;
    }
    let t = u64::from(track);
    let len = scale(view, t, total).clamp(1, t);
    let room = t - len;
    let max = max_offset(total, view);
    let offset = offset.min(max);
    let mut pos = scale(offset, room, max).min(room);
    if room >= 2 {
        if offset > 0 && pos == 0 {
            pos = 1;
        }
        if offset < max && pos == room {
            pos = room - 1;
        }
    }
    Some(Thumb {
        pos: u16::try_from(pos).unwrap_or(track),
        len: u16::try_from(len).unwrap_or(track),
    })
}

/// The offset that puts the thumb's first cell at `pos`; `None` when the
/// thumb fills its track (there is nowhere to drag it).
pub fn offset_at(track: u16, total: u64, view: u64, pos: u16) -> Option<u64> {
    let th = thumb(track, total, view, 0)?;
    let room = track.saturating_sub(th.len);
    if room == 0 {
        return None;
    }
    let max = max_offset(total, view);
    let pos = pos.min(room);
    Some(if pos == room {
        max
    } else {
        scale(u64::from(pos), max, u64::from(room)).min(max)
    })
}

/// The pointer's cell along the track, from the track's start; negative
/// before it. A pointer beside the track counts by its row (or column)
/// alone, so a drag keeps following when it leaves the bar.
fn along(track: Rect, axis: ScrollAxis, column: u16, row: u16) -> i32 {
    match axis {
        ScrollAxis::Vertical => i32::from(row) - i32::from(track.y),
        ScrollAxis::Horizontal => i32::from(column) - i32::from(track.x),
    }
}

/// Cells of `track` along `axis`.
fn track_len(track: Rect, axis: ScrollAxis) -> u16 {
    match axis {
        ScrollAxis::Vertical => track.height,
        ScrollAxis::Horizontal => track.width,
    }
}

/// What a press on a bar means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// On the thumb, `grab` cells from its start: a drag begins.
    Thumb {
        /// Cells from the thumb's first cell to the pointer.
        grab: u16,
    },
    /// On the track: show `to`, one page toward the pointer.
    Page {
        /// The offset to show.
        to: u64,
    },
}

/// Reads a press at `(column, row)` on `bar`, drawn on `track`.
pub fn press(track: Rect, bar: &ScrollBar, column: u16, row: u16) -> Option<Press> {
    let th = thumb(track_len(track, bar.axis), bar.total, bar.view, bar.offset)?;
    let p = along(track, bar.axis, column, row);
    let start = i32::from(th.pos);
    let end = start + i32::from(th.len);
    let max = max_offset(bar.total, bar.view);
    let page = bar.view.max(1);
    if bar.jump && (p < start || p >= end) {
        return Some(Press::Thumb { grab: th.len / 2 });
    }
    Some(if p < start {
        Press::Page {
            to: bar.offset.min(max).saturating_sub(page),
        }
    } else if p >= end {
        Press::Page {
            to: bar.offset.saturating_add(page).min(max),
        }
    } else {
        Press::Thumb {
            grab: u16::try_from(p - start).unwrap_or(0),
        }
    })
}

/// The offset a drag asks for with the pointer at `(column, row)`: the
/// thumb's start stays `grab` cells before the pointer, clamped to the
/// track. `None` when the thumb cannot move.
pub fn drag(track: Rect, bar: &ScrollBar, grab: u16, column: u16, row: u16) -> Option<u64> {
    let len = track_len(track, bar.axis);
    let p = along(track, bar.axis, column, row) - i32::from(grab);
    let pos = u16::try_from(p.clamp(0, i32::from(len))).unwrap_or(0);
    offset_at(len, bar.total, bar.view, pos)
}

/// The track style: the `border` token, on whatever the bar lies on (a
/// pane's background, an overlay's surface).
fn track_style(theme: &Theme) -> Style {
    Style::default().fg(theme.border)
}

/// An editor's thumb: the text colour, bold where there is no colour
/// (the glyph tells it from the track there).
fn editor_thumb_style(theme: &Theme) -> Style {
    if theme.depth() == Depth::None {
        Style::default().add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.text)
    }
}

/// The thumb style: one step stronger than the track. In 16 colours the
/// muted tokens are all bright black, so the thumb takes the text colour
/// (as the minimap's viewport does, shell.md L8); without colour the glyph
/// alone tells thumb from track.
fn thumb_style(theme: &Theme) -> Style {
    let fg = if theme.depth() == Depth::C16 {
        theme.text
    } else {
        theme.text_muted
    };
    Style::default().fg(fg)
}

/// Draws `bar` on `track` (one column for a vertical bar, one row for a
/// horizontal one) and records it. Nothing is drawn, and false returned,
/// when the content fits or the track is empty. Call it after the rows of
/// the pane are recorded, so the bar is hit on top of them.
pub fn render(
    track: Rect,
    bar: ScrollBar,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) -> bool {
    render_as(track, bar, buf, hits, theme, Look::Pane)
}

/// [`render`] with a [`Look`].
pub fn render_as(
    track: Rect,
    bar: ScrollBar,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
    look: Look,
) -> bool {
    let track = track.intersection(*buf.area());
    if !draw_as(track, &bar, buf, theme, look) {
        return false;
    }
    hits.push(
        track,
        HitTarget::ScrollBar(Box::new(ScrollBar { goto: None, ..bar })),
    );
    true
}

/// How a bar is drawn (QA A3 look).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// A pane's or an overlay's bar: `border` track, `text_muted` thumb.
    Pane,
    /// Beside a pane divider: the thumb only, so the track does not read
    /// as a second rule (the cells off the thumb keep what was drawn).
    ThumbOnly,
    /// An editor's own column: a `text_muted` track and a `text` thumb, so
    /// the bar shows beside dense text (3:1 or better on the background).
    Editor,
}

/// Draws `bar` on `track` in `look` without recording it (a widget that
/// has no hit map, like the editor, hands its bar to its host). False, and
/// nothing drawn, when the content fits or the track is empty.
pub fn draw_as(track: Rect, bar: &ScrollBar, buf: &mut Buffer, theme: &Theme, look: Look) -> bool {
    let track = track.intersection(*buf.area());
    let len = track_len(track, bar.axis);
    let Some(th) = thumb(len, bar.total, bar.view, bar.offset) else {
        return false;
    };
    let g = theme.glyphs;
    let (track_glyph, thumb_glyph) = match bar.axis {
        ScrollAxis::Vertical => (g.glyph(Glyph::ScrollTrack), g.glyph(Glyph::ScrollThumb)),
        ScrollAxis::Horizontal => (g.glyph(Glyph::ScrollTrackH), g.glyph(Glyph::ScrollThumb)),
    };
    for k in 0..len {
        let (x, y) = match bar.axis {
            ScrollAxis::Vertical => (track.x, track.y + k),
            ScrollAxis::Horizontal => (track.x + k, track.y),
        };
        let on = k >= th.pos && k < th.pos.saturating_add(th.len);
        if !on && look == Look::ThumbOnly {
            continue;
        }
        if let Some(cell) = buf.cell_mut((x, y)) {
            cell.set_symbol(if on { thumb_glyph } else { track_glyph });
            cell.modifier = Modifier::empty();
            cell.set_style(match (on, look) {
                (true, Look::Editor) => editor_thumb_style(theme),
                (true, _) => thumb_style(theme),
                (false, Look::Editor) => Style::default().fg(theme.text_muted),
                (false, _) => track_style(theme),
            });
        }
    }
    true
}

/// A vertical bar for pane `pane` of `tool` over the last column of
/// `area`, the rows the pane scrolls: `total` rows, the first shown being
/// `offset`, `area.height` of them in view.
pub fn pane(
    area: Rect,
    (tool, pane): (TabId, usize),
    total: u64,
    offset: u64,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) -> bool {
    pane_with_view(
        area,
        (tool, pane),
        total,
        u64::from(area.height),
        offset,
        buf,
        hits,
        theme,
    )
}

/// [`pane`] for content whose unit is not the row (`view` units in view).
#[allow(clippy::too_many_arguments)] // one draw call per bar, all inputs
pub fn pane_with_view(
    area: Rect,
    (tool, pane): (TabId, usize),
    total: u64,
    view: u64,
    offset: u64,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) -> bool {
    pane_as(
        area,
        (tool, pane),
        (total, view, offset),
        buf,
        hits,
        theme,
        Look::Pane,
    )
}

/// [`pane`] for a list that may have a pane divider on its right: when
/// `area` stops short of the screen's right edge (a pane beside it, so a
/// divider), only the thumb is drawn (A3 look: no second rule).
pub fn pane_left(
    area: Rect,
    owner: (TabId, usize),
    total: u64,
    offset: u64,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) -> bool {
    let look = if area.right() < buf.area().right() {
        Look::ThumbOnly
    } else {
        Look::Pane
    };
    let view = u64::from(area.height);
    pane_as(area, owner, (total, view, offset), buf, hits, theme, look)
}

/// [`pane_with_view`] with a [`Look`] (`(total, view, offset)`).
pub fn pane_as(
    area: Rect,
    (tool, pane): (TabId, usize),
    (total, view, offset): (u64, u64, u64),
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
    look: Look,
) -> bool {
    if area.width < 2 || area.height == 0 {
        return false;
    }
    let track = Rect::new(area.right() - 1, area.y, 1, area.height);
    let bar = ScrollBar {
        owner: ScrollOwner::Pane {
            tool,
            pane,
            at: (area.x, area.y),
        },
        axis: ScrollAxis::Vertical,
        total,
        view,
        offset,
        goto: None,
        jump: false,
    };
    // A3 look: a pane bar whose right neighbour is already a divider
    // draws its thumb only, so its track does not read as a second rule.
    let look = if look == Look::Pane && beside_rule(buf, area.right(), area.y) {
        Look::ThumbOnly
    } else {
        look
    };
    render_as(track, bar, buf, hits, theme, look)
}

/// Whether the cell at (`x`, `y`) holds a vertical rule (a pane divider).
fn beside_rule(buf: &Buffer, x: u16, y: u16) -> bool {
    buf.cell((x, y))
        .is_some_and(|c| matches!(c.symbol(), "│" | "┃" | "|" | "┆" | "║"))
}

/// Records a minimap as a scroll bar without drawing over it: the column
/// `track` of pane `pane` of `tool`, whose in-view cells are its thumb. A
/// press anywhere on it brings the view there and a drag follows.
pub fn minimap(
    track: Rect,
    (tool, pane): (TabId, usize),
    total: u64,
    offset: u64,
    hits: &mut HitMap,
) {
    if !needed(total, u64::from(track.height)) {
        return;
    }
    hits.push(
        track,
        HitTarget::ScrollBar(Box::new(ScrollBar {
            owner: ScrollOwner::Pane {
                tool,
                pane,
                at: (track.x.saturating_sub(1), track.y),
            },
            axis: ScrollAxis::Vertical,
            total,
            view: u64::from(track.height),
            offset,
            goto: None,
            jump: true,
        })),
    );
}

/// A vertical bar for part `part` of the overlay on top, on the right
/// border of the box `frame` beside its scrolling rows `body` (a framed
/// overlay's bar costs no content cell at all).
#[allow(clippy::too_many_arguments)] // one draw call per bar, all inputs
pub fn overlay(
    frame: Rect,
    body: Rect,
    part: usize,
    total: usize,
    offset: usize,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) -> bool {
    if frame.width < 2 || body.height == 0 {
        return false;
    }
    let track = Rect::new(frame.right() - 1, body.y, 1, body.height);
    let area = body;
    let (total, offset) = (
        u64::try_from(total).unwrap_or(u64::MAX),
        u64::try_from(offset).unwrap_or(u64::MAX),
    );
    let bar = ScrollBar {
        owner: ScrollOwner::Overlay { part },
        axis: ScrollAxis::Vertical,
        total,
        view: u64::from(area.height),
        offset,
        goto: None,
        jump: false,
    };
    render(track, bar, buf, hits, theme)
}

/// What a scroll bar asks of the view it lies on, when `wheel` is the
/// wheel action a drag or a track press on a vertical bar sends
/// ([`ScrollBar::goto`]): the offset to show and the units in view.
/// `None` for a real wheel notch.
pub fn asked(wheel: &crate::action::Action) -> Option<(u64, u64)> {
    let crate::action::Action::Scroll { at, .. } = wheel else {
        return None;
    };
    let bar = at.target.as_ref()?.scroll_bar()?;
    let to = bar.goto.filter(|_| bar.axis == ScrollAxis::Vertical)?;
    Some((to, bar.view))
}

/// The selection a bar sets on a list whose view is the rows ending at its
/// selection (`top = sel + 1 - view`; the Scanner and Extensions lists,
/// the Apprentice inbox), so that the view starts at `to`: the selection
/// stays when it already shows at the top, else it is the view's last
/// row. `len` rows, `view` in view.
pub fn select_for(sel: usize, to: u64, view: u64, len: usize) -> usize {
    let view = usize::try_from(view.max(1)).unwrap_or(usize::MAX);
    let to = usize::try_from(to).unwrap_or(usize::MAX);
    let last = len.saturating_sub(1);
    if to == 0 && sel < view {
        return sel.min(last);
    }
    to.saturating_add(view - 1).min(last)
}

/// The top of a list whose view is the rows ending at its selection
/// (see [`select_for`]).
pub fn follow_top(sel: usize, view: usize) -> usize {
    (sel + 1).saturating_sub(view.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::glyphs::Glyphs;

    #[test]
    fn a_bar_on_a_list_that_follows_its_selection_moves_the_selection_into_place() {
        // 50 rows, 10 in view: a drag to 20 shows 20..30 with row 29 selected.
        assert_eq!(select_for(3, 20, 10, 50), 29);
        assert_eq!(follow_top(29, 10), 20);
        // Back to the top: a selection already in view stays.
        assert_eq!(select_for(4, 0, 10, 50), 4);
        assert_eq!(select_for(29, 0, 10, 50), 9);
        assert_eq!(follow_top(9, 10), 0);
        // The end clamps to the last row; nothing panics on odd input.
        assert_eq!(select_for(0, 45, 10, 50), 49);
        assert_eq!(follow_top(49, 10), 40);
        assert_eq!(select_for(0, u64::MAX, 0, 0), 0);
        for to in 0..=40u64 {
            let sel = select_for(0, to, 10, 50);
            assert_eq!(follow_top(sel, 10) as u64, to, "to {to}");
        }
    }

    fn bar(total: u64, view: u64, offset: u64) -> ScrollBar {
        ScrollBar {
            owner: ScrollOwner::Overlay { part: 0 },
            axis: ScrollAxis::Vertical,
            total,
            view,
            offset,
            goto: None,
            jump: false,
        }
    }

    #[test]
    fn no_bar_when_the_content_fits_or_there_is_no_track() {
        assert_eq!(thumb(10, 10, 10, 0), None);
        assert_eq!(thumb(10, 3, 10, 0), None);
        assert_eq!(thumb(0, 100, 10, 0), None);
        assert_eq!(thumb(10, 100, 0, 0), None);
        assert!(thumb(10, 11, 10, 0).is_some());
    }

    #[test]
    fn the_thumb_is_the_visible_fraction_and_at_least_one_cell() {
        assert_eq!(thumb(10, 20, 10, 0), Some(Thumb { pos: 0, len: 5 }));
        assert_eq!(thumb(10, 20, 10, 10), Some(Thumb { pos: 5, len: 5 }));
        // A hundred thousand rows in twenty: one cell, never zero.
        assert_eq!(thumb(20, 100_000, 20, 0), Some(Thumb { pos: 0, len: 1 }));
        assert_eq!(
            thumb(20, 100_000, 20, 99_980),
            Some(Thumb { pos: 19, len: 1 })
        );
        // Numbers near the top of u64 do not overflow.
        let t = thumb(40, u64::MAX, 40, u64::MAX / 2).map(|t| (t.pos, t.len));
        assert_eq!(t, Some((20, 1)));
    }

    #[test]
    fn the_thumb_touches_an_end_only_when_the_view_does() {
        // One row scrolled of 100k: the thumb has left the top.
        assert_eq!(thumb(20, 100_000, 20, 1).map(|t| t.pos), Some(1));
        assert_eq!(thumb(20, 100_000, 20, 99_979).map(|t| t.pos), Some(18));
        assert_eq!(thumb(20, 100_000, 20, 99_980).map(|t| t.pos), Some(19));
        // An offset past the end is drawn at the end.
        assert_eq!(thumb(20, 100_000, 20, u64::MAX).map(|t| t.pos), Some(19));
    }

    #[test]
    fn tiny_tracks_keep_a_thumb_and_refuse_a_drag() {
        assert_eq!(thumb(1, 500, 1, 250), Some(Thumb { pos: 0, len: 1 }));
        assert_eq!(offset_at(1, 500, 1, 0), None);
        let track = Rect::new(5, 3, 1, 1);
        assert_eq!(drag(track, &bar(500, 1, 250), 0, 5, 40), None);
        // Two cells: top and bottom are the two ends.
        assert_eq!(offset_at(2, 500, 2, 0), Some(0));
        assert_eq!(offset_at(2, 500, 2, 1), Some(498));
    }

    #[test]
    fn offsets_and_thumb_positions_round_trip_at_the_ends_and_between() {
        let (track, total, view) = (20, 100_000, 20);
        assert_eq!(offset_at(track, total, view, 0), Some(0));
        assert_eq!(offset_at(track, total, view, 19), Some(99_980));
        assert_eq!(offset_at(track, total, view, 200), Some(99_980));
        for pos in 0..20 {
            let off = offset_at(track, total, view, pos);
            assert_eq!(
                off.and_then(|o| thumb(track, total, view, o))
                    .map(|t| t.pos),
                Some(pos),
                "pos {pos}"
            );
        }
    }

    #[test]
    fn a_press_grabs_the_thumb_or_pages_toward_the_pointer() {
        let track = Rect::new(79, 2, 1, 10);
        // 40 rows, 10 in view, at 10: thumb cells 2..5 of the track (len 3).
        let b = bar(40, 10, 10);
        assert_eq!(thumb(10, 40, 10, 10), Some(Thumb { pos: 2, len: 3 }));
        assert_eq!(press(track, &b, 79, 4), Some(Press::Thumb { grab: 0 }));
        assert_eq!(press(track, &b, 79, 6), Some(Press::Thumb { grab: 2 }));
        assert_eq!(press(track, &b, 79, 2), Some(Press::Page { to: 0 }));
        assert_eq!(press(track, &b, 79, 11), Some(Press::Page { to: 20 }));
        // Paging stops at the ends.
        assert_eq!(
            press(track, &bar(40, 10, 25), 79, 11),
            Some(Press::Page { to: 30 })
        );
        assert_eq!(
            press(track, &bar(40, 10, 4), 79, 2),
            Some(Press::Page { to: 0 })
        );
        assert_eq!(press(track, &bar(5, 10, 0), 79, 2), None);
    }

    #[test]
    fn a_drag_keeps_its_grab_and_follows_outside_the_track() {
        let track = Rect::new(79, 2, 1, 10);
        let b = bar(1000, 10, 0);
        // Thumb is one cell; grabbed at its only cell.
        assert_eq!(drag(track, &b, 0, 79, 2), Some(0));
        assert_eq!(drag(track, &b, 0, 79, 11), Some(990));
        // Far left of the bar, same row: still follows.
        assert_eq!(drag(track, &b, 0, 3, 11), Some(990));
        // Above and below the track: clamped to the ends.
        assert_eq!(drag(track, &b, 0, 40, 0), Some(0));
        assert_eq!(drag(track, &b, 0, 40, 200), Some(990));
        // A longer thumb grabbed at its third cell: the pointer on track
        // cell 5 puts the thumb's start on cell 3.
        let b = bar(40, 10, 10);
        assert_eq!(drag(track, &b, 2, 79, 7), offset_at(10, 40, 10, 3));
        assert_eq!(drag(track, &b, 2, 79, 7), Some(13));
    }

    fn drawn(theme: &Theme, b: ScrollBar, track: Rect) -> (String, HitMap) {
        let mut buf = Buffer::empty(Rect::new(0, 0, 12, 6));
        let mut hits = HitMap::new();
        render(track, b, &mut buf, &mut hits, theme);
        let mut out = String::new();
        for y in 0..6 {
            for x in 0..12 {
                out.push_str(buf.cell((x, y)).map_or(" ", |c| c.symbol()));
            }
            out.push('\n');
        }
        (out, hits)
    }

    #[test]
    fn draws_track_and_thumb_and_records_one_region() {
        let theme = Theme::dark();
        let track = Rect::new(11, 0, 1, 6);
        let (out, hits) = drawn(&theme, bar(12, 6, 6), track);
        let col: String = out.lines().filter_map(|l| l.chars().last()).collect();
        assert_eq!(col, "│││███");
        assert_eq!(hits.len(), 1);
        assert_eq!(
            hits.hit(11, 3).and_then(HitTarget::scroll_bar),
            Some(&bar(12, 6, 6))
        );
        // Plain glyphs: ASCII only.
        let plain = theme.with_glyphs(Glyphs::Plain);
        let (out, _) = drawn(&plain, bar(12, 6, 0), track);
        let col: String = out.lines().filter_map(|l| l.chars().last()).collect();
        assert_eq!(col, "###|||");
        // Content that fits: nothing drawn, nothing recorded.
        let (out, hits) = drawn(&theme, bar(6, 6, 0), track);
        assert!(out.trim().is_empty());
        assert!(hits.is_empty());
    }

    #[test]
    fn a_horizontal_bar_lies_in_its_row() {
        let theme = Theme::dark();
        let b = ScrollBar {
            axis: ScrollAxis::Horizontal,
            ..bar(24, 12, 12)
        };
        let (out, hits) = drawn(&theme, b, Rect::new(0, 5, 12, 1));
        assert_eq!(out.lines().last(), Some("──────██████"));
        assert_eq!(hits.len(), 1);
        let track = Rect::new(0, 5, 12, 1);
        assert_eq!(press(track, &b, 7, 5), Some(Press::Thumb { grab: 1 }));
        assert_eq!(press(track, &b, 2, 5), Some(Press::Page { to: 0 }));
        assert_eq!(drag(track, &b, 1, 1, 0), Some(0));
    }

    #[test]
    fn a_track_off_the_buffer_is_clipped_not_a_panic() {
        let theme = Theme::dark();
        let (_, hits) = drawn(&theme, bar(100, 6, 0), Rect::new(11, 3, 1, 40));
        assert_eq!(hits.regions().first().map(|(r, _)| r.height), Some(3));
        let (_, hits) = drawn(&theme, bar(100, 6, 0), Rect::new(60, 30, 1, 4));
        assert!(hits.is_empty());
    }

    #[test]
    fn sixteen_colours_and_no_colour_still_tell_thumb_from_track() {
        for depth in [Depth::C16, Depth::None] {
            let theme = Theme::builtin(crate::theme::Variant::Dark, depth);
            let mut buf = Buffer::empty(Rect::new(0, 0, 1, 4));
            let mut hits = HitMap::new();
            render(
                Rect::new(0, 0, 1, 4),
                bar(8, 4, 0),
                &mut buf,
                &mut hits,
                &theme,
            );
            let (a, b) = (buf.cell((0, 0)), buf.cell((0, 3)));
            let sym = |c: Option<&ratatui::buffer::Cell>| c.map(|c| c.symbol().to_owned());
            assert_ne!(sym(a), sym(b), "{depth:?}: the glyph differs");
            if depth == Depth::C16 {
                assert_ne!(a.map(|c| c.fg), b.map(|c| c.fg), "and the colour");
            }
        }
    }

    /// QA A3 look: an editor's bar is a `text_muted` track and a `text`
    /// thumb; beside a divider only the thumb is drawn and the other cells
    /// keep what was there.
    #[test]
    fn the_editor_and_thumb_only_looks() {
        let theme = Theme::dark();
        let track = Rect::new(0, 0, 1, 10);
        let b = bar(100, 10, 0);
        let mut buf = Buffer::empty(track);
        assert!(draw_as(track, &b, &mut buf, &theme, Look::Editor));
        assert_eq!(buf.cell((0, 0)).map(|c| c.fg), Some(theme.text));
        assert_eq!(buf.cell((0, 9)).map(|c| c.fg), Some(theme.text_muted));
        let sym = |buf: &Buffer, y: u16| buf.cell((0, y)).map(|c| c.symbol().to_owned());
        let mut buf = Buffer::empty(track);
        buf.set_string(0, 9, "x", Style::default());
        assert!(draw_as(track, &b, &mut buf, &theme, Look::ThumbOnly));
        assert_eq!(sym(&buf, 9).as_deref(), Some("x"));
        assert_ne!(sym(&buf, 0).as_deref(), Some(" "));
    }

    /// QA A3 look, everywhere: a pane bar drawn when a divider is already
    /// right of its column draws the thumb only (no second rule).
    #[test]
    fn a_pane_bar_beside_a_divider_draws_its_thumb_only() {
        let theme = Theme::dark();
        let area = Rect::new(0, 0, 4, 10);
        let sym = |buf: &Buffer, x: u16, y: u16| buf.cell((x, y)).map(|c| c.symbol().to_owned());
        let mut buf = Buffer::empty(Rect::new(0, 0, 5, 10));
        for y in 0..10 {
            buf.set_string(4, y, "│", Style::default());
        }
        let mut hits = HitMap::new();
        assert!(pane(
            area,
            (TabId(0), 0),
            100,
            0,
            &mut buf,
            &mut hits,
            &theme
        ));
        assert_eq!(sym(&buf, 3, 9).as_deref(), Some(" "), "no track");
        assert_ne!(sym(&buf, 3, 0).as_deref(), Some(" "), "the thumb");
        assert_eq!(hits.len(), 1, "and still a bar to drag");
        let mut buf = Buffer::empty(Rect::new(0, 0, 5, 10));
        let mut hits = HitMap::new();
        assert!(pane(
            area,
            (TabId(0), 0),
            100,
            0,
            &mut buf,
            &mut hits,
            &theme
        ));
        assert_ne!(
            sym(&buf, 3, 9).as_deref(),
            Some(" "),
            "the track, no divider"
        );
    }
}
