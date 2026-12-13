//! The plugin host: loads plugins, drives the lifecycle, owns their handles.
//!
//! `load` checks the plugin's [`ApiVersion`](super::ApiVersion) before running
//! its [`register`](super::Plugin::register), then keeps every
//! [`Registration`](super::Registration) the plugin produced. `unload` drops
//! them, which deregisters every handler the plugin added (rule 8).
//!
//! The host also supports **enable/disable** for the Extensions tab (I2):
//! disabling a plugin drops its `Registration` handles (its handlers stop
//! dispatching) without destroying it, so enabling re-registers it live. A
//! plugin a contained hook panic disabled ([`PluginFault`]) shows as
//! [`PluginState::Faulted`]; enabling (reloading) it clears the fault and
//! re-registers it.

use std::collections::HashMap;
use std::sync::Arc;

use crate::contain::contained;

use super::registry::{PluginRegistry, Registrar, Registration};
use super::{Plugin, PluginError, PluginFault, PluginMeta, PluginSource, Surface, API_VERSION};

/// Live state of a loaded plugin, for the Extensions tab (I2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginState {
    /// Registered; its hooks dispatch.
    Enabled,
    /// Loaded but its handlers are deregistered (the user turned it off).
    Disabled,
    /// A contained hook panic disabled it; it can be reloaded or unloaded.
    Faulted,
    /// Its `register` is running (a load, an enable or a reload that has
    /// not returned yet): nothing else can be asked of it but an unload.
    Loading,
}

impl PluginState {
    /// Short upper-case label for the Extensions tab.
    pub const fn label(self) -> &'static str {
        match self {
            PluginState::Enabled => "ENABLED",
            PluginState::Disabled => "DISABLED",
            PluginState::Faulted => "FAULTED",
            PluginState::Loading => "LOADING",
        }
    }
}

/// A read-only view of a loaded plugin the Extensions tab renders (I2).
#[derive(Debug, Clone)]
pub struct PluginView {
    /// The plugin's metadata.
    pub meta: PluginMeta,
    /// Native or Rhai.
    pub source: PluginSource,
    /// The surfaces it registered, in order.
    pub surfaces: Vec<Surface>,
    /// Its live state.
    pub state: PluginState,
    /// The last contained fault, if it is faulted.
    pub fault: Option<PluginFault>,
    /// The ids of the transmutation operations it registered (TX-T10).
    pub operations: Vec<String>,
    /// The operations it offered that were refused: `(offered, why)`.
    pub refused_operations: Vec<(String, String)>,
}

/// A plugin currently loaded in the host.
pub struct LoadedPlugin {
    plugin: Arc<dyn Plugin>,
    meta: PluginMeta,
    source: PluginSource,
    surfaces: Vec<Surface>,
    // Dropping these deregisters every handler the plugin added. Empty while
    // the plugin is disabled.
    handles: Vec<Registration>,
    /// The user turned it off (distinct from a contained-panic fault).
    user_disabled: bool,
}

impl LoadedPlugin {
    /// The plugin's metadata.
    pub fn meta(&self) -> &PluginMeta {
        &self.meta
    }

    /// Native or Rhai.
    pub fn source(&self) -> PluginSource {
        self.source
    }

    /// The surfaces the plugin registered, in order.
    pub fn surfaces(&self) -> &[Surface] {
        &self.surfaces
    }
}

impl std::fmt::Debug for LoadedPlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadedPlugin")
            .field("meta", &self.meta)
            .field("source", &self.source)
            .field("surfaces", &self.surfaces)
            .field("handles", &self.handles.len())
            .field("user_disabled", &self.user_disabled)
            .finish()
    }
}

/// Loads plugins against one shared [`PluginRegistry`] and owns their handles.
#[derive(Debug)]
pub struct PluginHost {
    registry: PluginRegistry,
    loaded: Vec<LoadedPlugin>,
    /// The latest contained fault per plugin id (drained from the registry).
    faults: HashMap<String, PluginFault>,
    /// The plugins whose `register` is running outside the host
    /// ([`PluginHost::begin_load`], [`PluginHost::begin_enable`]), each
    /// with the ticket of the call that may finish it.
    registering: Vec<Registering>,
    /// The next [`PendingRegister`] ticket.
    next_ticket: u64,
    /// The ids of the plugins this host has loaded, in the order each was
    /// first loaded (QA-2591): a plugin that is unloaded and loaded again
    /// takes its old place in the list instead of the end. At most
    /// [`ORDER_CAP`] ids are remembered.
    order: Vec<String>,
}

