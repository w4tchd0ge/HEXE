//! Entity identity: natural keys (design 5.5).
//!
//! An entity is found by its [`EntityKey`], never by a raw string; the parts
//! of a key are normalised by the constructors in [`super::key_parts`].
//!
//! [`Key`] is generic over how a child names its parent: an [`EntityId`] in
//! the world ([`EntityKey`]), a command target in a buffer
//! ([`super::KeySpec`]), or the parent's own key in the durable text form
//! ([`super::DurableKey`]). The scheme is not part of any key: http and
//! https on one port are one port entity.

use std::num::NonZeroU16;

use super::component::CompName;
use super::entity::EntityId;
pub use super::key_parts::{
    EndpointPath, HostKey, KeyError, Label, Method, ParamLocation, ParamName, MAX_LABEL_LEN,
    MAX_METHOD_LEN, MAX_PARAM_NAME_LEN, MAX_PATH_LEN,
};
use crate::assets::Proto;
use crate::findings::FindingId;

/// What sort of entity a key names. Every entity has exactly one kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum KeyKind {
    /// A host.
    Host,
    /// A port of a host.
    Port,
    /// A method + path on a port.
    Endpoint,
    /// A parameter of an endpoint.
    Param,
    /// A project credential.
    Credential,
    /// A finding.
    Finding,
    /// A plugin's own entity.
    Plugin,
}

impl KeyKind {
    /// The kind a key of this kind must sit under, if it is a child kind.
    pub fn parent_kind(self) -> Option<Self> {
        match self {
            Self::Port => Some(Self::Host),
            Self::Endpoint => Some(Self::Port),
            Self::Param => Some(Self::Endpoint),
            _ => None,
        }
    }
}

/// A natural key; `P` is how a child names its parent (see the module doc).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key<P> {
    /// A host, by address or by name.
    Host(HostKey),
    /// A port of a host. The scheme is never part of a key.
    Port {
        /// The host it belongs to.
        host: P,
        /// Transport protocol (traffic is always TCP).
        proto: Proto,
        /// Port number (from the target, never the `Host` header).
        number: NonZeroU16,
    },
    /// A method + normalised path on a port.
    Endpoint {
        /// The port it was requested on.
        port: P,
        /// The method.
        method: Method,
        /// The normalised path.
        path: EndpointPath,
    },
    /// A parameter of an endpoint.
    Param {
        /// The endpoint that takes it.
        endpoint: P,
        /// Where it lives.
        location: ParamLocation,
        /// Its name.
        name: ParamName,
    },
    /// A project credential, by its id (never a secret).
    Credential(Label),
    /// A finding.
    Finding(FindingId),
    /// A plugin's own entity.
    Plugin {
        /// The plugin's namespace.
        namespace: CompName,
        /// The plugin's key within it.
        key: Label,
    },
}

/// A key as the world holds it: children name their parent by id.
pub type EntityKey = Key<EntityId>;

impl<P> Key<P> {
    /// A port key; port 0 is refused.
    pub fn port(host: P, proto: Proto, number: u16) -> Result<Self, KeyError> {
        let number = NonZeroU16::new(number).ok_or(KeyError::PortZero)?;
        Ok(Self::Port {
            host,
            proto,
            number,
        })
    }

    /// A credential key.
    pub fn credential(id: &str) -> Result<Self, KeyError> {
        Label::new(id).map(Self::Credential)
    }

    /// A plugin key.
    pub fn plugin(namespace: CompName, key: &str) -> Result<Self, KeyError> {
        let key = Label::new(key)?;
        Ok(Self::Plugin { namespace, key })
    }

    /// What sort of entity this key names.
    pub fn kind(&self) -> KeyKind {
        match self {
            Self::Host(_) => KeyKind::Host,
            Self::Port { .. } => KeyKind::Port,
            Self::Endpoint { .. } => KeyKind::Endpoint,
            Self::Param { .. } => KeyKind::Param,
            Self::Credential(_) => KeyKind::Credential,
            Self::Finding(_) => KeyKind::Finding,
            Self::Plugin { .. } => KeyKind::Plugin,
        }
    }

    /// The parent this key sits under, for a child key.
    pub fn parent(&self) -> Option<&P> {
        match self {
            Self::Port { host, .. } => Some(host),
            Self::Endpoint { port, .. } => Some(port),
            Self::Param { endpoint, .. } => Some(endpoint),
            _ => None,
        }
    }

    /// The same key with its parent (if any) mapped through `f`.
    pub fn try_map_parent<Q, E>(self, f: impl FnOnce(P) -> Result<Q, E>) -> Result<Key<Q>, E> {
        Ok(match self {
            Self::Host(h) => Key::Host(h),
            Self::Port {
                host,
                proto,
                number,
            } => Key::Port {
                host: f(host)?,
                proto,
                number,
            },
            Self::Endpoint { port, method, path } => Key::Endpoint {
                port: f(port)?,
                method,
                path,
            },
            Self::Param {
                endpoint,
                location,
                name,
            } => Key::Param {
                endpoint: f(endpoint)?,
                location,
                name,
            },
            Self::Credential(l) => Key::Credential(l),
            Self::Finding(id) => Key::Finding(id),
            Self::Plugin { namespace, key } => Key::Plugin { namespace, key },
        })
    }

    /// The same key under another parent (no-op for a root key).
    pub fn with_parent<Q: Clone>(self, parent: &Q) -> Key<Q> {
        let mapped: Result<Key<Q>, std::convert::Infallible> =
            self.try_map_parent(|_| Ok(parent.clone()));
        match mapped {
            Ok(key) => key,
            Err(never) => match never {},
        }
    }
}
