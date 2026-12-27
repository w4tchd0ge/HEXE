//! Casts (Quick Cast, QC1): saved fuzz definitions fired at a selection.
//!
//! A [`Cast`] is a payload source + insertion semantics + payload encoding +
//! run options, written as a small TOML file:
//!
//! ```toml
//! [cast]
//! id = "bytes-00-ff"
//! name = "Byte range %00–%ff"
//! insert = "replace"          # replace | append | prepend | wrap
//! encoding = "none"           # context (the point's own encoding) | none
//! encode = ["url-encode-all"] # Transmuter transform ids, in order
//! [cast.payloads]
//! kind = "bytes"
//! from = 0
//! to = 255
//! [cast.options]
//! concurrency = 8
//! ```
//!
//! A Cast is **not a second runner**: [`Cast::compile`] turns it into an
//! ordinary Ritual [`AttackConfig`] (Single, or Mirror for `wrap`)
//! over the shared [`insertion`](crate::insertion) model, so the Ritual
//! engine, scope policy and results table run it. Payload encoding reuses
//! Transmuter: each `encode` id becomes a
//! [`ProcessingRule::Transform`].
//!
//! Insertion semantics use zero-width insertion points, which the insertion
//! model already supports: `append`/`prepend` put the payload right after /
//! before the selection (its bytes stay untouched and are never re-encoded),
//! `wrap` puts the same payload on both sides, and an empty selection (a
//! caret) inserts at the caret for `replace`/`append`/`prepend`.
//!
//! Every table refuses unknown keys (positioned `toml` errors), files and
//! payload counts are capped, and nothing here panics on a hostile file.
//! [`CastRegistry`] holds the built-ins plus the user's and the project's
//! `casts/` directories (see [`load_cast_dir`]).
//!
//! **File trust (QC2).** A `file` payload's path is trusted by where it
//! came from ([`FileTrust`]): in a project's `casts/` (shareable) it must
//! be a relative path that stays inside the folder, symlinks resolved; in
//! the operator's own `<config>/casts` it may also be absolute (what a
//! Cast saved from "New Cast from file…" writes); typed by the operator
//! in the TUI it is absolute and taken as typed. [`save_cast`] writes a
//! Cast back (refusing an absolute path in a project folder).

mod library;
mod registry;

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::http::{HttpMessage, MessageKind, Span};
use crate::insertion::{
    Context, Encoding, InsertionError, InsertionPoint, InsertionPoints, DEFAULT_URL_ENCODE_CHARS,
};
use crate::net::Target;
use crate::ritual::{
    AttackConfig, AttackOptions, AttackType, ByteRange, NumberBase, NumberRange, PayloadCount,
    PayloadSet, PayloadSetConfig, PayloadSource, ProcessingRule, RecipeRule, MAX_CONCURRENCY,
};
use crate::send::Throttle;
use crate::transmuter::Transform;

pub use library::{
    names_absolute_file, path_for, save as save_cast, slug, CastSaveError, SaveDest,
};
pub use registry::{
    load_cast_dir, load_cast_dir_trusted, CastDirReport, CastFileError, CastRegistry,
    MAX_CAST_FILES, MAX_CAST_FILE_BYTES,
};

/// Where a `file` payload's path may point, by where the Cast came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileTrust {
    /// A cast file in a shareable folder (`<project>/casts`): a relative
    /// path inside that folder only, symlinks resolved.
    Confined,
    /// The operator's own `<config>/casts`: also an absolute path
    /// (resolved, must be a file).
    UserConfig,
    /// Typed by the operator just now: an absolute path, taken as typed
    /// (no I/O; Ritual reads the file when the attack runs).
    Operator,
}

/// The first and last payload of a Cast as sent (encode chain and point
/// encoding applied), for the configurator's preview line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CastPreview {
    /// Requests one run sends.
    pub count: PayloadCount,
    /// The first payload, if it could be computed without I/O.
    pub first: Option<Vec<u8>>,
    /// The last payload, if it could be computed without I/O.
    pub last: Option<Vec<u8>>,
}

