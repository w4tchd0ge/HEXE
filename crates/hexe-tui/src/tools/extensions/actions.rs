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
    /// Delete what the selected plugin stored for this project (PC2;
    /// asks first).
    DeleteProjectStore,
    /// Delete what the selected plugin stored for every project (PC2;
    /// asks first).
    DeleteUserStore,
    /// Copy the `keymap.toml` lines that bind the selected plugin command
    /// (PC3): `[plugincmd-<key>]` and `<id> = "<chord>"`.
    CopyCommandKey,
    /// Open the consent dialog for what the selected plugin requested and
    /// does not hold (PC6, `plugin-views.md` §13.6; `[ Grant… ]`).
    ReviewAccess,
    /// Withdraw the capability under the detail cursor from the selected
    /// plugin at once (PC6; `[ Revoke ]`). Never unloads it.
    Revoke,
    /// Turn autoload on or off for the selected plugin, pinned to its
    /// files (PC6 §13.7; `[ Turn on ]` / `[ Turn off ]`).
    Autoload,
    /// Scan the plugins folder again: read manifests and hash files, run
    /// no plugin code (PC6).
    Rescan,
    /// A press on the button of access row `n` of the selected plugin
    /// (PC6): `[ Revoke ]` or `[ Grant… ]`. Runtime only, not bindable.
    AccessRow(u8),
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
            Self::DeleteProjectStore,
            Self::DeleteUserStore,
            Self::CopyCommandKey,
            Self::ReviewAccess,
            Self::Revoke,
            Self::Autoload,
            Self::Rescan,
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
            Self::DeleteProjectStore => ("extensions.delete_store.project", "Delete project data…"),
            Self::DeleteUserStore => ("extensions.delete_store.user", "Delete user data…"),
            Self::CopyCommandKey => ("extensions.copy_command_key", "Copy keymap line"),
            Self::ReviewAccess => ("extensions.review_access", "Review access…"),
            Self::Revoke => ("extensions.revoke", "Revoke access"),
            Self::Autoload => ("extensions.autoload", "Autoload on/off"),
            Self::Rescan => ("extensions.rescan", "Rescan plugin folder"),
            Self::AccessRow(_) => ("mouse.extensions_access", "Access row button"),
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
