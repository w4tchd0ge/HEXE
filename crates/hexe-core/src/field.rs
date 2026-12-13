//! One field vocabulary (PC2, `docs/arch/plugin-contributions.md` §6.1):
//! what a settings section, a form pane and an Ask dialog are built from,
//! and the one validator of a value entered for a field.
//!
//! A [`FieldSpec`] is **owned** and serde: a plugin declares its fields at
//! run time and they change on every reload, so they never go into the
//! process-lifetime pool an operation's [`ArgSpec`]s live in. Every
//! operation argument converts into one (`From<&ArgSpec>`).
//!
//! There is one validator, [`read_kind`]: [`FieldSpec::parse`] and the
//! operations' own [`Args::parse`](crate::ops::Args::parse) both call it,
//! so a value is checked the same way wherever it is entered. No message it
//! writes carries the value (a field may be a secret).
//!
//! What a plugin declares is untrusted: [`FieldSpec::validate`] says what
//! cannot be registered at all (a key outside `[a-z0-9_]{1,32}`, a list of
//! lists, a choice of nothing), [`FieldSpec::clamp`] cuts the rest to the
//! caps below. Nothing here panics on any input and nothing touches the
//! disk (a [`FieldKind::Path`] is text).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::ops::{format_size, ArgKind, ArgSpec, ByteFormat, Choice, Real};

/// Most fields of one form or settings section.
pub const MAX_FIELDS: usize = 32;
/// Largest text value of a field, in bytes (also a path's, a byte value's
/// and a toggle's text).
pub const MAX_FIELD_TEXT: usize = 4 * 1024;
/// Most choices of a choice field (and options of a toggle).
pub const MAX_CHOICES: usize = 64;
/// Most items of a list field.
pub const MAX_LIST_ITEMS: usize = 64;
/// Most entries of a map field.
pub const MAX_MAP_ENTRIES: usize = 64;
/// Longest field key, in bytes.
pub const MAX_FIELD_KEY: usize = 32;
/// Longest field label, in characters.
pub const MAX_FIELD_LABEL: usize = 64;
/// Longest help line of a field, in characters.
pub const MAX_FIELD_HELP: usize = 120;
/// Longest key of a map field's entry and longest choice value, in bytes.
pub const MAX_ENTRY_KEY: usize = 64;
/// Longest unit of a whole-number field, in characters.
const MAX_UNIT: usize = 16;
/// Deepest TOML value read (a field value is at most a list or a table of
/// plain values, so anything deeper is not one).
const MAX_TOML_DEPTH: usize = 4;

/// One choice of a [`FieldKind::Choice`] or option of a
/// [`FieldKind::Toggle`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldChoice {
    /// The value stored.
    pub value: String,
    /// The label shown.
    pub label: String,
}

/// One field: what the shared form draws and [`FieldSpec::parse`] checks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldSpec {
    /// Its key: `[a-z0-9_]{1,32}` (no dot, so never a nested path).
    pub key: String,
    /// Form label, at most [`MAX_FIELD_LABEL`] characters.
    pub label: String,
    /// One line of help, at most [`MAX_FIELD_HELP`] characters (may be
    /// empty).
    #[serde(default)]
    pub help: String,
    /// A key or passphrase: masked wherever it is shown, never in an error
    /// or a log line.
    #[serde(default)]
    pub secret: bool,
    /// Has no usable default: the form asks for it.
    #[serde(default)]
    pub required: bool,
    /// Type and default.
    pub kind: FieldKind,
}

/// The type of a field, with its default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum FieldKind {
    /// A string of at most `max` bytes.
    Text {
        /// Size cap in bytes.
        max: usize,
        /// Default value.
        #[serde(default)]
        default: String,
        /// What the empty field shows (may be empty).
        #[serde(default)]
        hint: String,
    },
    /// A checkbox.
    Bool {
        /// Default value.
        #[serde(default)]
        default: bool,
    },
    /// One of a fixed set of strings.
    Choice {
        /// The choices, in form order.
        choices: Vec<FieldChoice>,
        /// Default choice value.
        default: String,
    },
    /// A whole number in `min..=max`.
    Int {
        /// Smallest value accepted.
        min: i64,
        /// Largest value accepted.
        max: i64,
        /// What one step of the form's stepper adds (at least 1).
        step: i64,
        /// Unit shown after the number (may be empty).
        #[serde(default)]
        unit: String,
        /// Default value.
        default: i64,
    },
    /// A number in `min..=max`.
    Float {
        /// Smallest value accepted.
        min: f64,
        /// Largest value accepted.
        max: f64,
        /// What one step of the form's stepper adds (above 0).
        step: f64,
        /// Default value.
        default: f64,
    },
    /// A file-system path, as text.
    Path {
        /// The path names a folder, not a file.
        #[serde(default)]
        dir: bool,
        /// Default path (may be empty).
        #[serde(default)]
        default: String,
    },
    /// A list of plain values (text, whole numbers, choices or paths),
    /// empty by default.
    List {
        /// What one item is.
        item: Box<FieldKind>,
        /// Most items.
        max_items: usize,
    },
    /// A table from text keys to plain values (text, whole numbers or
    /// checkboxes), empty by default.
    Map {
        /// What one value is.
        value: Box<FieldKind>,
        /// Most entries.
        max_entries: usize,
    },
    /// A byte value written as text in one of `formats`.
    Bytes {
        /// Cap on the decoded value, in bytes.
        max: usize,
        /// The formats offered, in form order.
        formats: Vec<ByteFormat>,
        /// The format a plain string is read in.
        default_format: ByteFormat,
        /// Default text, in `default_format`.
        #[serde(default)]
        default: String,
    },
    /// A text value plus a selector that is not a byte format.
    Toggle {
        /// The selector's options, in form order.
        options: Vec<FieldChoice>,
        /// The option a plain string is read with.
        default_option: String,
        /// Size cap of the text, in bytes.
        max: usize,
        /// Default text.
        #[serde(default)]
        default: String,
    },
}

/// A validated field value.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum FieldValue {
    /// [`FieldKind::Text`].
    Text(String),
    /// [`FieldKind::Bool`].
    Bool(bool),
    /// [`FieldKind::Choice`]: the chosen value.
    Choice(String),
    /// [`FieldKind::Int`].
    Int(i64),
    /// [`FieldKind::Float`] (always finite).
    Float(f64),
    /// [`FieldKind::Path`].
    Path(String),
    /// [`FieldKind::List`]: the items, in order.
    List(Vec<FieldValue>),
    /// [`FieldKind::Map`]: the entries, in order.
    Map(Vec<(String, FieldValue)>),
    /// [`FieldKind::Bytes`].
    Bytes {
        /// The format `source` is written in.
        format: ByteFormat,
        /// The text as written.
        source: String,
        /// `source` decoded.
        bytes: Vec<u8>,
    },
    /// [`FieldKind::Toggle`].
    Toggle {
        /// The chosen option value.
        option: String,
        /// The text.
        value: String,
    },
}

/// Why a value does not fit its field, or a field cannot be declared. No
/// variant carries the value entered.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FieldError {
    /// The value is not what the field takes.
    #[error("{key}: {reason}")]
    Invalid {
        /// The field's key.
        key: String,
        /// What was expected.
        reason: String,
    },
    /// The value is over the field's size cap.
    #[error("{key}: at most {}", size_text(.max))]
    TooLong {
        /// The field's key.
        key: String,
        /// The cap, in bytes.
        max: usize,
    },
    /// The declaration itself cannot be registered.
    #[error("field {key}: {reason}")]
    Spec {
        /// The field's key, cut to [`MAX_FIELD_KEY`] characters.
        key: String,
        /// Which rule it breaks.
        reason: String,
    },
    /// More than [`MAX_FIELDS`] fields.
    #[error("at most {MAX_FIELDS} fields")]
    TooManyFields,
}

