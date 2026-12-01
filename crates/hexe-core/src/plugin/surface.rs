//! The registration surfaces a plugin can act on.
//!
//! Three surfaces are **built** for launch:
//!
//! - [`HttpHandler`] — observe/annotate requests and responses.
//! - [`ContextMenuContributor`] — contribute context-menu items (declared, not
//!   drawn — I2 renders them).
//! - [`PassiveCheck`] — inspect an observed exchange and emit findings.
//!
//! The scanner **Detector** and active-check surfaces are *reserved* (their
//! metadata is defined in [`super::scanner`]; the scanner engine is
//! post-launch).
//!
//! Every surface is object-safe (so native Rust and the Rhai bridge both
//! implement it) and carries a [`SurfaceMeta`] with the boundary version.

use crate::findings::Severity;
use crate::http::{HttpMessage, Span};

use super::{ApiVersion, PluginContext, Source};

/// Static metadata every surface registration carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceMeta {
    /// Stable, namespaced id (`vendor.name.surface`).
    pub id: String,
    /// Human-readable name for the Extensions tab (I2).
    pub name: String,
    /// The boundary version this surface was built against.
    pub api_version: ApiVersion,
}

impl SurfaceMeta {
    /// Metadata at the current [`API_VERSION`](super::API_VERSION).
    pub fn current(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            api_version: super::API_VERSION,
        }
    }
}

/// How prominent an annotation or note is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoteLevel {
    /// Informational.
    Info,
    /// A warning worth a tester's attention.
    Warn,
}

/// A byte-range annotation a plugin attaches to a message (rule 2: the raw
/// bytes are never mutated; this is a read-time overlay).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotation {
    /// Byte range into the message's raw buffer.
    pub span: Span,
    /// Short label shown on the overlay.
    pub label: String,
    /// How prominent it is.
    pub level: NoteLevel,
}

/// What an [`HttpHandler`] observed. Observe/annotate only — no rewrite at
/// launch (raw bytes stay authoritative).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HttpOutcome {
    /// Byte-range overlays for the message.
    pub annotations: Vec<Annotation>,
    /// Free-form notes for the status area / Extensions tab.
    pub notes: Vec<String>,
}

impl HttpOutcome {
    /// True if the handler reported nothing.
    pub fn is_empty(&self) -> bool {
        self.annotations.is_empty() && self.notes.is_empty()
    }
}

/// Observe or annotate requests/responses flowing through the proxy and the
/// request engine. Read-only on the bytes.
pub trait HttpHandler: Send + Sync {
    /// Surface metadata.
    fn meta(&self) -> &SurfaceMeta;

    /// Called with a request (as captured or about to be sent).
    fn on_request(&self, _request: &HttpMessage, _cx: &PluginContext) -> HttpOutcome {
        HttpOutcome::default()
    }

    /// Called with a completed request/response pair.
    fn on_response(
        &self,
        _request: &HttpMessage,
        _response: &HttpMessage,
        _cx: &PluginContext,
    ) -> HttpOutcome {
        HttpOutcome::default()
    }
}

/// Which pane/tool a context menu was raised in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MenuSurface {
    /// A request pane.
    Request,
    /// A response pane.
    Response,
    /// A history/list row.
    ListRow,
}

/// The current text selection, if any, when a context menu was raised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    /// Byte range into the message's raw buffer.
    pub span: Span,
    /// The selected bytes (copied; may be lossy text elsewhere).
    pub bytes: Vec<u8>,
}

/// The context a [`ContextMenuContributor`] decides against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuContext {
    /// Which pane raised the menu.
    pub surface: MenuSurface,
    /// The current selection, if any.
    pub selection: Option<Selection>,
}

/// A menu item a plugin *declares* (I2 renders and routes it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    /// Plugin-local item id (passed back to [`ContextMenuContributor::invoke`]).
    pub id: String,
    /// The label shown in the menu.
    pub label: String,
}

/// An effect a plugin asks the host to perform when a menu item is invoked.
///
/// These are the engine→TUI "declared UI surface" holds that I2 renders; the
/// engine never performs terminal I/O itself.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PluginEffect {
    /// Show a transient notice.
    Notice(String),
    /// Put bytes on the clipboard.
    CopyToClipboard(Vec<u8>),
    /// Open the Transmuter preloaded with these bytes.
    OpenTransmuter(Vec<u8>),
    /// Emit a finding draft.
    Finding(PluginFinding),
}

/// Add actions to the right-click / keyboard context menus, declared against
/// the core model.
pub trait ContextMenuContributor: Send + Sync {
    /// Surface metadata.
    fn meta(&self) -> &SurfaceMeta;

    /// Items to offer for `cx` (empty = contribute nothing here).
    fn items(&self, cx: &MenuContext) -> Vec<MenuItem>;

    /// Perform the effect(s) for an invoked item.
    fn invoke(&self, _item_id: &str, _cx: &MenuContext) -> Vec<PluginEffect> {
        Vec::new()
    }
}

/// One observed request/response pair a [`PassiveCheck`] inspects.
#[derive(Debug, Clone, Copy)]
pub struct ObservedExchange<'a> {
    /// The request.
    pub request: &'a HttpMessage,
    /// The response, if one was observed.
    pub response: Option<&'a HttpMessage>,
    /// Which tool observed it.
    pub source: Source,
}

/// Which side of an exchange a finding points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FindingSide {
    /// The request.
    Request,
    /// The response.
    Response,
}

/// A finding a plugin raises. A tester promotes it to a
/// [`findings::Finding`](crate::findings); the plugin never writes findings
/// directly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginFinding {
    /// Short title.
    pub title: String,
    /// Severity (reuses the findings model).
    pub severity: Severity,
    /// Markdown detail: what, where, why.
    pub detail: String,
    /// Which side the highlight is on.
    pub side: FindingSide,
    /// Byte range to highlight, if any.
    pub span: Option<Span>,
}

/// A passive scanner check contributed by a plugin: read-only over one observed
/// exchange, never sends.
pub trait PassiveCheck: Send + Sync {
    /// Surface metadata.
    fn meta(&self) -> &SurfaceMeta;

    /// Inspect one exchange; return zero or more findings. No `net`, no `oast`.
    fn inspect(&self, exchange: &ObservedExchange<'_>, cx: &PluginContext) -> Vec<PluginFinding>;
}
