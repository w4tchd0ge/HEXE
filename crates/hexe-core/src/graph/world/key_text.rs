//! The durable, canonical text form of a key (design 5.5, persisted by the
//! overlay tables of a later phase).
//!
//! Entity ids are session-local, so a child's durable key names its parent
//! by the parent's own key. One line per kind:
//!
//! ```text
//! host:ip:10.0.0.5
//! host:name:example.com
//! port:ip:10.0.0.5/tcp/443
//! endpoint:ip:10.0.0.5/tcp/443/GET /admin/
//! param:ip:10.0.0.5/tcp/443/GET /admin/?query:id
//! cred:<credential id>
//! finding:<uuid>
//! plugin:<namespace>:<key>
//! ```
//!
//! Host names and addresses hold no `/`, a method no space, a normalised
//! path no `?`, so every form splits without quoting. Parameter names write
//! everything but printable ASCII as `\xNN`. Parsing accepts canonical text
//! only: `parse(text).to_string() == text` for everything it accepts.

use std::fmt;
use std::str::FromStr;

use super::component::CompName;
use super::key::{
    EndpointPath, HostKey, Key, KeyError, KeyKind, Label, Method, ParamLocation, ParamName,
};
use crate::assets::Proto;
use crate::findings::FindingId;

/// A key whose parents are spelled out as keys: stable across sessions.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DurableKey(Key<Box<DurableKey>>);

impl DurableKey {
    /// Wraps a key, refusing a child under a parent of the wrong kind.
    pub fn new(key: Key<Box<DurableKey>>) -> Result<Self, KeyError> {
        if let Some(parent) = key.parent() {
            let child = key.kind();
            if Some(parent.kind()) != child.parent_kind() {
                return Err(KeyError::WrongParent {
                    child,
                    parent: parent.kind(),
                });
            }
        }
        Ok(Self(key))
    }

    /// A host key.
    pub fn host(host: HostKey) -> Self {
        Self(Key::Host(host))
    }

    /// The port `proto/number` of this host key.
    pub fn port(self, proto: Proto, number: u16) -> Result<Self, KeyError> {
        Self::new(Key::port(Box::new(self), proto, number)?)
    }

    /// The endpoint `method path` of this port key.
    pub fn endpoint(self, method: Method, path: EndpointPath) -> Result<Self, KeyError> {
        Self::new(Key::Endpoint {
            port: Box::new(self),
            method,
            path,
        })
    }

    /// The parameter `location:name` of this endpoint key.
    pub fn param(self, location: ParamLocation, name: ParamName) -> Result<Self, KeyError> {
        Self::new(Key::Param {
            endpoint: Box::new(self),
            location,
            name,
        })
    }

    /// The key itself.
    pub fn key(&self) -> &Key<Box<DurableKey>> {
        &self.0
    }

    /// What sort of entity this key names.
    pub fn kind(&self) -> KeyKind {
        self.0.kind()
    }

    /// The parent key, for a child key.
    pub fn parent(&self) -> Option<&DurableKey> {
        self.0.parent().map(|p| &**p)
    }

    /// The host at the root of this key's parent chain (`None` for a
    /// credential, finding or plugin key).
    pub fn root_host(&self) -> Option<&HostKey> {
        match &self.0 {
            Key::Host(host) => Some(host),
            _ => self.parent()?.root_host(),
        }
    }

    /// The key's kind and its text below its root host (`/tcp/443/GET
    /// /admin/` for an endpoint; empty for the host itself): what stays
    /// the same when the host entity it sits under is merged into another
    /// and its primary key changes (QA-EG5-1). `None` without a host root.
    pub fn below_host(&self) -> Option<(KeyKind, String)> {
        self.root_host()?;
        struct Below<'a>(&'a DurableKey);
        impl fmt::Display for Below<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.write_body_below_host(f)
            }
        }
        Some((self.kind(), Below(self).to_string()))
    }

    /// [`Self::write_body`] with the root host left out.
    fn write_body_below_host(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Key::Host(_) => Ok(()),
            Key::Port {
                host,
                proto,
                number,
            } => {
                host.write_body_below_host(f)?;
                write!(f, "/{}/{number}", proto.as_str())
            }
            Key::Endpoint { port, method, path } => {
                port.write_body_below_host(f)?;
                write!(f, "/{} {}", method.as_str(), path.as_str())
            }
            Key::Param {
                endpoint,
                location,
                name,
            } => {
                endpoint.write_body_below_host(f)?;
                write!(f, "?{}:{}", location.as_str(), name.escaped())
            }
            _ => self.write_body(f),
        }
    }

    /// Writes the part after the kind prefix.
    fn write_body(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Key::Host(host) => write!(f, "{host}"),
            Key::Port {
                host,
                proto,
                number,
            } => {
                host.write_body(f)?;
                write!(f, "/{}/{number}", proto.as_str())
            }
            Key::Endpoint { port, method, path } => {
                port.write_body(f)?;
                write!(f, "/{} {}", method.as_str(), path.as_str())
            }
            Key::Param {
                endpoint,
                location,
                name,
            } => {
                endpoint.write_body(f)?;
                write!(f, "?{}:{}", location.as_str(), name.escaped())
            }
            Key::Credential(id) => f.write_str(id.as_str()),
            Key::Finding(id) => write!(f, "{id}"),
            Key::Plugin { namespace, key } => write!(f, "{namespace}:{}", key.as_str()),
        }
    }
}

