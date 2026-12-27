//! The Rhai scripting bridge: a script registers through the same boundary as
//! a native plugin (CLAUDE.md "Plugins (I1)").
//!
//! A Rhai script implements one or more surfaces by defining functions:
//!
//! - `fn inspect(msg)` → an array of finding maps — a [`PassiveCheck`].
//! - `fn on_request(req)` / `fn on_response(req, resp)` → an outcome map — an
//!   [`HttpHandler`].
//! - `fn context_menu(cx)` → an array of item maps (`#{ id, label }`), with an
//!   optional `fn invoke(item_id, cx)` → an array of effect maps — a
//!   [`ContextMenuContributor`].
//! - `fn detect(req)` → an array of point maps (`#{ start, end, context }`) — an
//!   [`InsertionDetector`](super::scanner::InsertionDetector).
//! - `fn graph()` (a declaration map), `fn on_graph_change(changes)` and
//!   `fn graph_pivots(entity)` (+ optional `fn graph_invoke(item, key)`) —
//!   the entity graph's surfaces, with the `graph_*` functions (EG6, see
//!   `rhai_graph`).
//! - `fn views()` → an array of view maps, with `fn view(id)` → a model map
//!   and an optional `fn on_view_event(id, ev)` → a response map — a
//!   [`ViewProvider`](super::view::ViewProvider): the script's tabs (TV5,
//!   the maps are described in `rhai_views`).
//! - `fn operations()` → an array of operation maps, with
//!   `fn run_operation(name, input, args)` → a blob: transmutation
//!   operations for the Transmuter's recipes (TX-T10, see `rhai_ops`).
//! - `fn settings()` → `#{ title, fields: [...] }`: the script's settings
//!   section (PC2, the field maps are described in `rhai_fields`), read
//!   once at registration, with an optional `fn on_settings_changed(keys)`.
//!   Not a surface by itself: a script needs one of the functions above.
//! - `fn commands()` → an array of `#{ id, title, hint, key }` maps, with
//!   `fn run_command(id, cx)` → `#{ effects: [...] }` (or `()`): global
//!   commands the user runs from the palette, the Space menu, a key they
//!   bound or Extensions (PC3, API 1.5, see `rhai_commands`). `cx` is the
//!   map `context_menu(cx)` gets. A bare script may declare them.
//! - `fn tools()` → an array of `#{ id, title, hint, input, args }` maps,
//!   with `fn tool_run(id, input, args)` → `#{ lines: [...], findings: [...] }`:
//!   plugin tools the user runs as jobs, pure sandboxed computation whose
//!   lines stream into job scrollback and whose findings become drafts
//!   (PC10, API 1.8, see `rhai_tools`). `input` is shaped by the
//!   declaration (`#{ hosts: [...] }`, `#{ exchanges: [...] }`, `#{ text }`,
//!   `#{}`); `args` is a map of field values. A bare script may declare
//!   them.
//!
//! Settings and storage (PC2, API 1.4), in hook functions other than the
//! pure tool functions: `setting(key)` → the value of a declared field
//! (what the user set, else the default) or `()`; `setting_secret(key)` →
//! the secret's text for a directory plugin granted `secrets`, else `()`
//! (a bare script can hold no capability: `()` and a refusal
//! `needs a plugin.toml`, and a `secret: true` field of its `settings()`
//! is left out); `store_get(scope, key)` → the stored value or `()`,
//! `store_set(scope, key, value)` (`()` removes the key) and
//! `store_available(scope)`, with scope `"project"` or `"user"`: a JSON
//! store that survives reload and restart ([`PluginStore`]). As with
//! `state_set`, `store_set` is refused inside `view(id)`.
//!
//! A script's hook functions keep nothing between two calls: each call runs
//! in a fresh engine. What a script must remember (the hosts it has seen,
//! the row the user selected) it puts in its **store** with
//! `state_set(key, value)` and reads with `state_get(key)` ([`Store`]): one
//! small map per loaded script, shared by its hook functions, bounded in
//! keys and bytes, gone when the script is unloaded. After any hook call
//! that wrote to the store, hexe asks the script's views for their models
//! again: that is how a script says "my view changed". `view(id)` itself
//! only reads.
//!
//! `tools()` and `tool_run(id, input, args)` are the explicit exception:
//! they run through [`call_pure`], with a fresh empty scope and only the
//! sandboxed data helpers. They get no `setting`, `setting_secret`, store,
//! `state_get` / `state_set`, linked view notifier or other hidden handle;
//! every value they need must be in their declared input or args. A hidden
//! call is a script error (caught by the script or contained as a tool
//! fault), never a read or write of the hook state.
//!
//! The messages are passed as Rhai maps (`method`, `path`, `status`, `headers`,
//! `body`; a detector's `req` also carries the raw bytes as a `raw` blob so a
//! detector can address byte offsets exactly). The script returns plain data,
//! never a handle. Rhai is **sandboxed
//! by default** — a script has no file, network or process access — and runs
//! under an operation **and** time [`Budget`]. A script that exceeds its budget
//! (or errors) aborts the hook; the boundary's panic containment then disables
//! the plugin and records a [`PluginFault`](super::PluginFault), so a runaway
//! script never hangs the engine.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rhai::module_resolvers::DummyModuleResolver;
use rhai::{Array, Dynamic, Engine, Map, Scope, AST};

use crate::findings::Severity;
use crate::http::{HttpMessage, Span};
use crate::insertion::{Context, DiscoverOptions};

use super::scanner::{DetectedPoint, InsertionDetector, InsertionDetectorMeta};
use super::surface::{
    Annotation, ContextMenuContributor, FindingSide, HttpHandler, HttpOutcome, MenuContext,
    MenuItem, MenuSurface, NoteLevel, ObservedExchange, PassiveCheck, PluginEffect, PluginFinding,
    SurfaceMeta,
};
use super::view::ViewId;
use super::{
    Plugin, PluginContext, PluginError, PluginMeta, PluginStore, Registrar, SettingsHandle,
    StoreScope, ViewNotifier,
};

