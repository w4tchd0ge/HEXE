//! Browser-extension commands (BX-E, `docs/ux/browser.md` "Your
//! extensions"): the user's extension list under Settings › Browser. They
//! live in [`Action::BrowserExt`](crate::action::Action) so the palette and
//! help list each with its live binding. None has a default chord
//! (`docs/ux/keybindings.md` §3.11), and none is on the agent surface:
//! each changes what code HEXE's browser loads.

/// Something the user can do with their browser extensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrowserExtCmd {
    /// Settings › Browser, on the extension list.
    Open,
    /// Add an unpacked extension folder to the list (a name, then the
    /// path, with Tab completion).
    Add,
    /// Turn the selected extension on or off for this project (on: its
    /// files as they are now are allowed on this machine).
    Toggle,
    /// Ask to allow the project's extensions that wait (changed files, a
    /// received or copied project).
    Allow,
    /// Remove the selected extension from the list (and from this
    /// project).
    Remove,
    /// Mouse: select extension row `n` and turn it on or off (its box).
    ToggleAt(usize),
}

impl BrowserExtCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<BrowserExtCmd> {
        vec![
            Self::Open,
            Self::Add,
            Self::Toggle,
            Self::Allow,
            Self::Remove,
        ]
    }

    /// Keymap id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::Open => ("browser.extensions.open", "Browser extensions"),
            Self::Add => ("browser.extension.add", "Add browser extension folder…"),
            Self::Toggle => (
                "browser.extension.toggle",
                "Turn browser extension on or off for this project",
            ),
            Self::Allow => (
                "browser.extension.approve",
                "Allow this project's browser extensions…",
            ),
            Self::Remove => (
                "browser.extension.remove",
                "Remove browser extension from your list",
            ),
            Self::ToggleAt(_) => ("mouse.browser_extension_toggle", "Turn extension on or off"),
        }
    }

    /// True for the commands only a click runs.
    pub fn is_mouse(self) -> bool {
        matches!(self, Self::ToggleAt(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_none_is_a_mouse_command() {
        let all = BrowserExtCmd::all();
        let ids: std::collections::HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(all.iter().all(|c| !c.is_mouse()));
        assert!(BrowserExtCmd::ToggleAt(0).is_mouse());
    }
}
