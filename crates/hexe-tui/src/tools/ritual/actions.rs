//! Ritual actions (F2–F5 UI): tabs, sub-views, positions, the attack
//! lifecycle and the results table. They live in
//! [`Action::Ritual`](crate::action::Action) so the palette lists each
//! one with its live binding (`docs/ux/ritual.md` §8).

use super::results::Pick;
use crate::tools::proxy::actions::StatusClass;

/// A row of the attack outline that opens a form (`docs/ux/ritual.md` §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    /// A point and its payloads (0-based).
    Point(usize),
    /// How payloads are distributed, and what applies to every point.
    Attack,
    /// What each response is searched for.
    Checks,
    /// Concurrency, delay, retries, redirects.
    Options,
}

impl Section {
    /// The form's name.
    pub fn title(self) -> &'static str {
        match self {
            Self::Point(_) => "Payloads",
            Self::Attack => "Attack",
            Self::Checks => "Checks",
            Self::Options => "Options",
        }
    }
}

/// A place in a Ritual tab. The first three are the setup (the template
/// beside one form), the last the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RitualView {
    /// The request template and its insertion points.
    Positions,
    /// Payload sets, their types and processing rules.
    Payloads,
    /// Engine settings and grep rules.
    Options,
    /// The attack's results table.
    Results,
}

impl RitualView {
    /// Every view, in sub-tab order.
    pub const ALL: [RitualView; 4] = [
        Self::Positions,
        Self::Payloads,
        Self::Options,
        Self::Results,
    ];

    /// Sub-tab label.
    pub fn title(self) -> &'static str {
        match self {
            Self::Positions => "Positions",
            Self::Payloads => "Payloads",
            Self::Options => "Options",
            Self::Results => "Results",
        }
    }

    /// Position in the sub-tab strip.
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|v| *v == self).unwrap_or(0)
    }

    /// The view `step` places after this one, wrapping.
    pub fn step(self, forward: bool) -> Self {
        let n = Self::ALL.len();
        let i = if forward {
            (self.index() + 1) % n
        } else {
            (self.index() + n - 1) % n
        };
        Self::ALL.get(i).copied().unwrap_or(self)
    }
}

/// A results-table quick filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResultFilter {
    /// Responses in this status class (status chips are OR'ed).
    Status(StatusClass),
    /// Requests that failed (no response); OR'ed with the status chips.
    Errors,
    /// Responses matching at least one grep-match rule.
    Matched,
    /// Rows with at least one Oracle interaction (K6); AND'ed.
    Interactions,
    /// Rows whose `Δ` is `~` or `≠` (QC3); AND'ed.
    Differs,
    /// Rows whose payload is reflected or that have a Canary hit (QC3);
    /// AND'ed.
    Reflected,
    /// Outlier rows only (QC3); AND'ed.
    Outliers,
}

impl ResultFilter {
    /// Every filter, in id order (`hits` only shows for attacks with
    /// Oracle payloads).
    pub const ALL: [ResultFilter; 10] = [
        Self::Status(StatusClass::Success),
        Self::Status(StatusClass::Redirect),
        Self::Status(StatusClass::ClientError),
        Self::Status(StatusClass::ServerError),
        Self::Errors,
        Self::Matched,
        Self::Interactions,
        Self::Differs,
        Self::Reflected,
        Self::Outliers,
    ];

    /// The chips in drawing order: `hits` (an Oracle attack's own, K6) and
    /// the run-shape chips (QC3) first, since narrow tables drop chips from
    /// the end.
    pub const CHIPS: [ResultFilter; 10] = [
        Self::Interactions,
        Self::Differs,
        Self::Reflected,
        Self::Outliers,
        Self::Status(StatusClass::Success),
        Self::Status(StatusClass::Redirect),
        Self::Status(StatusClass::ClientError),
        Self::Status(StatusClass::ServerError),
        Self::Errors,
        Self::Matched,
    ];

