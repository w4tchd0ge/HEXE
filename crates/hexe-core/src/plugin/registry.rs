//! The registry-with-handles (architecture rule 8) and hook dispatch.
//!
//! Every registration returns a [`Registration`]; dropping it deregisters the
//! handler. Dispatch runs each hook under [`crate::contain`] so a panicking
//! plugin is contained: it is disabled (every slot it owns is skipped) and the
//! panic is surfaced as a [`PluginFault`], while every other plugin keeps
//! running and the terminal-restore panic hook is never tripped.

use std::collections::HashSet;
use std::fmt;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use crate::contain::contained;
use crate::http::{HttpMessage, Span};
use crate::insertion::{validate, DiscoverOptions, InsertionPoint};
use crate::matcher::{MatchCtx, Matcher, Verdict};
use crate::ops::OpRegistry;

use super::scanner::InsertionDetector;
use super::surface::{
    ContextMenuContributor, HttpHandler, HttpOutcome, MenuContext, MenuItem, ObservedExchange,
    PassiveCheck, PassiveHit, PassiveInput, PluginEffect, PluginFinding,
};
use super::view::{
    config_key, valid_plugin_id, ViewError, ViewEvent, ViewId, ViewModel, ViewProvider,
    ViewResponse, ViewSpec, MAX_PLUGIN_VIEWS, MAX_VIEWS_PER_PLUGIN, MAX_VIEW_ID,
};
use super::{ApiVersion, PluginContext, PluginError};

#[path = "registry_graph.rs"]
mod graph;
#[path = "registry_ops.rs"]
mod ops;

pub use graph::{GraphStats, GraphSystemEntry, GraphWake, PluginPivots};
pub use ops::{
    op_namespace, RefusedOperation, RegisteredOperation, MAX_OP_NAME, MAX_PLUGIN_OPERATIONS,
    PLUGIN_UNLOADED,
};

/// Most refused views remembered per registration (a plugin may offer any
/// number; the rest are only counted).
const MAX_REFUSALS: usize = 16;
/// Most views waiting for a fresh model at once (one entry per view, so
/// this is only reached by ids that are not registered).
const MAX_DIRTY: usize = 2 * MAX_PLUGIN_VIEWS;

/// Which surface a fault happened on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Surface {
    /// An [`HttpHandler`] hook.
    Http,
    /// A [`PassiveCheck`] hook.
    Passive,
    /// A [`ContextMenuContributor`] hook.
    ContextMenu,
    /// An [`InsertionDetector`] hook.
    InsertionDetector,
    /// A [`Matcher`] evaluation.
    Matcher,
    /// A [`ViewProvider`] call (a plugin's tab).
    View,
    /// A declared entity-graph component (EG6).
    GraphComponent,
    /// A declared entity-graph relation kind (EG6).
    GraphRelation,
    /// An entity-graph system (EG6).
    GraphSystem,
    /// An entity-graph pivot provider (EG6).
    GraphPivot,
    /// A transmutation operation (TX-T10).
    Operation,
    /// The plugin's own `register` (a reload or an enable that failed);
    /// no handler is ever registered under it.
    Register,
}

impl Surface {
    /// Short label for the Extensions tab (I2).
    pub const fn label(self) -> &'static str {
        match self {
            Surface::Http => "HTTP handler",
            Surface::Passive => "passive check",
            Surface::ContextMenu => "context menu",
            Surface::InsertionDetector => "insertion detector",
            Surface::Matcher => "matcher",
            Surface::View => "view",
            Surface::GraphComponent => "graph component",
            Surface::GraphRelation => "graph relation",
            Surface::GraphSystem => "graph system",
            Surface::GraphPivot => "graph pivot",
            Surface::Operation => "operation",
            Surface::Register => "register",
        }
    }
}

/// A contained hook panic: the plugin named here was disabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginFault {
    /// The plugin that panicked.
    pub plugin_id: String,
    /// Which surface panicked.
    pub surface: Surface,
    /// The first line of the panic message (control chars stripped, ≤80 chars).
    pub message: String,
}

/// A slot in the registry: one handler, tagged by plugin for disable-on-panic.
struct Slot<T> {
    slot_id: u64,
    plugin_id: String,
    item: T,
}

/// One registered [`ViewProvider`] with the views it was granted.
#[derive(Clone)]
struct ViewSlot {
    provider: Arc<dyn ViewProvider>,
    /// The accepted views, clamped.
    specs: Vec<ViewSpec>,
    /// The views refused, with why (at most [`MAX_REFUSALS`]).
    refused: Vec<RefusedView>,
}

/// A view a plugin registered, as the engine lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredView {
    /// The plugin that owns it.
    pub plugin_id: String,
    /// What the plugin declared, clamped.
    pub spec: ViewSpec,
    /// Which registration of the plugin's provider this is: a number no
    /// other registration in this registry has. A view that is registered
    /// again (its plugin reloaded, or disabled and enabled) comes back
    /// with another, so a front end can tell it holds nothing of the old
    /// provider's any more.
    pub generation: u64,
}

