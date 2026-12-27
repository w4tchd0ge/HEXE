//! Reordering a list by dragging (rule 12): what the pointer does to the
//! rows of a list whose order the user owns, for every list of that kind
//! (first user: the recipe's steps).
//!
//! - an item dragged over the list moves to the gap under the pointer; let
//!   go anywhere else it is taken out;
//! - something from outside (an operation, a host) dragged over the list
//!   lands in the gap; let go anywhere else nothing happens;
//! - a press let go on the cell it began on is a click, never a drag, and
//!   `Esc` ends a drag without a change.
//!
//! [`Reorder`] is the state, pure: it is told where the pointer is and
//! which rows the last frame drew, and says what letting go does
//! ([`Drop`]). [`draw_line`] draws the row that says where the thing lands,
//! [`draw_chip`] the thing itself at the pointer. The same moves are node
//! actions on every item ([`moves`]), so the keyboard, menus and the tree's
//! readers have them too: no order can be changed by dragging alone.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use crate::theme::Theme;
use crate::ui::{ellipsize, width};

/// What is being dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carried<T> {
    /// Item `n` of the list itself.
    Item(usize),
    /// Something from outside that the list can take.
    New(T),
}

/// What letting go does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drop<T> {
    /// Item `from` becomes item `to`.
    Move {
        /// Where it was.
        from: usize,
        /// Where it is afterwards.
        to: usize,
    },
    /// The thing from outside becomes item `at`.
    Insert {
        /// The thing.
        what: T,
        /// Its position.
        at: usize,
    },
    /// Item `n` leaves the list.
    Out(usize),
    /// Nothing changes.
    Nothing,
}

/// A drag under way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Held<T> {
    /// What is dragged.
    pub what: Carried<T>,
    /// The gap it would land in (0 = before the first item); `None`: the
    /// pointer is not over the list.
    pub gap: Option<usize>,
    /// The pointer's cell.
    pub at: (u16, u16),
}

impl<T: Copy> Held<T> {
    /// What letting go here does in a list of `n` items.
    pub fn drop(&self, n: usize) -> Drop<T> {
        match (self.what, self.gap) {
            (Carried::Item(from), Some(gap)) => {
                // Taking the item out moves the gaps after it up by one.
                let to = if gap > from { gap - 1 } else { gap };
                if to == from || to >= n {
                    Drop::Nothing
                } else {
                    Drop::Move { from, to }
                }
            }
            (Carried::Item(from), None) => Drop::Out(from),
            (Carried::New(what), Some(gap)) => Drop::Insert {
                what,
                at: gap.min(n),
            },
            (Carried::New(_), None) => Drop::Nothing,
        }
    }
}

/// The list as the last frame drew it.
#[derive(Debug, Clone, Copy)]
pub struct Rows<'a> {
    /// The cells of the list.
    pub area: Option<Rect>,
    /// Screen row and the item it belongs to, top to bottom (an item may
    /// take several rows).
    pub rows: &'a [(u16, usize)],
    /// How many items the list has.
    pub items: usize,
}

impl Rows<'_> {
    fn item_at(&self, row: u16) -> Option<usize> {
        self.rows.iter().find(|(r, _)| *r == row).map(|(_, i)| *i)
    }
}

/// The drag state of one list.
#[derive(Debug, Clone, Default)]
pub struct Reorder<T> {
    held: Option<Held<T>>,
    /// `Esc` ended this drag: its remaining events do nothing.
    cancelled: bool,
    /// The screen row the drop line was drawn on.
    line: Option<u16>,
}

impl<T: Copy> Reorder<T> {
    /// The drag under way.
    pub fn held(&self) -> Option<&Held<T>> {
        self.held.as_ref()
    }

    /// The gap the drop line stands in.
    pub fn gap(&self) -> Option<usize> {
        self.held.and_then(|h| h.gap)
    }

