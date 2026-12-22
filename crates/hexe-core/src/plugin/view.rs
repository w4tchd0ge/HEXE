//! Plugin views: a tab a plugin declares as data and hexe draws
//! (`docs/arch/tabs-and-views.md` section 6.5).
//!
//! A plugin implements [`ViewProvider`] and registers it with
//! [`Registrar::view`](super::Registrar::view). It never draws: it names its
//! views ([`ViewSpec`]: an id, a title, one to four panes and how they are
//! split) and answers with a [`ViewModel`] (the panes' content as
//! [`PaneModel`]s of [`StyledLine`]s whose spans carry a semantic
//! [`StyleRole`], never a colour). The front end turns the roles into its
//! theme's colours and passes every string through its escape model.
//!
//! Everything a plugin hands over is untrusted. [`ViewSpec::clamp`] and
//! [`ViewModel::clamp`] cut both to the limits below (on `char`
//! boundaries, never panicking) before they leave the engine, and a pane
//! that lost content says so in its [`Truncation`].
//!
//! | Limit | Value |
//! |---|---|
//! | views per plugin | [`MAX_VIEWS_PER_PLUGIN`] |
//! | plugin views in all | [`MAX_PLUGIN_VIEWS`] |
//! | panes per view | [`MAX_PANES`] |
//! | rows per pane | [`MAX_ROWS`] |
//! | table columns | [`MAX_COLUMNS`] |
//! | bytes per cell | [`MAX_CELL_BYTES`] |
//! | bytes of text per pane | [`MAX_TEXT_BYTES`] |
//! | actions per view | [`MAX_ACTIONS`] |
//! | actions per row (`Rows`) | [`MAX_ROW_ACTIONS`] |
//! | row key, entity ref (`Rows`) | [`MAX_ROW_KEY`], [`MAX_ENTITY_BYTES`] bytes |
//! | effects per response | [`MAX_EFFECTS`] |
//! | characters of a notice | [`MAX_NOTIFY_CHARS`] |
//! | bytes of a request for Recast | [`MAX_RECAST_BYTES`] |
//!
//! A view is interactive (TV4): what the user does in it arrives as a
//! [`ViewEvent`] at [`ViewProvider::on_view_event`], and the answer is a
//! [`ViewResponse`]: the view's new model, if it changed, and up to
//! [`MAX_EFFECTS`] [`ViewEffect`]s, things hexe does for the plugin (open
//! a preloaded Recast tab, open an exchange, record a finding, show a
//! notice). Effects exist **only** in the answer to an event the user made
//! on purpose ([`ViewEvent::allows_effects`]): a model a plugin pushes on
//! its own carries none, and the answers to [`ViewEvent::Opened`],
//! [`ViewEvent::Closed`] and [`ViewEvent::Select`] have theirs removed
//! ([`ViewResponse::clamp_for`]).
//!
//! Plugin API 1.9 (ST6.3, `docs/arch/plugin-view-kit-v2.md`) adds the
//! [`PaneModel::Rows`] pane ([`RowsPane`], [`rows`]): rows with the
//! plugin's own key, the entity each stands for and the actions each
//! offers, and the row events [`ViewEvent::RowSelect`],
//! [`ViewEvent::RowActivate`] and [`ViewEvent::RowInvoke`], sent only about
//! a `Rows` pane. A v1 pane keeps its index events.

pub mod rows;

use std::fmt;

use crate::history::HistoryId;

use super::surface::PluginFinding;

pub use rows::{
    parse_entity, valid_row_key, RowDecl, RowRejects, RowsPane, MAX_ENTITY_BYTES, MAX_ROW_ACTIONS,
    MAX_ROW_KEY,
};

/// Version of the view boundary (the types in this module). Bumped only
/// when they change shape.
pub const VIEW_API_VERSION: u32 = 1;

/// Most views one plugin may register.
pub const MAX_VIEWS_PER_PLUGIN: usize = 8;
/// Most plugin views registered at once, over all plugins.
pub const MAX_PLUGIN_VIEWS: usize = 32;
/// Most panes in a view.
pub const MAX_PANES: usize = 4;
/// Most rows (list rows, table rows, key/value pairs) in a pane.
pub const MAX_ROWS: usize = 5000;
/// Most columns in a table.
pub const MAX_COLUMNS: usize = 16;
/// Most bytes of text in one cell (a list row, a table cell, a label, a
/// value, a header, the status line).
pub const MAX_CELL_BYTES: usize = 512;
/// Most bytes of text in a text pane (each line counts one more, for its
/// line break).
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
/// Most actions a view declares.
pub const MAX_ACTIONS: usize = 32;
/// Most spans in one line.
pub const MAX_SPANS: usize = 32;
/// Longest view id, in bytes.
pub const MAX_VIEW_ID: usize = 32;
/// Longest plugin id that may own a view, in bytes.
pub const MAX_PLUGIN_ID: usize = 64;
/// Longest view title, in characters (more is cut).
pub const MAX_TITLE_CHARS: usize = 32;
/// Longest pane title, in characters (more is cut).
pub const MAX_PANE_TITLE_CHARS: usize = 24;
/// Longest action label, in characters (more is cut).
pub const MAX_LABEL_CHARS: usize = 64;
/// Longest lens name in a [`LensName`], in bytes.
pub const MAX_LENS_NAME: usize = 16;
/// Most effects in one [`ViewResponse`] (the rest are dropped).
pub const MAX_EFFECTS: usize = 8;
/// Longest [`ViewEffect::Notify`] text, in characters (more is cut).
pub const MAX_NOTIFY_CHARS: usize = 120;
/// Longest action id, in bytes.
pub const MAX_ACTION_ID: usize = 32;
/// Longest suggested key in a [`KeyHint`], in bytes (more is cut).
pub const MAX_KEY_BYTES: usize = 32;
/// Largest request a [`ViewEffect::SendToRecast`] may carry, in bytes (a
/// larger one is dropped: half a request is not a request).
pub const MAX_RECAST_BYTES: usize = 1024 * 1024;
/// Longest host name in a [`RecastRequest`], in bytes.
pub const MAX_HOST_BYTES: usize = 255;
/// Longest finding title in a [`ViewEffect::EmitFinding`], in characters.
pub const MAX_FINDING_TITLE_CHARS: usize = 120;
/// Longest finding detail in a [`ViewEffect::EmitFinding`], in bytes.
pub const MAX_FINDING_DETAIL_BYTES: usize = 16 * 1024;
/// Longest text of a [`ViewEvent::Input`], in bytes.
pub const MAX_INPUT_BYTES: usize = 4096;

/// Why a view is refused at registration. The text is what the Extensions
/// tab shows next to the view (`docs/ux/plugin-views.md` section 8).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ViewError {
    /// The view id is not `[a-z0-9_]{1,32}`.
    #[error("bad id (use a-z, 0-9, _ up to 32)")]
    BadViewId,
    /// The plugin's id is not `[a-z0-9_.-]{1,64}`, so its views cannot be
    /// keyed.
    #[error("bad plugin id (use a-z, 0-9, _ . - up to 64)")]
    BadPluginId,
    /// The plugin already has [`MAX_VIEWS_PER_PLUGIN`] views.
    #[error("too many views (8 per plugin)")]
    TooManyViews,
    /// [`MAX_PLUGIN_VIEWS`] plugin views are registered already.
    #[error("too many plugin tabs (32)")]
    TooManyPluginViews,
    /// The view declares no pane.
    #[error("no panes")]
    NoPanes,
    /// The view declares more than [`MAX_PANES`] panes.
    #[error("more than 4 panes")]
    TooManyPanes,
    /// The plugin already registered a view with this id.
    #[error("duplicate id")]
    Duplicate,
    /// Another plugin's view has the same config key ([`config_key`]).
    #[error("config key taken by {0}")]
    KeyTaken(String),
    /// The lens name is not 1 to 16 ASCII letters.
    #[error("bad lens name (use up to 16 letters)")]
    BadLensName,
    /// A script declared the view in a shape that cannot be read (a field
    /// of the wrong type, a field missing): what is wrong, in a few words.
    #[error("malformed: {0}")]
    Malformed(String),
}

/// A view's id within its plugin: `[a-z0-9_]{1,32}`.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ViewId(String);

impl ViewId {
    /// Checks and wraps `id`.
    pub fn new(id: &str) -> Result<Self, ViewError> {
        if valid_view_id(id) {
            Ok(Self(id.to_owned()))
        } else {
            Err(ViewError::BadViewId)
        }
    }

    /// The id.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ViewId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ViewId({})", self.0)
    }
}

impl fmt::Display for ViewId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// True for a view id: `[a-z0-9_]{1,32}`.
pub fn valid_view_id(id: &str) -> bool {
    (1..=MAX_VIEW_ID).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// True for the id of a plugin that may own a view: `[a-z0-9_.-]{1,64}`
/// (plugin ids are `vendor.name`, so the dot is allowed).
pub fn valid_plugin_id(id: &str) -> bool {
    (1..=MAX_PLUGIN_ID).contains(&id.len())
        && id.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-')
        })
}