/// A view that was refused at registration (reported, never dropped
/// silently).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedView {
    /// The plugin that offered it.
    pub plugin_id: String,
    /// The view id it offered.
    pub view: String,
    /// Why it was refused.
    pub reason: ViewError,
}

/// Why a view has no model.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ViewCallError {
    /// No enabled plugin has this view (unloaded, disabled or faulted).
    #[error("the view is gone")]
    Gone,
    /// The provider panicked; the plugin is now disabled.
    #[error("{0}")]
    Panicked(String),
}

/// Called (from any thread) when a view was marked dirty.
type ViewWaker = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Inner {
    next_id: u64,
    http: Vec<Slot<Arc<dyn HttpHandler>>>,
    passive: Vec<Slot<Arc<dyn PassiveCheck>>>,
    menu: Vec<Slot<Arc<dyn ContextMenuContributor>>>,
    insertion: Vec<Slot<Arc<dyn InsertionDetector>>>,
    matcher: Vec<Slot<Arc<dyn Matcher>>>,
    views: Vec<Slot<ViewSlot>>,
    /// Views whose plugin said their model changed, oldest first.
    dirty_views: Vec<(String, ViewId)>,
    /// Wakes whoever serves the views when one turns dirty.
    view_waker: Option<ViewWaker>,
    /// The entity-graph surfaces (EG6).
    graph: graph::GraphSlots,
    /// Transmutation operations (TX-T10).
    ops: Vec<Slot<ops::OpSlot>>,
    /// Operations refused at registration, with why.
    op_refusals: Vec<RefusedOperation>,
    /// Plugins disabled by a contained panic.
    disabled: HashSet<String>,
    /// Faults recorded since the last drain.
    faults: Vec<PluginFault>,
    /// Called when a plugin operation's panic disabled its plugin.
    fault_waker: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// The shared registry of plugin handlers (rule 8). Cheap to clone (shares one
/// inner store); the engine holds one and dispatches hooks through it.
#[derive(Clone)]
pub struct PluginRegistry {
    inner: Arc<Mutex<Inner>>,
    /// How many graph systems are registered, readable without the lock
    /// (the world task asks on every batch).
    graph_live: Arc<AtomicUsize>,
    /// The live operation registry plugin operations are filed in
    /// (TX-T10): the built-ins plus every enabled plugin's operations.
    ops: OpRegistry,
}

impl Default for PluginRegistry {
    fn default() -> Self {
        Self {
            inner: Arc::default(),
            graph_live: Arc::default(),
            ops: OpRegistry::live(),
        }
    }
}

impl fmt::Debug for PluginRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let inner = self.lock();
        f.debug_struct("PluginRegistry")
            .field("http", &inner.http.len())
            .field("passive", &inner.passive.len())
            .field("menu", &inner.menu.len())
            .field("insertion", &inner.insertion.len())
            .field("matcher", &inner.matcher.len())
            .field("views", &inner.views.len())
            .field("graph_systems", &inner.graph.system_count())
            .field("operations", &inner.ops.len())
            .field("disabled", &inner.disabled.len())
            .field("faults", &inner.faults.len())
            .finish()
    }
}

