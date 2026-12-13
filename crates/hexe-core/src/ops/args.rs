//! Argument specs, typed argument values and the one strict argument parser
//! every operation uses.
//!
//! An operation declares its arguments as [`ArgSpec`]s. The wire form (what a
//! recipe file stores) is a JSON object; [`Args::parse`] validates it against
//! the specs (types, choices, ranges, caps, byte formats, unknown keys) and
//! yields typed [`ArgValue`]s with every default filled in. [`parse_args`] is
//! the same validation followed by serde into an operation's own args struct.
//! The unknown-key policy is the single constant [`UNKNOWN_ARGUMENTS`].
//!
//! A value of a spec marked `secret` never appears in an error message or in
//! [`Args`]' `Debug` output.

use std::collections::BTreeMap;
use std::fmt;

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use base64::Engine;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::ArgsError;
use crate::field::{one_key_table, read_kind, FieldValue, ReadError};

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

/// The table key that marks a withheld secret (`key = { secret = "hint" }`).
pub const SECRET_PLACEHOLDER: &str = "secret";

/// What a masked secret is shown as.
pub const SECRET_MASK: &str = "••••";

/// One choice of a [`ArgKind::Choice`] or [`ArgKind::Toggle`] argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice<'a> {
    /// Value stored in the recipe (`"url_safe"`).
    pub value: &'a str,
    /// Label shown in the form (`"URL-safe"`).
    pub label: &'a str,
}

/// How the text of a [`ArgKind::Bytes`] argument is read as bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ByteFormat {
    /// Pairs of hex digits, either case; whitespace or `:` between pairs.
    Hex,
    /// RFC 4648 Base64, standard or URL-safe alphabet, padding optional.
    Base64,
    /// The text's UTF-8 bytes.
    Utf8,
    /// One byte per character; a character above U+00FF is an error.
    Latin1,
    /// UTF-8 text where `\n \r \t \0 \\ \xNN` are escapes.
    Escaped,
    /// Integers 0–255 separated by spaces and/or commas.
    Decimal,
    /// Groups of exactly eight `0`/`1`, optional whitespace between groups.
    Binary,
}

impl ByteFormat {
    /// Every format.
    pub const ALL: [ByteFormat; 7] = [
        Self::Hex,
        Self::Base64,
        Self::Utf8,
        Self::Latin1,
        Self::Escaped,
        Self::Decimal,
        Self::Binary,
    ];

