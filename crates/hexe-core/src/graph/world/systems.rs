//! Systems (design 5.10): derived data is written by plain functions over
//! the world, driven by what changed, and only through [`Commands`].
//!
//! A component module registers against a [`Registry`]:
//!
//! - **components**: [`Registry::component`] (with a display title) and
//!   [`Registry::persistent`] for one that is saved with the project;
//! - **change-driven systems**: `fn(&World, &ChangeLog, &mut Commands)` plus
//!   a declaration of what they react to ([`SystemReg::after_set`], …);
//! - **ingest systems**: `fn(&Ingest, &mut Commands)`, run once per recorded
//!   exchange;
//! - **event systems**: `fn(&World, &E, &mut Commands)` for something that
//!   is not a change of the world (the scope rules were edited, the Canary
//!   engine recorded a hit);
//! - **pivot providers** ([`PivotProvider`]);
//! - **resources** ([`Res`]): shared values a system reads that the owner
//!   of the world supplies (the project scope).
//!
//! The [`Scheduler`] drives them: after a batch was applied it hands the
//! coalesced [`ChangeLog`] to every subscribed system (registration order),
//! applies what they queued as the next batch, and repeats. A cascade is
//! **cut after [`MAX_ROUNDS`] rounds**; the changes no system has seen yet
//! are carried to the next call. A system that panics is contained: what
//! it queued in that round is dropped and the failure reported. A built-in
//! system keeps running; one a plugin registered is disabled.
//!
//! Plugin graph systems (EG6) do **not** run here: they run on tasks of
//! their own, fed with the settled change logs
//! ([`crate::plugin::GraphDriver`]), so neither ingest nor these systems
//! ever wait on a plugin. A cascade cut that follows a plugin's batch is
//! reported in [`Report::cut`] and the world's owner charges it to that
//! plugin.
//!
//! Pure: no I/O, no async runtime, no lock. The scheduler reaches the world
//! through [`WorldAccess`], which a bare [`World`] implements (tests) and
//! the engine implements over its lock, so systems read under the read
//! lock and each batch is one short write section.

use std::any::{Any, TypeId};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::num::NonZeroU16;
use std::sync::{Arc, PoisonError, RwLock};

use super::change::{ChangeLog, GraphChange};
use super::commands::{Commands, Handle};
use super::component::{CompName, Component, RegistryError};
use super::entity::EntityId;
use super::key::HostKey;
use super::persist::{PersistRegistry, Persistent};
use super::pivot::{PivotProvider, PivotRegistry};
use super::relation::RelKind;
use super::World;
use crate::assets::Proto;
use crate::contain::contained;

/// Rounds of systems one [`Scheduler::settle`] runs before it cuts the
/// cascade (design 5.6).
pub const MAX_ROUNDS: usize = 8;
/// Commands per applied batch when a system marked places to split its
/// buffer ([`Commands::cut`]): a write section of a few milliseconds.
pub const CHUNK: usize = 4_000;
/// Most failures a scheduler keeps until someone reads them.
const MAX_FAILURES: usize = 64;

/// One recorded exchange as an ingest system reads it: where it went, when,
/// the request (head and a bounded cut of the body) and the response head.
#[derive(Debug, Clone, Copy)]
pub struct Ingest<'a> {
    /// The host it was sent to (the connection target, never the `Host`
    /// header).
    pub host: &'a str,
    /// The port it was sent to.
    pub port: u16,
    /// The tool that recorded it (`proxy`, `recast`, …).
    pub source: &'a str,
    /// When it started, Unix milliseconds.
    pub at_ms: i64,
    /// The request bytes (bounded by the caller).
    pub request: &'a [u8],
    /// The response head, or its start; empty without a response.
    pub response_head: &'a [u8],
}

impl Ingest<'_> {
    /// Upserts the host and the (tcp) port the exchange went to and returns
    /// the port's handle; `None` when the target has no valid key.
    pub fn port_entity(&self, commands: &mut Commands) -> Option<Handle> {
        let host = HostKey::parse(self.host).ok()?;
        let number = NonZeroU16::new(self.port)?;
        let host = commands.host(host);
        Some(commands.port(host, Proto::Tcp, number))
    }
}