/// The bare TOML key of a plugin view's config tables (`[plugin-…]`,
/// `[layout.plugin-…]`): `plugin-<plugin>-<view>` with every `.` of the
/// plugin id written `-`. `None` when either id is not valid. Two
/// different views can share a key (`a.b` and `a-b`), so a registration
/// whose key is taken is refused ([`ViewError::KeyTaken`]).
pub fn config_key(plugin: &str, view: &str) -> Option<String> {
    if !valid_plugin_id(plugin) || !valid_view_id(view) {
        return None;
    }
    Some(format!("plugin-{}-{view}", fold_plugin_id(plugin)))
}

/// A plugin id as it is written in a config key: every `.` as `-`. The one
/// rule for view tables (`[plugin-…]`) and settings tables
/// (`[plugins.…]`, [`plugin_key`](super::settings::plugin_key)).
pub(super) fn fold_plugin_id(plugin: &str) -> String {
    plugin.replace('.', "-")
}

/// The lens a view asks to be listed under (`Traffic`, `Findings`, …): 1
/// to 16 ASCII letters. Whether such a lens exists is the front end's
/// business; an unknown name leaves the view where it is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LensName(String);

impl LensName {
    /// Checks and wraps `name`.
    pub fn new(name: &str) -> Result<Self, ViewError> {
        let ok = (1..=MAX_LENS_NAME).contains(&name.len())
            && name.bytes().all(|b| b.is_ascii_alphabetic());
        if ok {
            Ok(Self(name.to_owned()))
        } else {
            Err(ViewError::BadLensName)
        }
    }

    /// The name as the plugin wrote it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What a pane shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PaneKind {
    /// Selectable one-line rows.
    List,
    /// Rows under a header, in columns.
    Table,
    /// Read-only wrapped text.
    Text,
    /// Label and value pairs.
    KeyValue,
    /// Rows with keys, entities and row actions (API 1.9).
    Rows,
}

/// One pane a view declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneDecl {
    /// The pane's title (a model may replace it).
    pub title: String,
    /// What the pane shows.
    pub kind: PaneKind,
}

impl PaneDecl {
    /// A pane called `title` showing `kind`.
    pub fn new(title: impl Into<String>, kind: PaneKind) -> Self {
        Self {
            title: title.into(),
            kind,
        }
    }
}

/// The direction a view's panes are laid out in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SplitAxis {
    /// Side by side, left to right.
    #[default]
    Cols,
    /// Stacked, top to bottom.
    Rows,
}

/// How a view's panes share its area.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SplitDecl {
    /// The direction.
    pub axis: SplitAxis,
    /// One share per pane (percentages; normalised by the front end). Empty
    /// or of the wrong length: equal shares.
    pub shares: Vec<u16>,
}

impl SplitDecl {
    /// Side by side with these shares.
    pub fn cols(shares: &[u16]) -> Self {
        Self {
            axis: SplitAxis::Cols,
            shares: shares.to_vec(),
        }
    }

    /// Stacked with these shares.
    pub fn rows(shares: &[u16]) -> Self {
        Self {
            axis: SplitAxis::Rows,
            shares: shares.to_vec(),
        }
    }
}

/// An action's id within its view: `[a-z0-9_]{1,32}`
/// ([`valid_action_id`]). The field is open so a model can be built
/// freely; [`ViewModel::clamp`] drops an action whose id does not fit.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ActionId(pub String);

impl ActionId {
    /// Checks and wraps `id`; `None` when it is not `[a-z0-9_]{1,32}`.
    pub fn new(id: &str) -> Option<Self> {
        valid_action_id(id).then(|| Self(id.to_owned()))
    }

    /// The id.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// True for an action id: `[a-z0-9_]{1,32}` (never a `.`, so an action of
/// a plugin cannot be taken for one of hexe's own, which all have one).
pub fn valid_action_id(id: &str) -> bool {
    (1..=MAX_ACTION_ID).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// A key a plugin suggests for one of its actions. A suggestion only: the
/// front end binds it when nothing of hexe's or the user's has the key,
/// and lists it as lost when something has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyHint {
    /// The chord as text (`r`, `ctrl+e`).
    pub key: String,
    /// The action it would run.
    pub action: ActionId,
}

impl KeyHint {
    /// `key` suggested for `action`.
    pub fn new(key: impl Into<String>, action: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            action: ActionId(action.into()),
        }
    }
}

/// What a plugin declares about one view when it registers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewSpec {
    /// The view's id within the plugin.
    pub id: ViewId,
    /// The tab title. Fixed at registration: a model cannot change it.
    pub title: String,
    /// The panes, in reading order (1 to [`MAX_PANES`]).
    pub panes: Vec<PaneDecl>,
    /// How the panes share the area.
    pub split: SplitDecl,
    /// The lens the view asks to be listed under, if any.
    pub lens_hint: Option<LensName>,
    /// Suggested keys. An action is named by the id its [`ActionDecl`]
    /// carries in the model.
    pub keys: Vec<KeyHint>,
}

impl ViewSpec {
    /// A view `id` titled `title` with `panes`, side by side in equal
    /// shares, under no lens.
    pub fn new(id: ViewId, title: impl Into<String>, panes: Vec<PaneDecl>) -> Self {
        Self {
            id,
            title: title.into(),
            panes,
            split: SplitDecl::default(),
            lens_hint: None,
            keys: Vec::new(),
        }
    }

    /// Checks what cannot be cut to fit: the number of panes.
    pub fn validate(&self) -> Result<(), ViewError> {
        match self.panes.len() {
            0 => Err(ViewError::NoPanes),
            n if n > MAX_PANES => Err(ViewError::TooManyPanes),
            _ => Ok(()),
        }
    }

    /// Cuts what can be cut to fit: the titles (on `char` boundaries), the
    /// suggested keys, and shares that do not match the panes.
    pub fn clamp(&mut self) {
        cut_chars(&mut self.title, MAX_TITLE_CHARS);
        for pane in &mut self.panes {
            cut_chars(&mut pane.title, MAX_PANE_TITLE_CHARS);
        }
        if self.split.shares.len() != self.panes.len() || self.split.shares.contains(&0) {
            self.split.shares.clear();
        }
        self.keys.truncate(MAX_ACTIONS);
        for key in &mut self.keys {
            cut_bytes(&mut key.key, MAX_KEY_BYTES);
            cut_bytes(&mut key.action.0, MAX_ACTION_ID);
        }
        // A suggestion for an action that cannot exist suggests nothing.
        self.keys.retain(|k| valid_action_id(&k.action.0));
    }

    /// `self` suggesting `key` for the action `action`.
    #[must_use]
    pub fn key(mut self, key: impl Into<String>, action: impl Into<String>) -> Self {
        self.keys.push(KeyHint::new(key, action));
        self
    }
}

/// What a span means; the theme picks the colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum StyleRole {
    /// Ordinary text.
    #[default]
    Plain,
    /// Secondary text.
    Muted,
    /// Something to draw the eye to.
    Accent,
    /// A good state.
    Ok,
    /// A state worth attention.
    Warn,
    /// A failure.
    Error,
    /// A heading.
    Heading,
    /// Literal text: code, an identifier, a value.
    Code,
}

/// A run of text with one role.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StyledSpan {
    /// The text (untrusted: the front end escapes it).
    pub text: String,
    /// What it means.
    pub role: StyleRole,
}

impl StyledSpan {
    /// `text` with `role`.
    pub fn new(text: impl Into<String>, role: StyleRole) -> Self {
        Self {
            text: text.into(),
            role,
        }
    }
}

/// One line: spans drawn one after the other.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StyledLine {
    /// The spans, in order.
    pub spans: Vec<StyledSpan>,
}

impl StyledLine {
    /// A line of one plain span.
    pub fn plain(text: impl Into<String>) -> Self {
        Self::role(text, StyleRole::Plain)
    }

    /// A line of one span with `role`.
    pub fn role(text: impl Into<String>, role: StyleRole) -> Self {
        Self {
            spans: vec![StyledSpan::new(text, role)],
        }
    }

    /// `self` followed by `text` with `role`.
    #[must_use]
    pub fn then(mut self, text: impl Into<String>, role: StyleRole) -> Self {
        self.spans.push(StyledSpan::new(text, role));
        self
    }

    /// Bytes of text in the line.
    pub fn len(&self) -> usize {
        self.spans.iter().map(|s| s.text.len()).sum()
    }

    /// True when the line holds no text.
    pub fn is_empty(&self) -> bool {
        self.spans.iter().all(|s| s.text.is_empty())
    }

    /// The line's text without its roles.
    pub fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }

    /// Cuts the line to `max` bytes of text and [`MAX_SPANS`] spans, on a
    /// `char` boundary, and drops the spans without text (they draw
    /// nothing, and a model could otherwise hold millions of them:
    /// QA-2534). True when something was cut.
    fn clamp(&mut self, max: usize) -> bool {
        let mut cut = false;
        if self.spans.len() > MAX_SPANS {
            self.spans.truncate(MAX_SPANS);
            cut = true;
        }
        self.spans.retain(|s| !s.text.is_empty());
        let mut room = max;
        let mut keep = self.spans.len();
        for (i, span) in self.spans.iter_mut().enumerate() {
            if span.text.len() > room {
                cut_bytes(&mut span.text, room);
                cut = true;
                keep = i + 1;
                break;
            }
            room -= span.text.len();
        }
        if keep < self.spans.len() {
            // What follows the cut had text or not; either way it is gone.
            cut |= self.spans.iter().skip(keep).any(|s| !s.text.is_empty());
            self.spans.truncate(keep);
        }
        // The cut may have left the last span without text.
        self.spans.retain(|s| !s.text.is_empty());
        cut
    }
}

