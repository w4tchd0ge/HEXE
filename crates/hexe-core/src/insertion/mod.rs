//! The insertion-point model shared by Ritual and Scanner (checklist F1,
//! CLAUDE.md rule 7).
//!
//! An [`InsertionPoint`] is a byte range in a request template plus the
//! [`Encoding`] a payload needs before it is spliced in (an insertion
//! point is "byte range + encoding rules"). Payloads are always handed over
//! *raw*; the point encodes them for its context, so a scan check or an
//! Ritual payload never has to know whether it lands in a query string, a
//! JSON string or a cookie.
//!
//! - [`InsertionPoints`] is a validated set: every span in bounds, on a
//!   boundary (never inside a CRLF pair or a valid UTF-8 sequence), sorted and
//!   non-overlapping (adjacent spans are fine; two empty spans at one offset
//!   are not, since their order would be ambiguous).
//! - [`InsertionPoint::from_selection`] turns an editor selection into a
//!   point (F2 `ctrl+i`), recognising the token it covers exactly.
//! - [`discover`] finds the default points (Auto points, the Scanner): query,
//!   body and multipart parameter values, cookies, path segments and JSON
//!   values; header values only through [`discover_with`]. Multipart
//!   values use [`Param::value`](crate::http::Param::value),
//!   never `Param::span` (which runs from the part's `name="…"` to its end).
//! - [`build_request`] encodes payloads and applies every edit in one
//!   [`HttpMessage::replace_spans`] pass. `Content-Length` is only rewritten
//!   when [`BuildOptions::update_content_length`] asks for it (C5).

mod discover;
mod encoding;

use serde::{Deserialize, Serialize};

use crate::http::{HttpError, HttpMessage, Span, TokenKind};

pub use discover::{
    discover, discover_with, BodySkip, DiscoverOptions, Discovery, JsonOmitted, MAX_JSON_PATH,
    MAX_JSON_PATH_BYTES, MAX_JSON_POINTS, MAX_STRUCTURAL_PER_FAMILY,
};
pub(crate) use encoding::json_unescape;
pub(crate) use encoding::names_framing_header;
pub use encoding::{ChainEncoding, Encoding, DEFAULT_URL_ENCODE_CHARS};

/// What a `path.full` / `path.suffix` payload percent-encodes besides the
/// line-unsafe bytes: the characters that would end the path early.
const PATH_LINE_CHARS: &str = "?#";

/// Whether a header is a well-known (standard) one or a non-registered
/// (custom) one. A 403-bypass check targets `header.value:custom`, Host
/// injection targets `header:Host` — this split is what lets the dropdown
/// offer context-aware checks (spec §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeaderClass {
    /// A header name on the well-known request-header list ([`STANDARD_HEADERS`]).
    Standard,
    /// Any other header name (`X-…`, vendor headers, typos a tester injects).
    Custom,
}

impl HeaderClass {
    /// Classifies a header by its (case-insensitive) name.
    pub fn classify(name: &[u8]) -> Self {
        if STANDARD_HEADERS
            .iter()
            .any(|s| name.eq_ignore_ascii_case(s.as_bytes()))
        {
            Self::Standard
        } else {
            Self::Custom
        }
    }

    /// The taxonomy qualifier (`standard` / `custom`).
    const fn qualifier(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Custom => "custom",
        }
    }
}

/// Well-known request header names (lower-case), for [`HeaderClass::classify`].
/// Anything not here is treated as a custom header.
const STANDARD_HEADERS: &[&str] = &[
    "accept",
    "accept-charset",
    "accept-datetime",
    "accept-encoding",
    "accept-language",
    "access-control-request-headers",
    "access-control-request-method",
    "authorization",
    "cache-control",
    "connection",
    "content-disposition",
    "content-encoding",
    "content-language",
    "content-length",
    "content-location",
    "content-md5",
    "content-range",
    "content-type",
    "cookie",
    "date",
    "dnt",
    "expect",
    "forwarded",
    "from",
    "host",
    "if-match",
    "if-modified-since",
    "if-none-match",
    "if-range",
    "if-unmodified-since",
    "keep-alive",
    "max-forwards",
    "origin",
    "pragma",
    "proxy-authorization",
    "range",
    "referer",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "user-agent",
    "via",
    "warning",
];