/// Most payloads a counted cast (bytes, numbers, chars, list) may produce.
pub const MAX_CAST_PAYLOADS: u64 = 1_000_000;
/// Longest cast id.
pub const MAX_ID_LEN: usize = 64;
/// Longest cast name.
pub const MAX_NAME_LEN: usize = 80;
/// Longest cast description.
pub const MAX_DESCRIPTION_LEN: usize = 1024;
/// Most transforms in `encode`.
pub const MAX_ENCODE_STEPS: usize = 16;
/// Longest pause between requests a cast may ask for.
pub const MAX_DELAY_MS: u64 = 60_000;

/// Why a cast did not load or compile.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CastError {
    /// The file is not valid cast TOML (positioned; names unknown keys).
    #[error("{0}")]
    Toml(String),
    /// A field holds an unusable value.
    #[error("{field}: {message}")]
    Invalid {
        /// The dotted field (`cast.id`, `cast.payloads.step`).
        field: &'static str,
        /// What is wrong.
        message: String,
    },
    /// An `encode` entry names no Transmuter transform.
    #[error("cast.encode: unknown transform `{0}`")]
    UnknownTransform(String),
    /// A `file` payload path cannot be used.
    #[error("cast.payloads.path: {0}")]
    File(String),
    /// The Cast can only fire at a request.
    #[error("Quick Cast needs a request")]
    NotARequest,
    /// `wrap` needs a non-empty selection (both sides of nothing is one place).
    #[error("wrap needs a selection, not just a caret")]
    WrapNeedsSelection,
    /// The selection cannot hold an insertion point (out of bounds, splits a
    /// CRLF pair or a UTF-8 character).
    #[error(transparent)]
    Selection(#[from] InsertionError),
    /// The selection holds a line break of the request line or headers (or
    /// reaches from them into the body): no payload there keeps the request
    /// well framed (QA-2419).
    #[error("the selection crosses a line break — select within one line")]
    CrossesLineBreak,
}

/// Refuses a selection that holds a CR or LF of the request line or header
/// section, or reaches from them into the body (QA-2419: replacing
/// `\r\nHo` sent 256 unframed requests). Every edge may sit on a boundary
/// and the selection still cut the framing, so this is checked apart from
/// [`InsertionError::NotOnBoundary`]. Inside the body multi-line
/// selections are fine.
pub fn check_framing(template: &HttpMessage, span: Span) -> Result<(), CastError> {
    let head_end = template.body_span().start;
    if span.start >= head_end {
        return Ok(());
    }
    let selected = template
        .as_bytes()
        .get(span.start..span.end)
        .unwrap_or_default();
    if span.end > head_end || selected.iter().any(|&b| b == b'\r' || b == b'\n') {
        return Err(CastError::CrossesLineBreak);
    }
    Ok(())
}

/// Where the payload goes relative to the selection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InsertMode {
    /// The payload replaces the selected bytes (inserts at a caret).
    #[default]
    Replace,
    /// The payload goes right after the selection; its bytes stay.
    Append,
    /// The payload goes right before the selection; its bytes stay.
    Prepend,
    /// The same payload before and after the selection.
    Wrap,
}

impl InsertMode {
    /// The TOML spelling.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Replace => "replace",
            Self::Append => "append",
            Self::Prepend => "prepend",
            Self::Wrap => "wrap",
        }
    }
}

/// Which context encoding the insertion point applies after the `encode`
/// transforms.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EncodingChoice {
    /// The selection's own default encoding (a query value is URL-encoded,
    /// a JSON string escaped, a header value verbatim). A selection with no
    /// known context is kept framing-safe (QA-1532): space, control and
    /// non-ASCII bytes are percent-encoded in the request line, CR/LF in
    /// the header section.
    #[default]
    Context,
    /// Inserted verbatim (after `encode`): exactly these bytes go out, even
    /// where they break HTTP framing.
    None,
}

/// Number formatting in a `numbers` cast.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BaseSpec {
    /// Base 10.
    #[default]
    #[serde(rename = "dec")]
    Dec,
    /// Base 16, lowercase.
    #[serde(rename = "hex")]
    Hex,
    /// Base 16, uppercase.
    #[serde(rename = "HEX")]
    HexUpper,
}