/// Most context-menu items one Rhai contributor may declare for a menu.
const MAX_MENU_ITEMS: usize = 64;
/// Most effects one invoked menu item may ask the host to perform.
const MAX_MENU_EFFECTS: usize = 32;
/// Most insertion points one Rhai detector may emit for a request.
const MAX_DETECTED_POINTS: usize = 1024;

/// Most keys a script's [`Store`] holds.
pub const MAX_STATE_KEYS: usize = 64;
/// Longest key of a script's [`Store`], in bytes.
pub const MAX_STATE_KEY_BYTES: usize = 64;
/// Most bytes a script's [`Store`] holds, counted roughly (text and blob
/// lengths plus a few bytes per value).
pub const MAX_STATE_BYTES: usize = 256 * 1024;
/// Deepest nesting of a value in a script's [`Store`].
const MAX_STATE_DEPTH: usize = 16;

/// What one loaded script remembers between calls: a small map its
/// functions read with `state_get(key)` and write with `state_set(key,
/// value)` (`()` removes the key). Bounded: [`MAX_STATE_KEYS`] keys of at
/// most [`MAX_STATE_KEY_BYTES`] bytes, [`MAX_STATE_BYTES`] in all; a write
/// past a bound fails the call, which is the script's fault like any other
/// error.
#[derive(Clone, Default)]
pub(crate) struct Store {
    inner: Arc<Mutex<StoreInner>>,
}

#[derive(Default)]
struct StoreInner {
    map: Map,
    /// The rough size of each key's value, for the byte bound.
    sizes: Vec<(String, usize)>,
    /// A call wrote to the store since [`Store::take_dirty`].
    dirty: bool,
}

impl Store {
    fn lock(&self) -> std::sync::MutexGuard<'_, StoreInner> {
        // No script code runs under the lock.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn get(&self, key: &str) -> Dynamic {
        self.lock().map.get(key).cloned().unwrap_or(Dynamic::UNIT)
    }

    fn set(&self, key: &str, value: Dynamic) -> Result<(), String> {
        if key.is_empty() || key.len() > MAX_STATE_KEY_BYTES {
            return Err(format!(
                "state_set: a key is 1 to {MAX_STATE_KEY_BYTES} bytes"
            ));
        }
        let mut inner = self.lock();
        if value.is_unit() {
            if inner.map.remove(key).is_some() {
                inner.sizes.retain(|(k, _)| k != key);
                inner.dirty = true;
            }
            return Ok(());
        }
        let Some(size) = rough_size(&value, MAX_STATE_BYTES, MAX_STATE_DEPTH) else {
            return Err(format!(
                "state_set: the value is over {MAX_STATE_BYTES} bytes, nested too deep or \
                 not text, a number, a blob, an array or a map"
            ));
        };
        let known = inner.map.contains_key(key);
        if !known && inner.map.len() >= MAX_STATE_KEYS {
            return Err(format!("state_set: at most {MAX_STATE_KEYS} keys"));
        }
        let others: usize = inner
            .sizes
            .iter()
            .filter(|(k, _)| k != key)
            .map(|(_, n)| *n)
            .sum();
        if others.saturating_add(size).saturating_add(key.len()) > MAX_STATE_BYTES {
            return Err(format!(
                "state_set: the store holds at most {MAX_STATE_BYTES} bytes"
            ));
        }
        inner.sizes.retain(|(k, _)| k != key);
        inner
            .sizes
            .push((key.to_owned(), size.saturating_add(key.len())));
        inner.map.insert(key.into(), value);
        inner.dirty = true;
        Ok(())
    }

    /// Empties the store (a reload starts the script from scratch).
    fn clear(&self) {
        let mut inner = self.lock();
        inner.map.clear();
        inner.sizes.clear();
        inner.dirty = false;
    }

    /// True when a call wrote to the store since the last time this was
    /// asked.
    fn take_dirty(&self) -> bool {
        std::mem::take(&mut self.lock().dirty)
    }
}

/// The rough size of `value` in bytes, or `None` once it passes `left`
/// bytes or `depth` levels (so a huge or self-similar value is never
/// walked to its end).
fn rough_size(value: &Dynamic, left: usize, depth: usize) -> Option<usize> {
    const BASE: usize = 16;
    if left < BASE || depth == 0 {
        return None;
    }
    let mut total = BASE;
    if value.is_string() {
        total += value.clone().into_string().ok()?.len();
    } else if value.is_blob() {
        total += value.clone().into_blob().ok()?.len();
    } else if value.is_array() {
        let arr = value.read_lock::<Array>()?;
        for item in arr.iter() {
            total += rough_size(item, left.checked_sub(total)?, depth - 1)?;
        }
    } else if value.is_map() {
        let map = value.read_lock::<Map>()?;
        for (k, v) in map.iter() {
            total += k.len();
            total += rough_size(v, left.checked_sub(total)?, depth - 1)?;
        }
    } else if !(value.is_unit()
        || value.is_bool()
        || value.is_int()
        || value.is_float()
        || value.is_char())
    {
        // Anything else (a function pointer with curried arguments, a
        // closure, a timestamp…) is not kept: its size cannot be counted
        // here, and a curried pointer carries any amount of data past
        // Rhai's own size limits (QA-2580).
        return None;
    }
    (total <= left).then_some(total)
}

/// How hexe is told a script's views changed, and which views it has.
type LinkedViews = (ViewNotifier, Vec<ViewId>);

/// What a script reaches through `setting` and `store_get` / `store_set`
/// (set each time it registers).
#[derive(Default)]
struct Links {
    settings: Option<SettingsHandle>,
    /// The `secrets` check for a read with no section to read from.
    secret_gate: Option<super::settings::SecretGate>,
    project: Option<PluginStore>,
    user: Option<PluginStore>,
}

impl Links {
    fn store(&self, scope: StoreScope) -> Option<PluginStore> {
        match scope {
            StoreScope::Project => self.project.clone(),
            StoreScope::User => self.user.clone(),
        }
    }
}

