//! What kinds of world data changed, in a compact, bounded form
//! ([`ComponentMask`], design 5.6 "To the TUI").
//!
//! The engine folds every applied [`ChangeLog`] into one mask and hands it
//! to the UI with the graph-changed notice; a view holds a second mask of
//! what its content depends on and re-asks its query only when the two
//! [intersect](ComponentMask::intersects). No entity id ever crosses: a
//! mask names component names and relation kinds, plus one flag for
//! entities that appeared, went away or merged.
//!
//! **Bounded.** At most [`MAX_MASK_COMPONENTS`] names and
//! [`MAX_MASK_RELATIONS`] relation kinds; one more turns the mask into
//! [`ComponentMask::everything`] (which intersects every non-empty mask),
//! never a longer list. A rebuild of the world is "everything" too.

use super::world::{ChangeLog, CompName, Component, GraphChange, RelKind};

/// Most component names a mask lists before it becomes "everything".
pub const MAX_MASK_COMPONENTS: usize = 64;
/// Most relation kinds a mask lists before it becomes "everything".
pub const MAX_MASK_RELATIONS: usize = 32;

/// A set of component names and relation kinds, plus an "entities" flag
/// (an entity added, removed, merged or given a new key), or "everything".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComponentMask {
    /// Every kind of data (a rebuild, or a list past its cap).
    all: bool,
    /// Entities appeared, went away, merged or gained a key.
    entities: bool,
    /// Component names, sorted, no duplicates.
    components: Vec<CompName>,
    /// Relation kinds, sorted, no duplicates.
    relations: Vec<RelKind>,
}

impl ComponentMask {
    /// An empty mask: nothing changed (or nothing is depended on).
    pub fn new() -> Self {
        Self::default()
    }

    /// The mask that names every kind of data.
    pub fn everything() -> Self {
        Self {
            all: true,
            ..Self::default()
        }
    }

    /// True when the mask names nothing.
    pub fn is_empty(&self) -> bool {
        !self.all && !self.entities && self.components.is_empty() && self.relations.is_empty()
    }

    /// True when the mask names every kind of data.
    pub fn is_everything(&self) -> bool {
        self.all
    }

    /// True when the entities flag is set (or the mask is "everything").
    pub fn has_entities(&self) -> bool {
        self.all || self.entities
    }

    /// True when component `name` is in the mask (or it is "everything").
    pub fn has_component(&self, name: &str) -> bool {
        self.all
            || self
                .components
                .binary_search_by(|c| c.as_str().cmp(name))
                .is_ok()
    }

    /// True when relation kind `kind` is in the mask (or it is "everything").
    pub fn has_relation(&self, kind: &RelKind) -> bool {
        self.all || self.relations.binary_search(kind).is_ok()
    }

    /// The listed component names (empty for "everything").
    pub fn components(&self) -> &[CompName] {
        &self.components
    }

    /// The listed relation kinds (empty for "everything").
    pub fn relations(&self) -> &[RelKind] {
        &self.relations
    }

    /// Adds the entities flag (builder form).
    #[must_use]
    pub fn with_entities(mut self) -> Self {
        self.add_entities();
        self
    }

    /// Adds typed component `C` (builder form).
    #[must_use]
    pub fn with<C: Component>(mut self) -> Self {
        self.add_component(&CompName::of::<C>());
        self
    }

    /// Adds component `name` (builder form). A name a component could not
    /// carry (see [`CompName::new`]) is ignored: nothing can change it.
    #[must_use]
    pub fn with_component(mut self, name: &str) -> Self {
        if let Ok(name) = CompName::new(name) {
            self.add_component(&name);
        }
        self
    }

    /// Adds relation kind `kind` (builder form).
    #[must_use]
    pub fn with_relation(mut self, kind: RelKind) -> Self {
        self.add_relation(&kind);
        self
    }

    /// Sets the entities flag.
    pub fn add_entities(&mut self) {
        if !self.all {
            self.entities = true;
        }
    }

    /// Adds one component name; past [`MAX_MASK_COMPONENTS`] the mask
    /// becomes "everything".
    pub fn add_component(&mut self, name: &CompName) {
        if self.all {
            return;
        }
        if let Err(at) = self.components.binary_search(name) {
            if self.components.len() >= MAX_MASK_COMPONENTS {
                self.saturate();
            } else {
                self.components.insert(at, name.clone());
            }
        }
    }

    /// Adds one relation kind; past [`MAX_MASK_RELATIONS`] the mask
    /// becomes "everything".
    pub fn add_relation(&mut self, kind: &RelKind) {
        if self.all {
            return;
        }
        if let Err(at) = self.relations.binary_search(kind) {
            if self.relations.len() >= MAX_MASK_RELATIONS {
                self.saturate();
            } else {
                self.relations.insert(at, kind.clone());
            }
        }
    }

    /// Adds what one change touched.
    pub fn note_change(&mut self, change: &GraphChange) {
        match change {
            GraphChange::EntityAdded(_)
            | GraphChange::EntityRemoved(_)
            | GraphChange::EntityMerged { .. } => self.add_entities(),
            GraphChange::ComponentSet { component, .. }
            | GraphChange::ComponentRemoved { component, .. } => self.add_component(component),
            GraphChange::RelationAdded(rel) | GraphChange::RelationRemoved(rel) => {
                self.add_relation(&rel.kind);
            }
        }
    }

