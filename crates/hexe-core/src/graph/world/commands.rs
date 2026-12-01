//! The [`Commands`] buffer (design 5.6): writers never touch storage, they
//! queue commands, and [`super::World::apply`] runs them in push order.
//!
//! A command names its entity by a [`Target`]: an [`EntityId`] the writer
//! already holds, or the [`Handle`] of an upsert pushed earlier in the same
//! buffer, so "upsert this host, then set a component on it" needs no round
//! trip.

use std::any::TypeId;
use std::fmt;

use serde_json::Value;

use super::change::RejectReason;
use super::component::{CompName, Component};
use super::entity::EntityId;
use super::key::{EndpointPath, EntityKey, HostKey, Key, Method, ParamLocation, ParamName};
use super::key_text::DurableKey;
use super::relation::RelKind;
use super::stores::Stores;
use crate::assets::Proto;
use std::num::NonZeroU16;

/// The entity an upsert of this buffer will resolve to at apply time.
/// Only meaningful for the buffer that issued it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Handle(u32);

impl Handle {
    /// Position in the buffer's handle table.
    pub(super) fn slot(self) -> usize {
        self.0 as usize
    }
}

/// The entity a command acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    /// An entity the writer already knows.
    Id(EntityId),
    /// The entity an earlier upsert in the same buffer resolves to.
    Handle(Handle),
}

impl From<EntityId> for Target {
    fn from(id: EntityId) -> Self {
        Self::Id(id)
    }
}

impl From<Handle> for Target {
    fn from(handle: Handle) -> Self {
        Self::Handle(handle)
    }
}

/// A key whose parent is a command target.
pub type KeySpec = Key<Target>;

impl From<EntityKey> for KeySpec {
    fn from(key: EntityKey) -> Self {
        let mapped: Result<KeySpec, std::convert::Infallible> =
            key.try_map_parent(|id| Ok(Target::Id(id)));
        match mapped {
            Ok(spec) => spec,
            Err(never) => match never {},
        }
    }
}

/// A queued typed `set`: merges the value into slot `index`'s component and
/// says whether the stored value changed.
pub(super) type SetOp = Box<dyn FnOnce(&mut Stores, u32) -> Result<bool, RejectReason> + Send>;

/// One queued mutation.
pub(super) enum Command {
    Upsert {
        spec: KeySpec,
        handle: Handle,
    },
    Set {
        target: Target,
        name: &'static str,
        op: SetOp,
    },
    SetDyn {
        target: Target,
        name: CompName,
        value: Value,
    },
    Remove {
        target: Target,
        ty: TypeId,
        name: &'static str,
    },
    RemoveDyn {
        target: Target,
        name: CompName,
    },
    Relate {
        from: Target,
        kind: RelKind,
        to: Target,
    },
    Unrelate {
        from: Target,
        kind: RelKind,
        to: Target,
    },
    AddAlias {
        target: Target,
        spec: KeySpec,
    },
    Merge {
        from: Target,
        into: Target,
    },
    Despawn {
        target: Target,
    },
}

impl Command {
    /// The command's name, for `Debug`.
    fn label(&self) -> &'static str {
        match self {
            Self::Upsert { .. } => "upsert",
            Self::Set { .. } => "set",
            Self::SetDyn { .. } => "set_dyn",
            Self::Remove { .. } => "remove",
            Self::RemoveDyn { .. } => "remove_dyn",
            Self::Relate { .. } => "relate",
            Self::Unrelate { .. } => "unrelate",
            Self::AddAlias { .. } => "add_alias",
            Self::Merge { .. } => "merge",
            Self::Despawn { .. } => "despawn",
        }
    }
}

/// An ordered buffer of mutations for one [`super::World::apply`].
#[derive(Default)]
pub struct Commands {
    pub(super) list: Vec<Command>,
    pub(super) handles: u32,
    /// Positions in `list` where the buffer may be split ([`Self::cut`]).
    cuts: Vec<usize>,
}