    /// The name used as the table key in a recipe (`{ hex = "…" }`).
    pub const fn name(self) -> &'static str {
        match self {
            Self::Hex => "hex",
            Self::Base64 => "base64",
            Self::Utf8 => "utf8",
            Self::Latin1 => "latin1",
            Self::Escaped => "escaped",
            Self::Decimal => "decimal",
            Self::Binary => "binary",
        }
    }

    /// The format with this [`name`](Self::name).
    pub fn from_name(name: &str) -> Option<ByteFormat> {
        Self::ALL.into_iter().find(|f| f.name() == name)
    }

    /// Reads `source` as bytes. The error names what is wrong and the
    /// character index, never the text itself.
    pub fn decode(self, source: &str) -> Result<Vec<u8>, String> {
        match self {
            Self::Utf8 => Ok(source.as_bytes().to_vec()),
            Self::Latin1 => source
                .chars()
                .enumerate()
                .map(|(i, c)| {
                    u8::try_from(u32::from(c))
                        .map_err(|_| format!("latin1: character above U+00FF at {i}"))
                })
                .collect(),
            Self::Hex => decode_hex(source),
            Self::Base64 => decode_base64(source),
            Self::Escaped => decode_escaped(source),
            Self::Decimal => decode_decimal(source),
            Self::Binary => decode_binary(source),
        }
    }

    /// Writes `bytes` as source text in this format, so that
    /// [`decode`](Self::decode) gives them back exactly (the form's format
    /// switch keeps the bytes and rewrites the text). Refused for `utf8`
    /// when the bytes are not UTF-8; every other format can write any
    /// bytes. The error never carries the bytes.
    pub fn encode(self, bytes: &[u8]) -> Result<String, String> {
        use std::fmt::Write as _;
        let joined =
            |f: &dyn Fn(u8) -> String| bytes.iter().map(|b| f(*b)).collect::<Vec<_>>().join(" ");
        match self {
            Self::Utf8 => std::str::from_utf8(bytes)
                .map(str::to_owned)
                .map_err(|_| "these bytes are not valid UTF-8".to_owned()),
            Self::Latin1 => Ok(bytes.iter().map(|b| char::from(*b)).collect()),
            Self::Hex => Ok(joined(&|b| format!("{b:02x}"))),
            Self::Decimal => Ok(joined(&|b| b.to_string())),
            Self::Binary => Ok(joined(&|b| format!("{b:08b}"))),
            Self::Base64 => Ok(STANDARD.encode(bytes)),
            Self::Escaped => {
                let mut out = String::with_capacity(bytes.len());
                for chunk in bytes.utf8_chunks() {
                    for c in chunk.valid().chars() {
                        match c {
                            '\\' => out.push_str("\\\\"),
                            '\n' => out.push_str("\\n"),
                            '\r' => out.push_str("\\r"),
                            '\t' => out.push_str("\\t"),
                            '\0' => out.push_str("\\0"),
                            c if c.is_control() => {
                                let mut buf = [0u8; 4];
                                for b in c.encode_utf8(&mut buf).bytes() {
                                    let _ = write!(out, "\\x{b:02x}");
                                }
                            }
                            c => out.push(c),
                        }
                    }
                    for b in chunk.invalid() {
                        let _ = write!(out, "\\x{b:02x}");
                    }
                }
                Ok(out)
            }
        }
    }
}

/// `len` bytes from the operating system's random generator, for the
/// argument form's `random` button ([`ArgSpec::random_len`]): called once,
/// at edit time, by the user's action; the bytes are then an ordinary
/// argument value. No operation and no run ever calls this (design §2,
/// determinism). `None` if the generator fails or `len` is over 4 KiB.
pub fn random_fill(len: usize) -> Option<Vec<u8>> {
    use ring::rand::{SecureRandom, SystemRandom};
    if len > 4096 {
        return None;
    }
    let mut out = vec![0u8; len];
    SystemRandom::new().fill(&mut out).ok()?;
    Some(out)
}

fn hex_val(c: char) -> Option<u8> {
    c.to_digit(16).and_then(|d| u8::try_from(d).ok())
}

fn decode_hex(source: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(source.len() / 2);
    let mut high: Option<u8> = None;
    for (i, c) in source.chars().enumerate() {
        if c.is_whitespace() || c == ':' {
            if high.is_some() {
                return Err(format!("hex: half a byte before the separator at {i}"));
            }
            continue;
        }
        let v = hex_val(c).ok_or_else(|| format!("hex: not a hex digit at {i}"))?;
        match high.take() {
            Some(h) => out.push(h << 4 | v),
            None => high = Some(v),
        }
    }
    if high.is_some() {
        return Err("hex: odd number of digits".to_owned());
    }
    Ok(out)
}

fn decode_base64(source: &str) -> Result<Vec<u8>, String> {
    let text = source.trim().trim_end_matches('=');
    let engine = if text.contains(['-', '_']) {
        &URL_SAFE_NO_PAD
    } else {
        &STANDARD_NO_PAD
    };
    engine
        .decode(text)
        .map_err(|_| "base64: not valid Base64".to_owned())
}