/// One loaded script: its code, its limits, its store and the views to
/// ask again when the store changed. Hook surfaces hold a clone; the pure
/// tool provider retains only the AST and budget and never these links.
#[derive(Clone)]
pub(super) struct Script {
    pub(super) ast: Arc<AST>,
    pub(super) budget: Budget,
    store: Store,
    /// How hexe is told a view changed, and which views the script has
    /// (set when its views register).
    views: Arc<Mutex<Option<LinkedViews>>>,
    /// The script's settings and persistent stores (PC2).
    links: Arc<Mutex<Links>>,
    /// A call wrote to a persistent store: the views are asked again.
    wrote: Arc<AtomicBool>,
}

impl Script {
    fn new(ast: Arc<AST>, budget: Budget) -> Self {
        Self {
            ast,
            budget,
            store: Store::default(),
            views: Arc::default(),
            links: Arc::default(),
            wrote: Arc::default(),
        }
    }

    fn links(&self) -> std::sync::MutexGuard<'_, Links> {
        // No script code runs under the lock.
        self.links.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The store of the scope a script named, or the script error.
    fn store_of(&self, call: &str, scope: &str) -> Result<Option<PluginStore>, String> {
        let Some(scope) = StoreScope::from_name(scope) else {
            return Err(format!("{call}: the scope is \"project\" or \"user\""));
        };
        Ok(self.links().store(scope))
    }

    /// The settings and storage functions (PC2), on an engine of this
    /// script.
    fn register_contributions(&self, engine: &mut Engine, writable: bool) {
        type Res<T> = Result<T, Box<rhai::EvalAltResult>>;
        let me = self.clone();
        engine.register_fn("setting", move |key: &str| -> Dynamic {
            let handle = me.links().settings.clone();
            handle
                .and_then(|h| h.get(key))
                .map_or(Dynamic::UNIT, |v| super::rhai_fields::field_dynamic(&v))
        });
        let me = self.clone();
        engine.register_fn("setting_secret", move |key: &str| -> Dynamic {
            let (handle, gate) = {
                let links = me.links();
                (links.settings.clone(), links.secret_gate.clone())
            };
            let Some(handle) = handle else {
                // No section: nothing to read, but a refusal is said
                // (a bare script: `needs a plugin.toml`).
                if let Some(gate) = gate {
                    let _ = gate.check();
                }
                return Dynamic::UNIT;
            };
            handle.secret(key).map_or(Dynamic::UNIT, Dynamic::from)
        });
        let me = self.clone();
        engine.register_fn("store_available", move |scope: &str| -> Res<bool> {
            let store = me.store_of("store_available", scope)?;
            Ok(store.is_some_and(|s| s.available().is_ok()))
        });
        let me = self.clone();
        engine.register_fn("store_get", move |scope: &str, key: &str| -> Res<Dynamic> {
            let store = me.store_of("store_get", scope)?;
            Ok(store
                .and_then(|s| s.get(key))
                .map_or(Dynamic::UNIT, |v| super::rhai_graph::from_json(&v)))
        });
        let me = self.clone();
        engine.register_fn(
            "store_set",
            move |scope: &str, key: &str, value: Dynamic| -> Res<()> {
                if !writable {
                    return Err(
                        "store_set is not available in view(id): write in a hook or \
                         in on_view_event"
                            .into(),
                    );
                }
                let Some(store) = me.store_of("store_set", scope)? else {
                    return Err("store_set: the store is not available".into());
                };
                let value = if value.is_unit() {
                    None
                } else {
                    Some(super::rhai_graph::to_json(&value, 0).ok_or(
                        "store_set: a value is text, a number, true/false, an array or a \
                         map, nested a few levels at most",
                    )?)
                };
                store
                    .set(key, value)
                    .map_err(|e| format!("store_set: {e}"))?;
                me.wrote.store(true, Ordering::Release);
                Ok(())
            },
        );
    }

    /// Sets what `setting` and the store functions reach (each time the
    /// script registers).
    fn link_contributions(
        &self,
        settings: Option<SettingsHandle>,
        secret_gate: super::settings::SecretGate,
        project: Option<PluginStore>,
        user: Option<PluginStore>,
    ) {
        *self.links() = Links {
            settings,
            secret_gate: Some(secret_gate),
            project,
            user,
        };
    }

    /// Sets the views to ask again after a call that wrote to the store.
    pub(super) fn link_views(&self, notifier: ViewNotifier, views: Vec<ViewId>) {
        *self.views.lock().unwrap_or_else(PoisonError::into_inner) = Some((notifier, views));
    }

    /// An engine for one call: the sandbox, plus the store's functions.
    /// `writable` is false for `view(id)`, which only reads (a model that
    /// wrote would be asked for again, without end).
    fn engine(&self, writable: bool) -> Engine {
        let mut engine = sandboxed_engine(self.budget);
        let store = self.store.clone();
        engine.register_fn("state_get", move |key: &str| -> Dynamic { store.get(key) });
        let store = self.store.clone();
        engine.register_fn(
            "state_set",
            move |key: &str, value: Dynamic| -> Result<(), Box<rhai::EvalAltResult>> {
                if !writable {
                    return Err(
                        "state_set is not available in view(id): write in a hook or \
                                in on_view_event"
                            .into(),
                    );
                }
                store.set(key, value).map_err(Into::into)
            },
        );
        self.register_contributions(&mut engine, writable);
        engine
    }

    /// Calls `name`. A budget overrun, a terminated script or any
    /// evaluation error is an `Err` with one line of text. After a call
    /// that wrote to the store the script's views are marked dirty.
    pub(super) fn call(
        &self,
        name: &str,
        args: impl rhai::FuncArgs,
        writable: bool,
    ) -> Result<Dynamic, String> {
        let engine = self.engine(writable);
        let mut scope = Scope::new();
        let out = engine
            .call_fn::<Dynamic>(&mut scope, &self.ast, name, args)
            .map_err(|e| self.error_text(&e));
        let wrote = self.wrote.swap(false, Ordering::AcqRel);
        if self.store.take_dirty() || wrote {
            self.views_changed();
        }
        out
    }

    /// [`short_err`] without the plugin's secrets: a script's own `throw`
    /// text ends up on tabs and in the log. Replaced before the text is cut
    /// to its first line, so half of a secret is not left over.
    fn error_text(&self, e: &rhai::EvalAltResult) -> String {
        let settings = self.links().settings.clone();
        match (e.unwrap_inner(), settings) {
            (rhai::EvalAltResult::ErrorTerminated(..), _) | (_, None) => short_err(e),
            (_, Some(held)) => first_line(&held.redact(e.to_string())),
        }
    }

