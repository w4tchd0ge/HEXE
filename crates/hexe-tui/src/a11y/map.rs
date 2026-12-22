//! The window's tree as exported (`docs/arch/semantic-tree.md` §11, §12):
//! pure, transport-free, compiled with or without the `a11y` feature.
//!
//! [`ExportTree::of`] walks a frame's [`Tree`] once and keeps what a screen
//! reader or an agent may see: `HIDDEN` subtrees are left out, roles become
//! the platform-neutral [`ExportRole`] (named after AccessKit's roles),
//! untrusted text is escaped and marked and never stays in a label (§12.1),
//! only actions an agent may be offered are listed (§12.3), and a
//! virtualised list carries its total and each shown row its position. The
//! AT-SPI sink ([`super::molerat_sink`]) and the agents' `ui_snapshot`
//! ([`super::snapshot`]) both read this one shape.

use hexe_core::field::FieldKind;
use hexe_core::tree::{ActionKind, ActionName, AgentExposure, NodeId, NodeState, Role, TreeText};

use crate::tree::{escape_untrusted, Node, Tree};

/// A node's role as exported, named after AccessKit's roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(missing_docs)] // one word each, AccessKit's meaning
pub enum ExportRole {
    Window,
    Region,
    Group,
    Toolbar,
    TabList,
    Tab,
    TabPanel,
    List,
    ListItem,
    ListBox,
    ListBoxOption,
    Table,
    Row,
    Cell,
    ColumnHeader,
    Tree,
    TreeItem,
    DescriptionList,
    Term,
    Definition,
    Heading,
    Paragraph,
    Label,
    Document,
    Code,
    Button,
    CheckBox,
    ComboBox,
    TextInput,
    MultilineTextInput,
    Menu,
    MenuItem,
    Dialog,
    AlertDialog,
    Status,
    Alert,
    Log,
    Splitter,
    Mark,
    Link,
    Article,
}

impl ExportRole {
    /// The exported role of a HEXE role: HEXE's own roles (lens, place,
    /// request view, …) become the nearest standard one.
    pub fn of(role: &Role) -> Self {
        match role {
            Role::Window => Self::Window,
            Role::Region | Role::Lens(_) | Role::Place(_) => Self::Region,
            Role::Toolbar | Role::Bar(_) => Self::Toolbar,
            Role::TabList => Self::TabList,
            Role::Tab => Self::Tab,
            Role::TabPanel => Self::TabPanel,
            Role::List => Self::List,
            Role::ListItem => Self::ListItem,
            Role::ListBox => Self::ListBox,
            Role::ListBoxOption => Self::ListBoxOption,
            Role::Table => Self::Table,
            Role::Row => Self::Row,
            Role::Cell => Self::Cell,
            Role::ColumnHeader => Self::ColumnHeader,
            Role::Tree => Self::Tree,
            Role::TreeItem => Self::TreeItem,
            Role::DescriptionList => Self::DescriptionList,
            Role::Term => Self::Term,
            Role::Definition => Self::Definition,
            Role::Heading => Self::Heading,
            Role::Paragraph => Self::Paragraph,
            Role::Label => Self::Label,
            Role::Document | Role::ResponseView => Self::Document,
            Role::RequestView { editable: true } => Self::MultilineTextInput,
            Role::RequestView { editable: false } => Self::Document,
            Role::Code => Self::Code,
            Role::Button => Self::Button,
            Role::CheckBox => Self::CheckBox,
            Role::ComboBox => Self::ComboBox,
            Role::TextInput | Role::SearchBox => Self::TextInput,
            Role::MultilineTextInput => Self::MultilineTextInput,
            Role::Menu => Self::Menu,
            Role::MenuItem => Self::MenuItem,
            Role::Dialog => Self::Dialog,
            Role::AlertDialog => Self::AlertDialog,
            Role::Status => Self::Status,
            Role::Alert => Self::Alert,
            Role::Log => Self::Log,
            Role::Splitter => Self::Splitter,
            Role::Mark | Role::InsertionPoint => Self::Mark,
            Role::Link | Role::EntityRef(_) => Self::Link,
            Role::Article | Role::Finding(_) => Self::Article,
            Role::Field(kind) => match kind {
                FieldKind::Bool { .. } => Self::CheckBox,
                FieldKind::Choice { .. } => Self::ComboBox,
                _ => Self::TextInput,
            },
            // Split, custom widgets and roles added later.
            _ => Self::Group,
        }
    }

    /// The snapshot word (`button`, `tab_list`).
    pub fn word(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::Region => "region",
            Self::Group => "group",
            Self::Toolbar => "toolbar",
            Self::TabList => "tab_list",
            Self::Tab => "tab",
            Self::TabPanel => "tab_panel",
            Self::List => "list",
            Self::ListItem => "list_item",
            Self::ListBox => "list_box",
            Self::ListBoxOption => "list_box_option",
            Self::Table => "table",
            Self::Row => "row",
            Self::Cell => "cell",
            Self::ColumnHeader => "column_header",
            Self::Tree => "tree",
            Self::TreeItem => "tree_item",
            Self::DescriptionList => "description_list",
            Self::Term => "term",
            Self::Definition => "definition",
            Self::Heading => "heading",
            Self::Paragraph => "paragraph",
            Self::Label => "label",
            Self::Document => "document",
            Self::Code => "code",
            Self::Button => "button",
            Self::CheckBox => "check_box",
            Self::ComboBox => "combo_box",
            Self::TextInput => "text_input",
            Self::MultilineTextInput => "multiline_text_input",
            Self::Menu => "menu",
            Self::MenuItem => "menu_item",
            Self::Dialog => "dialog",
            Self::AlertDialog => "alert_dialog",
            Self::Status => "status",
            Self::Alert => "alert",
            Self::Log => "log",
            Self::Splitter => "splitter",
            Self::Mark => "mark",
            Self::Link => "link",
            Self::Article => "article",
        }
    }
}

