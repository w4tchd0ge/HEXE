//! Jobs panel actions (S4). They live in
//! [`Action::Jobs`](crate::action::Action) so the palette lists each one
//! with its live binding (`docs/ux/jobs.md` §6).

use crate::action::Category;

/// A column of the jobs table, in display order (tree.rs maps each to its
/// slot and heading). Sortable like every table (roles-tables).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JobColumn {
    /// The job's state word.
    Status,
    /// Its id (`#`).
    Id,
    /// The action or tool label.
    Action,
    /// The target as named by the user.
    Target,
    /// When it started (UTC).
    Started,
    /// How long it ran.
    Duration,
    /// The exit code.
    Exit,
}

impl JobColumn {
    /// Every column, in display order.
    pub const ALL: [JobColumn; 7] = [
        Self::Status,
        Self::Id,
        Self::Action,
        Self::Target,
        Self::Started,
        Self::Duration,
        Self::Exit,
    ];
}

/// Something the user can do in the Tools tab's Jobs panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JobsCmd {
    /// Go to the Tools tab (global, `alt+shift+j`; S3 UX §15.11 #4).
    Show,
    /// Open the Run a tool form (nmap, ffuf, subfinder or sslscan on a target).
    New,
    /// Cancel the selected job (asks first while it runs).
    Cancel,
    /// Run the selected job's command again (scope checked again, the
    /// exact command shown first).
    Rerun,
    /// Show the selected job's parsed results in the lower pane.
    Results,
    /// Show the selected job's output in the lower pane.
    Output,
    /// Copy the selected job's exact command.
    CopyCommand,
    /// Show where the selected job's results are in the Map: the hosts an
    /// nmap job imported (L1), the host or service another job's results
    /// went under (playtest F4); also Enter on its Results.
    ShowInServices,
    /// Run the selected ffuf job again from the folder of the found URL
    /// under the Results cursor (playtest F3): the typed Edit command
    /// opens with that folder as its one editable target part; nothing
    /// runs before the confirm.
    RunFromHere,
    /// Wrap long output lines (and the command) in the lower pane, or cut
    /// them at the pane edge (on by default).
    ToggleWrap,
    /// Go to the next match of the find field (playtest F2; opens the
    /// field when it is closed).
    FindNext,
    /// Go to the previous match of the find field.
    FindPrev,
    /// Close the find field and drop its highlights.
    FindClose,
    /// Focus field `n` of the Run a tool form (click; not bindable).
    FormField(u8),
    /// Pick tool `n` in the Run a tool form (click; not bindable).
    FormTool(u8),
    /// Tick or clear the Run a tool form's checkbox (subfinder's `All
    /// sources`; click; not bindable, Space ticks it from the keyboard).
    FormCheck,
    /// Sort the table by this column; again on the same column reverses
    /// (a header click; roles-tables — click and palette only, no chord).
    SortBy(JobColumn),
}

impl JobsCmd {
    /// Every command, in palette order.
    pub fn all() -> Vec<JobsCmd> {
        let mut v = vec![
            Self::Show,
            Self::New,
            Self::Cancel,
            Self::Rerun,
            Self::Results,
            Self::Output,
            Self::CopyCommand,
            Self::ShowInServices,
            Self::RunFromHere,
            Self::ToggleWrap,
            Self::FindNext,
            Self::FindPrev,
            Self::FindClose,
        ];
        v.extend(JobColumn::ALL.into_iter().map(Self::SortBy));
        v
    }

    /// Keymap id, palette title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        let (id, title) = match self {
            Self::Show => return ("jobs.show", "Go to Tools", Category::Navigation),
            Self::New => ("jobs.new", "Run a tool…"),
            Self::Cancel => ("jobs.cancel", "Cancel job"),
            Self::Rerun => ("jobs.rerun", "Run job again…"),
            Self::Results => ("jobs.results", "Show job results"),
            Self::Output => ("jobs.output", "Show job output"),
            Self::CopyCommand => ("jobs.copy_command", "Copy job command"),
            Self::ShowInServices => ("jobs.show_in_services", "Show job's results in the Map"),
            Self::RunFromHere => ("jobs.run_from_here", "Run again from here…"),
            Self::ToggleWrap => ("jobs.toggle_wrap", "Wrap job output"),
            Self::FindNext => ("jobs.find_next", "Next match in job output"),
            Self::FindPrev => ("jobs.find_prev", "Previous match in job output"),
            Self::FindClose => ("jobs.find_close", "Close find in job output"),
            Self::SortBy(c) => match c {
                JobColumn::Status => ("jobs.sort.status", "Sort jobs by Status"),
                JobColumn::Id => ("jobs.sort.id", "Sort jobs by #"),
                JobColumn::Action => ("jobs.sort.action", "Sort jobs by Action"),
                JobColumn::Target => ("jobs.sort.target", "Sort jobs by Target"),
                JobColumn::Started => ("jobs.sort.started", "Sort jobs by UTC"),
                JobColumn::Duration => ("jobs.sort.duration", "Sort jobs by Duration"),
                JobColumn::Exit => ("jobs.sort.exit", "Sort jobs by Exit"),
            },
            Self::FormField(_) => return ("mouse.jobs_field", "Focus field", Category::Mouse),
            Self::FormTool(_) => return ("mouse.jobs_tool", "Pick tool", Category::Mouse),
            Self::FormCheck => return ("mouse.jobs_check", "Tick checkbox", Category::Mouse),
        };
        (id, title, Category::Tools)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = JobsCmd::all();
        let ids: std::collections::HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(ids.iter().all(|id| id.starts_with("jobs.")));
    }
}