    /// Item `i` is the one in the air: `Some(over the list)`.
    pub fn lifted(&self, i: usize) -> Option<bool> {
        self.held
            .filter(|h| matches!(h.what, Carried::Item(n) if n == i))
            .map(|h| h.gap.is_some())
    }

    /// The screen row the last frame drew the drop line on.
    pub fn drew_line(&mut self, row: Option<u16>) {
        self.line = row;
    }

    /// The pointer moved to `at` with `what` in hand. True when this began
    /// the drag; false too while a cancelled drag runs out.
    pub fn over(&mut self, what: Carried<T>, at: (u16, u16), list: &Rows<'_>) -> bool {
        if self.cancelled {
            return false;
        }
        let began = self.held.is_none();
        let gap = self.gap_at(at, list);
        self.held = Some(Held { what, gap, at });
        began
    }

    /// The button went up at `at`: what that does. A drag that never moved
    /// or was cancelled does nothing.
    pub fn release(&mut self, at: (u16, u16), list: &Rows<'_>) -> Drop<T> {
        if std::mem::take(&mut self.cancelled) {
            self.held = None;
            return Drop::Nothing;
        }
        let Some(mut held) = self.held else {
            return Drop::Nothing;
        };
        held.gap = self.gap_at(at, list);
        self.held = None;
        held.drop(list.items)
    }

    /// The button went up on the control the press began on, so its click
    /// arrives instead of the drag's end: what the last frame announced.
    pub fn settle(&mut self, items: usize) -> Option<Drop<T>> {
        if std::mem::take(&mut self.cancelled) {
            self.held = None;
            return Some(Drop::Nothing);
        }
        self.held.take().map(|h| h.drop(items))
    }

    /// `Esc`: ends the drag without a change; false when none is under way.
    pub fn cancel(&mut self) -> bool {
        if self.held.take().is_none() {
            return false;
        }
        self.cancelled = true;
        true
    }

    /// A new press: a cancelled drag whose end never came is over.
    pub fn pressed(&mut self) {
        self.cancelled = false;
        self.held = None;
    }

    /// The gap under the pointer. An item's first row is the gap above it,
    /// its other rows the gap below; the rows under the last item are the
    /// end. The drop line's own row keeps the gap it shows, and going past
    /// it downwards means the gap below the item there: the line pushes
    /// that item down one row, so without this the end of a short list
    /// could not be reached from above.
    fn gap_at(&self, (x, y): (u16, u16), list: &Rows<'_>) -> Option<usize> {
        let area = list.area?;
        if !area.contains((x, y).into()) {
            return None;
        }
        let n = list.items;
        let shown = self.gap();
        if self.line == Some(y) {
            if let Some(gap) = shown {
                return Some(gap.min(n));
            }
        }
        let Some(item) = list.item_at(y) else {
            // Above the first item (a description) or under the last one.
            return Some(match list.rows.first() {
                Some((first, i)) if y < *first => *i,
                _ => n,
            });
        };
        let above = y.checked_sub(1);
        let passed = above.is_some() && above == self.line && shown == Some(item);
        let later = above
            .filter(|r| self.line != Some(*r))
            .is_some_and(|r| list.item_at(r) == Some(item));
        Some(if passed || later { item + 1 } else { item })
    }
}

/// The words of a list's drags.
#[derive(Debug, Clone, Copy)]
pub struct Words {
    /// One item (`step`).
    pub item: &'static str,
    /// The list (`the recipe`).
    pub list: &'static str,
}

impl Words {
    /// What the drop line says about `title` landing in the held gap.
    pub fn line<T: Copy>(&self, title: &str, held: &Held<T>, items: usize) -> String {
        let item = self.item;
        match held.drop(items) {
            Drop::Move { to, .. } => format!("{title} becomes {item} {}", to + 1),
            Drop::Insert { at, .. } => format!("{title} lands as {item} {}", at + 1),
            Drop::Nothing | Drop::Out(_) => match held.what {
                Carried::Item(i) => format!("{title} stays {item} {}", i + 1),
                Carried::New(_) => title.to_owned(),
            },
        }
    }
}

