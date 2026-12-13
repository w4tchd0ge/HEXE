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
    /// Jump to the Structural strip and back (SC4; no default chord, the
    /// user's keymap pass decides, `keybindings.md` §3.11).
    Structural,
    /// Open the Structural families menu (the strip label's click; the
    /// compact strip's only item).
    Families,
    /// Jump to the Inside strip and back (SC7; no default chord, the
    /// user's keymap pass decides, `keybindings.md` §3.11).
    Inside,
    /// Open the menu of every layered point (the Inside label's click, its
    /// `+N more` chip, the compact strip's only item).
    InsidePoints,
    /// Open a new Ritual tab with the hot point as its one position
    /// (SC7 §5; a dropdown row, explicit only).
    SendToRitual,
    /// Add the hot point to the Ritual tab holding this request, replacing
    /// the carrier point it overlaps (SC7 §5; a dropdown row).
    AddToRitual,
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
            Self::Structural,
            Self::Families,
            Self::Inside,
            Self::InsidePoints,
            Self::SendToRitual,
            Self::AddToRitual,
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
            Self::Structural => ("insertion.structural", "Jump to the Structural row"),
            Self::Families => ("insertion.families", "Structural point families…"),
            Self::Inside => ("insertion.inside", "Jump to the Inside row"),
            Self::InsidePoints => ("insertion.inside_points", "Points inside encoded values…"),
            Self::SendToRitual => ("insertion.send_to_ritual", "Send to Ritual with this point"),
            Self::AddToRitual => ("insertion.add_to_ritual", "Add point to Ritual"),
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
