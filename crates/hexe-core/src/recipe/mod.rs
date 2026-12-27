//! Cauldron recipes: an ordered list of [`ops`](crate::ops) operations with
//! their arguments and on/off switches, the **TOML `[[steps]]`** file format
//! (spec §7), strict validation with typed errors, the runner and the on-disk
//! library (docs/ux/cauldron.md §14.5).
//!
//! The on-disk shape matches the spec and the `hexe:…:v1:` share string:
//!
//! ```toml
//! id = "double-url-upper"       # display name + reference key (alias: `name`)
//! description = "optional note"
//!
//! [[steps]]
//! op = "url-encode"             # a registry id ([`ops::lookup`])
//! mode = "all_chars"            # op arguments are flattened siblings of `op`
//!
//! [[steps]]
//! op = "upper-case"
//! enabled = false               # optional on/off switch (default true)
//! ```
//!
//! `op` and `enabled` are the only reserved step keys; every other key in a
//! `[[steps]]` table is an argument for that operation and is validated by the
//! operation itself ([`ops::parse_args`](crate::ops::parse_args), which refuses
//! unknown arguments). The top-level identity key is written as `id` (spec §7);
//! `name` is accepted as an alias on read for files hand-written against older
//! drafts. Hexe keeps `id` as a human display name — the library derives the
//! file stem from it with [`slug`].
//!
//! Validation is strict and first-failure-wins: size → UTF-8 → TOML syntax →
//! schema (known top-level keys, well-typed `id`/`description`/`steps`, each step
//! a table with a string `op` and a boolean `enabled`) → each `op` known → each
//! operation builds. Within one stage up to [`MAX_REPORTED`] problems are
//! collected (`· and 2 more`). Malformed input is always a typed, positioned
//! error, never a panic.

mod compile;
mod exec;
mod library;
mod process;
mod profile;
mod registers;
mod run;
mod secrets;
pub mod share;

#[cfg(test)]
mod compat_tests;
#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod format_tests;
#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod tests;

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;

use crate::ops::{self, ArgsError, OpLookup, OpRegistry};

pub use compile::MAX_NESTING;
pub use library::{
    export, export_with, file_name_for, import, load, load_with, missing_reference,
    next_free_file_name, save, save_with, scan, shelf, slug, FileStamp, LibraryEntry, LibraryError,
    LibraryScan, RecipeSummary, SaveMode, ShelfRecipe, MAX_LIBRARY_FILES, RECIPES_DIR,
};
pub use process::{
    find_python, python_hash, shell_hash, ProcessPermit, ProcessStepInfo, PythonInterpreter,
    MAX_PROCESS_LOG, MAX_PROCESS_OUTPUT, NOT_ISOLATED, PYTHON_RUNNER, PYTHON_SCRIPTS_DIR,
};
pub use profile::{Budgets, Profile, OPTED_IN_PLUGIN_TIME};
pub use run::{
    BlockRun, BranchStats, BuiltRecipe, RunFailure, RunLimits, RunOutput, RunStatus, StepReport,
    StepState, StepValue, INLINE_MAX_INPUT, INLINE_MAX_OUTPUT, INLINE_RUNS, INLINE_WORK,
    MAX_BLOCK_RUNS, MAX_VALUE,
};
pub use secrets::Secrets;

/// Largest recipe file accepted.
pub const MAX_RECIPE_BYTES: usize = 1024 * 1024;
/// Most operations in one recipe.
pub const MAX_OPERATIONS: usize = 100;
/// Longest name, in characters.
pub const MAX_NAME_CHARS: usize = 80;
/// Longest description, in bytes.
pub const MAX_DESCRIPTION_BYTES: usize = 1024;
/// Most problems collected per validation stage.
pub const MAX_REPORTED: usize = 5;
/// Name of a new recipe.
pub const UNTITLED: &str = "Untitled";

