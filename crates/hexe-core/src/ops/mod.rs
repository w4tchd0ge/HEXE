//! The operation engine: byte → byte operations with typed, validated
//! arguments, and the registry that maps an operation id to its definition
//! (docs/design/transmutations-engine.md §2–§3).
//!
//! A registry entry is an [`OpDef`]: metadata ([`OpMeta`]) plus a constructor
//! that validates the arguments completely, so a built [`Operation`] only
//! ever fails on its *input*. Built-in operations are static [`OpSpec`]s
//! (which implement [`OpDef`]); the [`OpRegistry`] also takes definitions
//! from elsewhere (plugins, later).
//!
//! # Adding an operation
//!
//! One module in the directory of its group (`ops/<group>/<name>.rs`: an args
//! struct, a `SPEC`, an `impl Operation`) plus one line in that group's
//! `CATALOG` (`ops/<group>/mod.rs`). Nothing in this file changes.
//!
//! Codec and hash operations are thin adapters over the Transmuter's
//! [`Transform`](crate::transmuter::Transform) (see `adapter`). Recipes
//! (ordered lists of operations) live in [`crate::recipe`].

mod adapter;
mod args;
mod registry;

mod compression;
mod crypto;
mod datetime;
mod encoding;
mod extract;
pub(crate) mod flow;
mod formats;
mod hashing;
mod logic;
pub mod magic;
pub mod process;
mod pubkey;
mod text;

#[cfg(test)]
mod int_tests;
#[cfg(test)]
mod model_tests;
#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod tests;

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use serde_json::Value;
use thiserror::Error;

use crate::transmuter::DecodeError;

// The vetted Tier-1 crates are in the manifest ahead of the lanes that use
// them (docs/design/transmutations-lanes.md), so that no lane edits it.
// Naming them here keeps them from reading as unused until then.
use {
    aes_gcm as _, argon2 as _, bcrypt as _, bs58 as _, cbc as _, crc32fast as _, ctr as _,
    hmac as _, pbkdf2 as _, quoted_printable as _, ripemd as _, scrypt as _, sha3 as _,
};
// The same for the vetted Tier-2 crates (TX-T2P).
use {
    blowfish as _, bzip2_rs as _, der_parser as _, des as _, lz4_flex as _, lzma_rust2 as _,
    rc4 as _, sqlformat as _,
};

use args::NoArgs;
pub use args::{
    parse_args, random_fill, ArgKind, ArgSpec, ArgValue, Args, ByteFormat, Choice, Real,
    UnknownArguments, SECRET_MASK, SECRET_PLACEHOLDER, UNKNOWN_ARGUMENTS,
};
pub use formats::json_fmt::{JsonError, MAX_JSON_DEPTH};
pub use formats::pretty_view::{
    pretty_lines, PrettyError, PrettyKind, PrettyLine, MAX_PRETTY_BYTES, MAX_PRETTY_LINES,
};
pub use registry::{
    normalise_id, plugin_of, CatalogEntry, LiveSlot, MatchTier, OpLookup, OpRegistry,
    RegisterError, SearchHit, WeakOpRegistry, PLUGIN_PREFIX,
};
pub use text::find_replace::{
    build_find_replace, FindReplace, FIND_IS_EMPTY, MAX_PATTERN, MAX_TEXT as MAX_FIND_REPLACE_TEXT,
};

/// Upper bound on any operation's output (and so on every intermediate
/// output of a recipe run).
pub const MAX_OUTPUT: usize = 64 * 1024 * 1024;

/// What one call of an operation costs, declared from its arguments before
/// the call so a budget can refuse it up front.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cost {
    /// Work units: one unit is about one 64-byte hash compression.
    pub work: u64,
    /// Peak bytes held beyond the input and the output.
    pub memory: u64,
}

impl Cost {
    /// The cost of an operation that is linear in its input and holds
    /// nothing but its output.
    pub fn linear(input_len: usize) -> Cost {
        Cost {
            work: u64::try_from(input_len / 64)
                .unwrap_or(u64::MAX)
                .saturating_add(1),
            memory: 0,
        }
    }
}