/// How many plugin ids a host remembers the first-load order of. A plugin
/// first loaded past the cap is listed last, as before QA-2591.
const ORDER_CAP: usize = 4096;

/// A plugin whose `register` is running.
#[derive(Debug)]
struct Registering {
    ticket: u64,
    meta: PluginMeta,
    source: PluginSource,
    /// True for a first load (the plugin is not in `loaded` yet).
    load: bool,
}

/// A `register` call that was started on the host and runs **outside**
/// it, so whoever holds the host (behind a mutex in the engine) never
/// waits for plugin code (QA-2534): [`PluginHost::begin_load`],
/// [`PluginHost::begin_enable`] or [`PluginHost::begin_reload`] hands it
/// out, [`PendingRegister::run`] calls the plugin, [`PluginHost::finish`]
/// takes the result.
pub struct PendingRegister {
    ticket: u64,
    plugin: Arc<dyn Plugin>,
    meta: PluginMeta,
    source: PluginSource,
    registry: PluginRegistry,
    /// A reload: the plugin forgets its state before it registers.
    reload: bool,
}

impl std::fmt::Debug for PendingRegister {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingRegister")
            .field("ticket", &self.ticket)
            .field("id", &self.meta.id)
            .finish_non_exhaustive()
    }
}

/// What a plugin's `register` produced ([`PendingRegister::run`]).
#[derive(Debug)]
pub struct Registered {
    outcome: Result<(Vec<Registration>, Vec<Surface>), PluginError>,
}

impl PendingRegister {
    /// The plugin's id.
    pub fn id(&self) -> &str {
        &self.meta.id
    }

    /// Runs the plugin's `register`, contained: a panic is a
    /// [`PluginError::Registration`]. May take as long as the plugin
    /// does, so call it with no lock held and never on a thread that must
    /// not wait. A `register` that fails leaves nothing registered.
    pub fn run(&self) -> Registered {
        if self.reload {
            // A reload starts from scratch (a script's store is emptied
            // also when its file is gone and the same code registers
            // again). Contained: a panic here must not stop the reload.
            let _ = contained(|| self.plugin.forget_state());
        }
        let registrar = Registrar::new(
            &self.registry,
            self.meta.id.clone(),
            Some(Arc::clone(&self.plugin)),
        );
        let outcome = match contained(|| self.plugin.register(&registrar)) {
            Ok(Ok(())) => Ok(registrar.into_parts()),
            // The registrar's partial handles drop here: nothing is left.
            Ok(Err(e)) => Err(e),
            Err(message) => Err(PluginError::Registration(format!(
                "register panicked: {message}"
            ))),
        };
        Registered { outcome }
    }
}

impl PluginHost {
    /// A host over `registry`.
    pub fn new(registry: PluginRegistry) -> Self {
        Self {
            registry,
            loaded: Vec::new(),
            faults: HashMap::new(),
            registering: Vec::new(),
            next_ticket: 0,
            order: Vec::new(),
        }
    }

    /// The registry hooks are dispatched through.
    pub fn registry(&self) -> &PluginRegistry {
        &self.registry
    }

    /// Loads a plugin: version-check → `register` → keep its handles.
    ///
    /// Refuses an incompatible [`ApiVersion`](super::ApiVersion) or a duplicate
    /// id before any handler is registered. If `register` returns an error, the
    /// partial registrations it made are dropped (the `Registrar` handles fall
    /// out of scope), so a failed load leaves nothing behind. A panic inside
    /// `register` is contained and reported as
    /// [`PluginError::Registration`] (the Extensions tab shows the row
    /// FAULTED), never tripping the terminal-restore panic hook.
    ///
    /// The plugin's `register` runs inside this call. A caller that shares
    /// the host behind a lock uses [`begin_load`](Self::begin_load),
    /// [`PendingRegister::run`] and [`finish`](Self::finish) instead, so
    /// the lock is free while plugin code runs.
    pub fn load(&mut self, plugin: Arc<dyn Plugin>) -> Result<(), PluginError> {
        let pending = self.begin_load(plugin)?;
        let registered = pending.run();
        self.finish(pending, registered)
    }

