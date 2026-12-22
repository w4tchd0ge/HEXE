//! Node state flags (`docs/arch/semantic-tree.md` §4).
//!
//! A small hand-written flag set (no `bitflags` dependency). Bit positions
//! are fixed: the serde form is the `u16`, and unknown bits are dropped on
//! read.

use std::ops::{BitOr, BitOrAssign};

use serde::{Deserialize, Serialize};

/// A node's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(from = "u16", into = "u16")]
pub struct NodeState(u16);

macro_rules! flags {
    ($($(#[$doc:meta])* $name:ident = $bit:expr, $word:literal;)*) => {
        impl NodeState {
            $($(#[$doc])* pub const $name: Self = Self(1 << $bit);)*
            /// Every flag with its snapshot word, in bit order.
            pub const NAMED: &'static [(Self, &'static str)] = &[$((Self::$name, $word)),*];
            /// Every known bit.
            pub const ALL: Self = Self(0 $(| (1 << $bit))*);
        }
    };
}

flags! {
    /// Takes focus with Tab / Shift+Tab.
    FOCUSABLE = 0, "focusable";
    /// Has focus.
    FOCUSED = 1, "focused";
    /// Selected (a row, a tab).
    SELECTED = 2, "selected";
    /// Expanded.
    EXPANDED = 3, "expanded";
    /// Collapsed.
    COLLAPSED = 4, "collapsed";
    /// Cannot be acted on now.
    DISABLED = 5, "disabled";
    /// Work in progress.
    BUSY = 6, "busy";
    /// Holds an invalid value.
    INVALID = 7, "invalid";
    /// Cannot be edited.
    READ_ONLY = 8, "read-only";
    /// In the tree, not drawn by the current layout.
    HIDDEN = 9, "hidden";
    /// Traps focus until closed.
    MODAL = 10, "modal";
    /// Visited: a request was made to it (a Map path in history). A path
    /// HEXE only heard of (a tool or an import found it) lacks the flag.
    VISITED = 11, "visited";
}

impl NodeState {
    /// No flags.
    pub const EMPTY: Self = Self(0);

    /// The raw bits.
    pub const fn bits(self) -> u16 {
        self.0
    }

    /// From raw bits, dropping unknown ones.
    pub const fn from_bits_truncate(bits: u16) -> Self {
        Self(bits & Self::ALL.0)
    }

    /// True when every flag of `other` is set.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// True when no flag is set.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Sets the flags of `other`.
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    /// Clears the flags of `other`.
    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    /// The snapshot words of the set flags, in bit order.
    pub fn words(self) -> impl Iterator<Item = &'static str> {
        Self::NAMED
            .iter()
            .filter(move |(f, _)| self.contains(*f))
            .map(|(_, w)| *w)
    }
}

impl BitOr for NodeState {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for NodeState {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl From<u16> for NodeState {
    fn from(bits: u16) -> Self {
        Self::from_bits_truncate(bits)
    }
}

impl From<NodeState> for u16 {
    fn from(s: NodeState) -> u16 {
        s.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_combine_and_name_themselves() {
        let mut s = NodeState::FOCUSABLE | NodeState::SELECTED;
        assert!(s.contains(NodeState::SELECTED));
        s.remove(NodeState::SELECTED);
        s.insert(NodeState::MODAL);
        assert_eq!(s.words().collect::<Vec<_>>(), ["focusable", "modal"]);
        assert_eq!(NodeState::NAMED.len(), 12);
        assert_eq!(NodeState::ALL.bits(), 0x0fff);
    }

    #[test]
    fn unknown_bits_are_dropped_on_read() {
        let s: NodeState = serde_json::from_str("65535").unwrap_or_default();
        assert_eq!(s, NodeState::ALL);
        assert_eq!(
            serde_json::to_string(&NodeState::FOCUSED).ok(),
            Some("2".into())
        );
    }
}
