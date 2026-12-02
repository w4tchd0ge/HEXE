//! Rhai transmutation operations (TX-T10): a script declares operations with
//! `fn operations()` and runs them with `fn run_operation(name, input,
//! args)`; the bridge turns each declaration into an [`OpDef`] the registry
//! files like a native one (`plugin.<plugin-id>.<name>`).
//!
//! ```rhai
//! fn operations() {
//!     [#{
//!         name: "swap-case",
//!         title: "Swap case",
//!         help: "Upper case becomes lower case and back (ASCII)",
//!         args: [],
//!     }]
//! }
//! fn run_operation(name, input, args) {
//!     // `input` is a blob; return a blob (or a string, as its UTF-8 bytes).
//!     input
//! }
//! ```
//!
//! An argument is `#{ key, label, help, kind, default }` with `kind` one of
//! `"text"` (and `max`, bytes, at most 64 KiB), `"bool"`, `"int"` (and
//! `min`, `max`) or `"choice"` (and `choices`, an array of strings). An
//! optional `cost` (1 to 1024, default 1) declares the work per 64 bytes of
//! input. The script sees bytes, never text: nothing assumes UTF-8.
//!
//! Every call runs in a fresh sandboxed engine under the plugin's
//! [`Budget`] (its operation count; its time, cut to what is left of the
//! step's deadline), with no store (an operation is a pure function of its
//! input and arguments). What it returns is held to the step's output cap.
//! A script error is that step's error; running out of operations is
//! [`OpError::Cost`], out of time [`OpError::TimedOut`] (the run charges it
//! to its plugin time); only a panic disables the plugin (the registry's
//! containment).

use std::sync::Arc;
use std::time::Instant;

use rhai::{Array, Dynamic, EvalAltResult, Map, Scope, AST};

use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, Choice, Cost, OpCx, OpDef, OpError, OpGroup, OpMeta,
    Operation,
};

use super::rhai_bridge::{get_int, get_string, sandboxed_engine, short_err, Budget};
use super::Registrar;

/// Most operations one script may declare (the registry's own cap applies
/// too).
const MAX_DECLARED: usize = 64;
/// The largest value a Rhai operation may build: an array of this many
/// elements, a blob or a string of this many bytes (so also its output).
pub const MAX_RHAI_VALUE: usize = 256 * 1024;

/// What one Rhai operation call may hold beyond its input and output, as
/// charged to the run's per-call memory budget: its copy of the input and
/// the values it may build (an array element is a 16-byte `Dynamic`; a
/// few at the limit).
fn rhai_memory(input_len: usize) -> u64 {
    let held = input_len.saturating_add(MAX_RHAI_VALUE.saturating_mul(24));
    u64::try_from(held).unwrap_or(u64::MAX)
}

/// Largest `max` of a text argument.
const MAX_TEXT_ARG: usize = 64 * 1024;
/// Largest declared `cost`.
const MAX_COST: i64 = 1024;

/// What the argument specs' text is kept in: for the life of the process,
/// once per distinct text ([`super::intern`]).
struct Interned;

fn intern(_: &mut Interned, text: &str) -> Option<&'static str> {
    super::intern::intern_str(text)
}

/// The choice list `values` (each its own label), kept like [`intern`].
fn intern_choices(_: &mut Interned, values: &[String]) -> Option<&'static [Choice<'static>]> {
    let list: Vec<Choice<'_>> = values
        .iter()
        .map(|v| Choice { value: v, label: v })
        .collect();
    super::intern::intern_choices(&list)
}

/// One operation a script declared.
struct RhaiOpDef {
    plugin_id: String,
    name: String,
    title: String,
    help: String,
    description: String,
    /// Other names it resolves by (plain words).
    names: Vec<&'static str>,
    /// Search words.
    keywords: Vec<&'static str>,
    args: Vec<ArgSpec<'static>>,
    /// Work per 64 bytes of input.
    cost: u64,
    ast: Arc<AST>,
    budget: Budget,
}

impl OpDef for RhaiOpDef {
    fn meta(&self) -> OpMeta<'_> {
        OpMeta {
            id: &self.name,
            title: &self.title,
            group: OpGroup::Plugins,
            help: &self.help,
            description: &self.description,
            names: &self.names,
            keywords: &self.keywords,
            args: &self.args,
            flow: false,
            plugin: true,
            checks: &[],
        }
    }

    fn build(&self, args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
        let mut map = Map::new();
        for spec in &self.args {
            let value: Dynamic = match spec.kind {
                ArgKind::Bool { .. } => args.flag(spec.key).into(),
                ArgKind::Int { .. } => args.int(spec.key).into(),
                ArgKind::Choice { .. } => args.choice(spec.key).to_owned().into(),
                _ => args.text(spec.key).to_owned().into(),
            };
            map.insert(spec.key.into(), value);
        }
        Ok(Box::new(RhaiOp {
            plugin_id: self.plugin_id.clone(),
            name: self.name.clone(),
            args: map,
            cost: self.cost,
            ast: Arc::clone(&self.ast),
            budget: self.budget,
        }))
    }
}