    /// Starts a load: the checks of [`load`](Self::load), then the plugin
    /// is listed as [`PluginState::Loading`] until
    /// [`finish`](Self::finish) is called with what
    /// [`PendingRegister::run`] produced.
    pub fn begin_load(&mut self, plugin: Arc<dyn Plugin>) -> Result<PendingRegister, PluginError> {
        let meta = plugin.meta();
        let source = plugin.source();
        if !meta.api_version.compatible_with(API_VERSION) {
            return Err(PluginError::IncompatibleApi {
                id: meta.id,
                needs: meta.api_version,
                host: API_VERSION,
            });
        }
        if self.is_busy(&meta.id) {
            return Err(PluginError::Busy(meta.id));
        }
        if self.loaded.iter().any(|p| p.meta.id == meta.id) {
            return Err(PluginError::Duplicate(meta.id));
        }
        Ok(self.pending(plugin, meta, source, true))
    }

    /// Starts enabling (or re-enabling after a fault) the plugin with
    /// `id`: clears any contained-panic fault and, when its handlers were
    /// dropped, hands back the `register` call to run. `Ok(None)` when
    /// nothing is left to run: there is no such plugin, or its handlers
    /// are still registered.
    pub fn begin_enable(&mut self, id: &str) -> Result<Option<PendingRegister>, PluginError> {
        if self.is_busy(id) {
            return Err(PluginError::Busy(id.to_owned()));
        }
        self.registry.clear_disabled(id);
        self.faults.remove(id);
        let Some(p) = self.loaded.iter_mut().find(|p| p.meta.id == id) else {
            return Ok(None);
        };
        p.user_disabled = false;
        if !p.handles.is_empty() {
            return Ok(None);
        }
        let (plugin, meta, source) = (Arc::clone(&p.plugin), p.meta.clone(), p.source);
        Ok(Some(self.pending(plugin, meta, source, false)))
    }

    /// Starts a reload of the plugin with `id`: its fault is cleared, its
    /// handlers are dropped (its views and hooks are gone until it has
    /// registered again) and, when `replacement` is given (a script read
    /// again from its file), that code takes the plugin's place. `Ok(None)`
    /// when there is no such plugin. A `replacement` with another id is
    /// refused.
    pub fn begin_reload(
        &mut self,
        id: &str,
        replacement: Option<Arc<dyn Plugin>>,
    ) -> Result<Option<PendingRegister>, PluginError> {
        if self.is_busy(id) {
            return Err(PluginError::Busy(id.to_owned()));
        }
        let Some(p) = self.loaded.iter_mut().find(|p| p.meta.id == id) else {
            return Ok(None);
        };
        if let Some(new) = replacement {
            let meta = new.meta();
            if meta.id != id {
                return Err(PluginError::Registration(format!(
                    "a reload cannot change the plugin id ('{id}' to '{}')",
                    meta.id
                )));
            }
            if !meta.api_version.compatible_with(API_VERSION) {
                return Err(PluginError::IncompatibleApi {
                    id: meta.id,
                    needs: meta.api_version,
                    host: API_VERSION,
                });
            }
            p.source = new.source();
            p.meta = meta;
            p.plugin = new;
        }
        p.handles.clear();
        p.surfaces.clear();
        p.user_disabled = false;
        let (plugin, meta, source) = (Arc::clone(&p.plugin), p.meta.clone(), p.source);
        self.registry.clear_disabled(id);
        self.faults.remove(id);
        let mut pending = self.pending(plugin, meta, source, false);
        pending.reload = true;
        Ok(Some(pending))
    }

    fn pending(
        &mut self,
        plugin: Arc<dyn Plugin>,
        meta: PluginMeta,
        source: PluginSource,
        load: bool,
    ) -> PendingRegister {
        self.next_ticket = self.next_ticket.wrapping_add(1);
        let ticket = self.next_ticket;
        self.registering.push(Registering {
            ticket,
            meta: meta.clone(),
            source,
            load,
        });
        PendingRegister {
            ticket,
            plugin,
            meta,
            source,
            registry: self.registry.clone(),
            reload: false,
        }
    }