fn size_text(max: &usize) -> String {
    format_size(*max)
}

impl FieldError {
    /// What is wrong, without the field's key (a Problems row names the
    /// field itself).
    pub fn reason(&self) -> String {
        match self {
            FieldError::Invalid { reason, .. } | FieldError::Spec { reason, .. } => reason.clone(),
            FieldError::TooLong { max, .. } => format!("at most {}", format_size(*max)),
            FieldError::TooManyFields => self.to_string(),
        }
    }
}

/// Why [`read_kind`] refused a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReadError {
    /// Over the size cap (bytes).
    TooLong(usize),
    /// Not what the kind takes; the text never carries the value.
    Invalid(String),
}

/// The single entry of a one-key table (`{ hex = "…" }`), when `value` is one
/// with a string inside.
pub(crate) fn one_key_table(value: &Value) -> Option<(&str, &str)> {
    let map = value.as_object()?;
    let mut entries = map.iter();
    match (entries.next(), entries.next()) {
        (Some((k, Value::String(v))), None) => Some((k.as_str(), v.as_str())),
        _ => None,
    }
}

fn quoted_list<'a>(names: impl Iterator<Item = &'a str>) -> String {
    names
        .map(|n| format!("\"{n}\""))
        .collect::<Vec<_>>()
        .join(", ")
}

/// True for what one item of a list may be.
const fn list_item_ok(kind: &ArgKind<'_>) -> bool {
    matches!(
        kind,
        ArgKind::Text { .. } | ArgKind::Int { .. } | ArgKind::Choice { .. } | ArgKind::Path { .. }
    )
}

/// True for what one value of a map may be.
const fn map_value_ok(kind: &ArgKind<'_>) -> bool {
    matches!(
        kind,
        ArgKind::Text { .. } | ArgKind::Int { .. } | ArgKind::Bool { .. }
    )
}

/// The one validator: reads the wire value `value` (JSON; what a recipe
/// step, a config table or a script hands over) as a value of `kind`. The
/// flag says whether it was in the shorthand form (a plain string in the
/// default format or option of a byte or toggle value).
pub(crate) fn read_kind(kind: ArgKind<'_>, value: &Value) -> Result<(FieldValue, bool), ReadError> {
    let invalid = |reason: String| ReadError::Invalid(reason);
    match (kind, value) {
        (ArgKind::Text { max, .. }, Value::String(s)) => {
            if s.len() > max {
                return Err(ReadError::TooLong(max));
            }
            Ok((FieldValue::Text(s.clone()), true))
        }
        (ArgKind::Text { max, .. }, _) => Err(invalid(format!(
            "expected text (at most {})",
            format_size(max)
        ))),
        (ArgKind::Bool { .. }, Value::Bool(b)) => Ok((FieldValue::Bool(*b), true)),
        (ArgKind::Bool { .. }, _) => Err(invalid("expected true or false".to_owned())),
        (ArgKind::Choice { choices, .. }, Value::String(s))
            if choices.iter().any(|c| c.value == s) =>
        {
            Ok((FieldValue::Choice(s.clone()), true))
        }
        (ArgKind::Choice { choices, .. }, _) => Err(invalid(format!(
            "expected one of {}",
            quoted_list(choices.iter().map(|c| c.value))
        ))),
        (ArgKind::Int { min, max, .. }, v) => match v.as_i64() {
            Some(n) if (min..=max).contains(&n) => Ok((FieldValue::Int(n), true)),
            // An open end is not shown as i64's bound (QA-2714).
            _ => Err(invalid(match (min == i64::MIN, max == i64::MAX) {
                (true, true) => "expected a whole number".to_owned(),
                (true, false) => format!("expected a whole number up to {max}"),
                (false, true) => format!("expected a whole number from {min}"),
                (false, false) => format!("expected a whole number from {min} to {max}"),
            })),
        },
        (
            ArgKind::Bytes {
                max,
                formats,
                default_format,
                ..
            },
            v,
        ) => {
            let expected = || {
                invalid(format!(
                    "expected text, or a table with one of {}",
                    quoted_list(formats.iter().map(|f| f.name()))
                ))
            };
            let (format, source) = match v {
                Value::String(s) => (default_format, s.as_str()),
                other => {
                    let (name, source) = one_key_table(other).ok_or_else(expected)?;
                    let format = ByteFormat::from_name(name)
                        .filter(|f| formats.contains(f))
                        .ok_or_else(expected)?;
                    (format, source)
                }
            };
            // No format needs more than nine characters per byte.
            if source.len() > max.saturating_mul(9).saturating_add(16) {
                return Err(ReadError::TooLong(max));
            }
            let bytes = format.decode(source).map_err(invalid)?;
            if bytes.len() > max {
                return Err(ReadError::TooLong(max));
            }
            Ok((
                FieldValue::Bytes {
                    format,
                    source: source.to_owned(),
                    bytes,
                },
                format == default_format && v.is_string(),
            ))
        }
        (
            ArgKind::Toggle {
                options,
                default_option,
                max,
                ..
            },
            v,
        ) => {
            let expected = || {
                invalid(format!(
                    "expected text, or a table with one of {}",
                    quoted_list(options.iter().map(|c| c.value))
                ))
            };
            let (option, text) = match v {
                Value::String(s) => (default_option, s.as_str()),
                other => {
                    let (name, text) = one_key_table(other).ok_or_else(expected)?;
                    let option = options
                        .iter()
                        .find(|c| c.value == name)
                        .ok_or_else(expected)?;
                    (option.value, text)
                }
            };
            if text.len() > max {
                return Err(ReadError::TooLong(max));
            }
            Ok((
                FieldValue::Toggle {
                    option: option.to_owned(),
                    value: text.to_owned(),
                },
                v.is_string(),
            ))
        }
        (ArgKind::Float { min, max, .. }, v) => match v.as_f64() {
            Some(n) if n.is_finite() && n >= min.get() && n <= max.get() => {
                Ok((FieldValue::Float(n), true))
            }
            _ => Err(invalid(format!("expected a number from {min} to {max}"))),
        },
        (ArgKind::Path { .. }, Value::String(s)) => {
            if s.len() > MAX_FIELD_TEXT {
                return Err(ReadError::TooLong(MAX_FIELD_TEXT));
            }
            if s.contains('\0') {
                return Err(invalid("expected a path".to_owned()));
            }
            Ok((FieldValue::Path(s.clone()), true))
        }
        (ArgKind::Path { .. }, _) => Err(invalid("expected a path".to_owned())),
        (ArgKind::List { item, max_items }, Value::Array(items)) => {
            if !list_item_ok(item) {
                return Err(invalid(
                    "a list holds text, whole numbers, choices or paths".to_owned(),
                ));
            }
            if items.len() > max_items {
                return Err(invalid(format!("expected at most {max_items} items")));
            }
            let mut out = Vec::with_capacity(items.len());
            for (n, raw) in items.iter().enumerate() {
                // One level only: an item is never a list or a table.
                let (value, _) = read_kind(*item, raw).map_err(|e| nested(n + 1, "item", e))?;
                out.push(value);
            }
            Ok((FieldValue::List(out), true))
        }
        (ArgKind::List { .. }, _) => Err(invalid("expected a list".to_owned())),
        (ArgKind::Map { value, max_entries }, Value::Object(map)) => {
            if !map_value_ok(value) {
                return Err(invalid(
                    "a table holds text, whole numbers or true/false".to_owned(),
                ));
            }
            if map.len() > max_entries {
                return Err(invalid(format!("expected at most {max_entries} entries")));
            }
            let mut out = Vec::with_capacity(map.len());
            for (n, (key, raw)) in map.iter().enumerate() {
                if key.is_empty() || key.len() > MAX_ENTRY_KEY {
                    return Err(invalid(format!(
                        "entry {}: a key is 1 to {MAX_ENTRY_KEY} bytes",
                        n + 1
                    )));
                }
                let (v, _) = read_kind(*value, raw).map_err(|e| nested(n + 1, "entry", e))?;
                out.push((key.clone(), v));
            }
            Ok((FieldValue::Map(out), true))
        }
        (ArgKind::Map { .. }, _) => Err(invalid("expected a table".to_owned())),
    }
}

