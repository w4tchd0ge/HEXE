//! Replay-as actions (BK 1.1, `docs/ux/replay-as.md` §8). Only
//! `replay.as` and `replay.send` have a default key.

/// Something the user can do with Replay as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReplayCmd {
    /// Show the selected request with one row per identity.
    As,
    /// Make an identity from the selected request.
    IdentityFrom,
    /// Go to the view.
    Show,
    /// Send the ticked rows (asks first).
    Send,
    /// Send no more.
    Stop,
    /// Tick or untick the row.
    Toggle,
    /// Show or mask the credentials.
    Reveal,
    /// Open the row's exchange in Recast.
    Open,
    /// Mark the row to compare with.
    Mark,
    /// Compare the row with the marked one, or with the original.
    Compare,
    /// Make an identity from the request shown.
    New,
    /// Delete the row's identity.
    Delete,
    /// The form's field `n` (a click).
    FormField(u16),
    /// The form's Save button.
    FormSave,
}

impl ReplayCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<Self> {
        vec![
            Self::As,
            Self::IdentityFrom,
            Self::Show,
            Self::Send,
            Self::Stop,
            Self::Toggle,
            Self::Reveal,
            Self::Open,
            Self::Mark,
            Self::Compare,
            Self::New,
            Self::Delete,
        ]
    }

    /// Keymap id and title.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::As => ("replay.as", "Replay as…"),
            Self::IdentityFrom => ("replay.identity_from", "New identity from this request…"),
            Self::Show => ("replay.show", "Go to Replay as"),
            Self::Send => ("replay.send", "Replay as: send the ticked identities…"),
            Self::Stop => ("replay.stop", "Replay as: stop sending"),
            Self::Toggle => ("replay.toggle", "Replay as: tick or untick the identity"),
            Self::Reveal => ("replay.reveal", "Replay as: show or mask credentials"),
            Self::Open => ("replay.open", "Replay as: open the answer in Recast"),
            Self::Mark => ("replay.mark", "Replay as: mark the row to compare"),
            Self::Compare => ("replay.compare", "Replay as: compare in Scry"),
            Self::New => ("replay.identity_new", "Replay as: new identity…"),
            Self::Delete => ("replay.identity_delete", "Replay as: delete the identity…"),
            Self::FormField(_) => ("mouse.replay_field", "Identity form field"),
            Self::FormSave => ("mouse.replay_save", "Save the identity"),
        }
    }

    /// Only a click makes it.
    pub fn is_mouse(self) -> bool {
        matches!(self, Self::FormField(_) | Self::FormSave)
    }

    /// It works on the request selected in another view.
    pub fn is_from_elsewhere(self) -> bool {
        matches!(self, Self::As | Self::IdentityFrom)
    }
}
