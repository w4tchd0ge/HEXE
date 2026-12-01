//! Cauldron operation engine: byte → byte operations with typed, validated
//! arguments, and the registry that maps an operation id to its constructor.
//!
//! An [`Operation`] is built from JSON arguments by its [`OpSpec::build`];
//! building does all argument validation (regex compile, group references,
//! caps), so a built operation only ever fails on its *input*. Adding an
//! operation is one module (an args struct, a `SPEC`, an `impl Operation`)
//! plus one [`REGISTRY`] line.
//!
//! Codec and hash operations are thin adapters over the Transmuter's
//! [`Transform`](crate::transmuter::Transform) (see `adapter`); only Find &
//! replace, the JSON reformatter and the case mappings are new code here.
//! Recipes (ordered lists of operations) live in [`crate::recipe`].

mod adapter;
mod args;
mod base32_decode;
mod base32_encode;
mod base64_decode;
mod base64_encode;
mod case;
mod decompress;
mod find_replace;
mod hash;
mod hex_decode;
mod hex_encode;
mod html_decode;
mod html_encode;
mod json_beautify;
mod json_fmt;
mod json_minify;
mod lower_case;
mod unicode;
mod upper_case;
mod url_decode;
mod url_encode;

#[cfg(test)]
mod tests;

use std::fmt;

use serde_json::Value;
use thiserror::Error;

use crate::transmuter::DecodeError;

use args::NoArgs;
pub use args::{parse_args, ArgKind, ArgSpec, Choice, UnknownArguments, UNKNOWN_ARGUMENTS};
pub use find_replace::{
    build_find_replace, FindReplace, FIND_IS_EMPTY, MAX_PATTERN, MAX_TEXT as MAX_FIND_REPLACE_TEXT,
};
pub use json_fmt::{JsonError, MAX_JSON_DEPTH};

/// Upper bound on any operation's output (and so on every intermediate
/// output of a recipe run).
pub const MAX_OUTPUT: usize = 64 * 1024 * 1024;

/// One bytes → bytes operation with its arguments already validated.
pub trait Operation: Send + Sync + fmt::Debug {
    /// Registry id, e.g. `"base64-decode"`.
    fn id(&self) -> &'static str;

    /// Applies the operation, refusing to produce more than `limit` bytes
    /// ([`OpError::OutputTooLarge`]). Operations that can grow their input
    /// check the limit while building the output, never allocating far past
    /// it. Never panics on any input.
    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError>;

    /// Applies the operation with the global cap [`MAX_OUTPUT`].
    fn apply(&self, input: &[u8]) -> Result<Vec<u8>, OpError> {
        self.apply_within(input, MAX_OUTPUT)
    }

    /// A non-fatal note about the arguments (e.g. `Find is empty`): the
    /// operation still runs (as a pass-through) and the UI marks it `!`.
    fn warning(&self) -> Option<&'static str> {
        None
    }

    /// The Transmuter [`Transform`](crate::transmuter::Transform) this
    /// operation is, when it is a thin adapter over one (codecs, hashes,
    /// decompressors); `None` for operations only Cauldron has (Find &
    /// replace, JSON, case).
    fn transform(&self) -> Option<crate::transmuter::Transform> {
        None
    }
}

/// The Transmuter transform operation `id` with `args` is (built and
/// validated through the registry), or `None` when `id` is unknown, the
/// arguments do not build, or the operation is not a Transmuter codec.
pub fn transmuter_transform(id: &str, args: &Value) -> Option<crate::transmuter::Transform> {
    (lookup(id)?.build)(args).ok()?.transform()
}

/// [`transmuter_transform`] with the arguments written as `key` / `value`
/// text (a recipe card shows them so): each value is typed by the
/// operation's own [`ArgSpec`] (text and choices stay strings, a bool is
/// parsed); a key the operation does not have is kept as text, so the
/// build refuses it.
pub fn transmuter_transform_text<'a>(
    id: &str,
    args: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Option<crate::transmuter::Transform> {
    let spec = lookup(id)?;
    let map = args
        .into_iter()
        .map(|(key, value)| {
            let kind = spec.args.iter().find(|a| a.key == key).map(|a| a.kind);
            let v = match (kind, value) {
                (Some(ArgKind::Bool { .. }), "true") => Value::Bool(true),
                (Some(ArgKind::Bool { .. }), "false") => Value::Bool(false),
                _ => Value::String(value.to_owned()),
            };
            (key.to_owned(), v)
        })
        .collect();
    transmuter_transform(id, &Value::Object(map))
}