/// A recipe as stored in a file (TOML `[[steps]]`, spec §7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    /// Display name + reference key, 1–80 characters, no control characters
    /// (written as the `id` key; read from `id` or the `name` alias).
    pub name: String,
    /// Optional note shown in the Open picker (at most 1 KiB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The operations, run first to last.
    pub operations: Vec<RecipeOp>,
}

/// One operation in a recipe (one `[[steps]]` table). Its `Debug` output
/// masks the value of a secret argument.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecipeOp {
    /// Registry id ([`ops::lookup`]).
    pub op: String,
    /// The operation's arguments; missing ones take their defaults.
    #[serde(default)]
    pub args: Map<String, Value>,
    /// Off operations are skipped by the runner (still validated).
    #[serde(default = "enabled_default")]
    pub enabled: bool,
}

fn enabled_default() -> bool {
    true
}

/// `args` as they may be printed: the value of an argument whose spec is
/// `secret` is replaced by the mask.
pub(crate) fn masked_args(
    args: &Map<String, Value>,
    specs: &[ops::ArgSpec<'_>],
) -> Map<String, Value> {
    args.iter()
        .map(|(key, value)| {
            let secret = specs.iter().any(|s| s.secret && s.key == key);
            let shown = if secret {
                Value::String(ops::SECRET_MASK.to_owned())
            } else {
                value.clone()
            };
            (key.clone(), shown)
        })
        .collect()
}

impl fmt::Debug for RecipeOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // An operation that is not built in may have secrets this cannot see:
        // none of its values is printed.
        let args = match ops::resolve_builtin(&self.op) {
            Some(spec) => masked_args(&self.args, spec.args),
            None => self
                .args
                .keys()
                .map(|k| (k.clone(), Value::String(ops::SECRET_MASK.to_owned())))
                .collect(),
        };
        f.debug_struct("RecipeOp")
            .field("op", &self.op)
            .field("args", &args)
            .field("enabled", &self.enabled)
            .finish()
    }
}

impl RecipeOp {
    /// An enabled operation with default (empty) arguments.
    pub fn new(op: &str) -> Self {
        Self {
            op: op.to_owned(),
            args: Map::new(),
            enabled: true,
        }
    }

    /// The same with arguments (a JSON object; anything else is ignored).
    pub fn with_args(mut self, args: Value) -> Self {
        if let Value::Object(map) = args {
            self.args = map;
        }
        self
    }

    /// The registry title, or the raw id for an unknown operation.
    pub fn title(&self) -> &str {
        ops::resolve_builtin(&self.op).map_or(self.op.as_str(), |s| s.title)
    }
}

impl Default for Recipe {
    fn default() -> Self {
        Self::new(UNTITLED)
    }
}

