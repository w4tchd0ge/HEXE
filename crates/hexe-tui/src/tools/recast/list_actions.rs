//! Commands of Recast's tab list and its search (feedback F7, F9, F14;
//! `docs/ux/recast.md` §H). They live in
//! [`Action::RecastList`](crate::action::Action) so the palette and help
//! list each with its live binding. **None has a default chord**: default
//! keys are the user's call (`docs/ux/keybindings.md` §3.11). The list is
//! reached by the pane keys and the mouse, the search by the list
//! context's own `nav.search`.

/// Something the user can do with Recast's tab list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListCmd {
    /// Give the tab list the keys (arrows walk the tabs).
    Focus,
    /// Put the caret in the search box above the list.
    Search,
    /// Empty the search box; every tab is listed again.
    SearchClear,
    /// `← Places`: the left bar shows the places again.
    Places,
    /// Back from the places to the tab list.
    Tabs,
    /// The next highlighted search hit in the opened attempt.
    HitNext,
    /// The previous highlighted search hit in the opened attempt.
    HitPrev,
    /// Open result row `n` of the list (a click on it; mouse only).
    Pick(usize),
    /// The next (`true`) or previous row of the list, stopping at its
    /// ends (a wheel notch over the list; mouse only).
    Step(bool),
}

impl ListCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<ListCmd> {
        vec![
            Self::Focus,
            Self::Search,
            Self::SearchClear,
            Self::Places,
            Self::Tabs,
            Self::HitNext,
            Self::HitPrev,
        ]
    }

    /// Keymap id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::Focus => ("recast.tabs_focus", "Focus Recast tab list"),
            Self::Search => ("recast.search", "Search Recast tabs and attempts"),
            Self::SearchClear => ("recast.search_clear", "Clear Recast search"),
            Self::Places => ("recast.places", "Show places in the left bar"),
            Self::Tabs => ("recast.tabs_show", "Show Recast tabs in the left bar"),
            Self::HitNext => ("recast.hit_next", "Next search hit"),
            Self::HitPrev => ("recast.hit_prev", "Previous search hit"),
            Self::Pick(_) => ("mouse.recast_result", "Open search result"),
            Self::Step(true) => ("mouse.recast_tabs_down", "Next listed Recast tab"),
            Self::Step(false) => ("mouse.recast_tabs_up", "Previous listed Recast tab"),
        }
    }

    /// True for the runtime (mouse) commands: their id is `mouse.*`.
    pub fn is_mouse(self) -> bool {
        matches!(self, Self::Pick(_) | Self::Step(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = ListCmd::all();
        let ids: HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(all.iter().all(|c| c.meta().0.starts_with("recast.")));
        assert!(all.iter().all(|c| !c.is_mouse()));
        assert!(ListCmd::Pick(0).is_mouse());
    }
}
