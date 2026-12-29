//! The lens shell's **width levels** (`docs/ux/shell.md` L3, U5): one
//! column under 100 cells, list │ exchange from 100, three columns from 150;
//! the rail (the left panel) stands beside them from 100. The terminal width decides the level; nothing is stored but the
//! user's list ratio (a drag on the list/exchange separator, persisted in
//! `[layout.<tool>]`).
//!
//! Widths, separators counted (L3):
//!
//! | form | rail | list | exchange |
//! |---|---|---|---|
//! | one column | — | `W` | — |
//! | two columns | — | max(56, ⌊0.48·W⌋) | `W` − list − 1 |
//! | three columns | — | 62 | `W` − 62 − 1 |
//!
//! `W` here is what the rail leaves ([`rail_width`] and its `│`).
//!
//! A user ratio is a percentage of the columns' width (list + separator +
//! exchange), clamped so the list keeps [`LIST_MIN`] cells and the exchange
//! [`EXCHANGE_MIN`].

use ratatui::layout::Rect;

/// Narrowest terminal with two columns (list │ exchange).
pub const TWO_COLUMNS: u16 = 100;
/// Narrowest terminal with three columns (rail │ list │ exchange).
pub const THREE_COLUMNS: u16 = 150;
/// Narrowest terminal the rail (the left panel) is drawn at, whichever view
/// is shown.
pub const RAIL_FROM: u16 = 100;
/// The widest the rail gets by itself: a wider terminal gives its cells to
/// the view.
pub const RAIL_AUTO_MAX: u16 = 36;
/// The narrowest the rail gets: Traffic's `all  proxy  sockets` row.
pub const RAIL_MIN: u16 = 22;
/// The widest the user can drag it.
pub const RAIL_MAX: u16 = 60;
/// The list's width in the three-column form (L3: at every width).
pub const LIST_THREE: u16 = 62;
/// The two-column list's floor (L3: max(56, ⌊0.48·W⌋)).
pub const LIST_TWO_MIN: u16 = 56;
/// Fewest cells a drag leaves the list (L2).
pub const LIST_MIN: u16 = 44;
/// Fewest cells a drag leaves the exchange column (L2).
pub const EXCHANGE_MIN: u16 = 36;

/// The per-tool layout-note slot a tool records its **list column** under
/// (x and width; the app draws the tool's context line over it). Absent:
/// the line takes the tool's whole width.
pub const LINE_SLOT: usize = usize::MAX - 5;
/// The per-tool layout-note slot of the **exchange column** (x and width;
/// the app draws the exchange header over it, L7). Absent: no exchange
/// header.
pub const EXCHANGE_SLOT: usize = usize::MAX - 6;

/// A width level (L3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub enum Level {
    /// Under 100 cells: the list, or the opened exchange.
    #[default]
    One,
    /// 100 to 149: list │ exchange.
    Two,
    /// 150 and up: list │ exchange, the list at its full width.
    Three,
}

impl Level {
    /// The level of a terminal `width` cells wide.
    pub fn of(width: u16) -> Self {
        if width >= THREE_COLUMNS {
            Level::Three
        } else if width >= TWO_COLUMNS {
            Level::Two
        } else {
            Level::One
        }
    }

    /// True when an exchange column sits beside the list.
    pub fn has_exchange(self) -> bool {
        self != Level::One
    }
}

/// The list's default width in `cols` cells of columns at `level` (L3).
pub fn default_list(level: Level, cols: u16) -> u16 {
    match level {
        Level::One => cols,
        Level::Two => LIST_TWO_MIN.max(u16::try_from(u32::from(cols) * 48 / 100).unwrap_or(cols)),
        Level::Three => LIST_THREE,
    }
}