impl PluginRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // No hook is ever called while the lock is held (handlers are cloned
        // out first), so a contained panic cannot poison it; recover anyway.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn next_id(inner: &mut Inner) -> u64 {
        inner.next_id = inner.next_id.wrapping_add(1);
        inner.next_id
    }

    /// Registers an [`HttpHandler`]; the handle deregisters on drop.
    pub fn register_http_handler(
        &self,
        plugin_id: &str,
        handler: Arc<dyn HttpHandler>,
    ) -> Result<Registration, PluginError> {
        check_api(&handler.meta().id, handler.meta().api_version)?;
        let slot_id = {
            let mut inner = self.lock();
            let slot_id = Self::next_id(&mut inner);
            inner.http.push(Slot {
                slot_id,
                plugin_id: plugin_id.to_owned(),
                item: handler,
            });
            slot_id
        };
        Ok(self.handle(Surface::Http, slot_id))
    }

    /// Registers a [`PassiveCheck`]; the handle deregisters on drop.
    pub fn register_passive_check(
        &self,
        plugin_id: &str,
        check: Arc<dyn PassiveCheck>,
    ) -> Result<Registration, PluginError> {
        check_api(&check.meta().id, check.meta().api_version)?;
        let slot_id = {
            let mut inner = self.lock();
            let slot_id = Self::next_id(&mut inner);
            inner.passive.push(Slot {
                slot_id,
                plugin_id: plugin_id.to_owned(),
                item: check,
            });
            slot_id
        };
        Ok(self.handle(Surface::Passive, slot_id))
    }

    /// Registers a [`ContextMenuContributor`]; the handle deregisters on drop.
    pub fn register_context_menu(
        &self,
        plugin_id: &str,
        contributor: Arc<dyn ContextMenuContributor>,
    ) -> Result<Registration, PluginError> {
        check_api(&contributor.meta().id, contributor.meta().api_version)?;
        let slot_id = {
            let mut inner = self.lock();
            let slot_id = Self::next_id(&mut inner);
            inner.menu.push(Slot {
                slot_id,
                plugin_id: plugin_id.to_owned(),
                item: contributor,
            });
            slot_id
        };
        Ok(self.handle(Surface::ContextMenu, slot_id))
    }

    /// Registers an [`InsertionDetector`]; the handle deregisters on drop.
    pub fn register_insertion_detector(
        &self,
        plugin_id: &str,
        detector: Arc<dyn InsertionDetector>,
    ) -> Result<Registration, PluginError> {
        check_api(&detector.meta().id, detector.meta().api_version)?;
        let slot_id = {
            let mut inner = self.lock();
            let slot_id = Self::next_id(&mut inner);
            inner.insertion.push(Slot {
                slot_id,
                plugin_id: plugin_id.to_owned(),
                item: detector,
            });
            slot_id
        };
        Ok(self.handle(Surface::InsertionDetector, slot_id))
    }

    /// Registers a [`Matcher`]; the handle deregisters on drop. Built-in and
    /// third-party matchers load the same way (CLAUDE.md "Scanner design
    /// decisions").
    pub fn register_matcher(
        &self,
        plugin_id: &str,
        matcher: Arc<dyn Matcher>,
    ) -> Result<Registration, PluginError> {
        check_api(matcher.meta().id.as_str(), matcher.meta().api_version)?;
        let slot_id = {
            let mut inner = self.lock();
            let slot_id = Self::next_id(&mut inner);
            inner.matcher.push(Slot {
                slot_id,
                plugin_id: plugin_id.to_owned(),
                item: matcher,
            });
            slot_id
        };
        Ok(self.handle(Surface::Matcher, slot_id))
    }

    /// Registers a [`ViewProvider`]; the handle deregisters on drop. Its
    /// [`ViewProvider::view_specs`] is called once, here, contained. Each
    /// view is checked on its own: one that is refused (a bad plugin id, no
    /// panes or too many, a duplicate id, a taken config key, a cap) is
    /// recorded ([`PluginRegistry::view_refusals`]) and the others stand.
    /// The [`ViewNotifier`] is how the plugin says a view's model changed.
    pub fn register_view(
        &self,
        plugin_id: &str,
        provider: Arc<dyn ViewProvider>,
    ) -> Result<(Registration, ViewNotifier), PluginError> {
        let (offered, unreadable) = contained(|| (provider.view_specs(), provider.refused_specs()))
            .map_err(|msg| PluginError::Registration(format!("view_specs panicked: {msg}")))?;
        let slot_id = {
            let mut inner = self.lock();
            let mut specs: Vec<ViewSpec> = Vec::new();
            // What the provider itself could not declare comes first: the
            // id is the plugin's own text, cut here.
            let mut refused: Vec<RefusedView> = unreadable
                .into_iter()
                .take(MAX_REFUSALS)
                .map(|(mut view, reason)| {
                    if view.len() > MAX_VIEW_ID {
                        let mut cut = MAX_VIEW_ID;
                        while !view.is_char_boundary(cut) {
                            cut -= 1;
                        }
                        view.truncate(cut);
                    }
                    RefusedView {
                        plugin_id: plugin_id.to_owned(),
                        view,
                        reason,
                    }
                })
                .collect();
            let mut dropped = 0usize;
            for mut spec in offered {
                let reason = refusal(&inner, plugin_id, &specs, &spec);
                match reason {
                    None => {
                        spec.clamp();
                        specs.push(spec);
                    }
                    Some(reason) if refused.len() < MAX_REFUSALS => refused.push(RefusedView {
                        plugin_id: plugin_id.to_owned(),
                        view: spec.id.as_str().to_owned(),
                        reason,
                    }),
                    Some(_) => dropped += 1,
                }
            }
            if !refused.is_empty() {
                tracing::warn!(
                    plugin = plugin_id,
                    refused = refused.len() + dropped,
                    "plugin views refused"
                );
            }
            let slot_id = Self::next_id(&mut inner);
            inner.views.push(Slot {
                slot_id,
                plugin_id: plugin_id.to_owned(),
                item: ViewSlot {
                    provider,
                    specs,
                    refused,
                },
            });
            slot_id
        };
        let notifier = ViewNotifier {
            plugin_id: plugin_id.to_owned(),
            inner: Arc::downgrade(&self.inner),
        };
        Ok((self.handle(Surface::View, slot_id), notifier))
    }

    /// The views of every enabled plugin, in registration order. A plugin
    /// that is disabled, unloaded or faulted exposes none.
    pub fn views(&self) -> Vec<RegisteredView> {
        let inner = self.lock();
        listed(&inner, false)
    }

    /// The views of plugins a contained panic disabled: nothing calls them
    /// any more, but the front end may keep their tabs to show the fault
    /// until the plugin is reloaded or unloaded.
    pub fn faulted_views(&self) -> Vec<RegisteredView> {
        let inner = self.lock();
        listed(&inner, true)
    }

    /// The views refused at registration, for every plugin still
    /// registered.
    pub fn view_refusals(&self) -> Vec<RefusedView> {
        let inner = self.lock();
        inner
            .views
            .iter()
            .flat_map(|s| s.item.refused.iter().cloned())
            .collect()
    }

    /// What `view` of `plugin_id` shows now: its provider's
    /// [`ViewProvider::view_model`], contained and clamped
    /// ([`ViewModel::clamp`]). A panic disables the plugin, records a
    /// [`PluginFault`] on [`Surface::View`] and comes back as
    /// [`ViewCallError::Panicked`]. May take as long as the plugin does:
    /// never call it on a thread that must not wait.
    pub fn view_model(&self, plugin_id: &str, view: &ViewId) -> Result<ViewModel, ViewCallError> {
        let Some(provider) = self.view_provider(plugin_id, view) else {
            return Err(ViewCallError::Gone);
        };
        // The clamp runs inside the containment too: it only reads and
        // cuts what the plugin built, but that is still the plugin's data.
        match contained(|| {
            let mut model = provider.view_model(view);
            model.clamp();
            model
        }) {
            Ok(model) => Ok(model),
            Err(msg) => {
                self.record_fault(plugin_id, Surface::View, msg.clone());
                Err(ViewCallError::Panicked(msg))
            }
        }
    }

    /// Hands `event` to `view` of `plugin_id`
    /// ([`ViewProvider::on_view_event`]) and returns its answer, contained
    /// and clamped ([`ViewResponse::clamp_for`]): the effects of an event
    /// that allows none are removed here, before anything leaves the
    /// engine. An event that cannot be sent (an action id that is not
    /// one) answers nothing without calling the plugin. A panic disables
    /// the plugin as in [`PluginRegistry::view_model`]. May take as long
    /// as the plugin does.
    pub fn view_event(
        &self,
        plugin_id: &str,
        view: &ViewId,
        mut event: ViewEvent,
    ) -> Result<ViewResponse, ViewCallError> {
        let Some(provider) = self.view_provider(plugin_id, view) else {
            return Err(ViewCallError::Gone);
        };
        if !event.clamp() {
            return Ok(ViewResponse::default());
        }
        match contained(|| {
            let mut response = provider.on_view_event(view, event.clone());
            let dropped = response.clamp_for(&event);
            (response, dropped)
        }) {
            Ok((response, dropped)) => {
                if dropped > 0 {
                    tracing::debug!(plugin = plugin_id, dropped, "plugin view effects dropped");
                }
                Ok(response)
            }
            Err(msg) => {
                self.record_fault(plugin_id, Surface::View, msg.clone());
                Err(ViewCallError::Panicked(msg))
            }
        }
    }

    /// The provider of `view` of `plugin_id`, while the plugin is enabled.
    fn view_provider(&self, plugin_id: &str, view: &ViewId) -> Option<Arc<dyn ViewProvider>> {
        let inner = self.lock();
        if inner.disabled.contains(plugin_id) {
            return None;
        }
        inner
            .views
            .iter()
            .filter(|s| s.plugin_id == plugin_id)
            .find(|s| s.item.specs.iter().any(|spec| spec.id == *view))
            .map(|s| Arc::clone(&s.item.provider))
    }

    /// Takes the views marked dirty since the last call, oldest first.
    pub fn take_dirty_views(&self) -> Vec<(String, ViewId)> {
        std::mem::take(&mut self.lock().dirty_views)
    }

    /// Sets what is called when a view is marked dirty
    /// ([`ViewNotifier::invalidate`]). It runs on the plugin's thread with
    /// no lock held and must return at once (wake a worker, nothing more).
    pub fn set_view_waker(&self, waker: Option<Arc<dyn Fn() + Send + Sync>>) {
        self.lock().view_waker = waker;
    }

    fn handle(&self, surface: Surface, slot_id: u64) -> Registration {
        let inner = Arc::clone(&self.inner);
        Registration::new(move || {
            let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
            match surface {
                Surface::Http => guard.http.retain(|s| s.slot_id != slot_id),
                Surface::Passive => guard.passive.retain(|s| s.slot_id != slot_id),
                Surface::ContextMenu => guard.menu.retain(|s| s.slot_id != slot_id),
                Surface::InsertionDetector => guard.insertion.retain(|s| s.slot_id != slot_id),
                Surface::Matcher => guard.matcher.retain(|s| s.slot_id != slot_id),
                Surface::View => guard.views.retain(|s| s.slot_id != slot_id),
                Surface::Operation => guard.ops.retain(|s| s.slot_id != slot_id),
                Surface::GraphComponent
                | Surface::GraphRelation
                | Surface::GraphSystem
                | Surface::GraphPivot => {
                    guard.graph.remove(surface, slot_id);
                }
                // Names a fault only: nothing is registered under it.
                Surface::Register => {}
            }
        })
    }

    fn record_fault(&self, plugin_id: &str, surface: Surface, message: String) {
        let why = ops::fault_text(surface, &message);
        ops::fault_in(&mut self.lock(), plugin_id, surface, message);
        // Its operations are not listed any more, and a step of theirs says
        // why.
        self.ops.set_plugin_fault(plugin_id, Some(why));
        self.ops.touch();
    }

    /// Sets what is called (outside the lock, on the thread of the failing
    /// call) when a plugin operation's contained panic disabled its plugin:
    /// the engine settles the fault and refreshes the plugin rows. It must
    /// return at once.
    pub fn set_fault_waker(&self, waker: Option<Arc<dyn Fn() + Send + Sync>>) {
        self.lock().fault_waker = waker;
    }

    /// Drains the faults recorded since the last call (for the Extensions tab).
    pub fn take_faults(&self) -> Vec<PluginFault> {
        std::mem::take(&mut self.lock().faults)
    }

    /// Marks `plugin_id` disabled without a hook fault of its own: the
    /// host's record of a `register` that failed on a reload or an enable
    /// (the host keeps the reason).
    pub(super) fn mark_faulted(&self, plugin_id: &str) {
        {
            let mut inner = self.lock();
            inner.disabled.insert(plugin_id.to_owned());
            ops::set_alive(&inner, plugin_id, false);
        }
        self.ops.touch();
    }

    /// True if `plugin_id` was disabled by a contained panic.
    pub fn is_disabled(&self, plugin_id: &str) -> bool {
        self.lock().disabled.contains(plugin_id)
    }

    /// Clears a contained-panic disable for `plugin_id` (the Extensions tab
    /// re-enabling or reloading a faulted plugin, I2). Its handlers run
    /// again on the next dispatch.
    pub fn clear_disabled(&self, plugin_id: &str) -> bool {
        let (cleared, waker) = {
            let mut inner = self.lock();
            inner.graph.forgive(plugin_id);
            let cleared = inner.disabled.remove(plugin_id);
            // Its operations still registered run again.
            ops::set_alive(&inner, plugin_id, true);
            (cleared, inner.graph.waker())
        };
        if cleared {
            self.ops.set_plugin_fault(plugin_id, None);
            self.ops.touch();
        }
        // A re-enabled plugin's graph systems run again: the runtime looks.
        if cleared {
            if let Some(wake) = waker {
                wake(GraphWake::Systems);
            }
        }
        cleared
    }

    /// Number of live handlers across all surfaces (tests / diagnostics).
    pub fn handler_count(&self) -> usize {
        let inner = self.lock();
        inner.http.len()
            + inner.passive.len()
            + inner.menu.len()
            + inner.insertion.len()
            + inner.matcher.len()
    }

    /// Number of registered view providers (not counted as handlers: a
    /// view sees no traffic of its own).
    pub fn view_provider_count(&self) -> usize {
        self.lock().views.len()
    }

    // ---- dispatch ---------------------------------------------------------

    /// Runs every enabled [`HttpHandler::on_request`] hook, contained.
    pub fn on_request(&self, request: &HttpMessage, cx: &PluginContext) -> Vec<HttpOutcome> {
        let handlers = self.enabled_http();
        let mut out = Vec::new();
        for (plugin_id, handler) in handlers {
            match contained(|| handler.on_request(request, cx)) {
                Ok(o) if !o.is_empty() => out.push(o),
                Ok(_) => {}
                Err(msg) => self.record_fault(&plugin_id, Surface::Http, msg),
            }
        }
        out
    }

    /// Runs every enabled [`HttpHandler::on_response`] hook, contained.
    pub fn on_response(
        &self,
        request: &HttpMessage,
        response: &HttpMessage,
        cx: &PluginContext,
    ) -> Vec<HttpOutcome> {
        let handlers = self.enabled_http();
        let mut out = Vec::new();
        for (plugin_id, handler) in handlers {
            match contained(|| handler.on_response(request, response, cx)) {
                Ok(o) if !o.is_empty() => out.push(o),
                Ok(_) => {}
                Err(msg) => self.record_fault(&plugin_id, Surface::Http, msg),
            }
        }
        out
    }

    /// Runs every enabled [`PassiveCheck::inspect`] hook, contained.
    pub fn passive_findings(
        &self,
        exchange: &ObservedExchange<'_>,
        cx: &PluginContext,
    ) -> Vec<PluginFinding> {
        let checks = {
            let inner = self.lock();
            enabled(&inner.passive, &inner.disabled)
        };
        let mut out = Vec::new();
        for (plugin_id, check) in checks {
            match contained(|| check.inspect(exchange, cx)) {
                Ok(mut findings) => out.append(&mut findings),
                Err(msg) => self.record_fault(&plugin_id, Surface::Passive, msg),
            }
        }
        out
    }

    /// Runs every enabled [`PassiveCheck::observe`] hook, contained: each
    /// hit with the id of the surface that raised it (SC2).
    pub fn passive_hits(
        &self,
        input: &PassiveInput<'_>,
        cx: &PluginContext,
    ) -> Vec<(String, PassiveHit)> {
        let checks = {
            let inner = self.lock();
            inner
                .passive
                .iter()
                .filter(|s| !inner.disabled.contains(&s.plugin_id))
                .map(|s| (s.plugin_id.clone(), Arc::clone(&s.item)))
                .collect::<Vec<_>>()
        };
        let mut out = Vec::new();
        for (plugin_id, check) in checks {
            let id = check.meta().id.clone();
            match contained(|| check.observe(input, cx)) {
                Ok(hits) => out.extend(hits.into_iter().map(|h| (id.clone(), h))),
                Err(msg) => self.record_fault(&plugin_id, Surface::Passive, msg),
            }
        }
        out
    }

    /// The ids of the enabled passive-check surfaces, in registration order.
    pub fn passive_check_ids(&self) -> Vec<String> {
        let inner = self.lock();
        inner
            .passive
            .iter()
            .filter(|s| !inner.disabled.contains(&s.plugin_id))
            .map(|s| s.item.meta().id.clone())
            .collect()
    }

    /// Collects declared context-menu items from every enabled contributor.
    ///
    /// Items are tagged with their plugin id so [`invoke_menu`](Self::invoke_menu)
    /// can route the invocation back to the right contributor.
    pub fn context_menu_items(&self, cx: &MenuContext) -> Vec<(String, MenuItem)> {
        let contributors = {
            let inner = self.lock();
            enabled(&inner.menu, &inner.disabled)
        };
        let mut out = Vec::new();
        for (plugin_id, contributor) in contributors {
            match contained(|| contributor.items(cx)) {
                Ok(items) => {
                    for item in items {
                        out.push((plugin_id.clone(), item));
                    }
                }
                Err(msg) => self.record_fault(&plugin_id, Surface::ContextMenu, msg),
            }
        }
        out
    }

    /// Invokes a context-menu item on the contributor that declared it.
    pub fn invoke_menu(
        &self,
        plugin_id: &str,
        item_id: &str,
        cx: &MenuContext,
    ) -> Vec<PluginEffect> {
        let contributor = {
            let inner = self.lock();
            if inner.disabled.contains(plugin_id) {
                None
            } else {
                inner
                    .menu
                    .iter()
                    .find(|s| s.plugin_id == plugin_id)
                    .map(|s| Arc::clone(&s.item))
            }
        };
        let Some(contributor) = contributor else {
            return Vec::new();
        };
        match contained(|| contributor.invoke(item_id, cx)) {
            Ok(effects) => effects,
            Err(msg) => {
                self.record_fault(plugin_id, Surface::ContextMenu, msg);
                Vec::new()
            }
        }
    }

    /// Runs every enabled [`InsertionDetector`], contained, and returns one
    /// validated, sorted, non-overlapping set of points (rule 7). A point a
    /// detector emits out of bounds or overlapping an earlier one is dropped,
    /// not fatal; a detector that panics is disabled.
    ///
    /// This is the pluggable path the scanner's insertion-mode reveal and the
    /// `rewrite.point` addressing build on (spec §5); the built-in detector
    /// ([`BuiltinInsertionDetector`](super::scanner::BuiltinInsertionDetector))
    /// registers through it like any plugin.
    pub fn discover_insertion_points(
        &self,
        request: &HttpMessage,
        options: DiscoverOptions,
    ) -> Vec<InsertionPoint> {
        let detectors = {
            let inner = self.lock();
            enabled(&inner.insertion, &inner.disabled)
        };
        let mut points = Vec::new();
        for (plugin_id, detector) in detectors {
            match contained(|| detector.detect(request, options)) {
                Ok(found) => {
                    for dp in found {
                        if let Ok(p) = dp.resolve(request) {
                            points.push(p);
                        }
                    }
                }
                Err(msg) => self.record_fault(&plugin_id, Surface::InsertionDetector, msg),
            }
        }
        points.sort_by_key(|p| (p.span.start, p.span.end));
        // Keep the set valid even when two detectors overlap (rule 7).
        let mut kept: Vec<InsertionPoint> = Vec::with_capacity(points.len());
        for p in points {
            let mut spans: Vec<Span> = kept.last().map(|k| k.span).into_iter().collect();
            spans.push(p.span);
            if validate(request.as_bytes(), &spans).is_ok() {
                kept.push(p);
            }
        }
        kept
    }

    /// The ids of every enabled registered matcher, for discovery / the check
    /// loader's `[[detect.of]]` resolution.
    pub fn matcher_ids(&self) -> Vec<String> {
        let inner = self.lock();
        inner
            .matcher
            .iter()
            .filter(|s| !inner.disabled.contains(&s.plugin_id))
            .map(|s| s.item.meta().id.to_string())
            .collect()
    }

    /// Resolves an enabled matcher by its metadata id (the last registered wins
    /// on a duplicate id).
    pub fn matcher(&self, matcher_id: &str) -> Option<Arc<dyn Matcher>> {
        let inner = self.lock();
        inner
            .matcher
            .iter()
            .rev()
            .filter(|s| !inner.disabled.contains(&s.plugin_id))
            .find(|s| s.item.meta().id.as_str() == matcher_id)
            .map(|s| Arc::clone(&s.item))
    }

    /// Evaluates the matcher with id `matcher_id` over `ctx`, contained: a
    /// panicking matcher is disabled and `None` is returned (treated as an
    /// inconclusive miss by the caller), never tripping the panic hook. Returns
    /// `None` if no such enabled matcher is registered.
    pub fn evaluate_matcher(&self, matcher_id: &str, ctx: &MatchCtx<'_>) -> Option<Verdict> {
        // Resolve the slot's plugin id with the matcher, so a contained panic
        // disables the right plugin.
        let found = {
            let inner = self.lock();
            inner
                .matcher
                .iter()
                .rev()
                .filter(|s| !inner.disabled.contains(&s.plugin_id))
                .find(|s| s.item.meta().id.as_str() == matcher_id)
                .map(|s| (s.plugin_id.clone(), Arc::clone(&s.item)))
        };
        let (plugin_id, matcher) = found?;
        match contained(|| matcher.evaluate(ctx)) {
            Ok(verdict) => Some(verdict),
            Err(msg) => {
                self.record_fault(&plugin_id, Surface::Matcher, msg);
                None
            }
        }
    }

    fn enabled_http(&self) -> Vec<(String, Arc<dyn HttpHandler>)> {
        let inner = self.lock();
        enabled(&inner.http, &inner.disabled)
    }
}