    /// Chip label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Status(s) => s.label(),
            Self::Errors => "error",
            Self::Matched => "match",
            Self::Interactions => "hits",
            Self::Differs => "differs",
            Self::Reflected => "refl",
            Self::Outliers => "outliers",
        }
    }

    /// True for the AND'ed filters (everything but the status chips and
    /// `error`, which are OR'ed with each other).
    pub fn is_and(self) -> bool {
        !matches!(self, Self::Status(_) | Self::Errors)
    }
}

/// A sortable results column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResultColumn {
    /// Request number.
    Index,
    /// The payload(s).
    Payload,
    /// Response status.
    Status,
    /// Response length.
    Length,
    /// Response time.
    Time,
    /// Failure text.
    Error,
    /// Grep-match flags (matched rows first when descending).
    Matched,
    /// Extracted values.
    Extract,
    /// Oracle interactions (K6; most first when descending).
    Interactions,
    /// Response body words (QC3).
    Words,
    /// Response body lines (QC3).
    Lines,
    /// Distance from the baseline (QC3; most different first when
    /// descending).
    Diff,
    /// Canary hit / payload reflected (QC3; flagged rows first when
    /// descending).
    Signal,
}

impl ResultColumn {
    /// Every column in display order.
    pub const ALL: [ResultColumn; 13] = [
        Self::Index,
        Self::Payload,
        Self::Status,
        Self::Length,
        Self::Words,
        Self::Lines,
        Self::Diff,
        Self::Signal,
        Self::Time,
        Self::Error,
        Self::Matched,
        Self::Extract,
        Self::Interactions,
    ];

    /// Header text.
    pub fn header(self) -> &'static str {
        match self {
            Self::Index => "#",
            Self::Payload => "Payload",
            Self::Status => "Status",
            Self::Length => "Length",
            Self::Time => "Time",
            // An error, or how an odd row stands out.
            Self::Error => "Why",
            Self::Matched => "Grep",
            Self::Extract => "Extract",
            Self::Interactions => "Interactions",
            Self::Words => "W",
            Self::Lines => "L",
            Self::Diff => "± B",
            Self::Signal => "◆",
        }
    }

    /// The next column for `Sort by next column`, wrapping.
    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|c| *c == self).unwrap_or(0);
        Self::ALL
            .get((i + 1) % Self::ALL.len())
            .copied()
            .unwrap_or(Self::Index)
    }
}

