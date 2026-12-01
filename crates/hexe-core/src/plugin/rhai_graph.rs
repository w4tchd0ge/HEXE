//! The entity graph for Rhai scripts (EG6): the declaration a script makes,
//! the `graph_*` functions it calls, and the system and pivot provider
//! that run its `on_graph_change` / `graph_pivots` functions.
//!
//! A script declares what it owns and what it reacts to in one top-level
//! function, asked once when it loads (under the budget):
//!
//! ```rhai
//! fn graph() {
//!     #{
//!         components: #{ risk: "Risk" },   // short name: title ("" for none)
//!         relations: ["linked"],
//!         subscribe: #{ components: ["finding"], relations: ["found_on"], entities: false },
//!         pivots: ["risk"],                // graph_pivots is asked on entities with all of these
//!     }
//! }
//! ```
//!
//! A short name (`risk`) is the script's own `plugin.<id>.risk`; a name with
//! a dot is taken as written (`finding`, `plugin.other.tag` for reading).
//! Writes are collected and validated like a native plugin's; every call
//! runs under the per-call [`Budget`].

use std::sync::{Arc, Mutex, PoisonError};

use rhai::{Array, Dynamic, Engine, EvalAltResult, Map, Scope, AST, FLOAT, INT};
use serde_json::{Number, Value};

use crate::graph::world::{Dir, DYN_MAX_DEPTH};
use crate::graph::{PivotGroup, SharedWorld};

use super::graph::{
    GraphCx, GraphInterest, GraphOps, GraphPivotProvider, GraphSystem, PivotItem, PluginChange,
    MAX_LIST,
};
use super::rhai_bridge::{get_string, parse_effects, sandboxed_engine, short_err, Budget};
use super::surface::{PluginEffect, SurfaceMeta};
use super::{PluginError, Registrar};

/// Most names one list of a declaration may hold.
const MAX_DECL_NAMES: usize = 64;

/// What a script's `graph()` declared, with short names resolved.
#[derive(Debug, Clone, Default)]
pub(super) struct GraphDecl {
    /// `(short name, title)` of each component.
    components: Vec<(String, Option<String>)>,
    /// Short names of its relation kinds.
    relations: Vec<String>,
    /// What `on_graph_change` reacts to (full names).
    interest: GraphInterest,
    /// The components `graph_pivots` needs (full names).
    pivots: Vec<String>,
}

/// The plugin's naming rule: a short name is its own.
#[derive(Debug, Clone)]
struct Names {
    plugin: String,
    /// Its declared short names.
    own: Vec<String>,
}

impl Names {
    /// A name to write: short → own namespace, else as written.
    fn write(&self, name: &str) -> String {
        if name.contains('.') {
            name.to_owned()
        } else {
            format!("plugin.{}.{name}", self.plugin)
        }
    }

    /// A name to read: a declared short name → own, else as written.
    fn read(&self, name: &str) -> String {
        if self.own.iter().any(|n| n == name) {
            self.write(name)
        } else {
            name.to_owned()
        }
    }
}

fn strings(d: Option<&Dynamic>) -> Vec<String> {
    d.and_then(|d| d.clone().try_cast::<Array>())
        .map(|a| {
            a.into_iter()
                .take(MAX_DECL_NAMES)
                .filter_map(|d| d.into_string().ok())
                .collect()
        })
        .unwrap_or_default()
}

impl GraphDecl {
    /// Reads the map `graph()` returned; anything malformed is ignored, a
    /// name the registry refuses fails the load.
    fn parse(plugin: &str, value: Dynamic) -> Self {
        let Some(map) = value.try_cast::<Map>() else {
            return Self::default();
        };
        let mut decl = Self::default();
        match map.get("components") {
            Some(d) if d.is_map() => {
                if let Some(m) = d.clone().try_cast::<Map>() {
                    for (name, title) in m.into_iter().take(MAX_DECL_NAMES) {
                        let title = title.into_string().ok().filter(|t| !t.is_empty());
                        decl.components.push((name.to_string(), title));
                    }
                }
            }
            other => {
                decl.components = strings(other).into_iter().map(|n| (n, None)).collect();
            }
        }
        decl.relations = strings(map.get("relations"));
        let names = Names {
            plugin: plugin.to_owned(),
            own: decl
                .components
                .iter()
                .map(|(n, _)| n.clone())
                .chain(decl.relations.iter().cloned())
                .collect(),
        };
        if let Some(sub) = map
            .get("subscribe")
            .and_then(|d| d.clone().try_cast::<Map>())
        {
            decl.interest.components = strings(sub.get("components"))
                .iter()
                .map(|n| names.read(n))
                .collect();
            decl.interest.relations = strings(sub.get("relations"))
                .iter()
                .map(|n| names.read(n))
                .collect();
            decl.interest.entities = sub
                .get("entities")
                .and_then(|d| d.as_bool().ok())
                .unwrap_or(false);
        }
        decl.pivots = strings(map.get("pivots"))
            .iter()
            .map(|n| names.read(n))
            .collect();
        decl
    }
}

