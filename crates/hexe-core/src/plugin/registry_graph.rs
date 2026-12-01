//! The registry's entity-graph slots (EG6): declared components and
//! relation kinds, graph systems, pivot providers, and the strikes that
//! disable a misbehaving plugin. A child of [`super`] so it shares the
//! registry's private store.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use crate::contain::contained;
use crate::graph::world::{CompName, EntityId, PivotCx, PivotProvider, RelKind, World};
use crate::graph::{Pivot, PivotAction};

use super::super::graph::{
    namespace, own_name, relation_text, Declared, GraphComponent, GraphCx, GraphPivotProvider,
    GraphRelation, GraphSystem, Interest, CUTS_PER_STRIKE, CUT_WINDOW, MAX_GRAPH_COMPONENTS,
    MAX_GRAPH_PIVOT_PROVIDERS, MAX_GRAPH_RELATIONS, MAX_GRAPH_SYSTEMS, MAX_PIVOT_ITEMS,
    MAX_PIVOT_ITEM_ID, MAX_PIVOT_LABEL, NATIVE_RUN_BUDGET, STRIKES_TO_DISABLE,
};
use super::super::surface::PluginEffect;
use super::super::PluginError;
use super::{check_api, PluginRegistry, Registrar, Registration, Slot, Surface};

/// Most effects one invoked plugin pivot may ask for.
const MAX_PIVOT_EFFECTS: usize = 32;
/// Longest component title (characters).
const MAX_TITLE: usize = 40;

/// Why the registry woke the graph runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphWake {
    /// A graph system was registered or removed: the runtime's set of
    /// workers is out of date.
    Systems,
    /// A plugin was disabled by its strikes: the Extensions tab should
    /// show the fault.
    Faulted,
}

/// Called (outside the registry lock) when the graph runtime has work.
pub(super) type GraphWaker = Arc<dyn Fn(GraphWake) + Send + Sync>;

/// A declared dynamic component.
#[derive(Debug, Clone)]
pub(super) struct ComponentDecl {
    name: CompName,
    title: Option<String>,
}

/// A registered graph system with what it reacts to.
#[derive(Clone)]
pub(super) struct SystemSlot {
    system: Arc<dyn GraphSystem>,
    interest: Arc<Interest>,
}

/// A registered pivot provider with the components it needs.
#[derive(Clone)]
pub(super) struct PivotSlot {
    provider: Arc<dyn GraphPivotProvider>,
    requires: Arc<[CompName]>,
}

/// What a plugin's graph systems did (tests, diagnostics, the fault text).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphStats {
    /// System runs.
    pub runs: u64,
    /// Strikes since the plugin was loaded or last re-enabled.
    pub strikes: u32,
    /// Operations refused by validation.
    pub refused: u64,
    /// Operations skipped because their entity was gone.
    pub missing: u64,
    /// Operations applied.
    pub applied: u64,
    /// Runs that got a resync instead of the changes.
    pub resyncs: u64,
    /// Cascade cuts caused by the plugin since one of its batches last came
    /// to rest (diagnostics only: strikes count cuts over [`CUT_WINDOW`],
    /// whatever came to rest in between).
    pub cuts_in_a_row: u32,
    /// Cascade cuts caused by the plugin, in all.
    pub cuts: u64,
    /// Why the last strike was given.
    pub last_strike: Option<String>,
}

/// The graph part of the registry's store.
#[derive(Default)]
pub(super) struct GraphSlots {
    components: Vec<Slot<ComponentDecl>>,
    relations: Vec<Slot<RelKind>>,
    systems: Vec<Slot<SystemSlot>>,
    pivots: Vec<Slot<PivotSlot>>,
    stats: HashMap<String, GraphStats>,
    /// When each plugin's not yet charged cuts within [`CUT_WINDOW`]
    /// happened (oldest first, fewer than [`CUTS_PER_STRIKE`]).
    cut_times: HashMap<String, VecDeque<Instant>>,
    waker: Option<GraphWaker>,
}