    /// Ends what [`begin_load`](Self::begin_load),
    /// [`begin_enable`](Self::begin_enable) or
    /// [`begin_reload`](Self::begin_reload) started, with what
    /// [`PendingRegister::run`] produced. A plugin that was unloaded
    /// meanwhile stays unloaded: what it registered is dropped here and
    /// the call answers `Ok`. A reload or an enable whose `register`
    /// failed answers the error and leaves the plugin
    /// [`PluginState::Faulted`] with the reason; a first load that failed
    /// leaves nothing.
    pub fn finish(
        &mut self,
        pending: PendingRegister,
        registered: Registered,
    ) -> Result<(), PluginError> {
        let Some(at) = self
            .registering
            .iter()
            .position(|r| r.ticket == pending.ticket)
        else {
            // Unloaded while it registered: its handles drop with
            // `registered`.
            return Ok(());
        };
        let entry = self.registering.remove(at);
        let (handles, surfaces) = match registered.outcome {
            Ok(parts) => parts,
            Err(e) => {
                if !entry.load {
                    self.register_failed(&pending.meta.id, &e);
                }
                return Err(e);
            }
        };
        if entry.load {
            let at = self.place_of(&pending.meta.id);
            self.loaded.insert(
                at,
                LoadedPlugin {
                    plugin: pending.plugin,
                    meta: pending.meta,
                    source: pending.source,
                    surfaces,
                    handles,
                    user_disabled: false,
                },
            );
        } else if let Some(p) = self
            .loaded
            .iter_mut()
            .find(|p| p.meta.id == pending.meta.id)
        {
            p.handles = handles;
            p.surfaces = surfaces;
        }
        Ok(())
    }

    /// Where in `loaded` a plugin that has just loaded goes (QA-2591): a
    /// plugin this host has had before goes back before the first loaded
    /// plugin that was first loaded after it, so the list keeps its order
    /// across an unload and a load; a new one (remembered from now on)
    /// goes last. Always a valid insertion index.
    fn place_of(&mut self, id: &str) -> usize {
        let rank = |order: &[String], id: &str| order.iter().position(|o| o == id);
        let Some(mine) = rank(&self.order, id) else {
            if self.order.len() < ORDER_CAP {
                self.order.push(id.to_owned());
            }
            return self.loaded.len();
        };
        self.loaded
            .iter()
            // A plugin past the cap has no rank and stays behind.
            .position(|p| rank(&self.order, &p.meta.id).is_none_or(|theirs| theirs > mine))
            .unwrap_or(self.loaded.len())
    }

    /// A reload or an enable whose `register` failed (QA-2581): the plugin
    /// stays loaded with nothing registered, so it is FAULTED with the
    /// reason (never ENABLED with no surfaces); Enable and Reload retry.
    fn register_failed(&mut self, id: &str, error: &PluginError) {
        let Some(p) = self.loaded.iter_mut().find(|p| p.meta.id == id) else {
            return;
        };
        p.handles.clear();
        p.surfaces.clear();
        p.user_disabled = false;
        self.registry.mark_faulted(id);
        // The fault's text as every contained fault's: one line, no
        // control characters, at most 80 characters.
        let said = error.to_string();
        let message: String = said
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect();
        self.faults.insert(
            id.to_owned(),
            PluginFault {
                plugin_id: id.to_owned(),
                surface: Surface::Register,
                message,
            },
        );
    }

    /// True while a `register` of the plugin with `id` is running.
    pub fn is_busy(&self, id: &str) -> bool {
        self.registering.iter().any(|r| r.meta.id == id)
    }

    /// Unloads the plugin with `id`, dropping all its handles (deregistering
    /// every handler). Returns true if a plugin was removed. A plugin whose
    /// `register` is still running is removed too (see
    /// [`finish`](Self::finish)).
    pub fn unload(&mut self, id: &str) -> bool {
        let before = self.loaded.len() + self.registering.len();
        self.loaded.retain(|p| p.meta.id != id);
        // A `register` still running is forgotten: `finish` drops what it
        // registered when it returns (it cannot be stopped before).
        self.registering.retain(|r| r.meta.id != id);
        self.faults.remove(id);
        self.registry.clear_disabled(id);
        self.registry.clear_op_refusals(id);
        self.registry.clear_settings_refusals(id);
        self.registry.clear_command_refusals(id);
        self.registry.stores.clear_refusals(id);
        self.registry.stores.forget_handed(id);
        self.registry.forget_access(id);
        self.loaded.len() + self.registering.len() != before
    }