    /// Tells hexe every view of the script changed.
    fn views_changed(&self) {
        let linked = self
            .views
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some((notifier, views)) = linked {
            for view in &views {
                notifier.invalidate(view);
            }
        }
    }

    /// Calls `name` expecting a Rhai array back. A budget overrun, a
    /// terminated script or any evaluation error **panics**: the boundary's
    /// panic containment (`contain`) catches it, records a fault and
    /// disables the plugin — a runaway script never hangs the engine and
    /// never trips the terminal panic hook.
    fn call_array(&self, name: &str, args: impl rhai::FuncArgs) -> Array {
        match self.call(name, args, true) {
            Ok(value) => match value.try_cast::<Array>() {
                Some(arr) => arr,
                None => panic!("rhai {name}: must return an array"),
            },
            Err(e) => panic!("rhai {name}: {e}"),
        }
    }

    fn call_dynamic(&self, name: &str, args: impl rhai::FuncArgs) -> Dynamic {
        match self.call(name, args, true) {
            Ok(d) => d,
            Err(e) => panic!("rhai {name}: {e}"),
        }
    }
}

/// Operation and time (and size) limits a Rhai hook runs under.
#[derive(Debug, Clone, Copy)]
pub struct Budget {
    /// Maximum Rhai operations per hook call (0 = unlimited; avoid).
    pub max_operations: u64,
    /// Wall-clock ceiling per hook call.
    pub max_time: Duration,
    /// Maximum string size the script may build (bytes).
    pub max_string_size: usize,
    /// Maximum array length the script may build.
    pub max_array_size: usize,
    /// Maximum map size the script may build.
    pub max_map_size: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_operations: 500_000,
            max_time: Duration::from_millis(250),
            max_string_size: 256 * 1024,
            max_array_size: 10_000,
            max_map_size: 10_000,
        }
    }
}

/// What [`Budget::max_time`] is counted in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BudgetClock {
    /// Time on the wall: for a call something waits for.
    Wall,
    /// Processor time of the calling thread (QA-2625): for a call on a
    /// worker nothing waits for, where a busy machine must not turn a cheap
    /// script into a fault. Wall time where there is no such clock.
    ThreadCpu,
}

/// Processor time the calling thread has used, if the system counts it.
fn thread_cpu() -> Option<Duration> {
    #[cfg(unix)]
    {
        let t = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
        Some(Duration::new(
            u64::try_from(t.tv_sec).ok()?,
            u32::try_from(t.tv_nsec).ok()?,
        ))
    }
    #[cfg(not(unix))]
    None
}

/// Builds a fresh sandboxed engine for one hook call, with the time budget
/// armed from `now`, on the wall clock. Plugin scripts and hook scripts
/// (P0.5) share it, and with it the helper functions of the script API
/// ([`register_api`]).
pub(crate) fn sandboxed_engine(budget: Budget) -> Engine {
    sandboxed_engine_on(budget, BudgetClock::Wall)
}

/// [`sandboxed_engine`] with the time budget counted on `clock`. With
/// [`BudgetClock::ThreadCpu`] the call must run on the thread that built
/// the engine.
pub(crate) fn sandboxed_engine_on(budget: Budget, clock: BudgetClock) -> Engine {
    let mut engine = Engine::new();
    // Deny module loading (no `import` reaching the filesystem) and `eval`.
    engine.set_module_resolver(DummyModuleResolver::new());
    engine.disable_symbol("eval");
    // `print` / `debug` would write to the process's stdout and stderr,
    // which is the terminal the UI draws on: they do nothing.
    engine.on_print(|_| {});
    engine.on_debug(|_, _, _| {});
    register_api(&mut engine);
    // Resource ceilings.
    engine.set_max_operations(budget.max_operations);
    engine.set_max_modules(0);
    engine.set_max_call_levels(32);
    engine.set_max_expr_depths(64, 64);
    engine.set_max_string_size(budget.max_string_size);
    engine.set_max_array_size(budget.max_array_size);
    engine.set_max_map_size(budget.max_map_size);
    // Time budget: on_progress runs per operation; abort once the deadline is
    // crossed. Returning Some(_) terminates the script (an Err to us).
    let start = Instant::now();
    let max_time = budget.max_time;
    let cpu_start = match clock {
        BudgetClock::Wall => None,
        BudgetClock::ThreadCpu => thread_cpu(),
    };
    // Reading the thread's clock is a system call, too dear for every
    // operation. A thread never uses more processor time than wall time
    // passes, so the next look can wait until the rest could be used up.
    let next_look = AtomicU64::new(as_nanos(max_time));
    engine.on_progress(move |_ops| {
        let wall = start.elapsed();
        if as_nanos(wall) <= next_look.load(Ordering::Relaxed) {
            return None;
        }
        if let (Some(from), Some(now)) = (cpu_start, thread_cpu()) {
            let left = max_time.saturating_sub(now.saturating_sub(from));
            if !left.is_zero() {
                next_look.store(as_nanos(wall.saturating_add(left)), Ordering::Relaxed);
                return None;
            }
        }
        Some(Dynamic::from("time budget exceeded"))
    });
    engine
}