/// Clones out the enabled handlers of one surface, so hooks run without holding
/// the registry lock (a hook must never re-enter the registry under the lock).
fn enabled<T: Clone>(slots: &[Slot<T>], disabled: &HashSet<String>) -> Vec<(String, T)> {
    slots
        .iter()
        .filter(|s| !disabled.contains(&s.plugin_id))
        .map(|s| (s.plugin_id.clone(), s.item.clone()))
        .collect()
}

/// The registered views of the plugins that are (`faulted`) or are not in
/// the disabled set.
fn listed(inner: &Inner, faulted: bool) -> Vec<RegisteredView> {
    inner
        .views
        .iter()
        .filter(|s| inner.disabled.contains(&s.plugin_id) == faulted)
        .flat_map(|s| {
            s.item.specs.iter().map(|spec| RegisteredView {
                plugin_id: s.plugin_id.clone(),
                spec: spec.clone(),
                generation: s.slot_id,
            })
        })
        .collect()
}

/// Why `spec`, offered by `plugin_id` after the `accepted` ones of the same
/// registration, cannot be registered; `None` when it can.
fn refusal(
    inner: &Inner,
    plugin_id: &str,
    accepted: &[ViewSpec],
    spec: &ViewSpec,
) -> Option<ViewError> {
    if !valid_plugin_id(plugin_id) {
        return Some(ViewError::BadPluginId);
    }
    if let Err(e) = spec.validate() {
        return Some(e);
    }
    let own = || {
        inner
            .views
            .iter()
            .filter(|s| s.plugin_id == plugin_id)
            .flat_map(|s| s.item.specs.iter())
            .chain(accepted.iter())
    };
    if own().any(|s| s.id == spec.id) {
        return Some(ViewError::Duplicate);
    }
    if own().count() >= MAX_VIEWS_PER_PLUGIN {
        return Some(ViewError::TooManyViews);
    }
    let total = inner
        .views
        .iter()
        .map(|s| s.item.specs.len())
        .sum::<usize>()
        + accepted.len();
    if total >= MAX_PLUGIN_VIEWS {
        return Some(ViewError::TooManyPluginViews);
    }
    // `a.b` and `a-b` share a config key: the first to register keeps it.
    let key = config_key(plugin_id, spec.id.as_str());
    inner
        .views
        .iter()
        .filter(|s| s.plugin_id != plugin_id)
        .find(|s| {
            s.item
                .specs
                .iter()
                .any(|o| config_key(&s.plugin_id, o.id.as_str()) == key)
        })
        .map(|s| ViewError::KeyTaken(s.plugin_id.clone()))
}