/// What a pane lost when its model was clamped. One per pane: the
/// greatest applies (rows before text before columns before cells).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Truncation {
    /// Cells longer than [`MAX_CELL_BYTES`] were cut.
    Cells,
    /// Columns after [`MAX_COLUMNS`] were dropped.
    Columns,
    /// Text after [`MAX_TEXT_BYTES`] was dropped.
    Text,
    /// Rows after [`MAX_ROWS`] were dropped.
    Rows,
}

/// Raises `slot` to `what` if that is the greater loss.
fn note(slot: &mut Option<Truncation>, what: Truncation) {
    if slot.is_none_or(|t| t < what) {
        *slot = Some(what);
    }
}

/// How a table column is aligned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Align {
    /// To the left (the default).
    #[default]
    Left,
    /// To the right (numbers).
    Right,
}

/// One table column.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Column {
    /// The header text.
    pub header: String,
    /// The alignment; `None` is left.
    pub align: Option<Align>,
}

impl Column {
    /// A left-aligned column under `header`.
    pub fn new(header: impl Into<String>) -> Self {
        Self {
            header: header.into(),
            align: None,
        }
    }

    /// `self` aligned to the right.
    #[must_use]
    pub fn right(mut self) -> Self {
        self.align = Some(Align::Right);
        self
    }
}

/// The content of one pane.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PaneModel {
    /// Selectable rows, one line each.
    List {
        /// Replaces the declared pane title.
        title: Option<String>,
        /// The rows.
        rows: Vec<StyledLine>,
        /// What [`ViewModel::clamp`] cut.
        truncated: Option<Truncation>,
    },
    /// Rows in columns under a header.
    Table {
        /// Replaces the declared pane title.
        title: Option<String>,
        /// The columns.
        columns: Vec<Column>,
        /// The rows: one cell per column.
        rows: Vec<Vec<StyledLine>>,
        /// What [`ViewModel::clamp`] cut.
        truncated: Option<Truncation>,
    },
    /// Read-only text, wrapped by the front end.
    Text {
        /// Replaces the declared pane title.
        title: Option<String>,
        /// The lines.
        lines: Vec<StyledLine>,
        /// What [`ViewModel::clamp`] cut.
        truncated: Option<Truncation>,
    },
    /// Label and value pairs.
    KeyValue {
        /// Replaces the declared pane title.
        title: Option<String>,
        /// The pairs.
        pairs: Vec<(String, StyledLine)>,
        /// What [`ViewModel::clamp`] cut.
        truncated: Option<Truncation>,
    },
    /// Rows with identity: a list or a table whose rows carry the
    /// plugin's key, an entity and row actions (API 1.9).
    Rows(RowsPane),
    /// A widget this build does not know (a script named a kind a newer
    /// hexe draws): the front end shows a placeholder.
    Unsupported {
        /// Replaces the declared pane title.
        title: Option<String>,
        /// The kind the plugin asked for.
        kind: String,
    },
}

impl PaneModel {
    /// A list of `rows`.
    pub fn list(rows: Vec<StyledLine>) -> Self {
        PaneModel::List {
            title: None,
            rows,
            truncated: None,
        }
    }

    /// A table of `rows` under `columns`.
    pub fn table(columns: Vec<Column>, rows: Vec<Vec<StyledLine>>) -> Self {
        PaneModel::Table {
            title: None,
            columns,
            rows,
            truncated: None,
        }
    }

    /// Text of `lines`.
    pub fn text(lines: Vec<StyledLine>) -> Self {
        PaneModel::Text {
            title: None,
            lines,
            truncated: None,
        }
    }

    /// Key/value `pairs`.
    pub fn key_value(pairs: Vec<(String, StyledLine)>) -> Self {
        PaneModel::KeyValue {
            title: None,
            pairs,
            truncated: None,
        }
    }

    /// The title the model gives the pane, if it gives one.
    pub fn title(&self) -> Option<&str> {
        match self {
            PaneModel::List { title, .. }
            | PaneModel::Table { title, .. }
            | PaneModel::Text { title, .. }
            | PaneModel::KeyValue { title, .. }
            | PaneModel::Unsupported { title, .. } => title.as_deref(),
            PaneModel::Rows(r) => r.title.as_deref(),
        }
    }

    /// What the clamp cut from this pane.
    pub fn truncated(&self) -> Option<Truncation> {
        match self {
            PaneModel::List { truncated, .. }
            | PaneModel::Table { truncated, .. }
            | PaneModel::Text { truncated, .. }
            | PaneModel::KeyValue { truncated, .. } => *truncated,
            PaneModel::Rows(r) => r.truncated,
            PaneModel::Unsupported { .. } => None,
        }
    }

    /// Rows, lines or pairs in the pane.
    pub fn len(&self) -> usize {
        match self {
            PaneModel::List { rows, .. } => rows.len(),
            PaneModel::Table { rows, .. } => rows.len(),
            PaneModel::Text { lines, .. } => lines.len(),
            PaneModel::KeyValue { pairs, .. } => pairs.len(),
            PaneModel::Rows(r) => r.rows.len(),
            PaneModel::Unsupported { .. } => 0,
        }
    }

    /// True when the pane has nothing to show.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Cuts the pane to the limits and records what was lost.
    fn clamp(&mut self) {
        match self {
            PaneModel::List {
                title,
                rows,
                truncated,
            } => {
                clamp_title(title);
                if rows.len() > MAX_ROWS {
                    rows.truncate(MAX_ROWS);
                    note(truncated, Truncation::Rows);
                }
                for row in rows {
                    if row.clamp(MAX_CELL_BYTES) {
                        note(truncated, Truncation::Cells);
                    }
                }
            }
            PaneModel::Table {
                title,
                columns,
                rows,
                truncated,
            } => {
                clamp_title(title);
                if columns.len() > MAX_COLUMNS {
                    columns.truncate(MAX_COLUMNS);
                    note(truncated, Truncation::Columns);
                }
                for column in columns.iter_mut() {
                    if cut_bytes(&mut column.header, MAX_CELL_BYTES) {
                        note(truncated, Truncation::Cells);
                    }
                }
                if rows.len() > MAX_ROWS {
                    rows.truncate(MAX_ROWS);
                    note(truncated, Truncation::Rows);
                }
                let width = columns.len();
                for row in rows {
                    // A row's cells beyond the columns have nowhere to go.
                    row.truncate(width);
                    for cell in row {
                        if cell.clamp(MAX_CELL_BYTES) {
                            note(truncated, Truncation::Cells);
                        }
                    }
                }
            }
            PaneModel::Text {
                title,
                lines,
                truncated,
            } => {
                clamp_title(title);
                let mut room = MAX_TEXT_BYTES;
                let mut keep = lines.len();
                for (i, line) in lines.iter_mut().enumerate() {
                    // A line costs its text and one byte for its break, so
                    // empty lines cannot go on for ever.
                    if room == 0 {
                        keep = i;
                        break;
                    }
                    room -= 1;
                    if line.spans.len() > MAX_SPANS {
                        line.spans.truncate(MAX_SPANS);
                        note(truncated, Truncation::Cells);
                    }
                    // Spans without text draw nothing (QA-2534).
                    line.spans.retain(|s| !s.text.is_empty());
                    if line.len() > room {
                        line.clamp(room);
                        keep = i + 1;
                        // Whatever the cut line kept, the pane ends here.
                        room = 0;
                        note(truncated, Truncation::Text);
                    } else {
                        room -= line.len();
                    }
                }
                if keep < lines.len() {
                    lines.truncate(keep);
                    note(truncated, Truncation::Text);
                }
            }
            PaneModel::KeyValue {
                title,
                pairs,
                truncated,
            } => {
                clamp_title(title);
                if pairs.len() > MAX_ROWS {
                    pairs.truncate(MAX_ROWS);
                    note(truncated, Truncation::Rows);
                }
                for (label, value) in pairs {
                    let label_cut = cut_bytes(label, MAX_CELL_BYTES);
                    if label_cut | value.clamp(MAX_CELL_BYTES) {
                        note(truncated, Truncation::Cells);
                    }
                }
            }
            PaneModel::Rows(r) => r.clamp(),
            PaneModel::Unsupported { title, kind } => {
                clamp_title(title);
                cut_bytes(kind, MAX_VIEW_ID);
            }
        }
    }
}

/// Something a view lets the user run: a button in the tab's strip, a row
/// in its menus and in the palette. Running it sends
/// [`ViewEvent::Invoke`] with its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionDecl {
    /// The id passed back when it is invoked (`[a-z0-9_]{1,32}`).
    pub id: ActionId,
    /// What the button and the menu row say.
    pub label: String,
    /// False while it cannot run.
    pub enabled: bool,
    /// Why it cannot run.
    pub reason: Option<String>,
}