impl GraphSlots {
    /// Drops the slot `slot_id` of `surface`; true for a graph surface.
    pub(super) fn remove(&mut self, surface: Surface, slot_id: u64) -> bool {
        match surface {
            Surface::GraphComponent => self.components.retain(|s| s.slot_id != slot_id),
            Surface::GraphRelation => self.relations.retain(|s| s.slot_id != slot_id),
            Surface::GraphSystem => self.systems.retain(|s| s.slot_id != slot_id),
            Surface::GraphPivot => self.pivots.retain(|s| s.slot_id != slot_id),
            _ => return false,
        }
        true
    }

    /// Number of registered systems.
    pub(super) fn system_count(&self) -> usize {
        self.systems.len()
    }

    /// The waker, to call once the lock is released.
    pub(super) fn waker(&self) -> Option<GraphWaker> {
        self.waker.clone()
    }

    /// Forgets the strikes of `plugin` (re-enabled, reloaded, unloaded).
    pub(super) fn forgive(&mut self, plugin: &str) {
        if let Some(stats) = self.stats.get_mut(plugin) {
            stats.strikes = 0;
            stats.cuts_in_a_row = 0;
            stats.last_strike = None;
        }
        self.cut_times.remove(plugin);
    }
}

/// One enabled graph system, as the runtime drives it.
#[derive(Clone)]
pub struct GraphSystemEntry {
    /// Its registration slot (stable while it is registered).
    pub slot: u64,
    /// The plugin that registered it.
    pub plugin: String,
    pub(crate) system: Arc<dyn GraphSystem>,
    pub(crate) interest: Arc<Interest>,
}

impl std::fmt::Debug for GraphSystemEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GraphSystemEntry")
            .field("slot", &self.slot)
            .field("plugin", &self.plugin)
            .finish_non_exhaustive()
    }
}

/// True for an invisible formatting character that can make a label read
/// as something else (bidi overrides and isolates, zero-width characters,
/// the soft hyphen, the byte-order mark).
fn is_format(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
    )
}

/// Strips control and invisible formatting characters and cuts `text` to
/// `max` characters.
fn clean(text: &str, max: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control() && !is_format(*c))
        .take(max)
        .collect()
}

impl PluginRegistry {
    /// Pushes a graph slot and returns its handle (the waker runs for a
    /// system).
    fn graph_handle(&self, surface: Surface, slot_id: u64) -> Registration {
        let inner = Arc::clone(&self.inner);
        let live = Arc::clone(&self.graph_live);
        Registration::new(move || {
            let waker = {
                let mut guard = inner
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.graph.remove(surface, slot_id);
                live.store(guard.graph.system_count(), Ordering::Release);
                guard.graph.waker()
            };
            if surface == Surface::GraphSystem {
                if let Some(wake) = waker {
                    wake(GraphWake::Systems);
                }
            }
        })
    }

    /// Declares the dynamic component `plugin.<plugin_id>.<name>`.
    pub fn register_graph_component(
        &self,
        plugin_id: &str,
        name: &str,
        title: Option<&str>,
    ) -> Result<(Registration, CompName), PluginError> {
        let full = own_name(plugin_id, name).map_err(PluginError::Registration)?;
        let slot_id = {
            let mut inner = self.lock();
            let own: Vec<&Slot<ComponentDecl>> = inner
                .graph
                .components
                .iter()
                .filter(|s| s.plugin_id == plugin_id)
                .collect();
            if own.iter().any(|s| s.item.name == full) {
                return Err(PluginError::Registration(format!(
                    "component {full} is declared already"
                )));
            }
            if own.len() >= MAX_GRAPH_COMPONENTS {
                return Err(PluginError::Registration(format!(
                    "at most {MAX_GRAPH_COMPONENTS} graph components per plugin"
                )));
            }
            let slot_id = Self::next_id(&mut inner);
            inner.graph.components.push(Slot {
                slot_id,
                plugin_id: plugin_id.to_owned(),
                item: ComponentDecl {
                    name: full.clone(),
                    title: title.map(|t| clean(t, MAX_TITLE)).filter(|t| !t.is_empty()),
                },
            });
            slot_id
        };
        Ok((self.graph_handle(Surface::GraphComponent, slot_id), full))
    }

