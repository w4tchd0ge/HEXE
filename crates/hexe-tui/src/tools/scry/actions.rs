//! Scry actions (H3). They live in
//! [`Action::Scry`](crate::action::Action) so the palette lists each
//! one with its live binding (`docs/ux/scry.md` §6).

use hexe_core::compare::Mode;

use crate::action::Category;

/// Something the user can do in Scry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScryCmd {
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

impl ScryCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<ScryCmd> {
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
            Self::Compare(Mode::Words) => ("scry.words", "Compare words"),
            Self::Compare(Mode::Bytes) => ("scry.bytes", "Compare bytes"),
            Self::NextDiff => ("scry.next_diff", "Next difference"),
            Self::PrevDiff => ("scry.prev_diff", "Previous difference"),
            Self::CycleView => ("scry.view_cycle", "Switch text and hex view"),
            Self::Layout => ("scry.layout", "Switch side-by-side and unified diff"),
            Self::Swap => ("scry.swap", "Swap item 1 and item 2"),
            Self::Remove => ("scry.remove", "Remove Scry item"),
            Self::Clear => ("scry.clear", "Clear Scry"),
            Self::ShowInTraffic => ("scry.show_in_traffic", "Show Scry item in Traffic"),
        };
        (id, title, Category::Scry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = ScryCmd::all();
        let ids: std::collections::HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(ids.iter().all(|id| id.starts_with("scry.")));
    }
}
