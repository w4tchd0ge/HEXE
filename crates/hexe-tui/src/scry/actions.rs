//! Scry actions ([`Action::Scry`](crate::action::Action::Scry)): the two
//! global anchor actions and the overlay's own keys (`[scry]`).

use super::ScryPart;
use crate::action::Category;

/// Something the user can do with Scry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScryCmd {
    /// Mark the shown response as anchor A (again on the same one clears it).
    Anchor,
    /// Open Scry: anchor A against the shown response.
    Compare,
    /// Forget anchor A.
    ClearAnchor,
    /// The next difference.
    NextDiff,
    /// The previous difference.
    PrevDiff,
    /// Side by side ⇄ unified.
    Layout,
    /// Words ⇄ bytes.
    Mode,
    /// Decoded ⇄ raw response bodies (QA-2420).
    Decoded,
    /// Request ⇄ response.
    Part,
    /// Add both compared messages to the Comparer tab's items.
    ToComparer,
    /// Show this part (a click on the part tabs; mouse only).
    ShowPart(ScryPart),
}

impl ScryCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<ScryCmd> {
        vec![
            Self::Anchor,
            Self::Compare,
            Self::ClearAnchor,
            Self::NextDiff,
            Self::PrevDiff,
            Self::Layout,
            Self::Mode,
            Self::Decoded,
            Self::Part,
            Self::ToComparer,
        ]
    }

    /// Keymap id, palette title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        let (id, title) = match self {
            Self::Anchor => ("scry.anchor", "Mark response as A (Scry)"),
            Self::Compare => ("scry.compare", "Compare with A (Scry)"),
            Self::ClearAnchor => ("scry.clear_anchor", "Clear Scry anchor A"),
            Self::NextDiff => ("scry.next_diff", "Scry: next difference"),
            Self::PrevDiff => ("scry.prev_diff", "Scry: previous difference"),
            Self::Layout => ("scry.layout", "Scry: side by side or unified"),
            Self::Mode => ("scry.mode", "Scry: compare words or bytes"),
            Self::Decoded => ("scry.decoded", "Scry: decoded or raw response body"),
            Self::Part => ("scry.part", "Scry: request or response"),
            Self::ToComparer => ("scry.to_comparer", "Scry: send both to Comparer"),
            Self::ShowPart(_) => return ("mouse.scry_part", "Show part", Category::Mouse),
        };
        (id, title, Category::Comparer)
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
        assert_eq!(
            ScryCmd::ShowPart(ScryPart::Request).meta().2,
            Category::Mouse
        );
    }
}
