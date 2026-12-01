//! The [`Component`] trait, component names, the name registry and dynamic
//! (runtime-named JSON) components (design 5.3).

use std::any::TypeId;
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;

use serde_json::Value;

/// Longest component or relation name, in bytes.
pub const MAX_NAME_LEN: usize = 128;

/// Largest serialized dynamic component value (64 KiB).
pub const DYN_MAX_BYTES: usize = 64 * 1024;

/// Deepest nesting of arrays/objects in a dynamic component value.
pub const DYN_MAX_DEPTH: usize = 32;

/// A typed piece of data attached to an entity.
///
/// `Clone + PartialEq` (beyond the design's bounds) let the world tell
/// whether a `set` changed the stored value, so an unchanged set is silent.
pub trait Component: Clone + PartialEq + Send + Sync + 'static {
    /// Stable, namespaced name (`"host"`, `"seen"`); also the persisted name.
    const NAME: &'static str;

    /// Two writers set the same component: how they combine. Default: the
    /// newer value replaces the stored one.
    fn merge(&mut self, newer: Self) {
        *self = newer;
    }

    /// Two entities turned out to be one (an entity merge, or two saved rows
    /// that name one entity): how the other entity's value joins this one.
    /// Default: [`Self::merge`]. A component whose `set` replaces but whose
    /// values must both survive an entity merge (a user's [`Note`]) keeps
    /// the two apart here.
    ///
    /// [`Note`]: super::components::Note
    fn absorb(&mut self, other: Self) {
        self.merge(other);
    }
}

/// Why a name was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
    /// Empty.
    #[error("name is empty")]
    Empty,
    /// Over [`MAX_NAME_LEN`] bytes.
    #[error("name is longer than {MAX_NAME_LEN} bytes")]
    TooLong,
    /// Not `[a-z][a-z0-9._-]*`.
    #[error(
        "name must start with a lower-case letter and contain only a-z, 0-9, '.', '_' and '-'"
    )]
    BadChar,
}

/// Checks a component/relation name: `[a-z][a-z0-9._-]*`, at most
/// [`MAX_NAME_LEN`] bytes.
pub(super) fn check_name(name: &str) -> Result<(), NameError> {
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.len() > MAX_NAME_LEN {
        return Err(NameError::TooLong);
    }
    let ok = name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        });
    if ok {
        Ok(())
    } else {
        Err(NameError::BadChar)
    }
}

/// A component name: a typed component's [`Component::NAME`] or the runtime
/// name of a dynamic one (`plugin.<id>.<name>`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CompName(Cow<'static, str>);

impl CompName {
    /// A validated runtime name.
    pub fn new(name: &str) -> Result<Self, NameError> {
        check_name(name)?;
        Ok(Self(Cow::Owned(name.to_owned())))
    }

    /// The name of typed component `C` (no allocation).
    pub fn of<C: Component>() -> Self {
        Self(Cow::Borrowed(C::NAME))
    }

    /// A storage's static name.
    pub(super) fn from_static(name: &'static str) -> Self {
        Self(Cow::Borrowed(name))
    }

    /// The name as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::borrow::Borrow<str> for CompName {
    /// Lets a name-keyed map be probed with a `&str` (the derived `Hash`
    /// and `Eq` are those of the text).
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CompName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Why a component type could not be registered.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    /// Another type already owns this name.
    #[error("component name {0:?} is already registered by another type")]
    DuplicateName(&'static str),
    /// The type's `NAME` is not a valid name.
    #[error("component name {name:?} is invalid: {source}")]
    InvalidName {
        /// The offending name.
        name: &'static str,
        /// What is wrong with it.
        source: NameError,
    },
}

/// Maps component names to types and back; refuses duplicate names.
#[derive(Debug, Default, Clone)]
pub struct ComponentRegistry {
    by_name: HashMap<&'static str, TypeId>,
    by_type: HashMap<TypeId, &'static str>,
}

impl ComponentRegistry {
    /// Registers `C`. Registering the same type again is a no-op; a second
    /// type under an existing name is refused.
    pub fn register<C: Component>(&mut self) -> Result<(), RegistryError> {
        let ty = TypeId::of::<C>();
        match self.by_name.get(C::NAME) {
            Some(owner) if *owner == ty => return Ok(()),
            Some(_) => return Err(RegistryError::DuplicateName(C::NAME)),
            None => {}
        }
        check_name(C::NAME).map_err(|source| RegistryError::InvalidName {
            name: C::NAME,
            source,
        })?;
        self.by_name.insert(C::NAME, ty);
        self.by_type.insert(ty, C::NAME);
        Ok(())
    }

