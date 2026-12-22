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
    /// A find field over its parent's content (a message pane's find
    /// bar): its value is the query, its description the match count.
    SearchBox,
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
    /// A shell bar (the top bar, the left bar): three [`Role::BarSlot`]
    /// children it packs (§8.2, F13).
    Bar(BarEdge),
    /// One of a bar's three areas; its children are the bar's entries in
    /// packed order. Its key is not part of its children's ids (§8.2), so
    /// an entry keeps its id in whichever slot it sits.
    BarSlot(SlotPos),
    /// A form field.
    Field(FieldKind),
    /// A custom widget's node (hex view, diff, editor), by widget name.
    Custom {
        /// The widget.
        widget: Cow<'static, str>,
    },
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
            Self::SearchBox => "SearchBox",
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
            Self::Bar(_) => "Bar",
            Self::BarSlot(_) => "BarSlot",
            Self::Field(_) => "Field",
            Self::Custom { .. } => "Custom",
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
            Self::Bar(e) => e.name().into(),
            Self::BarSlot(p) => p.word().into(),
            _ => return None,
        })
    }
}

/// Which shell bar a [`Role::Bar`] node is (§8.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarEdge {
    /// The one-row bar above everything (`#stats`).
    Top,
    /// The column on the left (`#rail`).
    Left,
}

impl BarEdge {
    /// Its name in `[ui.bars]` and snapshots: `top`, `left`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Left => "left",
        }
    }
}

/// One of a bar's three areas along its axis: start is left (top bar) or
/// top (left bar), end is right or bottom (§8.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotPos {
    /// Left / top.
    Start,
    /// Middle.
    Mid,
    /// Right / bottom.
    End,
}

impl SlotPos {
    /// All three, in drawing order.
    pub const ALL: [SlotPos; 3] = [SlotPos::Start, SlotPos::Mid, SlotPos::End];

    /// The axis-free word: `start`, `mid`, `end`.
    pub fn word(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Mid => "mid",
            Self::End => "end",
        }
    }

    /// The slot's name on `edge`, its node key and config word: `left`,
    /// `mid`, `right` on the top bar; `top`, `mid`, `bottom` on the left.
    pub fn name(self, edge: BarEdge) -> &'static str {
        match (edge, self) {
            (BarEdge::Top, Self::Start) => "left",
            (BarEdge::Top, Self::End) => "right",
            (BarEdge::Left, Self::Start) => "top",
            (BarEdge::Left, Self::End) => "bottom",
            (_, Self::Mid) => "mid",
        }
    }

    /// The slot `edge` calls `word` (the inverse of [`Self::name`]).
    pub fn parse(edge: BarEdge, word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.name(edge) == word)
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

/// An optional `EntityRef` as its ref text in serde (`NodeSpec::entity`).
pub(super) mod entity_text_opt {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::graph::view::EntityRef;

    pub fn serialize<S: Serializer>(e: &Option<EntityRef>, s: S) -> Result<S::Ok, S::Error> {
        match e {
            Some(e) => s.collect_str(e),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<EntityRef>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|t| t.parse().map_err(serde::de::Error::custom))
            .transpose()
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