/// `[cast.payloads]`: exactly one payload kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PayloadSpec {
    /// Raw single bytes `from..=to`.
    Bytes {
        /// First byte (default 0).
        #[serde(default)]
        from: u8,
        /// Last byte (default 255).
        #[serde(default = "byte_max")]
        to: u8,
        /// Step (default 1).
        #[serde(default = "one_u8")]
        step: u8,
    },
    /// A number range, formatted.
    Numbers {
        /// First number.
        from: i64,
        /// Last number (inclusive).
        to: i64,
        /// Step (default 1).
        #[serde(default = "one_u64")]
        step: u64,
        /// Output base (default `dec`).
        #[serde(default)]
        base: BaseSpec,
        /// Zero-pad to at least this many digits (default 0).
        #[serde(default)]
        min_digits: usize,
    },
    /// One payload per character of `set`.
    Chars {
        /// The characters.
        set: String,
    },
    /// A fixed list.
    List {
        /// The payloads.
        items: Vec<String>,
    },
    /// A wordlist file, streamed one line per payload. In a cast file the
    /// path is relative to the casts folder (no absolute path, no `..`).
    File {
        /// The path as written.
        path: String,
    },
}

const fn byte_max() -> u8 {
    0xff
}
const fn one_u8() -> u8 {
    1
}
const fn one_u64() -> u64 {
    1
}

/// `[cast.options]`: run options, mapped onto [`AttackOptions`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionsSpec {
    /// Requests in flight at once (default: Ritual's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concurrency: Option<usize>,
    /// Base pause between request starts, in milliseconds (RT1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<u64>,
    /// Random jitter added to the base delay, `± this` in milliseconds (RT1);
    /// `0` or unset is a fixed delay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jitter_ms: Option<u64>,
}

impl OptionsSpec {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// `[cast]` as written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CastSpec {
    /// Unique slug (`bytes-00-ff`).
    pub id: String,
    /// Menu label.
    pub name: String,
    /// What it is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Where the payload goes.
    #[serde(default)]
    pub insert: InsertMode,
    /// The point's context encoding, or none.
    #[serde(default)]
    pub encoding: EncodingChoice,
    /// Transmuter transform ids applied to each payload, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub encode: Vec<String>,
    /// A saved Transmuter recipe's library name, run on each payload after
    /// `encode` (TX-T9). Read from the library when the Cast fires, built
    /// with the payload profile; a renamed or deleted recipe refuses the
    /// run, naming it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe: Option<String>,
    /// The payload source.
    pub payloads: PayloadSpec,
    /// Run options.
    #[serde(default, skip_serializing_if = "OptionsSpec::is_default")]
    pub options: OptionsSpec,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CastFile {
    cast: CastSpec,
}

/// A loaded, validated Cast. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Cast {
    spec: CastSpec,
    encode: Vec<Transform>,
    set: PayloadSet,
}

impl Cast {
    /// Parses and validates a cast file. A `file` payload is refused (no
    /// folder to confine it to); use [`from_toml_in`](Self::from_toml_in).
    pub fn from_toml(src: &[u8]) -> Result<Self, CastError> {
        Self::parse(src, None, FileTrust::Confined)
    }

    /// Like [`from_toml`](Self::from_toml); a `file` payload resolves
    /// relative to `dir` (the casts folder the file lives in) and must stay
    /// inside it ([`FileTrust::Confined`]).
    pub fn from_toml_in(src: &[u8], dir: &Path) -> Result<Self, CastError> {
        Self::parse(src, Some(dir), FileTrust::Confined)
    }

    /// Like [`from_toml_in`](Self::from_toml_in) with `trust` deciding
    /// whether an absolute `file` path is allowed.
    pub fn from_toml_trusted(src: &[u8], dir: &Path, trust: FileTrust) -> Result<Self, CastError> {
        Self::parse(src, Some(dir), trust)
    }

    fn parse(src: &[u8], dir: Option<&Path>, trust: FileTrust) -> Result<Self, CastError> {
        let len = u64::try_from(src.len()).unwrap_or(u64::MAX);
        if len > MAX_CAST_FILE_BYTES {
            return Err(CastError::Invalid {
                field: "cast",
                message: format!("file is too large ({len} bytes, at most {MAX_CAST_FILE_BYTES})"),
            });
        }
        let text = std::str::from_utf8(src).map_err(|e| CastError::Toml(e.to_string()))?;
        // Position and kind only (QA-2417): never a line of the file.
        let file: CastFile = toml::from_str(text)
            .map_err(|e| CastError::Toml(crate::project::fsutil::toml_error_position(text, &e)))?;
        Self::from_spec_trusted(file.cast, dir, trust)
    }