/// Why a built operation failed on its input.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum OpError {
    /// A Transmuter decoder rejected the input.
    #[error(transparent)]
    Decode(#[from] DecodeError),
    /// The output would exceed `limit` bytes.
    #[error("output exceeds {}", format_size(*limit))]
    OutputTooLarge {
        /// The limit that was hit.
        limit: usize,
    },
    /// The JSON reformatter rejected the input.
    #[error(transparent)]
    Json(#[from] JsonError),
}

/// Why an operation's arguments were refused at build time.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ArgsError {
    /// `args` was not a JSON object.
    #[error("arguments must be a JSON object")]
    NotAnObject,
    /// A key the operation does not have (see [`UNKNOWN_ARGUMENTS`]).
    #[error("unknown argument \"{key}\"")]
    UnknownArgument {
        /// The unknown key.
        key: String,
    },
    /// A value of the wrong type, or not one of the allowed choices.
    #[error("{key}: {reason}")]
    Invalid {
        /// The argument.
        key: String,
        /// What was expected.
        reason: String,
    },
    /// A text argument over its size cap.
    #[error("{key}: over {}", format_size(*max))]
    TooLong {
        /// The argument.
        key: String,
        /// The cap in bytes.
        max: usize,
    },
    /// The Find pattern does not compile.
    #[error("regex: {0}")]
    Regex(String),
    /// The replacement names a group number the pattern does not have.
    #[error("{reference}: the pattern has {groups} group{}", if *groups == 1 { "" } else { "s" })]
    MissingGroup {
        /// The reference as written (`$3`, `${3}`).
        reference: String,
        /// Capture groups in the pattern (group 0 not counted).
        groups: usize,
    },
    /// The replacement names a group the pattern does not have.
    #[error("${{{name}}}: the pattern has no group named \"{name}\"")]
    MissingName {
        /// The group name.
        name: String,
    },
    /// The replacement template is malformed (bad escape, unclosed `${`).
    #[error("replace: {0}")]
    Replace(String),
}

impl ArgsError {
    /// The argument this error belongs to, for showing it under the field.
    pub fn key(&self) -> Option<&str> {
        match self {
            Self::NotAnObject => None,
            Self::UnknownArgument { key }
            | Self::Invalid { key, .. }
            | Self::TooLong { key, .. } => Some(key),
            Self::Regex(_) => Some("find"),
            Self::MissingGroup { .. } | Self::MissingName { .. } | Self::Replace(_) => {
                Some("replace")
            }
        }
    }
}

/// The catalog group an operation is listed under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum OpGroup {
    /// Find & replace, case mapping.
    Text,
    /// Base64, URL, hex, HTML entities.
    Encoding,
    /// JSON beautify / minify.
    Formats,
    /// Gzip / deflate decompression.
    Compression,
    /// Digests.
    Hashing,
}

impl OpGroup {
    /// Every group, in catalog order.
    pub const ALL: [OpGroup; 5] = [
        Self::Text,
        Self::Encoding,
        Self::Formats,
        Self::Compression,
        Self::Hashing,
    ];

    /// Heading shown in the catalog.
    pub fn title(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Encoding => "Encoding",
            Self::Formats => "Formats",
            Self::Compression => "Compression",
            Self::Hashing => "Hashing",
        }
    }
}

/// Constructor from JSON arguments; validates them completely.
pub type BuildFn = fn(&Value) -> Result<Box<dyn Operation>, ArgsError>;

/// A registry entry: metadata plus a constructor from JSON arguments.
#[derive(Clone, Copy)]
pub struct OpSpec {
    /// Kebab-case id used in recipe files.
    pub id: &'static str,
    /// Title shown in the UI.
    pub title: &'static str,
    /// Catalog group.
    pub group: OpGroup,
    /// Extra search words for the catalog filter.
    pub keywords: &'static [&'static str],
    /// The arguments, in form order; drives the generic argument form.
    pub args: &'static [ArgSpec],
    /// Builds the operation from its arguments.
    pub build: BuildFn,
    /// Operation-specific summary for a collapsed recipe row; `None` uses
    /// the generic one (see [`OpSpec::summarize`]).
    pub summary: Option<fn(&Value) -> String>,
}

impl fmt::Debug for OpSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpSpec")
            .field("id", &self.id)
            .field("title", &self.title)
            .field("group", &self.group)
            .finish_non_exhaustive()
    }
}