/// A hierarchical context label (spec §5 taxonomy, `[locked, extensible]`).
///
/// Replaces the former flat `InsertionKind`. Every [`InsertionPoint`] carries
/// one. The label is both a **classifier** (what the bytes are) and an
/// **addressing scheme**: [`Context::taxonomy`] renders the dotted label the
/// scanner dropdown joins against ([`ContextQuery`]) and `rewrite.point`
/// addresses by (spec §6). Matching is hierarchical, so a check can be broad
/// (`header`) or narrow (`header.value:custom`).
///
/// The `jwt.claim` / `graphql.field` / `protobuf.field` variants are reserved
/// for pluggable detectors (spec §5: "later, via plugins"); [`Context::Plugin`]
/// carries any other vendor label a detector emits.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Context {
    /// One URL path segment (`path.segment`).
    PathSegment,
    /// The whole URL path (`path.full`).
    PathFull,
    /// A query-string parameter name (`param.name`).
    ParamName,
    /// A query-string parameter value (`param.value`).
    ParamValue,
    /// A url-encoded body parameter name (`body.form.name`).
    BodyFormName,
    /// A url-encoded body parameter value (`body.form.value`).
    BodyFormValue,
    /// A JSON object key (`body.json.key`).
    BodyJsonKey,
    /// A JSON leaf value (`body.json.value`), carrying its json-path (e.g.
    /// `user.roles[0]`; empty for a root-level scalar).
    BodyJsonValue(String),
    /// An XML element or text node (`body.xml.text`).
    BodyXmlText,
    /// An XML attribute value (`body.xml.attr`).
    BodyXmlAttr,
    /// SC7.c: the empty point between an XML declaration and the root
    /// element, where a document type declaration goes
    /// (`body.xml.prolog`; structural).
    BodyXmlProlog,
    /// A multipart part's `name="…"` (`body.multipart.name`).
    BodyMultipartName,
    /// SC7.c: a file part's `filename="…"` (`body.multipart.filename`).
    BodyMultipartFilename,
    /// SC7.c: a file part's `Content-Type` value (`body.multipart.type`).
    BodyMultipartType,
    /// The body of a named multipart part (`body.multipart.value`).
    BodyMultipartValue,
    /// A request header name (`header.name`, `:standard` / `:custom`).
    HeaderName(HeaderClass),
    /// A request header value (`header.value`, `:standard` / `:custom`).
    HeaderValue(HeaderClass),
    /// The `Host` header (`header:Host`), its own address for Host injection.
    HeaderHost,
    /// A cookie name (`cookie.name`).
    CookieName,
    /// A cookie value (`cookie.value`).
    CookieValue,
    /// An arbitrary user-selected range (`custom`).
    Custom,
    /// A decoded JWT claim (`jwt.claim`) — reserved for a plugin detector.
    JwtClaim,
    /// A GraphQL field (`graphql.field`) — reserved for a plugin detector.
    GraphqlField,
    /// A protobuf field (`protobuf.field`) — reserved for a plugin detector.
    ProtobufField,
    /// Any other dotted label a plugin detector emits (`vendor.thing`).
    Plugin(String),
    /// SC4 structural: the request method token (`method`).
    Method,
    /// SC4 structural: an empty point at the end of the path (`path.suffix`).
    PathSuffix,
    /// SC4 structural: an empty point where a new header line goes
    /// (`header.append`).
    HeaderAppend,
    /// SC4 structural: an empty point where a new query parameter goes
    /// (`param.append`).
    ParamAppend,
    /// SC4 structural: an empty point where a new form field goes
    /// (`body.form.append`).
    BodyFormAppend,
    /// SC4 structural: an empty point where a new member of the JSON object
    /// at this json-path goes (`body.json.append`).
    BodyJsonAppend(String),
    /// SC4 structural: a whole JSON value, quotes included, at this
    /// json-path (`body.json.raw`).
    BodyJsonRaw(String),
}