    /// Adds what one applied batch touched. A new alias key counts as an
    /// entity change (identity moved); a batch that moved the version
    /// without a listed change does too, so no change goes unannounced.
    pub fn note_log(&mut self, log: &ChangeLog) {
        for change in log.changes() {
            self.note_change(change);
        }
        if !log.aliased().is_empty() || (log.changed() && log.changes().is_empty()) {
            self.add_entities();
        }
    }

    /// Adds everything `other` names.
    pub fn union(&mut self, other: &ComponentMask) {
        if other.all {
            self.saturate();
            return;
        }
        if other.entities {
            self.add_entities();
        }
        for name in &other.components {
            self.add_component(name);
        }
        for kind in &other.relations {
            self.add_relation(kind);
        }
    }

    /// True when the two masks share any kind of data. "Everything"
    /// intersects every non-empty mask; an empty mask intersects nothing.
    pub fn intersects(&self, other: &ComponentMask) -> bool {
        if self.is_empty() || other.is_empty() {
            return false;
        }
        if self.all || other.all {
            return true;
        }
        (self.entities && other.entities)
            || sorted_overlap(&self.components, &other.components)
            || sorted_overlap(&self.relations, &other.relations)
    }

    /// Turns the mask into "everything".
    fn saturate(&mut self) {
        *self = Self::everything();
    }
}

/// True when two sorted, duplicate-free slices share an element (a merge
/// walk: no allocation).
fn sorted_overlap<T: Ord>(a: &[T], b: &[T]) -> bool {
    let (mut i, mut j) = (0, 0);
    while let (Some(x), Some(y)) = (a.get(i), b.get(j)) {
        match x.cmp(y) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => return true,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::world::components::{Note, Port, Service};
    use crate::graph::world::{Commands, HostKey, World};

    fn name(i: usize) -> String {
        format!("plugin.t.c{i}")
    }

    #[test]
    fn empty_intersects_nothing_and_everything_intersects_the_rest() {
        let empty = ComponentMask::new();
        let all = ComponentMask::everything();
        let port = ComponentMask::new().with::<Port>();
        assert!(empty.is_empty() && !all.is_empty());
        assert!(!empty.intersects(&all) && !all.intersects(&empty));
        assert!(all.intersects(&port) && port.intersects(&all));
        assert!(all.has_component("anything") && all.has_entities());
    }

    #[test]
    fn masks_meet_on_a_shared_component_relation_or_the_entities_flag() {
        let shows = ComponentMask::new()
            .with::<Service>()
            .with_relation(RelKind::FoundOn);
        assert!(shows.intersects(&ComponentMask::new().with::<Service>()));
        assert!(shows.intersects(&ComponentMask::new().with_relation(RelKind::FoundOn)));
        assert!(!shows.intersects(&ComponentMask::new().with::<Port>()));
        assert!(!shows.intersects(&ComponentMask::new().with_entities()));
        let structural = shows.clone().with_entities();
        assert!(structural.intersects(&ComponentMask::new().with_entities()));
        assert!(!ComponentMask::new()
            .with_relation(RelKind::Contains)
            .intersects(&ComponentMask::new().with_relation(RelKind::Reflects)));
    }

    #[test]
    fn a_long_list_saturates_to_everything() {
        let mut mask = ComponentMask::new();
        for i in 0..MAX_MASK_COMPONENTS {
            mask = mask.with_component(&name(i));
        }
        assert!(!mask.is_everything());
        assert_eq!(mask.components().len(), MAX_MASK_COMPONENTS);
        // The same names again change nothing.
        mask = mask.with_component(&name(0));
        assert!(!mask.is_everything());
        mask = mask.with_component(&name(MAX_MASK_COMPONENTS));
        assert!(mask.is_everything());
        assert!(mask.components().is_empty(), "no list kept");
        let mut rel = ComponentMask::new();
        for i in 0..=MAX_MASK_RELATIONS {
            let kind = RelKind::parse(&format!("plugin:plugin.t.r{i}"));
            rel.add_relation(&kind.unwrap_or(RelKind::Contains));
        }
        assert!(rel.is_everything());
    }

    #[test]
    fn invalid_names_are_ignored_and_union_is_a_set_union() {
        assert!(ComponentMask::new().with_component("Not A Name").is_empty());
        let mut a = ComponentMask::new().with::<Port>();
        a.union(&ComponentMask::new().with::<Service>().with_entities());
        assert!(a.has_component(Port::NAME) && a.has_component(Service::NAME));
        assert!(a.has_entities());
        a.union(&ComponentMask::everything());
        assert!(a.is_everything());
    }

    #[test]
    fn a_change_log_names_what_it_changed() {
        let mut world = World::default();
        let mut commands = Commands::new();
        let host = commands.host(HostKey::parse("shop.example").unwrap());
        commands.set(host, Note::new("hello"));
        let log = world.apply(commands);
        let mut mask = ComponentMask::new();
        mask.note_log(&log);
        assert!(mask.has_entities());
        assert!(mask.has_component(Note::NAME));
        assert!(!mask.has_component(Service::NAME));
        // A quiet batch adds nothing.
        let quiet = world.apply(Commands::new());
        let mut none = ComponentMask::new();
        none.note_log(&quiet);
        assert!(none.is_empty());
    }
}