fn decode_escaped(source: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(source.len());
    let mut chars = source.chars().enumerate();
    while let Some((i, c)) = chars.next() {
        if c != '\\' {
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            continue;
        }
        let bad = || format!("escaped: unknown escape at {i}");
        match chars.next().map(|(_, e)| e) {
            Some('n') => out.push(b'\n'),
            Some('r') => out.push(b'\r'),
            Some('t') => out.push(b'\t'),
            Some('0') => out.push(0),
            Some('\\') => out.push(b'\\'),
            Some('x') => {
                let h = chars.next().and_then(|(_, c)| hex_val(c)).ok_or_else(bad)?;
                let l = chars.next().and_then(|(_, c)| hex_val(c)).ok_or_else(bad)?;
                out.push(h << 4 | l);
            }
            _ => return Err(bad()),
        }
    }
    Ok(out)
}

fn decode_decimal(source: &str) -> Result<Vec<u8>, String> {
    source
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .enumerate()
        .map(|(n, t)| {
            if !t.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!("decimal: value {} is not a number", n + 1));
            }
            t.parse::<u8>()
                .map_err(|_| format!("decimal: value {} is over 255", n + 1))
        })
        .collect()
}

fn decode_binary(source: &str) -> Result<Vec<u8>, String> {
    source
        .split_whitespace()
        .enumerate()
        .map(|(n, group)| {
            if group.len() != 8 || !group.bytes().all(|b| b == b'0' || b == b'1') {
                return Err(format!("binary: group {} is not eight 0/1 digits", n + 1));
            }
            u8::from_str_radix(group, 2)
                .map_err(|_| format!("binary: group {} is not eight 0/1 digits", n + 1))
        })
        .collect()
}

/// A finite `f64` (a bound, a default or a value of [`ArgKind::Float`]).
/// Compared by its bits, so the types that hold one keep `Eq`; anything not
/// finite is 0 and `-0.0` is `0.0`.
#[derive(Clone, Copy, Default)]
pub struct Real(f64);

impl Real {
    /// `n`, or 0 when it is not finite.
    pub fn new(n: f64) -> Self {
        if n.is_finite() && n != 0.0 {
            Self(n)
        } else {
            Self(0.0)
        }
    }

    /// The number.
    pub const fn get(self) -> f64 {
        self.0
    }
}

impl PartialEq for Real {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for Real {}

impl fmt::Debug for Real {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl fmt::Display for Real {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// The type of an argument, with its default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgKind<'a> {
    /// A string of at most `max` bytes.
    Text {
        /// Size cap in bytes.
        max: usize,
        /// Default value.
        default: &'a str,
    },
    /// A checkbox.
    Bool {
        /// Default value.
        default: bool,
    },
    /// One of a fixed set of strings.
    Choice {
        /// The choices, in form order.
        choices: &'a [Choice<'a>],
        /// Default choice value.
        default: &'a str,
    },
    /// A whole number in `min..=max`.
    Int {
        /// Smallest value accepted.
        min: i64,
        /// Largest value accepted.
        max: i64,
        /// Default value.
        default: i64,
    },
    /// A byte value written as text in one of `formats` (one format = a
    /// plain byte array).
    Bytes {
        /// Cap on the decoded value, in bytes.
        max: usize,
        /// The formats offered, in form order.
        formats: &'a [ByteFormat],
        /// The format a plain string is read in.
        default_format: ByteFormat,
        /// Default text, in `default_format`.
        default: &'a str,
    },
    /// A text value plus a selector that is not a byte format (a search
    /// that is simple / extended / regex).
    Toggle {
        /// The selector's options, in form order.
        options: &'a [Choice<'a>],
        /// The option a plain string is read with.
        default_option: &'a str,
        /// Size cap of the text, in bytes.
        max: usize,
        /// Default text.
        default: &'a str,
    },
    /// A number in `min..=max` (PC2). No built-in operation declares one.
    Float {
        /// Smallest value accepted.
        min: Real,
        /// Largest value accepted.
        max: Real,
        /// Default value.
        default: Real,
    },
    /// A file-system path, as text (PC2). Nothing here touches the disk.
    Path {
        /// The path names a folder, not a file.
        dir: bool,
        /// Default path (may be empty).
        default: &'a str,
    },
    /// A list of plain values, empty by default (PC2).
    List {
        /// What one item is: text, a whole number, a choice or a path.
        item: &'a ArgKind<'a>,
        /// Most items.
        max_items: usize,
    },
    /// A table from text keys to plain values, empty by default (PC2).
    Map {
        /// What one value is: text, a whole number or a checkbox.
        value: &'a ArgKind<'a>,
        /// Most entries.
        max_entries: usize,
    },
}