impl Context {
    /// Short label for tables and the Ritual point list.
    pub fn display_label(&self) -> &'static str {
        match self {
            Self::PathSegment | Self::PathFull => "path",
            Self::ParamName => "URL param name",
            Self::ParamValue => "URL param",
            Self::BodyFormName => "body param name",
            Self::BodyFormValue => "body param",
            Self::BodyJsonKey => "JSON key",
            Self::BodyJsonValue(_) => "JSON",
            Self::BodyXmlText => "XML",
            Self::BodyXmlAttr => "XML attr",
            Self::BodyXmlProlog => "XML prolog",
            Self::BodyMultipartName => "multipart name",
            Self::BodyMultipartValue => "multipart",
            Self::BodyMultipartFilename => "file name",
            Self::BodyMultipartType => "file type",
            Self::HeaderName(_) => "header name",
            Self::HeaderValue(_) => "header",
            Self::HeaderHost => "Host",
            Self::CookieName => "cookie name",
            Self::CookieValue => "cookie",
            Self::Custom => "custom",
            Self::JwtClaim => "JWT claim",
            Self::GraphqlField => "GraphQL field",
            Self::ProtobufField => "protobuf field",
            Self::Plugin(_) => "plugin",
            Self::Method => "method",
            Self::PathSuffix => "path suffix",
            Self::HeaderAppend => "new header",
            Self::ParamAppend => "new URL param",
            Self::BodyFormAppend => "new body param",
            Self::BodyJsonAppend(_) => "new JSON member",
            Self::BodyJsonRaw(_) => "JSON raw value",
        }
    }

    /// True for the arbitrary user-selected range.
    pub fn is_custom(&self) -> bool {
        matches!(self, Self::Custom)
    }

    /// True for the SC4 structural contexts that add or reshape structure
    /// (`method`, `path.full`, `path.suffix`, `header.append`,
    /// `param.append`, `body.form.append`, `body.json.append`,
    /// `body.json.raw`) and for the names and keys (`param.name`,
    /// `body.form.name`, `body.json.key`, `header.name`, `cookie.name`).
    /// Their payloads are not values, so a broad query (`param`, `body`,
    /// `header`) never matches them; only the exact label does (engine
    /// decision 3, see [`ContextQuery::matches`]).
    pub fn is_structural(&self) -> bool {
        matches!(
            self,
            Self::Method
                | Self::PathFull
                | Self::PathSuffix
                | Self::HeaderAppend
                | Self::ParamAppend
                | Self::BodyFormAppend
                | Self::BodyJsonAppend(_)
                | Self::BodyJsonRaw(_)
                | Self::BodyXmlProlog
                | Self::ParamName
                | Self::BodyFormName
                | Self::BodyJsonKey
                | Self::HeaderName(_)
                | Self::CookieName
        )
    }

    /// The json-path of a [`Context::BodyJsonValue`] (the value's own path),
    /// or of the object a [`Context::BodyJsonAppend`] /
    /// [`Context::BodyJsonRaw`] point sits in (root `""`), if any.
    pub fn json_path(&self) -> Option<&str> {
        match self {
            Self::BodyJsonValue(path) | Self::BodyJsonAppend(path) | Self::BodyJsonRaw(path) => {
                Some(path)
            }
            _ => None,
        }
    }

    /// The encoding payloads need in this context by default.
    pub fn default_encoding(&self) -> Encoding {
        match self {
            Self::ParamName | Self::ParamValue | Self::BodyFormName | Self::BodyFormValue => {
                Encoding::UrlForm
            }
            Self::CookieName | Self::CookieValue => Encoding::Cookie,
            Self::PathSegment => Encoding::UrlPath,
            // A whole path (or a suffix) keeps its `/` and dots; only what
            // would end the path or split the request line is encoded.
            Self::PathFull | Self::PathSuffix => Encoding::UrlCharsLine(PATH_LINE_CHARS.to_owned()),
            // A method token: nothing that splits the request line.
            Self::Method => Encoding::UrlCharsLine(String::new()),
            Self::HeaderAppend => Encoding::HeaderLine,
            Self::ParamAppend | Self::BodyFormAppend => Encoding::AppendPair {
                name: Vec::new(),
                lead: "&".to_owned(),
            },
            Self::BodyJsonAppend(_) => Encoding::JsonMember { comma: true },
            Self::BodyJsonKey | Self::BodyJsonValue(_) => Encoding::JsonString,
            Self::BodyXmlText | Self::BodyXmlAttr => Encoding::Xml,
            Self::BodyMultipartFilename | Self::BodyMultipartType => Encoding::PartHeader,
            Self::HeaderName(_)
            | Self::HeaderValue(_)
            | Self::HeaderHost
            | Self::BodyXmlProlog
            | Self::BodyMultipartName
            | Self::BodyMultipartValue
            | Self::JwtClaim
            | Self::GraphqlField
            | Self::ProtobufField
            | Self::Plugin(_)
            // A raw JSON value is spliced verbatim (it is body, never head).
            | Self::BodyJsonRaw(_) => Encoding::None,
            Self::Custom => Encoding::url_chars(DEFAULT_URL_ENCODE_CHARS),
        }
    }

    /// The dotted path segments and optional qualifier of this context, the
    /// basis for both [`taxonomy`](Self::taxonomy) and [`ContextQuery`]
    /// matching. The json-path of a JSON value is *not* part of the address
    /// (it is auxiliary addressing, see [`ContextQuery::matches_point`]).
    fn address(&self) -> (Vec<&str>, Option<&str>) {
        match self {
            Self::PathSegment => (vec!["path", "segment"], None),
            Self::PathFull => (vec!["path", "full"], None),
            Self::ParamName => (vec!["param", "name"], None),
            Self::ParamValue => (vec!["param", "value"], None),
            Self::BodyFormName => (vec!["body", "form", "name"], None),
            Self::BodyFormValue => (vec!["body", "form", "value"], None),
            Self::BodyJsonKey => (vec!["body", "json", "key"], None),
            Self::BodyJsonValue(_) => (vec!["body", "json", "value"], None),
            Self::BodyXmlText => (vec!["body", "xml", "text"], None),
            Self::BodyXmlAttr => (vec!["body", "xml", "attr"], None),
            Self::BodyXmlProlog => (vec!["body", "xml", "prolog"], None),
            Self::BodyMultipartName => (vec!["body", "multipart", "name"], None),
            Self::BodyMultipartValue => (vec!["body", "multipart", "value"], None),
            Self::BodyMultipartFilename => (vec!["body", "multipart", "filename"], None),
            Self::BodyMultipartType => (vec!["body", "multipart", "type"], None),
            Self::HeaderName(c) => (vec!["header", "name"], Some(c.qualifier())),
            Self::HeaderValue(c) => (vec!["header", "value"], Some(c.qualifier())),
            Self::HeaderHost => (vec!["header"], Some("Host")),
            Self::CookieName => (vec!["cookie", "name"], None),
            Self::CookieValue => (vec!["cookie", "value"], None),
            Self::Custom => (vec!["custom"], None),
            Self::JwtClaim => (vec!["jwt", "claim"], None),
            Self::GraphqlField => (vec!["graphql", "field"], None),
            Self::ProtobufField => (vec!["protobuf", "field"], None),
            Self::Method => (vec!["method"], None),
            Self::PathSuffix => (vec!["path", "suffix"], None),
            Self::HeaderAppend => (vec!["header", "append"], None),
            Self::ParamAppend => (vec!["param", "append"], None),
            Self::BodyFormAppend => (vec!["body", "form", "append"], None),
            Self::BodyJsonAppend(_) => (vec!["body", "json", "append"], None),
            Self::BodyJsonRaw(_) => (vec!["body", "json", "raw"], None),
            Self::Plugin(label) => {
                let (base, qual) = match label.split_once(':') {
                    Some((b, q)) => (b, Some(q)),
                    None => (label.as_str(), None),
                };
                (base.split('.').filter(|s| !s.is_empty()).collect(), qual)
            }
        }
    }

    /// The canonical dotted taxonomy label, e.g. `header.value:custom`,
    /// `body.json.value`, `header:Host`. The json-path is omitted (it is
    /// auxiliary); use [`json_path`](Self::json_path) for it.
    pub fn taxonomy(&self) -> String {
        let (segments, qualifier) = self.address();
        let mut out = segments.join(".");
        if let Some(q) = qualifier {
            out.push(':');
            out.push_str(q);
        }
        out
    }

    /// Parses a dotted taxonomy label (the inverse of [`taxonomy`](Self::taxonomy))
    /// into a [`Context`], or `None` if the label is not a recognised taxonomy.
    ///
    /// This is the validator a pluggable detector's emitted context is checked
    /// against (spec §5; the Rhai [`InsertionDetector`](crate::plugin::InsertionDetector)
    /// bridge): a label that does not name a valid context is rejected, never
    /// coerced. A [`Context::BodyJsonValue`] parses with an empty json-path (the
    /// path is auxiliary addressing, not part of the label). A well-formed
    /// vendor label (`vendor.thing`, two or more lower-case dotted segments of
    /// `[a-z0-9._-]`, optional `:qualifier`) maps to [`Context::Plugin`]; a
    /// bare or malformed label is `None`.
    pub fn from_taxonomy(label: &str) -> Option<Self> {
        let (base, qualifier) = match label.split_once(':') {
            Some((b, q)) => (b, Some(q)),
            None => (label, None),
        };
        let segments: Vec<&str> = base.split('.').filter(|s| !s.is_empty()).collect();
        match (segments.as_slice(), qualifier) {
            (["path", "segment"], None) => Some(Self::PathSegment),
            (["path", "full"], None) => Some(Self::PathFull),
            (["param", "name"], None) => Some(Self::ParamName),
            (["param", "value"], None) => Some(Self::ParamValue),
            (["body", "form", "name"], None) => Some(Self::BodyFormName),
            (["body", "form", "value"], None) => Some(Self::BodyFormValue),
            (["body", "json", "key"], None) => Some(Self::BodyJsonKey),
            (["body", "json", "value"], None) => Some(Self::BodyJsonValue(String::new())),
            (["body", "xml", "text"], None) => Some(Self::BodyXmlText),
            (["body", "xml", "attr"], None) => Some(Self::BodyXmlAttr),
            (["body", "xml", "prolog"], None) => Some(Self::BodyXmlProlog),
            (["body", "multipart", "name"], None) => Some(Self::BodyMultipartName),
            (["body", "multipart", "value"], None) => Some(Self::BodyMultipartValue),
            (["body", "multipart", "filename"], None) => Some(Self::BodyMultipartFilename),
            (["body", "multipart", "type"], None) => Some(Self::BodyMultipartType),
            (["header", "name"], None | Some("custom")) => {
                Some(Self::HeaderName(HeaderClass::Custom))
            }
            (["header", "name"], Some("standard")) => Some(Self::HeaderName(HeaderClass::Standard)),
            (["header", "value"], None | Some("custom")) => {
                Some(Self::HeaderValue(HeaderClass::Custom))
            }
            (["header", "value"], Some("standard")) => {
                Some(Self::HeaderValue(HeaderClass::Standard))
            }
            (["header"], Some("Host")) => Some(Self::HeaderHost),
            (["cookie", "name"], None) => Some(Self::CookieName),
            (["cookie", "value"], None) => Some(Self::CookieValue),
            (["custom"], None) => Some(Self::Custom),
            (["jwt", "claim"], None) => Some(Self::JwtClaim),
            (["graphql", "field"], None) => Some(Self::GraphqlField),
            (["protobuf", "field"], None) => Some(Self::ProtobufField),
            (["method"], None) => Some(Self::Method),
            (["path", "suffix"], None) => Some(Self::PathSuffix),
            (["header", "append"], None) => Some(Self::HeaderAppend),
            (["param", "append"], None) => Some(Self::ParamAppend),
            (["body", "form", "append"], None) => Some(Self::BodyFormAppend),
            (["body", "json", "append"], None) => Some(Self::BodyJsonAppend(String::new())),
            (["body", "json", "raw"], None) => Some(Self::BodyJsonRaw(String::new())),
            _ => {
                // A vendor detector label (`Context::Plugin`): two or more
                // dotted segments of safe lower-case characters, so a bare word
                // or a label with spaces/control bytes is not a valid context.
                let safe = label.bytes().all(|b| {
                    b.is_ascii_lowercase()
                        || b.is_ascii_digit()
                        || matches!(b, b'.' | b'_' | b'-' | b':')
                });
                if segments.len() >= 2 && safe {
                    Some(Self::Plugin(label.to_owned()))
                } else {
                    None
                }
            }
        }
    }
}