impl Recipe {
    /// An empty recipe named `name`.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            description: None,
            operations: Vec::new(),
        }
    }

    /// Parses and fully validates a recipe file (see the module docs) against
    /// the engine's operations ([`OpRegistry::installed`]: the built-ins,
    /// plus the loaded plugins' once an engine runs). A step naming a
    /// plugin operation that is not loaded is kept (it does not build).
    pub fn from_toml(bytes: &[u8]) -> Result<Recipe, RecipeErrors> {
        Self::from_toml_with(bytes, &OpRegistry::installed())
    }

    /// [`from_toml`](Self::from_toml) against the operations `ops` holds (the
    /// engine's registry, with plugin operations).
    pub fn from_toml_with(bytes: &[u8], ops: &dyn OpLookup) -> Result<Recipe, RecipeErrors> {
        if bytes.len() > MAX_RECIPE_BYTES {
            return Err(RecipeError::TooLarge.into());
        }
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let text = std::str::from_utf8(bytes).map_err(|_| RecipeError::NotUtf8)?;
        let table: toml::Table = toml::from_str(text).map_err(|e| RecipeError::NotToml {
            message: first_line(&e.to_string()),
        })?;

        let mut errs = Collector::default();
        check_schema(&table, &mut errs);
        errs.finish()?;

        // The schema stage accepted every structural shape, so building the
        // operations cannot fail here; a residual error is a typed fallback.
        let mut operations = Vec::new();
        if let Some(toml::Value::Array(steps)) = table.get("steps") {
            for (i, step) in steps.iter().enumerate() {
                let t = step.as_table().ok_or_else(|| {
                    RecipeErrors::from(RecipeError::StepNotTable { position: i + 1 })
                })?;
                operations.push(
                    op_from_toml_table(t, i + 1)
                        .map_err(|e| RecipeErrors::from(RecipeError::Schema(e.to_string())))?,
                );
            }
        }

        // An id is stored in its registry spelling, however it was written
        // (`url_encode`, `URL Encode`); an unknown one is kept for the error.
        for op in &mut operations {
            if let Some(def) = ops.op(&op.op) {
                def.meta().id.clone_into(&mut op.op);
            } else if ops::plugin_of(&op.op).is_some() {
                // A plugin operation that is not loaded: in the spelling its
                // plugin will register it under.
                op.op = ops::normalise_id(&op.op);
            }
        }
        let recipe = Recipe {
            name: top_name(&table).unwrap_or_default(),
            description: match table.get("description") {
                Some(toml::Value::String(d)) => Some(d.clone()),
                _ => None,
            },
            operations,
        };
        recipe.check_operations(ops)?;
        Ok(recipe)
    }

    /// Validates an in-memory recipe the same way as a file (name and caps,
    /// known operations, every operation builds).
    pub fn validate(&self) -> Result<(), RecipeErrors> {
        self.validate_with(&OpRegistry::installed())
    }

    /// [`validate`](Self::validate) against the operations `ops` holds.
    pub fn validate_with(&self, ops: &dyn OpLookup) -> Result<(), RecipeErrors> {
        let mut errs = Collector::default();
        check_name(&self.name, &mut errs);
        if let Some(d) = &self.description {
            check_description(d, &mut errs);
        }
        if self.operations.len() > MAX_OPERATIONS {
            errs.push(RecipeError::TooManyOperations {
                count: self.operations.len(),
            });
        }
        errs.finish()?;
        self.check_operations(ops)
    }

    /// Stages "op known" and "op builds".
    fn check_operations(&self, ops: &dyn OpLookup) -> Result<(), RecipeErrors> {
        let mut errs = Collector::default();
        for (i, op) in self.operations.iter().enumerate() {
            // A plugin operation whose plugin is not loaded loads: the step
            // is kept (marked, never run) until the plugin is back.
            if ops.op(&op.op).is_none() && ops::plugin_of(&op.op).is_none() {
                errs.push(RecipeError::UnknownOperation {
                    position: i + 1,
                    id: op.op.clone(),
                });
            }
        }
        errs.finish()?;
        // Validation: a withheld secret is not an error here (the recipe loads
        // and is filled in before it is built to run).
        compile::compile(self, ops, Profile::Workbench, true).map(drop)
    }

    /// Builds every operation (off ones too, so a switch never hides a bad
    /// argument) into a runnable recipe. This is the only way to get one:
    /// `ops` decides which operations exist here and `profile` what the
    /// recipe may spend, and neither has a default.
    ///
    /// Refused, with the step's position: an operation `ops` does not have,
    /// arguments the operation refuses, a plugin operation where the profile
    /// allows none, and an operation whose arguments alone cost more than
    /// the profile's work or memory budget.
    pub fn build(&self, ops: &dyn OpLookup, profile: Profile) -> Result<BuiltRecipe, RecipeErrors> {
        compile::compile(self, ops, profile, false)
    }

    /// The recipe file: TOML `[[steps]]` with `op` first in each step table,
    /// a trailing newline.
    pub fn to_toml(&self) -> Vec<u8> {
        use toml_edit::{value, Array, ArrayOfTables, DocumentMut, Item, Table};
        let mut doc = DocumentMut::new();
        doc["id"] = value(self.name.as_str());
        if let Some(d) = &self.description {
            doc["description"] = value(d.as_str());
        }
        if self.operations.is_empty() {
            // An empty array of tables renders as nothing, which would read back
            // as a missing `steps`; emit an explicit empty list instead.
            doc["steps"] = value(Array::new());
        } else {
            let mut tables = ArrayOfTables::new();
            for op in &self.operations {
                let mut t = Table::new();
                let id = ops::resolve_builtin(&op.op).map_or(op.op.as_str(), |s| s.id);
                t["op"] = value(id);
                for (key, v) in &op.args {
                    if let Some(item) = json_to_toml(v) {
                        t[key] = item;
                    }
                }
                if !op.enabled {
                    t["enabled"] = value(false);
                }
                tables.push(t);
            }
            doc["steps"] = Item::ArrayOfTables(tables);
        }
        doc.to_string().into_bytes()
    }

    /// Whether every operation is off (or there are none).
    pub fn all_off(&self) -> bool {
        self.operations.iter().all(|o| !o.enabled)
    }
}