/// The most work one call of an operation that cannot be cancelled once
/// entered (pbkdf2, bcrypt, scrypt, argon2) may declare, in work units: about
/// 1.7 s on the reference machine, refused at build above it.
///
/// Measured 2026-11-30 (`ops::int_tests::kdf_timings`, 16-core x86-64 under
/// a shared load): in release a unit is 50 ns for bcrypt and scrypt, 33-39 ns
/// for Argon2, and 49-55 ns for PBKDF2 with its per-hash weights
/// (`crypto::pbkdf2`); so 2^25 units is at most ~1.7 s. Debug builds are the
/// same for bcrypt, scrypt and Argon2 (their crates are built optimised in
/// the dev profile, see the workspace Cargo.toml) and about 9x slower for
/// PBKDF2, whose generic HMAC loop is compiled with hexe-core.
pub const UNCANCELLABLE_WORK: u64 = 1 << 25;

/// The kind of work an operation does, for what a context admits at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OpClass {
    /// Anything bounded by its declared cost.
    Plain,
    /// A deliberately slow key derivation or password hash (PBKDF2, bcrypt,
    /// scrypt, Argon2).
    Kdf,
    /// A search over a key space.
    BruteForce,
    /// A search over many operations (Magic): only where nothing heavy is
    /// refused (the workbench).
    Search,
    /// Starts a program (`shell`, `python`): only in the workbench, on a
    /// bake, once approved (PT-L3.3, PT-L2.2).
    Process,
}

impl OpClass {
    /// What a refusal calls it.
    pub const fn label(self) -> &'static str {
        match self {
            OpClass::Plain => "this operation",
            OpClass::Kdf => "key derivation",
            OpClass::BruteForce => "brute force",
            OpClass::Search => "a Magic search",
            OpClass::Process => "a process step",
        }
    }
}

/// What one run of one operation may use.
#[derive(Debug, Clone, Copy)]
pub struct OpCx<'a> {
    /// Output cap in bytes.
    pub limit: usize,
    /// Set when the run was superseded or stopped.
    pub cancel: &'a AtomicBool,
    /// Stop once this instant has passed (`None` where the bytes must not
    /// depend on timing).
    pub deadline: Option<Instant>,
    /// The call's memory budget in bytes (the profile's per-call memory):
    /// a decoder whose allocation depends on its input (an LZMA dictionary)
    /// refuses a stream that would need more. [`NO_MEMORY_BUDGET`] where no
    /// profile applies (the operation then uses its own ceiling).
    pub memory: u64,
}

/// [`OpCx::memory`] when no profile budget applies.
pub const NO_MEMORY_BUDGET: u64 = u64::MAX;

/// A cancel flag that is never set.
static NEVER_CANCELLED: AtomicBool = AtomicBool::new(false);

impl OpCx<'static> {
    /// A context with only an output cap: never cancelled, no deadline.
    pub fn capped(limit: usize) -> OpCx<'static> {
        OpCx {
            limit,
            cancel: &NEVER_CANCELLED,
            deadline: None,
            memory: NO_MEMORY_BUDGET,
        }
    }
}

impl OpCx<'_> {
    /// Fails once the run is cancelled or past its deadline. Long loops
    /// call this at least every 64 KiB of work.
    pub fn check(&self) -> Result<(), OpError> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(OpError::Cancelled);
        }
        if self.deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(OpError::TimedOut);
        }
        Ok(())
    }
}

/// One bytes → bytes operation with its arguments already validated.
pub trait Operation: Send + Sync + fmt::Debug {
    /// Registry id, e.g. `"base64-decode"`.
    fn id(&self) -> &str;

    /// Applies the operation, refusing to produce more than `limit` bytes
    /// ([`OpError::OutputTooLarge`]). Operations that can grow their input
    /// check the limit while building the output, never allocating far past
    /// it. Never panics on any input.
    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError>;

    /// Applies the operation with the global cap [`MAX_OUTPUT`].
    fn apply(&self, input: &[u8]) -> Result<Vec<u8>, OpError> {
        self.apply_within(input, MAX_OUTPUT)
    }