/// A byte range in a request template where payloads go, plus how to encode
/// them. Spans index the template's raw bytes; build requests with
/// [`build_request`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InsertionPoint {
    /// The replaced bytes, half-open, in the template.
    pub span: Span,
    /// The hierarchical context label the range sits in (spec §5 taxonomy).
    pub context: Context,
    /// Display name: the parameter, cookie or header name, `path[n]`, the
    /// JSON key, or `custom@offset`.
    pub name: String,
    /// The template's bytes under `span` (raw, as on the wire). Checked by
    /// [`build_request`] so a point is never applied to a different template.
    pub base_value: Vec<u8>,
    /// How payloads are encoded before insertion.
    pub encoding: Encoding,
}

/// Why a set of insertion points (or one build) was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InsertionError {
    /// A span reaches past the end of the template (or is inverted).
    #[error("insertion point {}..{} is out of bounds for a {len}-byte request", span.start, span.end)]
    OutOfBounds {
        /// The offending span.
        span: Span,
        /// The template length.
        len: usize,
    },
    /// A span edge splits a CRLF pair or a UTF-8 character.
    #[error("insertion point {}..{} splits a character or line break at byte {offset}", span.start, span.end)]
    NotOnBoundary {
        /// The offending span.
        span: Span,
        /// The edge that is not on a boundary.
        offset: usize,
    },
    /// Two points overlap (or two empty points share an offset).
    #[error("insertion point {}..{} overlaps {}..{}", span.start, span.end, previous.start, previous.end)]
    Overlap {
        /// The later point.
        span: Span,
        /// The point it overlaps.
        previous: Span,
    },
    /// Points are not sorted by start offset.
    #[error("insertion points are not sorted: {}..{} comes after {}..{}", span.start, span.end, previous.start, previous.end)]
    Unsorted {
        /// The out-of-order point.
        span: Span,
        /// The point before it.
        previous: Span,
    },
    /// The template's bytes under a point differ from its base value: the
    /// point belongs to another template.
    #[error("insertion point {}..{} does not match the template (edited since it was marked?)", span.start, span.end)]
    StaleTemplate {
        /// The offending span.
        span: Span,
    },
    /// An empty value at the `method` point would leave the request line
    /// without its method (` /a HTTP/1.1`, QA-2631).
    #[error("insertion point {}..{}: the method may not be empty", span.start, span.end)]
    EmptyMethod {
        /// The method point.
        span: Span,
    },
    /// A `header.append` payload names a framing header
    /// (`Content-Length`, `Transfer-Encoding`): refused (SC4 review item 7).
    #[error("insertion point {}..{}: an appended framing header is refused", span.start, span.end)]
    FramingHeader {
        /// The append point.
        span: Span,
    },
    /// Applying the edits failed.
    #[error(transparent)]
    Http(#[from] HttpError),
}

