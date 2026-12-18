//! Node roles (`docs/arch/semantic-tree.md` §5).
//!
//! Generic roles carry AccessKit's names; HEXE roles carry meaning
//! AccessKit has no word for (the adapter maps each to one AccessKit role
//! plus a role description, WP-T4). A lens and a place are named by text
//! here (`traffic`, `recast`): their enums live in the TUI, which core must
//! not know.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::field::FieldKind;
use crate::findings::FindingId;
use crate::graph::view::EntityRef;

/// What a node is.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The application window.
    Window,
    /// A landmark region.
    Region,
    /// A plain group.
    Group,
    /// A bar of buttons.
    Toolbar,
    /// A strip of tabs.
    TabList,
    /// One tab.
    Tab,
    /// A tab's content.
    TabPanel,
    /// A list.
    List,
    /// A list item.
    ListItem,
    /// A list to pick from.
    ListBox,
    /// One pick.
    ListBoxOption,
    /// A table.
    Table,
    /// A table row.
    Row,
    /// A table cell.
    Cell,
    /// A column header.
    ColumnHeader,
    /// A tree.
    Tree,
    /// A tree item.
    TreeItem,
    /// Term / definition pairs.
    DescriptionList,
    /// A term.
    Term,
    /// A definition.
    Definition,
    /// A heading.
    Heading,
    /// A paragraph.
    Paragraph,
    /// A label.
    Label,
    /// A read-only document.
    Document,
    /// Code.
    Code,
    /// A button.
    Button,
    /// A check box.
    CheckBox,
    /// A combo box.
    ComboBox,
    /// A one-line text input.
    TextInput,
    /// A multi-line text input.
    MultilineTextInput,
    /// A menu.
    Menu,
    /// A menu item.
    MenuItem,
    /// A dialog.
    Dialog,
    /// An alert dialog.
    AlertDialog,
    /// A status line.
    Status,
    /// An alert (toast).
    Alert,
    /// A log.
    Log,
    /// A split's divider.
    Splitter,
    /// A marked range.
    Mark,
    /// A link.
    Link,
    /// An article (a card).
    Article,
    /// A reference to a graph entity; pivots for free (§6).
    #[serde(with = "entity_text")]
    EntityRef(EntityRef),
    /// An HTTP request; raw bytes authoritative.
    RequestView {
        /// Whether it can be edited.
        editable: bool,
    },
    /// An HTTP response.
    ResponseView,
    /// A byte range + encoding in a message.
    InsertionPoint,
    /// A finding row or card.
    Finding(FindingId),
    /// One lens of the shell, by name (`traffic`).
    Lens(Cow<'static, str>),
    /// A tool with no lens, opened with `Go to …` (`recast`).
    Place(Cow<'static, str>),
    /// A resizable split; its divider is a child `Splitter`.
    Split,
    /// The lens shell's top bar.
    StatsBar,
    /// A form field.
    Field(FieldKind),
    /// A custom widget's node (hex view, diff, editor), by widget name.
    Custom {
        /// The widget.
        widget: Cow<'static, str>,
    },
    /// A legacy view not yet described (§14).
    Opaque,
}

impl Role {
    /// The role's name (`Button`, `EntityRef`), as in snapshots.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Window => "Window",
            Self::Region => "Region",
            Self::Group => "Group",
            Self::Toolbar => "Toolbar",
            Self::TabList => "TabList",
            Self::Tab => "Tab",
            Self::TabPanel => "TabPanel",
            Self::List => "List",
            Self::ListItem => "ListItem",
            Self::ListBox => "ListBox",
            Self::ListBoxOption => "ListBoxOption",
            Self::Table => "Table",
            Self::Row => "Row",
            Self::Cell => "Cell",
            Self::ColumnHeader => "ColumnHeader",
            Self::Tree => "Tree",
            Self::TreeItem => "TreeItem",
            Self::DescriptionList => "DescriptionList",
            Self::Term => "Term",
            Self::Definition => "Definition",
            Self::Heading => "Heading",
            Self::Paragraph => "Paragraph",
            Self::Label => "Label",
            Self::Document => "Document",
            Self::Code => "Code",
            Self::Button => "Button",
            Self::CheckBox => "CheckBox",
            Self::ComboBox => "ComboBox",
            Self::TextInput => "TextInput",
            Self::MultilineTextInput => "MultilineTextInput",
            Self::Menu => "Menu",
            Self::MenuItem => "MenuItem",
            Self::Dialog => "Dialog",
            Self::AlertDialog => "AlertDialog",
            Self::Status => "Status",
            Self::Alert => "Alert",
            Self::Log => "Log",
            Self::Splitter => "Splitter",
            Self::Mark => "Mark",
            Self::Link => "Link",
            Self::Article => "Article",
            Self::EntityRef(_) => "EntityRef",
            Self::RequestView { .. } => "RequestView",
            Self::ResponseView => "ResponseView",
            Self::InsertionPoint => "InsertionPoint",
            Self::Finding(_) => "Finding",
            Self::Lens(_) => "Lens",
            Self::Place(_) => "Place",
            Self::Split => "Split",
            Self::StatsBar => "StatsBar",
            Self::Field(_) => "Field",
            Self::Custom { .. } => "Custom",
            Self::Opaque => "Opaque",
        }
    }

    /// The role's payload as text, for snapshots: the entity ref, the lens
    /// or place name, the field kind, the widget, `editable`. An entity ref
    /// can hold target text (a host name); callers escape it.
    pub fn detail(&self) -> Option<String> {
        Some(match self {
            Self::EntityRef(e) => e.to_string(),
            Self::RequestView { editable: true } => "editable".into(),
            Self::Finding(id) => id.to_string(),
            Self::Lens(n) | Self::Place(n) | Self::Custom { widget: n } => n.to_string(),
            Self::Field(k) => field_word(k).into(),
            _ => return None,
        })
    }
}

fn field_word(k: &FieldKind) -> &'static str {
    match k {
        FieldKind::Text { .. } => "text",
        FieldKind::Bool { .. } => "bool",
        FieldKind::Choice { .. } => "choice",
        FieldKind::Int { .. } => "int",
        FieldKind::Float { .. } => "float",
        FieldKind::Path { .. } => "path",
        FieldKind::List { .. } => "list",
        FieldKind::Map { .. } => "map",
        FieldKind::Bytes { .. } => "bytes",
        FieldKind::Toggle { .. } => "toggle",
    }
}

/// `EntityRef` as its ref text (`host:app.example.test`) in serde.
mod entity_text {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::graph::view::EntityRef;

    pub fn serialize<S: Serializer>(e: &EntityRef, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(e)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<EntityRef, D::Error> {
        let text = String::deserialize(d)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_round_trip_through_serde() {
        let host: EntityRef = "host:app.example.test"
            .parse()
            .unwrap_or_else(|_| unreachable!("valid ref"));
        for role in [
            Role::Button,
            Role::EntityRef(host),
            Role::RequestView { editable: true },
            Role::Place("recast".into()),
            Role::Custom {
                widget: "hex".into(),
            },
        ] {
            let json = serde_json::to_string(&role).unwrap_or_default();
            assert_eq!(
                serde_json::from_str::<Role>(&json).ok(),
                Some(role),
                "{json}"
            );
        }
    }

    #[test]
    fn names_and_details() {
        assert_eq!(Role::Place("recast".into()).name(), "Place");
        assert_eq!(
            Role::Place("recast".into()).detail().as_deref(),
            Some("recast")
        );
        assert_eq!(Role::RequestView { editable: false }.detail(), None);
        assert_eq!(Role::Window.detail(), None);
    }
}