fn check_api(id: &str, needs: ApiVersion) -> Result<(), PluginError> {
    if needs.compatible_with(super::API_VERSION) {
        Ok(())
    } else {
        Err(PluginError::IncompatibleApi {
            id: id.to_owned(),
            needs,
            host: super::API_VERSION,
        })
    }
}

/// A deregistration handle (rule 8). Dropping it removes the handler it
/// registered. Keep it alive for as long as the handler should be active.
#[must_use = "dropping the Registration immediately deregisters the handler"]
pub struct Registration {
    deregister: Option<Box<dyn FnOnce() + Send>>,
}

impl Registration {
    fn new(deregister: impl FnOnce() + Send + 'static) -> Self {
        Self {
            deregister: Some(Box::new(deregister)),
        }
    }

    /// Deregisters now rather than on drop (equivalent to `drop(self)`).
    pub fn deregister(mut self) {
        if let Some(f) = self.deregister.take() {
            f();
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Some(f) = self.deregister.take() {
            f();
        }
    }
}

impl fmt::Debug for Registration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registration")
            .field("active", &self.deregister.is_some())
            .finish()
    }
}

/// Collects a plugin's [`Registration`]s during [`Plugin::register`](super::Plugin::register).
///
/// A plugin registers its surfaces through this; the handles are kept by the
/// [`PluginHost`](super::PluginHost) and dropped together on unload.
pub struct Registrar<'a> {
    registry: &'a PluginRegistry,
    plugin_id: String,
    handles: std::cell::RefCell<Vec<Registration>>,
    /// Which surfaces the plugin registered, in order (for the Extensions
    /// tab, I2).
    surfaces: std::cell::RefCell<Vec<Surface>>,
}