impl InsertionPoint {
    /// A point over `span` in `template`, with the base value taken from the
    /// template. Checks bounds and boundaries.
    pub fn new(
        template: &HttpMessage,
        span: Span,
        context: Context,
        name: impl Into<String>,
        encoding: Encoding,
    ) -> Result<Self, InsertionError> {
        check_span(template.as_bytes(), span)?;
        Ok(Self {
            span,
            context,
            name: name.into(),
            base_value: template.span_bytes(span).to_vec(),
            encoding,
        })
    }

    /// The point for an editor selection (F2 `ctrl+i`). If the selection is
    /// exactly a recognised token (a parameter or cookie value, a header
    /// value, a path segment, a JSON value) the point gets that context, name
    /// and context encoding; otherwise it is [`Context::Custom`] with the
    /// default percent-encoded character set.
    pub fn from_selection(msg: &HttpMessage, span: Span) -> Result<Self, InsertionError> {
        check_span(msg.as_bytes(), span)?;
        let (context, name, encoding) = classify_selection(msg, span).unwrap_or_else(|| {
            (
                Context::Custom,
                format!("custom@{}", span.start),
                Context::Custom.default_encoding(),
            )
        });
        Self::new(msg, span, context, name, encoding)
    }

    /// `payload` encoded for this point.
    pub fn encode(&self, payload: &[u8]) -> Vec<u8> {
        self.encoding.apply(payload)
    }