    /// Validates `spec` (see [`from_toml_in`](Self::from_toml_in) for `dir`).
    pub fn from_spec(spec: CastSpec, dir: Option<&Path>) -> Result<Self, CastError> {
        Self::from_spec_trusted(spec, dir, FileTrust::Confined)
    }

    /// Validates `spec`, a `file` path judged by `trust` (relative ones
    /// against `dir`).
    pub fn from_spec_trusted(
        spec: CastSpec,
        dir: Option<&Path>,
        trust: FileTrust,
    ) -> Result<Self, CastError> {
        validate_id(&spec.id)?;
        validate_text("cast.name", &spec.name, MAX_NAME_LEN, false)?;
        if let Some(d) = &spec.description {
            validate_text("cast.description", d, MAX_DESCRIPTION_LEN, true)?;
        }
        if spec.encode.len() > MAX_ENCODE_STEPS {
            return Err(CastError::Invalid {
                field: "cast.encode",
                message: format!("at most {MAX_ENCODE_STEPS} transforms"),
            });
        }
        let encode = spec
            .encode
            .iter()
            .map(|id| Transform::from_id(id).ok_or_else(|| CastError::UnknownTransform(id.clone())))
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(c) = spec.options.concurrency {
            if c == 0 || c > MAX_CONCURRENCY {
                return Err(CastError::Invalid {
                    field: "cast.options.concurrency",
                    message: format!("must be 1..={MAX_CONCURRENCY}"),
                });
            }
        }
        if spec.options.delay_ms.is_some_and(|d| d > MAX_DELAY_MS) {
            return Err(CastError::Invalid {
                field: "cast.options.delay_ms",
                message: format!("at most {MAX_DELAY_MS}"),
            });
        }
        if spec.options.jitter_ms.is_some_and(|d| d > MAX_DELAY_MS) {
            return Err(CastError::Invalid {
                field: "cast.options.jitter_ms",
                message: format!("at most {MAX_DELAY_MS}"),
            });
        }
        let set = payload_set(&spec.payloads, dir, trust)?;
        Ok(Self { spec, encode, set })
    }

    /// Writes the cast back as TOML (round-trips through
    /// [`from_toml`](Self::from_toml)).
    pub fn to_toml(&self) -> Result<String, CastError> {
        toml::to_string(&CastFile {
            cast: self.spec.clone(),
        })
        .map_err(|e| CastError::Toml(e.to_string()))
    }

    /// The cast as written.
    pub fn spec(&self) -> &CastSpec {
        &self.spec
    }

    /// The unique id.
    pub fn id(&self) -> &str {
        &self.spec.id
    }

    /// The menu label.
    pub fn name(&self) -> &str {
        &self.spec.name
    }

    /// The description, if any.
    pub fn description(&self) -> Option<&str> {
        self.spec.description.as_deref()
    }

    /// Where the payload goes.
    pub fn insert(&self) -> InsertMode {
        self.spec.insert
    }

    /// The `encode` transforms, in order.
    pub fn encode(&self) -> &[Transform] {
        &self.encode
    }

    /// The payload set.
    pub fn payload_set(&self) -> &PayloadSet {
        &self.set
    }

    /// Payloads per point, as far as known without I/O.
    pub fn payload_count(&self) -> PayloadCount {
        self.set.count()
    }

    /// Requests one run sends, as far as known without I/O (one point for
    /// replace/append/prepend; wrap sends each payload once on both sides).
    pub fn request_count(&self) -> PayloadCount {
        self.payload_count()
    }

    /// True if the cast can fire at a caret (an empty selection).
    pub fn allows_caret(&self) -> bool {
        self.spec.insert != InsertMode::Wrap
    }

    /// Compiles the cast against `span` of `template` into a Ritual attack
    /// fired at `target`. `Content-Length` is rewritten after insertion.
    pub fn compile(
        &self,
        target: Target,
        template: &HttpMessage,
        span: Span,
    ) -> Result<AttackConfig, CastError> {
        if template.kind() != MessageKind::Request {
            return Err(CastError::NotARequest);
        }
        let points = self.points(template, span)?;
        Ok(self.attack(target, template, points))
    }

