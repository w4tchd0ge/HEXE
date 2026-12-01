//! Extensions tab actions (I2). They live in
//! [`Action::Extensions`](crate::action::Action) so the command palette lists
//! each one with its live binding.

use crate::action::Category;

/// Something the user can do in the Extensions tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExtensionsCmd {
    /// Discover and load plugins (built-in samples + `.rhai` scripts under
    /// the plugins directory); already-loaded ones are skipped.
    Load,
    /// Enable the selected plugin, re-registering its hooks live.
    Enable,
    /// Disable the selected plugin (drops its registrations, keeps it loaded).
    Disable,
    /// Reload the selected plugin: clears a fault, drops its registrations
    /// and registers it again; a script is read again from its file.
    Reload,
    /// Unload the selected plugin entirely.
    Unload,
}

impl ExtensionsCmd {
    /// Every command, in palette order.
    pub fn all() -> Vec<ExtensionsCmd> {
        vec![
            Self::Load,
            Self::Enable,
            Self::Disable,
            Self::Reload,
            Self::Unload,
        ]
    }

    /// Keymap id, palette title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        let (id, title) = match self {
            Self::Load => ("extensions.load", "Load plugins"),
            Self::Enable => ("extensions.enable", "Enable plugin"),
            Self::Disable => ("extensions.disable", "Disable plugin"),
            Self::Reload => ("extensions.reload", "Reload plugin"),
            Self::Unload => ("extensions.unload", "Unload plugin"),
        };
        (id, title, Category::Extensions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = ExtensionsCmd::all();
        let ids: std::collections::HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(ids.iter().all(|id| id.starts_with("extensions.")));
    }
}