/// The row that says where the dragged thing lands: `──▸ URL decode
/// becomes step 1 ──`.
pub fn draw_line(text: &str, r: Rect, buf: &mut Buffer, theme: &Theme) {
    let style = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);
    let w = r.width.saturating_sub(2);
    let text = ellipsize(text, w.saturating_sub(6));
    let tail = usize::from(w.saturating_sub(width(&text) + 5));
    let line = format!("──▸ {text} {}", "─".repeat(tail));
    buf.set_stringn(r.x + 1, r.y, &line, usize::from(w), style);
}

/// The dragged thing at the pointer, with what letting go there does; not
/// over the list, where the drop line says it. `title` is HEXE's or
/// already escaped.
pub fn draw_chip<T: Copy>(
    title: &str,
    held: &Held<T>,
    words: Words,
    buf: &mut Buffer,
    theme: &Theme,
) {
    if held.gap.is_some() {
        return;
    }
    let (chip, note, style) = match held.what {
        Carried::Item(_) => (
            format!(" ≡ {title} "),
            " ✕ take out ".to_owned(),
            Style::default()
                .fg(theme.danger)
                .add_modifier(Modifier::BOLD),
        ),
        Carried::New(_) => (
            format!(" + {title} "),
            format!(" drop it on {} ", words.list),
            theme.muted(),
        ),
    };
    let area = buf.area;
    if area.is_empty() {
        return;
    }
    let (px, py) = held.at;
    let total = width(&chip) + width(&note);
    let x = px
        .saturating_add(2)
        .min(area.right().saturating_sub(total))
        .max(area.x);
    let y = py.clamp(area.y, area.bottom() - 1);
    let room = area.right().saturating_sub(x);
    let cw = width(&chip).min(room);
    buf.set_style(Rect::new(x, y, total.min(room), 1), theme.base());
    buf.set_stringn(
        x,
        y,
        &chip,
        usize::from(cw),
        theme.selected().add_modifier(Modifier::BOLD),
    );
    buf.set_stringn(x + cw, y, &note, usize::from(room - cw), style);
}

/// One move of an item without the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemMove {
    /// One place up.
    Up,
    /// One place down.
    Down,
    /// Out of the list.
    Out,
}