/// The error of item or entry `n` of a list or table, as the whole value's.
fn nested(n: usize, what: &str, e: ReadError) -> ReadError {
    ReadError::Invalid(match e {
        ReadError::Invalid(reason) => format!("{what} {n}: {reason}"),
        ReadError::TooLong(max) => format!("{what} {n}: at most {}", format_size(max)),
    })
}

/// What stands for an item kind that may not be one (a list of lists): the
/// validator refuses it, and nothing walks further down a hostile nesting.
const NOT_PLAIN: ArgKind<'static> = ArgKind::Map {
    value: &ArgKind::Bool { default: false },
    max_entries: 0,
};

fn borrowed_choices(list: &[FieldChoice]) -> Vec<Choice<'_>> {
    list.iter()
        .map(|c| Choice {
            value: &c.value,
            label: &c.label,
        })
        .collect()
}

impl FieldKind {
    /// True for a kind that holds other values.
    const fn is_container(&self) -> bool {
        matches!(self, FieldKind::List { .. } | FieldKind::Map { .. })
    }

    /// Calls `f` with this kind in the borrowed form the validator and the
    /// operations use. An item kind that is itself a list or a table is
    /// handed over as one the validator refuses.
    pub(crate) fn with_arg_kind<R>(&self, f: &mut dyn FnMut(ArgKind<'_>) -> R) -> R {
        match self {
            FieldKind::Text { max, default, .. } => f(ArgKind::Text { max: *max, default }),
            FieldKind::Bool { default } => f(ArgKind::Bool { default: *default }),
            FieldKind::Choice { choices, default } => f(ArgKind::Choice {
                choices: &borrowed_choices(choices),
                default,
            }),
            FieldKind::Int {
                min, max, default, ..
            } => f(ArgKind::Int {
                min: *min,
                max: *max,
                default: *default,
            }),
            FieldKind::Float {
                min, max, default, ..
            } => f(ArgKind::Float {
                min: Real::new(*min),
                max: Real::new(*max),
                default: Real::new(*default),
            }),
            FieldKind::Path { dir, default } => f(ArgKind::Path { dir: *dir, default }),
            FieldKind::List { item, max_items } => {
                if item.is_container() {
                    return f(ArgKind::List {
                        item: &NOT_PLAIN,
                        max_items: *max_items,
                    });
                }
                item.with_arg_kind(&mut |inner| {
                    f(ArgKind::List {
                        item: &inner,
                        max_items: *max_items,
                    })
                })
            }
            FieldKind::Map { value, max_entries } => {
                if value.is_container() {
                    return f(ArgKind::Map {
                        value: &NOT_PLAIN,
                        max_entries: *max_entries,
                    });
                }
                value.with_arg_kind(&mut |inner| {
                    f(ArgKind::Map {
                        value: &inner,
                        max_entries: *max_entries,
                    })
                })
            }
            FieldKind::Bytes {
                max,
                formats,
                default_format,
                default,
            } => f(ArgKind::Bytes {
                max: *max,
                formats,
                default_format: *default_format,
                default,
            }),
            FieldKind::Toggle {
                options,
                default_option,
                max,
                default,
            } => f(ArgKind::Toggle {
                options: &borrowed_choices(options),
                default_option,
                max: *max,
                default,
            }),
        }
    }

    /// The owned form of an operation argument's kind. An item kind nested
    /// deeper than one level becomes text (no operation declares one).
    fn from_arg(kind: ArgKind<'_>, depth: usize) -> FieldKind {
        let owned = |list: &[Choice<'_>]| -> Vec<FieldChoice> {
            list.iter()
                .map(|c| FieldChoice {
                    value: c.value.to_owned(),
                    label: c.label.to_owned(),
                })
                .collect()
        };
        match kind {
            ArgKind::Text { max, default } => FieldKind::Text {
                max,
                default: default.to_owned(),
                hint: String::new(),
            },
            ArgKind::Bool { default } => FieldKind::Bool { default },
            ArgKind::Choice { choices, default } => FieldKind::Choice {
                choices: owned(choices),
                default: default.to_owned(),
            },
            ArgKind::Int { min, max, default } => FieldKind::Int {
                min,
                max,
                step: 1,
                unit: String::new(),
                default,
            },
            ArgKind::Float { min, max, default } => FieldKind::Float {
                min: min.get(),
                max: max.get(),
                step: 1.0,
                default: default.get(),
            },
            ArgKind::Path { dir, default } => FieldKind::Path {
                dir,
                default: default.to_owned(),
            },
            ArgKind::List { item, max_items } if depth == 0 => FieldKind::List {
                item: Box::new(FieldKind::from_arg(*item, depth + 1)),
                max_items,
            },
            ArgKind::Map { value, max_entries } if depth == 0 => FieldKind::Map {
                value: Box::new(FieldKind::from_arg(*value, depth + 1)),
                max_entries,
            },
            ArgKind::List { .. } | ArgKind::Map { .. } => plain_text(),
            ArgKind::Bytes {
                max,
                formats,
                default_format,
                default,
            } => FieldKind::Bytes {
                max,
                formats: formats.to_vec(),
                default_format,
                default: default.to_owned(),
            },
            ArgKind::Toggle {
                options,
                default_option,
                max,
                default,
            } => FieldKind::Toggle {
                options: owned(options),
                default_option: default_option.to_owned(),
                max,
                default: default.to_owned(),
            },
        }
    }

    /// Why this kind cannot be registered at all (what [`clamp`] would have
    /// to change the meaning of to fix); `None` when it can.
    ///
    /// [`clamp`]: FieldSpec::clamp
    fn refusal(&self) -> Option<&'static str> {
        match self {
            FieldKind::Choice { choices, .. } if choices.is_empty() => {
                Some("a choice needs at least one choice")
            }
            FieldKind::Toggle { options, .. } if options.is_empty() => {
                Some("a toggle needs at least one option")
            }
            FieldKind::Bytes { formats, .. } if formats.is_empty() => {
                Some("a byte value needs at least one format")
            }
            FieldKind::List { item, .. } => match &**item {
                FieldKind::Text { .. }
                | FieldKind::Int { .. }
                | FieldKind::Choice { .. }
                | FieldKind::Path { .. } => item.refusal(),
                _ => Some("a list holds text, whole numbers, choices or paths"),
            },
            FieldKind::Map { value, .. } => match &**value {
                FieldKind::Text { .. } | FieldKind::Int { .. } | FieldKind::Bool { .. } => None,
                _ => Some("a table holds text, whole numbers or true/false"),
            },
            _ => None,
        }
    }