/// The list's width in `cols` cells at `level`, from the user's ratio `pct`
/// (percent of `cols`) when set, else the default; clamped so the list
/// keeps [`LIST_MIN`] and the exchange [`EXCHANGE_MIN`] (when `cols` has
/// room for both and the separator; otherwise split evenly).
pub fn list_width(level: Level, cols: u16, pct: Option<u16>) -> u16 {
    if level == Level::One {
        return cols;
    }
    let want = match pct {
        Some(p) => {
            u16::try_from((u32::from(cols) * u32::from(p.min(100)) + 50) / 100).unwrap_or(cols)
        }
        None => default_list(level, cols),
    };
    clamp_list(want, cols)
}

/// `want` clamped to the drag limits inside `cols` cells.
pub fn clamp_list(want: u16, cols: u16) -> u16 {
    let floor = LIST_MIN;
    let ceil = cols.saturating_sub(1).saturating_sub(EXCHANGE_MIN);
    if ceil < floor {
        // Too narrow for both minimums (a rail on a terminal of little more
        // than 100 cells leaves about 74): halve.
        return cols.saturating_sub(1) / 2;
    }
    want.clamp(floor, ceil)
}

/// The ratio (percent of `cols`) that gives a list `list` cells wide,
/// rounded to the nearest percent.
pub fn pct_of(list: u16, cols: u16) -> u16 {
    if cols == 0 {
        return 50;
    }
    let p = (u32::from(list) * 100 + u32::from(cols) / 2) / u32::from(cols);
    u16::try_from(p.clamp(1, 99)).unwrap_or(50)
}

/// The ratio after moving the list/exchange separator `delta` cells from
/// the width `pct` gives (clamped).
pub fn resize(level: Level, cols: u16, pct: Option<u16>, delta: i32) -> u16 {
    let now = i32::from(list_width(level, cols, pct));
    let want = u16::try_from((now + delta).max(0)).unwrap_or(u16::MAX);
    pct_of(clamp_list(want, cols), cols)
}

/// The list column and the exchange column in `body` (the exchange column
/// starts after the `│` separator cell). At [`Level::One`] the list takes
/// it all and the exchange column is empty.
pub fn columns(level: Level, body: Rect, pct: Option<u16>) -> (Rect, Rect) {
    let empty = Rect {
        width: 0,
        height: 0,
        ..body
    };
    if level == Level::One || body.width < 3 {
        return (body, empty);
    }
    let list = list_width(level, body.width, pct).min(body.width);
    let ex_x = body.x.saturating_add(list).saturating_add(1);
    let ex_w = body.width.saturating_sub(list).saturating_sub(1);
    (
        Rect {
            width: list,
            ..body
        },
        Rect {
            x: ex_x,
            width: ex_w,
            ..body
        },
    )
}

/// True when the rail is drawn at a terminal `width`: from [`RAIL_FROM`]
/// cells, in every view, unless hidden.
pub fn rail_shown(width: u16, hidden: bool) -> bool {
    !hidden && width >= RAIL_FROM
}