/// `d` in whole nanoseconds, at most `u64::MAX`.
fn as_nanos(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

/// Calls a tool function with no script links or callbacks. The engine has
/// only the same pure data helpers as every sandbox call; in particular it
/// does not register settings, secrets, stores, state or view functions.
/// The fresh scope and the AST/budget-only caller make the function's
/// inputs explicit data, so a later JSON-RPC mirror needs no hidden handle.
pub(super) fn call_pure(
    ast: &AST,
    budget: Budget,
    name: &str,
    args: impl rhai::FuncArgs,
) -> Result<Dynamic, String> {
    let engine = sandboxed_engine(budget);
    let mut scope = Scope::new();
    engine
        .call_fn::<Dynamic>(&mut scope, ast, name, args)
        .map_err(|e| short_err(&e))
}

/// The helper functions every script gets (script API v1, P0.5):
///
/// - `header(msg, name)` → the first header `name` of a message map
///   (case-insensitive), or `()`.
/// - `finding(title, severity)` → a finding map `#{ title, severity }`.
/// - `finding(title, severity, side, start, end)` → the same with a byte
///   range of the `"request"` or `"response"`.
/// - `find_bytes(blob, text)` → the byte offset of `text` in `blob` (a
///   message's `raw`), or -1.
///
/// `sleep` is overridden to fail: the standard one blocks the thread.
fn register_api(engine: &mut Engine) {
    // The standard library's `sleep` blocks the thread past the time
    // budget (which only counts operations): scripts may not wait.
    engine.register_fn(
        "sleep",
        |_: rhai::INT| -> Result<(), Box<rhai::EvalAltResult>> {
            Err("sleep is not available to scripts".into())
        },
    );
    engine.register_fn(
        "sleep",
        |_: rhai::FLOAT| -> Result<(), Box<rhai::EvalAltResult>> {
            Err("sleep is not available to scripts".into())
        },
    );
    engine.register_fn(
        "find_bytes",
        |hay: &mut rhai::Blob, needle: &str| -> rhai::INT {
            // Linear time (QA-2454): one native call is one operation, so a
            // naive window scan (hay × needle) could run for seconds past
            // the time budget, which is only checked between operations.
            memchr::memmem::find(hay, needle.as_bytes()).map_or(-1, as_int)
        },
    );
    engine.register_fn("header", |msg: &mut Map, name: &str| -> Dynamic {
        let key = name.to_ascii_lowercase();
        msg.get("headers")
            .and_then(|h| {
                h.read_lock::<Map>()
                    .and_then(|m| m.get(key.as_str()).cloned())
            })
            .unwrap_or(Dynamic::UNIT)
    });
    engine.register_fn("finding", |title: &str, severity: &str| -> Map {
        let mut m = Map::new();
        m.insert("title".into(), title.into());
        m.insert("severity".into(), severity.into());
        m
    });
    engine.register_fn(
        "finding",
        |title: &str, severity: &str, side: &str, start: i64, end: i64| -> Map {
            let mut m = Map::new();
            m.insert("title".into(), title.into());
            m.insert("severity".into(), severity.into());
            m.insert("side".into(), side.into());
            m.insert("start".into(), start.into());
            m.insert("end".into(), end.into());
            m
        },
    );
}

/// Compiles `source` into a Rhai plugin. Refuses a script that compiles but
/// declares none of the recognised surface functions.
pub fn load_rhai(
    meta: PluginMeta,
    source: &str,
    budget: Budget,
) -> Result<Arc<dyn Plugin>, PluginError> {
    load_rhai_with(meta, source, budget, None)
}

/// [`load_rhai`] for a directory plugin (PC6): `settings` is its
/// manifest's section. When the script has no `settings()`, the manifest's
/// section is registered for it; a script that defines nothing but
/// settings in its manifest still loads.
pub fn load_rhai_with(
    meta: PluginMeta,
    source: &str,
    budget: Budget,
    settings: Option<super::settings::SettingsSection>,
) -> Result<Arc<dyn Plugin>, PluginError> {
    let engine = sandboxed_engine(budget);
    let ast = engine.compile(source).map_err(|e| PluginError::Script {
        id: meta.id.clone(),
        reason: e.to_string(),
    })?;
    let has_fn = |name: &str, params: usize| {
        ast.iter_functions()
            .any(|f| f.name == name && f.params.len() == params)
    };
    let has_inspect = has_fn("inspect", 1);
    let has_on_request = has_fn("on_request", 1);
    let has_on_response = has_fn("on_response", 2);
    let has_context_menu = has_fn("context_menu", 1);
    let has_invoke = has_fn("invoke", 2);
    let has_detect = has_fn("detect", 1);
    let graph = super::rhai_graph::GraphFns {
        declare: has_fn("graph", 0),
        on_change: has_fn("on_graph_change", 1),
        pivots: has_fn("graph_pivots", 1),
        invoke: has_fn("graph_invoke", 2),
    };
    let has_views = has_fn("views", 0);
    let has_view_event = has_fn("on_view_event", 2);
    let has_settings = has_fn("settings", 0);
    let has_settings_changed = has_fn("on_settings_changed", 1);
    let has_commands = has_fn("commands", 0);
    let has_oracle = has_fn("oracle_providers", 0);
    let has_tools = has_fn("tools", 0);
    if has_oracle {
        if let Some((f, n)) = super::rhai_oracle::FUNCTIONS
            .iter()
            .find(|(f, n)| !has_fn(f, *n))
        {
            return Err(PluginError::Script {
                id: meta.id,
                reason: format!("script defines oracle_providers() but no {f} with {n} arguments"),
            });
        }
    }
    if has_tools {
        if let Some((f, n)) = super::rhai_tools::FUNCTIONS
            .iter()
            .find(|(f, n)| !has_fn(f, *n))
        {
            return Err(PluginError::Script {
                id: meta.id,
                reason: format!("script defines tools() but no {f} with {n} arguments"),
            });
        }
    }
    // A script that names no store function is handed no store, so it
    // reads no file and lists none.
    let uses_store = ["store_get", "store_set", "store_available"]
        .iter()
        .any(|name| source.contains(name));
    let has_operations = has_fn("operations", 0);
    if has_operations && !has_fn("run_operation", 3) {
        return Err(PluginError::Script {
            id: meta.id,
            reason: "script defines operations() but no run_operation(name, input, args)"
                .to_owned(),
        });
    }
    if has_commands && !has_fn("run_command", 2) {
        return Err(PluginError::Script {
            id: meta.id,
            reason: "script defines commands() but no run_command(id, cx)".to_owned(),
        });
    }
    if !(has_operations
        || has_commands
        || has_oracle
        || has_tools
        || has_inspect
        || has_on_request
        || has_on_response
        || has_context_menu
        || has_detect
        || graph.any()
        || has_views
        || settings.is_some())
    {
        return Err(PluginError::Script {
            id: meta.id,
            reason: "script defines none of inspect(msg) / on_request(req) / \
                     on_response(req, resp) / context_menu(cx) / detect(req) / \
                     graph() / on_graph_change(changes) / graph_pivots(entity) / views() / \
                     operations() / commands() / oracle_providers() / tools()"
                .to_owned(),
        });
    }
    if has_views && !has_fn("view", 1) {
        return Err(PluginError::Script {
            id: meta.id,
            reason: "script defines views() but no view(id)".to_owned(),
        });
    }
    Ok(Arc::new(RhaiPlugin {
        meta,
        script: Script::new(Arc::new(ast), budget),
        has_views,
        has_view_event,
        has_inspect,
        has_on_request,
        has_on_response,
        has_context_menu,
        has_invoke,
        has_detect,
        has_operations,
        has_settings,
        has_settings_changed,
        has_commands,
        has_oracle,
        has_tools,
        uses_store,
        graph,
        manifest_settings: settings,
    }))
}

struct RhaiPlugin {
    meta: PluginMeta,
    script: Script,
    has_views: bool,
    has_view_event: bool,
    has_inspect: bool,
    has_on_request: bool,
    has_on_response: bool,
    has_context_menu: bool,
    has_invoke: bool,
    has_detect: bool,
    /// `operations()` and `run_operation(name, input, args)` (TX-T10).
    has_operations: bool,
    /// `settings()` (PC2): the script's settings section.
    has_settings: bool,
    /// `on_settings_changed(keys)` (PC2).
    has_settings_changed: bool,
    /// `commands()` and `run_command(id, cx)` (PC3).
    has_commands: bool,
    /// `oracle_providers()` and the four other provider functions (PC7).
    has_oracle: bool,
    /// `tools()` and `tool_run(id, input, args)` (PC10).
    has_tools: bool,
    /// The source names `store_get`, `store_set` or `store_available`.
    uses_store: bool,
    graph: super::rhai_graph::GraphFns,
    /// The manifest's settings section (PC6), registered for a script
    /// without `settings()`.
    manifest_settings: Option<super::settings::SettingsSection>,
}

impl Plugin for RhaiPlugin {
    fn meta(&self) -> PluginMeta {
        self.meta.clone()
    }

    fn source(&self) -> super::PluginSource {
        super::PluginSource::Rhai
    }

    fn forget_state(&self) {
        self.script.store.clear();
    }

    fn on_settings_changed(&self, keys: &[String]) {
        if self.has_settings_changed {
            let keys: Array = keys.iter().cloned().map(Dynamic::from).collect();
            if let Err(e) = self.script.call("on_settings_changed", (keys,), true) {
                // Contained by the registry: the plugin's fault.
                panic!("rhai on_settings_changed: {e}");
            }
        }
        // A view usually shows what a setting decides.
        self.script.views_changed();
    }

    fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
        // First: every other declaration may read a setting or the store.
        // The stores are read from disk here, on the loader's thread: a
        // store call later (a menu built on the UI thread) touches no file.
        let (project, user) = if self.uses_store {
            (
                registrar.store_handle(StoreScope::Project),
                registrar.store_handle(StoreScope::User),
            )
        } else {
            (None, None)
        };
        self.script
            .link_contributions(None, registrar.secret_gate(), project, user);
        if self.has_settings {
            // A malformed declaration is a refused section, not a failed
            // load: the script's other surfaces stand.
            let declared = self
                .script
                .call("settings", (), true)
                .and_then(super::rhai_fields::settings_section);
            match declared {
                Ok(section) => {
                    if let Ok(handle) = registrar.settings(section) {
                        self.script.links().settings = Some(handle);
                    }
                }
                Err(reason) => registrar.refused_settings(reason),
            }
        } else if let Some(section) = &self.manifest_settings {
            if let Ok(handle) = registrar.settings(section.clone()) {
                self.script.links().settings = Some(handle);
            }
        }
        if self.has_inspect {
            registrar.passive_check(Arc::new(RhaiPassiveCheck {
                meta: self.surface_meta("passive"),
                script: self.script.clone(),
            }))?;
        }
        if self.has_on_request || self.has_on_response {
            registrar.http_handler(Arc::new(RhaiHttpHandler {
                meta: self.surface_meta("http"),
                script: self.script.clone(),
                has_on_request: self.has_on_request,
                has_on_response: self.has_on_response,
            }))?;
        }
        if self.has_context_menu {
            registrar.context_menu(Arc::new(RhaiContextMenu {
                meta: self.surface_meta("menu"),
                script: self.script.clone(),
                has_invoke: self.has_invoke,
            }))?;
        }
        if self.has_detect {
            registrar.insertion_detector(Arc::new(RhaiInsertionDetector {
                meta: InsertionDetectorMeta {
                    id: format!("{}.insertion", self.meta.id),
                    name: self.meta.name.clone(),
                    api_version: self.meta.api_version,
                },
                script: self.script.clone(),
            }))?;
        }
        if self.graph.any() {
            super::rhai_graph::register(
                registrar,
                &self.meta,
                &self.script.ast,
                self.script.budget,
                self.graph,
            )?;
        }
        if self.has_views {
            let provider = Arc::new(super::rhai_views::RhaiViews::new(
                self.script.clone(),
                self.has_view_event,
            ));
            let notifier = registrar.view(provider.clone())?;
            self.script.link_views(notifier, provider.view_ids());
        }
        if self.has_operations {
            super::rhai_ops::register(registrar, &self.script.ast, self.script.budget);
        }
        if self.has_commands {
            // `commands()` that cannot be read fails the load, as a broken
            // `views()` does; one entry that cannot be read is refused.
            let provider =
                super::rhai_commands::RhaiCommands::new(self.script.clone()).map_err(|reason| {
                    PluginError::Script {
                        id: self.meta.id.clone(),
                        reason,
                    }
                })?;
            registrar.command(Arc::new(provider))?;
        }
        if self.has_oracle {
            super::rhai_oracle::register(registrar, &self.script)?;
        }
        if self.has_tools {
            // `tools()` that cannot be read fails the load, as a broken
            // `commands()` does; one entry that cannot be read is refused.
            super::rhai_tools::register(registrar, &self.script)?;
        }
        Ok(())
    }
}