/// A value the owner of the world shares with systems (the project scope).
/// Empty until [`Res::set`]; a system that finds it empty does nothing.
pub struct Res<T>(Arc<RwLock<Option<T>>>);

impl<T> Clone for Res<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> fmt::Debug for Res<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Res").finish_non_exhaustive()
    }
}

impl<T: Clone> Res<T> {
    /// The value, if one was supplied.
    pub fn get(&self) -> Option<T> {
        // A poisoned lock only means a holder panicked: the slot is whole.
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Supplies (or replaces) the value.
    pub fn set(&self, value: T) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Some(value);
    }
}

/// What a change-driven system reacts to. Empty: nothing (it never runs).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Interest {
    set: Vec<CompName>,
    removed: Vec<CompName>,
    relations: Vec<RelKind>,
    added: bool,
    merged: bool,
    despawned: bool,
    aliased: bool,
}

/// What one change log holds, by sort, for matching [`Interest`]s.
struct Summary<'a> {
    set: HashSet<&'a str>,
    removed: HashSet<&'a str>,
    relations: Vec<&'a RelKind>,
    added: bool,
    merged: bool,
    despawned: bool,
    aliased: bool,
}

impl<'a> Summary<'a> {
    fn of(log: &'a ChangeLog) -> Self {
        let mut out = Self {
            set: HashSet::new(),
            removed: HashSet::new(),
            relations: Vec::new(),
            added: false,
            merged: false,
            despawned: false,
            aliased: !log.aliased().is_empty(),
        };
        for change in log.changes() {
            match change {
                GraphChange::EntityAdded(_) => out.added = true,
                GraphChange::EntityRemoved(_) => out.despawned = true,
                GraphChange::EntityMerged { .. } => out.merged = true,
                GraphChange::ComponentSet { component, .. } => {
                    out.set.insert(component.as_str());
                }
                GraphChange::ComponentRemoved { component, .. } => {
                    out.removed.insert(component.as_str());
                }
                GraphChange::RelationAdded(rel) | GraphChange::RelationRemoved(rel) => {
                    if !out.relations.contains(&&rel.kind) {
                        out.relations.push(&rel.kind);
                    }
                }
            }
        }
        out
    }
}

impl Interest {
    fn matches(&self, log: &Summary<'_>) -> bool {
        (self.added && log.added)
            || (self.merged && log.merged)
            || (self.despawned && log.despawned)
            || (self.aliased && log.aliased)
            || self.set.iter().any(|name| log.set.contains(name.as_str()))
            || self
                .removed
                .iter()
                .any(|name| log.removed.contains(name.as_str()))
            || self
                .relations
                .iter()
                .any(|kind| log.relations.contains(&kind))
    }
}

/// Who registered a system, and whether it still runs.
#[derive(Debug, Clone)]
struct Meta {
    name: String,
    /// The plugin that registered it; `None` for a built-in.
    plugin: Option<String>,
    disabled: bool,
}

type SystemFn = Arc<dyn Fn(&World, &ChangeLog, &mut Commands) + Send + Sync>;
type IngestFn = Arc<dyn for<'a, 'b> Fn(&'a Ingest<'b>, &mut Commands) + Send + Sync>;
type EventFn = Arc<dyn Fn(&World, &dyn Any, &mut Commands) + Send + Sync>;
type ShowFn = fn(&World, EntityId) -> Option<String>;

struct SystemEntry {
    meta: Meta,
    interest: Interest,
    run: SystemFn,
}

struct IngestEntry {
    meta: Meta,
    run: IngestFn,
}

struct EventEntry {
    meta: Meta,
    event: TypeId,
    run: EventFn,
}

/// One registered component type.
#[derive(Clone)]
pub struct ComponentInfo {
    name: &'static str,
    title: Option<&'static str>,
    persistent: bool,
    show: ShowFn,
}

impl fmt::Debug for ComponentInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComponentInfo")
            .field("name", &self.name)
            .field("title", &self.title)
            .field("persistent", &self.persistent)
            .finish()
    }
}