    /// Declares the relation kind `plugin.<plugin_id>.<name>`.
    pub fn register_graph_relation(
        &self,
        plugin_id: &str,
        name: &str,
    ) -> Result<(Registration, RelKind), PluginError> {
        let full = own_name(plugin_id, name).map_err(PluginError::Registration)?;
        let kind = super::super::graph::parse_relation(full.as_str())
            .ok_or_else(|| PluginError::Registration(format!("bad relation name {full}")))?;
        let slot_id = {
            let mut inner = self.lock();
            let own: Vec<&Slot<RelKind>> = inner
                .graph
                .relations
                .iter()
                .filter(|s| s.plugin_id == plugin_id)
                .collect();
            if own.iter().any(|s| s.item == kind) {
                return Err(PluginError::Registration(format!(
                    "relation {full} is declared already"
                )));
            }
            if own.len() >= MAX_GRAPH_RELATIONS {
                return Err(PluginError::Registration(format!(
                    "at most {MAX_GRAPH_RELATIONS} graph relations per plugin"
                )));
            }
            let slot_id = Self::next_id(&mut inner);
            inner.graph.relations.push(Slot {
                slot_id,
                plugin_id: plugin_id.to_owned(),
                item: kind.clone(),
            });
            slot_id
        };
        Ok((self.graph_handle(Surface::GraphRelation, slot_id), kind))
    }

    /// Registers a [`GraphSystem`]; its [`GraphSystem::interest`] is asked
    /// once, here, contained, and every name in it checked.
    pub fn register_graph_system(
        &self,
        plugin_id: &str,
        system: Arc<dyn GraphSystem>,
    ) -> Result<Registration, PluginError> {
        let (meta, interest) = contained(|| (system.meta().clone(), system.interest()))
            .map_err(|m| PluginError::Registration(format!("graph system panicked: {m}")))?;
        check_api(&meta.id, meta.api_version)?;
        let interest = Interest::resolve(&interest).map_err(|e| {
            PluginError::Registration(format!("graph system {}: bad interest: {e}", meta.id))
        })?;
        let (slot_id, waker) = {
            let mut inner = self.lock();
            let own = inner
                .graph
                .systems
                .iter()
                .filter(|s| s.plugin_id == plugin_id)
                .count();
            if own >= MAX_GRAPH_SYSTEMS {
                return Err(PluginError::Registration(format!(
                    "at most {MAX_GRAPH_SYSTEMS} graph systems per plugin"
                )));
            }
            let slot_id = Self::next_id(&mut inner);
            inner.graph.systems.push(Slot {
                slot_id,
                plugin_id: plugin_id.to_owned(),
                item: SystemSlot {
                    system,
                    interest: Arc::new(interest),
                },
            });
            self.graph_live
                .store(inner.graph.system_count(), Ordering::Release);
            (slot_id, inner.graph.waker())
        };
        if let Some(wake) = waker {
            wake(GraphWake::Systems);
        }
        Ok(self.graph_handle(Surface::GraphSystem, slot_id))
    }