    /// Compiles the cast at a **discovered** insertion point (the insertion
    /// dropdown, QC2): its span, context and name carry over, and
    /// `encoding = "context"` uses the point's own encoding.
    pub fn compile_at(
        &self,
        target: Target,
        template: &HttpMessage,
        point: &InsertionPoint,
    ) -> Result<AttackConfig, CastError> {
        if template.kind() != MessageKind::Request {
            return Err(CastError::NotARequest);
        }
        let encoding = match self.spec.encoding {
            EncodingChoice::Context => point.encoding.clone(),
            EncodingChoice::None => Encoding::None,
        };
        let points = self.points_from(template, point.clone(), encoding)?;
        Ok(self.attack(target, template, points))
    }

    fn attack(
        &self,
        target: Target,
        template: &HttpMessage,
        points: InsertionPoints,
    ) -> AttackConfig {
        let attack_type = if points.len() > 1 {
            AttackType::Mirror
        } else {
            AttackType::Single
        };
        let set = PayloadSetConfig {
            set: self.set.clone(),
            processing: self
                .encode
                .iter()
                .copied()
                .map(ProcessingRule::Transform)
                .chain(
                    self.spec
                        .recipe
                        .iter()
                        .map(|r| ProcessingRule::Recipe(RecipeRule::named(r.clone()))),
                )
                .collect(),
        };
        let mut config =
            AttackConfig::new(target, template.clone(), points, attack_type, vec![set]);
        config.options = self.options();
        config
    }

    /// The first and last payload as `encoding` sends them after the
    /// encode chain. A wordlist (whose payloads need I/O) has neither; a
    /// transform that fails on a payload leaves that one out.
    pub fn preview(&self, encoding: &Encoding) -> CastPreview {
        let count = self.request_count();
        let sample = |at: u64| -> Option<Vec<u8>> {
            // A recipe is read from the library when the Cast fires: no
            // preview can say what it makes before then.
            if self.spec.recipe.is_some()
                || matches!(
                    self.set,
                    PayloadSet::Wordlist(_) | PayloadSet::RuntimeFile(_)
                )
            {
                return None;
            }
            let raw = self.set.iter_from(at).ok()?.next()?.ok()?;
            let mut cur = raw;
            for t in &self.encode {
                cur = t.apply(&cur).ok()?;
            }
            Some(encoding.apply(&cur))
        };
        let (first, last) = match count {
            PayloadCount::Exact(0) => (None, None),
            PayloadCount::Exact(n) => (sample(0), sample(n - 1)),
            PayloadCount::AtMost(_) | PayloadCount::Unknown => (sample(0), None),
        };
        CastPreview { count, first, last }
    }

    /// The attack options the cast asks for (Ritual defaults otherwise,
    /// `Content-Length` rewriting and the baseline row on, QC3).
    pub fn options(&self) -> AttackOptions {
        let mut options = AttackOptions {
            update_content_length: true,
            baseline: true,
            ..AttackOptions::default()
        };
        if let Some(c) = self.spec.options.concurrency {
            options.concurrency = c.clamp(1, MAX_CONCURRENCY);
        }
        let base = self.spec.options.delay_ms.unwrap_or(0).min(MAX_DELAY_MS);
        let jitter = self.spec.options.jitter_ms.unwrap_or(0).min(MAX_DELAY_MS);
        if base > 0 || jitter > 0 {
            options.throttle = Throttle::new(base, jitter);
        }
        options
    }

    /// The insertion points for `span` under this cast's insert mode.
    pub fn points(&self, template: &HttpMessage, span: Span) -> Result<InsertionPoints, CastError> {
        // Classifies the selection (and checks bounds and boundaries): its
        // context, name and default encoding carry over to every point.
        let base = InsertionPoint::from_selection(template, span)?;
        check_framing(template, span)?;
        let encoding = match self.spec.encoding {
            EncodingChoice::Context => framing_safe(template, &base),
            EncodingChoice::None => Encoding::None,
        };
        self.points_from(template, base, encoding)
    }