    /// Cuts this kind to the caps. `nested` is true for the item kind of a
    /// list or a table: one that may not be an item becomes text.
    fn clamp(&mut self, nested: bool) {
        if nested && self.is_container() {
            *self = plain_text();
        }
        match self {
            FieldKind::Text { max, default, hint } => {
                *max = (*max).clamp(1, MAX_FIELD_TEXT);
                cut_bytes(default, *max);
                cut_line(hint, MAX_FIELD_LABEL);
            }
            FieldKind::Bool { .. } => {}
            FieldKind::Choice { choices, default } => {
                clamp_choices(choices);
                match choices.first() {
                    None => *self = plain_text(),
                    Some(first) => {
                        if !choices.iter().any(|c| c.value == *default) {
                            *default = first.value.clone();
                        }
                    }
                }
            }
            FieldKind::Int {
                min,
                max,
                step,
                unit,
                default,
            } => {
                if *min > *max {
                    std::mem::swap(min, max);
                }
                *default = (*default).clamp(*min, *max);
                *step = (*step).max(1);
                cut_line(unit, MAX_UNIT);
            }
            FieldKind::Float {
                min,
                max,
                step,
                default,
            } => {
                *min = Real::new(*min).get();
                *max = Real::new(*max).get();
                if *min > *max {
                    std::mem::swap(min, max);
                }
                *default = Real::new(*default).get().clamp(*min, *max);
                if !(step.is_finite() && *step > 0.0) {
                    *step = 1.0;
                }
            }
            FieldKind::Path { default, .. } => {
                default.retain(|c| c != '\0');
                cut_bytes(default, MAX_FIELD_TEXT);
            }
            FieldKind::List { item, max_items } => {
                *max_items = (*max_items).clamp(1, MAX_LIST_ITEMS);
                item.clamp(true);
                if !matches!(
                    **item,
                    FieldKind::Text { .. }
                        | FieldKind::Int { .. }
                        | FieldKind::Choice { .. }
                        | FieldKind::Path { .. }
                ) {
                    **item = plain_text();
                }
            }
            FieldKind::Map { value, max_entries } => {
                *max_entries = (*max_entries).clamp(1, MAX_MAP_ENTRIES);
                value.clamp(true);
                if !matches!(
                    **value,
                    FieldKind::Text { .. } | FieldKind::Int { .. } | FieldKind::Bool { .. }
                ) {
                    **value = plain_text();
                }
            }
            FieldKind::Bytes {
                max,
                formats,
                default_format,
                default,
            } => {
                *max = (*max).clamp(1, MAX_FIELD_TEXT);
                let mut seen: Vec<ByteFormat> = Vec::new();
                formats.retain(|f| {
                    let fresh = !seen.contains(f);
                    if fresh {
                        seen.push(*f);
                    }
                    fresh
                });
                if !formats.contains(default_format) {
                    match formats.first() {
                        Some(first) => *default_format = *first,
                        None => formats.push(*default_format),
                    }
                }
                let fits = default.len() <= max.saturating_mul(9).saturating_add(16)
                    && default_format
                        .decode(default)
                        .is_ok_and(|bytes| bytes.len() <= *max);
                if !fits {
                    default.clear();
                }
            }
            FieldKind::Toggle {
                options,
                default_option,
                max,
                default,
            } => {
                clamp_choices(options);
                *max = (*max).clamp(1, MAX_FIELD_TEXT);
                cut_bytes(default, *max);
                match options.first() {
                    None => *self = plain_text(),
                    Some(first) => {
                        if !options.iter().any(|c| c.value == *default_option) {
                            *default_option = first.value.clone();
                        }
                    }
                }
            }
        }
    }

    /// Whether this kind is within every cap ([`FieldSpec::within_limits`]).
    fn within_limits(&self, nested: bool) -> bool {
        let choices_ok = |list: &[FieldChoice]| {
            (1..=MAX_CHOICES).contains(&list.len())
                && list
                    .iter()
                    .all(|c| choice_value_ok(&c.value) && line_ok(&c.label, MAX_FIELD_LABEL))
        };
        match self {
            FieldKind::Text { max, default, hint } => {
                (1..=MAX_FIELD_TEXT).contains(max)
                    && default.len() <= *max
                    && line_ok(hint, MAX_FIELD_LABEL)
            }
            FieldKind::Bool { .. } => true,
            FieldKind::Choice { choices, default } => {
                choices_ok(choices) && choices.iter().any(|c| c.value == *default)
            }
            FieldKind::Int {
                min,
                max,
                step,
                unit,
                default,
            } => {
                min <= max
                    && (min..=max).contains(&default)
                    && *step >= 1
                    && line_ok(unit, MAX_UNIT)
            }
            FieldKind::Float {
                min,
                max,
                step,
                default,
            } => {
                [*min, *max, *step, *default].iter().all(|n| n.is_finite())
                    && min <= max
                    && min <= default
                    && default <= max
                    && *step > 0.0
            }
            FieldKind::Path { default, .. } => {
                default.len() <= MAX_FIELD_TEXT && !default.contains('\0')
            }
            FieldKind::List { item, max_items } => {
                !nested
                    && (1..=MAX_LIST_ITEMS).contains(max_items)
                    && matches!(
                        **item,
                        FieldKind::Text { .. }
                            | FieldKind::Int { .. }
                            | FieldKind::Choice { .. }
                            | FieldKind::Path { .. }
                    )
                    && item.within_limits(true)
            }
            FieldKind::Map { value, max_entries } => {
                !nested
                    && (1..=MAX_MAP_ENTRIES).contains(max_entries)
                    && matches!(
                        **value,
                        FieldKind::Text { .. } | FieldKind::Int { .. } | FieldKind::Bool { .. }
                    )
                    && value.within_limits(true)
            }
            FieldKind::Bytes {
                max,
                formats,
                default_format,
                default,
            } => {
                (1..=MAX_FIELD_TEXT).contains(max)
                    && formats.contains(default_format)
                    && default_format
                        .decode(default)
                        .is_ok_and(|bytes| bytes.len() <= *max)
            }
            FieldKind::Toggle {
                options,
                default_option,
                max,
                default,
            } => {
                choices_ok(options)
                    && options.iter().any(|c| c.value == *default_option)
                    && (1..=MAX_FIELD_TEXT).contains(max)
                    && default.len() <= *max
            }
        }
    }
}

/// The kind a field falls back to: text of the largest size, empty.
fn plain_text() -> FieldKind {
    FieldKind::Text {
        max: MAX_FIELD_TEXT,
        default: String::new(),
        hint: String::new(),
    }
}