impl ActionDecl {
    /// An enabled action `id` labelled `label`.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: ActionId(id.into()),
            label: label.into(),
            enabled: true,
            reason: None,
        }
    }

    /// `self` disabled, for `reason`.
    #[must_use]
    pub fn disabled(mut self, reason: impl Into<String>) -> Self {
        self.enabled = false;
        self.reason = Some(reason.into());
        self
    }

    /// `self` enabled when `ok`, else disabled for `reason`.
    #[must_use]
    pub fn enabled_if(self, ok: bool, reason: impl Into<String>) -> Self {
        if ok {
            self
        } else {
            self.disabled(reason)
        }
    }
}

/// Everything a view shows now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ViewModel {
    /// The plugin's revision of the model: of two models, the one with the
    /// greater `rev` is the newer.
    pub rev: u64,
    /// One model per declared pane, in the same order.
    pub panes: Vec<PaneModel>,
    /// What the user can run, in the order the buttons and rows show.
    pub actions: Vec<ActionDecl>,
    /// A one-line status for the strip.
    pub status: Option<StyledLine>,
    /// [`ViewModel::clamp`] dropped panes after [`MAX_PANES`].
    pub panes_truncated: bool,
    /// [`ViewModel::clamp`] dropped actions after [`MAX_ACTIONS`].
    pub actions_truncated: bool,
}

impl ViewModel {
    /// A model at `rev` with `panes`.
    pub fn new(rev: u64, panes: Vec<PaneModel>) -> Self {
        Self {
            rev,
            panes,
            ..Self::default()
        }
    }

    /// Cuts the model to the module's limits, on `char` boundaries, and
    /// records what each pane lost. Never panics, whatever the plugin
    /// built. Idempotent.
    pub fn clamp(&mut self) {
        if self.panes.len() > MAX_PANES {
            self.panes.truncate(MAX_PANES);
            self.panes_truncated = true;
        }
        for pane in &mut self.panes {
            pane.clamp();
        }
        if self.actions.len() > MAX_ACTIONS {
            self.actions.truncate(MAX_ACTIONS);
            self.actions_truncated = true;
        }
        for action in &mut self.actions {
            cut_bytes(&mut action.id.0, MAX_ACTION_ID);
            cut_chars(&mut action.label, MAX_LABEL_CHARS);
            if let Some(reason) = &mut action.reason {
                cut_chars(reason, MAX_LABEL_CHARS);
            }
        }
        // An action whose id is not one cannot be bound or passed back.
        let before = self.actions.len();
        self.actions.retain(|a| valid_action_id(&a.id.0));
        if self.actions.len() != before {
            tracing::debug!(
                dropped = before - self.actions.len(),
                "plugin view actions with a bad id dropped"
            );
        }
        if let Some(status) = &mut self.status {
            status.clamp(MAX_CELL_BYTES);
        }
        // Row actions name the model's actions, so they are checked once
        // those are final.
        for pane in &mut self.panes {
            if let PaneModel::Rows(r) = pane {
                r.clamp_actions(&self.actions);
            }
        }
    }

    /// True when the model is within every limit (what [`ViewModel::clamp`]
    /// guarantees).
    pub fn within_limits(&self) -> bool {
        let spans_ok = |l: &StyledLine| {
            l.spans.len() <= MAX_SPANS && l.spans.iter().all(|s| !s.text.is_empty())
        };
        let line_ok = |l: &StyledLine, max: usize| spans_ok(l) && l.len() <= max;
        let title_ok = |t: &Option<String>| {
            t.as_ref()
                .is_none_or(|t| t.chars().count() <= MAX_PANE_TITLE_CHARS)
        };
        let pane_ok = |p: &PaneModel| match p {
            PaneModel::List { title, rows, .. } => {
                title_ok(title)
                    && rows.len() <= MAX_ROWS
                    && rows.iter().all(|r| line_ok(r, MAX_CELL_BYTES))
            }
            PaneModel::Table {
                title,
                columns,
                rows,
                ..
            } => {
                title_ok(title)
                    && columns.len() <= MAX_COLUMNS
                    && columns.iter().all(|c| c.header.len() <= MAX_CELL_BYTES)
                    && rows.len() <= MAX_ROWS
                    && rows.iter().all(|r| {
                        r.len() <= columns.len() && r.iter().all(|c| line_ok(c, MAX_CELL_BYTES))
                    })
            }
            PaneModel::Text { title, lines, .. } => {
                title_ok(title)
                    && lines.iter().all(spans_ok)
                    && lines.iter().map(|l| l.len() + 1).sum::<usize>() <= MAX_TEXT_BYTES
            }
            PaneModel::KeyValue { title, pairs, .. } => {
                title_ok(title)
                    && pairs.len() <= MAX_ROWS
                    && pairs
                        .iter()
                        .all(|(k, v)| k.len() <= MAX_CELL_BYTES && line_ok(v, MAX_CELL_BYTES))
            }
            PaneModel::Rows(r) => r.within_limits(&self.actions),
            PaneModel::Unsupported { title, kind } => title_ok(title) && kind.len() <= MAX_VIEW_ID,
        };
        self.panes.len() <= MAX_PANES
            && self.panes.iter().all(pane_ok)
            && self.actions.len() <= MAX_ACTIONS
            && self.actions.iter().all(|a| {
                valid_action_id(&a.id.0)
                    && a.label.chars().count() <= MAX_LABEL_CHARS
                    && a.reason
                        .as_ref()
                        .is_none_or(|r| r.chars().count() <= MAX_LABEL_CHARS)
            })
            && self
                .status
                .as_ref()
                .is_none_or(|s| line_ok(s, MAX_CELL_BYTES))
    }
}

/// Cuts a pane title to [`MAX_PANE_TITLE_CHARS`].
fn clamp_title(title: &mut Option<String>) {
    if let Some(t) = title {
        cut_chars(t, MAX_PANE_TITLE_CHARS);
    }
}

/// Cuts `s` to at most `max` bytes, back to a `char` boundary. True when
/// it was longer.
fn cut_bytes(s: &mut String, max: usize) -> bool {
    if s.len() <= max {
        return false;
    }
    let mut at = max;
    // A `char` is at most four bytes, so this steps back at most three.
    while at > 0 && !s.is_char_boundary(at) {
        at -= 1;
    }
    s.truncate(at);
    true
}

/// Cuts `s` to at most `max` characters. True when it was longer.
fn cut_chars(s: &mut String, max: usize) -> bool {
    match s.char_indices().nth(max) {
        Some((at, _)) => {
            s.truncate(at);
            true
        }
        None => false,
    }
}

/// What the user did in a view.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ViewEvent {
    /// The tab was shown.
    Opened,
    /// The tab was left.
    Closed,
    /// The selection moved to `row` of `pane`.
    Select {
        /// The pane.
        pane: usize,
        /// The row.
        row: usize,
    },
    /// `row` of `pane` was activated (Enter, double click).
    Activate {
        /// The pane.
        pane: usize,
        /// The row.
        row: usize,
    },
    /// An action was run.
    Invoke {
        /// Which one.
        action: ActionId,
    },
    /// Text was entered in `pane`. Declared for the boundary's shape: no
    /// widget sends it yet.
    Input {
        /// The pane.
        pane: usize,
        /// The text (at most [`MAX_INPUT_BYTES`]).
        text: String,
    },
    /// The selection of a [`PaneModel::Rows`] pane moved to the row keyed
    /// `key` (API 1.9). Like [`ViewEvent::Select`]: no effects, a newer one
    /// replaces it.
    RowSelect {
        /// The pane.
        pane: usize,
        /// The row's key.
        key: String,
    },
    /// The row keyed `key` of a [`PaneModel::Rows`] pane was activated
    /// (Enter, a double click; API 1.9).
    RowActivate {
        /// The pane.
        pane: usize,
        /// The row's key.
        key: String,
    },
    /// The row action `action` was run on the row keyed `key` of a
    /// [`PaneModel::Rows`] pane (API 1.9).
    RowInvoke {
        /// The pane.
        pane: usize,
        /// The row's key.
        key: String,
        /// The action.
        action: ActionId,
    },
}

impl ViewEvent {
    /// True for an event the user made on purpose (activating a row,
    /// running an action, entering text): only the answer to one of these
    /// may carry [`ViewEffect`]s. Showing or leaving the tab and moving
    /// the selection are not: a plugin must not be able to open a Recast
    /// tab or post a notice because the user looked at its view.
    pub fn allows_effects(&self) -> bool {
        matches!(
            self,
            ViewEvent::Activate { .. }
                | ViewEvent::Invoke { .. }
                | ViewEvent::Input { .. }
                | ViewEvent::RowActivate { .. }
                | ViewEvent::RowInvoke { .. }
        )
    }

    /// True for an event that must not be lost when the plugin is busy
    /// (the user asked for something); a selection that moved on is
    /// replaced by the newer one.
    pub fn must_arrive(&self) -> bool {
        !matches!(self, ViewEvent::Select { .. } | ViewEvent::RowSelect { .. })
    }

