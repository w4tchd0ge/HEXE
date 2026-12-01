//! Recast group commands (Q3, `docs/ux/recast.md` §B): cast the group,
//! the `[ Group… ]` dialog, the chip's mode menu. They live in
//! [`Action::RecastGroup`](crate::action::Action) so the palette and help
//! list each with its live binding. Default chords are provisional
//! (`docs/ux/keybindings.md` §3.11).

use hexe_core::recast::GroupMode;

/// A press inside the `[ Group… ]` dialog (mouse only; keys reach the
/// dialog as the usual navigation actions).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DialogPress {
    /// Focus field `n` of the dialog (a click on its row).
    Field(usize),
    /// Select member row `n` (state 2) or group choice `n` (state 1).
    Row(usize),
    /// A button: run it.
    Button(DialogButton),
    /// Remove capture `n` of the selected member.
    DropCapture(usize),
    /// Nothing: the second press of a double click on the bar's cast spot
    /// (`[ Cast ]`/`[ Cancel ]`, `[ Cast group ]`), which turns into the
    /// other button under the pointer on the first press (QA-1843).
    Swallow,
}

/// The dialog's buttons and toggles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DialogButton {
    /// `[ Add ]` / `[ Move and add ]` (state 1).
    Add,
    /// `[ Done ]` (state 2): apply the edits.
    Done,
    /// `[ Remove this item ]`.
    RemoveItem,
    /// `[ Delete group ]` (asks first).
    DeleteGroup,
    /// `[ Cancel ]`: discard the dialog's edits.
    Cancel,
    /// `[ + Capture ]`: the capture form.
    AddCapture,
    /// The capture form's `[ Add capture ]`.
    SaveCapture,
    /// The capture form's `[ Cancel ]`.
    CancelCapture,
    /// Next mode (the Mode field).
    CycleMode,
    /// Shared cookies on/off.
    ToggleCookies,
    /// The selected item's own use of the cookie jar on/off.
    ToggleItemCookies,
    /// Next `Where` (the capture form).
    CycleWhere,
}

/// Something the user can do with Recast groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GroupCmd {
    /// `[ Cast group ]`: cast the shown item's group with its mode.
    Cast,
    /// `[ Group… ]`: the dialog (add to a group, or edit the shown item's).
    Dialog,
    /// The chip's menu: the four modes, Rename group…, Group….
    ModeMenu,
    /// Rename the shown item's group (the dialog with Name focused).
    Rename,
    /// Delete the shown item's group (asks; its items stay open).
    Delete,
    /// Group the marked bench items (Mark rows' `Act on N marked`).
    GroupMarked,
    /// Collapse or expand the shown item's group on the bench (`▼`/`▶`;
    /// this session only).
    Collapse,
    /// Take the shown item out of its group (it stays open).
    RemoveItem,
    /// In the dialog: move the selected item up.
    MemberUp,
    /// In the dialog: move the selected item down.
    MemberDown,
    /// In the dialog: remove the selected item from the working copy.
    MemberRemove,
    /// Set the shown item's group's mode (a menu row; mouse only).
    Mode(GroupMode),
    /// A press in the dialog (mouse only).
    Press(DialogPress),
}

impl GroupCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<GroupCmd> {
        vec![
            Self::Cast,
            Self::Dialog,
            Self::ModeMenu,
            Self::Rename,
            Self::Delete,
            Self::GroupMarked,
            Self::Collapse,
            Self::RemoveItem,
            Self::MemberUp,
            Self::MemberDown,
            Self::MemberRemove,
        ]
    }

    /// Keymap id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::Cast => ("recast.cast_group", "Cast group"),
            Self::Dialog => ("recast.group_dialog", "Group…"),
            Self::ModeMenu => ("recast.group_mode_menu", "Group send mode…"),
            Self::Rename => ("recast.group_rename", "Rename group…"),
            Self::Delete => ("recast.group_delete", "Delete group…"),
            Self::GroupMarked => ("recast.group_marked", "Group marked items…"),
            Self::Collapse => ("recast.group_collapse", "Collapse or expand group"),
            Self::RemoveItem => ("recast.group_remove_item", "Remove from group"),
            Self::MemberUp => ("recast.group_member_up", "Move item up in group"),
            Self::MemberDown => ("recast.group_member_down", "Move item down in group"),
            Self::MemberRemove => ("recast.group_member_remove", "Remove item (group dialog)"),
            Self::Mode(_) => ("mouse.recast_group_mode", "Set group send mode"),
            Self::Press(_) => ("mouse.recast_group_dialog", "Group dialog"),
        }
    }

    /// True for the runtime (mouse / menu-row) commands: their id is
    /// `mouse.*`.
    pub fn is_mouse(self) -> bool {
        matches!(self, Self::Mode(_) | Self::Press(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = GroupCmd::all();
        let ids: HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(all.iter().all(|c| c.meta().0.starts_with("recast.")));
        assert!(all.iter().all(|c| !c.is_mouse()));
        assert!(GroupCmd::Mode(GroupMode::AtOnce).is_mouse());
    }
}