/// The recipe's display/reference name, from the `id` key or the `name` alias.
fn top_name(table: &toml::Table) -> Option<String> {
    match table.get("id").or_else(|| table.get("name")) {
        Some(toml::Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

/// Parses one `[[steps]]` / `[[check.recipe.steps]]` table into a [`RecipeOp`].
///
/// Reserved keys: `op` (required string) and `enabled` (optional boolean,
/// default true). Every other key is an argument for the operation (its value
/// transcoded from TOML to JSON) and is validated when the recipe is built, not
/// here. Shared with the scanner so a check's inline recipe uses the exact same
/// step grammar as a recipe file.
pub fn op_from_toml_table(table: &toml::Table, position: usize) -> Result<RecipeOp, RecipeError> {
    let op = match table.get("op") {
        Some(toml::Value::String(s)) => s.clone(),
        None => return Err(RecipeError::OpMissing { position }),
        Some(_) => {
            return Err(RecipeError::WrongType {
                position: Some(position),
                key: "op",
                expected: "text",
            })
        }
    };
    let enabled = match table.get("enabled") {
        None => true,
        Some(toml::Value::Boolean(b)) => *b,
        Some(_) => {
            return Err(RecipeError::WrongType {
                position: Some(position),
                key: "enabled",
                expected: "true or false",
            })
        }
    };
    let mut args = Map::new();
    for (key, v) in table {
        if key == "op" || key == "enabled" {
            continue;
        }
        args.insert(key.clone(), toml_to_json(v));
    }
    Ok(RecipeOp { op, args, enabled })
}

/// Transcodes a TOML value to the JSON value the operation arg parser expects.
fn toml_to_json(v: &toml::Value) -> Value {
    match v {
        toml::Value::String(s) => Value::String(s.clone()),
        toml::Value::Integer(i) => Value::Number((*i).into()),
        toml::Value::Float(f) => {
            serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number)
        }
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Datetime(dt) => Value::String(dt.to_string()),
        toml::Value::Array(a) => Value::Array(a.iter().map(toml_to_json).collect()),
        toml::Value::Table(t) => Value::Object(
            t.iter()
                .map(|(k, v)| (k.clone(), toml_to_json(v)))
                .collect(),
        ),
    }
}

/// Transcodes a JSON argument value back to a TOML item for serialisation.
/// JSON `null` has no TOML representation and is dropped.
fn json_to_toml(v: &Value) -> Option<toml_edit::Item> {
    use toml_edit::{value, Array, Value as EValue};
    let scalar = |v: &Value| -> Option<EValue> {
        match v {
            Value::String(s) => Some(s.as_str().into()),
            Value::Bool(b) => Some((*b).into()),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Some(i.into())
                } else {
                    n.as_f64().map(Into::into)
                }
            }
            _ => None,
        }
    };
    match v {
        Value::Null => None,
        // A byte or toggle argument with its format: `{ hex = "…" }`.
        Value::Object(map) => {
            let mut table = toml_edit::InlineTable::new();
            for (key, item) in map {
                table.insert(key, scalar(item)?);
            }
            Some(value(table))
        }
        Value::Array(items) => {
            let mut arr = Array::new();
            for item in items {
                arr.push(scalar(item)?);
            }
            Some(value(arr))
        }
        other => scalar(other).map(value),
    }
}

