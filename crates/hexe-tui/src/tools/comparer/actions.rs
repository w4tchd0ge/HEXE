//! Comparer actions (H3). They live in
//! [`Action::Comparer`](crate::action::Action) so the palette lists each
//! one with its live binding (`docs/ux/comparer.md` §6).

use hexe_core::compare::Mode;

use crate::action::Category;

/// Something the user can do in Comparer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ComparerCmd {
    /// Compare item 1 with item 2 word by word, or byte by byte.
    Compare(Mode),
    /// Show the next difference in both items.
    NextDiff,
    /// Show the previous difference in both items.
    PrevDiff,
    /// Show the compared items as text or as hex.
    CycleView,
    /// Show the comparison side by side or unified (Scry).
    Layout,
    /// Swap item 1 and item 2.
    Swap,
    /// Remove the focused list's item.
    Remove,
    /// Remove every item and the comparison.
    Clear,
    /// Select the Traffic row the picked item came from (UA2).
    ShowInTraffic,
}

impl ComparerCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<ComparerCmd> {
        vec![
            Self::Compare(Mode::Words),
            Self::Compare(Mode::Bytes),
            Self::NextDiff,
            Self::PrevDiff,
            Self::CycleView,
            Self::Layout,
            Self::Swap,
            Self::Remove,
            Self::Clear,
            Self::ShowInTraffic,
        ]
    }

    /// Keymap id, palette title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        let (id, title) = match self {
            Self::Compare(Mode::Words) => ("comparer.words", "Compare words"),
            Self::Compare(Mode::Bytes) => ("comparer.bytes", "Compare bytes"),
            Self::NextDiff => ("comparer.next_diff", "Next difference"),
            Self::PrevDiff => ("comparer.prev_diff", "Previous difference"),
            Self::CycleView => ("comparer.view_cycle", "Switch text and hex view"),
            Self::Layout => ("comparer.layout", "Switch side-by-side and unified diff"),
            Self::Swap => ("comparer.swap", "Swap item 1 and item 2"),
            Self::Remove => ("comparer.remove", "Remove Comparer item"),
            Self::Clear => ("comparer.clear", "Clear Comparer"),
            Self::ShowInTraffic => ("comparer.show_in_traffic", "Show Comparer item in Traffic"),
        };
        (id, title, Category::Comparer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = ComparerCmd::all();
        let ids: std::collections::HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(ids.iter().all(|id| id.starts_with("comparer.")));
    }
}