/// A position in a [`Commands`] buffer to roll back to (see
/// [`Commands::rollback`]).
#[derive(Debug, Clone, Copy)]
pub(super) struct Checkpoint {
    len: usize,
    handles: u32,
    cuts: usize,
}

impl fmt::Debug for Commands {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.list.iter().map(Command::label))
            .finish()
    }
}

impl Commands {
    /// An empty buffer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of queued commands.
    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// True when nothing is queued.
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Marks a place where the buffer may be split into separate batches
    /// ([`Self::into_chunks`]): a writer with a long list (a re-mark of
    /// every entity) calls it between units so no single `apply` is long.
    /// **A handle must not be used across a cut**: in a later batch it
    /// resolves to nothing and its command is skipped.
    pub fn cut(&mut self) {
        if self.cuts.last() != Some(&self.list.len()) && !self.list.is_empty() {
            self.cuts.push(self.list.len());
        }
    }

    /// The buffer as batches of about `limit` commands, split only at
    /// [`Self::cut`] marks (so a batch may run over `limit`, and a buffer
    /// without marks stays whole). Applying them in order gives the same
    /// world as applying the buffer.
    pub fn into_chunks(mut self, limit: usize) -> Vec<Commands> {
        let limit = limit.max(1);
        if self.list.len() <= limit || self.cuts.is_empty() {
            self.cuts.clear();
            return vec![self];
        }
        let handles = self.handles;
        let mut out = Vec::new();
        let mut current: Vec<Command> = Vec::new();
        let mut cuts = std::mem::take(&mut self.cuts).into_iter().peekable();
        for (at, command) in self.list.into_iter().enumerate() {
            let mut boundary = false;
            while cuts.peek().is_some_and(|cut| *cut <= at) {
                cuts.next();
                boundary = true;
            }
            if boundary && current.len() >= limit {
                out.push(Commands {
                    list: std::mem::take(&mut current),
                    handles,
                    cuts: Vec::new(),
                });
            }
            current.push(command);
        }
        if !current.is_empty() {
            out.push(Commands {
                list: current,
                handles,
                cuts: Vec::new(),
            });
        }
        out
    }