/// The first line of a (possibly multi-line) TOML error message.
fn first_line(message: &str) -> String {
    message.lines().next().unwrap_or(message).trim().to_owned()
}

/// The schema stage over the parsed document.
fn check_schema(table: &toml::Table, errs: &mut Collector) {
    for key in table.keys() {
        if !matches!(key.as_str(), "id" | "name" | "description" | "steps") {
            errs.push(RecipeError::UnknownKey {
                position: None,
                key: key.clone(),
            });
        }
    }
    match table.get("id").or_else(|| table.get("name")) {
        Some(toml::Value::String(name)) => check_name(name, errs),
        None => errs.push(RecipeError::NameMissing),
        Some(_) => errs.push(RecipeError::WrongType {
            position: None,
            key: "id",
            expected: "text",
        }),
    }
    match table.get("description") {
        Some(toml::Value::String(d)) => check_description(d, errs),
        None => {}
        Some(_) => errs.push(RecipeError::WrongType {
            position: None,
            key: "description",
            expected: "text",
        }),
    }
    let steps = match table.get("steps") {
        Some(toml::Value::Array(steps)) => steps,
        None => return errs.push(RecipeError::OperationsMissing),
        Some(_) => {
            return errs.push(RecipeError::WrongType {
                position: None,
                key: "steps",
                expected: "a list",
            })
        }
    };
    if steps.len() > MAX_OPERATIONS {
        return errs.push(RecipeError::TooManyOperations { count: steps.len() });
    }
    for (i, step) in steps.iter().enumerate() {
        check_step_schema(i + 1, step, errs);
    }
}

/// The schema of one `[[steps]]` table: a table with a string `op` and, if
/// present, a boolean `enabled`. All other keys are operation arguments, not
/// checked here (the operation refuses unknown or mistyped arguments at build
/// time).
fn check_step_schema(position: usize, step: &toml::Value, errs: &mut Collector) {
    let Some(table) = step.as_table() else {
        return errs.push(RecipeError::StepNotTable { position });
    };
    match table.get("op") {
        Some(toml::Value::String(_)) => {}
        None => errs.push(RecipeError::OpMissing { position }),
        Some(_) => errs.push(RecipeError::WrongType {
            position: Some(position),
            key: "op",
            expected: "text",
        }),
    }
    if !matches!(table.get("enabled"), None | Some(toml::Value::Boolean(_))) {
        errs.push(RecipeError::WrongType {
            position: Some(position),
            key: "enabled",
            expected: "true or false",
        });
    }
}

/// The recipe name rules (shared with the Save as dialog).
pub fn name_problem(name: &str) -> Option<RecipeError> {
    if name.trim().is_empty() {
        Some(RecipeError::NameMissing)
    } else if name.chars().count() > MAX_NAME_CHARS {
        Some(RecipeError::NameTooLong)
    } else if name.chars().any(char::is_control) {
        Some(RecipeError::NameControl)
    } else {
        None
    }
}

fn check_name(name: &str, errs: &mut Collector) {
    if let Some(e) = name_problem(name) {
        errs.push(e);
    }
}

fn check_description(d: &str, errs: &mut Collector) {
    if d.len() > MAX_DESCRIPTION_BYTES {
        errs.push(RecipeError::DescriptionTooLong);
    }
}

