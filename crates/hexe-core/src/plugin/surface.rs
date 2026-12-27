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
use crate::net::Target;
use crate::scope::Scope;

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

/// One observed exchange as the scanner's passive runner hands it to a
/// [`PassiveCheck::observe`] (SC2): the [`ObservedExchange`] parts plus
/// where it went and the project's passive settings.
#[derive(Debug, Clone, Copy)]
pub struct PassiveInput<'a> {
    /// The request.
    pub request: &'a HttpMessage,
    /// The response, if one was observed.
    pub response: Option<&'a HttpMessage>,
    /// Which tool observed it.
    pub source: Source,
    /// Where it was sent (the connection target).
    pub target: &'a Target,
    /// Origins the project trusts (`[scanner] trusted_origins`).
    pub trusted_origins: &'a [String],
    /// The project's scope, for a built-in check that reads a URL of
    /// another page out of the row (`None`: nobody asked, as in unit tests).
    pub(crate) scope: Option<&'a Scope>,
}

impl<'a> PassiveInput<'a> {
    /// True when `url` is absolute and the scope does not include it (one
    /// that cannot be read is not included). The runner answers for the
    /// row's own target only, not for the pages its headers name.
    pub(crate) fn names_page_out_of_scope(&self, url: &[u8]) -> bool {
        let Some(scope) = self.scope else {
            return false;
        };
        let url = String::from_utf8_lossy(url);
        url.contains("://") && !scope.url_in_scope(url.trim())
    }

    /// The [`ObservedExchange`] view of this input.
    pub fn exchange(&self) -> ObservedExchange<'a> {
        ObservedExchange {
            request: self.request,
            response: self.response,
            source: self.source,
        }
    }
}

/// What a [`PassiveCheck::observe`] reports: a [`PluginFinding`] with the
/// grade and dedup identity the scanner's issue book needs (SC2).
#[derive(Debug, Clone, PartialEq)]
pub struct PassiveHit {
    /// The check id the issue is filed under; `None`: the surface's id.
    pub check_id: Option<String>,
    /// Short title (never the secret a check found: mask it first).
    pub title: String,
    /// Severity.
    pub severity: Severity,
    /// Confidence `0.0..=1.0`.
    pub confidence: f64,
    /// Detail text (masked like the title).
    pub detail: String,
    /// The evidence: byte ranges on either side of the exchange.
    pub spans: Vec<(FindingSide, Span)>,
    /// What makes this flaw distinct on its host (a cookie name, a
    /// parameter, a secret's hash); `None`: one issue per host.
    pub item: Option<String>,
    /// The flaw is per path (template) as well as per host.
    pub per_path: bool,
}

/// The confidence a plain [`PluginFinding`] is filed with (firm).
pub const PLUGIN_FINDING_CONFIDENCE: f64 = 0.7;

impl PassiveHit {
    /// A hit with `title`, `severity` and `confidence`, no evidence yet.
    pub fn new(title: impl Into<String>, severity: Severity, confidence: f64) -> Self {
        Self {
            check_id: None,
            title: title.into(),
            severity,
            confidence: if confidence.is_finite() {
                confidence.clamp(0.0, 1.0)
            } else {
                0.0
            },
            detail: String::new(),
            spans: Vec::new(),
            item: None,
            per_path: false,
        }
    }

    /// Files the hit under `check_id`.
    #[must_use]
    pub fn check(mut self, check_id: impl Into<String>) -> Self {
        self.check_id = Some(check_id.into());
        self
    }

    /// Sets the detail text.
    #[must_use]
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    /// Adds an evidence span.
    #[must_use]
    pub fn span(mut self, side: FindingSide, span: Span) -> Self {
        self.spans.push((side, span));
        self
    }

    /// Sets the dedup item.
    #[must_use]
    pub fn item(mut self, item: impl Into<String>) -> Self {
        self.item = Some(item.into());
        self
    }

    /// Makes the flaw per path template.
    #[must_use]
    pub fn per_path(mut self) -> Self {
        self.per_path = true;
        self
    }
}

impl From<PluginFinding> for PassiveHit {
    fn from(f: PluginFinding) -> Self {
        let mut hit = PassiveHit::new(f.title.clone(), f.severity, PLUGIN_FINDING_CONFIDENCE)
            .detail(f.detail);
        if let Some(span) = f.span {
            hit = hit.span(f.side, span);
        }
        // Distinct findings of one plugin stay distinct issues.
        hit.item(f.title)
    }
}

/// A passive scanner check contributed by a plugin: read-only over one observed
/// exchange, never sends.
pub trait PassiveCheck: Send + Sync {
    /// Surface metadata.
    fn meta(&self) -> &SurfaceMeta;

    /// Inspect one exchange; return zero or more findings. No `net`, no `oast`.
    fn inspect(&self, exchange: &ObservedExchange<'_>, cx: &PluginContext) -> Vec<PluginFinding>;

    /// The scanner's passive runner calls this (SC2): the exchange with its
    /// target, answered with graded hits for the issue book. The default
    /// files every [`inspect`](Self::inspect) finding as a firm hit; a
    /// check that knows its confidence or dedup identity overrides it.
    fn observe(&self, input: &PassiveInput<'_>, cx: &PluginContext) -> Vec<PassiveHit> {
        self.inspect(&input.exchange(), cx)
            .into_iter()
            .map(PassiveHit::from)
            .collect()
    }
}