    /// Cuts what the event carries to the limits; false when it cannot be
    /// sent at all (an action id that is not one, a row key that is not
    /// one).
    pub fn clamp(&mut self) -> bool {
        match self {
            ViewEvent::Invoke { action } => valid_action_id(&action.0),
            ViewEvent::RowSelect { key, .. } | ViewEvent::RowActivate { key, .. } => {
                valid_row_key(key)
            }
            ViewEvent::RowInvoke { key, action, .. } => {
                valid_row_key(key) && valid_action_id(&action.0)
            }
            ViewEvent::Input { text, .. } => {
                cut_bytes(text, MAX_INPUT_BYTES);
                true
            }
            _ => true,
        }
    }
}

/// A request a view hands to Recast: the bytes and where they would go.
/// Opening the tab sends nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecastRequest {
    /// The raw request (at most [`MAX_RECAST_BYTES`]).
    pub request: Vec<u8>,
    /// The host name or address, without brackets or port.
    pub host: String,
    /// The TCP port (never 0).
    pub port: u16,
    /// True for `https`.
    pub tls: bool,
}

impl RecastRequest {
    /// True when the request can be handed over: not empty, not over
    /// [`MAX_RECAST_BYTES`], a host of visible ASCII without the
    /// characters a URL authority splits on, and a port.
    pub fn is_valid(&self) -> bool {
        !self.request.is_empty()
            && self.request.len() <= MAX_RECAST_BYTES
            && self.port != 0
            && (1..=MAX_HOST_BYTES).contains(&self.host.len())
            && self
                .host
                .bytes()
                .all(|b| b.is_ascii_graphic() && !matches!(b, b'/' | b'@' | b'?' | b'#' | b'\\'))
    }
}

/// Something a view asks hexe to do after a user event. hexe carries each
/// out through the path its own actions use, so none of them sends
/// anything to a target.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ViewEffect {
    /// Open a Recast tab preloaded with this request. Never sends.
    SendToRecast(RecastRequest),
    /// Open this history row where exchanges are read.
    OpenExchange(HistoryId),
    /// Record a finding draft the user may promote.
    EmitFinding(PluginFinding),
    /// Show a short notice, attributed to the plugin.
    Notify(String),
}

impl ViewEffect {
    /// Cuts the effect to the limits; false when it cannot be carried out
    /// and is dropped (a request too large or without a usable target, a
    /// history id that cannot be one, a notice or a finding without
    /// text).
    fn clamp(&mut self) -> bool {
        match self {
            ViewEffect::EmitFinding(f) => {
                cut_chars(&mut f.title, MAX_FINDING_TITLE_CHARS);
                cut_bytes(&mut f.detail, MAX_FINDING_DETAIL_BYTES);
            }
            ViewEffect::Notify(text) => {
                cut_chars(text, MAX_NOTIFY_CHARS);
            }
            ViewEffect::SendToRecast(_) | ViewEffect::OpenExchange(_) => {}
        }
        self.within_limits()
    }

    /// True when the effect is within the limits
    /// [`ViewResponse::clamp_for`] enforces.
    fn within_limits(&self) -> bool {
        match self {
            ViewEffect::SendToRecast(r) => r.is_valid(),
            ViewEffect::OpenExchange(id) => id.0 > 0,
            ViewEffect::EmitFinding(f) => {
                f.title.chars().count() <= MAX_FINDING_TITLE_CHARS
                    && f.detail.len() <= MAX_FINDING_DETAIL_BYTES
                    && !f.title.trim().is_empty()
            }
            ViewEffect::Notify(text) => {
                text.chars().count() <= MAX_NOTIFY_CHARS && !text.trim().is_empty()
            }
        }
    }
}

/// A provider's answer to a [`ViewEvent`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ViewResponse {
    /// The view's model after the event, if it changed.
    pub model: Option<ViewModel>,
    /// What hexe should do (at most [`MAX_EFFECTS`]; kept only in the
    /// answer to an event that [allows them](ViewEvent::allows_effects)).
    pub effects: Vec<ViewEffect>,
}

impl ViewResponse {
    /// An answer that changes the model and asks for nothing.
    pub fn model(model: ViewModel) -> Self {
        Self {
            model: Some(model),
            effects: Vec::new(),
        }
    }

    /// `self` asking for `effect` too.
    #[must_use]
    pub fn effect(mut self, effect: ViewEffect) -> Self {
        self.effects.push(effect);
        self
    }

    /// Cuts the answer to `event` to the limits: the model as
    /// [`ViewModel::clamp`] does; the effects removed when the event does
    /// not allow any, else cut to [`MAX_EFFECTS`], each cut to its own
    /// limit or dropped when it cannot be carried out. Returns how many
    /// effects were dropped. Never panics; idempotent.
    pub fn clamp_for(&mut self, event: &ViewEvent) -> usize {
        if let Some(model) = &mut self.model {
            model.clamp();
        }
        let before = self.effects.len();
        if !event.allows_effects() {
            self.effects.clear();
            return before;
        }
        self.effects.truncate(MAX_EFFECTS);
        self.effects.retain_mut(ViewEffect::clamp);
        before - self.effects.len()
    }

    /// True when the answer is within every limit (what
    /// [`ViewResponse::clamp_for`] guarantees).
    pub fn within_limits(&self) -> bool {
        self.model.as_ref().is_none_or(ViewModel::within_limits)
            && self.effects.len() <= MAX_EFFECTS
            && self.effects.iter().all(ViewEffect::within_limits)
    }
}

/// The views of one plugin. Object-safe, so native Rust and the Rhai
/// bridge implement the same trait.
///
/// Calls arrive on the plugin's own view thread, never on the UI thread,
/// each under [`crate::contain::contained`]: a panic disables the plugin
/// and shows as its fault. A call that never returns holds that thread
/// (and only it); it cannot be killed.
pub trait ViewProvider: Send + Sync {
    /// The views this provider offers. Called once, at registration.
    fn view_specs(&self) -> Vec<ViewSpec>;

    /// The views this provider would have offered but could not put into
    /// a [`ViewSpec`] (the Rhai bridge: a declaration with a bad id or of
    /// the wrong shape), each with the id it was given and why. Called
    /// once, right after [`view_specs`](Self::view_specs); they are listed
    /// as refused, never dropped silently. The default has none.
    fn refused_specs(&self) -> Vec<(String, ViewError)> {
        Vec::new()
    }

    /// What `view` shows now. Called when the tab is first shown and after
    /// each [`ViewNotifier::invalidate`](super::ViewNotifier::invalidate).
    fn view_model(&self, view: &ViewId) -> ViewModel;

