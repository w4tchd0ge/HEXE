//! Marking two rows to compare (SCRY2): the shared pieces a tool with row
//! lists uses to offer `scry.compare` both items.
//!
//! - [`Marks`]: up to two marked rows in mark order (the first is **A**);
//!   a third is refused, unmarking A promotes B, rows that went away are
//!   pruned by key (never by index).
//! - [`ScryRow`]: what a row stands for, either an item already in hand
//!   or a history transaction ([`ScryRow::History`]) the app loads when the
//!   overlay opens (each side fills when its `HistoryRecord` arrives; a
//!   failed or missing load is an inline error for that side, never a
//!   hang). Scanner rows use it; Ritual result rows (a `history_id` each)
//!   can too.
//! - [`ScryMarks`]: what [`Sources::scry_marks`](crate::tools::Sources::scry_marks)
//!   answers: the marked rows, the selected row and the tool's mark action.
//!   The app decides what `scry.compare` does with it.

use hexe_core::history::HistoryId;

use super::ScryItem;
use crate::action::Action;

/// Which side a marked row is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    /// Marked first: item A (left).
    A,
    /// Marked second: item B (right).
    B,
}

impl Slot {
    /// `A` / `B`, the badge glyph.
    pub fn label(self) -> &'static str {
        match self {
            Slot::A => "A",
            Slot::B => "B",
        }
    }
}

/// What a [`Marks::toggle`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    /// The row is marked now, as this slot.
    Marked(Slot),
    /// The row was unmarked (an unmarked A promotes B to A).
    Unmarked,
    /// Two rows are marked already: refused (`Compare takes two`).
    Full,
}

/// Up to two marked rows, by key, in mark order (see the module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marks<K> {
    keys: Vec<K>,
}

impl<K> Default for Marks<K> {
    fn default() -> Self {
        Self { keys: Vec::new() }
    }
}

impl<K: PartialEq> Marks<K> {
    /// Marks `key`, or unmarks it if it is marked; a third mark is refused.
    pub fn toggle(&mut self, key: K) -> Toggle {
        if let Some(at) = self.keys.iter().position(|k| *k == key) {
            self.keys.remove(at);
            return Toggle::Unmarked;
        }
        if self.keys.len() >= 2 {
            return Toggle::Full;
        }
        self.keys.push(key);
        Toggle::Marked(if self.keys.len() == 1 {
            Slot::A
        } else {
            Slot::B
        })
    }

    /// The slot `key` is marked as, if it is.
    pub fn slot(&self, key: &K) -> Option<Slot> {
        match self.keys.iter().position(|k| k == key)? {
            0 => Some(Slot::A),
            _ => Some(Slot::B),
        }
    }

    /// The marked keys, A first.
    pub fn keys(&self) -> &[K] {
        &self.keys
    }

    /// How many rows are marked (0 to 2).
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// True if nothing is marked.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Keeps only the marks `keep` accepts (rows that went away are
    /// dropped; a dropped A promotes B).
    pub fn retain(&mut self, keep: impl FnMut(&K) -> bool) {
        self.keys.retain(keep);
    }
}

/// One row offered to Scry.
#[derive(Debug, Clone)]
pub enum ScryRow {
    /// An item already in hand.
    Item(Box<ScryItem>),
    /// A history transaction, loaded when the overlay opens.
    History {
        /// The transaction.
        id: HistoryId,
        /// Where it came from (`Scan #12 Reflected input · issue 1`); the
        /// response status is appended once it is loaded.
        label: String,
        /// What it stands for (two rows with the same key are one item).
        key: String,
    },
}

impl ScryRow {
    /// A history transaction's row.
    pub fn history(id: HistoryId, label: impl Into<String>) -> Self {
        Self::History {
            id,
            label: label.into(),
            key: format!("history:{}", id.0),
        }
    }

    /// What the row stands for.
    pub fn key(&self) -> Option<&str> {
        match self {
            ScryRow::Item(item) => item.key.as_deref(),
            ScryRow::History { key, .. } => Some(key),
        }
    }

    /// True if both rows stand for the same item.
    pub fn same(&self, other: &ScryRow) -> bool {
        self.key().is_some() && self.key() == other.key()
    }

    /// The item to show now (a history row: its label, nothing loaded
    /// yet) and the transaction still to load.
    pub fn into_item(self) -> (ScryItem, Option<HistoryId>) {
        match self {
            ScryRow::Item(item) => (*item, None),
            ScryRow::History { id, label, key } => (
                ScryItem {
                    label,
                    request: None,
                    response: None,
                    key: Some(key),
                },
                Some(id),
            ),
        }
    }
}

/// What a tool with row marks answers `scry.compare` (see the module docs).
#[derive(Debug, Clone)]
pub struct ScryMarks {
    /// The marked rows, A first (at most two): each the row, or why it
    /// cannot be compared.
    pub marked: Vec<Result<ScryRow, String>>,
    /// The selected row, if any (B while one row is marked).
    pub selected: Option<Result<ScryRow, String>>,
    /// The tool's mark toggle, named by the toasts with its live key.
    pub mark: Action,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_marks_two_refuses_a_third_and_promotes_b() {
        let mut m = Marks::default();
        assert_eq!(m.toggle(1), Toggle::Marked(Slot::A));
        assert_eq!(m.toggle(2), Toggle::Marked(Slot::B));
        assert_eq!(m.toggle(3), Toggle::Full);
        assert_eq!(m.keys(), [1, 2]);
        // Unmarking A promotes B.
        assert_eq!(m.toggle(1), Toggle::Unmarked);
        assert_eq!(m.slot(&2), Some(Slot::A));
        assert_eq!(m.slot(&1), None);
        assert_eq!(m.toggle(3), Toggle::Marked(Slot::B));
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn retain_prunes_by_key() {
        let mut m = Marks::default();
        m.toggle("a");
        m.toggle("b");
        m.retain(|k| *k != "a");
        assert_eq!(m.slot(&"b"), Some(Slot::A));
        m.retain(|_| false);
        assert!(m.is_empty());
    }

    #[test]
    fn history_rows_key_by_transaction() {
        let a = ScryRow::history(HistoryId(7), "one");
        let b = ScryRow::history(HistoryId(7), "two");
        let c = ScryRow::history(HistoryId(8), "three");
        assert!(a.same(&b));
        assert!(!a.same(&c));
        let (item, load) = c.into_item();
        assert_eq!(load, Some(HistoryId(8)));
        assert_eq!(item.label, "three");
        assert!(item.request.is_none() && item.response.is_none());
    }
}
