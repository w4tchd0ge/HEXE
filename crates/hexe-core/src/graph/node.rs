//! Graph nodes: the typed, derived entities of the entity graph (§4).
//!
//! A node is **never** a new source of truth. Its [`NodeId`] keys back into a
//! stored row (a history transaction, an asset host/service, a finding) or is
//! itself the key (a param name, a cookie name, a JWT string). The derivation
//! layer ([`super::Graph`]) turns ids into labelled [`Node`]s and typed edges
//! on demand.

use std::fmt;

use crate::findings::FindingId;
use crate::history::HistoryId;

/// The kind of a graph node (§4). One variant per spec node type, plus the
/// request/transaction node and the session grouping node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NodeKind {
    /// A request/response transaction (a history row).
    Request,
    /// A host (nmap host, or a host seen in traffic).
    Host,
    /// An open port / service on a host.
    Service,
    /// A discovered endpoint (ffuf/sitemap path on an origin).
    Endpoint,
    /// A query/body parameter **name**.
    ParamName,
    /// A query/body parameter **value** (distinct from its name, §4).
    ParamValue,
    /// A cookie (by name).
    Cookie,
    /// A decoded JWT.
    Jwt,
    /// A credential (from nxc / the project's credentials).
    Cred,
    /// A finding.
    Finding,
    /// An insertion point on a request.
    InsertionPoint,
    /// A session / flow grouping (`session_id`).
    Session,
}

impl NodeKind {
    /// A short, stable, lowercase tag.
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::Host => "host",
            Self::Service => "service",
            Self::Endpoint => "endpoint",
            Self::ParamName => "param",
            Self::ParamValue => "value",
            Self::Cookie => "cookie",
            Self::Jwt => "jwt",
            Self::Cred => "cred",
            Self::Finding => "finding",
            Self::InsertionPoint => "point",
            Self::Session => "session",
        }
    }

    /// A human-readable singular label.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Request => "Request",
            Self::Host => "Host",
            Self::Service => "Service",
            Self::Endpoint => "Endpoint",
            Self::ParamName => "Param",
            Self::ParamValue => "Param value",
            Self::Cookie => "Cookie",
            Self::Jwt => "JWT",
            Self::Cred => "Credential",
            Self::Finding => "Finding",
            Self::InsertionPoint => "Insertion point",
            Self::Session => "Session",
        }
    }

    /// Every kind, in a stable facet order.
    pub const ALL: [Self; 12] = [
        Self::Host,
        Self::Service,
        Self::Endpoint,
        Self::Request,
        Self::ParamName,
        Self::ParamValue,
        Self::Cookie,
        Self::Jwt,
        Self::Cred,
        Self::Finding,
        Self::InsertionPoint,
        Self::Session,
    ];
}

/// A typed handle to a node. Carries enough of the key to re-query the store;
/// never a bare `i64`, because node identity is `(kind, key)` across the
/// subsystems of the one engagement store (menu-layout §7.4).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NodeId {
    /// A history transaction by row id.
    Request(HistoryId),
    /// A host by (lowercased) name or address.
    Host(String),
    /// An open port on a host.
    Service {
        /// Host name/address.
        host: String,
        /// Port.
        port: u16,
    },
    /// A discovered endpoint: an origin (`scheme://host[:port]`) + path.
    Endpoint {
        /// `scheme://host[:port]`.
        origin: String,
        /// Request path (as stored).
        path: String,
    },
    /// A parameter name.
    ParamName(String),
    /// A parameter value, keyed with its name so two params with the same
    /// value stay distinct nodes.
    ParamValue {
        /// Param name.
        name: String,
        /// Param value.
        value: String,
    },
    /// A cookie by name.
    Cookie(String),
    /// A decoded JWT, keyed by the raw token string.
    Jwt(String),
    /// A credential, keyed by an opaque key the caller chose (e.g. the
    /// credential id, or `user@host`).
    Cred(String),
    /// A finding.
    Finding(FindingId),
    /// An insertion point: a request plus the point's taxonomy label.
    InsertionPoint {
        /// The request the point is on.
        request: HistoryId,
        /// The taxonomy label (`param.value`, `header:Host`, …).
        taxonomy: String,
    },
    /// A session / flow grouping.
    Session(String),
}

impl NodeId {
    /// This id's node kind.
    pub fn kind(&self) -> NodeKind {
        match self {
            Self::Request(_) => NodeKind::Request,
            Self::Host(_) => NodeKind::Host,
            Self::Service { .. } => NodeKind::Service,
            Self::Endpoint { .. } => NodeKind::Endpoint,
            Self::ParamName(_) => NodeKind::ParamName,
            Self::ParamValue { .. } => NodeKind::ParamValue,
            Self::Cookie(_) => NodeKind::Cookie,
            Self::Jwt(_) => NodeKind::Jwt,
            Self::Cred(_) => NodeKind::Cred,
            Self::Finding(_) => NodeKind::Finding,
            Self::InsertionPoint { .. } => NodeKind::InsertionPoint,
            Self::Session(_) => NodeKind::Session,
        }
    }

    /// The host this node is anchored to, if any — used for scope checks.
    pub fn anchor_host(&self) -> Option<&str> {
        match self {
            Self::Host(h) | Self::Service { host: h, .. } => Some(h),
            _ => None,
        }
    }
}

/// A derived, labelled node ready to show. Built on demand from a [`NodeId`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// The typed handle.
    pub id: NodeId,
    /// Primary display label (e.g. `POST /api/login`, `shop.example`).
    pub label: String,
    /// Optional secondary detail (e.g. `200 · shop.example`, `alg=none`).
    pub detail: Option<String>,
}

impl Node {
    /// A node with just a label.
    pub fn new(id: NodeId, label: impl Into<String>) -> Self {
        Self {
            id,
            label: label.into(),
            detail: None,
        }
    }

    /// A node with a label and a secondary detail line.
    pub fn with_detail(id: NodeId, label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            id,
            label: label.into(),
            detail: Some(detail.into()),
        }
    }

    /// This node's kind.
    pub fn kind(&self) -> NodeKind {
        self.id.kind()
    }
}

impl fmt::Display for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}
