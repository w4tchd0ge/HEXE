//! Every component set of a world: the typed sets behind
//! [`ErasedStorage`] in a `TypeId` map, the dynamic sets by name, and the
//! name registry that keeps the two apart (design 5.3).

use std::any::TypeId;
use std::collections::HashMap;

use serde_json::Value;

use super::component::{
    check_dyn_name, check_dyn_value, CompName, Component, ComponentRegistry, DynError,
    RegistryError,
};
use super::storage::{absorb_into, merge_into, ErasedStorage, SparseSet};

/// All component data, keyed by entity slot index.
#[derive(Default)]
pub(super) struct Stores {
    typed: HashMap<TypeId, Box<dyn ErasedStorage>>,
    dynamic: HashMap<CompName, SparseSet<Value>>,
    pub(super) registry: ComponentRegistry,
}

impl Stores {
    /// Registers `C` (see [`ComponentRegistry::register`]); a name already
    /// used by a dynamic component is refused too.
    pub(super) fn register<C: Component>(&mut self) -> Result<(), RegistryError> {
        if self.registry.contains::<C>() {
            return Ok(());
        }
        if self.dynamic.contains_key(C::NAME) {
            return Err(RegistryError::DuplicateName(C::NAME));
        }
        self.registry.register::<C>()
    }

    /// The set of `C`, if any entity ever had one.
    pub(super) fn typed<C: Component>(&self) -> Option<&SparseSet<C>> {
        self.typed
            .get(&TypeId::of::<C>())?
            .as_any()
            .downcast_ref::<SparseSet<C>>()
    }

    /// Merges `value` into slot `index`'s `C`. `Ok(true)` when it changed.
    pub(super) fn set<C: Component>(
        &mut self,
        index: u32,
        value: C,
    ) -> Result<bool, RegistryError> {
        self.put(index, value, merge_into::<C>)
    }

    /// Joins `value` into slot `index`'s `C` through [`Component::absorb`]
    /// (the value of an entity that turned out to be this one). `Ok(true)`
    /// when it changed.
    pub(super) fn absorb<C: Component>(
        &mut self,
        index: u32,
        value: C,
    ) -> Result<bool, RegistryError> {
        self.put(index, value, absorb_into::<C>)
    }

    fn put<C: Component>(
        &mut self,
        index: u32,
        value: C,
        combine: fn(&mut SparseSet<C>, u32, C) -> bool,
    ) -> Result<bool, RegistryError> {
        self.register::<C>()?;
        let storage = self
            .typed
            .entry(TypeId::of::<C>())
            .or_insert_with(|| Box::new(SparseSet::<C>::default()));
        match storage.as_any_mut().downcast_mut::<SparseSet<C>>() {
            Some(set) => Ok(combine(set, index, value)),
            // The map is keyed by `C`'s own TypeId, so the downcast holds.
            None => Ok(false),
        }
    }

    /// Removes the typed component `ty` from slot `index`.
    pub(super) fn remove(&mut self, ty: TypeId, index: u32) -> bool {
        self.typed
            .get_mut(&ty)
            .is_some_and(|s| s.remove_index(index))
    }

    /// The dynamic component `name` of slot `index`.
    pub(super) fn get_dyn(&self, name: &str, index: u32) -> Option<&Value> {
        self.dynamic.get(name)?.get(index)
    }

    /// Sets a dynamic component within the caps. `Ok(true)` when it changed.
    pub(super) fn set_dyn(
        &mut self,
        index: u32,
        name: CompName,
        value: Value,
        max_bytes: usize,
        max_depth: usize,
    ) -> Result<bool, DynError> {
        check_dyn_name(&name)?;
        if self.registry.type_of(name.as_str()).is_some() {
            return Err(DynError::TypedName(name.as_str().to_owned()));
        }
        check_dyn_value(&value, max_bytes, max_depth)?;
        let set = self.dynamic.entry(name).or_default();
        if set.get(index) == Some(&value) {
            return Ok(false);
        }
        set.insert(index, value);
        Ok(true)
    }

    /// Removes the dynamic component `name` from slot `index`.
    pub(super) fn remove_dyn(&mut self, name: &CompName, index: u32) -> bool {
        let Some(set) = self.dynamic.get_mut(name) else {
            return false;
        };
        let removed = set.remove(index).is_some();
        if set.is_empty() {
            self.dynamic.remove(name);
        }
        removed
    }

    /// Drops every component of slot `index` (despawn).
    pub(super) fn remove_all(&mut self, index: u32) {
        for storage in self.typed.values_mut() {
            storage.remove_index(index);
        }
        self.dynamic.retain(|_, set| {
            set.remove(index);
            !set.is_empty()
        });
    }

    /// Entity merge: moves every component of slot `from` onto slot `into`.
    /// A typed component combines through [`Component::absorb`] (`from`'s
    /// value is the other one). A dynamic value has no merge rule, so the
    /// survivor's wins: `from`'s is moved only when `into` has none (EG3;
    /// the overlay keeps the losing stored row, see `graph::overlay`).
    /// Returns the names whose value on `into` changed, sorted.
    pub(super) fn merge_move(&mut self, from: u32, into: u32) -> Vec<CompName> {
        let mut changed = Vec::new();
        for storage in self.typed.values_mut() {
            if storage.merge_move(from, into) {
                changed.push(CompName::from_static(storage.name()));
            }
        }
        for (name, set) in &mut self.dynamic {
            if let Some(value) = set.remove(from) {
                if set.get(into).is_none() {
                    set.insert(into, value);
                    changed.push(name.clone());
                }
            }
        }
        changed.sort();
        changed
    }

    /// True when slot `index` has the component (typed or dynamic) `name`.
    pub(super) fn has_named(&self, index: u32, name: &str) -> bool {
        match self.registry.type_of(name) {
            Some(ty) => self.typed.get(&ty).is_some_and(|s| s.contains(index)),
            None => self.get_dyn(name, index).is_some(),
        }
    }

    /// The names of every component of slot `index`, sorted.
    pub(super) fn names_of(&self, index: u32) -> Vec<CompName> {
        let mut names: Vec<CompName> = self
            .typed
            .values()
            .filter(|s| s.contains(index))
            .map(|s| CompName::from_static(s.name()))
            .collect();
        names.extend(
            self.dynamic
                .iter()
                .filter(|(_, set)| set.contains(index))
                .map(|(name, _)| name.clone()),
        );
        names.sort();
        names
    }

    /// Number of entities with the component named `name`.
    pub(super) fn count_named(&self, name: &str) -> usize {
        match self.registry.type_of(name) {
            Some(ty) => self.typed.get(&ty).map_or(0, |s| s.len()),
            None => self.dynamic.get(name).map_or(0, SparseSet::len),
        }
    }
}