/// The moves item `i` of `n` has as node actions, with their node keys and
/// labels: what dragging it can do, minus what would change nothing.
pub fn moves(i: usize, n: usize) -> impl Iterator<Item = (ItemMove, &'static str, &'static str)> {
    [
        (i > 0).then_some((ItemMove::Up, "up", "Move up")),
        (i + 1 < n).then_some((ItemMove::Down, "down", "Move down")),
        Some((ItemMove::Out, "delete", "Take out")),
    ]
    .into_iter()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect {
        x: 10,
        y: 5,
        width: 30,
        height: 10,
    };

    /// Three items of two rows each from row 5; the drop line at `line`
    /// before item `gap` pushes the rest down.
    fn rows(line: Option<usize>) -> (Vec<(u16, usize)>, Option<u16>) {
        let mut out = Vec::new();
        let mut y = 5;
        let mut at = None;
        for i in 0..3 {
            if line == Some(i) {
                at = Some(y);
                y += 1;
            }
            out.push((y, i));
            out.push((y + 1, i));
            y += 2;
        }
        if line == Some(3) {
            at = Some(y);
        }
        (out, at)
    }

    /// Drags `what` through `path`, drawing between the events as the app
    /// does, and lets go on the last cell.
    fn drag(what: Carried<&'static str>, path: &[(u16, u16)]) -> Drop<&'static str> {
        let mut r = Reorder::default();
        let mut last = (0, 0);
        for at in path {
            let (map, line) = rows(r.gap());
            r.drew_line(line);
            r.over(
                what,
                *at,
                &Rows {
                    area: Some(AREA),
                    rows: &map,
                    items: 3,
                },
            );
            last = *at;
        }
        let (map, line) = rows(r.gap());
        r.drew_line(line);
        r.release(
            last,
            &Rows {
                area: Some(AREA),
                rows: &map,
                items: 3,
            },
        )
    }

    #[test]
    fn an_item_moves_to_the_gap_under_the_pointer() {
        assert_eq!(
            drag(Carried::Item(2), &[(12, 8), (12, 6), (12, 5)]),
            Drop::Move { from: 2, to: 0 }
        );
        // Down past the drop line, one row at a time.
        let down: Vec<_> = (5..=12).map(|y| (12, y)).collect();
        assert_eq!(drag(Carried::Item(0), &down), Drop::Move { from: 0, to: 2 });
    }

    #[test]
    fn every_gap_can_be_reached_from_above_and_below() {
        for start in [5u16, 14] {
            let mut seen = std::collections::BTreeSet::new();
            let mut path = Vec::new();
            let steps: Vec<u16> = if start == 5 {
                (5..15).collect()
            } else {
                (5..15).rev().collect()
            };
            for y in steps {
                path.push((12, y));
                if let Drop::Insert { at, .. } = drag(Carried::New("op"), &path) {
                    seen.insert(at);
                }
            }
            assert_eq!(seen.into_iter().collect::<Vec<_>>(), vec![0, 1, 2, 3]);
        }
    }

    #[test]
    fn outside_the_list_an_item_leaves_and_a_new_thing_does_nothing() {
        assert_eq!(drag(Carried::Item(1), &[(12, 7), (2, 7)]), Drop::Out(1));
        assert_eq!(drag(Carried::New("op"), &[(2, 7)]), Drop::Nothing);
        assert_eq!(
            drag(Carried::New("op"), &[(2, 7), (12, 13)]),
            Drop::Insert { what: "op", at: 3 }
        );
    }

    #[test]
    fn a_release_without_a_drag_and_a_cancelled_drag_do_nothing() {
        let (map, _) = rows(None);
        let list = Rows {
            area: Some(AREA),
            rows: &map,
            items: 3,
        };
        let mut r: Reorder<&'static str> = Reorder::default();
        assert_eq!(r.release((2, 2), &list), Drop::Nothing);
        assert!(!r.cancel());
        r.over(Carried::Item(1), (2, 2), &list);
        assert!(r.cancel());
        r.over(Carried::Item(1), (2, 3), &list);
        assert!(r.held().is_none(), "the rest of the drag is dead");
        assert_eq!(r.release((2, 3), &list), Drop::Nothing);
        r.over(Carried::Item(1), (2, 3), &list);
        assert_eq!(r.release((2, 3), &list), Drop::Out(1), "the next one works");
    }

    #[test]
    fn the_line_says_what_happens() {
        let w = Words {
            item: "step",
            list: "the recipe",
        };
        let held = |what, gap| Held::<&str> {
            what,
            gap,
            at: (0, 0),
        };
        assert_eq!(
            w.line("Hex decode", &held(Carried::Item(2), Some(0)), 3),
            "Hex decode becomes step 1"
        );
        assert_eq!(
            w.line("Hex decode", &held(Carried::Item(1), Some(2)), 3),
            "Hex decode stays step 2"
        );
        assert_eq!(
            w.line("Hex decode", &held(Carried::New("x"), Some(3)), 3),
            "Hex decode lands as step 4"
        );
    }

    #[test]
    fn the_node_moves_leave_out_what_changes_nothing() {
        let keys = |i, n| moves(i, n).map(|(_, k, _)| k).collect::<Vec<_>>();
        assert_eq!(keys(0, 1), ["delete"]);
        assert_eq!(keys(0, 3), ["down", "delete"]);
        assert_eq!(keys(1, 3), ["up", "down", "delete"]);
        assert_eq!(keys(2, 3), ["up", "delete"]);
    }
}
