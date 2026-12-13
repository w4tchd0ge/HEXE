//! Jobs panel actions (S4). They live in
//! [`Action::Jobs`](crate::action::Action) so the palette lists each one
//! with its live binding (`docs/ux/jobs.md` §6).

use crate::action::Category;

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
    /// Show the hosts the selected nmap job imported in Target › Services
    /// (L1; also Enter on its Results).
    ShowInServices,
    /// Wrap long output lines (and the command) in the lower pane, or cut
    /// them at the pane edge (on by default).
    ToggleWrap,
    /// Focus field `n` of the Run a tool form (click; not bindable).
    FormField(u8),
    /// Pick tool `n` in the Run a tool form (click; not bindable).
    FormTool(u8),
}

impl JobsCmd {
    /// Every command, in palette order.
    pub fn all() -> Vec<JobsCmd> {
        vec![
            Self::Show,
            Self::New,
            Self::Cancel,
            Self::Rerun,
            Self::Results,
            Self::Output,
            Self::CopyCommand,
            Self::ShowInServices,
            Self::ToggleWrap,
        ]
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
            Self::ShowInServices => ("jobs.show_in_services", "Show job's hosts in Services"),
            Self::ToggleWrap => ("jobs.toggle_wrap", "Wrap job output"),
            Self::FormField(_) => return ("mouse.jobs_field", "Focus field", Category::Mouse),
            Self::FormTool(_) => return ("mouse.jobs_tool", "Pick tool", Category::Mouse),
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