impl<'a> Registrar<'a> {
    pub(super) fn new(registry: &'a PluginRegistry, plugin_id: String) -> Self {
        // A plugin that registers again starts with no refused operations.
        registry.clear_op_refusals(&plugin_id);
        Self {
            registry,
            plugin_id,
            handles: std::cell::RefCell::new(Vec::new()),
            surfaces: std::cell::RefCell::new(Vec::new()),
        }
    }

    /// Registers an [`HttpHandler`].
    pub fn http_handler(&self, handler: Arc<dyn HttpHandler>) -> Result<(), PluginError> {
        let reg = self
            .registry
            .register_http_handler(&self.plugin_id, handler)?;
        self.handles.borrow_mut().push(reg);
        self.surfaces.borrow_mut().push(Surface::Http);
        Ok(())
    }

    /// Registers a [`PassiveCheck`].
    pub fn passive_check(&self, check: Arc<dyn PassiveCheck>) -> Result<(), PluginError> {
        let reg = self
            .registry
            .register_passive_check(&self.plugin_id, check)?;
        self.handles.borrow_mut().push(reg);
        self.surfaces.borrow_mut().push(Surface::Passive);
        Ok(())
    }

    /// Registers a [`ContextMenuContributor`].
    pub fn context_menu(
        &self,
        contributor: Arc<dyn ContextMenuContributor>,
    ) -> Result<(), PluginError> {
        let reg = self
            .registry
            .register_context_menu(&self.plugin_id, contributor)?;
        self.handles.borrow_mut().push(reg);
        self.surfaces.borrow_mut().push(Surface::ContextMenu);
        Ok(())
    }