impl RhaiPlugin {
    fn surface_meta(&self, suffix: &str) -> SurfaceMeta {
        SurfaceMeta {
            id: format!("{}.{suffix}", self.meta.id),
            name: self.meta.name.clone(),
            api_version: self.meta.api_version,
        }
    }
}

struct RhaiPassiveCheck {
    meta: SurfaceMeta,
    script: Script,
}

impl PassiveCheck for RhaiPassiveCheck {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }

    fn inspect(&self, exchange: &ObservedExchange<'_>, _cx: &PluginContext) -> Vec<PluginFinding> {
        let target = exchange.response.unwrap_or(exchange.request);
        let map = message_map(target, self.script.budget);
        let arr = self.script.call_array("inspect", (map,));
        parse_findings(arr)
    }
}

struct RhaiHttpHandler {
    meta: SurfaceMeta,
    script: Script,
    has_on_request: bool,
    has_on_response: bool,
}

impl HttpHandler for RhaiHttpHandler {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }

    fn on_request(&self, request: &HttpMessage, _cx: &PluginContext) -> HttpOutcome {
        if !self.has_on_request {
            return HttpOutcome::default();
        }
        let req = message_map(request, self.script.budget);
        let out = self.script.call_dynamic("on_request", (req,));
        parse_outcome(out)
    }

    fn on_response(
        &self,
        request: &HttpMessage,
        response: &HttpMessage,
        _cx: &PluginContext,
    ) -> HttpOutcome {
        if !self.has_on_response {
            return HttpOutcome::default();
        }
        let req = message_map(request, self.script.budget);
        let resp = message_map(response, self.script.budget);
        let out = self.script.call_dynamic("on_response", (req, resp));
        parse_outcome(out)
    }
}