    /// True if the template still holds this point's base value.
    pub fn matches(&self, template: &HttpMessage) -> bool {
        self.span
            .get(template.as_bytes())
            .is_some_and(|b| b == self.base_value.as_slice())
    }
}

/// A parsed taxonomy query: the dotted label a check declares in its
/// `contexts = [...]`, and the addressing scheme `rewrite.point` uses (spec
/// §5/§6). Matching is **hierarchical**: a shorter query is a broader match.
///
/// - `param.value` matches every query-parameter value.
/// - `header.value` matches any header value; `header.value:custom` only a
///   custom header; `header:Host` only the Host header.
/// - `body.json` matches both keys and values; `body.json.value` only values.
/// - `body.form.csrf` (via [`matches_point`](Self::matches_point)) addresses
///   the form field *named* `csrf` — the `rewrite.point` by-name addressing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextQuery {
    segments: Vec<String>,
    qualifier: Option<String>,
}

impl ContextQuery {
    /// Parses a dotted taxonomy label (`header.value:custom`, `header:Host`,
    /// `body.json.value`). Empty segments are ignored; an unparsable string
    /// yields a query that matches nothing meaningful.
    pub fn parse(label: &str) -> Self {
        let (base, qualifier) = match label.split_once(':') {
            Some((b, q)) => (b, Some(q.to_owned())),
            None => (label, None),
        };
        let segments = base
            .split('.')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        Self {
            segments,
            qualifier,
        }
    }

    /// True if this query matches `context` (the dropdown join / `contexts ∩
    /// point.context`): the query's segments are a prefix of the context's,
    /// and — if the query names a qualifier — the context's qualifier equals
    /// it. A query with no qualifier matches any qualifier (broad).
    ///
    /// A structural context ([`Context::is_structural`]) is matched only by
    /// its full label: a value check (`param`, `header`, `body.json`) is
    /// never offered where its payload would become a header line, a
    /// `name=value` pair or a JSON member.
    pub fn matches(&self, context: &Context) -> bool {
        let (segments, qualifier) = context.address();
        if self.segments.len() > segments.len()
            || (context.is_structural() && self.segments.len() != segments.len())
        {
            return false;
        }
        if !self
            .segments
            .iter()
            .zip(&segments)
            .all(|(q, c)| q.eq_ignore_ascii_case(c))
        {
            return false;
        }
        match &self.qualifier {
            None => true,
            Some(q) => qualifier.is_some_and(|c| q.eq_ignore_ascii_case(c)),
        }
    }