    /// Registers an [`InsertionDetector`].
    pub fn insertion_detector(
        &self,
        detector: Arc<dyn InsertionDetector>,
    ) -> Result<(), PluginError> {
        let reg = self
            .registry
            .register_insertion_detector(&self.plugin_id, detector)?;
        self.handles.borrow_mut().push(reg);
        self.surfaces.borrow_mut().push(Surface::InsertionDetector);
        Ok(())
    }

    /// Registers a [`Matcher`].
    pub fn matcher(&self, matcher: Arc<dyn Matcher>) -> Result<(), PluginError> {
        let reg = self.registry.register_matcher(&self.plugin_id, matcher)?;
        self.handles.borrow_mut().push(reg);
        self.surfaces.borrow_mut().push(Surface::Matcher);
        Ok(())
    }

    /// Registers a [`ViewProvider`]: the plugin's tabs. The returned
    /// [`ViewNotifier`] tells hexe a view's model changed. A view that is
    /// refused does not fail the call; the Extensions tab lists it.
    pub fn view(&self, provider: Arc<dyn ViewProvider>) -> Result<ViewNotifier, PluginError> {
        let (reg, notifier) = self.registry.register_view(&self.plugin_id, provider)?;
        self.handles.borrow_mut().push(reg);
        self.surfaces.borrow_mut().push(Surface::View);
        Ok(notifier)
    }