impl ComponentInfo {
    /// The component's stable name.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Its display title, when it has one (a component without a title
    /// never names an entity; see [`Registry::title_of`]).
    pub fn title(&self) -> Option<&'static str> {
        self.title
    }

    /// True when it is saved with the project.
    pub fn is_persistent(&self) -> bool {
        self.persistent
    }

    /// The value on `id` as text (the generic row formatter), if it has one.
    pub fn show(&self, world: &World, id: EntityId) -> Option<String> {
        (self.show)(world, id)
    }
}

fn show_of<C: Component + fmt::Debug>(world: &World, id: EntityId) -> Option<String> {
    world.get::<C>(id).map(|value| format!("{value:?}"))
}

/// What component modules register against: component types, systems,
/// pivot providers and resources. Built-in modules and (EG6) plugins use
/// the same calls.
#[derive(Default)]
pub struct Registry {
    components: Vec<ComponentInfo>,
    persist: PersistRegistry,
    systems: Vec<SystemEntry>,
    ingest: Vec<IngestEntry>,
    events: Vec<EventEntry>,
    pivots: PivotRegistry,
    resources: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
    /// The plugin whose registrations follow (`None`: built-in).
    plugin: Option<String>,
    /// Registrations that were refused (a second type under one name).
    errors: Vec<RegistryError>,
}

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registry")
            .field("components", &self.components.len())
            .field("systems", &self.systems.len())
            .field("ingest", &self.ingest.len())
            .field("events", &self.events.len())
            .field("pivots", &self.pivots.len())
            .finish_non_exhaustive()
    }
}

/// A component registration being described.
#[derive(Debug)]
pub struct ComponentReg<'r> {
    info: Option<&'r mut ComponentInfo>,
}

impl ComponentReg<'_> {
    /// Gives the component a display title. Entities are named by the
    /// first titled component they carry, in registration order.
    pub fn titled(self, title: &'static str) -> Self {
        match self.info {
            Some(info) => {
                info.title = Some(title);
                Self { info: Some(info) }
            }
            None => self,
        }
    }
}

/// A change-driven system registration being described.
#[derive(Debug)]
pub struct SystemReg<'r> {
    interest: Option<&'r mut Interest>,
}

impl SystemReg<'_> {
    /// Run after component `C` was set (added or changed) on an entity.
    pub fn after_set<C: Component>(self) -> Self {
        self.after_set_named(CompName::of::<C>())
    }

    /// Run after the component named `name` was set (a dynamic one).
    pub fn after_set_named(self, name: CompName) -> Self {
        self.edit(|interest| {
            if !interest.set.contains(&name) {
                interest.set.push(name);
            }
        })
    }

    fn edit(mut self, f: impl FnOnce(&mut Interest)) -> Self {
        if let Some(interest) = self.interest.as_deref_mut() {
            f(interest);
        }
        self
    }

    /// Run after component `C` was removed from an entity.
    pub fn after_removed<C: Component>(self) -> Self {
        let name = CompName::of::<C>();
        self.edit(|interest| {
            if !interest.removed.contains(&name) {
                interest.removed.push(name);
            }
        })
    }

    /// Run after an entity was added.
    pub fn on_added(self) -> Self {
        self.edit(|interest| interest.added = true)
    }

    /// Run after two entities were merged.
    pub fn on_merged(self) -> Self {
        self.edit(|interest| interest.merged = true)
    }

    /// Run after an entity was removed.
    pub fn on_removed(self) -> Self {
        self.edit(|interest| interest.despawned = true)
    }

    /// Run after an entity gained another key (a host got a name).
    pub fn on_aliased(self) -> Self {
        self.edit(|interest| interest.aliased = true)
    }

    /// Run after a relation of `kind` was added or removed.
    pub fn on_relation(self, kind: RelKind) -> Self {
        self.edit(|interest| {
            if !interest.relations.contains(&kind) {
                interest.relations.push(kind);
            }
        })
    }
}