/// A [`ContextMenuContributor`] backed by a Rhai `context_menu(cx)` function,
/// with an optional `invoke(item_id, cx)` function producing effects.
struct RhaiContextMenu {
    meta: SurfaceMeta,
    script: Script,
    has_invoke: bool,
}

impl ContextMenuContributor for RhaiContextMenu {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }

    fn items(&self, cx: &MenuContext) -> Vec<MenuItem> {
        let map = menu_context_map(cx, self.script.budget);
        let arr = self.script.call_array("context_menu", (map,));
        parse_menu_items(arr)
    }

    fn invoke(&self, item_id: &str, cx: &MenuContext) -> Vec<PluginEffect> {
        if !self.has_invoke {
            return Vec::new();
        }
        let map = menu_context_map(cx, self.script.budget);
        let arr = self.script.call_array("invoke", (item_id.to_owned(), map));
        parse_effects(arr)
    }
}

/// An [`InsertionDetector`] backed by a Rhai `detect(req)` function.
struct RhaiInsertionDetector {
    meta: InsertionDetectorMeta,
    script: Script,
}

impl InsertionDetector for RhaiInsertionDetector {
    fn meta(&self) -> &InsertionDetectorMeta {
        &self.meta
    }

    fn detect(&self, request: &HttpMessage, _options: DiscoverOptions) -> Vec<DetectedPoint> {
        let map = detector_request_map(request, self.script.budget);
        let arr = self.script.call_array("detect", (map,));
        parse_detected_points(arr)
    }
}

/// One line of text for a Rhai failure. The two budget stops are named by
/// their kind, not by Rhai's wording, so the front end can tell a budget
/// fault from any other (`is_budget_fault`): Rhai reports the time limit
/// (our `on_progress` hook, its only use) as a bare `Script terminated`.
pub(crate) fn short_err(e: &rhai::EvalAltResult) -> String {
    match e.unwrap_inner() {
        rhai::EvalAltResult::ErrorTerminated(..) => "time budget exceeded".to_owned(),
        _ => first_line(&e.to_string()),
    }
}

/// The first line of an error text.
fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or("error").to_owned()
}

/// Lossy, size-capped UTF-8 view of raw bytes for the script.
fn lossy(bytes: &[u8], budget: Budget) -> String {
    let capped = &bytes[..bytes.len().min(budget.max_string_size)];
    String::from_utf8_lossy(capped).into_owned()
}

/// Builds the `#{ method, path, status, headers, body }` map for a message.
pub(crate) fn message_map(msg: &HttpMessage, budget: Budget) -> Map {
    let mut map = Map::new();
    if let Some(method) = msg.method() {
        map.insert("method".into(), lossy(method, budget).into());
    }
    if let Some(path) = msg.path() {
        map.insert("path".into(), lossy(path, budget).into());
    }
    if let Some(code) = msg.status_code() {
        map.insert("status".into(), (i64::from(code)).into());
    }
    let mut headers = Map::new();
    for header in msg.headers() {
        let name = String::from_utf8_lossy(msg.span_bytes(header.name)).to_ascii_lowercase();
        let value = lossy(msg.span_bytes(header.value), budget);
        // First header of a given name wins (lowercased key).
        headers.entry(name.into()).or_insert_with(|| value.into());
    }
    map.insert("headers".into(), Dynamic::from(headers));
    map.insert("body".into(), lossy(msg.body(), budget).into());
    map
}

/// A size-capped raw-byte view for a detector, as a Rhai blob so the script can
/// address byte offsets exactly (rule 2: the raw bytes are authoritative).
fn capped_blob(bytes: &[u8], budget: Budget) -> rhai::Blob {
    bytes[..bytes.len().min(budget.max_string_size)].to_vec()
}

/// A usize offset as a Rhai integer, clamped (never panics on a huge span).
pub(crate) fn as_int(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The `#{ method, path, headers, body, raw }` map a `detect(req)` hook sees;
/// `raw` is the capped raw request as a blob for byte-exact offsets.
fn detector_request_map(request: &HttpMessage, budget: Budget) -> Map {
    let mut map = message_map(request, budget);
    map.insert(
        "raw".into(),
        Dynamic::from_blob(capped_blob(request.as_bytes(), budget)),
    );
    map
}

/// The context a `context_menu(cx)` / `invoke(item_id, cx)` hook sees:
/// `#{ surface, selection }`, where `selection` (present only when there is a
/// selection) is `#{ text, start, end }` with `text` the lossy, capped bytes.
pub(super) fn menu_context_map(cx: &MenuContext, budget: Budget) -> Map {
    let mut map = Map::new();
    map.insert("surface".into(), menu_surface_label(cx.surface).into());
    if let Some(sel) = &cx.selection {
        let mut s = Map::new();
        s.insert("text".into(), lossy(&sel.bytes, budget).into());
        s.insert("start".into(), as_int(sel.span.start).into());
        s.insert("end".into(), as_int(sel.span.end).into());
        map.insert("selection".into(), Dynamic::from(s));
    }
    map
}

fn menu_surface_label(surface: MenuSurface) -> &'static str {
    match surface {
        MenuSurface::Request => "request",
        MenuSurface::Response => "response",
        MenuSurface::ListRow => "list_row",
    }
}

