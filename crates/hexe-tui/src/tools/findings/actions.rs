//! Findings actions (V2/V3). They live in
//! [`Action::Findings`](crate::action::Action) so the palette lists each
//! one with its live binding (`docs/ux/findings.md` §8). Create finding
//! from this and Add as evidence are Message actions: any tool offers them
//! for its selected request.

use hexe_core::findings::{FindingSort, Severity, Status};

use crate::action::Category;

/// The word for a finding nobody has decided on (a draft), as every view
/// says it: rename it here, in both forms. A macro because the palette's
/// titles are put together from it at compile time.
macro_rules! new_word {
    () => {
        "New"
    };
    (lower) => {
        "new"
    };
}
pub(crate) use new_word;

/// A sortable list column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FindingColumn {
    /// `F-n`.
    Seq,
    /// Severity.
    Severity,
    /// Workflow status.
    Status,
    /// Title.
    Title,
    /// First asset host.
    Host,
    /// CVSS score.
    Cvss,
    /// Last change.
    Updated,
}

impl FindingColumn {
    /// Every column, in display order.
    pub const ALL: [FindingColumn; 7] = [
        Self::Seq,
        Self::Severity,
        Self::Status,
        Self::Title,
        Self::Host,
        Self::Cvss,
        Self::Updated,
    ];

    /// The store's sort key.
    pub fn sort(self) -> FindingSort {
        match self {
            Self::Seq => FindingSort::Seq,
            Self::Severity => FindingSort::Severity,
            Self::Status => FindingSort::Status,
            Self::Title => FindingSort::Title,
            Self::Host => FindingSort::Host,
            Self::Cvss => FindingSort::Cvss,
            Self::Updated => FindingSort::Updated,
        }
    }

    /// Header text.
    pub fn header(self) -> &'static str {
        match self {
            Self::Seq => "#",
            Self::Severity => "Sev",
            Self::Status => "Status",
            Self::Title => "Title",
            Self::Host => "Host",
            Self::Cvss => "CVSS",
            Self::Updated => "Updated",
        }
    }

    /// Whether a fresh sort on this column starts with the largest value
    /// (most severe, highest score, newest first).
    pub fn starts_descending(self) -> bool {
        matches!(
            self,
            Self::Seq | Self::Severity | Self::Cvss | Self::Updated
        )
    }
}

/// Something the user can do with findings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FindingsCmd {
    /// Create a finding from the selected request in any tool (never
    /// switches tools).
    CreateFrom,
    /// Pin the selected request as evidence of an existing finding (opens
    /// the picker).
    AddEvidence,
    /// Go to the Findings tool.
    Show,
    /// Start a blank finding.
    New,
    /// Delete the selected finding (asks first).
    Delete,
    /// Open the status menu for the selected finding.
    SetStatusMenu,
    /// Set the selected finding's status.
    SetStatus(Status),
    /// Set the selected finding's severity (only without a CVSS vector).
    SetSeverity(Severity),
    /// Show (or stop showing) only findings of a severity.
    FilterSeverity(Severity),
    /// Show (or stop showing) only findings of a status.
    FilterStatus(Status),
    /// Clear every list filter.
    ClearFilters,
    /// Sort the list by a column (again: reverse).
    SortBy(FindingColumn),
    /// Reverse the sort direction.
    ToggleSortDir,
    /// Remove the selected detail item (asset, reference, evidence, the
    /// CVSS vector, a notice).
    Remove,
    /// Save the Markdown text open in the viewer.
    Save,
    /// Show the evidence response.
    ViewNext,
    /// Show the evidence request.
    ViewPrev,
    /// Dismiss the duplicate or version notice of the open finding.
    DismissHint,
    /// Next value of the selected detail row (status, severity, CVSS
    /// metric; an exchange: its response).
    StepNext,
    /// Previous value of the selected detail row (an exchange: its
    /// request).
    StepPrev,
    /// Add the waiting evidence to picker row `i` (mouse and the picker
    /// menu only).
    AddEvidenceTo(usize),
    /// Set CVSS metric `metric` (index into the catalogue) to value
    /// `value` (index into its values; a picker click).
    CvssSet {
        /// Catalogue index.
        metric: u8,
        /// Value index.
        value: u8,
    },
    /// Go to finding `F-seq` (the duplicate hint's link).
    Open(u32),
    /// List every duplicate hint of the open finding (the `+ n more`
    /// link, QA-131).
    ListDuplicates,
    /// Show and focus pane `i` (a deck title click below 80 columns).
    ShowPane(u8),
    /// Open the Export findings dialog (V5).
    Export,
    /// Open the Import findings dialog (V5).
    Import,
    /// Copy the open finding's evidence into the selected possible
    /// duplicate, then offer to delete the open one (V4).
    MergeDuplicate,
    /// A click on control `value` of row `field` in the export / import
    /// dialog.
    TransferPick {
        /// Row index.
        field: u8,
        /// Control index in the row.
        value: u8,
    },
    /// Merge the open finding's evidence into `F-seq` (the hint's link).
    MergeInto(u32),
    /// Dismiss `F-seq` as a duplicate of the open finding (the hint's
    /// link).
    DismissDuplicate(u32),
    /// Show the selected evidence's exchange in Traffic, its row selected
    /// (the finding's first exchange from the list; UA2).
    ShowInTraffic,
    /// Show the selected place's host on the Map.
    ShowOnMap,
    /// Copy the open finding as Markdown (for a report tool).
    CopyMarkdown,
    /// Show the open finding's rare fields (assets, references, CVSS,
    /// every evidence item) in place of its page, or go back.
    Details,
    /// Show the selected place's whole message in place of the page.
    WholeMessage,
    /// Write in the open finding's note.
    Note,
    /// Save the note as typed (after a failed save, or over a change made
    /// elsewhere).
    NoteKeep,
    /// Drop what was typed in the note for the text saved elsewhere.
    NoteTake,
    /// List the findings marked `Not real` too, or hide them again.
    ShowRejected,
    /// Open the severity menu for the open finding.
    SetSeverityMenu,
    /// `← Places`: the left bar shows the places again.
    Places,
    /// The findings on the left bar, with the keys.
    List,
    /// Scroll the list by a row (`true`: down; the wheel over it).
    ListScroll(bool),
    /// A press on place `at` of the page, or on one of its words.
    Place {
        /// Its position, from 0.
        at: u16,
        /// What to do with it.
        verb: PlaceVerb,
    },
}