/// One argument of an operation: what the generic argument form renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArgSpec<'a> {
    /// Key in the recipe step (snake_case).
    pub key: &'a str,
    /// Form label.
    pub label: &'a str,
    /// One line of help for the field (may be empty).
    pub help: &'a str,
    /// A key or passphrase: masked in summaries, `Debug` output and Apprentice
    /// cards, never in an error or a log line. Share strings and exports do
    /// **not** strip it yet (TX-T2 wires [`Args::to_shared_value`] in); until
    /// then no built-in may declare one, which a test enforces.
    pub secret: bool,
    /// Has no usable default (a key, an IV, a salt): a step without it loads
    /// and says `fill in <key>`, and does not build until it is given. The
    /// `default` of its kind is ignored.
    pub required: bool,
    /// A byte argument (salt, IV, nonce, seed) the form offers to fill with
    /// this many bytes from the OS random generator, once, at edit time; the
    /// value is then an ordinary argument saved with the recipe. Runs never
    /// draw randomness themselves (design §2, determinism). `None`: no
    /// `random` button. Only meaningful on [`ArgKind::Bytes`].
    pub random_len: Option<usize>,
    /// Type and default.
    pub kind: ArgKind<'a>,
}

/// A validated argument value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgValue {
    /// [`ArgKind::Text`].
    Text(String),
    /// [`ArgKind::Bool`].
    Bool(bool),
    /// [`ArgKind::Choice`]: the chosen value.
    Choice(String),
    /// [`ArgKind::Int`].
    Int(i64),
    /// [`ArgKind::Bytes`].
    Bytes {
        /// The format `source` is written in.
        format: ByteFormat,
        /// The text as written; what a recipe writer emits.
        source: String,
        /// `source` decoded.
        bytes: Vec<u8>,
    },
    /// [`ArgKind::Toggle`].
    Toggle {
        /// The chosen option value.
        option: String,
        /// The text.
        value: String,
    },
    /// [`ArgKind::Float`].
    Float(Real),
    /// [`ArgKind::Path`].
    Path(String),
    /// [`ArgKind::List`]: the items, in order.
    List(Vec<ArgValue>),
    /// [`ArgKind::Map`]: the entries, in order.
    Map(Vec<(String, ArgValue)>),
    /// A withheld secret: the recipe loads, the operation does not build
    /// until it is filled in ([`ArgsError::Missing`]).
    Placeholder {
        /// What to fill in, for the form.
        hint: String,
    },
}

impl From<FieldValue> for ArgValue {
    fn from(value: FieldValue) -> Self {
        match value {
            FieldValue::Text(s) => ArgValue::Text(s),
            FieldValue::Bool(b) => ArgValue::Bool(b),
            FieldValue::Choice(s) => ArgValue::Choice(s),
            FieldValue::Int(n) => ArgValue::Int(n),
            FieldValue::Float(n) => ArgValue::Float(Real::new(n)),
            FieldValue::Path(s) => ArgValue::Path(s),
            FieldValue::List(items) => ArgValue::List(items.into_iter().map(Into::into).collect()),
            FieldValue::Map(entries) => {
                ArgValue::Map(entries.into_iter().map(|(k, v)| (k, v.into())).collect())
            }
            FieldValue::Bytes {
                format,
                source,
                bytes,
            } => ArgValue::Bytes {
                format,
                source,
                bytes,
            },
            FieldValue::Toggle { option, value } => ArgValue::Toggle { option, value },
        }
    }
}