/// Parses the `#{ id, label }` maps a `context_menu` hook returns (capped).
fn parse_menu_items(arr: Array) -> Vec<MenuItem> {
    arr.into_iter()
        .take(MAX_MENU_ITEMS)
        .filter_map(|d| {
            let map = d.try_cast::<Map>()?;
            let id = get_string(&map, "id")?;
            let label = get_string(&map, "label")?;
            Some(MenuItem { id, label })
        })
        .collect()
}

/// Parses the effect maps an `invoke` hook returns into the `PluginEffect`s the
/// host understands (capped). An unknown or malformed effect is skipped, not
/// faked.
pub(crate) fn parse_effects(arr: Array) -> Vec<PluginEffect> {
    arr.into_iter()
        .take(MAX_MENU_EFFECTS)
        .filter_map(|d| {
            let map = d.try_cast::<Map>()?;
            match get_string(&map, "effect")?.to_ascii_lowercase().as_str() {
                "notice" => Some(PluginEffect::Notice(
                    get_string(&map, "text").unwrap_or_default(),
                )),
                "clipboard" | "copy" => Some(PluginEffect::CopyToClipboard(
                    get_string(&map, "text").unwrap_or_default().into_bytes(),
                )),
                "transmuter" | "open_transmuter" => Some(PluginEffect::OpenTransmuter(
                    get_string(&map, "text").unwrap_or_default().into_bytes(),
                )),
                "finding" => Some(PluginEffect::Finding(PluginFinding {
                    title: get_string(&map, "title")?,
                    severity: get_string(&map, "severity")
                        .map(|s| parse_severity(&s))
                        .unwrap_or(Severity::Info),
                    detail: get_string(&map, "detail").unwrap_or_default(),
                    side: parse_side(get_string(&map, "side").as_deref()),
                    span: span_from(&map),
                })),
                _ => None,
            }
        })
        .collect()
}

/// Parses the `#{ start, end, context, name? }` maps a `detect` hook returns
/// into [`DetectedPoint`]s (capped). The `context` label is validated against
/// [`Context::from_taxonomy`]; a point with an invalid context, or missing
/// span, is skipped. The dispatcher validates bounds/boundaries/non-overlap
/// (rule 7), so a bad span is dropped there, never trusted here.
fn parse_detected_points(arr: Array) -> Vec<DetectedPoint> {
    arr.into_iter()
        .take(MAX_DETECTED_POINTS)
        .filter_map(|d| {
            let map = d.try_cast::<Map>()?;
            let span = span_from(&map)?;
            let context = Context::from_taxonomy(&get_string(&map, "context")?)?;
            let name = get_string(&map, "name").unwrap_or_else(|| format!("plugin@{}", span.start));
            Some(DetectedPoint::new(span, context, name))
        })
        .collect()
}

pub(crate) fn get_string(map: &Map, key: &str) -> Option<String> {
    map.get(key).and_then(|d| d.clone().into_string().ok())
}

pub(crate) fn get_int(map: &Map, key: &str) -> Option<i64> {
    map.get(key).and_then(|d| d.as_int().ok())
}

fn span_from(map: &Map) -> Option<Span> {
    let start = usize::try_from(get_int(map, "start")?).ok()?;
    let end = usize::try_from(get_int(map, "end")?).ok()?;
    Some(Span::new(start, end))
}

pub(crate) fn parse_severity(s: &str) -> Severity {
    match s.to_ascii_lowercase().as_str() {
        "critical" => Severity::Critical,
        "high" => Severity::High,
        "medium" | "med" => Severity::Medium,
        "low" => Severity::Low,
        "none" => Severity::None,
        _ => Severity::Info,
    }
}

fn parse_side(s: Option<&str>) -> FindingSide {
    match s {
        Some("request") => FindingSide::Request,
        _ => FindingSide::Response,
    }
}

pub(crate) fn parse_findings(arr: Array) -> Vec<PluginFinding> {
    arr.into_iter()
        .filter_map(|d| {
            let map = d.try_cast::<Map>()?;
            let title = get_string(&map, "title")?;
            Some(PluginFinding {
                title,
                severity: get_string(&map, "severity")
                    .map(|s| parse_severity(&s))
                    .unwrap_or(Severity::Info),
                detail: get_string(&map, "detail").unwrap_or_default(),
                side: parse_side(get_string(&map, "side").as_deref()),
                span: span_from(&map),
            })
        })
        .collect()
}

fn parse_level(s: Option<&str>) -> NoteLevel {
    match s {
        Some("warn") | Some("warning") => NoteLevel::Warn,
        _ => NoteLevel::Info,
    }
}

fn parse_annotations(arr: Array) -> Vec<Annotation> {
    arr.into_iter()
        .filter_map(|d| {
            let map = d.try_cast::<Map>()?;
            let span = span_from(&map)?;
            Some(Annotation {
                span,
                label: get_string(&map, "label").unwrap_or_default(),
                level: parse_level(get_string(&map, "level").as_deref()),
            })
        })
        .collect()
}

fn parse_outcome(value: Dynamic) -> HttpOutcome {
    let Some(map) = value.try_cast::<Map>() else {
        return HttpOutcome::default();
    };
    let notes = map
        .get("notes")
        .and_then(|d| d.clone().try_cast::<Array>())
        .map(|arr| {
            arr.into_iter()
                .filter_map(|d| d.into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    let annotations = map
        .get("annotations")
        .and_then(|d| d.clone().try_cast::<Array>())
        .map(parse_annotations)
        .unwrap_or_default();
    HttpOutcome { annotations, notes }
}
