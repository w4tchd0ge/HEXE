//! Match-and-replace commands (MR, `docs/ux/settings.md` §19): the proxy
//! rules under Settings › Proxy, their form, the rule test and Traffic's
//! sent / original switch. They live in
//! [`Action::Rules`](crate::action::Action) so the palette and help list
//! each with its live binding. None has a default chord
//! (`docs/ux/keybindings.md` §3.11).

/// Something the user can do with the proxy's match-and-replace rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RulesCmd {
    /// Settings › Proxy, on the rule list.
    Open,
    /// Open the form for a new rule.
    Add,
    /// Open the form on the selected rule.
    Edit,
    /// Turn the selected rule on or off.
    Toggle,
    /// Delete the selected rule (asks first).
    Delete,
    /// Move the selected rule one up in its file.
    MoveUp,
    /// Move the selected rule one down in its file.
    MoveDown,
    /// Run the rule (the open form's, else the selected one) on the
    /// request selected in Traffic and show before and after.
    Test,
    /// Pause every proxy rule for this session, or resume them.
    PauseAll,
    /// Ask to allow the project's proxy rules that wait for consent on
    /// this machine (MR review finding 1).
    AllowProject,
    /// The app: the engine found project rules waiting at load; ask
    /// (with an input grace, Not now the default).
    AskConsent,
    /// Traffic: show the request as the client sent it, or as it was sent
    /// after the rules.
    ShowOriginal,
    /// Save the open form.
    Save,
    /// Mouse: select rule row `n` and turn it on or off (its box).
    ToggleAt(usize),
    /// Mouse: focus field `n` of the open form (a choice or a box steps).
    Field(u8),
}

impl RulesCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<RulesCmd> {
        vec![
            Self::Open,
            Self::Add,
            Self::Edit,
            Self::Toggle,
            Self::Delete,
            Self::MoveUp,
            Self::MoveDown,
            Self::Test,
            Self::PauseAll,
            Self::AllowProject,
            Self::ShowOriginal,
            Self::Save,
        ]
    }

    /// Keymap id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::Open => ("proxy.rules.open", "Match and replace rules"),
            Self::Add => ("proxy.rule.add", "Add match-and-replace rule"),
            Self::Edit => ("proxy.rule.edit", "Edit match-and-replace rule"),
            Self::Toggle => ("proxy.rule.toggle", "Turn match-and-replace rule on or off"),
            Self::Delete => ("proxy.rule.delete", "Delete match-and-replace rule"),
            Self::MoveUp => ("proxy.rule.move_up", "Move match-and-replace rule up"),
            Self::MoveDown => ("proxy.rule.move_down", "Move match-and-replace rule down"),
            Self::Test => (
                "proxy.rule.test",
                "Test rule on the selected Traffic request",
            ),
            Self::PauseAll => ("proxy.rules.pause_all", "Pause or resume all proxy rules"),
            Self::AllowProject => (
                "proxy.rules.allow_project",
                "Allow this project's proxy rules…",
            ),
            Self::AskConsent => ("app.proxy_rules_consent", "Ask about project proxy rules"),
            Self::ShowOriginal => ("traffic.show_original", "Show original request"),
            Self::Save => ("proxy.rule.save", "Save match-and-replace rule"),
            Self::ToggleAt(_) => ("mouse.proxy_rule_toggle", "Turn rule on or off"),
            Self::Field(_) => ("mouse.proxy_rule_field", "Rule form field"),
        }
    }

    /// True for the commands only a click (or the app itself) runs.
    pub fn is_mouse(self) -> bool {
        matches!(self, Self::ToggleAt(_) | Self::Field(_) | Self::AskConsent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_none_is_a_mouse_command() {
        let all = RulesCmd::all();
        let ids: std::collections::HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(all.iter().all(|c| !c.is_mouse()));
        assert!(RulesCmd::ToggleAt(2).is_mouse());
        assert!(RulesCmd::Field(0).is_mouse());
    }
}