impl Registry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registrations from here on belong to plugin `id` (`None`: built-in).
    /// A plugin's system that panics is disabled; a built-in one is not.
    pub fn set_plugin(&mut self, id: Option<&str>) {
        self.plugin = id.map(str::to_owned);
    }

    fn meta(&self, name: &str) -> Meta {
        Meta {
            name: name.to_owned(),
            plugin: self.plugin.clone(),
            disabled: false,
        }
    }

    fn add_component<C: Component + fmt::Debug>(&mut self, persistent: bool) -> ComponentReg<'_> {
        if let Some(at) = self.components.iter().position(|c| c.name == C::NAME) {
            // The same type again is a no-op; another type under the name
            // is refused when a world registers it, and noted here.
            let known = self.components.get_mut(at);
            return ComponentReg { info: known };
        }
        self.components.push(ComponentInfo {
            name: C::NAME,
            title: None,
            persistent,
            show: show_of::<C>,
        });
        ComponentReg {
            info: self.components.last_mut(),
        }
    }

    /// Registers component type `C` (derived data: rebuilt, never saved).
    pub fn component<C: Component + fmt::Debug>(&mut self) -> ComponentReg<'_> {
        self.add_component::<C>(false)
    }

    /// Registers component type `C` as saved with the project.
    pub fn persistent<C: Persistent + fmt::Debug>(&mut self) -> ComponentReg<'_> {
        if let Err(e) = self.persist.register::<C>() {
            self.errors.push(e);
        }
        self.add_component::<C>(true)
    }

    /// Registers a change-driven system under its function's own path as
    /// name. It runs when a change log matches what the returned
    /// [`SystemReg`] is told (nothing: never).
    pub fn system<F>(&mut self, run: F) -> SystemReg<'_>
    where
        F: Fn(&World, &ChangeLog, &mut Commands) + Send + Sync + 'static,
    {
        let name = std::any::type_name_of_val(&run).to_owned();
        self.system_named(&name, run)
    }

    /// [`Self::system`] with a chosen name (a closure has no useful path).
    pub fn system_named<F>(&mut self, name: &str, run: F) -> SystemReg<'_>
    where
        F: Fn(&World, &ChangeLog, &mut Commands) + Send + Sync + 'static,
    {
        let meta = self.meta(name);
        self.systems.push(SystemEntry {
            meta,
            interest: Interest::default(),
            run: Arc::new(run),
        });
        SystemReg {
            interest: self.systems.last_mut().map(|entry| &mut entry.interest),
        }
    }

    /// Registers an ingest system: run once for every recorded exchange.
    pub fn ingest_system<F>(&mut self, run: F)
    where
        F: for<'a, 'b> Fn(&'a Ingest<'b>, &mut Commands) + Send + Sync + 'static,
    {
        let meta = self.meta(std::any::type_name_of_val(&run));
        self.ingest.push(IngestEntry {
            meta,
            run: Arc::new(run),
        });
    }

    /// Registers an event system: run for every event of type `E` handed
    /// to [`Scheduler::event`].
    pub fn on_event<E, F>(&mut self, run: F)
    where
        E: Any,
        F: Fn(&World, &E, &mut Commands) + Send + Sync + 'static,
    {
        let meta = self.meta(std::any::type_name_of_val(&run));
        self.events.push(EventEntry {
            meta,
            event: TypeId::of::<E>(),
            run: Arc::new(move |world, event, commands| {
                // Entries are looked up by `E`'s TypeId, so this holds.
                if let Some(event) = event.downcast_ref::<E>() {
                    run(world, event, commands);
                }
            }),
        });
    }

    /// Registers a pivot provider (asked after those already registered).
    pub fn pivot_provider(&mut self, provider: impl PivotProvider + 'static) {
        self.pivots.register(Arc::new(provider));
    }

    /// The shared slot of type `T`, created empty on first use. A system
    /// keeps the returned handle; the world's owner fills it with
    /// [`Self::provide`].
    pub fn resource<T: Clone + Send + Sync + 'static>(&mut self) -> Res<T> {
        let slot = self
            .resources
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(Res::<T>(Arc::new(RwLock::new(None)))));
        match slot.downcast_ref::<Res<T>>() {
            Some(res) => res.clone(),
            // Keyed by `T`'s own TypeId, so the downcast holds; a fresh,
            // unshared slot keeps this total.
            None => Res(Arc::new(RwLock::new(None))),
        }
    }

    /// Supplies the resource of type `T`.
    pub fn provide<T: Clone + Send + Sync + 'static>(&mut self, value: T) {
        self.resource::<T>().set(value);
    }

    /// The registered components, in registration order.
    pub fn components(&self) -> &[ComponentInfo] {
        &self.components
    }

    /// The registered component named `name`.
    pub fn component_info(&self, name: &str) -> Option<&ComponentInfo> {
        self.components.iter().find(|c| c.name == name)
    }

    /// What to call `id`: the title of the first titled component it has,
    /// in registration order (there is no `NodeKind`; design 5.3).
    pub fn title_of(&self, world: &World, id: EntityId) -> Option<&'static str> {
        self.components
            .iter()
            .filter(|c| world.has_named(id, c.name))
            .find_map(|c| c.title)
    }

    /// The persistent component types (what the overlay reads rows with).
    pub fn persist(&self) -> &PersistRegistry {
        &self.persist
    }

    /// The pivot providers.
    pub fn pivots(&self) -> &PivotRegistry {
        &self.pivots
    }

    /// Registrations that were refused.
    pub fn errors(&self) -> &[RegistryError] {
        &self.errors
    }

    /// The names of the change-driven systems, in run order.
    pub fn system_names(&self) -> Vec<&str> {
        self.systems.iter().map(|s| s.meta.name.as_str()).collect()
    }
}