    /// Registers a [`GraphPivotProvider`]; its
    /// [`GraphPivotProvider::requires`] is asked once, here, contained.
    pub fn register_graph_pivot(
        &self,
        plugin_id: &str,
        provider: Arc<dyn GraphPivotProvider>,
    ) -> Result<Registration, PluginError> {
        let (meta, requires) = contained(|| (provider.meta().clone(), provider.requires()))
            .map_err(|m| PluginError::Registration(format!("pivot provider panicked: {m}")))?;
        check_api(&meta.id, meta.api_version)?;
        let requires = requires
            .iter()
            .map(|n| CompName::new(n).map_err(|e| format!("{n:?}: {e}")))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| {
                PluginError::Registration(format!("pivot provider {}: bad component {e}", meta.id))
            })?;
        let slot_id = {
            let mut inner = self.lock();
            let own = inner
                .graph
                .pivots
                .iter()
                .filter(|s| s.plugin_id == plugin_id)
                .count();
            if own >= MAX_GRAPH_PIVOT_PROVIDERS {
                return Err(PluginError::Registration(format!(
                    "at most {MAX_GRAPH_PIVOT_PROVIDERS} graph pivot providers per plugin"
                )));
            }
            let slot_id = Self::next_id(&mut inner);
            inner.graph.pivots.push(Slot {
                slot_id,
                plugin_id: plugin_id.to_owned(),
                item: PivotSlot {
                    provider,
                    requires: requires.into(),
                },
            });
            slot_id
        };
        Ok(self.graph_handle(Surface::GraphPivot, slot_id))
    }

    /// Number of registered graph systems (an atomic read: what the world
    /// task asks on every batch, so a session without one pays nothing).
    pub fn graph_system_count(&self) -> usize {
        self.graph_live.load(Ordering::Acquire)
    }

    /// The enabled graph systems, in registration order.
    pub fn graph_systems(&self) -> Vec<GraphSystemEntry> {
        let inner = self.lock();
        inner
            .graph
            .systems
            .iter()
            .filter(|s| !inner.disabled.contains(&s.plugin_id))
            .map(|s| GraphSystemEntry {
                slot: s.slot_id,
                plugin: s.plugin_id.clone(),
                system: Arc::clone(&s.item.system),
                interest: Arc::clone(&s.item.interest),
            })
            .collect()
    }

    /// The graph system in `slot`, while it is registered and its plugin
    /// enabled.
    pub fn graph_system(&self, slot: u64) -> Option<GraphSystemEntry> {
        let inner = self.lock();
        inner
            .graph
            .systems
            .iter()
            .find(|s| s.slot_id == slot && !inner.disabled.contains(&s.plugin_id))
            .map(|s| GraphSystemEntry {
                slot: s.slot_id,
                plugin: s.plugin_id.clone(),
                system: Arc::clone(&s.item.system),
                interest: Arc::clone(&s.item.interest),
            })
    }

    /// What `plugin` declared (empty when it is disabled or unloaded, so a
    /// batch in flight past an unload writes nothing).
    pub fn graph_declared(&self, plugin: &str) -> Declared {
        let inner = self.lock();
        let mut out = Declared {
            plugin: plugin.to_owned(),
            ..Declared::default()
        };
        if inner.disabled.contains(plugin) {
            return out;
        }
        out.components = inner
            .graph
            .components
            .iter()
            .filter(|s| s.plugin_id == plugin)
            .map(|s| s.item.name.as_str().to_owned())
            .collect::<HashSet<_>>();
        out.relations = inner
            .graph
            .relations
            .iter()
            .filter(|s| s.plugin_id == plugin)
            .map(|s| relation_text(&s.item))
            .collect();
        out
    }

    /// The title a plugin gave its component `name`, if any.
    pub fn graph_component_title(&self, name: &str) -> Option<String> {
        let inner = self.lock();
        inner
            .graph
            .components
            .iter()
            .find(|s| s.item.name.as_str() == name)
            .and_then(|s| s.item.title.clone())
    }

    /// Every declared dynamic component's full name, with its title.
    pub fn graph_components(&self) -> Vec<(String, Option<String>)> {
        let inner = self.lock();
        inner
            .graph
            .components
            .iter()
            .map(|s| (s.item.name.as_str().to_owned(), s.item.title.clone()))
            .collect()
    }

    /// The pivot rows the enabled plugins offer on `id` (asked with the
    /// world the caller holds). Each provider is contained: a panic
    /// disables its plugin and costs it its rows. At most
    /// [`MAX_PIVOT_ITEMS`] rows per provider; labels are cleaned and cut.
    pub fn graph_pivots(&self, world: &World, id: EntityId) -> Vec<Pivot> {
        let providers: Vec<(String, PivotSlot)> = {
            let inner = self.lock();
            inner
                .graph
                .pivots
                .iter()
                .filter(|s| !inner.disabled.contains(&s.plugin_id))
                .map(|s| (s.plugin_id.clone(), s.item.clone()))
                .collect()
        };
        if providers.is_empty() {
            return Vec::new();
        }
        let Some(key) = world.durable_key(id).map(|k| k.to_string()) else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for (plugin, slot) in providers {
            if !slot
                .requires
                .iter()
                .all(|name| world.has_named(id, name.as_str()))
            {
                continue;
            }
            let cx = GraphCx::over(world, &plugin);
            let start = std::time::Instant::now();
            let asked = contained(|| slot.provider.pivots(&cx, &key));
            let took = start.elapsed();
            if asked.is_ok() && took > NATIVE_RUN_BUDGET {
                // Asked with the world's read lock held: a slow provider
                // keeps the writer waiting, so it is a strike (its rows
                // still show, this once).
                self.graph_strike(
                    &plugin,
                    &format!("pivot provider ran {} ms (over budget)", took.as_millis()),
                );
            }
            match asked {
                Ok(items) => {
                    for item in items.into_iter().take(MAX_PIVOT_ITEMS) {
                        if item.id.is_empty() || item.id.len() > MAX_PIVOT_ITEM_ID {
                            continue;
                        }
                        let label = clean(&item.label, MAX_PIVOT_LABEL);
                        if label.is_empty() {
                            continue;
                        }
                        rows.push(Pivot::new(
                            item.group,
                            label,
                            PivotAction::Plugin {
                                plugin: plugin.clone(),
                                item: item.id,
                                entity_key: key.clone(),
                            },
                        ));
                    }
                }
                Err(msg) => self.record_fault(&plugin, Surface::GraphPivot, msg),
            }
        }
        rows
    }

    /// Carries out the plugin pivot `item` on `entity_key` (a selected
    /// [`PivotAction::Plugin`]): the plugin's providers are asked in order
    /// and the first that answers with effects wins. Contained; at most 32
    /// effects. Nothing when the plugin is disabled or gone.
    pub fn invoke_graph_pivot(
        &self,
        plugin_id: &str,
        item: &str,
        entity_key: &str,
    ) -> Vec<PluginEffect> {
        let providers: Vec<PivotSlot> = {
            let inner = self.lock();
            if inner.disabled.contains(plugin_id) {
                return Vec::new();
            }
            inner
                .graph
                .pivots
                .iter()
                .filter(|s| s.plugin_id == plugin_id)
                .map(|s| s.item.clone())
                .collect()
        };
        for slot in providers {
            match contained(|| slot.provider.invoke(item, entity_key)) {
                Ok(effects) if !effects.is_empty() => {
                    return effects.into_iter().take(MAX_PIVOT_EFFECTS).collect();
                }
                Ok(_) => {}
                Err(msg) => {
                    self.record_fault(plugin_id, Surface::GraphPivot, msg);
                    return Vec::new();
                }
            }
        }
        Vec::new()
    }

    /// A [`PivotProvider`] that asks the plugins (registered with the
    /// world's own providers, so a pivot query of the world includes them).
    pub fn graph_pivot_adapter(&self) -> PluginPivots {
        PluginPivots {
            registry: self.clone(),
        }
    }

    /// Sets what is called when the graph runtime has work ([`GraphWake`]).
    /// It runs with no lock held and must return at once.
    pub fn set_graph_waker(&self, waker: Option<Arc<dyn Fn(GraphWake) + Send + Sync>>) {
        self.lock().graph.waker = waker;
    }

    /// Edits the graph stats of `plugin`.
    pub(crate) fn graph_note(&self, plugin: &str, f: impl FnOnce(&mut GraphStats)) {
        let mut inner = self.lock();
        f(inner.graph.stats.entry(plugin.to_owned()).or_default());
    }

    /// What `plugin`'s graph systems did.
    pub fn graph_stats(&self, plugin: &str) -> GraphStats {
        self.lock()
            .graph
            .stats
            .get(plugin)
            .cloned()
            .unwrap_or_default()
    }

    /// Gives `plugin` a strike for `why`. The [`STRIKES_TO_DISABLE`]th
    /// disables it through the ordinary fault path (a [`super::PluginFault`]
    /// on [`Surface::GraphSystem`], shown in the Extensions tab). True when
    /// this strike disabled it.
    pub fn graph_strike(&self, plugin: &str, why: &str) -> bool {
        let why = clean(why, 60);
        let disable = {
            let mut inner = self.lock();
            if inner.disabled.contains(plugin) {
                return false;
            }
            let stats = inner.graph.stats.entry(plugin.to_owned()).or_default();
            stats.strikes = stats.strikes.saturating_add(1);
            stats.last_strike = Some(why.clone());
            stats.strikes >= STRIKES_TO_DISABLE
        };
        tracing::warn!(plugin, reason = %why, "entity graph: plugin strike");
        if disable {
            self.graph_disable(plugin, format!("{STRIKES_TO_DISABLE} strikes, last: {why}"));
        }
        disable
    }

    /// Disables `plugin` at once because one of its graph system runs is
    /// still out long past its budget (a native system that never returns
    /// cannot be stopped, so it is not given the chance to hang more
    /// threads). True when this disabled it.
    pub fn graph_hung(&self, plugin: &str, why: &str) -> bool {
        let why = clean(why, 60);
        {
            let mut inner = self.lock();
            if inner.disabled.contains(plugin) {
                return false;
            }
            let stats = inner.graph.stats.entry(plugin.to_owned()).or_default();
            stats.strikes = stats.strikes.max(STRIKES_TO_DISABLE);
            stats.last_strike = Some(why.clone());
        }
        tracing::warn!(plugin, reason = %why, "entity graph: plugin system hung");
        self.graph_disable(plugin, format!("hung: {why}"));
        true
    }

    /// Disables `plugin` through the ordinary fault path (a
    /// [`super::PluginFault`] on [`Surface::GraphSystem`]) and tells the
    /// runtime.
    fn graph_disable(&self, plugin: &str, message: String) {
        self.record_fault(plugin, Surface::GraphSystem, message);
        let waker = self.lock().graph.waker();
        if let Some(wake) = waker {
            wake(GraphWake::Faulted);
        }
    }

    /// Records whether a batch of `plugin`'s ended in a cascade cut (true)
    /// or came to rest (false). [`CUTS_PER_STRIKE`] cuts within
    /// [`CUT_WINDOW`] are a strike, however many of its batches came to
    /// rest in between (so a second system that rests cannot hide one that
    /// loops); the cuts a strike was given for are not counted again.
    pub fn graph_cut(&self, plugin: &str, cut: bool) {
        self.graph_cut_at(plugin, cut, Instant::now());
    }

    /// [`Self::graph_cut`] with the clock read by the caller (tests).
    pub(crate) fn graph_cut_at(&self, plugin: &str, cut: bool, now: Instant) {
        let strike = {
            let mut inner = self.lock();
            let graph = &mut inner.graph;
            let stats = graph.stats.entry(plugin.to_owned()).or_default();
            if cut {
                stats.cuts = stats.cuts.saturating_add(1);
                stats.cuts_in_a_row = stats.cuts_in_a_row.saturating_add(1);
                let times = graph.cut_times.entry(plugin.to_owned()).or_default();
                // An earlier `now` than a stored cut (only in tests) saturates
                // to zero: still within the window.
                times.retain(|t| now.saturating_duration_since(*t) < CUT_WINDOW);
                times.push_back(now);
                if times.len() >= CUTS_PER_STRIKE as usize {
                    times.clear();
                    true
                } else {
                    false
                }
            } else {
                stats.cuts_in_a_row = 0;
                false
            }
        };
        if strike {
            self.graph_strike(plugin, "its changes kept the graph busy (cascade cut)");
        }
    }

    /// True when `plugin`'s namespace covers `name`.
    pub fn in_namespace(plugin: &str, name: &str) -> bool {
        name.starts_with(&namespace(plugin))
    }
}