    /// The points for `base` (a classified selection or a discovered point)
    /// under the insert mode, each with `encoding`.
    fn points_from(
        &self,
        template: &HttpMessage,
        base: InsertionPoint,
        encoding: Encoding,
    ) -> Result<InsertionPoints, CastError> {
        let span = base.span;
        let at = |offset: usize, side: &str| {
            InsertionPoint::new(
                template,
                Span::empty(offset),
                base.context.clone(),
                format!("{} ({side})", base.name),
                encoding.clone(),
            )
        };
        let points = match self.spec.insert {
            InsertMode::Replace => vec![InsertionPoint {
                encoding: encoding.clone(),
                ..base.clone()
            }],
            // Zero-width points: the selected bytes stay as they are and are
            // never re-encoded.
            InsertMode::Append => vec![at(span.end, "after")?],
            InsertMode::Prepend => vec![at(span.start, "before")?],
            InsertMode::Wrap => {
                if span.is_empty() {
                    return Err(CastError::WrapNeedsSelection);
                }
                vec![at(span.start, "before")?, at(span.end, "after")?]
            }
        };
        Ok(InsertionPoints::new(template, points)?)
    }
}

/// The encoding `encoding = "context"` uses at `base` (QA-1532). A
/// classified point keeps its own default. A selection the classifier
/// cannot name ([`Context::Custom`]) gets Custom's URL-char set, made
/// framing-safe for where it lies: in the request line space, control and
/// non-ASCII bytes are percent-encoded too, in the header section CR and
/// LF; the body keeps Custom's default. `encoding = "none"` stays the
/// explicit way to send exactly the payload bytes.
fn framing_safe(template: &HttpMessage, base: &InsertionPoint) -> Encoding {
    if base.context != Context::Custom {
        return base.encoding.clone();
    }
    let bytes = template.as_bytes();
    let line_end = bytes
        .iter()
        .position(|&b| b == b'\n')
        .unwrap_or(bytes.len());
    let at = base.span.start;
    if at < line_end {
        return Encoding::UrlCharsLine(DEFAULT_URL_ENCODE_CHARS.to_owned());
    }
    if at < template.body_span().start {
        return Encoding::url_chars(&format!("{DEFAULT_URL_ENCODE_CHARS}\r\n"));
    }
    base.encoding.clone()
}

/// The core payload set for `spec`, with counts capped.
fn payload_set(
    spec: &PayloadSpec,
    dir: Option<&Path>,
    trust: FileTrust,
) -> Result<PayloadSet, CastError> {
    let too_many = |n: u64| CastError::Invalid {
        field: "cast.payloads",
        message: format!("{n} payloads, at most {MAX_CAST_PAYLOADS}"),
    };
    let set = match spec {
        PayloadSpec::Bytes { from, to, step } => {
            if *step == 0 {
                return Err(CastError::Invalid {
                    field: "cast.payloads.step",
                    message: "must be at least 1".into(),
                });
            }
            PayloadSet::Bytes(ByteRange {
                from: *from,
                to: *to,
                step: *step,
            })
        }
        PayloadSpec::Numbers {
            from,
            to,
            step,
            base,
            min_digits,
        } => {
            if *step == 0 {
                return Err(CastError::Invalid {
                    field: "cast.payloads.step",
                    message: "must be at least 1".into(),
                });
            }
            if *min_digits > 64 {
                return Err(CastError::Invalid {
                    field: "cast.payloads.min_digits",
                    message: "at most 64".into(),
                });
            }
            PayloadSet::Numbers(NumberRange {
                from: *from,
                to: *to,
                step: *step,
                base: match base {
                    BaseSpec::Dec => NumberBase::Decimal,
                    BaseSpec::Hex => NumberBase::Hex,
                    BaseSpec::HexUpper => NumberBase::HexUpper,
                },
                min_digits: *min_digits,
            })
        }
        PayloadSpec::Chars { set } => {
            let n = u64::try_from(set.chars().count()).unwrap_or(u64::MAX);
            if n > MAX_CAST_PAYLOADS {
                return Err(too_many(n));
            }
            if n == 0 {
                return Err(CastError::Invalid {
                    field: "cast.payloads.set",
                    message: "is empty".into(),
                });
            }
            PayloadSet::list(set.chars().map(|c| c.to_string()))
        }
        PayloadSpec::List { items } => {
            let n = u64::try_from(items.len()).unwrap_or(u64::MAX);
            if n > MAX_CAST_PAYLOADS {
                return Err(too_many(n));
            }
            if n == 0 {
                return Err(CastError::Invalid {
                    field: "cast.payloads.items",
                    message: "is empty".into(),
                });
            }
            PayloadSet::list(items)
        }
        PayloadSpec::File { path } => PayloadSet::Wordlist(file_path(path, dir, trust)?),
    };
    if let PayloadCount::Exact(n) = set.count() {
        if n > MAX_CAST_PAYLOADS {
            return Err(too_many(n));
        }
    }
    Ok(set)
}