/// Something the user can do in Ritual.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RitualCmd {
    /// Open an empty Ritual tab.
    TabNew,
    /// Close the active tab (asks first if it has an attack or results).
    TabClose,
    /// Rename the active tab.
    TabRename,
    /// Next Ritual tab (past the last: next tool).
    TabNext,
    /// Previous Ritual tab (past the first: previous tool).
    TabPrev,
    /// Edit the active tab's target.
    EditTarget,
    /// Next sub-view (template → payloads → options → results).
    ViewNext,
    /// Previous sub-view.
    ViewPrev,
    /// Show one sub-view.
    Show(RitualView),
    /// Add the template editor's selection (or an empty point at the
    /// caret) as an insertion point.
    AddPoint,
    /// Remove every insertion point.
    ClearPoints,
    /// Mark every parameter, cookie and path segment (core `discover`).
    AutoPoints,
    /// Auto points plus header values (never hop-by-hop, `Host` or
    /// `Content-Length`); palette and menu only.
    AutoPointsHeaders,
    /// Cycle the attack type.
    AttackType,
    /// K2: encode payloads at every point by the point's own default (what
    /// a new point gets: URL form in a query, JSON string in JSON, …).
    EncodeDefault,
    /// K2: insert payloads raw at every point (no encoding at all).
    EncodeNone,
    /// Start the attack (never automatic; out of scope asks first).
    Start,
    /// Pause a running attack, or resume a paused one.
    PauseResume,
    /// Cancel the running attack.
    Cancel,
    /// Sort the results by the next column.
    SortNext,
    /// Reverse the results sort.
    SortDir,
    /// Sort by this column; again reverses (header click).
    SortBy(ResultColumn),
    /// Toggle a results filter chip.
    Filter(ResultFilter),
    /// Clear every results filter.
    FilterClear,
    /// Open the Oracle tab filtered to the selected row's payload
    /// (K6).
    ShowInteractions,
    /// Activate tab `i` (mouse only).
    SelectTab(usize),
    /// Close tab `i` (middle click; mouse only).
    CloseTabAt(usize),
    /// Step the value of form row `row` back (`false`) or forward (`true`),
    /// wrapping: a click on its `‹` / `›` (UX-02-01; mouse only).
    FormStep(usize, bool),
    /// K2: set point `i`'s payload encoding to choice `c` of its list (a
    /// row of the point's menu).
    SetEncoding(usize, usize),
    /// Select the result shown at view position `i` and show its
    /// Oracle interactions (a click on its Interactions cell; mouse
    /// only).
    ShowInteractionsAt(usize),
    /// Show the interactions of the selected result's `k`-th Oracle
    /// payload (a results menu row per Oracle set; menu only).
    ShowInteractionsOf(usize),
    /// Add saved recipe row `n` of the `Saved recipe` menu as a processing
    /// rule (TX-T9; a runtime menu row, not bindable).
    AddRecipeRule(usize),
    /// Mark the selected result as A, then B, to compare in Scry (again
    /// unmarks; moves down; QC3).
    Mark,
    /// Compare the selected result with the baseline row in Scry (marks
    /// the baseline A and the row B; QC3).
    CompareBaseline,
    /// Select the next outlier row (QC3).
    OutlierNext,
    /// Select the previous outlier row (QC3).
    OutlierPrev,
    /// The results filters as a menu.
    FilterMenu,
    /// The attacks and what can be done with this one, as a menu.
    TabMenu,
    /// Put the attack outline back on the left bar, and the keys on it.
    Outline,
    /// Put the places back on the left bar.
    Places,
    /// Select an outline row's form; again moves the keys into it (mouse
    /// only: the outline's keys do the same).
    Section(Section),
    /// List one kind of answer (mouse only, as [`Self::Section`]).
    Pick(Pick),
    /// Remove point `i` (mouse only; `Del` on its outline row).
    RemovePoint(usize),
    /// Scroll the outline down (`true`) or up one row (the wheel).
    OutlineScroll(bool),
}