/// Registers what the script declared and the system/provider over its
/// functions (`on_graph_change`, `graph_pivots`, `graph_invoke`).
pub(super) fn register(
    registrar: &Registrar<'_>,
    meta: &super::PluginMeta,
    ast: &Arc<AST>,
    budget: Budget,
    fns: GraphFns,
) -> Result<(), PluginError> {
    let decl = if fns.declare {
        let engine = sandboxed_engine(budget);
        let value = engine
            .call_fn::<Dynamic>(&mut Scope::new(), ast, "graph", ())
            .map_err(|e| PluginError::Script {
                id: meta.id.clone(),
                reason: format!("graph(): {}", short_err(&e)),
            })?;
        GraphDecl::parse(&meta.id, value)
    } else {
        GraphDecl::default()
    };
    for (name, title) in &decl.components {
        registrar.graph_component::<Value>(name, title.as_deref())?;
    }
    for name in &decl.relations {
        registrar.graph_relation(name)?;
    }
    let names = Names {
        plugin: meta.id.clone(),
        own: decl
            .components
            .iter()
            .map(|(n, _)| n.clone())
            .chain(decl.relations.iter().cloned())
            .collect(),
    };
    let surface = |suffix: &str| SurfaceMeta {
        id: format!("{}.{suffix}", meta.id),
        name: meta.name.clone(),
        api_version: meta.api_version,
    };
    if fns.on_change {
        registrar.graph_system(Arc::new(RhaiGraphSystem {
            meta: surface("graph"),
            ast: Arc::clone(ast),
            budget,
            interest: decl.interest.clone(),
            names: names.clone(),
        }))?;
    }
    if fns.pivots {
        registrar.graph_pivot_provider(Arc::new(RhaiGraphPivots {
            meta: surface("pivots"),
            ast: Arc::clone(ast),
            budget,
            requires: decl.pivots.clone(),
            names,
            has_invoke: fns.invoke,
        }))?;
    }
    Ok(())
}

/// Which graph functions a script defines.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct GraphFns {
    /// `fn graph()`.
    pub(super) declare: bool,
    /// `fn on_graph_change(changes)`.
    pub(super) on_change: bool,
    /// `fn graph_pivots(entity)`.
    pub(super) pivots: bool,
    /// `fn graph_invoke(item, key)`.
    pub(super) invoke: bool,
}

impl GraphFns {
    /// True when the script uses the graph at all.
    pub(super) fn any(self) -> bool {
        self.declare || self.on_change || self.pivots
    }
}

/// A Rhai value as JSON: unit, booleans, integers, finite floats, strings,
/// arrays and maps, at most [`DYN_MAX_DEPTH`] deep. `None` for anything
/// else (a function pointer, a blob is written as an array of bytes).
pub(super) fn to_json(d: &Dynamic, depth: usize) -> Option<Value> {
    if depth > DYN_MAX_DEPTH {
        return None;
    }
    if d.is_unit() {
        return Some(Value::Null);
    }
    if let Ok(b) = d.as_bool() {
        return Some(Value::Bool(b));
    }
    if let Ok(i) = d.as_int() {
        return Some(Value::Number(Number::from(i)));
    }
    if let Ok(f) = d.as_float() {
        return Number::from_f64(f).map(Value::Number);
    }
    if d.is_string() {
        return d.clone().into_string().ok().map(Value::String);
    }
    if d.is_blob() {
        let blob = d.clone().try_cast::<rhai::Blob>()?;
        return Some(Value::Array(
            blob.into_iter().map(|b| Value::Number(b.into())).collect(),
        ));
    }
    if d.is_array() {
        let arr = d.clone().try_cast::<Array>()?;
        return arr
            .iter()
            .map(|v| to_json(v, depth + 1))
            .collect::<Option<Vec<_>>>()
            .map(Value::Array);
    }
    if d.is_map() {
        let map = d.clone().try_cast::<Map>()?;
        let mut out = serde_json::Map::new();
        for (k, v) in map {
            out.insert(k.to_string(), to_json(&v, depth + 1)?);
        }
        return Some(Value::Object(out));
    }
    None
}