    /// Applies the operation within a run context. Operations that loop,
    /// decompress or hash for long override this and call
    /// [`OpCx::check`]; the default is [`apply_within`](Self::apply_within).
    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        self.apply_within(input, cx.limit)
    }

    /// What one call on `input_len` bytes costs, from the arguments. The
    /// executor charges it before the call; `cost(0)` is the part that does
    /// not depend on the input.
    fn cost(&self, input_len: usize) -> Cost {
        Cost::linear(input_len)
    }

    /// What kind of work this is. Key derivation and brute force are refused
    /// outright where a recipe runs per payload or as an unattended sample,
    /// whatever their parameters.
    fn class(&self) -> OpClass {
        OpClass::Plain
    }

    /// A non-fatal note about the arguments (e.g. `Find is empty`): the
    /// operation still runs (as a pass-through) and the UI marks it `!`.
    fn warning(&self) -> Option<&'static str> {
        None
    }

    /// The Transmuter [`Transform`](crate::transmuter::Transform) this
    /// operation is, when it is a thin adapter over one (codecs, hashes,
    /// decompressors); `None` for every other operation.
    fn transform(&self) -> Option<crate::transmuter::Transform> {
        None
    }

    /// The process step this is (`shell`, `python`): the executor runs it
    /// itself, never through [`run`](Self::run). `None` for every other
    /// operation.
    fn process(&self) -> Option<&process::ProcessOp> {
        None
    }
}

/// An operation's metadata, borrowed from its definition.
#[derive(Debug, Clone, Copy)]
pub struct OpMeta<'a> {
    /// Kebab-case id used in recipe files.
    pub id: &'a str,
    /// Title shown in the UI.
    pub title: &'a str,
    /// Catalog group.
    pub group: OpGroup,
    /// One line of help, shown with the catalog row.
    pub help: &'a str,
    /// A paragraph, shown in the help pane.
    pub description: &'a str,
    /// Other names the operation is known by (`"To Base64"`). A name resolves
    /// to the operation like its id ([`OpRegistry::resolve`]), so it must be
    /// unique in a registry.
    pub names: &'a [&'a str],
    /// Search words for the catalog filter; never resolved.
    pub keywords: &'a [&'a str],
    /// The arguments, in form order; drives the generic argument form.
    pub args: &'a [ArgSpec<'a>],
    /// A flow-control operation (interpreted by the executor).
    pub flow: bool,
    /// Supplied by a plugin.
    pub plugin: bool,
    /// What an input this operation decodes looks like, for Magic
    /// ([`magic`]; design §16). Empty for most operations.
    pub checks: &'a [MagicCheck<'a>],
}

/// One Magic detection check of an operation (design §16): "an input that
/// matches `pattern` is probably mine; run me with `args`".
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MagicCheck<'a> {
    /// A `regex::bytes` pattern (Unicode off) the whole input is tested
    /// against; it starts with `^`. Empty: no pattern (an entropy check).
    pub pattern: &'a str,
    /// Match letters in either case.
    pub case_insensitive: bool,
    /// The step's arguments as JSON object text (`{}`: the defaults).
    pub args: &'a str,
    /// The input's Shannon entropy (bits per byte) must lie in this range.
    pub entropy: Option<(f32, f32)>,
    /// A pattern the operation's output must match, or the result is
    /// dropped.
    pub output: Option<&'a str>,
    /// The output shows the data in a useful way (a parsed certificate):
    /// ranked well whatever its text looks like.
    pub useful: bool,
}

impl MagicCheck<'static> {
    /// A check of `pattern` (case sensitive) with the arguments `args`.
    pub const fn new(pattern: &'static str, args: &'static str) -> Self {
        Self {
            pattern,
            case_insensitive: false,
            args,
            entropy: None,
            output: None,
            useful: false,
        }
    }

    /// The same, matching letters in either case.
    pub const fn ci(mut self) -> Self {
        self.case_insensitive = true;
        self
    }

    /// The same, with an output pattern.
    pub const fn output(mut self, pattern: &'static str) -> Self {
        self.output = Some(pattern);
        self
    }

    /// The same, marked useful.
    pub const fn useful(mut self) -> Self {
        self.useful = true;
        self
    }

    /// A check on the input's entropy only.
    pub const fn entropy(lo: f32, hi: f32, args: &'static str) -> Self {
        Self {
            pattern: "",
            case_insensitive: false,
            args,
            entropy: Some((lo, hi)),
            output: None,
            useful: false,
        }
    }
}

/// A registry entry: metadata plus a validating constructor.
pub trait OpDef: Send + Sync {
    /// The operation's metadata.
    fn meta(&self) -> OpMeta<'_>;