impl ArgSpec<'_> {
    /// The default as a JSON value (the shorthand form for bytes and toggles).
    pub fn default_value(&self) -> Value {
        match self.kind {
            ArgKind::Text { default, .. }
            | ArgKind::Choice { default, .. }
            | ArgKind::Bytes { default, .. }
            | ArgKind::Toggle { default, .. } => Value::String(default.to_owned()),
            ArgKind::Bool { default } => Value::Bool(default),
            ArgKind::Int { default, .. } => Value::Number(default.into()),
            ArgKind::Float { default, .. } => {
                serde_json::Number::from_f64(default.get()).map_or(Value::Null, Value::Number)
            }
            ArgKind::Path { default, .. } => Value::String(default.to_owned()),
            ArgKind::List { .. } => Value::Array(Vec::new()),
            ArgKind::Map { .. } => Value::Object(Map::new()),
        }
    }

    fn invalid(&self, reason: String) -> ArgsError {
        ArgsError::Invalid {
            key: self.key.to_owned(),
            reason,
        }
    }

    fn too_long(&self, max: usize) -> ArgsError {
        ArgsError::TooLong {
            key: self.key.to_owned(),
            max,
        }
    }

    /// Reads one wire value against this spec. The flag says whether the
    /// value was in the shorthand form (a plain string in the default format
    /// or option), which is what the writer emits again.
    fn read(&self, value: &Value) -> Result<(ArgValue, bool), ArgsError> {
        if self.secret {
            if let Some((SECRET_PLACEHOLDER, hint)) = one_key_table(value) {
                return Ok((
                    ArgValue::Placeholder {
                        hint: hint.to_owned(),
                    },
                    false,
                ));
            }
        }
        // The one validator, shared with FieldSpec::parse (crate::field).
        match read_kind(self.kind, value) {
            Ok((value, shorthand)) => Ok((value.into(), shorthand)),
            Err(ReadError::TooLong(max)) => Err(self.too_long(max)),
            Err(ReadError::Invalid(reason)) => Err(self.invalid(reason)),
        }
    }
}

/// One validated argument with what the writer and the views need.
#[derive(Clone, PartialEq, Eq)]
struct Entry {
    value: ArgValue,
    secret: bool,
    shorthand: bool,
    /// A required argument that was not given: not written back.
    absent: bool,
}

/// An operation's arguments, validated against its specs: every key known,
/// typed and capped, every default filled in.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Args {
    entries: BTreeMap<String, Entry>,
    /// The first argument, in the operation's own order, still to be filled in.
    missing: Option<String>,
}

impl fmt::Debug for Args {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut map = f.debug_map();
        for (key, entry) in &self.entries {
            if entry.secret {
                map.entry(key, &"<secret>");
            } else {
                map.entry(key, &entry.value);
            }
        }
        map.finish()
    }
}