/// One action an exported node offers (only those an agent may be offered).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportAction {
    /// The keymap id.
    pub name: ActionName,
    /// Its label (HEXE's own).
    pub label: String,
    /// What Enter or a click does (AT-SPI's default action).
    pub primary: bool,
    /// How an agent may use it (never `Never` here).
    pub agent: AgentExposure,
}

/// One exported node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportNode {
    /// The tree id.
    pub id: NodeId,
    /// Its key's canonical text (unique among its siblings).
    pub key: String,
    /// Its whole key path's canonical text (`root/recast/…`).
    pub path: String,
    /// Its role.
    pub role: ExportRole,
    /// Its name: HEXE's own text only (an untrusted label moves to
    /// `description`).
    pub label: String,
    /// Its value, escaped when untrusted.
    pub value: Option<String>,
    /// Its description, escaped when untrusted.
    pub description: Option<String>,
    /// Some text of the node came from a target or a plugin (§12.1).
    pub untrusted: bool,
    /// Its state (`HIDDEN` never: hidden nodes are not exported).
    pub state: NodeState,
    /// What an agent may run on it.
    pub actions: Vec<ExportAction>,
    /// For a virtualised list: the number of rows in the whole list.
    pub set_size: Option<u64>,
    /// For a row of a virtualised list: its 1-based place in the whole list.
    pub position: Option<u64>,
    /// The graph entity it stands for, as escaped ref text (ST6.4).
    pub entity: Option<String>,
    /// Its children, as indices into [`ExportTree::nodes`].
    pub children: Vec<u32>,
}

/// The exported tree: nodes in preorder, the root first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExportTree {
    /// The nodes; index 0 is the root.
    pub nodes: Vec<ExportNode>,
    /// The deepest focused node, if any.
    pub focus: Option<NodeId>,
}

impl ExportTree {
    /// The export of `tree` (see the module docs). Iterative: a tree is at
    /// most `MAX_DEPTH` deep, but nothing here recurses anyway.
    pub fn of(tree: &Tree) -> Self {
        let mut out = ExportTree::default();
        let Some(root) = tree.root() else {
            return out;
        };
        if root.state.contains(NodeState::HIDDEN) {
            return out;
        }
        let mut focus_depth = None;
        // (node, its exported parent, its position in a counted list)
        let mut stack: Vec<(&Node, Option<u32>, Option<u64>)> = vec![(root, None, None)];
        while let Some((n, parent, position)) = stack.pop() {
            let at = u32::try_from(out.nodes.len()).unwrap_or(u32::MAX);
            if n.state.contains(NodeState::FOCUSED) && focus_depth.is_none_or(|d| n.depth >= d) {
                focus_depth = Some(n.depth);
                out.focus = Some(n.id);
            }
            let mut e = export_node(tree, n);
            e.position = position;
            out.nodes.push(e);
            if let Some(p) = parent.and_then(|p| out.nodes.get_mut(p as usize)) {
                p.children.push(at);
            }
            let kids: Vec<&Node> = tree
                .children(n)
                .iter()
                .filter(|c| !c.state.contains(NodeState::HIDDEN))
                .collect();
            let first = n.count.map(|c| c.first_shown);
            // Reversed so the stack pops them in order; a row's position
            // is its index among the list's shown rows (hidden ones too:
            // `ordinal` counts every child), from the first shown.
            for c in kids.into_iter().rev() {
                let pos = first.map(|f| f.saturating_add(u64::from(c.ordinal)).saturating_add(1));
                stack.push((c, Some(at), pos));
            }
        }
        out
    }

    /// The node at `index`.
    pub fn get(&self, index: u32) -> Option<&ExportNode> {
        self.nodes.get(index as usize)
    }
}

/// `t` as exported: as written for HEXE's own text, escaped (no controls,
/// no hidden or bidi characters) for anyone else's.
fn shown(t: &TreeText) -> String {
    if t.is_untrusted() {
        escape_untrusted(&t.text)
    } else {
        t.text.clone()
    }
}

fn export_node(tree: &Tree, n: &Node) -> ExportNode {
    let mut untrusted = false;
    let mut description = n.description.as_ref().map(|d| {
        untrusted |= d.is_untrusted();
        shown(d)
    });
    let value = n.value.as_ref().map(|v| {
        untrusted |= v.is_untrusted();
        shown(v)
    });
    // §12.1: a label is HEXE's; untrusted text never names a node.
    let label = if n.label.is_untrusted() {
        untrusted = true;
        let moved = shown(&n.label);
        description = Some(match description {
            Some(d) => format!("{moved} — {d}"),
            None => moved,
        });
        String::new()
    } else {
        n.label.text.clone()
    };
    let disabled = n.state.contains(NodeState::DISABLED);
    let actions = n
        .actions
        .iter()
        .filter(|a| !disabled && super::allow::listed(a.agent, a.name.as_str()))
        .map(|a| ExportAction {
            name: a.name.clone(),
            label: a.label.text.clone(),
            primary: a.kind == ActionKind::Primary,
            agent: a.agent,
        })
        .collect();
    ExportNode {
        id: n.id,
        key: n.key.encoded(),
        path: hexe_core::tree::encode_path(&tree.path(n)),
        role: ExportRole::of(&n.role),
        label,
        value,
        description,
        untrusted,
        state: n.state,
        actions,
        set_size: n.count.map(|c| c.total),
        position: None,
        entity: n.entity.as_ref().map(|e| escape_untrusted(&e.to_string())),
        children: Vec::new(),
    }
}
