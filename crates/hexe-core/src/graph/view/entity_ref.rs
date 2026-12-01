//! Addressing for the world read API (EG5): [`EntityRef`].
//!
//! A world entity is addressed by its [`DurableKey`] (stable across
//! sessions; entity ids never leave the engine). What the world does not
//! hold stays addressed the old way, by its [`NodeId`]: requests, param
//! values, cookies by name, JWTs, insertion points, sessions, and the two
//! **aggregates** the old graph had: a path on an origin (the set of method
//! endpoints under it) and a project-wide param name (the set of param
//! entities with that name). A host or service whose spelling is not the
//! canonical key spelling stays a [`NodeId`] too, so a conversion never
//! loses a byte; it still resolves to the entity.
//!
//! **Ref text.** Every string the Apprentice's `node_ref` emits today parses
//! to the same node and prints back unchanged (`host:<name>`,
//! `service:<host>:<port>`, `endpoint:<origin><path>` meaning the path,
//! `param:<name>` meaning the project-wide name, `value:`, `cookie:`,
//! `jwt:`, `cred:`, `finding:`, `session:`, `point:`, `request:`). The new
//! shapes are additions that cannot clash with them:
//!
//! ```text
//! endpoint:GET https://shop.example/login   a method endpoint (an old
//!                                           endpoint ref starts with a scheme)
//! entity:<durable key>                      any other entity (a param, a
//!                                           UDP port, a plugin's entity)
//! ```

use std::fmt;
use std::str::FromStr;

use crate::assets::Proto;
use crate::findings::FindingId;
use crate::history::HistoryId;

use super::super::node::{NodeId, NodeKind};
use super::super::world::{
    DurableKey, EndpointPath, HostKey, Key, KeyError, KeyKind, Label, Method,
};

/// What the world read API is asked about.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EntityRef {
    /// A world entity, by its durable key.
    Entity(DurableKey),
    /// Anything the world does not hold as one entity, addressed the old
    /// way (requests, values, cookies by name, JWTs, insertion points,
    /// sessions, a path, a project-wide param name; a host or service in a
    /// non-canonical spelling).
    Node(NodeId),
}

/// Why a ref text did not parse.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RefError {
    /// Not `kind:key`.
    #[error("`{0}` must be `kind:key`")]
    Shape(String),
    /// An unknown kind prefix.
    #[error("unknown node kind `{0}`")]
    Kind(String),
    /// The key part did not parse.
    #[error("bad {what} `{text}`")]
    Key {
        /// What was being read.
        what: &'static str,
        /// The text (cut).
        text: String,
    },
    /// A durable key did not parse.
    #[error("bad entity key: {0}")]
    Durable(#[from] KeyError),
}

impl From<NodeId> for EntityRef {
    fn from(node: NodeId) -> Self {
        Self::from_node(node)
    }
}

impl EntityRef {
    /// The ref of an old node: an entity when the node names one in its
    /// canonical spelling, else the node itself. Total and lossless:
    /// `EntityRef::from_node(n).to_node() == Some(n)` for every `n` of the
    /// kinds that have an entity form (hosts, services, credentials,
    /// findings) and every other node.
    pub fn from_node(node: NodeId) -> Self {
        let entity = match &node {
            NodeId::Host(h) => canonical_host(h).map(DurableKey::host),
            NodeId::Service { host, port } => {
                canonical_host(host).and_then(|h| DurableKey::host(h).port(Proto::Tcp, *port).ok())
            }
            NodeId::Cred(key) => Label::new(key)
                .ok()
                .filter(|l| l.as_str() == key)
                .and_then(|l| DurableKey::new(Key::Credential(l)).ok()),
            NodeId::Finding(id) => DurableKey::new(Key::Finding(*id)).ok(),
            _ => None,
        };
        match entity {
            Some(key) => Self::Entity(key),
            None => Self::Node(node),
        }
    }

    /// The old node this ref stands for, where one exists: a host → its
    /// spelling, a TCP or UDP port → `Service`, a method endpoint → its
    /// path (`Endpoint`, scheme from the port: `https` on 443, else `http`),
    /// a param → its project-wide name, a credential, a finding. `None` for
    /// a plugin's entity.
    pub fn to_node(&self) -> Option<NodeId> {
        match self {
            Self::Node(n) => Some(n.clone()),
            Self::Entity(key) => durable_to_node(key),
        }
    }

    /// The durable key, for an entity ref.
    pub fn durable(&self) -> Option<&DurableKey> {
        match self {
            Self::Entity(k) => Some(k),
            Self::Node(_) => None,
        }
    }

    /// The old node, for a node ref.
    pub fn node(&self) -> Option<&NodeId> {
        match self {
            Self::Node(n) => Some(n),
            Self::Entity(_) => None,
        }
    }