    /// [`matches`](Self::matches), plus by-name addressing: a query one level
    /// deeper than the point's context whose trailing segment equals the
    /// point's name (`body.form.csrf` → the form value named `csrf`). This is
    /// the `rewrite.point` addressing that patches a captured token into a
    /// specific field (spec §6).
    pub fn matches_point(&self, point: &InsertionPoint) -> bool {
        if self.matches(&point.context) {
            return true;
        }
        if point.context.is_structural() {
            return false; // a structural point is addressed by its label only
        }
        let (segments, qualifier) = point.context.address();
        if segments.len() < 2 {
            return false; // no value leaf to replace with a name
        }
        if let Some(q) = &self.qualifier {
            if !qualifier.is_some_and(|c| q.eq_ignore_ascii_case(c)) {
                return false;
            }
        }
        let Some((name, head)) = self.segments.split_last() else {
            return false;
        };
        if head.len() != segments.len() - 1 {
            return false;
        }
        head.iter()
            .zip(&segments)
            .all(|(q, c)| q.eq_ignore_ascii_case(c))
            && name.eq_ignore_ascii_case(&point.name)
    }
}

/// True if any of `queries` matches `context` — the scanner dropdown's
/// `checks whose contexts ∩ the point's context` join (spec §5). Parses each
/// query label; build [`ContextQuery`]s once with [`ContextQuery::parse`] if
/// matching many points.
pub fn contexts_match<I, S>(queries: I, context: &Context) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    queries
        .into_iter()
        .any(|q| ContextQuery::parse(q.as_ref()).matches(context))
}

/// What a selection that exactly covers a token is.
fn classify_selection(msg: &HttpMessage, span: Span) -> Option<(Context, String, Encoding)> {
    if span.is_empty() {
        return None;
    }
    let token = msg
        .tokens()
        .iter()
        .chain(&msg.body_tokens().selectable)
        .find(|t| t.span == span)?;
    // Headers included: a selected header value keeps its discovered context.
    let found = discover_with(
        msg,
        DiscoverOptions {
            headers: true,
            host: false,
            structural: false,
        },
    )
    .points
    .into_iter()
    .find(|p| p.span == span)
    .map(|p| (p.context, p.name, p.encoding));
    if found.is_some() {
        return found;
    }
    // Recognised token that discovery skips (e.g. the Host header or a
    // chunked body): keep the context, use its default encoding.
    let header = msg.headers().iter().find(|h| h.value == span);
    let context = match token.kind {
        TokenKind::QueryParamValue => Context::ParamValue,
        TokenKind::BodyParamValue => Context::BodyFormValue,
        TokenKind::CookieValue => Context::CookieValue,
        TokenKind::HeaderValue => match header {
            // Host is its own address (`header:Host`) for Host injection.
            Some(h) if msg.span_bytes(h.name).eq_ignore_ascii_case(b"host") => Context::HeaderHost,
            Some(h) => Context::HeaderValue(HeaderClass::classify(msg.span_bytes(h.name))),
            None => Context::HeaderValue(HeaderClass::Custom),
        },
        TokenKind::PathSegment => Context::PathSegment,
        _ => return None,
    };
    let name = header.map_or_else(
        || format!("{}@{}", context.display_label(), span.start),
        |h| String::from_utf8_lossy(msg.span_bytes(h.name)).into_owned(),
    );
    let encoding = context.default_encoding();
    Some((context, name, encoding))
}

/// A validated, sorted, non-overlapping set of insertion points for one
/// template.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize)]
pub struct InsertionPoints {
    points: Vec<InsertionPoint>,
}

impl InsertionPoints {
    /// Sorts `points` by span and validates them against `template` (bounds,
    /// boundaries, overlap, base values).
    pub fn new(
        template: &HttpMessage,
        mut points: Vec<InsertionPoint>,
    ) -> Result<Self, InsertionError> {
        points.sort_by_key(|p| (p.span.start, p.span.end));
        validate(
            template.as_bytes(),
            &points.iter().map(|p| p.span).collect::<Vec<_>>(),
        )?;
        if let Some(p) = points.iter().find(|p| !p.matches(template)) {
            return Err(InsertionError::StaleTemplate { span: p.span });
        }
        Ok(Self { points })
    }

    /// An empty set.
    pub fn empty() -> Self {
        Self::default()
    }

    /// The points, sorted by start.
    pub fn as_slice(&self) -> &[InsertionPoint] {
        &self.points
    }

    /// Number of points.
    pub fn len(&self) -> usize {
        self.points.len()
    }

    /// True if there are no points.
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Point `i`, in span order.
    pub fn get(&self, i: usize) -> Option<&InsertionPoint> {
        self.points.get(i)
    }

    /// Adds a point, keeping the set valid (rejects overlaps).
    pub fn insert(
        &mut self,
        template: &HttpMessage,
        point: InsertionPoint,
    ) -> Result<usize, InsertionError> {
        let mut next = self.points.clone();
        next.push(point);
        let span = next.last().map(|p| p.span).unwrap_or_default();
        *self = Self::new(template, next)?;
        Ok(self
            .points
            .iter()
            .position(|p| p.span == span)
            .unwrap_or_default())
    }