/// One reason a recipe was refused. Positions are 1-based (`step 2`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RecipeError {
    /// The file is over [`MAX_RECIPE_BYTES`].
    #[error("file is over 1 MiB")]
    TooLarge,
    /// The file is not valid UTF-8 (TOML is always UTF-8).
    #[error("file is not valid UTF-8")]
    NotUtf8,
    /// Not valid TOML. The message carries the position (`toml`'s report).
    #[error("not valid TOML: {message}")]
    NotToml {
        /// The parser's first line (line/column included).
        message: String,
    },
    /// A key the format does not have.
    #[error("{}unknown key \"{key}\"", at(*position))]
    UnknownKey {
        /// The step it is in, `None` at the top level.
        position: Option<usize>,
        /// The key.
        key: String,
    },
    /// A known key with a value of the wrong type.
    #[error("{}\"{key}\" must be {expected}", at(*position))]
    WrongType {
        /// The step it is in, `None` at the top level.
        position: Option<usize>,
        /// The key.
        key: &'static str,
        /// What it must be.
        expected: &'static str,
    },
    /// `id`/`name` missing, empty or blank.
    #[error("\"id\" is missing or empty")]
    NameMissing,
    /// `id`/`name` over [`MAX_NAME_CHARS`].
    #[error("\"id\" is over 80 characters")]
    NameTooLong,
    /// `id`/`name` with a control character.
    #[error("\"id\" has control characters")]
    NameControl,
    /// `description` over [`MAX_DESCRIPTION_BYTES`].
    #[error("\"description\" is over 1 KiB")]
    DescriptionTooLong,
    /// No `steps` list.
    #[error("\"steps\" is missing")]
    OperationsMissing,
    /// More than [`MAX_OPERATIONS`].
    #[error("{count} steps (at most {MAX_OPERATIONS})")]
    TooManyOperations {
        /// How many the file has.
        count: usize,
    },
    /// A `steps` entry that is not a table.
    #[error("step {position}: not a table")]
    StepNotTable {
        /// 1-based position.
        position: usize,
    },
    /// A step without `op`.
    #[error("step {position}: no \"op\"")]
    OpMissing {
        /// 1-based position.
        position: usize,
    },
    /// An `op` id the registry does not know.
    #[error("step {position}: unknown operation \"{id}\"")]
    UnknownOperation {
        /// 1-based position.
        position: usize,
        /// The id as written.
        id: String,
    },
    /// The operation refused its arguments.
    #[error("step {position} ({title}): {error}")]
    Arguments {
        /// 1-based position.
        position: usize,
        /// The operation's title.
        title: String,
        /// Why.
        error: ArgsError,
    },
    /// A plugin operation in a context that allows none.
    #[error(
        "step {position}: plugin_ops_outside_workbench is off ([transmutations] in \
         config.toml): plugin operation \"{id}\" runs only in the recipe view"
    )]
    PluginOperation {
        /// 1-based position.
        position: usize,
        /// The operation's id.
        id: String,
    },
    /// A plugin operation whose plugin is not loaded (or is off): the recipe
    /// loads with the step kept, and does not build until the plugin is
    /// back.
    #[error(
        "step {position}: plugin {} not loaded or off · load it in Extensions",
        crate::ops::plugin_of(id).unwrap_or(id)
    )]
    PluginNotLoaded {
        /// 1-based position.
        position: usize,
        /// The operation's id as written.
        id: String,
    },
    /// A plugin operation whose plugin a contained panic disabled: the
    /// step says why until the plugin is enabled or reloaded.
    #[error(
        "step {position}: plugin {} {reason} · it is off until you reload it in Extensions",
        crate::ops::plugin_of(id).unwrap_or(id)
    )]
    PluginFaulted {
        /// 1-based position.
        position: usize,
        /// The operation's id as written.
        id: String,
        /// What the plugin did (`panicked: …`).
        reason: String,
    },
    /// The operation's arguments alone cost more than this context allows.
    #[error("step {position} ({title}): {what} {need} is over the limit of {have} here")]
    TooCostly {
        /// 1-based position.
        position: usize,
        /// The operation's title.
        title: String,
        /// Which budget (`work`, `memory`).
        what: &'static str,
        /// What the arguments declare.
        need: u64,
        /// The context's budget.
        have: u64,
    },
    /// A kind of operation this context admits none of (key derivation or
    /// brute force where a recipe runs per payload or as a sample).
    #[error("step {position} ({title}): {what} is not allowed in this context")]
    NotAllowed {
        /// 1-based position.
        position: usize,
        /// The operation's title.
        title: String,
        /// What kind (`key derivation`, `brute force`).
        what: &'static str,
    },
    /// A flow-control step that cannot work as written (an unknown label, a
    /// reference to a register that is not set, a loop where none is allowed).
    #[error("step {position} ({title}): {message}")]
    Flow {
        /// 1-based position.
        position: usize,
        /// The operation's title.
        title: String,
        /// What is wrong.
        message: String,
    },
    /// Fallback for a refusal the schema stage did not foresee.
    #[error("{0}")]
    Schema(String),
}

