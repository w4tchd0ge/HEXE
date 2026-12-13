//! Scanner-tab commands (M6, `docs/ux/keybindings.md` §3.3; Q5 §3.11):
//! navigate scan tasks and issues, step the issue-detail views, cancel,
//! rerun (as it was or with changes) and open a task's requests in Traffic.
//! They live in [`Action::Scanner`](crate::action::Action) so the palette and
//! help list each with its live binding.

/// Something the user can do in the Scanner tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScannerCmd {
    /// Go to the Scanner tool (`ctrl+shift+s`, global).
    Show,
    /// Open the selected task's / issue's detail (`enter`).
    Open,
    /// Cancel the selected running scan, after a confirm (`delete`).
    Cancel,
    /// Clear finished scans and their issues (`x`).
    ClearFinished,
    /// Show the issue-detail's next view (Request → Response → Evidence,
    /// `ctrl+shift+.`).
    ViewNext,
    /// Show the previous detail view (`ctrl+shift+,`).
    ViewPrev,
    /// Mark the selected scan or issue as A / B to compare in Scry, or
    /// unmark it, and move down (`space`, provisional).
    Mark,
    /// Run the selected task's scan again, as it was, after the scope check
    /// (Q5; provisional `r`).
    Rerun,
    /// Open the Rerun with changes… form for the selected task (Q5;
    /// provisional `shift+r`).
    RerunEdit,
    /// Open the selected task's own requests in Traffic (`scan:<id>`, Q5;
    /// provisional `t`).
    OpenTraffic,
    /// Select the task a rerun came from (Q5; palette and menu only).
    GoParent,
    /// Focus field `n` of the rerun form (click; not bindable).
    FormField(u8),
    /// Open the dropdown of field `n` of the rerun form (click on `▾`).
    FormOpen(u8),
    /// Pick row `n` of the open dropdown (click).
    FormPick(u16),
    /// Press button `n` of the rerun form (`0` Run, `1` Run as it was, `2`
    /// Cancel; click).
    FormButton(u8),
    /// Show the task numbered `n` (`#n` in the list): an Apprentice Check
    /// card's `[ Open task ]` (QA-2402; not bindable).
    SelectTaskNumber(u32),
    // SC2: the Issues-list commands (`docs/ux/scanner-issues.md` §8; no
    // default chords, `keybindings.md` §3.11).
    /// Show the selected issue row's occurrences (SC2).
    IssueExpand,
    /// Hide the selected issue row's occurrences (SC2).
    IssueCollapse,
    /// Cycle the Issues source filter all → active → passive (SC2).
    SourceNext,
    /// Show issues of every source (SC2).
    SourceAll,
    /// Show active issues only (SC2).
    SourceActive,
    /// Show passive issues only (SC2).
    SourcePassive,
    /// Clear the passive issues, after a confirm (SC2).
    ClearPassive,
    /// Stop the retroactive passive sweep (SC2).
    PassiveSweepCancel,
    // SC5 (`docs/ux/scanner-params.md`; no default chords, §3.11).
    /// Diff a pair issue's `b` response against `a`'s (SC5 §4).
    EvidenceDiff,
    /// Forget the remembered scan parameters (SC5 §2.5).
    ParamsForget,
    /// Show stop `n` of the pair or step strip (click; not bindable).
    StripStop(u8),
    // SC3: late out-of-band hits (`docs/ux/scanner-oast.md` §8; no default
    // chords, `keybindings.md` §3.11).
    /// Open the newest late issue not opened yet (SC3).
    OpenLate,
    /// Open the selected issue's interaction in Oracle (SC3).
    OpenOracle,
}