/// A system whose call panicked (and was contained).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemFailure {
    /// The system's name.
    pub system: String,
    /// The panic message, first line.
    pub message: String,
    /// True when the failure disabled it (a plugin's system).
    pub disabled: bool,
}

/// What one [`Scheduler::settle`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Rounds of systems that ran.
    pub rounds: usize,
    /// System calls made.
    pub runs: usize,
    /// True when the cascade was cut at [`MAX_ROUNDS`]: changes wait for
    /// the next call ([`Scheduler::has_carry`]).
    pub cut: bool,
    /// Systems that panicked since the last report.
    pub failures: Vec<SystemFailure>,
}

/// The result of a [`Scheduler::settle`].
#[derive(Debug, Clone, Default)]
pub struct Settled {
    /// Everything that changed: the log handed in and every round's, as
    /// one ([`ChangeLog::join`]; the handles are the handed-in log's).
    pub log: ChangeLog,
    /// What ran.
    pub report: Report,
}

/// How the scheduler reaches a world: read it (systems run inside `read`)
/// and apply a batch. A bare [`World`] is one; the engine implements it
/// over its lock so that no write section spans a system run.
pub trait WorldAccess {
    /// Runs `f` over the world.
    fn read<R>(&self, f: impl FnOnce(&World) -> R) -> R;
    /// Applies one batch and returns what it changed.
    fn apply(&mut self, commands: Commands) -> ChangeLog;
    /// Called between two batches of one split buffer. An implementation
    /// over a lock lets waiting readers in here (a writer that takes the
    /// lock again at once can keep them out for the whole buffer).
    fn pause(&mut self) {}
}

impl WorldAccess for World {
    fn read<R>(&self, f: impl FnOnce(&World) -> R) -> R {
        f(self)
    }

    fn apply(&mut self, commands: Commands) -> ChangeLog {
        World::apply(self, commands)
    }
}

/// Runs the registered systems (see the module doc).
#[derive(Debug)]
pub struct Scheduler {
    registry: Registry,
    /// Changes of a cut cascade that no system has seen yet.
    carry: Option<ChangeLog>,
    /// Failures not yet handed out in a [`Report`].
    failures: Vec<SystemFailure>,
    /// How many cascades were cut.
    cuts: u64,
}