/// The wordlist `reference` names, judged by `trust` (see [`FileTrust`]).
fn file_path(reference: &str, dir: Option<&Path>, trust: FileTrust) -> Result<PathBuf, CastError> {
    let path = Path::new(reference);
    if !path.is_absolute() {
        if trust == FileTrust::Operator {
            return Err(CastError::File(format!(
                "`{reference}` must be an absolute path (~ is your home)"
            )));
        }
        return confined(reference, dir);
    }
    match trust {
        FileTrust::Confined => Err(CastError::File(format!(
            "`{reference}` is an absolute path · only a saved Cast in <config>/casts may name \
             one (a project's casts folder is shareable)"
        ))),
        FileTrust::Operator => Ok(path.to_path_buf()),
        FileTrust::UserConfig => {
            let resolved = std::fs::canonicalize(path)
                .map_err(|e| CastError::File(format!("`{reference}`: {e}")))?;
            if resolved.is_file() {
                Ok(resolved)
            } else {
                Err(CastError::File(format!("`{reference}` is not a file")))
            }
        }
    }
}

/// `reference` under `dir`, refusing absolute paths, `..` and the like
/// (the scanner loader's `@file` rule).
fn confined(reference: &str, dir: Option<&Path>) -> Result<PathBuf, CastError> {
    let Some(dir) = dir else {
        return Err(CastError::File(format!(
            "`{reference}`: a file payload needs a cast file in a casts folder"
        )));
    };
    let relative = Path::new(reference);
    let plain = !reference.is_empty()
        && relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)));
    if !plain {
        return Err(CastError::File(format!(
            "`{reference}` must be a relative path inside the casts folder"
        )));
    }
    // QA (QC1): the lexical rule alone lets a symlink inside the folder
    // (`words.txt -> ~/.ssh/id_rsa`, e.g. in a shared project's `casts/`)
    // turn a local secret into payloads sent to the target. Resolve both
    // and require the file to stay inside; the resolved path is what runs,
    // so swapping the link afterwards changes nothing.
    let joined = dir.join(relative);
    let resolved = std::fs::canonicalize(&joined)
        .map_err(|e| CastError::File(format!("`{reference}`: {e}")))?;
    let root = std::fs::canonicalize(dir)
        .map_err(|e| CastError::File(format!("`{reference}`: casts folder: {e}")))?;
    if !resolved.starts_with(&root) {
        return Err(CastError::File(format!(
            "`{reference}` leaves the casts folder (a link pointing outside it)"
        )));
    }
    Ok(resolved)
}

fn validate_id(id: &str) -> Result<(), CastError> {
    let ok = !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'));
    if ok {
        Ok(())
    } else {
        Err(CastError::Invalid {
            field: "cast.id",
            message: format!(
                "must be 1..={MAX_ID_LEN} of a-z, 0-9, `-`, `_`, starting with a letter or digit"
            ),
        })
    }
}

fn validate_text(
    field: &'static str,
    text: &str,
    max: usize,
    newlines: bool,
) -> Result<(), CastError> {
    if text.trim().is_empty() {
        return Err(CastError::Invalid {
            field,
            message: "is empty".into(),
        });
    }
    if text.chars().count() > max {
        return Err(CastError::Invalid {
            field,
            message: format!("longer than {max} characters"),
        });
    }
    if text
        .chars()
        .any(|c| c.is_control() && !(newlines && c == '\n'))
    {
        return Err(CastError::Invalid {
            field,
            message: "holds control characters".into(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