/// JSON as a Rhai value (numbers that fit no `INT` become `FLOAT`).
pub(super) fn from_json(v: &Value) -> Dynamic {
    match v {
        Value::Null => Dynamic::UNIT,
        Value::Bool(b) => (*b).into(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => (i as INT).into(),
            None => (n.as_f64().unwrap_or(0.0) as FLOAT).into(),
        },
        Value::String(s) => s.clone().into(),
        Value::Array(a) => Dynamic::from_array(a.iter().map(from_json).collect()),
        Value::Object(m) => {
            let mut map = Map::new();
            for (k, v) in m {
                map.insert(k.as_str().into(), from_json(v));
            }
            Dynamic::from_map(map)
        }
    }
}

/// A list as a Rhai array of strings.
fn array(items: Vec<String>) -> Array {
    items.into_iter().map(Dynamic::from).collect()
}

/// A limit a script passed, clamped to `0..=MAX_LIST`.
fn limit(n: INT) -> usize {
    usize::try_from(n).unwrap_or(0).min(MAX_LIST)
}

/// The world and the write buffer one call's functions reach (`None`: not
/// available in this call; reads answer nothing, writes fail).
#[derive(Clone)]
struct Binding {
    world: Option<Arc<SharedWorld>>,
    ops: Option<Arc<Mutex<GraphOps>>>,
    names: Names,
}

type Res<T> = Result<T, Box<EvalAltResult>>;

impl Binding {
    fn cx<R>(&self, f: impl FnOnce(&GraphCx<'_>) -> R) -> Option<R> {
        let world = self.world.as_ref()?;
        Some(f(&GraphCx::shared(world, &self.names.plugin)))
    }

    fn write(&self, f: impl FnOnce(&mut GraphOps)) -> Res<()> {
        let Some(ops) = &self.ops else {
            return Err("graph writes are only allowed in on_graph_change".into());
        };
        f(&mut ops.lock().unwrap_or_else(PoisonError::into_inner));
        Ok(())
    }
}

/// Registers the `graph_*` functions on `engine`, bound to `binding`.
fn bind(engine: &mut Engine, binding: &Binding) {
    let b = binding.clone();
    engine.register_fn("graph_get", move |key: &str, name: &str| -> Dynamic {
        let name = b.names.read(name);
        b.cx(|cx| match cx.value(key, &name) {
            Some(v) => from_json(&v),
            None if cx.has(key, &name) => true.into(),
            None => Dynamic::UNIT,
        })
        .unwrap_or(Dynamic::UNIT)
    });
    let b = binding.clone();
    engine.register_fn("graph_has", move |key: &str, name: &str| -> bool {
        let name = b.names.read(name);
        b.cx(|cx| cx.has(key, &name)).unwrap_or(false)
    });
    let b = binding.clone();
    engine.register_fn("graph_keys", move |name: &str, n: INT| -> Array {
        let name = b.names.read(name);
        array(b.cx(|cx| cx.keys_with(&name, limit(n))).unwrap_or_default())
    });
    let b = binding.clone();
    engine.register_fn(
        "graph_neighbors",
        move |key: &str, kind: &str, dir: &str, n: INT| -> Array {
            let kind = b.names.read(kind);
            let dir = if dir.eq_ignore_ascii_case("in") {
                Dir::In
            } else {
                Dir::Out
            };
            array(
                b.cx(|cx| cx.neighbors(key, &kind, dir, limit(n)))
                    .unwrap_or_default(),
            )
        },
    );
    let b = binding.clone();
    engine.register_fn(
        "graph_set",
        move |key: &str, name: &str, value: Dynamic| -> Res<()> {
            let name = b.names.write(name);
            match to_json(&value, 0) {
                Some(json) => b.write(|ops| ops.set_value(key, &name, json)),
                // Refused when the batch is checked (a strike), like any
                // other bad value.
                None => b.write(|ops| ops.invalid("graph_set: the value cannot be stored")),
            }
        },
    );
    let b = binding.clone();
    engine.register_fn("graph_remove", move |key: &str, name: &str| -> Res<()> {
        let name = b.names.write(name);
        b.write(|ops| ops.remove_named(key, &name))
    });
    let b = binding.clone();
    engine.register_fn(
        "graph_relate",
        move |from: &str, kind: &str, to: &str| -> Res<()> {
            let kind = b.names.write(kind);
            b.write(|ops| ops.relate_named(from, &kind, to))
        },
    );
    let b = binding.clone();
    engine.register_fn(
        "graph_unrelate",
        move |from: &str, kind: &str, to: &str| -> Res<()> {
            let kind = b.names.write(kind);
            b.write(|ops| ops.unrelate_named(from, &kind, to))
        },
    );
}

/// A change as the plain map a script reads.
fn change_map(change: &PluginChange) -> Dynamic {
    let mut map = Map::new();
    map.insert("kind".into(), change.kind.label().into());
    let mut put = |k: &str, v: &Option<String>| {
        if let Some(v) = v {
            map.insert(k.into(), v.clone().into());
        }
    };
    put("key", &change.key);
    put("component", &change.component);
    put("relation", &change.relation);
    let other = if change.relation.is_some() {
        "to"
    } else {
        "into"
    };
    put(other, &change.other);
    Dynamic::from_map(map)
}

/// A [`GraphSystem`] over a script's `on_graph_change(changes)`.
struct RhaiGraphSystem {
    meta: SurfaceMeta,
    ast: Arc<AST>,
    budget: Budget,
    interest: GraphInterest,
    names: Names,
}

impl GraphSystem for RhaiGraphSystem {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }

    fn interest(&self) -> GraphInterest {
        self.interest.clone()
    }

    fn run(&self, cx: &GraphCx<'_>, changes: &[PluginChange], out: &mut GraphOps) {
        let ops = Arc::new(Mutex::new(GraphOps::new()));
        let binding = Binding {
            world: cx.shared_world(),
            ops: Some(Arc::clone(&ops)),
            names: self.names.clone(),
        };
        let mut engine = sandboxed_engine(self.budget);
        bind(&mut engine, &binding);
        let list: Array = changes.iter().map(change_map).collect();
        if let Err(e) =
            engine.call_fn::<Dynamic>(&mut Scope::new(), &self.ast, "on_graph_change", (list,))
        {
            // Contained by the driver: a strike, never a crash.
            panic!("rhai on_graph_change: {}", short_err(&e));
        }
        drop(engine);
        let collected = std::mem::take(&mut *ops.lock().unwrap_or_else(PoisonError::into_inner));
        out.append(collected);
    }
}

/// A [`GraphPivotProvider`] over a script's `graph_pivots(entity)` and
/// optional `graph_invoke(item, key)`.
struct RhaiGraphPivots {
    meta: SurfaceMeta,
    ast: Arc<AST>,
    budget: Budget,
    requires: Vec<String>,
    names: Names,
    has_invoke: bool,
}

impl RhaiGraphPivots {
    fn engine(&self) -> Engine {
        let mut engine = sandboxed_engine(self.budget);
        // Pivots are asked with the world already held: the entity map
        // carries what the script may read, and writes are refused.
        bind(
            &mut engine,
            &Binding {
                world: None,
                ops: None,
                names: self.names.clone(),
            },
        );
        engine
    }
}

impl GraphPivotProvider for RhaiGraphPivots {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }

    fn requires(&self) -> Vec<String> {
        self.requires.clone()
    }

    fn pivots(&self, cx: &GraphCx<'_>, entity_key: &str) -> Vec<PivotItem> {
        let mut entity = Map::new();
        entity.insert("key".into(), entity_key.to_owned().into());
        let components = cx.components(entity_key);
        let mut values = Map::new();
        for name in &components {
            if name.starts_with(&format!("plugin.{}.", self.names.plugin)) {
                if let Some(v) = cx.value(entity_key, name) {
                    let short = name
                        .rsplit_once('.')
                        .map_or(name.as_str(), |(_, s)| s)
                        .to_owned();
                    values.insert(short.into(), from_json(&v));
                }
            }
        }
        entity.insert("components".into(), Dynamic::from_array(array(components)));
        entity.insert("values".into(), Dynamic::from_map(values));
        let engine = self.engine();
        let items = match engine.call_fn::<Array>(
            &mut Scope::new(),
            &self.ast,
            "graph_pivots",
            (Dynamic::from_map(entity),),
        ) {
            Ok(items) => items,
            Err(e) => panic!("rhai graph_pivots: {}", short_err(&e)),
        };
        items
            .into_iter()
            .take(super::graph::MAX_PIVOT_ITEMS)
            .filter_map(|d| {
                let map = d.try_cast::<Map>()?;
                let mut item = PivotItem::new(get_string(&map, "id")?, get_string(&map, "label")?);
                item.group = match get_string(&map, "group").as_deref() {
                    Some("enrich") => PivotGroup::Enrich,
                    Some("evidence") => PivotGroup::Evidence,
                    _ => PivotGroup::Related,
                };
                Some(item)
            })
            .collect()
    }

    fn invoke(&self, item: &str, entity_key: &str) -> Vec<PluginEffect> {
        if !self.has_invoke {
            return Vec::new();
        }
        let engine = self.engine();
        match engine.call_fn::<Array>(
            &mut Scope::new(),
            &self.ast,
            "graph_invoke",
            (item.to_owned(), entity_key.to_owned()),
        ) {
            Ok(arr) => parse_effects(arr),
            Err(e) => panic!("rhai graph_invoke: {}", short_err(&e)),
        }
    }
}