/// `step 2: ` or nothing.
fn at(position: Option<usize>) -> String {
    position.map_or_else(String::new, |p| format!("step {p}: "))
}

impl RecipeError {
    /// The step this error belongs to (1-based), if any.
    pub fn position(&self) -> Option<usize> {
        match self {
            Self::UnknownKey { position, .. } | Self::WrongType { position, .. } => *position,
            Self::StepNotTable { position }
            | Self::OpMissing { position }
            | Self::UnknownOperation { position, .. }
            | Self::Arguments { position, .. }
            | Self::PluginOperation { position, .. }
            | Self::PluginNotLoaded { position, .. }
            | Self::PluginFaulted { position, .. }
            | Self::TooCostly { position, .. }
            | Self::NotAllowed { position, .. }
            | Self::Flow { position, .. } => Some(*position),
            _ => None,
        }
    }
}

/// Why a recipe was refused: the first [`MAX_REPORTED`] problems of the
/// first failing stage, and how many there were in total.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeErrors {
    first: RecipeError,
    more: Vec<RecipeError>,
    total: usize,
}

impl RecipeErrors {
    /// The first problem (shown on its own).
    pub fn first(&self) -> &RecipeError {
        &self.first
    }

    /// The collected problems (at most [`MAX_REPORTED`]), first included.
    pub fn errors(&self) -> impl Iterator<Item = &RecipeError> {
        std::iter::once(&self.first).chain(&self.more)
    }

    /// How many problems the stage found (may exceed what is collected).
    pub fn total(&self) -> usize {
        self.total
    }
}

impl From<RecipeError> for RecipeErrors {
    fn from(first: RecipeError) -> Self {
        Self {
            first,
            more: Vec::new(),
            total: 1,
        }
    }
}

impl fmt::Display for RecipeErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.first)?;
        if self.total > 1 {
            write!(f, " · and {} more", self.total - 1)?;
        }
        Ok(())
    }
}

impl std::error::Error for RecipeErrors {}

/// Collects up to [`MAX_REPORTED`] errors of one stage.
#[derive(Debug, Default)]
struct Collector {
    errors: Vec<RecipeError>,
    total: usize,
}

impl Collector {
    fn push(&mut self, e: RecipeError) {
        self.total += 1;
        if self.errors.len() < MAX_REPORTED {
            self.errors.push(e);
        }
    }

    /// `Err` with what was collected, if anything.
    fn finish(&mut self) -> Result<(), RecipeErrors> {
        let mut errors = std::mem::take(&mut self.errors).into_iter();
        let total = std::mem::take(&mut self.total);
        match errors.next() {
            None => Ok(()),
            Some(first) => Err(RecipeErrors {
                first,
                more: errors.collect(),
                total,
            }),
        }
    }
}