/// What a press on a place of a finding's page does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlaceVerb {
    /// Select it.
    Select,
    /// Open its request in Recast (never sent).
    Recast,
    /// Show it in Traffic.
    Traffic,
    /// Show its host on the Map.
    Map,
    /// Show its whole message.
    Whole,
}

/// The word the view shows for a status. `New` and `Not real` say what to
/// do with a finding; the stored values, exports and action ids keep
/// `draft` and `false_positive`.
pub fn status_word(s: Status) -> &'static str {
    match s {
        Status::Draft => new_word!(),
        Status::FalsePositive => "Not real",
        Status::Confirmed | Status::Fixed | Status::Retest => s.label(),
    }
}

/// Severity filter chips, most severe first.
pub const SEVERITY_CHIPS: [Severity; 6] = [
    Severity::Critical,
    Severity::High,
    Severity::Medium,
    Severity::Low,
    Severity::Info,
    Severity::None,
];

/// Short chip label of a severity.
pub fn severity_chip(s: Severity) -> &'static str {
    match s {
        Severity::Critical => "crit",
        Severity::High => "high",
        Severity::Medium => "med",
        Severity::Low => "low",
        Severity::Info => "info",
        Severity::None => "none",
    }
}

/// Short chip label of a status.
pub fn status_chip(s: Status) -> &'static str {
    match s {
        Status::Draft => "draft",
        Status::Confirmed => "conf",
        Status::FalsePositive => "fp",
        Status::Fixed => "fixed",
        Status::Retest => "retest",
    }
}

