//! Cast Settings commands (Q2/Q4, `docs/ux/recast.md` §C–§D): the pane
//! under Recast's response with the selection, request, response and
//! options views. They live in
//! [`Action::CastSettings`](crate::action::Action) so the palette and help
//! list each with its live binding. Default chords are provisional
//! (`docs/ux/keybindings.md` §3.11).

/// Something the user can do with the Cast Settings pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CastSettingsCmd {
    /// Open or close the pane (`[ Cast Settings ]` in Recast's action bar).
    Toggle,
    /// Show the `selection` view (pins it until the pane closes).
    ViewSelection,
    /// Show the `request` view.
    ViewRequest,
    /// Show the `response` view.
    ViewResponse,
    /// Show the `options` view (HTTP version, follow redirects).
    ViewOptions,
    /// The next view on the rule.
    ViewNext,
    /// The previous view on the rule.
    ViewPrev,
    /// Move to the next row.
    RowNext,
    /// Move to the previous row.
    RowPrev,
    /// Run the row under the cursor (edit its value, pick a layer, flip an
    /// option).
    Activate,
    /// Edit the value of the row under the cursor in its row (P-DE-13).
    EditValue,
    /// Edit the marked layer's decoded value; Apply encodes it back.
    EditDecoded,
    /// Transform the selection through a chain of operations.
    Transmute,
    /// Copy the marked layer's decoded value.
    CopyDecoded,
    /// Back to the message pane focus came from.
    Back,
    /// Apply the open Edit decoded / Transmute dialog.
    Apply,
    /// Flip the request's HTTP version (HTTP/1.1 ⇄ HTTP/2).
    HttpVersion,
    /// Turn following redirects on or off for this request.
    FollowRedirects,
    /// Run row `n` of the shown view (a click; mouse only).
    Row(usize),
    /// Use HTTP/2 (`true`) or HTTP/1.1 (a click on the option; mouse only).
    SetHttp2(bool),
    /// Follow redirects on or off (a click on the option; mouse only).
    SetFollow(bool),
    /// Add catalog operation `n` to the Transmute chain (mouse only).
    PickOp(usize),
    /// Remove step `n` of the Transmute chain (mouse only).
    DropStep(usize),
}

impl CastSettingsCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<CastSettingsCmd> {
        vec![
            Self::Toggle,
            Self::ViewSelection,
            Self::ViewRequest,
            Self::ViewResponse,
            Self::ViewOptions,
            Self::ViewNext,
            Self::ViewPrev,
            Self::RowNext,
            Self::RowPrev,
            Self::Activate,
            Self::EditValue,
            Self::EditDecoded,
            Self::Transmute,
            Self::CopyDecoded,
            Self::Back,
            Self::Apply,
            Self::HttpVersion,
            Self::FollowRedirects,
        ]
    }

    /// Keymap id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::Toggle => ("cast_settings.toggle", "Toggle Cast Settings"),
            Self::ViewSelection => (
                "cast_settings.view_selection",
                "Cast Settings: selection view",
            ),
            Self::ViewRequest => ("cast_settings.view_request", "Cast Settings: request view"),
            Self::ViewResponse => (
                "cast_settings.view_response",
                "Cast Settings: response view",
            ),
            Self::ViewOptions => ("cast_settings.view_options", "Cast Settings: options view"),
            Self::ViewNext => ("cast_settings.view_next", "Cast Settings: next view"),
            Self::ViewPrev => ("cast_settings.view_prev", "Cast Settings: previous view"),
            Self::RowNext => ("cast_settings.row_next", "Cast Settings: next row"),
            Self::RowPrev => ("cast_settings.row_prev", "Cast Settings: previous row"),
            Self::Activate => ("cast_settings.activate", "Cast Settings: run row"),
            Self::EditValue => (
                "cast_settings.edit_value",
                "Cast Settings: edit the row's value",
            ),
            Self::EditDecoded => ("cast_settings.edit_decoded", "Edit decoded value"),
            Self::Transmute => ("cast_settings.transmute", "Transmute selection"),
            Self::CopyDecoded => ("cast_settings.copy_decoded", "Copy decoded value"),
            Self::Back => ("cast_settings.back", "Cast Settings: back to the message"),
            Self::Apply => ("cast_settings.apply", "Apply the edit"),
            Self::HttpVersion => (
                "cast_settings.http_version",
                "Switch HTTP version (this request)",
            ),
            Self::FollowRedirects => (
                "cast_settings.follow_redirects",
                "Follow redirects on or off (this request)",
            ),
            Self::Row(_) => ("mouse.cast_settings_row", "Cast Settings row"),
            Self::SetHttp2(_) => ("mouse.cast_settings_http", "Choose HTTP version"),
            Self::SetFollow(_) => ("mouse.cast_settings_follow", "Choose follow redirects"),
            Self::PickOp(_) => ("mouse.transmute_pick", "Add operation"),
            Self::DropStep(_) => ("mouse.transmute_drop", "Remove step"),
        }
    }

    /// True for the runtime (mouse-only) commands: their id is `mouse.*`.
    pub fn is_mouse(self) -> bool {
        matches!(
            self,
            Self::Row(_)
                | Self::SetHttp2(_)
                | Self::SetFollow(_)
                | Self::PickOp(_)
                | Self::DropStep(_)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = CastSettingsCmd::all();
        let ids: HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(all.iter().all(|c| c.meta().0.starts_with("cast_settings.")));
        assert!(all.iter().all(|c| !c.is_mouse()));
        assert!(CastSettingsCmd::Row(3).is_mouse());
    }
}