/// The plugins' pivot rows as one world [`PivotProvider`] (see
/// [`PluginRegistry::graph_pivot_adapter`]). Contains every plugin call
/// itself, so the world's registry never disables it.
pub struct PluginPivots {
    registry: PluginRegistry,
}

impl std::fmt::Debug for PluginPivots {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginPivots").finish_non_exhaustive()
    }
}

impl PivotProvider for PluginPivots {
    fn id(&self) -> &str {
        "plugins"
    }

    fn requires(&self) -> &[CompName] {
        &[]
    }

    fn pivots(&self, cx: &PivotCx<'_>, id: EntityId) -> Vec<Pivot> {
        self.registry.graph_pivots(cx.world, id)
    }
}

impl Registrar<'_> {
    /// Declares the dynamic component `plugin.<plugin id>.<name>` (with an
    /// optional display title) and returns its typed handle. Values are
    /// JSON (64 KiB, depth 32); `T` is how this plugin reads and writes
    /// them.
    pub fn graph_component<T>(
        &self,
        name: &str,
        title: Option<&str>,
    ) -> Result<GraphComponent<T>, PluginError> {
        let (reg, full) = self
            .registry
            .register_graph_component(&self.plugin_id, name, title)?;
        self.handles.borrow_mut().push(reg);
        self.surfaces.borrow_mut().push(Surface::GraphComponent);
        Ok(GraphComponent::new(full))
    }

    /// Declares the relation kind `plugin.<plugin id>.<name>`.
    pub fn graph_relation(&self, name: &str) -> Result<GraphRelation, PluginError> {
        let (reg, kind) = self
            .registry
            .register_graph_relation(&self.plugin_id, name)?;
        self.handles.borrow_mut().push(reg);
        self.surfaces.borrow_mut().push(Surface::GraphRelation);
        Ok(GraphRelation::new(kind))
    }

    /// Registers a [`GraphSystem`].
    pub fn graph_system(&self, system: Arc<dyn GraphSystem>) -> Result<(), PluginError> {
        let reg = self
            .registry
            .register_graph_system(&self.plugin_id, system)?;
        self.handles.borrow_mut().push(reg);
        self.surfaces.borrow_mut().push(Surface::GraphSystem);
        Ok(())
    }

    /// Registers a [`GraphPivotProvider`].
    pub fn graph_pivot_provider(
        &self,
        provider: Arc<dyn GraphPivotProvider>,
    ) -> Result<(), PluginError> {
        let reg = self
            .registry
            .register_graph_pivot(&self.plugin_id, provider)?;
        self.handles.borrow_mut().push(reg);
        self.surfaces.borrow_mut().push(Surface::GraphPivot);
        Ok(())
    }

    /// The plugin id registrations are made for.
    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;

    #[test]
    fn labels_lose_bidi_overrides_and_zero_width_characters() {
        let label = "Risk\u{202E}lmth.exe\u{200B}\u{2066}x\u{2069}\u{FEFF}\u{1b}[31m";
        assert_eq!(clean(label, 80), "Risklmth.exex[31m");
        assert_eq!(clean("Ünïcødé ✓ ok", 80), "Ünïcødé ✓ ok");
    }

    #[test]
    fn a_hung_run_disables_its_plugin_at_once_through_the_fault_path() {
        let registry = PluginRegistry::new();
        assert!(registry.graph_hung("p", "system did not return within 60 s"));
        assert!(registry.is_disabled("p"));
        let faults = registry.take_faults();
        assert_eq!(faults.len(), 1);
        assert_eq!(faults[0].surface, Surface::GraphSystem);
        assert!(faults[0].message.starts_with("hung: "), "{:?}", faults[0]);
        assert_eq!(registry.graph_stats("p").strikes, STRIKES_TO_DISABLE);
        // Once is enough: no second fault while it stays disabled.
        assert!(!registry.graph_hung("p", "again"));
        assert!(registry.take_faults().is_empty());
        // Re-enabling forgives it, as for strikes.
        assert!(registry.clear_disabled("p"));
        assert_eq!(registry.graph_stats("p").strikes, 0);
    }
}
