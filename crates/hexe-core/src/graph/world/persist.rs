//! Which components are persisted, and how (design 9).
//!
//! Almost everything in a world is derived from the project's stores and is
//! rebuilt, never saved. A component type opts in to being saved by
//! implementing [`Persistent`]: a schema [`Persistent::VERSION`] and JSON
//! through serde. The [`PersistRegistry`] is the name → code table the
//! overlay ([`crate::graph::overlay`]) reads rows with. Dynamic components
//! (`plugin.*`) are always persisted, as their JSON value, with
//! [`DYN_VERSION`].
//!
//! Pure: this module only turns values into text and back. The SQLite side
//! is `graph::overlay`.

use std::any::TypeId;
use std::collections::HashMap;

use serde::de::DeserializeOwned;
use serde::Serialize;

use super::commands::{Commands, Target};
use super::component::{Component, RegistryError, DYN_NAMESPACE};
use super::entity::EntityId;
use super::World;

/// The schema version dynamic (`plugin.*`) component rows are written with.
pub const DYN_VERSION: u32 = 1;

/// A component that is saved with the project.
pub trait Persistent: Component + Serialize + DeserializeOwned {
    /// The schema version of this type's JSON. A stored row with a newer
    /// version is left alone (never read, never rewritten).
    const VERSION: u32;

    /// Checks a value read from a file (sizes, counts). A value that fails
    /// is cut by [`Self::normalise`] when loaded; one that still fails is
    /// treated like one that does not deserialise.
    fn check(&self) -> Result<(), &'static str> {
        Ok(())
    }

    /// Brings a value within what [`Self::check`] accepts before it is
    /// written, so a row this build saves always reads back (a value the
    /// world holds over a cap is saved cut to it). Default: nothing.
    fn normalise(&mut self) {}
}

/// How one persistent component type is read and written.
#[derive(Clone, Copy)]
pub struct PersistEntry {
    name: &'static str,
    version: u32,
    ty: TypeId,
    check: fn(&str) -> Result<(), String>,
    load: fn(&str, Target, &mut Commands) -> Result<(), String>,
    save: fn(&World, EntityId) -> Option<String>,
}

impl std::fmt::Debug for PersistEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PersistEntry")
            .field("name", &self.name)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

fn parse<C: Persistent>(json: &str) -> Result<C, String> {
    // serde_json bounds its own recursion, so hostile nesting is an error.
    let mut value: C = serde_json::from_str(json).map_err(|e| e.to_string())?;
    if value.check().is_err() {
        // 5.14 (EG5b, QA-EG5b-1/2): a row of the current version with
        // valid JSON that is only over the caps (more than 256 tags, a
        // note over 16 KiB) is not frozen: "over-cap values are cut when
        // loaded", exactly as `normalise` cuts them on save, and the next
        // write saves the cut value. Only what `normalise` cannot bring
        // within the caps is refused (and the row frozen).
        value.normalise();
        value.check().map_err(str::to_owned)?;
    }
    Ok(value)
}

fn check_json<C: Persistent>(json: &str) -> Result<(), String> {
    parse::<C>(json).map(|_| ())
}

fn load_json<C: Persistent>(
    json: &str,
    target: Target,
    commands: &mut Commands,
) -> Result<(), String> {
    // A stored row joins whatever the entity already holds (another row
    // of the same entity, under an alias key) as an entity merge would.
    commands.absorb(target, parse::<C>(json)?);
    Ok(())
}

fn save_json<C: Persistent>(world: &World, id: EntityId) -> Option<String> {
    let value = world.get::<C>(id)?;
    if value.check().is_ok() {
        return serde_json::to_string(value).ok();
    }
    // Saved as it would be read back: a row that failed `check` on the
    // next load would be frozen, and every later write of it refused.
    let mut value = value.clone();
    value.normalise();
    serde_json::to_string(&value).ok()
}

impl PersistEntry {
    /// The component's name.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The schema version this build writes and the newest it reads.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Checks that `json` is a value of this type.
    pub fn check(&self, json: &str) -> Result<(), String> {
        (self.check)(json)
    }

    /// Queues the value in `json` for `target`, joined to a value it already
    /// has through [`Component::absorb`](super::Component::absorb).
    pub fn load(&self, json: &str, target: Target, commands: &mut Commands) -> Result<(), String> {
        (self.load)(json, target, commands)
    }

    /// The JSON of `id`'s value, if it has the component.
    pub fn save(&self, world: &World, id: EntityId) -> Option<String> {
        (self.save)(world, id)
    }
}

/// The persistent component types, by name.
#[derive(Debug, Clone, Default)]
pub struct PersistRegistry {
    by_name: HashMap<&'static str, PersistEntry>,
}

impl PersistRegistry {
    /// An empty table.
    pub fn new() -> Self {
        Self::default()
    }

    /// The built-in persistent components (`tags` and `note`): the ones
    /// the built-in component modules registered as persistent.
    pub fn builtin() -> Self {
        super::components::registry().persist().clone()
    }

    /// Adds `C`. Registering it again is a no-op; a second type under the
    /// same name, or a name in the dynamic namespace, is refused.
    pub fn register<C: Persistent>(&mut self) -> Result<(), RegistryError> {
        let ty = TypeId::of::<C>();
        match self.by_name.get(C::NAME) {
            Some(entry) if entry.ty == ty => return Ok(()),
            Some(_) => return Err(RegistryError::DuplicateName(C::NAME)),
            None => {}
        }
        if is_dynamic(C::NAME) {
            return Err(RegistryError::DuplicateName(C::NAME));
        }
        self.by_name.insert(
            C::NAME,
            PersistEntry {
                name: C::NAME,
                version: C::VERSION,
                ty,
                check: check_json::<C>,
                load: load_json::<C>,
                save: save_json::<C>,
            },
        );
        Ok(())
    }

    /// The entry of the component named `name`.
    pub fn get(&self, name: &str) -> Option<&PersistEntry> {
        self.by_name.get(name)
    }

    /// True when a component named `name` is saved: a registered type or a
    /// dynamic (`plugin.*`) one.
    pub fn persists(&self, name: &str) -> bool {
        self.by_name.contains_key(name) || is_dynamic(name)
    }
}

/// True for a dynamic component name (`plugin.<something>`).
pub fn is_dynamic(name: &str) -> bool {
    name.strip_prefix(DYN_NAMESPACE)
        .is_some_and(|rest| !rest.is_empty())
}