impl ScannerCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<ScannerCmd> {
        vec![
            Self::Show,
            Self::Open,
            Self::Rerun,
            Self::RerunEdit,
            Self::Cancel,
            Self::ClearFinished,
            Self::OpenTraffic,
            Self::GoParent,
            Self::ViewNext,
            Self::ViewPrev,
            Self::Mark,
            Self::IssueExpand,
            Self::IssueCollapse,
            Self::SourceNext,
            Self::SourceAll,
            Self::SourceActive,
            Self::SourcePassive,
            Self::ClearPassive,
            Self::PassiveSweepCancel,
            Self::EvidenceDiff,
            Self::ParamsForget,
            Self::OpenLate,
            Self::OpenOracle,
        ]
    }

    /// True for the commands that act in the Scanner tool itself (the app
    /// switches there first). Only [`Self::Show`] is bare navigation.
    pub fn shows_tool(self) -> bool {
        !matches!(self, Self::Show | Self::ParamsForget)
    }

    /// True for the pointer-only rows of the rerun form.
    pub fn is_mouse(self) -> bool {
        matches!(
            self,
            Self::FormField(_)
                | Self::FormOpen(_)
                | Self::FormPick(_)
                | Self::FormButton(_)
                | Self::SelectTaskNumber(_)
                | Self::StripStop(_)
        )
    }

    /// Keymap id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::Show => ("scanner.show", "Go to Scanner"),
            Self::Open => ("scanner.open", "Open scan detail"),
            Self::Cancel => ("scanner.cancel", "Cancel scan"),
            Self::ClearFinished => ("scanner.clear_finished", "Clear finished scans"),
            Self::ViewNext => ("scanner.view_next", "Next detail view"),
            Self::ViewPrev => ("scanner.view_prev", "Previous detail view"),
            Self::Mark => ("scanner.mark", "Mark row to compare (Scry)"),
            Self::Rerun => ("scanner.rerun", "Rerun scan"),
            Self::RerunEdit => ("scanner.rerun_edit", "Rerun scan with changes…"),
            Self::OpenTraffic => ("scanner.open_traffic", "Open scan's requests in Traffic"),
            Self::GoParent => ("scanner.go_parent", "Go to the scan it reran"),
            Self::FormField(_) => ("mouse.scanner_form_field", "Focus rerun field"),
            Self::FormOpen(_) => ("mouse.scanner_form_open", "Open rerun choices"),
            Self::FormPick(_) => ("mouse.scanner_form_pick", "Pick rerun choice"),
            Self::FormButton(_) => ("mouse.scanner_form_button", "Press rerun button"),
            Self::SelectTaskNumber(_) => ("mouse.scanner_select_task_number", "Show scan task"),
            // SC2: ids and titles from `docs/ux/scanner-issues.md` §8.
            Self::IssueExpand => ("scanner.issue_expand", "Show the issue's occurrences"),
            Self::IssueCollapse => ("scanner.issue_collapse", "Hide the issue's occurrences"),
            Self::SourceNext => (
                "scanner.source_next",
                "Issues: next source (all, active, passive)",
            ),
            Self::SourceAll => ("scanner.source_all", "Issues: all sources"),
            Self::SourceActive => ("scanner.source_active", "Issues: active only"),
            Self::SourcePassive => ("scanner.source_passive", "Issues: passive only"),
            Self::ClearPassive => ("scanner.clear_passive", "Clear passive issues"),
            Self::PassiveSweepCancel => ("scanner.passive_sweep_cancel", "Stop the passive sweep"),
            Self::EvidenceDiff => ("scanner.evidence_diff", "Diff b against a"),
            Self::StripStop(_) => ("mouse.scanner_strip_stop", "Show strip stop"),
            Self::ParamsForget => (
                "scanner.params_forget",
                "Forget remembered scan parameters (this session)",
            ),
            Self::OpenLate => (
                "scanner.open_late",
                "Open the newest late out-of-band issue",
            ),
            Self::OpenOracle => (
                "scanner.open_oracle",
                "Open the issue's interaction in Oracle",
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = ScannerCmd::all();
        let ids: HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(all.iter().all(|c| c.meta().0.starts_with("scanner.")));
        assert!(all.iter().all(|c| !c.is_mouse()));
        assert!(ScannerCmd::FormPick(0).meta().0.starts_with("mouse."));
    }
}
