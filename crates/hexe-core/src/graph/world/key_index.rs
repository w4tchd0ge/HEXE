//! The key → entity index (design 5.5): several keys (aliases) may resolve
//! to one entity, and a parent knows the child keys that embed its id, which
//! is what caps, cascading despawn and entity merge walk.

use std::collections::HashMap;

use super::entity::EntityId;
use super::key::{EntityKey, Key, KeyKind, ParamLocation};

/// A parameter key's project-wide name: whether it is a cookie, and the
/// name as [`super::components::param::display_name`] spells it.
type ParamNameKey = (bool, String);

/// Resolves keys to entities and back.
#[derive(Debug, Default, Clone)]
pub struct KeyIndex {
    by_key: HashMap<EntityKey, EntityId>,
    keys_of: HashMap<EntityId, Vec<EntityKey>>,
    children: HashMap<EntityId, Vec<EntityKey>>,
    /// Parameter keys by their project-wide name, in insertion order (the
    /// `param:<name>` lookup reads only the matches, never every param).
    param_names: HashMap<ParamNameKey, Vec<EntityKey>>,
}

/// The project-wide name of a parameter key, `None` for any other key.
fn param_name_of(key: &EntityKey) -> Option<ParamNameKey> {
    match key {
        Key::Param { location, name, .. } => Some((
            *location == ParamLocation::Cookie,
            super::components::param::display_name(*location, name),
        )),
        _ => None,
    }
}

impl KeyIndex {
    /// The entity `key` resolves to.
    pub fn get(&self, key: &EntityKey) -> Option<EntityId> {
        self.by_key.get(key).copied()
    }

    /// Every key of `id`, in the order they were added.
    pub fn keys(&self, id: EntityId) -> &[EntityKey] {
        self.keys_of.get(&id).map_or(&[], Vec::as_slice)
    }

    /// The entity's primary key: its smallest, so the choice does not depend
    /// on insertion order (a host's address sorts before its names).
    pub fn primary(&self, id: EntityId) -> Option<&EntityKey> {
        self.keys(id).iter().min()
    }

    /// The kind of `id`, read from its keys (all of one kind).
    pub fn kind_of(&self, id: EntityId) -> Option<KeyKind> {
        self.keys(id).first().map(EntityKey::kind)
    }

    /// The child keys that sit under `parent`.
    pub fn children(&self, parent: EntityId) -> &[EntityKey] {
        self.children.get(&parent).map_or(&[], Vec::as_slice)
    }

    /// Number of keys.
    pub fn len(&self) -> usize {
        self.by_key.len()
    }

    /// True when no key is stored.
    pub fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }

    /// The entities of the parameter keys named `name` (cookies when
    /// `cookie`, else every other location), each once, in the order their
    /// first such key was added. O(matches).
    pub fn params_named(&self, cookie: bool, name: &str) -> Vec<EntityId> {
        let mut out: Vec<EntityId> = Vec::new();
        let Some(keys) = self.param_names.get(&(cookie, name.to_owned())) else {
            return out;
        };
        for key in keys {
            if let Some(id) = self.by_key.get(key) {
                if !out.contains(id) {
                    out.push(*id);
                }
            }
        }
        out
    }

    /// Every `(key, entity)` pair, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = (&EntityKey, EntityId)> {
        self.by_key.iter().map(|(k, id)| (k, *id))
    }

    /// Points `key` at `id`. The caller has checked `key` is not held.
    pub(super) fn insert(&mut self, key: EntityKey, id: EntityId) {
        if self.by_key.insert(key.clone(), id).is_some() {
            // Re-pointing an existing key would leave it in the old owner's
            // list; callers remove first. Keep the index consistent anyway.
            for keys in self.keys_of.values_mut() {
                keys.retain(|k| k != &key);
            }
        } else {
            if let Some(parent) = key.parent() {
                self.children.entry(*parent).or_default().push(key.clone());
            }
            if let Some(name) = param_name_of(&key) {
                self.param_names.entry(name).or_default().push(key.clone());
            }
        }
        self.keys_of.entry(id).or_default().push(key);
    }

    /// Forgets `key`, returning the entity it resolved to.
    pub(super) fn remove(&mut self, key: &EntityKey) -> Option<EntityId> {
        let id = self.by_key.remove(key)?;
        if let Some(keys) = self.keys_of.get_mut(&id) {
            keys.retain(|k| k != key);
            if keys.is_empty() {
                self.keys_of.remove(&id);
            }
        }
        if let Some(parent) = key.parent() {
            if let Some(siblings) = self.children.get_mut(parent) {
                siblings.retain(|k| k != key);
                if siblings.is_empty() {
                    self.children.remove(parent);
                }
            }
        }
        if let Some(name) = param_name_of(key) {
            if let Some(named) = self.param_names.get_mut(&name) {
                named.retain(|k| k != key);
                if named.is_empty() {
                    self.param_names.remove(&name);
                }
            }
        }
        Some(id)
    }

    /// Forgets every key of `id` and returns them.
    pub(super) fn take_entity(&mut self, id: EntityId) -> Vec<EntityKey> {
        let keys = self.keys(id).to_vec();
        for key in &keys {
            self.remove(key);
        }
        keys
    }

    /// Detaches and returns the child keys under `parent`. They still
    /// resolve: the caller removes or re-points each.
    pub(super) fn take_children(&mut self, parent: EntityId) -> Vec<EntityKey> {
        self.children.remove(&parent).unwrap_or_default()
    }
}
