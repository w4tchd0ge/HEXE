//! The lens shell's **width levels** (`docs/ux/shell.md` L3, U5): one
//! column under 100 cells, list │ exchange from 100, rail │ list │ exchange
//! from 150. The terminal width decides the level; nothing is stored but the
//! user's list ratio (a drag on the list/exchange separator, persisted in
//! `[layout.<tool>]`).
//!
//! Widths, separators counted (L3):
//!
//! | form | rail | list | exchange |
//! |---|---|---|---|
//! | one column | — | `W` | — |
//! | two columns | — | max(56, ⌊0.48·W⌋) | `W` − list − 1 |
//! | three columns | 17 + 1 | 62 | `W` − 18 − 62 − 1 |
//!
//! A user ratio is a percentage of the columns' width (list + separator +
//! exchange), clamped so the list keeps [`LIST_MIN`] cells and the exchange
//! [`EXCHANGE_MIN`]; the rail is fixed.

use ratatui::layout::Rect;

/// Narrowest terminal with two columns (list │ exchange).
pub const TWO_COLUMNS: u16 = 100;
/// Narrowest terminal with three columns (rail │ list │ exchange).
pub const THREE_COLUMNS: u16 = 150;
/// The rail's width, without its separator (L10).
pub const RAIL: u16 = 17;
/// The rail plus its `│` separator (a view's page may widen the rail:
/// `AppState::rail_cols`).
#[cfg(test)]
pub const RAIL_COLS: u16 = RAIL + 1;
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
    /// 150 and up: rail │ list │ exchange.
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
        // Too narrow for both minimums (never at level Two or Three, whose
        // columns are at least 100 − 0 or 150 − 18 cells): halve.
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

/// The narrowest terminal the rail shows at while the shown view has a
/// page of its own on it (F9, `semantic-tree.md` §8.2); under it the view
/// falls back to its own switcher.
pub const SIDE_PAGE_MIN: u16 = 100;

/// True when the rail is drawn at a terminal `width` (L10: from 150 cells,
/// unless hidden; from [`SIDE_PAGE_MIN`] while the view has a `page`).
pub fn rail_shown(width: u16, hidden: bool, page: bool) -> bool {
    !hidden && (Level::of(width) == Level::Three || (page && width >= SIDE_PAGE_MIN))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_side_page_shows_the_rail_from_100_columns() {
        for (w, page, want) in [
            (99, true, false),
            (100, true, true),
            (149, true, true),
            (150, true, true),
            (99, false, false),
            (100, false, false),
            (149, false, false),
            (150, false, true),
        ] {
            assert_eq!(rail_shown(w, false, page), want, "{w} page={page}");
            assert!(!rail_shown(w, true, page), "hidden stays hidden");
        }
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
        // Three columns: the rail takes 18, the list 62; 150: 69; 160: 79;
        // 200: 119.
        for (w, ex) in [(150, 69), (160, 79), (200, 119)] {
            let body = Rect::new(RAIL_COLS, 1, w - RAIL_COLS, 10);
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
            let rail = rail_shown(w, false, false);
            let x = if rail { RAIL_COLS } else { 0 };
            let body = Rect::new(x, 1, w - x, 20);
            let (l, e) = columns(level, body, None);
            match level {
                Level::One => {
                    assert_eq!(l, body);
                    assert_eq!(e.width, 0);
                }
                Level::Two => {
                    assert_eq!(l.width, 56.max(w * 48 / 100), "{w}");
                    assert_eq!(l.width + 1 + e.width, w, "{w}");
                    assert!(e.width >= EXCHANGE_MIN, "{w}");
                }
                Level::Three => {
                    assert!(rail);
                    assert_eq!(l.width, 62, "{w}");
                    assert_eq!(RAIL_COLS + l.width + 1 + e.width, w, "{w}");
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

    #[test]
    fn the_rail_shows_from_150_unless_hidden() {
        assert!(!rail_shown(149, false, false));
        assert!(rail_shown(150, false, false));
        assert!(!rail_shown(200, true, false));
    }
}
