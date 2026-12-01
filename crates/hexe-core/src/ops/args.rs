//! Argument specs and the one strict argument parser every operation uses.
//!
//! Validation against the [`ArgSpec`]s (types, choices, text caps, unknown
//! keys) happens here, in one place, before serde fills the operation's
//! args struct; the unknown-key policy is the single constant
//! [`UNKNOWN_ARGUMENTS`].

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::{format_size, ArgsError};

/// What to do with an argument key the operation does not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnknownArguments {
    /// Refuse the arguments ([`ArgsError::UnknownArgument`]).
    Refuse,
    /// Drop the key and build anyway.
    Ignore,
}

/// The unknown-argument policy (docs/ux/cauldron.md §17 q5): strict, so a
/// typo or an argument from a newer hexe is never silently dropped.
pub const UNKNOWN_ARGUMENTS: UnknownArguments = UnknownArguments::Refuse;

/// One choice of a [`ArgKind::Choice`] argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    /// Value stored in the recipe (`"url_safe"`).
    pub value: &'static str,
    /// Label shown in the form (`"URL-safe"`).
    pub label: &'static str,
}

/// The type of an argument, with its default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgKind {
    /// A string of at most `max` bytes.
    Text {
        /// Size cap in bytes.
        max: usize,
        /// Default value.
        default: &'static str,
    },
    /// A checkbox.
    Bool {
        /// Default value.
        default: bool,
    },
    /// One of a fixed set of strings.
    Choice {
        /// The choices, in form order.
        choices: &'static [Choice],
        /// Default choice value.
        default: &'static str,
    },
}

/// One argument of an operation: what the generic argument form renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArgSpec {
    /// Key in the recipe's `args` object (snake_case).
    pub key: &'static str,
    /// Form label.
    pub label: &'static str,
    /// Type and default.
    pub kind: ArgKind,
}

impl ArgSpec {
    /// The default as a JSON value.
    pub fn default_value(&self) -> Value {
        match self.kind {
            ArgKind::Text { default, .. } | ArgKind::Choice { default, .. } => {
                Value::String(default.to_owned())
            }
            ArgKind::Bool { default } => Value::Bool(default),
        }
    }

    /// Checks one value against this spec.
    fn check(&self, value: &Value) -> Result<(), ArgsError> {
        let invalid = |reason: String| ArgsError::Invalid {
            key: self.key.to_owned(),
            reason,
        };
        match (self.kind, value) {
            (ArgKind::Text { max, .. }, Value::String(s)) => {
                if s.len() > max {
                    return Err(ArgsError::TooLong {
                        key: self.key.to_owned(),
                        max,
                    });
                }
                Ok(())
            }
            (ArgKind::Text { max, .. }, _) => Err(invalid(format!(
                "expected text (at most {})",
                format_size(max)
            ))),
            (ArgKind::Bool { .. }, Value::Bool(_)) => Ok(()),
            (ArgKind::Bool { .. }, _) => Err(invalid("expected true or false".to_owned())),
            (ArgKind::Choice { choices, .. }, Value::String(s))
                if choices.iter().any(|c| c.value == s) =>
            {
                Ok(())
            }
            (ArgKind::Choice { choices, .. }, _) => {
                let list = choices
                    .iter()
                    .map(|c| format!("\"{}\"", c.value))
                    .collect::<Vec<_>>()
                    .join(", ");
                Err(invalid(format!("expected one of {list}")))
            }
        }
    }
}

/// Parses an operation's JSON arguments strictly against `specs` and
/// deserialises them into its args struct (`T` fills missing keys with its
/// defaults, which tests check equal the specs' defaults).
pub fn parse_args<T: DeserializeOwned>(specs: &[ArgSpec], args: &Value) -> Result<T, ArgsError> {
    let Value::Object(map) = args else {
        return Err(ArgsError::NotAnObject);
    };
    let mut kept = Map::new();
    for (key, value) in map {
        match specs.iter().find(|s| s.key == key) {
            Some(spec) => {
                spec.check(value)?;
                kept.insert(key.clone(), value.clone());
            }
            None => match UNKNOWN_ARGUMENTS {
                UnknownArguments::Refuse => {
                    return Err(ArgsError::UnknownArgument { key: key.clone() })
                }
                UnknownArguments::Ignore => {}
            },
        }
    }
    serde_json::from_value(Value::Object(kept)).map_err(|e| ArgsError::Invalid {
        key: String::new(),
        reason: e.to_string(),
    })
}

/// The args struct of an operation without arguments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub(crate) struct NoArgs {}