    /// Builds the operation. `args` is already validated against
    /// `meta().args` with every default filled in; this does the rest
    /// (regex compile, key sizes, cost caps), so a built operation only
    /// fails on its input.
    fn build(&self, args: &Args) -> Result<Box<dyn Operation>, ArgsError>;

    /// One shot: build, then run.
    fn run(&self, input: &[u8], args: &Args, cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        self.build(args).map_err(OpError::Args)?.run(input, cx)
    }

    /// Short text for a collapsed recipe row, from the wire arguments.
    /// Secret values are masked.
    fn summarize(&self, args: &Value) -> String {
        summarize_generic(self.meta().args, args)
    }

    /// The arguments ([`OpMeta::args`]) when they live for the whole
    /// process: every built-in's, and every plugin operation's as the
    /// plugin registry files it (copied once at registration). `None`
    /// otherwise. For front ends that keep argument specs past a lookup.
    fn static_args(&self) -> Option<&'static [ArgSpec<'static>]> {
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
/// operation's own [`ArgSpec`] (a bool and a whole number are parsed;
/// text, choices, bytes and toggles stay strings, read in their default
/// format); a key the operation does not have is kept as text, so the
/// build refuses it. `None` as well when a secret argument is given: a
/// card shows a mask instead of the value, which must never be used as one.
pub fn transmuter_transform_text<'a>(
    id: &str,
    args: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Option<crate::transmuter::Transform> {
    let spec = lookup(id)?;
    transmuter_transform(id, &typed_text_args(spec.args, args)?)
}

/// Arguments written as `key` / `value` text, typed by `specs` into the wire
/// form. `None` when a secret argument is among them.
fn typed_text_args<'a>(
    specs: &[ArgSpec<'_>],
    args: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Option<Value> {
    let mut map = serde_json::Map::new();
    for (key, value) in args {
        let arg = specs.iter().find(|a| a.key == key);
        if arg.is_some_and(|a| a.secret) {
            return None;
        }
        let v = match (arg.map(|a| a.kind), value) {
            (Some(ArgKind::Bool { .. }), "true") => Value::Bool(true),
            (Some(ArgKind::Bool { .. }), "false") => Value::Bool(false),
            (Some(ArgKind::Int { .. }), n) => n
                .parse::<i64>()
                .map_or_else(|_| Value::String(n.to_owned()), |n| Value::Number(n.into())),
            _ => Value::String(value.to_owned()),
        };
        map.insert(key.to_owned(), v);
    }
    Some(Value::Object(map))
}

/// Why a built operation failed on its input.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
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
    /// The input is malformed at a byte offset.
    #[error("{message} at byte {offset}")]
    Invalid {
        /// Byte offset in the operation's input.
        offset: usize,
        /// What is wrong.
        message: String,
    },
    /// The input is well-formed but not accepted (bad tag, bad signature).
    #[error("{0}")]
    Refused(String),
    /// The operation needs text and the input is not UTF-8 there.
    #[error("not valid UTF-8 at byte {offset}")]
    NotUtf8 {
        /// Byte offset of the first invalid byte.
        offset: usize,
    },
    /// An argument that could only be resolved at run time was refused.
    #[error(transparent)]
    Args(ArgsError),
    /// The call would exceed a budget of the run (charged before the call).
    #[error("{}", cost_message(what, *need, *have))]
    Cost {
        /// Which budget (`work`, `memory`).
        what: &'static str,
        /// What the call declared.
        need: u64,
        /// What the run had left.
        have: u64,
    },
    /// The run was cancelled.
    #[error("cancelled")]
    Cancelled,
    /// The run passed its deadline.
    #[error("timed out")]
    TimedOut,
    /// A process step failed, was refused or is not approved yet.
    #[error(transparent)]
    Process(process::ProcessError),
    /// A plugin operation failed (or its plugin is gone).
    #[error("plugin {plugin}: {message}")]
    Plugin {
        /// The plugin's id.
        plugin: String,
        /// What happened.
        message: String,
    },
}

/// Why an operation's arguments were refused at build time. No message
/// carries an argument's value.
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
    /// An argument that must be given and is not: a required one (a key, an
    /// IV, a salt have no default), or a secret that was withheld from a
    /// shared recipe.
    #[error("fill in {key}")]
    Missing {
        /// The argument.
        key: String,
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
    /// A plugin operation could not be built: its plugin is gone, or its
    /// build failed or panicked (contained; the plugin is then disabled).
    #[error("plugin {plugin}: {message}")]
    Plugin {
        /// The plugin's id.
        plugin: String,
        /// What happened.
        message: String,
    },
}

impl ArgsError {
    /// The argument this error belongs to, for showing it under the field.
    pub fn key(&self) -> Option<&str> {
        match self {
            Self::NotAnObject | Self::Plugin { .. } => None,
            Self::UnknownArgument { key }
            | Self::Invalid { key, .. }
            | Self::TooLong { key, .. }
            | Self::Missing { key } => Some(key),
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
    /// Find & replace, case mapping, line utilities.
    Text,
    /// Base64, URL, hex, HTML entities.
    Encoding,
    /// JSON beautify / minify.
    Formats,
    /// Gzip / deflate.
    Compression,
    /// Digests.
    Hashing,
    /// Regex and pattern extractors.
    Extract,
    /// Ciphers, XOR, JWT, key derivation.
    Crypto,
    /// Timestamps.
    DateTime,
    /// Certificates, PEM, ASN.1.
    PublicKey,
    /// Arithmetic and bit operations.
    Logic,
    /// Flow control.
    Flow,
    /// Operations supplied by plugins.
    Plugins,
    /// Process steps (`shell`, `python`): resolvable, never listed in the
    /// catalog ([`OpGroup::ALL`] leaves it out).
    Process,
}

impl OpGroup {
    /// Every group, in catalog order.
    pub const ALL: [OpGroup; 12] = [
        Self::Text,
        Self::Encoding,
        Self::Formats,
        Self::Compression,
        Self::Hashing,
        Self::Extract,
        Self::Crypto,
        Self::DateTime,
        Self::PublicKey,
        Self::Logic,
        Self::Flow,
        Self::Plugins,
    ];

    /// Heading shown in the catalog.
    pub fn title(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Encoding => "Encoding",
            Self::Formats => "Formats",
            Self::Compression => "Compression",
            Self::Hashing => "Hashing",
            Self::Extract => "Extract",
            Self::Crypto => "Crypto",
            Self::DateTime => "Date and time",
            Self::PublicKey => "Public key",
            Self::Logic => "Logic",
            Self::Flow => "Flow",
            Self::Plugins => "Plugins",
            Self::Process => "Process",
        }
    }

    /// The built-in operations of this group, in catalog order.
    fn catalog(self) -> &'static [OpSpec] {
        match self {
            Self::Text => text::CATALOG,
            Self::Encoding => encoding::CATALOG,
            Self::Formats => formats::CATALOG,
            Self::Compression => compression::CATALOG,
            Self::Hashing => hashing::CATALOG,
            Self::Extract => extract::CATALOG,
            Self::Crypto => crypto::CATALOG,
            Self::DateTime => datetime::CATALOG,
            Self::PublicKey => pubkey::CATALOG,
            Self::Logic => logic::CATALOG,
            Self::Flow => flow::CATALOG,
            Self::Plugins | Self::Process => &[],
        }
    }
}

/// Constructor from JSON arguments; validates them completely.
pub type BuildFn = fn(&Value) -> Result<Box<dyn Operation>, ArgsError>;

/// A built-in registry entry: metadata plus a constructor from JSON
/// arguments. Implements [`OpDef`].
#[derive(Clone, Copy)]
pub struct OpSpec {
    /// Kebab-case id used in recipe files.
    pub id: &'static str,
    /// Title shown in the UI.
    pub title: &'static str,
    /// Catalog group.
    pub group: OpGroup,
    /// One line of help.
    pub help: &'static str,
    /// A paragraph of description.
    pub description: &'static str,
    /// Other names it resolves by (see [`OpMeta::names`]).
    pub names: &'static [&'static str],
    /// Search words; never resolved (see [`OpMeta::keywords`]).
    pub keywords: &'static [&'static str],
    /// The arguments, in form order; drives the generic argument form.
    pub args: &'static [ArgSpec<'static>],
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
    /// The arguments with every default filled in, as a JSON object (a
    /// required argument has none and is left out).
    pub fn default_args(&self) -> Value {
        Value::Object(
            self.args
                .iter()
                .filter(|a| !a.required)
                .map(|a| (a.key.to_owned(), a.default_value()))
                .collect(),
        )
    }

    /// Short text for a collapsed recipe row: the operation's own summary,
    /// or the labels of arguments that differ from their defaults
    /// (`URL-safe · no Padding`). Empty when everything is default.
    pub fn summarize(&self, args: &Value) -> String {
        match self.summary {
            Some(f) => f(args),
            None => summarize_generic(self.args, args),
        }
    }
}