impl RitualCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<RitualCmd> {
        let mut v = vec![
            Self::Start,
            Self::PauseResume,
            Self::Cancel,
            Self::AddPoint,
            Self::ClearPoints,
            Self::AutoPoints,
            Self::AutoPointsHeaders,
            Self::AttackType,
            Self::EncodeDefault,
            Self::EncodeNone,
            Self::TabNew,
            Self::TabClose,
            Self::TabRename,
            Self::TabNext,
            Self::TabPrev,
            Self::EditTarget,
            Self::ViewNext,
            Self::ViewPrev,
        ];
        v.extend(RitualView::ALL.into_iter().map(Self::Show));
        v.extend([Self::SortNext, Self::SortDir]);
        v.extend(ResultColumn::ALL.into_iter().map(Self::SortBy));
        v.extend(ResultFilter::ALL.into_iter().map(Self::Filter));
        v.push(Self::FilterClear);
        v.push(Self::ShowInteractions);
        v.extend([
            Self::Mark,
            Self::CompareBaseline,
            Self::OutlierNext,
            Self::OutlierPrev,
            Self::FilterMenu,
            Self::TabMenu,
            Self::Outline,
            Self::Places,
        ]);
        v
    }

    /// Keymap id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        use crate::tools::proxy::actions::StatusClass as S;
        match self {
            Self::TabNew => ("ritual.tab_new", "New Ritual tab"),
            Self::TabClose => ("ritual.tab_close", "Close Ritual tab"),
            Self::TabRename => ("ritual.tab_rename", "Rename Ritual tab"),
            Self::TabNext => ("ritual.tab_next", "Next Ritual tab"),
            Self::TabPrev => ("ritual.tab_prev", "Previous Ritual tab"),
            Self::EditTarget => ("ritual.edit_target", "Edit Ritual target"),
            Self::ViewNext => ("ritual.view_next", "Next Ritual view"),
            Self::ViewPrev => ("ritual.view_prev", "Previous Ritual view"),
            Self::Show(RitualView::Positions) => ("ritual.show_positions", "Show Ritual positions"),
            Self::Show(RitualView::Payloads) => ("ritual.show_payloads", "Show Ritual payloads"),
            Self::Show(RitualView::Options) => ("ritual.show_options", "Show Ritual options"),
            Self::Show(RitualView::Results) => ("ritual.show_results", "Show Ritual results"),
            Self::AddPoint => (
                "ritual.add_point",
                "Add point (selection becomes a position)",
            ),
            Self::ClearPoints => (
                "ritual.clear_points",
                "Clear points (remove every position)",
            ),
            Self::AutoPoints => ("ritual.auto_points", "Auto points (mark every parameter)"),
            Self::AutoPointsHeaders => (
                "ritual.auto_points_headers",
                "Auto points including headers",
            ),
            Self::AttackType => ("ritual.attack_type", "Change attack type"),
            Self::EncodeDefault => (
                "ritual.encode_default",
                "Encode payloads at every point (each point's default)",
            ),
            Self::EncodeNone => (
                "ritual.encode_none",
                "Insert payloads raw at every point (no encoding)",
            ),
            Self::Start => ("ritual.start", "Start attack"),
            Self::PauseResume => ("ritual.pause", "Pause or resume attack"),
            Self::Cancel => ("ritual.cancel", "Cancel attack"),
            Self::SortNext => ("ritual.sort_next_column", "Sort results by next column"),
            Self::SortDir => ("ritual.toggle_sort_dir", "Reverse results sort"),
            Self::SortBy(c) => match c {
                ResultColumn::Index => ("ritual.sort.index", "Sort results by request number"),
                ResultColumn::Payload => ("ritual.sort.payload", "Sort results by payload"),
                ResultColumn::Status => ("ritual.sort.status", "Sort results by status"),
                ResultColumn::Length => ("ritual.sort.length", "Sort results by length"),
                ResultColumn::Time => ("ritual.sort.time", "Sort results by time"),
                ResultColumn::Error => ("ritual.sort.error", "Sort results by error"),
                ResultColumn::Matched => ("ritual.sort.grep", "Sort results by grep match"),
                ResultColumn::Extract => ("ritual.sort.extract", "Sort results by extract"),
                ResultColumn::Interactions => (
                    "ritual.sort.interactions",
                    "Sort results by Oracle interactions",
                ),
                ResultColumn::Words => ("ritual.sort.words", "Sort results by words"),
                ResultColumn::Lines => ("ritual.sort.lines", "Sort results by lines"),
                ResultColumn::Diff => (
                    "ritual.sort.diff",
                    "Sort results by difference from the baseline",
                ),
                ResultColumn::Signal => (
                    "ritual.sort.signal",
                    "Sort results by reflection / Canary hit",
                ),
            },
            Self::Filter(f) => match f {
                ResultFilter::Status(S::Success) => {
                    ("ritual.filter.2xx", "Toggle results filter: 2xx")
                }
                ResultFilter::Status(S::Redirect) => {
                    ("ritual.filter.3xx", "Toggle results filter: 3xx")
                }
                ResultFilter::Status(S::ClientError) => {
                    ("ritual.filter.4xx", "Toggle results filter: 4xx")
                }
                ResultFilter::Status(S::ServerError) => {
                    ("ritual.filter.5xx", "Toggle results filter: 5xx")
                }
                ResultFilter::Errors => ("ritual.filter.error", "Toggle results filter: errors"),
                ResultFilter::Matched => {
                    ("ritual.filter.match", "Toggle results filter: grep match")
                }
                ResultFilter::Interactions => (
                    "ritual.filter.hits",
                    "Toggle results filter: hits (Oracle interactions)",
                ),
                ResultFilter::Differs => (
                    "ritual.filter.differs",
                    "Toggle results filter: differs from the baseline",
                ),
                ResultFilter::Reflected => (
                    "ritual.filter.reflected",
                    "Toggle results filter: reflected / Canary hit",
                ),
                ResultFilter::Outliers => (
                    "ritual.filter.outliers",
                    "Toggle results filter: outliers only",
                ),
            },
            Self::FilterClear => ("ritual.filter.clear", "Clear results filters"),
            Self::ShowInteractions => (
                "ritual.show_interactions",
                "Show the result's Oracle interactions",
            ),
            Self::SelectTab(_) => ("mouse.ritual_tab", "Select Ritual tab"),
            Self::CloseTabAt(_) => ("mouse.ritual_tab_close", "Close Ritual tab"),
            Self::FormStep(..) => ("mouse.ritual_form_step", "Step a Ritual setting's value"),
            Self::SetEncoding(..) => (
                "menu.ritual_point_encoding",
                "Set the point's payload encoding",
            ),
            Self::ShowInteractionsAt(_) => (
                "mouse.ritual_interactions",
                "Show the result's Oracle interactions",
            ),
            Self::ShowInteractionsOf(_) => (
                "menu.ritual_interactions_set",
                "Show a set's Oracle interactions",
            ),
            Self::AddRecipeRule(_) => ("menu.ritual_recipe_rule", "Add a saved recipe rule"),
            Self::Mark => ("ritual.mark", "Mark result to compare (Scry)"),
            Self::CompareBaseline => (
                "ritual.compare_baseline",
                "Compare result with the baseline (Scry)",
            ),
            Self::OutlierNext => ("ritual.outlier_next", "Next outlier result"),
            Self::OutlierPrev => ("ritual.outlier_prev", "Previous outlier result"),
            Self::FilterMenu => ("ritual.filter.menu", "Filter results…"),
            Self::TabMenu => ("ritual.tab_menu", "Ritual attacks…"),
            Self::Outline => ("ritual.outline", "Show the attack outline"),
            Self::Places => ("ritual.places", "Show the places (from Ritual's outline)"),
            Self::Section(_) => ("mouse.ritual_section", "Show this part of the attack"),
            Self::Pick(_) => ("mouse.ritual_shape", "List these results"),
            Self::RemovePoint(_) => ("mouse.ritual_point_remove", "Remove this point"),
            Self::OutlineScroll(_) => ("mouse.ritual_outline_scroll", "Scroll the attack outline"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = RitualCmd::all();
        let ids: HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(all.iter().all(|c| c.meta().0.starts_with("ritual.")));
        assert!(!all.contains(&RitualCmd::SelectTab(0)), "mouse only");
    }

    #[test]
    fn views_step_and_wrap() {
        assert_eq!(RitualView::Positions.step(true), RitualView::Payloads);
        assert_eq!(RitualView::Results.step(true), RitualView::Positions);
        assert_eq!(RitualView::Positions.step(false), RitualView::Results);
        assert_eq!(ResultColumn::Extract.next(), ResultColumn::Interactions);
        assert_eq!(ResultColumn::Interactions.next(), ResultColumn::Index);
        assert_eq!(ResultColumn::Length.next(), ResultColumn::Words);
        // Every filter has a chip, once.
        for f in ResultFilter::ALL {
            assert_eq!(ResultFilter::CHIPS.iter().filter(|c| **c == f).count(), 1);
        }
    }
}