    /// The kind word of this ref (`host`, `service`, `endpoint`, `path`,
    /// `param`, `name`, `cred`, `finding`, `plugin`, or the node kind tag).
    pub fn kind_word(&self) -> &'static str {
        match self {
            Self::Entity(k) => match k.kind() {
                KeyKind::Host => "host",
                KeyKind::Port => "service",
                KeyKind::Endpoint => "endpoint",
                KeyKind::Param => "param",
                KeyKind::Credential => "cred",
                KeyKind::Finding => "finding",
                KeyKind::Plugin => "plugin",
            },
            Self::Node(NodeId::Endpoint { .. }) => "path",
            Self::Node(NodeId::ParamName(_)) => "name",
            Self::Node(n) => n.kind().tag(),
        }
    }

    /// Parses ref text (see the module doc).
    pub fn parse(text: &str) -> Result<Self, RefError> {
        text.parse()
    }
}

/// A host spelling, when it is exactly the key's own spelling.
fn canonical_host(h: &str) -> Option<HostKey> {
    let key = HostKey::parse(h).ok()?;
    (host_text(&key) == h).then_some(key)
}

/// A host key's plain spelling (no `ip:`/`name:` prefix).
pub(crate) fn host_text(key: &HostKey) -> String {
    match (key.ip(), key.dns_name()) {
        (Some(ip), _) => ip.to_string(),
        (None, Some(name)) => name.to_owned(),
        (None, None) => String::new(),
    }
}

/// The plain host spelling of a durable key's host (walking up).
fn durable_host(key: &DurableKey) -> Option<String> {
    match key.key() {
        Key::Host(h) => Some(host_text(h)),
        _ => durable_host(key.parent()?),
    }
}

/// `https` on 443, else `http` (a scheme is in no key).
fn scheme_for(port: u16) -> &'static str {
    if port == 443 {
        "https"
    } else {
        "http"
    }
}

/// `scheme://host[:port]`, the default port of the scheme left out, an IPv6
/// address bracketed.
pub(crate) fn origin_of(host: &str, port: u16) -> String {
    let scheme = scheme_for(port);
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    if (scheme == "https" && port == 443) || (scheme == "http" && port == 80) {
        format!("{scheme}://{host}")
    } else {
        format!("{scheme}://{host}:{port}")
    }
}

/// The port number of a durable key's port (walking up).
fn durable_port(key: &DurableKey) -> Option<u16> {
    match key.key() {
        Key::Port { number, .. } => Some(number.get()),
        _ => durable_port(key.parent()?),
    }
}

fn durable_to_node(key: &DurableKey) -> Option<NodeId> {
    match key.key() {
        Key::Host(h) => Some(NodeId::Host(host_text(h))),
        Key::Port { number, .. } => Some(NodeId::Service {
            host: durable_host(key)?,
            port: number.get(),
        }),
        Key::Endpoint { path, .. } => {
            let port = durable_port(key)?;
            Some(NodeId::Endpoint {
                origin: origin_of(&durable_host(key)?, port),
                path: path.as_str().to_owned(),
            })
        }
        Key::Param { location, name, .. } => Some(NodeId::ParamName(
            super::super::world::components::param::display_name(*location, name),
        )),
        Key::Credential(l) => Some(NodeId::Cred(l.as_str().to_owned())),
        Key::Finding(id) => Some(NodeId::Finding(*id)),
        Key::Plugin { .. } => None,
    }
}

/// The old `node_ref` text of a node (identical to
/// `apprentice::tools::node_ref`).
fn node_text(id: &NodeId) -> String {
    match id {
        NodeId::Request(h) => format!("request:{}", h.0),
        NodeId::Host(h) => format!("host:{h}"),
        NodeId::Service { host, port } => format!("service:{host}:{port}"),
        NodeId::ParamName(n) => format!("param:{n}"),
        NodeId::ParamValue { name, value } => format!("value:{name}={value}"),
        NodeId::Cookie(c) => format!("cookie:{c}"),
        NodeId::Jwt(t) => format!("jwt:{t}"),
        NodeId::Cred(k) => format!("cred:{k}"),
        NodeId::Finding(f) => format!("finding:{f}"),
        NodeId::Session(s) => format!("session:{s}"),
        NodeId::Endpoint { origin, path } => format!("endpoint:{origin}{path}"),
        NodeId::InsertionPoint { request, taxonomy } => {
            format!("point:{}:{taxonomy}", request.0)
        }
    }
}

impl fmt::Display for EntityRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Node(n) => f.write_str(&node_text(n)),
            Self::Entity(key) => match key.key() {
                Key::Host(_) | Key::Credential(_) | Key::Finding(_) => match durable_to_node(key) {
                    Some(n) => f.write_str(&node_text(&n)),
                    None => write!(f, "entity:{key}"),
                },
                Key::Port {
                    proto: Proto::Tcp,
                    number,
                    ..
                } => match durable_host(key) {
                    Some(h) => write!(f, "service:{h}:{number}"),
                    None => write!(f, "entity:{key}"),
                },
                Key::Endpoint { method, path, .. } => {
                    match (durable_host(key), durable_port(key)) {
                        (Some(h), Some(p)) => write!(
                            f,
                            "endpoint:{} {}{}",
                            method.as_str(),
                            origin_of(&h, p),
                            path.as_str()
                        ),
                        _ => write!(f, "entity:{key}"),
                    }
                }
                _ => write!(f, "entity:{key}"),
            },
        }
    }
}