/// A built Rhai operation: the script and its arguments.
struct RhaiOp {
    plugin_id: String,
    name: String,
    args: Map,
    cost: u64,
    ast: Arc<AST>,
    budget: Budget,
}

impl std::fmt::Debug for RhaiOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RhaiOp")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Operation for RhaiOp {
    fn id(&self) -> &str {
        &self.name
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        let mut budget = self.budget;
        if let Some(deadline) = cx.deadline {
            let left = deadline.saturating_duration_since(Instant::now());
            budget.max_time = budget.max_time.min(left);
        }
        // What the script may build: each value (an array counted in
        // elements of about 16 bytes, a blob or a string in bytes, nested
        // values included) at most MAX_RHAI_VALUE and never more than the
        // step's cap; `cost` charges the memory that can take.
        let room = cx.limit.clamp(1, MAX_RHAI_VALUE);
        budget.max_array_size = room;
        budget.max_string_size = room;
        let engine = sandboxed_engine(budget);
        let mut scope = Scope::new();
        let result = engine.call_fn::<Dynamic>(
            &mut scope,
            &self.ast,
            "run_operation",
            (
                self.name.clone(),
                Dynamic::from_blob(input.to_vec()),
                self.args.clone(),
            ),
        );
        let value = result.map_err(|e| op_error(&self.plugin_id, &e, &budget, cx))?;
        let out = if value.is_blob() {
            value.into_blob().unwrap_or_default()
        } else if value.is_string() {
            value.into_string().unwrap_or_default().into_bytes()
        } else {
            return Err(OpError::Refused(
                "run_operation must return a blob or a string".to_owned(),
            ));
        };
        if out.len() > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        Ok(out)
    }

    fn cost(&self, input_len: usize) -> Cost {
        Cost {
            work: Cost::linear(input_len).work.saturating_mul(self.cost),
            memory: rhai_memory(input_len),
        }
    }
}

/// A Rhai failure as an operation error.
fn op_error(plugin: &str, e: &EvalAltResult, budget: &Budget, cx: &OpCx<'_>) -> OpError {
    match e {
        EvalAltResult::ErrorTooManyOperations(_) => OpError::Cost {
            what: "plugin operations",
            need: budget.max_operations.saturating_add(1),
            have: budget.max_operations,
        },
        // The time budget (on_progress) stopped it.
        EvalAltResult::ErrorTerminated(..) => OpError::TimedOut,
        EvalAltResult::ErrorDataTooLarge(..) => OpError::Plugin {
            plugin: plugin.to_owned(),
            message: format!(
                "a script value is over {} (the limit of Rhai operations)",
                crate::ops::format_size(cx.limit.clamp(1, MAX_RHAI_VALUE))
            ),
        },
        other => OpError::Plugin {
            plugin: plugin.to_owned(),
            message: format!("script: {}", short_err(other)),
        },
    }
}

/// The text of key `key`, or `""`.
fn text(map: &Map, key: &str) -> String {
    get_string(map, key).unwrap_or_default()
}

/// The keys an operation map may have.
const OP_KEYS: &[&str] = &[
    "name",
    "title",
    "help",
    "description",
    "args",
    "cost",
    "names",
    "keywords",
];
/// The keys an argument map may have.
const ARG_KEYS: &[&str] = &[
    "key", "label", "help", "kind", "default", "max", "min", "choices", "secret", "required",
];

/// The first key of `map` not in `known`: a declaration is refused rather
/// than a field silently ignored (QA-TX10-T4).
fn unknown_keys(map: &Map, known: &[&str]) -> Result<(), String> {
    match map.keys().find(|k| !known.contains(&k.as_str())) {
        Some(k) => Err(k.to_string()),
        None => Ok(()),
    }
}

