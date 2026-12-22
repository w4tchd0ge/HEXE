//! Oracle actions (K5/K6): copying and inserting payloads, the two
//! views, filters and notes. They live in
//! [`Action::Oast`](crate::action::Action) so the palette lists each one
//! with its live binding (`oracle.md` §10).

use hexe_core::oast::InteractionKind;

use super::render::Col;

/// Something the user can do with Oracle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OastCmd {
    /// Make a new payload and copy it (`Alt+C`, global).
    CopyPayload,
    /// Make a new payload and copy it as an `http://` URL (palette).
    CopyPayloadUrl,
    /// Make a new payload with custom data (`n` in Payloads; opens a field).
    CopyPayloadCustom,
    /// Insert a new payload at the editor caret (`Alt+C` in `[editor]`).
    InsertPayload,
    /// Insert a new payload as an `http://` URL (palette).
    InsertPayloadUrl,
    /// Go to the Oracle tool (`Alt+Shift+C`).
    Show,
    /// Show the interaction's response (`Alt+→`).
    ViewNext,
    /// Show the interaction's request (`Alt+←`).
    ViewPrev,
    /// Show the Payloads view (`P`).
    ShowPayloads,
    /// Back to the Interactions view (`Esc` in Payloads).
    ShowInteractions,
    /// Filter the interactions by the selected payload (`p` toggles it in
    /// Interactions, `Enter` in Payloads).
    FilterPayload,
    /// Clear every Oracle filter (`x`).
    FilterClear,
    /// Toggle one interaction kind (chips, palette).
    FilterKind(InteractionKind),
    /// Select the newest interaction and follow new ones (badge, palette).
    SelectNewest,
    /// Edit the selected payload's note (`c` in Payloads).
    PayloadNote,
    /// Sort the interactions table by this column; again on the same column
    /// reverses (a header click; roles-tables — click and palette only, no
    /// chord).
    SortBy(Col),
    /// The read-only editor fall-through of `InsertPayload`: copy a new
    /// payload and say so (not bindable).
    CopyInstead,
}

impl OastCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<OastCmd> {
        let mut v = vec![
            Self::CopyPayload,
            Self::CopyPayloadUrl,
            Self::CopyPayloadCustom,
            Self::InsertPayload,
            Self::InsertPayloadUrl,
            Self::Show,
            Self::ShowPayloads,
            Self::ShowInteractions,
            Self::FilterPayload,
            Self::FilterKind(InteractionKind::Dns),
            Self::FilterKind(InteractionKind::Http),
            Self::FilterKind(InteractionKind::Smtp),
            Self::FilterClear,
            Self::SelectNewest,
            Self::ViewNext,
            Self::ViewPrev,
            Self::PayloadNote,
        ];
        v.extend(Col::SORTABLE.iter().map(|c| Self::SortBy(*c)));
        v
    }

    /// True for the commands that act in the Oracle tool itself (the
    /// app goes there first when one runs from elsewhere).
    pub fn shows_tool(self) -> bool {
        !matches!(
            self,
            Self::CopyPayload
                | Self::CopyPayloadUrl
                | Self::InsertPayload
                | Self::InsertPayloadUrl
                | Self::CopyInstead
        )
    }

    /// Keymap id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::CopyPayload => ("oast.copy_payload", "Copy new Oracle payload"),
            Self::CopyPayloadUrl => ("oast.copy_payload_url", "Copy new Oracle payload as URL"),
            Self::CopyPayloadCustom => (
                "oast.copy_payload_custom",
                "Copy new payload with custom data",
            ),
            Self::InsertPayload => ("oast.insert_payload", "Insert Oracle payload"),
            Self::InsertPayloadUrl => ("oast.insert_payload_url", "Insert Oracle payload as URL"),
            Self::Show => ("oast.show", "Go to Oracle"),
            Self::ViewNext => ("oast.view_next", "Show interaction response"),
            Self::ViewPrev => ("oast.view_prev", "Show interaction request"),
            Self::ShowPayloads => ("oast.show_payloads", "Show Oracle payloads"),
            Self::ShowInteractions => ("oast.show_interactions", "Show Oracle interactions"),
            Self::FilterPayload => ("oast.filter.payload", "Show interactions for this payload"),
            Self::FilterClear => ("oast.filter.clear", "Clear Oracle filters"),
            Self::FilterKind(InteractionKind::Dns) => {
                ("oast.filter.dns", "Toggle Oracle filter: DNS")
            }
            Self::FilterKind(InteractionKind::Http) => {
                ("oast.filter.http", "Toggle Oracle filter: HTTP")
            }
            Self::FilterKind(InteractionKind::Smtp) => {
                ("oast.filter.smtp", "Toggle Oracle filter: SMTP")
            }
            Self::SelectNewest => ("oast.select_newest", "Select newest interaction"),
            Self::PayloadNote => ("oast.payload_note", "Edit payload note"),
            Self::SortBy(c) => match c {
                Col::Seq => ("oast.sort.seq", "Sort interactions by #"),
                Col::Utc => ("oast.sort.utc", "Sort interactions by UTC"),
                Col::Type => ("oast.sort.type", "Sort interactions by Type"),
                Col::Payload => ("oast.sort.payload", "Sort interactions by Payload"),
                Col::Custom => ("oast.sort.custom", "Sort interactions by Custom data"),
                Col::Ip => ("oast.sort.ip", "Sort interactions by Client IP"),
                Col::Detail => ("oast.sort.detail", "Sort interactions by Detail"),
                Col::Note => ("oast.sort.note", "Sort interactions by Note"),
            },
            Self::CopyInstead => ("oast.copy_instead", "Copy new Oracle payload"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = OastCmd::all();
        let ids: HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(all.iter().all(|c| c.meta().0.starts_with("oast.")));
        assert!(!all.contains(&OastCmd::CopyInstead), "not bindable");
    }
}