impl OpDef for OpSpec {
    fn meta(&self) -> OpMeta<'_> {
        OpMeta {
            id: self.id,
            title: self.title,
            group: self.group,
            help: self.help,
            description: self.description,
            names: self.names,
            keywords: self.keywords,
            args: self.args,
            flow: self.group == OpGroup::Flow,
            plugin: false,
            checks: magic::builtin_checks(self.id),
        }
    }

    fn build(&self, args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
        if let Some(key) = args.missing() {
            return Err(ArgsError::Missing {
                key: key.to_owned(),
            });
        }
        (self.build)(&args.to_value())
    }

    fn summarize(&self, args: &Value) -> String {
        OpSpec::summarize(self, args)
    }

    fn static_args(&self) -> Option<&'static [ArgSpec<'static>]> {
        Some(self.args)
    }
}

/// The generic collapsed-row summary: the labels of arguments that differ
/// from their defaults. A secret is shown as [`SECRET_MASK`].
fn summarize_generic(specs: &[ArgSpec<'_>], args: &Value) -> String {
    let mut parts = Vec::new();
    for spec in specs {
        let Some(v) = args.get(spec.key) else {
            continue;
        };
        if *v == spec.default_value() {
            continue;
        }
        if spec.secret {
            parts.push(format!("{} {SECRET_MASK}", spec.label));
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
            (ArgKind::Int { .. }, Value::Number(n)) => {
                parts.push(format!("{} {n}", spec.label));
            }
            (ArgKind::Bytes { .. } | ArgKind::Toggle { .. }, Value::String(s)) => {
                parts.push(format!("{} {s}", spec.label));
            }
            (ArgKind::Bytes { .. } | ArgKind::Toggle { .. }, Value::Object(map)) => {
                if let Some((name, Value::String(s))) = map.iter().next() {
                    parts.push(format!("{} {name} {s}", spec.label));
                }
            }
            _ => {}
        }
    }
    parts.join(" · ")
}

/// Every built-in operation, in catalog order (grouped as [`OpGroup::ALL`]).
pub fn builtins() -> impl Iterator<Item = &'static OpSpec> {
    OpGroup::ALL.into_iter().flat_map(|g| g.catalog().iter())
}