    /// Consumes the registrar, returning the handles and the surfaces the
    /// plugin registered (the Extensions tab lists the surfaces, I2).
    pub(super) fn into_parts(self) -> (Vec<Registration>, Vec<Surface>) {
        (self.handles.into_inner(), self.surfaces.into_inner())
    }
}

impl fmt::Debug for Registrar<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registrar")
            .field("plugin_id", &self.plugin_id)
            .field("handles", &self.handles.borrow().len())
            .finish()
    }
}

/// How a plugin says "this view's model changed": cheap, never blocks,
/// callable from any thread (a hook, a timer of the plugin's own). hexe
/// then asks for the model once, however many times it was called in
/// between. Obtained from [`Registrar::view`]; it does nothing once the
/// registry is gone.
#[derive(Clone)]
pub struct ViewNotifier {
    plugin_id: String,
    // Weak: the provider usually keeps its notifier, and the registry keeps
    // the provider.
    inner: Weak<Mutex<Inner>>,
}

impl ViewNotifier {
    /// Marks `view` dirty.
    pub fn invalidate(&self, view: &ViewId) {
        let Some(inner) = self.inner.upgrade() else {
            return;
        };
        let waker = {
            let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
            let known = guard
                .dirty_views
                .iter()
                .any(|(p, v)| *p == self.plugin_id && v == view);
            if !known && guard.dirty_views.len() < MAX_DIRTY {
                guard
                    .dirty_views
                    .push((self.plugin_id.clone(), view.clone()));
            }
            guard.view_waker.clone()
        };
        // Outside the lock: the waker is the engine's, not ours.
        if let Some(wake) = waker {
            wake();
        }
    }
}

impl fmt::Debug for ViewNotifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ViewNotifier")
            .field("plugin_id", &self.plugin_id)
            .finish_non_exhaustive()
    }
}