/// Runs one system call contained; on a panic drops what it queued.
fn guarded(
    meta: &mut Meta,
    commands: &mut Commands,
    failures: &mut Vec<SystemFailure>,
    call: impl FnOnce(&mut Commands),
) {
    let mark = commands.checkpoint();
    if let Err(message) = contained(|| call(commands)) {
        commands.rollback(mark);
        // Only third-party code is switched off; a built-in system that
        // failed on one batch still runs on the next.
        meta.disabled = meta.plugin.is_some();
        tracing::warn!(
            system = %meta.name,
            disabled = meta.disabled,
            error = %message,
            "entity graph: a system panicked; its commands were dropped"
        );
        if failures.len() < MAX_FAILURES {
            failures.push(SystemFailure {
                system: meta.name.clone(),
                message,
                disabled: meta.disabled,
            });
        }
    }
    // Handles never cross from one system's commands into the next's.
    commands.cut();
}

/// Applies `commands` in batches of about [`CHUNK`] where they are marked
/// for splitting, pausing between two batches, and returns the joined log.
pub fn apply_chunked<A: WorldAccess>(access: &mut A, commands: Commands) -> ChangeLog {
    let mut logs = Vec::new();
    for (n, chunk) in commands.into_chunks(CHUNK).into_iter().enumerate() {
        if n > 0 {
            access.pause();
        }
        logs.push(access.apply(chunk));
    }
    ChangeLog::join(logs)
}

impl Scheduler {
    /// A scheduler over `registry`.
    pub fn new(registry: Registry) -> Self {
        Self {
            registry,
            carry: None,
            failures: Vec::new(),
            cuts: 0,
        }
    }

    /// A scheduler over the built-in components' registry.
    pub fn builtin() -> Self {
        Self::new(super::components::registry())
    }