/// Reads one argument declaration.
fn arg_spec(pool: &mut Interned, map: &Map) -> Result<ArgSpec<'static>, String> {
    let key = text(map, "key");
    unknown_keys(map, ARG_KEYS).map_err(|k| format!("argument {key}: unknown key \"{k}\""))?;
    let flag = |k: &str| -> Result<bool, String> {
        match map.get(k) {
            None => Ok(false),
            Some(d) => d
                .as_bool()
                .map_err(|_| format!("argument {key}: {k} is true or false")),
        }
    };
    let (secret, required) = (flag("secret")?, flag("required")?);
    let full = || "the argument texts are over hexe's limit for scripts".to_owned();
    let kind = match text(map, "kind").as_str() {
        "text" | "" => {
            let max = get_int(map, "max").unwrap_or(1024);
            let max = usize::try_from(max)
                .ok()
                .filter(|m| (1..=MAX_TEXT_ARG).contains(m))
                .ok_or_else(|| format!("{key}: max is 1 to {MAX_TEXT_ARG}"))?;
            ArgKind::Text {
                max,
                default: intern(pool, &text(map, "default")).ok_or_else(full)?,
            }
        }
        "bool" => ArgKind::Bool {
            default: map
                .get("default")
                .and_then(|d| d.as_bool().ok())
                .unwrap_or(false),
        },
        "int" => ArgKind::Int {
            min: get_int(map, "min").unwrap_or(i64::MIN),
            max: get_int(map, "max").unwrap_or(i64::MAX),
            default: get_int(map, "default").unwrap_or(0),
        },
        "choice" => {
            let values: Vec<String> = map
                .get("choices")
                .and_then(|d| d.clone().try_cast::<Array>())
                .unwrap_or_default()
                .into_iter()
                .take(64)
                .filter_map(|d| d.into_string().ok())
                .collect();
            ArgKind::Choice {
                choices: intern_choices(pool, &values).ok_or_else(full)?,
                default: intern(pool, &text(map, "default")).ok_or_else(full)?,
            }
        }
        other => return Err(format!("{key}: unknown kind \"{other}\"")),
    };
    Ok(ArgSpec {
        key: intern(pool, &key).ok_or_else(full)?,
        label: intern(pool, &text(map, "label")).ok_or_else(full)?,
        help: intern(pool, &text(map, "help")).ok_or_else(full)?,
        secret,
        required,
        random_len: None,
        kind,
    })
}

/// Reads one operation declaration.
fn op_def(plugin_id: &str, map: &Map, ast: &Arc<AST>, budget: Budget) -> Result<RhaiOpDef, String> {
    unknown_keys(map, OP_KEYS).map_err(|k| format!("unknown key \"{k}\""))?;
    let words = |k: &str| -> Result<Vec<&'static str>, String> {
        let Some(d) = map.get(k) else {
            return Ok(Vec::new());
        };
        let list = d
            .clone()
            .try_cast::<Array>()
            .ok_or_else(|| format!("{k} is an array of strings"))?;
        list.into_iter()
            .take(16)
            .map(|w| {
                let w = w
                    .into_string()
                    .map_err(|_| format!("{k} is an array of strings"))?;
                super::intern::intern_str(&w)
                    .ok_or_else(|| "the texts are over hexe's limit for scripts".to_owned())
            })
            .collect()
    };
    let (names, keywords) = (words("names")?, words("keywords")?);
    let declared: Array = map
        .get("args")
        .and_then(|d| d.clone().try_cast::<Array>())
        .unwrap_or_default();
    if declared.len() > 16 {
        return Err("at most 16 arguments".to_owned());
    }
    let mut args = Vec::with_capacity(declared.len());
    {
        let pool = &mut Interned;
        for d in declared {
            let Some(m) = d.try_cast::<Map>() else {
                return Err("an argument is not a map".to_owned());
            };
            args.push(arg_spec(pool, &m)?);
        }
    }
    let cost = match get_int(map, "cost") {
        None => 1,
        Some(c) if (1..=MAX_COST).contains(&c) => c.unsigned_abs(),
        Some(_) => return Err(format!("cost is 1 to {MAX_COST}")),
    };
    Ok(RhaiOpDef {
        plugin_id: plugin_id.to_owned(),
        name: text(map, "name"),
        title: text(map, "title"),
        help: text(map, "help"),
        description: text(map, "description"),
        names,
        keywords,
        args,
        cost,
        ast: Arc::clone(ast),
        budget,
    })
}

/// Registers the operations a script declares (`fn operations()`): each
/// one checked on its own; one that is refused is listed with why and the
/// others stand. A failing `operations()` is listed as one refusal.
pub(super) fn register(registrar: &Registrar<'_>, ast: &Arc<AST>, budget: Budget) {
    let engine = sandboxed_engine(budget);
    let mut scope = Scope::new();
    let declared = match engine.call_fn::<Dynamic>(&mut scope, ast, "operations", ()) {
        Ok(d) => d,
        Err(e) => {
            registrar.refused_operation("operations()", short_err(&e));
            return;
        }
    };
    let Some(declared) = declared.try_cast::<Array>() else {
        registrar.refused_operation("operations()", "must return an array".to_owned());
        return;
    };
    for (i, d) in declared.into_iter().enumerate() {
        if i >= MAX_DECLARED {
            registrar
                .refused_operation("operations()", format!("at most {MAX_DECLARED} operations"));
            break;
        }
        let Some(map) = d.try_cast::<Map>() else {
            registrar.refused_operation(&format!("#{}", i + 1), "not a map".to_owned());
            continue;
        };
        match op_def(registrar.plugin_id(), &map, ast, budget) {
            // A refusal is recorded by the registry; the rest go on.
            Ok(def) => {
                let _ = registrar.operation(Arc::new(def));
            }
            Err(reason) => {
                let name = text(&map, "name");
                let shown = if name.is_empty() {
                    format!("#{}", i + 1)
                } else {
                    name
                };
                registrar.refused_operation(&shown, reason);
            }
        }
    }
}