/// Looks a built-in operation up by its exact id.
pub fn lookup(id: &str) -> Option<&'static OpSpec> {
    builtins()
        .find(|s| s.id == id)
        .or_else(|| process::ALL.iter().find(|s| s.id == id))
}

/// Looks a built-in operation up as a person wrote it: case, `_` and spaces
/// for `-` are accepted ([`normalise_id`]), and so is one of its other names
/// (`To Base64`). Search keywords never resolve.
pub fn resolve_builtin(written: &str) -> Option<&'static OpSpec> {
    let norm = normalise_id(written);
    if let Some(spec) = lookup(&norm) {
        return Some(spec);
    }
    let mut named = builtins().filter(|s| s.names.iter().any(|a| normalise_id(a) == norm));
    match (named.next(), named.next()) {
        (Some(spec), None) => Some(spec),
        _ => None,
    }
}

/// The text of [`OpError::Cost`]: sizes for `memory` (`16.2 MiB is over
/// the budget of 8 MiB`, TX-T2R), plain numbers for the other budgets.
fn cost_message(what: &str, need: u64, have: u64) -> String {
    let amount = |n: u64| {
        if what != "memory" {
            return n.to_string();
        }
        const MIB: u64 = 1024 * 1024;
        match usize::try_from(n) {
            Ok(s) if n < MIB || n.is_multiple_of(MIB) => format_size(s),
            _ => format!("{:.1} MiB", n as f64 / MIB as f64),
        }
    };
    format!(
        "{what}: {} is over the budget of {}",
        amount(need),
        amount(have)
    )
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

    /// Bytes appended so far.
    pub(crate) fn len(&self) -> usize {
        self.buf.len()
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