    /// The registry.
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Supplies the resource of type `T` to the systems that read it.
    pub fn provide<T: Clone + Send + Sync + 'static>(&mut self, value: T) {
        self.registry.provide(value);
    }

    /// Adds a pivot provider after the registered ones (EG6: the plugins'
    /// rows, [`crate::plugin::PluginRegistry::graph_pivot_adapter`]).
    pub fn pivot_provider(&mut self, provider: impl PivotProvider + 'static) {
        self.registry.pivot_provider(provider);
    }

    /// True when a cut cascade left changes for the next
    /// [`Self::settle`].
    pub fn has_carry(&self) -> bool {
        self.carry.is_some()
    }

    /// How many cascades were cut at [`MAX_ROUNDS`] so far.
    pub fn cuts(&self) -> u64 {
        self.cuts
    }

    /// Forgets carried changes (the world they describe was thrown away).
    pub fn reset(&mut self) {
        self.carry = None;
    }

    /// Switches the system named `name` on or off (EG6: a plugin being
    /// unloaded or re-enabled). A built-in system cannot be switched off.
    /// False when there is no such plugin system.
    pub fn set_enabled(&mut self, name: &str, enabled: bool) -> bool {
        let r = &mut self.registry;
        let metas = r
            .systems
            .iter_mut()
            .map(|s| &mut s.meta)
            .chain(r.ingest.iter_mut().map(|s| &mut s.meta))
            .chain(r.events.iter_mut().map(|s| &mut s.meta));
        let mut found = false;
        for meta in metas {
            if meta.name == name && meta.plugin.is_some() {
                meta.disabled = !enabled;
                found = true;
            }
        }
        found
    }

    /// The failures recorded since the last [`Report`] (ingest and event
    /// systems report through here too).
    pub fn take_failures(&mut self) -> Vec<SystemFailure> {
        std::mem::take(&mut self.failures)
    }

    /// Runs every ingest system on one exchange and returns what they
    /// queued (one buffer; apply it, then [`Self::settle`] its log).
    pub fn ingest(&mut self, msg: &Ingest<'_>) -> Commands {
        let mut commands = Commands::new();
        for entry in &mut self.registry.ingest {
            if entry.meta.disabled {
                continue;
            }
            let run = Arc::clone(&entry.run);
            guarded(&mut entry.meta, &mut commands, &mut self.failures, |c| {
                run(msg, c);
            });
        }
        commands
    }

    /// Runs every system registered for events of type `E` and returns
    /// what they queued.
    pub fn event<E: Any>(&mut self, world: &World, event: &E) -> Commands {
        let mut commands = Commands::new();
        let ty = TypeId::of::<E>();
        for entry in &mut self.registry.events {
            if entry.meta.disabled || entry.event != ty {
                continue;
            }
            let run = Arc::clone(&entry.run);
            guarded(&mut entry.meta, &mut commands, &mut self.failures, |c| {
                run(world, event, c);
            });
        }
        commands
    }

    /// True when an enabled system subscribes to something in `log`.
    fn wanted(&self, log: &ChangeLog) -> bool {
        let summary = Summary::of(log);
        self.registry
            .systems
            .iter()
            .any(|s| !s.meta.disabled && s.interest.matches(&summary))
    }

    /// One round: every subscribed system reads the world and `input`;
    /// what they queued is applied. `None` when nothing was queued.
    fn round<A: WorldAccess>(
        &mut self,
        access: &mut A,
        input: &ChangeLog,
        report: &mut Report,
    ) -> Option<ChangeLog> {
        let summary = Summary::of(input);
        let systems = &mut self.registry.systems;
        let failures = &mut self.failures;
        let mut runs = 0;
        let commands = access.read(|world| {
            let mut commands = Commands::new();
            for entry in systems.iter_mut() {
                if entry.meta.disabled || !entry.interest.matches(&summary) {
                    continue;
                }
                runs += 1;
                let run = Arc::clone(&entry.run);
                guarded(&mut entry.meta, &mut commands, failures, |c| {
                    run(world, input, c);
                });
            }
            commands
        });
        if runs == 0 {
            return None;
        }
        report.rounds += 1;
        report.runs += runs;
        if commands.is_empty() {
            return None;
        }
        Some(apply_chunked(access, commands))
    }

    /// Lets the systems react to `log` (what a batch the caller applied
    /// changed) until nothing more follows, at most [`MAX_ROUNDS`] rounds.
    /// The commands of round N are applied before round N+1 reads the
    /// world. Changes left by a cut cascade are picked up first.
    pub fn settle<A: WorldAccess>(&mut self, access: &mut A, log: ChangeLog) -> Settled {
        let mut report = Report::default();
        // What systems read first: the log, after anything carried over.
        let seed = self
            .carry
            .take()
            .map(|carried| ChangeLog::join(vec![carried, log.clone()]));
        let mut done: Vec<ChangeLog> = Vec::new();
        let mut pending: Option<ChangeLog> = None;
        loop {
            let input = pending.as_ref().or(seed.as_ref()).unwrap_or(&log);
            if input.is_quiet() {
                break;
            }
            if report.rounds >= MAX_ROUNDS {
                if self.wanted(input) {
                    report.cut = true;
                    self.cuts += 1;
                    self.carry = Some(input.clone());
                    tracing::warn!(
                        rounds = MAX_ROUNDS,
                        "entity graph: systems kept reacting to each other; \
                         the rest runs on the next tick"
                    );
                }
                break;
            }
            let out = self.round(access, input, &mut report);
            done.extend(pending.take());
            match out {
                Some(next) => pending = Some(next),
                None => break,
            }
        }
        done.extend(pending);
        report.failures = std::mem::take(&mut self.failures);
        let log = if done.is_empty() {
            log
        } else {
            let mut all = Vec::with_capacity(done.len() + 1);
            all.push(log);
            all.append(&mut done);
            ChangeLog::join(all)
        };
        Settled { log, report }
    }

    /// [`Self::settle`] on a bare world.
    pub fn run(&mut self, world: &mut World, log: ChangeLog) -> Settled {
        self.settle(world, log)
    }

    /// Applies `commands` (in chunks where they are marked) and settles
    /// what follows.
    pub fn apply<A: WorldAccess>(&mut self, access: &mut A, commands: Commands) -> Settled {
        let log = apply_chunked(access, commands);
        self.settle(access, log)
    }
}

#[cfg(test)]
#[path = "systems_tests.rs"]
mod tests;