impl Args {
    /// Validates the wire form `raw` (a JSON object) against `specs`.
    /// Unknown keys follow [`UNKNOWN_ARGUMENTS`]; missing ones take their
    /// defaults. A secret may be a placeholder (see
    /// [`missing_secret`](Self::missing_secret)).
    pub fn parse(specs: &[ArgSpec<'_>], raw: &Value) -> Result<Args, ArgsError> {
        let Value::Object(map) = raw else {
            return Err(ArgsError::NotAnObject);
        };
        let mut entries = BTreeMap::new();
        for (key, value) in map {
            match specs.iter().find(|s| s.key == key) {
                Some(spec) => {
                    let (value, shorthand) = spec.read(value)?;
                    entries.insert(
                        key.clone(),
                        Entry {
                            value,
                            secret: spec.secret,
                            shorthand,
                            absent: false,
                        },
                    );
                }
                None => match UNKNOWN_ARGUMENTS {
                    UnknownArguments::Refuse => {
                        return Err(ArgsError::UnknownArgument { key: key.clone() })
                    }
                    UnknownArguments::Ignore => {}
                },
            }
        }
        for spec in specs {
            if !entries.contains_key(spec.key) {
                // A required argument has no default: it is missing until
                // it is given.
                let (value, shorthand) = if spec.required {
                    (
                        ArgValue::Placeholder {
                            hint: spec.label.to_owned(),
                        },
                        false,
                    )
                } else {
                    spec.read(&spec.default_value())?
                };
                entries.insert(
                    spec.key.to_owned(),
                    Entry {
                        value,
                        secret: spec.secret,
                        shorthand,
                        absent: spec.required,
                    },
                );
            }
        }
        let missing = specs
            .iter()
            .find(|s| {
                entries
                    .get(s.key)
                    .is_some_and(|e| matches!(e.value, ArgValue::Placeholder { .. }))
            })
            .map(|s| s.key.to_owned());
        Ok(Args { entries, missing })
    }

    /// The value of `key`.
    pub fn get(&self, key: &str) -> Option<&ArgValue> {
        self.entries.get(key).map(|e| &e.value)
    }

    /// A text argument (empty when `key` is not one).
    pub fn text(&self, key: &str) -> &str {
        match self.get(key) {
            Some(ArgValue::Text(s)) => s,
            _ => "",
        }
    }

    /// A whole-number argument (0 when `key` is not one).
    pub fn int(&self, key: &str) -> i64 {
        match self.get(key) {
            Some(ArgValue::Int(n)) => *n,
            _ => 0,
        }
    }

    /// A checkbox argument (false when `key` is not one).
    pub fn flag(&self, key: &str) -> bool {
        matches!(self.get(key), Some(ArgValue::Bool(true)))
    }

    /// A choice argument's value (empty when `key` is not one).
    pub fn choice(&self, key: &str) -> &str {
        match self.get(key) {
            Some(ArgValue::Choice(s)) => s,
            _ => "",
        }
    }

    /// A byte argument, decoded (empty when `key` is not one).
    pub fn bytes(&self, key: &str) -> &[u8] {
        match self.get(key) {
            Some(ArgValue::Bytes { bytes, .. }) => bytes,
            _ => &[],
        }
    }

    /// A toggle argument as (option, text) (empty when `key` is not one).
    pub fn toggle(&self, key: &str) -> (&str, &str) {
        match self.get(key) {
            Some(ArgValue::Toggle { option, value }) => (option, value),
            _ => ("", ""),
        }
    }

    /// A number argument (0 when `key` is not one).
    pub fn float(&self, key: &str) -> f64 {
        match self.get(key) {
            Some(ArgValue::Float(n)) => n.get(),
            _ => 0.0,
        }
    }

    /// A path argument (empty when `key` is not one).
    pub fn path(&self, key: &str) -> &str {
        match self.get(key) {
            Some(ArgValue::Path(s)) => s,
            _ => "",
        }
    }

    /// A list argument's items (empty when `key` is not one).
    pub fn list(&self, key: &str) -> &[ArgValue] {
        match self.get(key) {
            Some(ArgValue::List(items)) => items,
            _ => &[],
        }
    }

    /// A table argument's entries (empty when `key` is not one).
    pub fn map(&self, key: &str) -> &[(String, ArgValue)] {
        match self.get(key) {
            Some(ArgValue::Map(entries)) => entries,
            _ => &[],
        }
    }

    /// The first argument still to be filled in, if any (a required argument
    /// that was not given, or a withheld secret): an operation must not be
    /// built while there is one.
    pub fn missing(&self) -> Option<&str> {
        self.missing.as_deref()
    }

    /// Whether any argument is a secret.
    pub fn has_secret(&self) -> bool {
        self.entries.values().any(|e| e.secret)
    }

    /// The wire form a recipe stores: bytes and toggles written in the
    /// shorthand form exactly when they were read from it, the source text
    /// of a byte value kept as written.
    pub fn to_value(&self) -> Value {
        Value::Object(self.wire(|entry| wire_value(&entry.value, entry.shorthand)))
    }

    /// [`to_value`](Self::to_value) with every secret replaced by a
    /// placeholder carrying `hint` (what a share string or an export holds).
    pub fn to_shared_value(&self, hint: &str) -> Value {
        Value::Object(self.wire(|entry| {
            if entry.secret {
                placeholder(hint)
            } else {
                wire_value(&entry.value, entry.shorthand)
            }
        }))
    }

    fn wire(&self, f: impl Fn(&Entry) -> Value) -> Map<String, Value> {
        self.entries
            .iter()
            .filter(|(_, e)| !e.absent)
            .map(|(k, e)| (k.clone(), f(e)))
            .collect()
    }
}

fn placeholder(hint: &str) -> Value {
    let mut map = Map::new();
    map.insert(
        SECRET_PLACEHOLDER.to_owned(),
        Value::String(hint.to_owned()),
    );
    Value::Object(map)
}

fn wire_value(value: &ArgValue, shorthand: bool) -> Value {
    let table = |key: &str, text: &str| {
        let mut map = Map::new();
        map.insert(key.to_owned(), Value::String(text.to_owned()));
        Value::Object(map)
    };
    match value {
        ArgValue::Text(s) | ArgValue::Choice(s) => Value::String(s.clone()),
        ArgValue::Bool(b) => Value::Bool(*b),
        ArgValue::Int(n) => Value::Number((*n).into()),
        ArgValue::Bytes { format, source, .. } => {
            if shorthand {
                Value::String(source.clone())
            } else {
                table(format.name(), source)
            }
        }
        ArgValue::Toggle { option, value } => {
            if shorthand {
                Value::String(value.clone())
            } else {
                table(option, value)
            }
        }
        ArgValue::Float(n) => {
            serde_json::Number::from_f64(n.get()).map_or(Value::Null, Value::Number)
        }
        ArgValue::Path(s) => Value::String(s.clone()),
        ArgValue::List(items) => Value::Array(items.iter().map(|v| wire_value(v, true)).collect()),
        ArgValue::Map(entries) => Value::Object(
            entries
                .iter()
                .map(|(k, v)| (k.clone(), wire_value(v, true)))
                .collect(),
        ),
        ArgValue::Placeholder { hint } => placeholder(hint),
    }
}

/// Parses an operation's JSON arguments strictly against `specs` and
/// deserialises them into its args struct (`T` fills missing keys with its
/// defaults, which tests check equal the specs' defaults). A secret that is
/// still a placeholder is refused ([`ArgsError::Missing`]).
pub fn parse_args<T: DeserializeOwned>(
    specs: &[ArgSpec<'_>],
    args: &Value,
) -> Result<T, ArgsError> {
    let Value::Object(map) = args else {
        return Err(ArgsError::NotAnObject);
    };
    let mut kept = Map::new();
    for (key, value) in map {
        match specs.iter().find(|s| s.key == key) {
            Some(spec) => {
                if let (ArgValue::Placeholder { .. }, _) = spec.read(value)? {
                    return Err(ArgsError::Missing { key: key.clone() });
                }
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
    if let Some(spec) = specs
        .iter()
        .find(|s| s.required && !kept.contains_key(s.key))
    {
        return Err(ArgsError::Missing {
            key: spec.key.to_owned(),
        });
    }
    // serde's message can quote the offending value (a secret, possibly):
    // it is never passed on.
    serde_json::from_value(Value::Object(kept)).map_err(|_| ArgsError::Invalid {
        key: String::new(),
        reason: "the arguments do not fit the operation".to_owned(),
    })
}

/// The args struct of an operation without arguments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub(crate) struct NoArgs {}