impl FindingsCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<FindingsCmd> {
        let mut v = vec![
            Self::CreateFrom,
            Self::AddEvidence,
            Self::Show,
            Self::New,
            Self::Delete,
            Self::SetStatusMenu,
        ];
        v.extend(Status::ALL.into_iter().map(Self::SetStatus));
        v.extend(SEVERITY_CHIPS.into_iter().map(Self::SetSeverity));
        v.extend(SEVERITY_CHIPS.into_iter().map(Self::FilterSeverity));
        v.extend(Status::ALL.into_iter().map(Self::FilterStatus));
        v.push(Self::ClearFilters);
        v.extend(FindingColumn::ALL.into_iter().map(Self::SortBy));
        v.extend([
            Self::ToggleSortDir,
            Self::Remove,
            Self::Save,
            Self::ViewNext,
            Self::ViewPrev,
            Self::DismissHint,
            Self::StepNext,
            Self::StepPrev,
            Self::Export,
            Self::Import,
            Self::MergeDuplicate,
            Self::ShowInTraffic,
            Self::ShowOnMap,
            Self::CopyMarkdown,
            Self::Details,
            Self::WholeMessage,
            Self::Note,
            Self::NoteKeep,
            Self::NoteTake,
            Self::ShowRejected,
            Self::SetSeverityMenu,
            Self::Places,
            Self::List,
        ]);
        v
    }

    /// True for the picker and mouse commands that carry a runtime value
    /// (not bindable, never in the palette; tests).
    #[cfg(test)]
    pub fn is_pointer(self) -> bool {
        matches!(
            self,
            Self::AddEvidenceTo(_)
                | Self::CvssSet { .. }
                | Self::Open(_)
                | Self::ListDuplicates
                | Self::ShowPane(_)
                | Self::TransferPick { .. }
                | Self::MergeInto(_)
                | Self::DismissDuplicate(_)
                | Self::ListScroll(_)
                | Self::Place { .. }
        )
    }

    /// Commands that act where the user is (from another tool they run in
    /// Findings without switching to it).
    pub fn runs_in_place(self) -> bool {
        matches!(self, Self::AddEvidenceTo(_))
    }

    /// Keymap id, palette title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        use Category as C;
        let f = C::Findings;
        match self {
            Self::CreateFrom => (
                "findings.create_from",
                "Create finding from this",
                C::Message,
            ),
            Self::AddEvidence => (
                "findings.add_evidence",
                "Add as evidence to finding",
                C::Message,
            ),
            Self::Show => ("findings.show", "Go to Findings", C::Navigation),
            Self::New => ("findings.new", "New finding", f),
            Self::Delete => ("findings.delete", "Delete finding…", f),
            Self::SetStatusMenu => ("findings.set_status", "Set finding status…", f),
            Self::SetStatus(s) => match s {
                Status::Draft => (
                    "findings.status.draft",
                    concat!("Set status: ", new_word!()),
                    f,
                ),
                Status::Confirmed => ("findings.status.confirmed", "Set status: Confirmed", f),
                Status::FalsePositive => {
                    ("findings.status.false_positive", "Set status: Not real", f)
                }
                Status::Fixed => ("findings.status.fixed", "Set status: Fixed", f),
                Status::Retest => ("findings.status.retest", "Set status: Retest", f),
            },
            Self::SetSeverity(s) => match s {
                Severity::Critical => ("findings.severity.critical", "Set severity: Critical", f),
                Severity::High => ("findings.severity.high", "Set severity: High", f),
                Severity::Medium => ("findings.severity.medium", "Set severity: Medium", f),
                Severity::Low => ("findings.severity.low", "Set severity: Low", f),
                Severity::Info => ("findings.severity.info", "Set severity: Info", f),
                Severity::None => ("findings.severity.none", "Set severity: None", f),
            },
            Self::FilterSeverity(s) => match s {
                Severity::Critical => ("findings.filter.critical", "Filter findings: Critical", f),
                Severity::High => ("findings.filter.high", "Filter findings: High", f),
                Severity::Medium => ("findings.filter.medium", "Filter findings: Medium", f),
                Severity::Low => ("findings.filter.low", "Filter findings: Low", f),
                Severity::Info => ("findings.filter.info", "Filter findings: Info", f),
                Severity::None => (
                    "findings.filter.severity_none",
                    "Filter findings: severity None",
                    f,
                ),
            },
            Self::FilterStatus(s) => match s {
                Status::Draft => (
                    "findings.filter.draft",
                    concat!("Filter findings: ", new_word!()),
                    f,
                ),
                Status::Confirmed => ("findings.filter.confirmed", "Filter findings: Confirmed", f),
                Status::FalsePositive => (
                    "findings.filter.false_positive",
                    "Filter findings: Not real",
                    f,
                ),
                Status::Fixed => ("findings.filter.fixed", "Filter findings: Fixed", f),
                Status::Retest => ("findings.filter.retest", "Filter findings: Retest", f),
            },
            Self::ClearFilters => ("findings.filter.clear", "Clear finding filters", f),
            Self::SortBy(c) => match c {
                FindingColumn::Seq => ("findings.sort.seq", "Sort findings by number", f),
                FindingColumn::Severity => {
                    ("findings.sort.severity", "Sort findings by severity", f)
                }
                FindingColumn::Status => ("findings.sort.status", "Sort findings by status", f),
                FindingColumn::Title => ("findings.sort.title", "Sort findings by title", f),
                FindingColumn::Host => ("findings.sort.host", "Sort findings by host", f),
                FindingColumn::Cvss => ("findings.sort.cvss", "Sort findings by CVSS score", f),
                FindingColumn::Updated => {
                    ("findings.sort.updated", "Sort findings by last change", f)
                }
            },
            Self::ToggleSortDir => ("findings.toggle_sort_dir", "Reverse finding sort order", f),
            Self::Remove => ("findings.remove", "Remove selected item", f),
            Self::Save => ("findings.save", "Save finding text", f),
            Self::ViewNext => ("findings.view_next", "Show evidence response", f),
            Self::ViewPrev => ("findings.view_prev", "Show evidence request", f),
            Self::DismissHint => (
                "findings.dismiss_hint",
                "Dismiss notice or duplicate hint",
                f,
            ),
            Self::StepNext => ("findings.step_next", "Next value of the detail row", f),
            Self::StepPrev => ("findings.step_prev", "Previous value of the detail row", f),
            Self::AddEvidenceTo(_) => (
                "mouse.findings_add_to",
                "Add evidence to this finding",
                C::Mouse,
            ),
            Self::CvssSet { .. } => ("mouse.findings_cvss", "Set CVSS metric", C::Mouse),
            Self::Open(_) => ("mouse.findings_open", "Go to finding", C::Mouse),
            Self::ListDuplicates => (
                "mouse.findings_duplicates",
                "List possible duplicates",
                C::Mouse,
            ),
            Self::ShowPane(_) => ("mouse.findings_pane", "Show pane", C::Mouse),
            Self::Export => ("findings.export", "Export findings…", f),
            Self::Import => ("findings.import", "Import findings…", f),
            Self::MergeDuplicate => (
                "findings.merge_duplicate",
                "Merge evidence into duplicate…",
                f,
            ),
            Self::ShowInTraffic => ("findings.show_in_traffic", "Show evidence in Traffic", f),
            Self::ShowOnMap => ("findings.show_on_map", "Show place on the Map", f),
            Self::CopyMarkdown => ("findings.copy_markdown", "Copy finding as Markdown", f),
            Self::Details => ("findings.details", "Finding details (or back)", f),
            Self::WholeMessage => ("findings.whole_message", "Show the whole message", f),
            Self::Note => ("findings.note", "Write a note on the finding", f),
            Self::NoteKeep => ("findings.note_keep", "Save the note as typed", f),
            Self::NoteTake => ("findings.note_take", "Take the note saved elsewhere", f),
            Self::ShowRejected => (
                "findings.show_rejected",
                "Show or hide findings that are not real",
                f,
            ),
            Self::SetSeverityMenu => ("findings.set_severity", "Set finding severity…", f),
            Self::Places => (
                "findings.places",
                "Findings: back to Places on the left bar",
                f,
            ),
            Self::List => ("findings.list", "Findings: the list on the left bar", f),
            Self::ListScroll(_) => ("mouse.findings_scroll", "Scroll the findings", C::Mouse),
            Self::Place { verb, .. } => match verb {
                PlaceVerb::Select => ("mouse.findings_place", "Select this place", C::Mouse),
                PlaceVerb::Recast => (
                    "mouse.findings_place_recast",
                    "Send this place to Recast",
                    C::Mouse,
                ),
                PlaceVerb::Traffic => (
                    "mouse.findings_place_traffic",
                    "Show this place in Traffic",
                    C::Mouse,
                ),
                PlaceVerb::Map => (
                    "mouse.findings_place_map",
                    "Show this place on the Map",
                    C::Mouse,
                ),
                PlaceVerb::Whole => (
                    "mouse.findings_place_whole",
                    "Show this place's whole message",
                    C::Mouse,
                ),
            },
            Self::TransferPick { .. } => {
                ("mouse.findings_transfer", "Pick an export option", C::Mouse)
            }
            Self::MergeInto(_) => (
                "mouse.findings_merge",
                "Merge evidence into this finding",
                C::Mouse,
            ),
            Self::DismissDuplicate(_) => {
                ("mouse.findings_dismiss", "Dismiss this duplicate", C::Mouse)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = FindingsCmd::all();
        let ids: std::collections::HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(ids.iter().all(|id| id.starts_with("findings.")));
        assert!(all.iter().all(|c| !c.is_pointer()));
    }

    #[test]
    fn pointer_commands_are_mouse_only() {
        for c in [
            FindingsCmd::AddEvidenceTo(0),
            FindingsCmd::CvssSet {
                metric: 0,
                value: 0,
            },
            FindingsCmd::Open(3),
        ] {
            assert!(c.is_pointer());
            assert_eq!(c.meta().2, Category::Mouse);
        }
    }

    #[test]
    fn create_and_add_are_message_actions() {
        assert_eq!(FindingsCmd::CreateFrom.meta().2, Category::Message);
        assert_eq!(FindingsCmd::AddEvidence.meta().2, Category::Message);
        assert_eq!(FindingsCmd::Show.meta().2, Category::Navigation);
    }
}
