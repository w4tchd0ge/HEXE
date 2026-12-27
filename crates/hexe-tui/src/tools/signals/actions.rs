//! Commands of the Signals view (`docs/ux/signals.md` §8): its left-bar
//! page, and stepping through what came back and the requests that carried
//! it. What acts on a token is `oast.*` and `canary.*`
//! ([`crate::action::OastCmd`], [`crate::action::CanaryCmd`]).

use crate::action::Action;

/// Something the user can do with the Signals view itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignalsCmd {
    /// Give the list the keys.
    Focus,
    /// Put the caret in the filter above the list.
    Search,
    /// `← Places`: the left bar shows the places again.
    Places,
    /// Back from the places to the page.
    Page,
    /// The next return of the selected token.
    ReturnNext,
    /// The previous one.
    ReturnPrev,
    /// The next request that carried the token.
    RequestNext,
    /// The previous one.
    RequestPrev,
    /// Select row `n` of the list (a click; mouse only).
    Pick(usize),
    /// Show return `n` of the selected token (a click on its tab).
    Return(usize),
    /// Give field `n` of the response form the keys (a press; mouse only).
    ResponseField(usize),
    /// A message view or find-bar press in pane `pane`: both panes may hold
    /// a request, so the press names its pane (mouse only).
    InPane {
        /// The pane.
        pane: usize,
        /// What the message role does with it.
        action: Box<Action>,
    },
}

impl SignalsCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<SignalsCmd> {
        vec![
            Self::Focus,
            Self::Search,
            Self::Places,
            Self::Page,
            Self::ReturnNext,
            Self::ReturnPrev,
            Self::RequestNext,
            Self::RequestPrev,
        ]
    }

    /// Keymap id and palette title.
    pub fn meta(&self) -> (&'static str, &'static str) {
        match self {
            Self::Focus => ("signals.focus", "Focus Signals list"),
            Self::Search => ("signals.search", "Filter Signals"),
            Self::Places => ("signals.places", "Signals: show places in the left bar"),
            Self::Page => ("signals.page", "Show Signals in the left bar"),
            Self::ReturnNext => ("signals.return_next", "Next return of this token"),
            Self::ReturnPrev => ("signals.return_prev", "Previous return of this token"),
            Self::RequestNext => ("signals.request_next", "Next request with this token"),
            Self::RequestPrev => ("signals.request_prev", "Previous request with this token"),
            Self::Pick(_) => ("mouse.signals_row", "Select Signals row"),
            Self::Return(_) => ("mouse.signals_return", "Show this return"),
            Self::ResponseField(_) => ("mouse.signals_response", "Edit this field"),
            Self::InPane { .. } => ("mouse.signals_view", "Message view"),
        }
    }

    /// True for the runtime (mouse) commands: their id is `mouse.*`.
    pub fn is_mouse(&self) -> bool {
        matches!(
            self,
            Self::Pick(_) | Self::Return(_) | Self::ResponseField(_) | Self::InPane { .. }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = SignalsCmd::all();
        let ids: HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(all.iter().all(|c| c.meta().0.starts_with("signals.")));
        assert!(all.iter().all(|c| !c.is_mouse()));
        assert!(SignalsCmd::Pick(0).is_mouse());
    }
}
