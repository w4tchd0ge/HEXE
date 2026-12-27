//! Canary actions (M7): create/label/activate tokens, toggle match forms to
//! re-filter the hit view, and pivot to a hit's transaction. They live in
//! [`Action::Canary`](crate::action::Action) so the palette lists each with its
//! live binding (`docs/ux/keybindings.md` §3.4).

/// A hit-table column (roles-tables): the sort key and the heading, in
/// display order. Every column sorts; the default (Id, descending)
/// reproduces the order the table has always shown. `pub` as Oracle's
/// `Col` is: `CanaryCmd::SortBy` carries it into the crate-wide `Action`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HitCol {
    /// The transaction number (`#`).
    Id,
    /// The surface that produced the transaction.
    Source,
    /// Request or response.
    Side,
    /// The matching form's label.
    Form,
    /// Where the exchange went (method, host, path).
    Request,
    /// When the transaction was recorded.
    Time,
}

impl HitCol {
    /// Every column, in display order.
    pub const ALL: [HitCol; 6] = [
        HitCol::Id,
        HitCol::Source,
        HitCol::Side,
        HitCol::Form,
        HitCol::Request,
        HitCol::Time,
    ];
}

/// Highest form-toggle digit (`1`..=`9`); form `0` toggles all.
pub const MAX_FORM_DIGIT: u8 = 9;

/// Something the user can do in the Canary tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CanaryCmd {
    /// Go to the Canary tool (`ctrl+shift+m`, global).
    Show,
    /// Create a canary, copy its token, arm it (`n` in the list).
    New,
    /// Yank the selected canary's token (`y`).
    Copy,
    /// Toggle the selected canary active/inactive (`space`).
    ToggleActive,
    /// Rename the selected canary (`f2`).
    Rename,
    /// Delete the selected canary, after a confirm (`delete`).
    Delete,
    /// Toggle match form `n` (`1`..=`9`) in the live hit filter.
    FormToggle(u8),
    /// Toggle every match form on/off (`0`).
    FormAll,
    /// Add a custom transmutation chain as a form; kicks the retroactive sweep
    /// (`a` in the forms strip).
    FormAddChain,
    /// Cycle the hit-table source filter (all → proxy → recast → … , `t`).
    HitsSource,
    /// Show the selected hit in the detail pane, on its side, scrolled to
    /// the token (`enter`; UA2: says "show" until a hit opens in Traffic).
    HitOpen,
    /// Show the selected hit's exchange in Traffic › all, selected, on the
    /// hit's side with the token marked (UA2, CANARY-03; menu row, no
    /// default chord).
    HitShowInTraffic,
    /// Clear the hit filters (`x`).
    FilterClear,
    /// Show the hit's response / next message (`ctrl+shift+.`).
    ViewNext,
    /// Show the hit's request / previous message (`ctrl+shift+,`).
    ViewPrev,
    /// Pair the selected canary with an Oracle payload, or unpair it
    /// (BX7, G6; menu row, no default chord: `docs/ux/hexglass.md` §10.7).
    Pair,
    /// Sort the hit table by this column; again on the same column
    /// reverses (a heading press; roles-tables — click and palette only,
    /// no chord).
    SortBy(HitCol),
}

impl CanaryCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<CanaryCmd> {
        let mut v = vec![
            Self::Show,
            Self::New,
            Self::Copy,
            Self::ToggleActive,
            Self::Rename,
            Self::Delete,
            Self::FormAll,
            Self::FormAddChain,
            Self::HitsSource,
            Self::HitOpen,
            Self::HitShowInTraffic,
            Self::FilterClear,
            Self::ViewNext,
            Self::ViewPrev,
            Self::Pair,
        ];
        v.extend((1..=MAX_FORM_DIGIT).map(Self::FormToggle));
        v.extend(HitCol::ALL.iter().map(|c| Self::SortBy(*c)));
        v
    }

    /// True for the commands that act in the Canary tool itself (the app goes
    /// there first when one runs from elsewhere). Only [`Self::Show`] is a bare
    /// navigation command.
    pub fn shows_tool(self) -> bool {
        !matches!(self, Self::Show)
    }

    /// Keymap id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::Show => ("canary.show", "Go to Canary"),
            Self::New => ("canary.new", "New canary"),
            Self::Copy => ("canary.copy", "Copy canary token"),
            Self::ToggleActive => ("canary.toggle_active", "Toggle canary active"),
            Self::Rename => ("canary.rename", "Rename canary"),
            Self::Delete => ("canary.delete", "Delete canary"),
            Self::FormAll => ("canary.form.all", "Toggle all forms"),
            Self::FormAddChain => ("canary.form.add_chain", "Add a custom form chain"),
            Self::HitsSource => ("canary.hits.source", "Cycle hit source filter"),
            Self::HitOpen => ("canary.hit.open", "Show hit in the detail pane"),
            Self::HitShowInTraffic => ("canary.hit.show_in_traffic", "Show in Traffic"),
            Self::FilterClear => ("canary.filter.clear", "Clear canary filters"),
            Self::ViewNext => ("canary.view_next", "Show hit response"),
            Self::ViewPrev => ("canary.view_prev", "Show hit request"),
            Self::Pair => ("canary.pair", "Pair with Oracle payload"),
            Self::SortBy(c) => match c {
                HitCol::Id => ("canary.sort.id", "Sort hits by #"),
                HitCol::Source => ("canary.sort.source", "Sort hits by source"),
                HitCol::Side => ("canary.sort.side", "Sort hits by side"),
                HitCol::Form => ("canary.sort.form", "Sort hits by form"),
                HitCol::Request => ("canary.sort.request", "Sort hits by request"),
                HitCol::Time => ("canary.sort.time", "Sort hits by time"),
            },
            Self::FormToggle(n) => {
                let i = (n.clamp(1, MAX_FORM_DIGIT) - 1) as usize;
                FORM_TOGGLE_META[i]
            }
        }
    }
}

/// Stable ids and titles for `canary.form.toggle.1`..`.9` (an array so `meta`
/// returns `&'static str`s without allocating; titles stay unique per action).
const FORM_TOGGLE_META: [(&str, &str); MAX_FORM_DIGIT as usize] = [
    ("canary.form.toggle.1", "Toggle form 1"),
    ("canary.form.toggle.2", "Toggle form 2"),
    ("canary.form.toggle.3", "Toggle form 3"),
    ("canary.form.toggle.4", "Toggle form 4"),
    ("canary.form.toggle.5", "Toggle form 5"),
    ("canary.form.toggle.6", "Toggle form 6"),
    ("canary.form.toggle.7", "Toggle form 7"),
    ("canary.form.toggle.8", "Toggle form 8"),
    ("canary.form.toggle.9", "Toggle form 9"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = CanaryCmd::all();
        let ids: HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len(), "ids unique");
        assert!(all.iter().all(|c| c.meta().0.starts_with("canary.")));
    }
}
