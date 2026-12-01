//! Graph edges: the typed relations between nodes (§4).
//!
//! Edges are **derived**, never stored as an adjacency list: each is a
//! column/foreign-key read or a bounded query over the one store
//! (`parent_id`/`origin_ref`/`session_id`, `entries_host_port`, the finding
//! origin, the parsed request). "finding → request is just one edge type."

use super::node::Node;

/// A bounded count: either the exact number, or "at least N" when the
/// derivation query hit its cap and did not scan the whole store. Keeps a
/// pivot over a 100k-row store from hanging the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Count {
    /// The exact count (the query returned fewer rows than its cap).
    Exact(usize),
    /// At least this many (the cap was reached; more may exist).
    AtLeast(usize),
}

impl Default for Count {
    fn default() -> Self {
        Self::Exact(0)
    }
}

impl Count {
    /// The lower-bound number.
    pub fn value(self) -> usize {
        match self {
            Self::Exact(n) | Self::AtLeast(n) => n,
        }
    }

    /// Whether the count was capped (the true total may be larger).
    pub fn is_capped(self) -> bool {
        matches!(self, Self::AtLeast(_))
    }

    /// `3` or `500+`, for a count chip.
    pub fn label(self) -> String {
        match self {
            Self::Exact(n) => n.to_string(),
            Self::AtLeast(n) => format!("{n}+"),
        }
    }
}

/// The kind of a typed edge. The direction is "from the standing node to the
/// neighbour".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EdgeKind {
    /// → the transaction this one is a resend/mutation **of** (`parent_id`).
    ResendOf,
    /// → a resend/mutation **of** this transaction (reverse `parent_id`).
    ResentAs,
    /// → the producer that made this row (`origin_ref`: scan step / Recast tab).
    ProducedBy,
    /// → another row the same producer made (`origin_ref` siblings).
    AlsoProduced,
    /// → the host of this request/endpoint/service.
    OnHost,
    /// → an open port / service of this host.
    HasService,
    /// → a request to this host.
    RequestTo,
    /// → a request carrying this param / cookie ("appeared in").
    AppearedIn,
    /// → a param this request carries.
    CarriesParam,
    /// → a cookie this request carries.
    CarriesCookie,
    /// → the value(s) this param name took.
    HasValue,
    /// → the JWT a cookie/header decodes as.
    DecodesAsJwt,
    /// → the finding whose origin is this request.
    HasFinding,
    /// → the request a finding's origin points at.
    FindingOf,
    /// → another row in the same session/flow (`session_id`).
    SameSession,
    /// → a credential tied to this host.
    HasCredential,
    /// → a host a credential applies to.
    AppliesToHost,
    /// → an insertion point on this request.
    HasInsertionPoint,
    /// → the param name this value belongs to.
    OfParam,
    /// → the request a node (e.g. an insertion point) sits on.
    OnRequest,
}

impl EdgeKind {
    /// A short label for the neighbour-group header / pivot row.
    pub const fn label(self) -> &'static str {
        match self {
            Self::ResendOf => "resend of",
            Self::ResentAs => "resent as",
            Self::ProducedBy => "produced by",
            Self::AlsoProduced => "also produced",
            Self::OnHost => "on host",
            Self::HasService => "open port",
            Self::RequestTo => "request to",
            Self::AppearedIn => "appeared in",
            Self::CarriesParam => "param",
            Self::CarriesCookie => "cookie",
            Self::HasValue => "value",
            Self::DecodesAsJwt => "decodes as JWT",
            Self::HasFinding => "finding",
            Self::FindingOf => "finding on",
            Self::SameSession => "same session",
            Self::HasCredential => "credential",
            Self::AppliesToHost => "applies to host",
            Self::HasInsertionPoint => "insertion point",
            Self::OfParam => "param",
            Self::OnRequest => "on request",
        }
    }
}

/// One derived edge: its kind and the neighbour node it reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    /// The relation.
    pub kind: EdgeKind,
    /// The neighbour (already labelled).
    pub to: Node,
}

impl Edge {
    /// Builds an edge.
    pub fn new(kind: EdgeKind, to: Node) -> Self {
        Self { kind, to }
    }
}

/// A group of edges of one kind off a node: the shown sample plus the bounded
/// total (so the UI can render "open port (3)" with three rows and, when
/// capped, a "500+" chip).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeGroup {
    /// The relation this group holds.
    pub kind: EdgeKind,
    /// A bounded sample of neighbours (at most the neighbour cap).
    pub edges: Vec<Edge>,
    /// The bounded total; `>= edges.len()`.
    pub total: Count,
}

impl EdgeGroup {
    /// A group whose total equals its sample length (exact).
    pub fn exact(kind: EdgeKind, edges: Vec<Edge>) -> Self {
        let total = Count::Exact(edges.len());
        Self { kind, edges, total }
    }
}

/// A node with its typed neighbours grouped by edge kind, in a stable order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Neighbors {
    /// The standing node.
    pub node: Node,
    /// Neighbour groups, in edge-kind order.
    pub groups: Vec<EdgeGroup>,
}

impl Neighbors {
    /// Total neighbour groups.
    pub fn is_empty(&self) -> bool {
        self.groups.iter().all(|g| g.edges.is_empty())
    }
}