/// Cuts `text` to at most `max` bytes, on a character boundary.
fn cut_bytes(text: &mut String, max: usize) {
    if text.len() > max {
        let mut end = max;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
}

/// Makes `text` one line of at most `max` characters: control characters
/// are removed, the rest is cut.
fn cut_line(text: &mut String, max: usize) {
    if text.chars().any(char::is_control) {
        text.retain(|c| !c.is_control());
    }
    if let Some((at, _)) = text.char_indices().nth(max) {
        text.truncate(at);
    }
}

/// True for one line of at most `max` characters.
fn line_ok(text: &str, max: usize) -> bool {
    !text.chars().any(char::is_control) && text.chars().count() <= max
}

/// True for a choice value hexe may show and write as it is: 1 to
/// [`MAX_ENTRY_KEY`] bytes with no control character and no hidden one
/// (bidi overrides and isolates, zero-width marks, the BOM, tag
/// characters), which could reorder or hide what the screen shows.
fn choice_value_ok(value: &str) -> bool {
    (1..=MAX_ENTRY_KEY).contains(&value.len())
        && !value.chars().any(|c| {
            c.is_control()
                || matches!(
                    u32::from(c),
                    0x061C
                        | 0x200B..=0x200F
                        | 0x2028..=0x202E
                        | 0x2060..=0x2069
                        | 0xFEFF
                        | 0xE0000..=0xE007F
                )
        })
}

/// Drops the choices whose value is empty, too long or holds a control or
/// hidden character ([`choice_value_ok`]), keeps the first [`MAX_CHOICES`]
/// and cuts the labels.
fn clamp_choices(list: &mut Vec<FieldChoice>) {
    list.retain(|c| choice_value_ok(&c.value));
    list.truncate(MAX_CHOICES);
    for c in list {
        cut_line(&mut c.label, MAX_FIELD_LABEL);
    }
}

/// True for a field key: `[a-z0-9_]{1,32}`.
pub fn valid_field_key(key: &str) -> bool {
    (1..=MAX_FIELD_KEY).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// `value` as JSON, for the validator. A date becomes its text; anything
/// nested deeper than a field value can be is `null` (which no kind takes).
fn toml_to_json(value: &toml::Value, depth: usize) -> Value {
    match value {
        toml::Value::String(s) => Value::String(s.clone()),
        toml::Value::Integer(n) => Value::Number((*n).into()),
        toml::Value::Float(n) => {
            serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number)
        }
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Datetime(d) => Value::String(d.to_string()),
        toml::Value::Array(_) | toml::Value::Table(_) if depth == 0 => Value::Null,
        toml::Value::Array(items) => {
            Value::Array(items.iter().map(|v| toml_to_json(v, depth - 1)).collect())
        }
        toml::Value::Table(table) => Value::Object(
            table
                .iter()
                .map(|(k, v)| (k.clone(), toml_to_json(v, depth - 1)))
                .collect(),
        ),
    }
}

impl FieldSpec {
    /// Checks `raw` (a value of a config table) against this field: the one
    /// validator. The error never carries the value.
    pub fn parse(&self, raw: &toml::Value) -> Result<FieldValue, FieldError> {
        self.parse_json(&toml_to_json(raw, MAX_TOML_DEPTH))
    }

    /// [`parse`](Self::parse) for a JSON value (what a script or a store
    /// hands over).
    pub fn parse_json(&self, raw: &Value) -> Result<FieldValue, FieldError> {
        let read = self.kind.with_arg_kind(&mut |kind| read_kind(kind, raw));
        match read {
            Ok((value, _)) => Ok(value),
            Err(ReadError::TooLong(max)) => Err(FieldError::TooLong {
                key: self.key.clone(),
                max,
            }),
            Err(ReadError::Invalid(reason)) => Err(FieldError::Invalid {
                key: self.key.clone(),
                reason,
            }),
        }
    }

    /// The field's default. Never fails: a default that does not fit its
    /// own kind (an undecodable byte text) reads as empty.
    pub fn default_value(&self) -> FieldValue {
        match &self.kind {
            FieldKind::Text { default, .. } => FieldValue::Text(default.clone()),
            FieldKind::Bool { default } => FieldValue::Bool(*default),
            FieldKind::Choice { default, .. } => FieldValue::Choice(default.clone()),
            FieldKind::Int { default, .. } => FieldValue::Int(*default),
            FieldKind::Float { default, .. } => FieldValue::Float(Real::new(*default).get()),
            FieldKind::Path { default, .. } => FieldValue::Path(default.clone()),
            FieldKind::List { .. } => FieldValue::List(Vec::new()),
            FieldKind::Map { .. } => FieldValue::Map(Vec::new()),
            FieldKind::Bytes {
                default_format,
                default,
                ..
            } => match default_format.decode(default) {
                Ok(bytes) => FieldValue::Bytes {
                    format: *default_format,
                    source: default.clone(),
                    bytes,
                },
                Err(_) => FieldValue::Bytes {
                    format: *default_format,
                    source: String::new(),
                    bytes: Vec::new(),
                },
            },
            FieldKind::Toggle {
                default_option,
                default,
                ..
            } => FieldValue::Toggle {
                option: default_option.clone(),
                value: default.clone(),
            },
        }
    }

    /// Why this field cannot be registered at all: a key outside
    /// `[a-z0-9_]{1,32}`, a list of lists, a choice of nothing. Everything
    /// else [`clamp`](Self::clamp) cuts.
    pub fn validate(&self) -> Result<(), FieldError> {
        let spec = |reason: &str| FieldError::Spec {
            key: self.key.chars().take(MAX_FIELD_KEY).collect(),
            reason: reason.to_owned(),
        };
        if !valid_field_key(&self.key) {
            return Err(spec("the key is 1 to 32 of a-z, 0-9 and _"));
        }
        match self.kind.refusal() {
            Some(reason) => Err(spec(reason)),
            None => Ok(()),
        }
    }

    /// Cuts the field to the caps (text 4 KiB, 64 choices, 64 list items,
    /// 64 map entries, one level of nesting, label 64 and help 120
    /// characters) and repairs what does not fit together (a default out
    /// of range, bounds the wrong way round, a default that is no choice).
    /// A key that is not one is rewritten to one; a kind that cannot stand
    /// (a list of lists, a choice of nothing) becomes text. Idempotent,
    /// never panics; afterwards [`within_limits`](Self::within_limits)
    /// holds.
    pub fn clamp(&mut self) {
        if !valid_field_key(&self.key) {
            let mut key: String = self
                .key
                .chars()
                .take(MAX_FIELD_KEY)
                .map(|c| match c {
                    'a'..='z' | '0'..='9' | '_' => c,
                    'A'..='Z' => c.to_ascii_lowercase(),
                    _ => '_',
                })
                .collect();
            if key.is_empty() {
                key.push_str("field");
            }
            self.key = key;
        }
        cut_line(&mut self.label, MAX_FIELD_LABEL);
        if self.label.is_empty() {
            self.label = self.key.clone();
        }
        cut_line(&mut self.help, MAX_FIELD_HELP);
        self.kind.clamp(false);
    }

    /// Whether the field is within every cap (what [`clamp`](Self::clamp)
    /// makes true).
    pub fn within_limits(&self) -> bool {
        valid_field_key(&self.key)
            && !self.label.is_empty()
            && line_ok(&self.label, MAX_FIELD_LABEL)
            && line_ok(&self.help, MAX_FIELD_HELP)
            && self.kind.within_limits(false)
    }
}

/// Cuts a set of fields to the caps: at most [`MAX_FIELDS`], each one
/// [`FieldSpec::clamp`]ed, and a field whose key an earlier one has is
/// dropped. Idempotent, never panics.
pub fn clamp_fields(fields: &mut Vec<FieldSpec>) {
    fields.truncate(MAX_FIELDS);
    for field in fields.iter_mut() {
        field.clamp();
    }
    let mut seen: Vec<String> = Vec::with_capacity(fields.len());
    fields.retain(|f| {
        let fresh = !seen.contains(&f.key);
        if fresh {
            seen.push(f.key.clone());
        }
        fresh
    });
}

/// Why a set of fields cannot be registered at all: too many, one that
/// [`FieldSpec::validate`] refuses, or a key used twice.
pub fn validate_fields(fields: &[FieldSpec]) -> Result<(), FieldError> {
    if fields.len() > MAX_FIELDS {
        return Err(FieldError::TooManyFields);
    }
    for (i, field) in fields.iter().enumerate() {
        field.validate()?;
        if fields.iter().take(i).any(|f| f.key == field.key) {
            return Err(FieldError::Spec {
                key: field.key.clone(),
                reason: "the key is taken".to_owned(),
            });
        }
    }
    Ok(())
}

impl From<&ArgSpec<'_>> for FieldSpec {
    fn from(arg: &ArgSpec<'_>) -> Self {
        FieldSpec {
            key: arg.key.to_owned(),
            label: arg.label.to_owned(),
            help: arg.help.to_owned(),
            secret: arg.secret,
            required: arg.required,
            kind: FieldKind::from_arg(arg.kind, 0),
        }
    }
}