    /// Where the buffer ends now.
    pub(super) fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            len: self.list.len(),
            handles: self.handles,
            cuts: self.cuts.len(),
        }
    }

    /// Drops everything pushed since `mark` (a system that panicked half
    /// way leaves nothing behind).
    pub(super) fn rollback(&mut self, mark: Checkpoint) {
        self.list.truncate(mark.len);
        self.handles = mark.handles;
        self.cuts.truncate(mark.cuts);
    }

    /// Finds the entity `key` names, creating it if there is none
    /// (idempotent). A child key also relates parent → child (`Contains`).
    pub fn upsert(&mut self, key: impl Into<KeySpec>) -> Handle {
        let handle = Handle(self.handles);
        self.handles = self.handles.saturating_add(1);
        self.list.push(Command::Upsert {
            spec: key.into(),
            handle,
        });
        handle
    }

    /// Upserts a host.
    pub fn host(&mut self, host: HostKey) -> Handle {
        self.upsert(KeySpec::Host(host))
    }

    /// Upserts a port of `host`.
    pub fn port(&mut self, host: impl Into<Target>, proto: Proto, number: NonZeroU16) -> Handle {
        self.upsert(KeySpec::Port {
            host: host.into(),
            proto,
            number,
        })
    }

    /// Upserts an endpoint of `port`.
    pub fn endpoint(
        &mut self,
        port: impl Into<Target>,
        method: Method,
        path: EndpointPath,
    ) -> Handle {
        self.upsert(KeySpec::Endpoint {
            port: port.into(),
            method,
            path,
        })
    }

    /// Upserts a parameter of `endpoint`.
    pub fn param(
        &mut self,
        endpoint: impl Into<Target>,
        location: ParamLocation,
        name: ParamName,
    ) -> Handle {
        self.upsert(KeySpec::Param {
            endpoint: endpoint.into(),
            location,
            name,
        })
    }

    /// Upserts the entity a durable key names, and every parent on the way.
    pub fn upsert_durable(&mut self, key: &DurableKey) -> Handle {
        let parent = key.parent().map(|p| Target::Handle(self.upsert_durable(p)));
        // A root key has no parent to map; `DurableKey::new` guarantees a
        // child key has one, so the fallback target is never used.
        let fallback = Target::Handle(Handle(u32::MAX));
        let spec = key.key().clone().with_parent(&parent.unwrap_or(fallback));
        self.upsert(spec)
    }

    /// Sets component `C` on `target`, merging with a stored value through
    /// [`Component::merge`]. A set that leaves the value equal is silent.
    pub fn set<C: Component>(&mut self, target: impl Into<Target>, value: C) {
        self.list.push(Command::Set {
            target: target.into(),
            name: C::NAME,
            op: Box::new(move |stores, index| Ok(stores.set(index, value)?)),
        });
    }

    /// Joins `value` into `target`'s component `C` through
    /// [`Component::absorb`]: the value belongs to an entity that turned out
    /// to be this one (a saved row found under an alias key). A user's edit
    /// is a [`Self::set`].
    pub fn absorb<C: Component>(&mut self, target: impl Into<Target>, value: C) {
        self.list.push(Command::Set {
            target: target.into(),
            name: C::NAME,
            op: Box::new(move |stores, index| Ok(stores.absorb(index, value)?)),
        });
    }

    /// Sets the dynamic component `name` on `target` (replacing its value).
    /// The size and depth caps are checked at apply.
    pub fn set_dyn(&mut self, target: impl Into<Target>, name: CompName, value: Value) {
        self.list.push(Command::SetDyn {
            target: target.into(),
            name,
            value,
        });
    }

    /// Removes component `C` from `target`.
    pub fn remove<C: Component>(&mut self, target: impl Into<Target>) {
        self.list.push(Command::Remove {
            target: target.into(),
            ty: TypeId::of::<C>(),
            name: C::NAME,
        });
    }

    /// Removes the dynamic component `name` from `target`.
    pub fn remove_dyn(&mut self, target: impl Into<Target>, name: CompName) {
        self.list.push(Command::RemoveDyn {
            target: target.into(),
            name,
        });
    }

    /// Adds the relation `from —kind→ to` (a duplicate is ignored).
    pub fn relate(&mut self, from: impl Into<Target>, kind: RelKind, to: impl Into<Target>) {
        self.list.push(Command::Relate {
            from: from.into(),
            kind,
            to: to.into(),
        });
    }

    /// Removes the relation `from —kind→ to`.
    pub fn unrelate(&mut self, from: impl Into<Target>, kind: RelKind, to: impl Into<Target>) {
        self.list.push(Command::Unrelate {
            from: from.into(),
            kind,
            to: to.into(),
        });
    }

    /// Makes `key` another key of `target`. Refused when the key already
    /// names a different entity: merge the two instead.
    pub fn add_alias(&mut self, target: impl Into<Target>, key: impl Into<KeySpec>) {
        self.list.push(Command::AddAlias {
            target: target.into(),
            spec: key.into(),
        });
    }

    /// Merges `from` into `into`: components combine through
    /// [`Component::merge`] (`from`'s value is the newer one), relations and
    /// keys are re-pointed, children with the same key merge in turn.
    pub fn merge(&mut self, from: impl Into<Target>, into: impl Into<Target>) {
        self.list.push(Command::Merge {
            from: from.into(),
            into: into.into(),
        });
    }

    /// Removes `target`, its components, keys and relations, and every
    /// entity keyed under it (a host's ports, their endpoints, …).
    pub fn despawn(&mut self, target: impl Into<Target>) {
        self.list.push(Command::Despawn {
            target: target.into(),
        });
    }
}