/// The recipe step that is Transmuter transform `t`: the built-in
/// operation whose build with its defaults (or with one choice or switch
/// changed) is that transform (`url-encode` with `mode = "all_chars"` for
/// URL-encode all). `None` when no operation is.
pub fn op_for_transform(t: crate::transmuter::Transform) -> Option<RecipeOp> {
    use crate::ops::ArgKind;
    let is = |spec: &ops::OpSpec, args: &Map<String, Value>| {
        (spec.build)(&Value::Object(args.clone()))
            .ok()
            .and_then(|o| o.transform())
            == Some(t)
    };
    for spec in ops::builtins() {
        if spec.args.iter().any(|a| a.required) {
            continue;
        }
        let Value::Object(base) = spec.default_args() else {
            continue;
        };
        // Each argument's other values (choices and switches only).
        let others: Vec<(&str, Vec<Value>)> = spec
            .args
            .iter()
            .map(|arg| {
                let values = match arg.kind {
                    ArgKind::Choice { choices, default } => choices
                        .iter()
                        .filter(|c| c.value != default)
                        .map(|c| Value::String(c.value.to_owned()))
                        .collect(),
                    ArgKind::Bool { default } => vec![Value::Bool(!default)],
                    _ => Vec::new(),
                };
                (arg.key, values)
            })
            .collect();
        let found = |changes: &[(&str, &Value)]| {
            let mut args = base.clone();
            for (k, v) in changes {
                args.insert((*k).to_owned(), (*v).clone());
            }
            is(spec, &args).then(|| {
                let mut written = Map::new();
                for (k, v) in changes {
                    written.insert((*k).to_owned(), (*v).clone());
                }
                RecipeOp::new(spec.id).with_args(Value::Object(written))
            })
        };
        if let Some(op) = found(&[]) {
            return Some(op);
        }
        // One argument changed, then two (`form` and `strict`).
        for (i, (ka, va)) in others.iter().enumerate() {
            for a in va {
                if let Some(op) = found(&[(ka, a)]) {
                    return Some(op);
                }
                for (kb, vb) in others.iter().skip(i + 1) {
                    for b in vb {
                        if let Some(op) = found(&[(ka, a), (kb, b)]) {
                            return Some(op);
                        }
                    }
                }
            }
        }
    }
    None
}

impl Recipe {
    /// A new, untitled recipe with one step per transform of a Transmuter
    /// panel chain (`transmuter.recipe.from_panels`, TX-T8). A transform no
    /// operation is becomes a comment naming it, so the step count and the
    /// order are kept and nothing is silently dropped.
    pub fn from_chain(chain: &[crate::transmuter::Transform]) -> Recipe {
        let mut r = Recipe::new(UNTITLED);
        for t in chain.iter().take(MAX_OPERATIONS) {
            r.operations.push(op_for_transform(*t).unwrap_or_else(|| {
                RecipeOp::new("comment").with_args(serde_json::json!({
                    "text": format!("{} (no operation)", t.title())
                }))
            }));
        }
        r
    }
}

/// A single operation as a one-entry recipe (Transform selection previews).
pub fn single(op: &str, args: Value) -> Recipe {
    let mut r = Recipe::new(UNTITLED);
    r.operations.push(RecipeOp::new(op).with_args(args));
    r
}

/// Builds one operation directly from its id and arguments (tests only: a
/// runnable operation outside a test comes from [`Recipe::build`], which
/// takes a profile).
#[cfg(test)]
pub fn build_op(id: &str, args: &Value) -> Result<Box<dyn ops::Operation>, RecipeError> {
    let spec = ops::resolve_builtin(id).ok_or_else(|| RecipeError::UnknownOperation {
        position: 1,
        id: id.to_owned(),
    })?;
    (spec.build)(args).map_err(|error| RecipeError::Arguments {
        position: 1,
        title: spec.title.to_owned(),
        error,
    })
}