impl FieldValue {
    /// The wire form: what [`FieldSpec::parse_json`] reads back as this
    /// value (a byte or toggle value as its one-key table).
    pub fn to_json(&self) -> Value {
        let table = |key: &str, text: &str| {
            let mut map = Map::new();
            map.insert(key.to_owned(), Value::String(text.to_owned()));
            Value::Object(map)
        };
        match self {
            FieldValue::Text(s) | FieldValue::Choice(s) | FieldValue::Path(s) => {
                Value::String(s.clone())
            }
            FieldValue::Bool(b) => Value::Bool(*b),
            FieldValue::Int(n) => Value::Number((*n).into()),
            FieldValue::Float(n) => {
                serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number)
            }
            FieldValue::List(items) => {
                Value::Array(items.iter().map(FieldValue::to_json).collect())
            }
            FieldValue::Map(entries) => Value::Object(
                entries
                    .iter()
                    .map(|(k, v)| (k.clone(), v.to_json()))
                    .collect(),
            ),
            FieldValue::Bytes { format, source, .. } => table(format.name(), source),
            FieldValue::Toggle { option, value } => table(option, value),
        }
    }

    /// The text of a text, choice or path value.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            FieldValue::Text(s) | FieldValue::Choice(s) | FieldValue::Path(s) => Some(s),
            _ => None,
        }
    }

    /// A whole-number value.
    pub fn as_int(&self) -> Option<i64> {
        match self {
            FieldValue::Int(n) => Some(*n),
            _ => None,
        }
    }

    /// A checkbox value.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            FieldValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// A number value (a whole number counts).
    pub fn as_float(&self) -> Option<f64> {
        match self {
            FieldValue::Float(n) => Some(*n),
            // Exact for every whole number a form can hold in practice.
            FieldValue::Int(n) => Some(*n as f64),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn text(key: &str) -> FieldSpec {
        FieldSpec {
            key: key.to_owned(),
            label: "A label".to_owned(),
            help: String::new(),
            secret: false,
            required: false,
            kind: FieldKind::Text {
                max: 8,
                default: "x".to_owned(),
                hint: String::new(),
            },
        }
    }

    fn of(kind: FieldKind) -> FieldSpec {
        FieldSpec { kind, ..text("k") }
    }

    fn int(min: i64, max: i64, default: i64) -> FieldKind {
        FieldKind::Int {
            min,
            max,
            step: 1,
            unit: String::new(),
            default,
        }
    }

    #[test]
    fn toml_and_json_read_the_same_way() {
        let spec = of(int(10, 5000, 200));
        assert_eq!(
            spec.parse(&toml::Value::Integer(100)),
            Ok(FieldValue::Int(100))
        );
        assert_eq!(
            spec.parse_json(&serde_json::json!(100)),
            Ok(FieldValue::Int(100))
        );
        let err = spec.parse(&toml::Value::Integer(9)).unwrap_err();
        assert_eq!(err.reason(), "expected a whole number from 10 to 5000");
        assert_eq!(spec.default_value(), FieldValue::Int(200));
    }

    /// QA-2714: an open end is not shown as i64's bound.
    #[test]
    fn an_unbounded_int_says_whole_number_only() {
        let text = toml::Value::String("abc".to_owned());
        let reason = |min, max| of(int(min, max, 0)).parse(&text).unwrap_err().reason();
        assert_eq!(reason(i64::MIN, i64::MAX), "expected a whole number");
        assert_eq!(reason(0, i64::MAX), "expected a whole number from 0");
        assert_eq!(reason(i64::MIN, 9), "expected a whole number up to 9");
    }

    #[test]
    fn the_new_kinds_validate() {
        let float = of(FieldKind::Float {
            min: 0.0,
            max: 1.0,
            step: 0.1,
            default: 0.5,
        });
        assert_eq!(
            float.parse(&toml::Value::Float(0.25)),
            Ok(FieldValue::Float(0.25))
        );
        // A whole number is a number.
        assert_eq!(
            float.parse(&toml::Value::Integer(1)),
            Ok(FieldValue::Float(1.0))
        );
        assert!(float.parse(&toml::Value::Float(f64::NAN)).is_err());
        assert!(float.parse(&toml::Value::Float(1.5)).is_err());

        let path = of(FieldKind::Path {
            dir: true,
            default: String::new(),
        });
        assert_eq!(
            path.parse_json(&serde_json::json!("/tmp/x")),
            Ok(FieldValue::Path("/tmp/x".to_owned()))
        );
        assert!(path.parse_json(&serde_json::json!("a\0b")).is_err());

        let list = of(FieldKind::List {
            item: Box::new(int(0, 9, 0)),
            max_items: 2,
        });
        assert_eq!(
            list.parse_json(&serde_json::json!([1, 2])),
            Ok(FieldValue::List(vec![
                FieldValue::Int(1),
                FieldValue::Int(2)
            ]))
        );
        assert_eq!(
            list.parse_json(&serde_json::json!([1, 2, 3]))
                .unwrap_err()
                .reason(),
            "expected at most 2 items"
        );
        assert_eq!(
            list.parse_json(&serde_json::json!([1, 77]))
                .unwrap_err()
                .reason(),
            "item 2: expected a whole number from 0 to 9"
        );

        let map = of(FieldKind::Map {
            value: Box::new(FieldKind::Bool { default: false }),
            max_entries: 4,
        });
        assert_eq!(
            map.parse_json(&serde_json::json!({ "a": true })),
            Ok(FieldValue::Map(vec![(
                "a".to_owned(),
                FieldValue::Bool(true)
            )]))
        );
        assert!(map.parse_json(&serde_json::json!({ "a": 1 })).is_err());
        assert!(map.parse_json(&serde_json::json!({ "": true })).is_err());
    }

    #[test]
    fn a_list_of_lists_is_refused_and_never_read() {
        let nested = of(FieldKind::List {
            item: Box::new(FieldKind::List {
                item: Box::new(int(0, 9, 0)),
                max_items: 2,
            }),
            max_items: 2,
        });
        assert!(nested.validate().is_err());
        assert!(nested.parse_json(&serde_json::json!([[1]])).is_err());
        let mut cut = nested;
        cut.clamp();
        assert!(cut.within_limits());
        assert!(cut.validate().is_ok());
    }

    #[test]
    fn an_error_never_carries_the_value() {
        let mut spec = text("token");
        spec.secret = true;
        let err = spec
            .parse_json(&serde_json::json!("hunter2-hunter2"))
            .unwrap_err();
        assert!(!err.to_string().contains("hunter2"));
        let choice = of(FieldKind::Choice {
            choices: vec![FieldChoice {
                value: "a".to_owned(),
                label: "A".to_owned(),
            }],
            default: "a".to_owned(),
        });
        let err = choice
            .parse_json(&serde_json::json!("hunter2"))
            .unwrap_err();
        assert!(!err.to_string().contains("hunter2"));
    }

    #[test]
    fn an_operation_argument_is_a_field() {
        let arg = ArgSpec {
            key: "alphabet",
            label: "Alphabet",
            help: "Which alphabet",
            secret: false,
            required: false,
            random_len: None,
            kind: ArgKind::Choice {
                choices: &[
                    Choice {
                        value: "standard",
                        label: "Standard",
                    },
                    Choice {
                        value: "url_safe",
                        label: "URL-safe",
                    },
                ],
                default: "standard",
            },
        };
        let field = FieldSpec::from(&arg);
        assert_eq!(field.key, "alphabet");
        assert!(field.within_limits());
        assert_eq!(
            field.parse_json(&serde_json::json!("url_safe")),
            Ok(FieldValue::Choice("url_safe".to_owned()))
        );
        // The same message the operation's own parser gives.
        let ours = field.parse_json(&serde_json::json!("x")).unwrap_err();
        let theirs =
            crate::ops::Args::parse(&[arg], &serde_json::json!({ "alphabet": "x" })).unwrap_err();
        assert!(theirs.to_string().contains(&ours.reason()), "{theirs}");
    }

    #[test]
    fn every_built_in_argument_converts_and_keeps_its_default() {
        let registry = crate::ops::OpRegistry::builtin();
        let mut seen = 0usize;
        for entry in registry.catalog() {
            let id = entry.id.to_string();
            let Some(def) = registry.lookup(&id) else {
                continue;
            };
            for arg in def.meta().args {
                let field = FieldSpec::from(arg);
                assert!(field.validate().is_ok(), "{id} {}", arg.key);
                // No built-in declares one of the PC2 kinds.
                assert!(
                    !matches!(
                        arg.kind,
                        ArgKind::Float { .. }
                            | ArgKind::Path { .. }
                            | ArgKind::List { .. }
                            | ArgKind::Map { .. }
                    ),
                    "{id} {}",
                    arg.key
                );
                if !arg.required {
                    assert_eq!(
                        field.parse_json(&arg.default_value()).ok(),
                        Some(field.default_value()),
                        "{id} {}",
                        arg.key
                    );
                }
                seen += 1;
            }
        }
        assert!(seen > 20, "{seen}");
    }

    #[test]
    fn an_operation_takes_the_new_kinds() {
        use crate::ops::Args;
        const PORT: ArgKind<'static> = ArgKind::Int {
            min: 0,
            max: 9,
            default: 0,
        };
        const FLAG: ArgKind<'static> = ArgKind::Bool { default: false };
        let arg = |key: &'static str, kind: ArgKind<'static>| ArgSpec {
            key,
            label: "L",
            help: "h",
            secret: false,
            required: false,
            random_len: None,
            kind,
        };
        let specs = [
            arg(
                "ratio",
                ArgKind::Float {
                    min: Real::new(0.0),
                    max: Real::new(1.0),
                    default: Real::new(0.5),
                },
            ),
            arg(
                "ports",
                ArgKind::List {
                    item: &PORT,
                    max_items: 3,
                },
            ),
            arg(
                "flags",
                ArgKind::Map {
                    value: &FLAG,
                    max_entries: 3,
                },
            ),
            arg(
                "out",
                ArgKind::Path {
                    dir: true,
                    default: "/tmp",
                },
            ),
        ];
        let wire = serde_json::json!({
            "flags": { "a": true }, "out": "/x", "ports": [1, 2], "ratio": 0.25,
        });
        let args = Args::parse(&specs, &wire).unwrap();
        assert_eq!(args.float("ratio"), 0.25);
        assert_eq!(args.path("out"), "/x");
        assert_eq!(args.list("ports").len(), 2);
        assert_eq!(args.map("flags").len(), 1);
        // What a recipe stores reads back the same.
        assert_eq!(args.to_value(), wire);
        assert_eq!(Args::parse(&specs, &args.to_value()).unwrap(), args);
        // The defaults: the number, the path, nothing in the list and table.
        let defaults = Args::parse(&specs, &serde_json::json!({})).unwrap();
        assert_eq!(defaults.float("ratio"), 0.5);
        assert_eq!(defaults.path("out"), "/tmp");
        assert!(defaults.list("ports").is_empty() && defaults.map("flags").is_empty());
        let err = Args::parse(&specs, &serde_json::json!({ "ports": [1, 22] })).unwrap_err();
        assert!(err.to_string().contains("item 2"), "{err}");
        assert!(Args::parse(&specs, &serde_json::json!({ "ratio": 2 })).is_err());
        // The same specs as fields give the same verdicts.
        for spec in &specs {
            let field = FieldSpec::from(spec);
            assert!(field.validate().is_ok());
            assert!(field.parse_json(&wire[spec.key]).is_ok(), "{}", spec.key);
        }
    }

    #[test]
    fn clamp_fields_caps_the_count_and_drops_repeated_keys() {
        let mut fields: Vec<FieldSpec> = (0..40).map(|i| text(&format!("k{}", i % 35))).collect();
        clamp_fields(&mut fields);
        assert_eq!(fields.len(), MAX_FIELDS);
        let mut twice = vec![text("a"), text("A"), text("b")];
        clamp_fields(&mut twice);
        assert_eq!(
            twice.iter().map(|f| f.key.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert!(validate_fields(&[text("a"), text("a")]).is_err());
        assert!(validate_fields(&[text("a"), text("a.b")]).is_err());
    }

    #[test]
    fn a_field_round_trips_through_serde() {
        let spec = of(FieldKind::List {
            item: Box::new(int(0, 9, 0)),
            max_items: 2,
        });
        let json = serde_json::to_string(&spec).unwrap();
        assert!(json.contains("\"kind\":\"list\""), "{json}");
        assert_eq!(serde_json::from_str::<FieldSpec>(&json).unwrap(), spec);
    }

    fn any_text() -> impl Strategy<Value = String> {
        prop_oneof![
            any::<String>(),
            "[a-z0-9_]{0,40}",
            "\\PC{0,200}",
            Just("x".repeat(5000)),
        ]
    }

    fn any_choices() -> impl Strategy<Value = Vec<FieldChoice>> {
        proptest::collection::vec(
            (any_text(), any_text()).prop_map(|(value, label)| FieldChoice { value, label }),
            0..80,
        )
    }

    fn any_format() -> impl Strategy<Value = ByteFormat> {
        (0usize..ByteFormat::ALL.len()).prop_map(|i| ByteFormat::ALL[i])
    }

    fn any_kind() -> impl Strategy<Value = FieldKind> {
        let leaf = prop_oneof![
            (any::<usize>(), any_text(), any_text())
                .prop_map(|(max, default, hint)| FieldKind::Text { max, default, hint }),
            any::<bool>().prop_map(|default| FieldKind::Bool { default }),
            (any_choices(), any_text())
                .prop_map(|(choices, default)| FieldKind::Choice { choices, default }),
            (
                any::<i64>(),
                any::<i64>(),
                any::<i64>(),
                any_text(),
                any::<i64>()
            )
                .prop_map(|(min, max, step, unit, default)| FieldKind::Int {
                    min,
                    max,
                    step,
                    unit,
                    default
                }),
            (any::<f64>(), any::<f64>(), any::<f64>(), any::<f64>()).prop_map(
                |(min, max, step, default)| FieldKind::Float {
                    min,
                    max,
                    step,
                    default
                }
            ),
            (any::<bool>(), any_text()).prop_map(|(dir, default)| FieldKind::Path { dir, default }),
            (
                any::<usize>(),
                proptest::collection::vec(any_format(), 0..10),
                any_format(),
                any_text()
            )
                .prop_map(|(max, formats, default_format, default)| FieldKind::Bytes {
                    max,
                    formats,
                    default_format,
                    default
                }),
            (any_choices(), any_text(), any::<usize>(), any_text()).prop_map(
                |(options, default_option, max, default)| FieldKind::Toggle {
                    options,
                    default_option,
                    max,
                    default
                }
            ),
        ];
        leaf.prop_recursive(3, 8, 1, |inner| {
            prop_oneof![
                (inner.clone(), any::<usize>()).prop_map(|(item, max_items)| FieldKind::List {
                    item: Box::new(item),
                    max_items
                }),
                (inner, any::<usize>()).prop_map(|(value, max_entries)| FieldKind::Map {
                    value: Box::new(value),
                    max_entries
                }),
            ]
        })
    }

    fn any_spec() -> impl Strategy<Value = FieldSpec> {
        (
            any_text(),
            any_text(),
            any_text(),
            any::<bool>(),
            any::<bool>(),
            any_kind(),
        )
            .prop_map(|(key, label, help, secret, required, kind)| FieldSpec {
                key,
                label,
                help,
                secret,
                required,
                kind,
            })
    }

    fn any_json() -> impl Strategy<Value = Value> {
        let leaf = prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::Bool),
            any::<i64>().prop_map(|n| Value::Number(n.into())),
            any::<f64>()
                .prop_map(|n| serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number)),
            any_text().prop_map(Value::String),
        ];
        leaf.prop_recursive(3, 24, 6, |inner| {
            prop_oneof![
                proptest::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
                proptest::collection::vec((any_text(), inner), 0..6)
                    .prop_map(|entries| Value::Object(entries.into_iter().collect())),
            ]
        })
    }

    /// What a value may hold at most, whatever it was read from.
    fn value_within_limits(value: &FieldValue) -> bool {
        match value {
            FieldValue::Text(s) | FieldValue::Path(s) => s.len() <= MAX_FIELD_TEXT,
            FieldValue::Choice(s) => s.len() <= MAX_ENTRY_KEY,
            FieldValue::Bool(_) | FieldValue::Int(_) => true,
            FieldValue::Float(n) => n.is_finite(),
            FieldValue::List(items) => {
                items.len() <= MAX_LIST_ITEMS
                    && items
                        .iter()
                        .all(|v| !matches!(v, FieldValue::List(_) | FieldValue::Map(_)))
                    && items.iter().all(value_within_limits)
            }
            FieldValue::Map(entries) => {
                entries.len() <= MAX_MAP_ENTRIES
                    && entries.iter().all(|(k, v)| {
                        k.len() <= MAX_ENTRY_KEY
                            && !matches!(v, FieldValue::List(_) | FieldValue::Map(_))
                            && value_within_limits(v)
                    })
            }
            FieldValue::Bytes { bytes, .. } => bytes.len() <= MAX_FIELD_TEXT,
            FieldValue::Toggle { value, .. } => value.len() <= MAX_FIELD_TEXT,
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn clamp_is_idempotent_and_within_limits(mut spec in any_spec()) {
            spec.clamp();
            prop_assert!(spec.within_limits(), "{spec:?}");
            prop_assert!(spec.validate().is_ok(), "{spec:?}");
            let once = spec.clone();
            spec.clamp();
            prop_assert_eq!(&spec, &once);
            // Its own default is a value it takes.
            let default = spec.default_value();
            prop_assert!(value_within_limits(&default));
            prop_assert_eq!(spec.parse_json(&default.to_json()), Ok(default));
        }

        #[test]
        fn clamp_fields_is_idempotent_and_within_limits(
            mut fields in proptest::collection::vec(any_spec(), 0..40),
        ) {
            clamp_fields(&mut fields);
            prop_assert!(fields.len() <= MAX_FIELDS);
            prop_assert!(validate_fields(&fields).is_ok());
            prop_assert!(fields.iter().all(FieldSpec::within_limits));
            let once = fields.clone();
            clamp_fields(&mut fields);
            prop_assert_eq!(fields, once);
        }

        #[test]
        fn parse_never_panics_on_any_spec_or_value(spec in any_spec(), raw in any_json()) {
            // Unclamped: a hostile declaration read against a hostile value.
            let _ = spec.parse_json(&raw);
            let _ = spec.default_value();
            let _ = spec.validate();
            let mut cut = spec;
            cut.clamp();
            if let Ok(value) = cut.parse_json(&raw) {
                prop_assert!(value_within_limits(&value), "{value:?}");
                // What was read is written and read back the same.
                prop_assert_eq!(cut.parse_json(&value.to_json()), Ok(value));
            }
        }

        #[test]
        fn parse_never_panics_on_toml(spec in any_spec(), text in "\\PC{0,200}") {
            if let Ok(table) = toml::from_str::<toml::Table>(&text) {
                for value in table.values() {
                    let _ = spec.parse(value);
                }
            }
            let _ = spec.parse(&toml::Value::String(text));
        }

        /// QA (PC2 review, Q9): any TOML value, nested past any depth a
        /// field takes, against any declaration.
        #[test]
        fn parse_never_panics_on_any_toml_value(spec in any_spec(), raw in any_toml()) {
            let _ = spec.parse(&raw);
            let mut cut = spec;
            cut.clamp();
            if let Ok(value) = cut.parse(&raw) {
                prop_assert!(value_within_limits(&value), "{value:?}");
            }
        }
    }

    fn any_toml() -> impl Strategy<Value = toml::Value> {
        let leaf = prop_oneof![
            any::<bool>().prop_map(toml::Value::Boolean),
            any::<i64>().prop_map(toml::Value::Integer),
            any::<f64>().prop_map(toml::Value::Float),
            any_text().prop_map(toml::Value::String),
            Just(toml::Value::Datetime(
                "1979-05-27T07:32:00Z".parse().expect("a TOML date")
            )),
        ];
        leaf.prop_recursive(4, 32, 6, |inner| {
            prop_oneof![
                proptest::collection::vec(inner.clone(), 0..6).prop_map(toml::Value::Array),
                proptest::collection::vec((any_text(), inner), 0..6)
                    .prop_map(|entries| toml::Value::Table(entries.into_iter().collect())),
            ]
        })
    }

    /// QA (PC2 review, Q7): a choice value with a control or hidden
    /// character (a bidi override, a zero-width mark) is dropped, so it
    /// never reaches the screen or `config.toml`; the default moves to the
    /// first choice that is left.
    #[test]
    fn a_hostile_choice_value_is_dropped() {
        let choice = |value: &str| FieldChoice {
            value: value.to_owned(),
            label: "L".to_owned(),
        };
        let mut kind = FieldKind::Choice {
            choices: vec![
                choice("safe\u{202E}evil"),
                choice("ok"),
                choice("zero\u{200B}width"),
                choice("esc\u{1b}[31m"),
                choice("fine"),
            ],
            default: "safe\u{202E}evil".to_owned(),
        };
        assert!(!kind.within_limits(false));
        kind.clamp(false);
        assert!(kind.within_limits(false));
        match kind {
            FieldKind::Choice { choices, default } => {
                let values: Vec<_> = choices.iter().map(|c| c.value.as_str()).collect();
                assert_eq!(values, ["ok", "fine"]);
                assert_eq!(default, "ok");
            }
            other => panic!("{other:?}"),
        }
        // Only hostile values: no choice is left, the field is text.
        let mut kind = FieldKind::Choice {
            choices: vec![choice("\u{2066}x")],
            default: String::new(),
        };
        kind.clamp(false);
        assert!(matches!(kind, FieldKind::Text { .. }));
    }
}