impl OpSpec {
    /// The arguments with every default filled in, as a JSON object.
    pub fn default_args(&self) -> Value {
        Value::Object(
            self.args
                .iter()
                .map(|a| (a.key.to_owned(), a.default_value()))
                .collect(),
        )
    }

    /// Short text for a collapsed recipe row: the operation's own summary,
    /// or the labels of arguments that differ from their defaults
    /// (`URL-safe · no Padding`). Empty when everything is default.
    pub fn summarize(&self, args: &Value) -> String {
        if let Some(f) = self.summary {
            return f(args);
        }
        let mut parts = Vec::new();
        for spec in self.args {
            let Some(v) = args.get(spec.key) else {
                continue;
            };
            if *v == spec.default_value() {
                continue;
            }
            match (&spec.kind, v) {
                (ArgKind::Bool { .. }, Value::Bool(true)) => parts.push(spec.label.to_owned()),
                (ArgKind::Bool { .. }, Value::Bool(false)) => {
                    parts.push(format!("no {}", spec.label));
                }
                (ArgKind::Choice { choices, .. }, Value::String(s)) => {
                    if let Some(c) = choices.iter().find(|c| c.value == s) {
                        parts.push(c.label.to_owned());
                    }
                }
                (ArgKind::Text { .. }, Value::String(s)) => {
                    parts.push(format!("{} {s}", spec.label));
                }
                _ => {}
            }
        }
        parts.join(" · ")
    }
}

/// Every operation, in catalog order (grouped as [`OpGroup::ALL`]).
pub static REGISTRY: &[OpSpec] = &[
    find_replace::SPEC,
    upper_case::SPEC,
    lower_case::SPEC,
    base64_encode::SPEC,
    base64_decode::SPEC,
    base32_encode::SPEC,
    base32_decode::SPEC,
    url_encode::SPEC,
    url_decode::SPEC,
    hex_encode::SPEC,
    hex_decode::SPEC,
    html_encode::SPEC,
    html_decode::SPEC,
    unicode::ESCAPE,
    unicode::UNESCAPE,
    json_beautify::SPEC,
    json_minify::SPEC,
    decompress::GZIP,
    decompress::DEFLATE,
    hash::MD5,
    hash::SHA1,
    hash::SHA256,
    hash::SHA512,
];

/// Looks an operation up by its id.
pub fn lookup(id: &str) -> Option<&'static OpSpec> {
    REGISTRY.iter().find(|s| s.id == id)
}

/// `64 MiB`, `16 KiB`, `1000 bytes`: a size for error messages.
pub fn format_size(n: usize) -> String {
    const KIB: usize = 1024;
    const MIB: usize = 1024 * 1024;
    if n >= MIB && n.is_multiple_of(MIB) {
        format!("{} MiB", n / MIB)
    } else if n >= KIB && n.is_multiple_of(KIB) {
        format!("{} KiB", n / KIB)
    } else if n == 1 {
        "1 byte".to_owned()
    } else {
        format!("{n} bytes")
    }
}

/// An output buffer that refuses to grow past a limit.
#[derive(Debug)]
pub(crate) struct Capped {
    buf: Vec<u8>,
    limit: usize,
}

impl Capped {
    /// An empty buffer for at most `limit` bytes, reserving `hint` (capped).
    pub(crate) fn new(limit: usize, hint: usize) -> Self {
        Self {
            buf: Vec::with_capacity(hint.min(limit)),
            limit,
        }
    }

    /// Appends `bytes`, or fails without appending if that would pass the
    /// limit.
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<(), OpError> {
        if bytes.len() > self.limit.saturating_sub(self.buf.len()) {
            return Err(OpError::OutputTooLarge { limit: self.limit });
        }
        self.buf.extend_from_slice(bytes);
        Ok(())
    }

    /// Appends one byte (see [`push`](Self::push)).
    pub(crate) fn push_byte(&mut self, b: u8) -> Result<(), OpError> {
        self.push(&[b])
    }

    /// The finished output.
    pub(crate) fn into_inner(self) -> Vec<u8> {
        self.buf
    }
}

/// Fails with [`OpError::OutputTooLarge`] when `out` is over `limit`.
pub(crate) fn check_len(out: Vec<u8>, limit: usize) -> Result<Vec<u8>, OpError> {
    if out.len() > limit {
        Err(OpError::OutputTooLarge { limit })
    } else {
        Ok(out)
    }
}