/// The rail's width, without its `│`, in a terminal `screen` cells wide: one
/// answer for every view. The user's width (`saved`), else a quarter of the
/// terminal up to [`RAIL_AUTO_MAX`]. Clamped so the view keeps two thirds;
/// only what is drawn is clamped, never what is saved.
pub fn rail_width(screen: u16, saved: Option<u16>) -> u16 {
    let want = saved.unwrap_or((screen / 4).min(RAIL_AUTO_MAX));
    want.clamp(RAIL_MIN, (screen / 3).clamp(RAIL_MIN, RAIL_MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rail_shows_from_100_columns() {
        for (w, want) in [(80, false), (99, false), (100, true), (200, true)] {
            assert_eq!(rail_shown(w, false), want, "{w}");
            assert!(!rail_shown(w, true), "hidden stays hidden");
        }
    }

    #[test]
    fn the_rail_takes_a_quarter_and_the_users_width_within_limits() {
        for (w, want) in [(100, 25), (120, 30), (144, 36), (200, 36), (400, 36)] {
            assert_eq!(rail_width(w, None), want, "{w}");
        }
        assert_eq!(rail_width(200, Some(50)), 50);
        assert_eq!(rail_width(100, Some(50)), 33, "the view keeps two thirds");
        assert_eq!(rail_width(200, Some(3)), RAIL_MIN);
        assert_eq!(rail_width(400, Some(u16::MAX)), RAIL_MAX);
        assert_eq!(rail_width(0, None), RAIL_MIN, "no panic on any size");
    }

    #[test]
    fn levels_switch_at_100_and_150() {
        for w in 0..=99 {
            assert_eq!(Level::of(w), Level::One, "{w}");
        }
        for w in 100..=149 {
            assert_eq!(Level::of(w), Level::Two, "{w}");
        }
        for w in 150..=400 {
            assert_eq!(Level::of(w), Level::Three, "{w}");
        }
    }

    #[test]
    fn spec_check_widths_hold() {
        // L3's check column: 100: 56/43; 120: 57/62; 149: 71/77.
        for (w, list, ex) in [(100, 56, 43), (120, 57, 62), (149, 71, 77)] {
            let (l, e) = columns(Level::of(w), Rect::new(0, 1, w, 10), None);
            assert_eq!((l.width, e.width), (list, ex), "{w}");
            assert_eq!(e.x, list + 1, "{w}: one separator cell");
        }
        // Three columns: the rail takes 37, the list 62.
        for (w, ex) in [(150, 50), (160, 60), (200, 100)] {
            let rail = rail_width(w, None) + 1;
            let body = Rect::new(rail, 1, w - rail, 10);
            let (l, e) = columns(Level::of(w), body, None);
            assert_eq!(l.width, LIST_THREE, "{w}");
            assert_eq!(e.width, ex, "{w}");
            assert_eq!(e.right(), w);
        }
    }

    #[test]
    fn every_width_from_60_to_200_lays_out_whole() {
        for w in 60..=200u16 {
            let level = Level::of(w);
            for x in [0, rail_width(w, None) + 1] {
                if x > 0 && !rail_shown(w, false) {
                    continue;
                }
                let body = Rect::new(x, 1, w - x, 20);
                let (l, e) = columns(level, body, None);
                if level == Level::One {
                    assert_eq!((l, e.width), (body, 0));
                    continue;
                }
                assert_eq!(x + l.width + 1 + e.width, w, "{w}");
                let both = body.width > LIST_MIN + EXCHANGE_MIN;
                if both {
                    assert!(l.width >= LIST_MIN && e.width >= EXCHANGE_MIN, "{w} {x}");
                } else {
                    assert!(l.width.abs_diff(e.width) <= 1, "{w} {x}: halves");
                }
            }
        }
    }

    #[test]
    fn a_user_ratio_is_clamped_to_both_minimums() {
        for w in 100..=200u16 {
            let level = Level::of(w);
            for pct in [0, 1, 10, 50, 90, 99, 100, 500] {
                let l = list_width(level, w, Some(pct));
                assert!(l >= LIST_MIN, "{w} {pct}: {l}");
                assert!(w - l > EXCHANGE_MIN, "{w} {pct}: {l}");
            }
        }
        // A drag past either end stops there.
        assert_eq!(
            list_width(Level::Two, 120, Some(resize(Level::Two, 120, None, -500))),
            44
        );
        let far = resize(Level::Two, 120, None, 500);
        assert_eq!(120 - list_width(Level::Two, 120, Some(far)) - 1, 36);
        // A small drag moves the separator about that far.
        let p = resize(Level::Two, 120, None, 6);
        let l = list_width(Level::Two, 120, Some(p));
        assert!((62..=64).contains(&l), "{l}");
    }

    #[test]
    fn tiny_or_odd_bodies_never_panic() {
        for w in 0..=4u16 {
            for level in [Level::One, Level::Two, Level::Three] {
                let _ = columns(level, Rect::new(0, 0, w, 1), Some(50));
                let _ = list_width(level, w, None);
                let _ = resize(level, w, Some(99), i32::MIN / 2);
            }
        }
        assert_eq!(pct_of(10, 0), 50);
    }
}