    /// The type registered under `name`.
    pub fn type_of(&self, name: &str) -> Option<TypeId> {
        self.by_name.get(name).copied()
    }

    /// The name `ty` is registered under.
    pub fn name_of(&self, ty: TypeId) -> Option<&'static str> {
        self.by_type.get(&ty).copied()
    }

    /// True when `C` is registered.
    pub fn contains<C: Component>(&self) -> bool {
        self.by_type.contains_key(&TypeId::of::<C>())
    }

    /// Every registered name, sorted.
    pub fn names(&self) -> Vec<&'static str> {
        let mut names: Vec<&'static str> = self.by_name.keys().copied().collect();
        names.sort_unstable();
        names
    }
}

/// Why a dynamic component value was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DynError {
    /// Serializes to more than the cap.
    #[error("dynamic component value is larger than {max} bytes")]
    TooLarge {
        /// The cap in force.
        max: usize,
    },
    /// Nested deeper than the cap.
    #[error("dynamic component value nests deeper than {max} levels")]
    TooDeep {
        /// The cap in force.
        max: usize,
    },
    /// The name belongs to a typed component.
    #[error("{0:?} is a typed component, not a dynamic one")]
    TypedName(String),
    /// The name is not under [`DYN_NAMESPACE`]. Without this a dynamic value
    /// set first under a built-in's name (`host`, `seen`) would lock that
    /// typed component out of the world for good.
    #[error("dynamic component name {0:?} must start with \"plugin.\"")]
    NotNamespaced(String),
}

/// The prefix every dynamic component name carries (`plugin.<id>.<name>`,
/// design 5.3); built-in typed names never do.
pub const DYN_NAMESPACE: &str = "plugin.";

/// A runtime-named component: what a plugin attaches to an entity.
#[derive(Debug, Clone, PartialEq)]
pub struct DynComponent {
    /// Namespaced name (`plugin.<id>.<name>`).
    pub name: CompName,
    /// The value, within [`DYN_MAX_BYTES`] and [`DYN_MAX_DEPTH`].
    pub value: Value,
}

impl DynComponent {
    /// Builds a dynamic component, refusing a name outside
    /// [`DYN_NAMESPACE`] and an oversized or over-nested value.
    pub fn new(name: CompName, value: Value) -> Result<Self, DynError> {
        check_dyn_name(&name)?;
        check_dyn_value(&value, DYN_MAX_BYTES, DYN_MAX_DEPTH)?;
        Ok(Self { name, value })
    }
}

/// Checks a dynamic component name is namespaced (see [`DYN_NAMESPACE`]).
pub(super) fn check_dyn_name(name: &CompName) -> Result<(), DynError> {
    match name.as_str().strip_prefix(DYN_NAMESPACE) {
        Some(rest) if !rest.is_empty() => Ok(()),
        _ => Err(DynError::NotNamespaced(name.as_str().to_owned())),
    }
}

/// Checks `value` against the caps. Depth first (iteratively), so the size
/// pass never recurses deeper than `max_depth`.
pub(super) fn check_dyn_value(
    value: &Value,
    max_bytes: usize,
    max_depth: usize,
) -> Result<(), DynError> {
    let mut stack: Vec<(&Value, usize)> = vec![(value, 0)];
    while let Some((v, depth)) = stack.pop() {
        let children: Box<dyn Iterator<Item = &Value> + '_> = match v {
            Value::Array(items) => Box::new(items.iter()),
            Value::Object(map) => Box::new(map.values()),
            _ => continue,
        };
        if depth >= max_depth {
            return Err(DynError::TooDeep { max: max_depth });
        }
        stack.extend(children.map(|c| (c, depth + 1)));
    }
    let mut counter = ByteCounter {
        left: max_bytes,
        over: false,
    };
    // A serializer error here is the counter's own refusal (or a map key
    // serde_json cannot write); both mean the value is not storable.
    if serde_json::to_writer(&mut counter, value).is_err() || counter.over {
        return Err(DynError::TooLarge { max: max_bytes });
    }
    Ok(())
}

/// Counts serialized bytes and stops at the cap (no buffer is built).
struct ByteCounter {
    left: usize,
    over: bool,
}

impl std::io::Write for ByteCounter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self.left.checked_sub(buf.len()) {
            Some(left) => {
                self.left = left;
                Ok(buf.len())
            }
            None => {
                self.over = true;
                Err(std::io::Error::other("dynamic component over the size cap"))
            }
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