    /// Enables (or re-enables after a fault) the plugin with `id`: clears any
    /// contained-panic fault and, if its handlers were dropped, re-registers
    /// them live. Returns false if there is no such plugin. A panic during
    /// re-registration is contained and surfaces as
    /// [`PluginError::Registration`]. The plugin's `register` runs inside
    /// this call (see [`begin_enable`](Self::begin_enable)).
    pub fn enable(&mut self, id: &str) -> Result<bool, PluginError> {
        let known = self.is_loaded(id);
        if let Some(pending) = self.begin_enable(id)? {
            let registered = pending.run();
            self.finish(pending, registered)?;
        }
        Ok(known)
    }

    /// Disables the plugin with `id`: drops its handles so its handlers stop
    /// dispatching, keeping the plugin so [`enable`](Self::enable) can
    /// re-register it. Returns false if there is no such plugin, or while
    /// its `register` is running ([`is_busy`](Self::is_busy)).
    pub fn disable(&mut self, id: &str) -> bool {
        if self.is_busy(id) {
            return false;
        }
        let Some(p) = self.loaded.iter_mut().find(|p| p.meta.id == id) else {
            return false;
        };
        p.user_disabled = true;
        p.handles.clear();
        true
    }

    /// Drains the registry's contained faults into the per-plugin record so
    /// [`views`](Self::views) reports the FAULTED state and its reason, and
    /// returns how many were newly drained (0 = nothing changed). Call
    /// before building the view (the Extensions tab does, I2).
    pub fn poll_faults(&mut self) -> usize {
        let drained = self.registry.take_faults();
        let n = drained.len();
        for fault in drained {
            self.faults.insert(fault.plugin_id.clone(), fault);
        }
        n
    }

    /// The loaded plugins, in the order each was first loaded (for the
    /// Extensions tab, I2).
    pub fn loaded(&self) -> &[LoadedPlugin] {
        &self.loaded
    }

    /// True if a plugin with `id` is loaded.
    pub fn is_loaded(&self, id: &str) -> bool {
        self.loaded.iter().any(|p| p.meta.id == id)
    }

    /// The live state of the plugin with `id`, if it is loaded.
    pub fn state(&self, id: &str) -> Option<PluginState> {
        if self.is_busy(id) {
            return Some(PluginState::Loading);
        }
        self.loaded.iter().find(|p| p.meta.id == id).map(|p| {
            if p.user_disabled {
                PluginState::Disabled
            } else if self.registry.is_disabled(id) {
                PluginState::Faulted
            } else {
                PluginState::Enabled
            }
        })
    }

    /// A view of every loaded plugin for the Extensions tab (I2), in load
    /// order. Call [`poll_faults`](Self::poll_faults) first to settle the
    /// FAULTED rows.
    pub fn views(&self) -> Vec<PluginView> {
        let ops = self.registry.registered_operations();
        let refused = self.registry.operation_refusals();
        let ops_of = |id: &str| -> Vec<String> {
            ops.iter()
                .filter(|o| o.plugin_id == id)
                .map(|o| o.id.clone())
                .collect()
        };
        let refused_of = |id: &str| -> Vec<(String, String)> {
            refused
                .iter()
                .filter(|r| r.plugin_id == id)
                .map(|r| (r.op.clone(), r.reason.clone()))
                .collect()
        };
        let mut out: Vec<PluginView> = self
            .loaded
            .iter()
            .map(|p| {
                let state = if self.is_busy(&p.meta.id) {
                    PluginState::Loading
                } else if p.user_disabled {
                    PluginState::Disabled
                } else if self.registry.is_disabled(&p.meta.id) {
                    PluginState::Faulted
                } else {
                    PluginState::Enabled
                };
                PluginView {
                    meta: p.meta.clone(),
                    source: p.source,
                    surfaces: p.surfaces.clone(),
                    state,
                    fault: if state == PluginState::Faulted {
                        self.faults.get(&p.meta.id).cloned()
                    } else {
                        None
                    },
                    operations: ops_of(&p.meta.id),
                    refused_operations: refused_of(&p.meta.id),
                }
            })
            .collect();
        // A first load that has not returned from `register` yet.
        out.extend(
            self.registering
                .iter()
                .filter(|r| r.load)
                .map(|r| PluginView {
                    meta: r.meta.clone(),
                    source: r.source,
                    surfaces: Vec::new(),
                    state: PluginState::Loading,
                    fault: None,
                    operations: Vec::new(),
                    refused_operations: Vec::new(),
                }),
        );
        out
    }
}
