//! Insertion-mode commands (M6, `docs/ux/keybindings.md` §3.2): the modal
//! `[insertion]` context that reveals a request's discovered insertion points
//! and opens the checks∩context dropdown on one. They live in
//! [`Action::Insertion`](crate::action::Action) so the palette and help list
//! each with its live binding.

/// Something the user can do while insertion-reveal mode is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InsertionCmd {
    /// Toggle reveal on/off on the focused request pane (`F9`, global).
    Toggle,
    /// Move to the next discovered point in document order (`tab`, `l`, `→`).
    Next,
    /// Move to the previous point (`backtab`, `h`, `←`).
    Prev,
    /// Move to the nearest point on the next line (`down`, `j`).
    LineNext,
    /// Move to the nearest point on the previous line (`up`, `k`).
    LinePrev,
    /// Open the checks∩context dropdown at the hot point (`enter`, `space`).
    Open,
    /// Re-run the last quick scan on the hot point (`s`).
    QuickScan,
    /// Toggle the hot point's mark for a multi-point scan (`m`).
    Mark,
    /// Clear every mark (`x`).
    ClearMarks,
    /// Leave reveal mode (`esc`); also `F9` via [`Self::Toggle`].
    Leave,
}

impl InsertionCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<InsertionCmd> {
        vec![
            Self::Toggle,
            Self::Next,
            Self::Prev,
            Self::LineNext,
            Self::LinePrev,
            Self::Open,
            Self::QuickScan,
            Self::Mark,
            Self::ClearMarks,
            Self::Leave,
        ]
    }

    /// Keymap id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::Toggle => ("insertion.toggle", "Reveal insertion points"),
            Self::Next => ("insertion.next", "Next insertion point"),
            Self::Prev => ("insertion.prev", "Previous insertion point"),
            Self::LineNext => ("insertion.line_next", "Point on the next line"),
            Self::LinePrev => ("insertion.line_prev", "Point on the previous line"),
            Self::Open => ("insertion.open", "Open checks for this point"),
            Self::QuickScan => ("insertion.quick_scan", "Scan this point (repeat last)"),
            Self::Mark => ("insertion.mark", "Mark insertion point"),
            Self::ClearMarks => ("insertion.clear_marks", "Clear marked points"),
            Self::Leave => ("insertion.leave", "Leave insertion mode"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = InsertionCmd::all();
        let ids: HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(all.iter().all(|c| c.meta().0.starts_with("insertion.")));
    }
}
