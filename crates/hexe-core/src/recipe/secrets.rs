//! Secret arguments in recipes (docs/design/transmutations-engine.md §4).
//!
//! An argument whose spec is `secret` (a key, a passphrase) is **stored** in
//! a library file (0600, like every recipe file) and **withheld** from
//! anything handed to someone else: a share string, an exported file, an
//! Apprentice card. Withheld means replaced by a placeholder,
//! `key = { secret = "<label>" }`, which loads and validates but does not
//! build until the importer fills it in.

use serde_json::{Map, Value};

use crate::ops::{OpLookup, SECRET_PLACEHOLDER};

use super::Recipe;

/// Whether a share string or an export carries secret arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Secrets {
    /// Replace every secret by a placeholder (the default).
    #[default]
    Strip,
    /// Keep them: an explicit, confirmed choice of the operator.
    Include,
}

fn placeholder(hint: &str) -> Value {
    let mut table = Map::new();
    table.insert(
        SECRET_PLACEHOLDER.to_owned(),
        Value::String(hint.to_owned()),
    );
    Value::Object(table)
}

fn is_placeholder(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|t| t.len() == 1 && t.contains_key(SECRET_PLACEHOLDER))
}

impl Recipe {
    /// A copy fit to hand to someone else: every secret argument is replaced
    /// by a placeholder naming the argument's label. An operation `ops` does
    /// not know has **all** its arguments withheld, since which of them are
    /// secret cannot be told (fail closed).
    pub fn without_secrets(&self, ops: &dyn OpLookup) -> Recipe {
        let mut shared = self.clone();
        for op in &mut shared.operations {
            match ops.op(&op.op) {
                Some(def) => {
                    for spec in def.meta().args.iter().filter(|s| s.secret) {
                        if let Some(value) = op.args.get_mut(spec.key) {
                            *value = placeholder(spec.label);
                        }
                    }
                }
                None => {
                    for (key, value) in &mut op.args {
                        *value = placeholder(key);
                    }
                }
            }
        }
        shared
    }

    /// Whether any step carries a secret argument's value.
    pub fn has_secrets(&self, ops: &dyn OpLookup) -> bool {
        self.operations.iter().any(|op| {
            ops.op(&op.op).is_some_and(|def| {
                def.meta()
                    .args
                    .iter()
                    .any(|s| s.secret && op.args.get(s.key).is_some_and(|v| !is_placeholder(v)))
            })
        })
    }

    /// The secrets still withheld, as (1-based step, argument key): what an
    /// importer must fill in before the recipe builds.
    pub fn missing_secrets(&self, ops: &dyn OpLookup) -> Vec<(usize, String)> {
        let mut missing = Vec::new();
        for (i, op) in self.operations.iter().enumerate() {
            let Some(def) = ops.op(&op.op) else { continue };
            for spec in def.meta().args.iter().filter(|s| s.secret) {
                if op.args.get(spec.key).is_some_and(is_placeholder) {
                    missing.push((i + 1, spec.key.to_owned()));
                }
            }
        }
        missing
    }

    /// Every argument still to be filled in, as (1-based step, argument
    /// key): a required argument that is not given (a key, an IV, a salt
    /// have no default) and a secret that was withheld. The recipe loads
    /// and validates with these open; it does not build.
    pub fn missing_arguments(&self, ops: &dyn OpLookup) -> Vec<(usize, String)> {
        let mut missing = Vec::new();
        for (i, op) in self.operations.iter().enumerate() {
            let Some(def) = ops.op(&op.op) else { continue };
            for spec in def.meta().args {
                let open = match op.args.get(spec.key) {
                    None => spec.required,
                    Some(value) => spec.secret && is_placeholder(value),
                };
                if open {
                    missing.push((i + 1, spec.key.to_owned()));
                }
            }
        }
        missing
    }
}