    /// The user did something in `view`. The answer may carry the view's
    /// new model and, for an event that
    /// [allows them](ViewEvent::allows_effects), effects. The default
    /// answers nothing: a read-only view.
    fn on_view_event(&self, _view: &ViewId, _event: ViewEvent) -> ViewResponse {
        ViewResponse::default()
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn line(n: usize) -> StyledLine {
        StyledLine::plain("x".repeat(n))
    }

    #[test]
    fn ids_are_checked() {
        for ok in ["hosts", "a", "a_1", &"z".repeat(32)] {
            assert!(ViewId::new(ok).is_ok(), "{ok}");
        }
        for bad in ["", "Hosts", "a.b", "a-b", "a b", "é", &"z".repeat(33)] {
            assert_eq!(ViewId::new(bad), Err(ViewError::BadViewId), "{bad}");
        }
        for ok in ["hexe.demo", "script.my-script_2", "a", &"p".repeat(64)] {
            assert!(valid_plugin_id(ok), "{ok}");
        }
        for bad in ["", "Hexe.demo", "a/b", "a:b", "a b", &"p".repeat(65)] {
            assert!(!valid_plugin_id(bad), "{bad}");
        }
        assert!(LensName::new("Findings").is_ok());
        for bad in ["", "in Findings", "a1", &"L".repeat(17)] {
            assert_eq!(LensName::new(bad), Err(ViewError::BadLensName), "{bad}");
        }
    }

    #[test]
    fn config_keys_are_bare_and_can_collide() {
        assert_eq!(
            config_key("hexe.demo", "hosts").as_deref(),
            Some("plugin-hexe-demo-hosts")
        );
        // A bare TOML key: letters, digits, `_` and `-` only.
        let key = config_key("a.b-c_d", "v_1").unwrap();
        assert!(key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'));
        // `.` and `-` fold together: the registry refuses the second.
        assert_eq!(config_key("a.b", "v"), config_key("a-b", "v"));
        assert_eq!(config_key("Bad", "v"), None);
        assert_eq!(config_key("a", "Bad"), None);
    }

    #[test]
    fn spec_validation_and_clamp() {
        let id = ViewId::new("v").unwrap();
        let none = ViewSpec::new(id.clone(), "T", Vec::new());
        assert_eq!(none.validate(), Err(ViewError::NoPanes));
        let five = ViewSpec::new(id.clone(), "T", vec![PaneDecl::new("p", PaneKind::List); 5]);
        assert_eq!(five.validate(), Err(ViewError::TooManyPanes));
        let mut spec = ViewSpec::new(
            id,
            "é".repeat(40),
            vec![
                PaneDecl::new("ü".repeat(30), PaneKind::List),
                PaneDecl::new("b", PaneKind::Text),
            ],
        );
        spec.split = SplitDecl::cols(&[40, 60, 10]);
        assert_eq!(spec.validate(), Ok(()));
        spec.clamp();
        assert_eq!(spec.title.chars().count(), MAX_TITLE_CHARS);
        assert_eq!(spec.panes[0].title.chars().count(), MAX_PANE_TITLE_CHARS);
        assert!(spec.split.shares.is_empty(), "wrong arity is dropped");
    }

    #[test]
    fn rows_are_capped_and_flagged() {
        let mut m = ViewModel::new(1, vec![PaneModel::list(vec![line(1); MAX_ROWS + 1])]);
        m.clamp();
        assert_eq!(m.panes[0].len(), MAX_ROWS);
        assert_eq!(m.panes[0].truncated(), Some(Truncation::Rows));
        // Exactly at the cap: untouched.
        let mut m = ViewModel::new(1, vec![PaneModel::list(vec![line(1); MAX_ROWS])]);
        m.clamp();
        assert_eq!(m.panes[0].truncated(), None);
        let mut kv = ViewModel::new(
            1,
            vec![PaneModel::key_value(vec![
                ("k".to_owned(), line(1));
                MAX_ROWS + 3
            ])],
        );
        kv.clamp();
        assert_eq!(kv.panes[0].len(), MAX_ROWS);
        assert_eq!(kv.panes[0].truncated(), Some(Truncation::Rows));
    }

    #[test]
    fn cells_are_cut_on_a_char_boundary() {
        // 'é' is two bytes: 300 of them are 600 bytes; the cut lands on a
        // boundary at or below 512.
        let mut m = ViewModel::new(
            1,
            vec![PaneModel::list(vec![
                StyledLine::plain("é".repeat(300)),
                StyledLine::plain("a".repeat(511)).then("€", StyleRole::Warn),
                line(MAX_CELL_BYTES),
            ])],
        );
        m.clamp();
        let PaneModel::List {
            rows, truncated, ..
        } = &m.panes[0]
        else {
            panic!("a list");
        };
        assert_eq!(rows[0].len(), 512);
        assert_eq!(rows[0].text(), "é".repeat(256));
        // The three-byte '€' does not fit in the last byte: dropped whole.
        assert_eq!(rows[1].len(), 511);
        assert_eq!(rows[2].len(), MAX_CELL_BYTES);
        assert_eq!(*truncated, Some(Truncation::Cells));
        assert!(m.within_limits());
    }

    #[test]
    fn rows_win_over_cells() {
        let mut rows = vec![line(1); MAX_ROWS + 1];
        rows[0] = line(MAX_CELL_BYTES + 1);
        let mut m = ViewModel::new(1, vec![PaneModel::list(rows)]);
        m.clamp();
        assert_eq!(m.panes[0].truncated(), Some(Truncation::Rows));
    }

    #[test]
    fn table_columns_headers_and_cells_are_capped() {
        let columns = vec![Column::new("h".repeat(600)); MAX_COLUMNS + 2];
        let rows = vec![vec![line(600); MAX_COLUMNS + 2]; 3];
        let mut m = ViewModel::new(1, vec![PaneModel::table(columns, rows)]);
        m.clamp();
        let PaneModel::Table {
            columns,
            rows,
            truncated,
            ..
        } = &m.panes[0]
        else {
            panic!("a table");
        };
        assert_eq!(columns.len(), MAX_COLUMNS);
        assert!(columns.iter().all(|c| c.header.len() == MAX_CELL_BYTES));
        assert!(rows.iter().all(|r| r.len() == MAX_COLUMNS));
        assert!(rows.iter().flatten().all(|c| c.len() == MAX_CELL_BYTES));
        assert_eq!(*truncated, Some(Truncation::Columns));
        assert!(m.within_limits());
    }

    #[test]
    fn text_is_capped_in_bytes_and_empty_lines_count() {
        let mut m = ViewModel::new(1, vec![PaneModel::text(vec![line(1000); 400])]);
        m.clamp();
        let PaneModel::Text {
            lines, truncated, ..
        } = &m.panes[0]
        else {
            panic!("text");
        };
        let bytes: usize = lines.iter().map(|l| l.len() + 1).sum();
        assert!(bytes <= MAX_TEXT_BYTES, "{bytes}");
        assert!(bytes > MAX_TEXT_BYTES - 1001, "{bytes}");
        assert_eq!(*truncated, Some(Truncation::Text));
        // A million empty lines are still bounded.
        let mut m = ViewModel::new(
            1,
            vec![PaneModel::text(vec![StyledLine::default(); 1_000_000])],
        );
        m.clamp();
        assert_eq!(m.panes[0].len(), MAX_TEXT_BYTES);
        assert_eq!(m.panes[0].truncated(), Some(Truncation::Text));
        // Text under the cap is untouched, long lines included.
        let mut m = ViewModel::new(1, vec![PaneModel::text(vec![line(5000); 3])]);
        m.clamp();
        assert_eq!(m.panes[0].truncated(), None);
        assert_eq!(m.panes[0].len(), 3);
    }

    #[test]
    fn panes_actions_and_status_are_capped() {
        let action = ActionDecl {
            id: ActionId("a".repeat(100)),
            label: "L".repeat(100),
            enabled: true,
            reason: Some("r".repeat(100)),
        };
        let mut m = ViewModel {
            rev: 7,
            panes: vec![PaneModel::list(Vec::new()); MAX_PANES + 1],
            actions: vec![action; MAX_ACTIONS + 1],
            status: Some(line(2000)),
            ..ViewModel::default()
        };
        m.clamp();
        assert_eq!(m.panes.len(), MAX_PANES);
        assert!(m.panes_truncated);
        assert_eq!(m.actions.len(), MAX_ACTIONS);
        assert!(m.actions_truncated);
        assert_eq!(m.status.as_ref().map(StyledLine::len), Some(MAX_CELL_BYTES));
        assert_eq!(m.rev, 7);
        assert!(m.within_limits());
        // Nothing to cut: no flag.
        let mut ok = ViewModel::new(1, vec![PaneModel::list(vec![line(3)])]);
        ok.clamp();
        assert!(!ok.panes_truncated && !ok.actions_truncated);
        assert_eq!(ok.panes[0].truncated(), None);
    }

    #[test]
    fn too_many_spans_are_dropped() {
        let mut l = StyledLine::default();
        for _ in 0..(MAX_SPANS + 5) {
            l = l.then("", StyleRole::Plain);
        }
        let mut m = ViewModel::new(1, vec![PaneModel::list(vec![l])]);
        m.clamp();
        assert!(m.within_limits());
        assert_eq!(m.panes[0].truncated(), Some(Truncation::Cells));
    }

    /// QA-2534: `within_limits` sees every field `clamp` cuts, one at a
    /// time, so the property tests cannot miss a cap that stops working.
    #[test]
    fn within_limits_checks_every_capped_field() {
        let action = |label: &str, reason: Option<String>| ActionDecl {
            id: ActionId("run".to_owned()),
            label: label.to_owned(),
            enabled: reason.is_none(),
            reason,
        };
        let spans = |n: usize| {
            let mut l = StyledLine::default();
            for _ in 0..n {
                l = l.then("", StyleRole::Plain);
            }
            l
        };
        let long = "é".repeat(MAX_CELL_BYTES);
        let base = || {
            let mut m = ViewModel::new(1, vec![PaneModel::list(vec![line(3)])]);
            m.actions = vec![action("Run", Some("busy".to_owned()))];
            m.status = Some(line(3));
            m
        };
        assert!(base().within_limits());
        type Break = fn(&mut ViewModel, &str, &dyn Fn(usize) -> StyledLine);
        let breaks: Vec<(&str, Break)> = vec![
            ("panes", |m, _, _| {
                m.panes = vec![PaneModel::list(Vec::new()); MAX_PANES + 1];
            }),
            ("list title", |m, long, _| {
                m.panes = vec![PaneModel::List {
                    title: Some(long.to_owned()),
                    rows: Vec::new(),
                    truncated: None,
                }];
            }),
            ("list rows", |m, _, _| {
                m.panes = vec![PaneModel::list(vec![line(1); MAX_ROWS + 1])];
            }),
            ("list cell", |m, long, _| {
                m.panes = vec![PaneModel::list(vec![StyledLine::plain(long)])];
            }),
            ("list spans", |m, _, spans| {
                m.panes = vec![PaneModel::list(vec![spans(MAX_SPANS + 1)])];
            }),
            ("table columns", |m, _, _| {
                let columns = (0..=MAX_COLUMNS).map(|_| Column::new("c")).collect();
                m.panes = vec![PaneModel::table(columns, Vec::new())];
            }),
            ("table header", |m, long, _| {
                m.panes = vec![PaneModel::table(vec![Column::new(long)], Vec::new())];
            }),
            ("table rows", |m, _, _| {
                let rows = vec![vec![line(1)]; MAX_ROWS + 1];
                m.panes = vec![PaneModel::table(vec![Column::new("c")], rows)];
            }),
            ("table row width", |m, _, _| {
                let rows = vec![vec![line(1), line(1)]];
                m.panes = vec![PaneModel::table(vec![Column::new("c")], rows)];
            }),
            ("table cell", |m, long, _| {
                let rows = vec![vec![StyledLine::plain(long)]];
                m.panes = vec![PaneModel::table(vec![Column::new("c")], rows)];
            }),
            ("text bytes", |m, _, _| {
                m.panes = vec![PaneModel::text(vec![line(1024); MAX_TEXT_BYTES / 1024 + 1])];
            }),
            ("text empty lines", |m, _, _| {
                m.panes = vec![PaneModel::text(vec![line(0); MAX_TEXT_BYTES + 1])];
            }),
            ("text spans", |m, _, spans| {
                m.panes = vec![PaneModel::text(vec![spans(MAX_SPANS + 1)])];
            }),
            ("pairs", |m, _, _| {
                let pairs = vec![("k".to_owned(), line(1)); MAX_ROWS + 1];
                m.panes = vec![PaneModel::key_value(pairs)];
            }),
            ("pair label", |m, long, _| {
                m.panes = vec![PaneModel::key_value(vec![(long.to_owned(), line(1))])];
            }),
            ("pair value", |m, long, _| {
                let pairs = vec![("k".to_owned(), StyledLine::plain(long))];
                m.panes = vec![PaneModel::key_value(pairs)];
            }),
            ("unsupported kind", |m, long, _| {
                m.panes = vec![PaneModel::Unsupported {
                    title: None,
                    kind: long.to_owned(),
                }];
            }),
            ("unsupported title", |m, long, _| {
                m.panes = vec![PaneModel::Unsupported {
                    title: Some(long.to_owned()),
                    kind: "tree".to_owned(),
                }];
            }),
            ("actions", |m, _, _| {
                m.actions = vec![m.actions[0].clone(); MAX_ACTIONS + 1];
            }),
            ("action id", |m, long, _| {
                m.actions[0].id = ActionId(long.to_owned())
            }),
            ("action label", |m, long, _| {
                m.actions[0].label = long.to_owned()
            }),
            ("action reason", |m, long, _| {
                m.actions[0].reason = Some(long.to_owned());
            }),
            ("status", |m, long, _| {
                m.status = Some(StyledLine::plain(long))
            }),
            ("status spans", |m, _, spans| {
                m.status = Some(spans(MAX_SPANS + 1))
            }),
        ];
        for (what, brk) in breaks {
            let mut m = base();
            brk(&mut m, &long, &spans);
            assert!(!m.within_limits(), "{what}: over the cap, not seen");
            m.clamp();
            assert!(m.within_limits(), "{what}: clamped");
        }
    }

    // ---- events, effects and their caps (TV4) -----------------------------

    fn invoke() -> ViewEvent {
        ViewEvent::Invoke {
            action: ActionId("run".to_owned()),
        }
    }

    fn recast(bytes: usize, host: &str, port: u16) -> ViewEffect {
        ViewEffect::SendToRecast(RecastRequest {
            request: vec![b'G'; bytes],
            host: host.to_owned(),
            port,
            tls: true,
        })
    }

    fn finding(title: &str, detail: usize) -> ViewEffect {
        ViewEffect::EmitFinding(PluginFinding {
            title: title.to_owned(),
            severity: crate::findings::Severity::Info,
            detail: "d".repeat(detail),
            side: crate::plugin::FindingSide::Request,
            span: None,
        })
    }

    #[test]
    fn action_ids_are_checked() {
        for ok in ["run", "a", "to_recast", "x9", &"z".repeat(32)] {
            assert!(valid_action_id(ok), "{ok}");
            assert!(ActionId::new(ok).is_some());
        }
        for bad in [
            "",
            "Run",
            "a.b",
            "a-b",
            "a b",
            "é",
            "app.quit",
            &"z".repeat(33),
        ] {
            assert!(!valid_action_id(bad), "{bad}");
            assert!(ActionId::new(bad).is_none());
        }
        // A model's action with an id that is not one is dropped; the
        // others stand, in order.
        let mut m = ViewModel::new(1, Vec::new());
        m.actions = vec![
            ActionDecl::new("ok_1", "One"),
            ActionDecl::new("app.quit", "Quit hexe"),
            ActionDecl::new("", "Empty"),
            ActionDecl::new("Bad Id", "Bad"),
            ActionDecl::new("ok_2", "Two").disabled("busy"),
        ];
        assert!(!m.within_limits());
        m.clamp();
        let ids: Vec<&str> = m.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["ok_1", "ok_2"]);
        assert!(!m.actions[1].enabled);
        assert_eq!(m.actions[1].reason.as_deref(), Some("busy"));
        assert!(m.within_limits());
        // A suggested key for an id that is not one is dropped too, and
        // its chord text is cut.
        let mut spec = ViewSpec::new(
            ViewId::new("v").unwrap(),
            "T",
            vec![PaneDecl::new("p", PaneKind::List)],
        )
        .key("r", "refresh")
        .key("x", "app.quit")
        .key("k".repeat(200), "long");
        spec.clamp();
        assert_eq!(spec.keys.len(), 2);
        assert_eq!(spec.keys[0], KeyHint::new("r", "refresh"));
        assert_eq!(spec.keys[1].key.len(), MAX_KEY_BYTES);
    }

    #[test]
    fn at_most_eight_effects_leave_a_response() {
        let mut r = ViewResponse::default();
        for i in 0..(MAX_EFFECTS + 5) {
            r = r.effect(ViewEffect::Notify(format!("n{i}")));
        }
        assert!(!r.within_limits());
        assert_eq!(r.clamp_for(&invoke()), 5);
        assert_eq!(r.effects.len(), MAX_EFFECTS);
        // The first eight, in order.
        assert_eq!(r.effects[0], ViewEffect::Notify("n0".to_owned()));
        assert_eq!(r.effects[7], ViewEffect::Notify("n7".to_owned()));
        assert!(r.within_limits());
        // The cap counts before the unusable ones go: a response cannot
        // hide eight more behind eight bad ones.
        let mut r = ViewResponse::default();
        for _ in 0..MAX_EFFECTS {
            r = r.effect(ViewEffect::Notify(String::new()));
        }
        r = r.effect(ViewEffect::Notify("late".to_owned()));
        r.clamp_for(&invoke());
        assert!(r.effects.is_empty());
    }

    #[test]
    fn each_effect_is_cut_or_dropped() {
        let mut r = ViewResponse::default()
            .effect(ViewEffect::Notify("é".repeat(MAX_NOTIFY_CHARS + 30)))
            .effect(ViewEffect::Notify("  \t ".to_owned()))
            .effect(recast(MAX_RECAST_BYTES, "shop.test", 443))
            .effect(recast(MAX_RECAST_BYTES + 1, "shop.test", 443))
            .effect(recast(10, "shop.test", 0))
            .effect(finding(&"T".repeat(500), MAX_FINDING_DETAIL_BYTES + 9))
            .effect(ViewEffect::OpenExchange(HistoryId(0)))
            .effect(ViewEffect::OpenExchange(HistoryId(7)));
        assert_eq!(r.clamp_for(&invoke()), 4);
        assert_eq!(r.effects.len(), 4);
        let ViewEffect::Notify(text) = &r.effects[0] else {
            panic!("a notice");
        };
        assert_eq!(text.chars().count(), MAX_NOTIFY_CHARS);
        assert!(
            matches!(&r.effects[1], ViewEffect::SendToRecast(q) if q.request.len() == MAX_RECAST_BYTES)
        );
        let ViewEffect::EmitFinding(f) = &r.effects[2] else {
            panic!("a finding");
        };
        assert_eq!(f.title.chars().count(), MAX_FINDING_TITLE_CHARS);
        assert_eq!(f.detail.len(), MAX_FINDING_DETAIL_BYTES);
        assert_eq!(r.effects[3], ViewEffect::OpenExchange(HistoryId(7)));
        assert!(r.within_limits());
        // A host that is not one: empty, with a space, a path, a user,
        // a control character, too long.
        for host in [
            "",
            "a b",
            "a/b",
            "u@h",
            "h\r\nX: y",
            "h\\x",
            "h#f",
            &"h".repeat(MAX_HOST_BYTES + 1),
        ] {
            let mut r = ViewResponse::default().effect(recast(10, host, 80));
            r.clamp_for(&invoke());
            assert!(r.effects.is_empty(), "{host:?}");
        }
        // Empty requests go nowhere.
        let mut r = ViewResponse::default().effect(recast(0, "h", 80));
        r.clamp_for(&invoke());
        assert!(r.effects.is_empty());
    }

    #[test]
    fn effects_exist_only_in_the_answer_to_a_deliberate_event() {
        let answer = || {
            let mut m = ViewModel::new(4, vec![PaneModel::list(vec![line(MAX_CELL_BYTES + 9)])]);
            m.actions = vec![ActionDecl::new("Bad", "x")];
            ViewResponse::model(m)
                .effect(ViewEffect::Notify("hello".to_owned()))
                .effect(recast(10, "shop.test", 443))
        };
        for passive in [
            ViewEvent::Opened,
            ViewEvent::Closed,
            ViewEvent::Select { pane: 0, row: 3 },
        ] {
            assert!(!passive.allows_effects());
            let mut r = answer();
            assert_eq!(r.clamp_for(&passive), 2, "{passive:?}");
            assert!(r.effects.is_empty(), "{passive:?}");
            // The model still arrives, clamped.
            let m = r.model.as_ref().unwrap();
            assert!(m.within_limits());
            assert!(m.actions.is_empty());
        }
        for deliberate in [
            ViewEvent::Activate { pane: 0, row: 3 },
            invoke(),
            ViewEvent::Input {
                pane: 0,
                text: "x".to_owned(),
            },
        ] {
            assert!(deliberate.allows_effects());
            let mut r = answer();
            assert_eq!(r.clamp_for(&deliberate), 0);
            assert_eq!(r.effects.len(), 2);
            assert!(r.within_limits());
        }
        // Only a selection may be replaced by a newer one.
        assert!(!ViewEvent::Select { pane: 0, row: 1 }.must_arrive());
        assert!(invoke().must_arrive());
        assert!(ViewEvent::Activate { pane: 0, row: 1 }.must_arrive());
        assert!(ViewEvent::Opened.must_arrive() && ViewEvent::Closed.must_arrive());
    }

    #[test]
    fn events_are_cut_before_they_are_sent() {
        let mut bad = ViewEvent::Invoke {
            action: ActionId("app.quit".to_owned()),
        };
        assert!(!bad.clamp());
        let mut input = ViewEvent::Input {
            pane: 0,
            text: "é".repeat(MAX_INPUT_BYTES),
        };
        assert!(input.clamp());
        let ViewEvent::Input { text, .. } = &input else {
            panic!("input");
        };
        assert_eq!(text.len(), MAX_INPUT_BYTES);
        assert!(invoke().clamp());
    }

    /// QA-2534: spans without text are dropped, so a text pane cannot hold
    /// thirty-two of them per one-byte line.
    #[test]
    fn empty_spans_are_dropped() {
        let hollow = || {
            let mut l = StyledLine::plain("a");
            for _ in 0..(MAX_SPANS - 2) {
                l = l.then("", StyleRole::Warn);
            }
            l.then("b", StyleRole::Code)
        };
        let mut m = ViewModel::new(
            1,
            vec![
                PaneModel::list(vec![hollow()]),
                PaneModel::text(vec![hollow(); 2000]),
                PaneModel::key_value(vec![("k".to_owned(), hollow())]),
                PaneModel::table(vec![Column::new("c")], vec![vec![hollow()]]),
            ],
        );
        m.status = Some(hollow());
        assert!(!m.within_limits());
        m.clamp();
        assert!(m.within_limits());
        let spans = |l: &StyledLine| l.spans.len();
        let PaneModel::Text {
            lines, truncated, ..
        } = &m.panes[1]
        else {
            panic!("text");
        };
        assert_eq!(lines.len(), 2000);
        assert!(lines.iter().all(|l| spans(l) == 2 && l.text() == "ab"));
        // Nothing the user could see was cut.
        assert_eq!(*truncated, None);
        assert_eq!(m.status.as_ref().map(spans), Some(2));
        // Zero-width text is text: it is bounded by the byte caps like any
        // other, and shown as escapes by the front end.
        let zw = "\u{200b}".repeat(400);
        let mut m = ViewModel::new(1, vec![PaneModel::list(vec![StyledLine::plain(zw)])]);
        m.clamp();
        assert!(m.panes[0].len() == 1 && m.within_limits());
        let PaneModel::List { rows, .. } = &m.panes[0] else {
            panic!("list");
        };
        assert!(rows[0].len() <= MAX_CELL_BYTES);
    }

    fn any_effect() -> impl Strategy<Value = ViewEffect> {
        prop_oneof![
            ".{0,300}".prop_map(ViewEffect::Notify),
            (0usize..64, ".{0,40}", any::<u16>(), any::<bool>()).prop_map(
                |(n, host, port, tls)| ViewEffect::SendToRecast(RecastRequest {
                    request: vec![b'x'; n],
                    host,
                    port,
                    tls,
                })
            ),
            any::<i64>().prop_map(|id| ViewEffect::OpenExchange(HistoryId(id))),
            (".{0,200}", 0usize..300).prop_map(|(t, d)| finding(&t, d)),
        ]
    }

    fn any_event() -> impl Strategy<Value = ViewEvent> {
        prop_oneof![
            Just(ViewEvent::Opened),
            Just(ViewEvent::Closed),
            (any::<usize>(), any::<usize>())
                .prop_map(|(pane, row)| ViewEvent::Select { pane, row }),
            (any::<usize>(), any::<usize>())
                .prop_map(|(pane, row)| ViewEvent::Activate { pane, row }),
            ".{0,40}".prop_map(|id| ViewEvent::Invoke {
                action: ActionId(id)
            }),
            (any::<usize>(), ".{0,60}").prop_map(|(pane, text)| ViewEvent::Input { pane, text }),
        ]
    }

    fn any_role() -> impl Strategy<Value = StyleRole> {
        prop_oneof![
            Just(StyleRole::Plain),
            Just(StyleRole::Muted),
            Just(StyleRole::Error),
            Just(StyleRole::Code),
        ]
    }

    fn any_line() -> impl Strategy<Value = StyledLine> {
        // Any Unicode text, sometimes far over the cell cap.
        let text = prop_oneof![
            4 => ".{0,12}",
            1 => ".{0,12}".prop_map(|s| s.repeat(120)),
        ];
        proptest::collection::vec((text, any_role()), 0..40).prop_map(|spans| StyledLine {
            spans: spans
                .into_iter()
                .map(|(t, r)| StyledSpan::new(t, r))
                .collect(),
        })
    }

    fn any_pane() -> impl Strategy<Value = PaneModel> {
        let title = proptest::option::of(".{0,40}");
        prop_oneof![
            (title.clone(), proptest::collection::vec(any_line(), 0..12)).prop_map(
                |(title, rows)| PaneModel::List {
                    title,
                    rows,
                    truncated: None
                }
            ),
            (
                title.clone(),
                proptest::collection::vec(".{0,20}", 0..20),
                proptest::collection::vec(proptest::collection::vec(any_line(), 0..20), 0..6)
            )
                .prop_map(|(title, headers, rows)| PaneModel::Table {
                    title,
                    columns: headers.into_iter().map(Column::new).collect(),
                    rows,
                    truncated: None
                }),
            (title.clone(), proptest::collection::vec(any_line(), 0..12)).prop_map(
                |(title, lines)| PaneModel::Text {
                    title,
                    lines,
                    truncated: None
                }
            ),
            (
                title.clone(),
                proptest::collection::vec((".{0,30}", any_line()), 0..12)
            )
                .prop_map(|(title, pairs)| PaneModel::KeyValue {
                    title,
                    pairs,
                    truncated: None
                }),
            (title, ".{0,60}").prop_map(|(title, kind)| PaneModel::Unsupported { title, kind }),
        ]
    }

    fn any_model() -> impl Strategy<Value = ViewModel> {
        (
            any::<u64>(),
            proptest::collection::vec(any_pane(), 0..7),
            proptest::collection::vec((".{0,80}", ".{0,80}", any::<bool>()), 0..40),
            proptest::option::of(any_line()),
        )
            .prop_map(|(rev, panes, actions, status)| ViewModel {
                rev,
                panes,
                actions: actions
                    .into_iter()
                    .map(|(id, label, enabled)| ActionDecl {
                        id: ActionId(id),
                        label: label.clone(),
                        enabled,
                        reason: Some(label),
                    })
                    .collect(),
                status,
                ..ViewModel::default()
            })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn clamp_never_panics_and_always_fits(mut model in any_model()) {
            let before = model.clone();
            model.clamp();
            prop_assert!(model.within_limits());
            prop_assert_eq!(model.rev, before.rev);
            // Idempotent: a second clamp changes nothing.
            let once = model.clone();
            model.clamp();
            prop_assert_eq!(&model, &once);
            // A model already within the limits loses nothing.
            if before.within_limits() {
                prop_assert_eq!(&model, &before);
            }
        }

        #[test]
        fn a_response_clamp_never_panics_and_always_fits(
            model in proptest::option::of(any_model()),
            effects in proptest::collection::vec(any_effect(), 0..20),
            event in any_event(),
        ) {
            let mut response = ViewResponse { model, effects };
            let before = response.clone();
            let dropped = response.clamp_for(&event);
            prop_assert!(response.within_limits());
            prop_assert_eq!(dropped + response.effects.len(), before.effects.len());
            prop_assert!(event.allows_effects() || response.effects.is_empty());
            prop_assert_eq!(response.model.is_some(), before.model.is_some());
            // Idempotent.
            let once = response.clone();
            prop_assert_eq!(response.clamp_for(&event), 0);
            prop_assert_eq!(&response, &once);
            // Within the limits already, for an event that allows effects:
            // nothing is lost.
            if before.within_limits() && event.allows_effects() {
                prop_assert_eq!(&response, &before);
            }
        }

        #[test]
        fn cuts_land_on_char_boundaries(text in ".{0,300}", max in 0usize..700) {
            let mut s = text.clone();
            let cut = cut_bytes(&mut s, max);
            prop_assert!(s.len() <= max);
            prop_assert!(text.starts_with(&s));
            prop_assert_eq!(cut, s.len() != text.len());
            let mut c = text.clone();
            cut_chars(&mut c, max);
            prop_assert!(c.chars().count() <= max);
            prop_assert!(text.starts_with(&c));
        }
    }
}
