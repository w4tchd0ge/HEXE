//! Scry actions ([`Action::ScryOverlay`](crate::action::Action::ScryOverlay)): the two
//! global anchor actions and the overlay's own keys (`[scry_overlay]`).

use super::ScryPart;
use crate::action::Category;

/// Something the user can do with Scry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScryOverlayCmd {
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
    /// Add both compared messages to the Scry tab's items.
    ToTab,
    /// Show this part (a click on the part tabs; mouse only).
    ShowPart(ScryPart),
}

impl ScryOverlayCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<ScryOverlayCmd> {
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
            Self::ToTab,
        ]
    }

    /// Keymap id, palette title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        let (id, title) = match self {
            Self::Anchor => ("scry.anchor", "Mark response as A (Scry)"),
            Self::Compare => ("scry.compare", "Compare with A (Scry)"),
            Self::ClearAnchor => ("scry.clear_anchor", "Clear Scry anchor A"),
            Self::NextDiff => ("scry_overlay.next_diff", "Scry: next difference"),
            Self::PrevDiff => ("scry_overlay.prev_diff", "Scry: previous difference"),
            Self::Layout => ("scry_overlay.layout", "Scry: side by side or unified"),
            Self::Mode => ("scry_overlay.mode", "Scry: compare words or bytes"),
            Self::Decoded => ("scry_overlay.decoded", "Scry: decoded or raw response body"),
            Self::Part => ("scry_overlay.part", "Scry: request or response"),
            Self::ToTab => ("scry_overlay.to_tab", "Scry: send both to the Scry tab"),
            Self::ShowPart(_) => return ("mouse.scry_part", "Show part", Category::Mouse),
        };
        (id, title, Category::Scry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = ScryOverlayCmd::all();
        let ids: std::collections::HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(ids
            .iter()
            .all(|id| id.starts_with("scry.") || id.starts_with("scry_overlay.")));
        assert_eq!(
            ScryOverlayCmd::ShowPart(ScryPart::Request).meta().2,
            Category::Mouse
        );
    }
}