impl fmt::Display for DurableKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prefix = match self.kind() {
            KeyKind::Host => "host",
            KeyKind::Port => "port",
            KeyKind::Endpoint => "endpoint",
            KeyKind::Param => "param",
            KeyKind::Credential => "cred",
            KeyKind::Finding => "finding",
            KeyKind::Plugin => "plugin",
        };
        write!(f, "{prefix}:")?;
        self.write_body(f)
    }
}

/// `ip:<addr>` / `name:<name>`, canonical spelling only.
fn parse_host(text: &str) -> Result<DurableKey, KeyError> {
    let host = match text.split_once(':') {
        Some(("ip", addr)) => HostKey::address(addr)?,
        Some(("name", name)) => HostKey::name(name)?,
        _ => return Err(KeyError::Malformed("host part must be ip:… or name:…")),
    };
    if host.to_string() != text {
        return Err(KeyError::Malformed("host is not in canonical form"));
    }
    Ok(DurableKey::host(host))
}

/// `<host>/<proto>/<number>` and what follows the port, if anything.
fn parse_port(text: &str) -> Result<(DurableKey, Option<&str>), KeyError> {
    let bad = KeyError::Malformed("port part must be <host>/<proto>/<number>");
    let mut parts = text.splitn(4, '/');
    let (Some(host), Some(proto), Some(number)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(bad);
    };
    let proto = Proto::parse(proto)
        .filter(|p| p.as_str() == proto)
        .ok_or(bad.clone())?;
    // `u16::from_str` takes a leading `+` and zeros; the canonical form has neither.
    let value: u16 = number.parse().map_err(|_| bad.clone())?;
    if value.to_string() != number {
        return Err(bad);
    }
    let key = parse_host(host)?.port(proto, value)?;
    Ok((key, parts.next()))
}

/// `<port>/<METHOD> <path>` and the `?…` parameter part, if any.
fn parse_endpoint(text: &str) -> Result<(DurableKey, Option<&str>), KeyError> {
    let (port, rest) = parse_port(text)?;
    let rest = rest.ok_or(KeyError::Malformed("endpoint key has no method and path"))?;
    let (method_text, tail) = rest
        .split_once(' ')
        .ok_or(KeyError::Malformed("endpoint part must be <METHOD> <path>"))?;
    let method = Method::new(method_text.as_bytes());
    if method.as_str() != method_text {
        return Err(KeyError::Malformed("method is not a valid token"));
    }
    let (path, param) = match tail.split_once('?') {
        Some((path, param)) => (path, Some(param)),
        None => (tail, None),
    };
    let key = port.endpoint(method, EndpointPath::from_canonical(path)?)?;
    Ok((key, param))
}

impl FromStr for DurableKey {
    type Err = KeyError;

    fn from_str(text: &str) -> Result<Self, KeyError> {
        let (prefix, body) = text
            .split_once(':')
            .ok_or(KeyError::Malformed("no kind prefix"))?;
        match prefix {
            "host" => parse_host(body),
            "port" => match parse_port(body)? {
                (key, None) => Ok(key),
                _ => Err(KeyError::Malformed("text after the port number")),
            },
            "endpoint" => match parse_endpoint(body)? {
                (key, None) => Ok(key),
                _ => Err(KeyError::Malformed("an endpoint path holds no '?'")),
            },
            "param" => {
                let (endpoint, param) = parse_endpoint(body)?;
                let (location, name) = param
                    .and_then(|p| p.split_once(':'))
                    .ok_or(KeyError::Malformed("param part must be ?<location>:<name>"))?;
                let location = ParamLocation::parse(location)
                    .ok_or(KeyError::Malformed("unknown parameter location"))?;
                endpoint.param(location, ParamName::from_escaped(name)?)
            }
            "cred" => Label::new(body).map(|id| Self(Key::Credential(id))),
            "finding" => {
                let id: FindingId = body
                    .parse()
                    .map_err(|_| KeyError::Malformed("finding id is not a UUID"))?;
                // Upper-case hex parses but is not the canonical spelling.
                if id.to_string() != body {
                    return Err(KeyError::Malformed("finding id is not lower-case"));
                }
                Ok(Self(Key::Finding(id)))
            }
            "plugin" => {
                let (namespace, key) = body
                    .split_once(':')
                    .ok_or(KeyError::Malformed("plugin key must be <namespace>:<key>"))?;
                let namespace = CompName::new(namespace)
                    .map_err(|_| KeyError::Malformed("plugin namespace is not a valid name"))?;
                Ok(Self(Key::plugin(namespace, key)?))
            }
            _ => Err(KeyError::Malformed("unknown kind prefix")),
        }
    }
}