    /// Removes and returns point `i`.
    pub fn remove(&mut self, i: usize) -> Option<InsertionPoint> {
        (i < self.points.len()).then(|| self.points.remove(i))
    }

    /// Removes every point.
    pub fn clear(&mut self) {
        self.points.clear();
    }

    /// Iterates the points.
    pub fn iter(&self) -> std::slice::Iter<'_, InsertionPoint> {
        self.points.iter()
    }
}

impl<'a> IntoIterator for &'a InsertionPoints {
    type Item = &'a InsertionPoint;
    type IntoIter = std::slice::Iter<'a, InsertionPoint>;
    fn into_iter(self) -> Self::IntoIter {
        self.points.iter()
    }
}

/// Validates raw spans against a buffer: each in bounds and on a boundary,
/// sorted by start, and pairwise non-overlapping (adjacent is fine; two empty
/// spans at one offset, or an empty span strictly inside another, are not).
pub fn validate(buf: &[u8], spans: &[Span]) -> Result<(), InsertionError> {
    let mut prev: Option<Span> = None;
    for &span in spans {
        check_span(buf, span)?;
        if let Some(p) = prev {
            if span.start < p.start {
                return Err(InsertionError::Unsorted { span, previous: p });
            }
            let overlaps = span.start < p.end || (span.start == p.start && span.end == p.end);
            if overlaps {
                return Err(InsertionError::Overlap { span, previous: p });
            }
        }
        prev = Some(span);
    }
    Ok(())
}

/// Bounds and boundary check for one span.
fn check_span(buf: &[u8], span: Span) -> Result<(), InsertionError> {
    if span.start > span.end || span.end > buf.len() {
        return Err(InsertionError::OutOfBounds {
            span,
            len: buf.len(),
        });
    }
    for offset in [span.start, span.end] {
        if !is_boundary(buf, offset) {
            return Err(InsertionError::NotOnBoundary { span, offset });
        }
    }
    Ok(())
}

/// True unless `offset` falls between the CR and LF of a CRLF pair or inside
/// a well-formed UTF-8 multi-byte sequence. Invalid UTF-8 is per byte (the
/// editor shows it as `\xNN`), so every offset in it is a boundary.
pub fn is_boundary(buf: &[u8], offset: usize) -> bool {
    if offset == 0 || offset >= buf.len() {
        return offset <= buf.len();
    }
    let at = |i: usize| buf.get(i).copied().unwrap_or(0);
    if at(offset - 1) == b'\r' && at(offset) == b'\n' {
        return false;
    }
    if at(offset) & 0xC0 != 0x80 {
        return true;
    }
    // `offset` holds a continuation byte: find a lead byte up to 3 back
    // whose well-formed sequence spans `offset`.
    for back in 1..=3usize {
        let Some(start) = offset.checked_sub(back) else {
            break;
        };
        let lead = at(start);
        if lead & 0xC0 == 0x80 {
            continue;
        }
        let width = match lead {
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => return true,
        };
        return !(start + width > offset
            && buf
                .get(start..start + width)
                .is_some_and(|s| std::str::from_utf8(s).is_ok()));
    }
    true
}

/// Options for [`build_request`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BuildOptions {
    /// Rewrite `Content-Length` to the new body length afterwards (C5:
    /// opt-in, never automatic).
    pub update_content_length: bool,
}

/// Builds a request from `template` with each point's bytes replaced by its
/// encoded payload, in one pass. Points not listed keep their base value.
/// Every point must match `template` (see [`InsertionPoint::matches`]) and
/// the points must not overlap.
pub fn build_request(
    template: &HttpMessage,
    assignments: &[(&InsertionPoint, &[u8])],
    options: BuildOptions,
) -> Result<HttpMessage, InsertionError> {
    let mut edits = Vec::with_capacity(assignments.len());
    for (point, payload) in assignments {
        check_span(template.as_bytes(), point.span)?;
        if !point.matches(template) {
            return Err(InsertionError::StaleTemplate { span: point.span });
        }
        let encoded = point.encode(payload);
        if matches!(point.context, Context::Method) && encoded.is_empty() {
            return Err(InsertionError::EmptyMethod { span: point.span });
        }
        if matches!(point.encoding, Encoding::HeaderLine) && names_framing_header(payload) {
            return Err(InsertionError::FramingHeader { span: point.span });
        }
        edits.push((point.span, encoded));
    }
    let mut spans: Vec<Span> = edits.iter().map(|(s, _)| *s).collect();
    spans.sort_by_key(|s| (s.start, s.end));
    validate(template.as_bytes(), &spans)?;
    let mut out = template.clone();
    out.replace_spans(edits)?;
    if options.update_content_length {
        out = out.with_updated_content_length()?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod sc4_tests;