/// Splits `scheme://authority` from the path that follows it.
fn split_url(url: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme.is_empty() {
        return None;
    }
    let cut = rest.find('/').unwrap_or(rest.len());
    let origin_len = scheme.len() + 3 + cut;
    Some((url.get(..origin_len)?, url.get(origin_len..)?))
}

/// Host and port of `scheme://host[:port]` (the scheme's default port when
/// none is written).
pub(crate) fn origin_parts(origin: &str) -> Option<(String, u16)> {
    let (scheme, authority) = origin.split_once("://")?;
    let default = match scheme.to_ascii_lowercase().as_str() {
        "https" => 443,
        "http" => 80,
        _ => return None,
    };
    if let Some(rest) = authority.strip_prefix('[') {
        let (h, tail) = rest.split_once(']')?;
        let port = match tail.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None if tail.is_empty() => default,
            None => return None,
        };
        return Some((h.to_owned(), port));
    }
    match authority.rsplit_once(':') {
        Some((h, p)) => Some((h.to_owned(), p.parse().ok()?)),
        None => Some((authority.to_owned(), default)),
    }
}

fn bad(what: &'static str, text: &str) -> RefError {
    RefError::Key {
        what,
        text: text.chars().take(64).collect(),
    }
}

/// `endpoint:` text: a method endpoint (`GET https://…/p`) or a path
/// (`https://…/p`, the old form).
fn parse_endpoint(rest: &str) -> Result<EntityRef, RefError> {
    if let Some((method, url)) = rest.split_once(' ') {
        if !method.contains("://") {
            let m = Method::new(method.as_bytes());
            if m.as_str() != method {
                return Err(bad("method", method));
            }
            let (origin, path) = split_url(url).ok_or_else(|| bad("endpoint URL", url))?;
            let (host, port) = origin_parts(origin).ok_or_else(|| bad("origin", origin))?;
            let host = HostKey::parse(&host)?;
            let path = if path.is_empty() { "/" } else { path };
            let key = DurableKey::host(host)
                .port(Proto::Tcp, port)?
                .endpoint(m, EndpointPath::new(path.as_bytes())?)?;
            return Ok(EntityRef::Entity(key));
        }
    }
    let (origin, path) = split_url(rest).ok_or_else(|| bad("endpoint", rest))?;
    Ok(EntityRef::Node(NodeId::Endpoint {
        origin: origin.to_owned(),
        path: path.to_owned(),
    }))
}

impl FromStr for EntityRef {
    type Err = RefError;

    fn from_str(s: &str) -> Result<Self, RefError> {
        let (kind, rest) = s
            .split_once(':')
            .ok_or_else(|| RefError::Shape(s.to_owned()))?;
        let node = match kind {
            "entity" => return Ok(Self::Entity(rest.parse::<DurableKey>()?)),
            "endpoint" => return parse_endpoint(rest),
            "request" => NodeId::Request(HistoryId(
                rest.parse::<i64>().map_err(|_| bad("request id", rest))?,
            )),
            // As `parse_node_ref`: the host is lower-cased.
            "host" => NodeId::Host(rest.to_ascii_lowercase()),
            "service" => {
                let (host, port) = rest
                    .rsplit_once(':')
                    .ok_or_else(|| bad("service (host:port)", rest))?;
                NodeId::Service {
                    host: host.to_ascii_lowercase(),
                    port: port.parse().map_err(|_| bad("port", port))?,
                }
            }
            "param" => NodeId::ParamName(rest.to_owned()),
            "value" => {
                let (name, value) = rest
                    .split_once('=')
                    .ok_or_else(|| bad("value (name=value)", rest))?;
                NodeId::ParamValue {
                    name: name.to_owned(),
                    value: value.to_owned(),
                }
            }
            "cookie" => NodeId::Cookie(rest.to_owned()),
            "jwt" => NodeId::Jwt(rest.to_owned()),
            "cred" => NodeId::Cred(rest.to_owned()),
            "finding" => NodeId::Finding(
                rest.parse::<FindingId>()
                    .map_err(|_| bad("finding id", rest))?,
            ),
            "session" => NodeId::Session(rest.to_owned()),
            "point" => {
                let (id, taxonomy) = rest
                    .split_once(':')
                    .ok_or_else(|| bad("point (id:taxonomy)", rest))?;
                NodeId::InsertionPoint {
                    request: HistoryId(id.parse::<i64>().map_err(|_| bad("request id", id))?),
                    taxonomy: taxonomy.to_owned(),
                }
            }
            other => return Err(RefError::Kind(other.chars().take(32).collect())),
        };
        Ok(Self::from_node(node))
    }
}

/// The node kind an entity ref's old form has (`None` for a plugin's).
pub fn ref_node_kind(r: &EntityRef) -> Option<NodeKind> {
    r.to_node().map(|n| n.kind())
}
