//! Body content detection and span-exact body structure (checklist C2).
//!
//! [`detect`] decides what a body *is* — JSON, HTML, XML, form, multipart,
//! JavaScript, CSS, plain text, binary or empty — from `Content-Type` first
//! and structural sniffing of a bounded prefix second, recording both and any
//! disagreement between them (JSON served as `text/html` is interesting).
//!
//! [`tokenize`] then produces [`BodyTokens`] for the detected kind:
//!
//! * [`BodyTokens::tokens`]: lexical tokens for highlighting (C3), sorted and
//!   non-overlapping, absolute offsets into the raw message buffer. Bytes not
//!   covered by any token are plain body text.
//! * [`BodyTokens::selectable`]: semantic [`Token`]s for token-aware
//!   selection (E1), e.g. a JSON key without its quotes or a whole JSON
//!   object. These may nest.
//!
//! Neither step decodes anything: a `Content-Encoding`d body is reported as
//! such and left untokenized so the viewer can show hex or offer the decoded
//! view ([`super::decode`]). A `chunked` JSON/HTML/XML body with well-formed
//! framing is tokenized over its chunk data and every token is mapped back
//! to raw offsets: highlighting tokens that straddle a chunk boundary are
//! split around the chunk-size line, selectable tokens that straddle one are
//! dropped (a selection must be one raw span). Other chunked bodies (forms,
//! multipart, broken framing) are skipped with [`SkipReason::Chunked`].
//! Both steps are linear in the body length, never panic, and are bounded by
//! [`BodyLimits`]: sniffing reads at most `sniff_bytes`, and bodies larger
//! than `max_tokenize_bytes` are not tokenized at all (the status says so).

mod detect;
mod json;
mod markup;

pub use detect::{detect, detect_with};

use super::multipart::{parse_multipart, Multipart};
use super::parse::{parse_params, trim_line_breaks, BodyParamFormat, ParsedMessage};
use super::span::Span;
use super::token::{Token, TokenKind};

/// Default number of body bytes inspected when sniffing (8 KiB).
pub const DEFAULT_SNIFF_BYTES: usize = 8 * 1024;
/// Default largest body that gets fine-grained tokens (2 MiB).
pub const DEFAULT_MAX_TOKENIZE_BYTES: usize = 2 * 1024 * 1024;

/// Work bounds for detection and tokenizing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BodyLimits {
    /// How many leading body bytes sniffing may inspect.
    pub sniff_bytes: usize,
    /// Bodies longer than this are not tokenized.
    pub max_tokenize_bytes: usize,
}

impl Default for BodyLimits {
    fn default() -> Self {
        Self {
            sniff_bytes: DEFAULT_SNIFF_BYTES,
            max_tokenize_bytes: DEFAULT_MAX_TOKENIZE_BYTES,
        }
    }
}

/// What a body contains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BodyKind {
    /// No body bytes.
    Empty,
    /// JSON (including `+json` media types and NDJSON).
    Json,
    /// HTML or XHTML.
    Html,
    /// XML (including `+xml` media types such as SVG).
    Xml,
    /// `application/x-www-form-urlencoded`.
    FormUrlEncoded,
    /// `multipart/*`.
    Multipart {
        /// The boundary value, quotes excluded: in the `Content-Type` header
        /// when declared, in the body's first line when sniffed.
        boundary: Option<Span>,
    },
    /// JavaScript.
    JavaScript,
    /// CSS.
    Css,
    /// Text with no recognised structure.
    PlainText,
    /// Non-text bytes.
    Binary(BinaryKind),
}

impl BodyKind {
    /// True for every kind except [`BodyKind::Binary`] (and `Empty`, which
    /// is trivially text).
    pub const fn is_text(&self) -> bool {
        !matches!(self, Self::Binary(_))
    }

    /// True if both are the same kind, ignoring boundaries and binary
    /// sub-kinds.
    pub fn same_family(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

/// Sub-classification of binary bodies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinaryKind {
    /// `image/*` or an image signature (PNG, JPEG, GIF, WebP, ICO).
    Image,
    /// `font/*` or a font signature (WOFF, WOFF2, OpenType, TrueType).
    Font,
    /// `audio/*`, `video/*` or a media signature.
    Media,
    /// Anything else (archives, PDFs, `application/octet-stream`, protobuf …).
    Other,
}

/// Where the reported [`Detection::kind`] came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DetectionSource {
    /// `Content-Type` only (sniffing was skipped, inconclusive or disagreed).
    ContentType,
    /// Sniffing only (no usable `Content-Type`).
    Sniffed,
    /// `Content-Type` and sniffing agree.
    Both,
}

/// A `Content-Encoding` coding.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ContentCoding {
    /// `gzip` / `x-gzip`.
    Gzip,
    /// `deflate`.
    Deflate,
    /// `br` (Brotli).
    Brotli,
    /// `zstd`.
    Zstd,
    /// `compress` / `x-compress`.
    Compress,
    /// Any other coding, lowercased.
    Other(String),
}

/// A byte-order mark at the start of the body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bom {
    /// `EF BB BF`.
    Utf8,
    /// `FF FE`.
    Utf16Le,
    /// `FE FF`.
    Utf16Be,
    /// `FF FE 00 00`.
    Utf32Le,
    /// `00 00 FE FF`.
    Utf32Be,
}

impl Bom {
    /// Length of the mark in bytes.
    pub const fn byte_len(self) -> usize {
        match self {
            Self::Utf8 => 3,
            Self::Utf16Le | Self::Utf16Be => 2,
            Self::Utf32Le | Self::Utf32Be => 4,
        }
    }

    /// True for UTF-16/32 marks: the body is not ASCII-compatible, so the
    /// byte-oriented tokenizers do not apply.
    pub const fn is_wide(self) -> bool {
        !matches!(self, Self::Utf8)
    }
}

/// The result of body content detection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detection {
    /// The kind to display: the declared kind when there is one, else the
    /// sniffed kind.
    pub kind: BodyKind,
    /// Where `kind` came from.
    pub source: DetectionSource,
    /// The kind implied by `Content-Type`, if it names a known type.
    pub declared: Option<BodyKind>,
    /// The kind sniffed from the body prefix; `None` when sniffing was
    /// skipped (encoded or chunked body with a declared type).
    pub sniffed: Option<BodyKind>,
    /// True if `declared` and `sniffed` disagree in a way worth flagging
    /// (e.g. JSON served as `text/html`, HTML served as `application/json`,
    /// binary served as text).
    pub mismatch: bool,
    /// The `Content-Type` media type, lowercased, without parameters.
    pub media_type: Option<String>,
    /// The `charset` parameter of `Content-Type`, lowercased, unquoted.
    pub charset: Option<String>,
    /// `Content-Encoding` codings in header order (`identity` omitted).
    /// Non-empty means the body bytes are encoded and were not decoded.
    pub content_encoding: Vec<ContentCoding>,
    /// True if `Transfer-Encoding` includes `chunked` (body bytes still
    /// carry chunk framing).
    pub chunked: bool,
    /// A byte-order mark at the start of the body.
    pub bom: Option<Bom>,
}

impl Detection {
    /// True if the body bytes are content-encoded (gzip, br, …).
    pub fn is_encoded(&self) -> bool {
        !self.content_encoding.is_empty()
    }
}

/// Lexical class of a [`BodyToken`], for highlighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BodyTokenKind {
    /// JSON object key, quotes included.
    JsonKey,
    /// JSON string value, quotes included.
    JsonString,
    /// JSON number.
    JsonNumber,
    /// `true`, `false` or `null`.
    JsonLiteral,
    /// `{ } [ ] : ,`.
    JsonPunctuation,
    /// Bytes that are not valid JSON (barewords, stray characters).
    JsonInvalid,
    /// `<`, `</`, `>`, `/>` and `=` in tags.
    MarkupPunctuation,
    /// Tag name.
    MarkupTagName,
    /// Attribute name.
    MarkupAttrName,
    /// Attribute value, quotes included.
    MarkupAttrValue,
    /// Text between tags (whitespace-only runs are not emitted).
    MarkupText,
    /// `<!-- … -->`.
    MarkupComment,
    /// `<![CDATA[ … ]]>`.
    MarkupCData,
    /// `<!DOCTYPE …>`, `<?xml …?>` and other declarations.
    MarkupDeclaration,
    /// Url-encoded parameter name.
    FormName,
    /// Url-encoded parameter value.
    FormValue,
    /// `=` and `&` in a url-encoded body.
    FormDelimiter,
    /// A multipart delimiter line.
    MultipartBoundary,
    /// A part header name.
    PartHeaderName,
    /// `:` and surrounding whitespace in a part header.
    PartHeaderSeparator,
    /// A part header value (outside `name`/`filename` values).
    PartHeaderValue,
    /// The `name="…"` / `filename="…"` value in a part header, quotes
    /// excluded.
    PartParamValue,
    /// A part body.
    PartBody,
}

/// One highlighting token: a lexical class and its exact span.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BodyToken {
    /// What the bytes are.
    pub kind: BodyTokenKind,
    /// Where they are in the raw message buffer (never empty).
    pub span: Span,
}

/// Why a body was not tokenized although its kind has a tokenizer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SkipReason {
    /// The body exceeds [`BodyLimits::max_tokenize_bytes`].
    TooLarge {
        /// Body length in bytes.
        len: usize,
        /// The configured limit.
        limit: usize,
    },
    /// The body is content-encoded; decode it first.
    Encoded,
    /// The body carries `Transfer-Encoding: chunked` framing that is broken,
    /// or a kind (form, multipart) not tokenized across chunks; the
    /// de-chunked view is [`crate::http::decode::decode_body`].
    Chunked,
    /// The body starts with a UTF-16/32 byte-order mark.
    WideCharset,
}

/// Outcome of tokenizing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenizeStatus {
    /// Tokens were produced for the detected kind.
    Tokenized,
    /// The kind has no structural tokenizer (plain text, JavaScript, CSS,
    /// binary, empty, or multipart without a usable boundary).
    Unstructured,
    /// Tokenizing was skipped; show plain text or hex.
    Skipped(SkipReason),
}

/// Span-exact structure of a message body. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyTokens {
    /// The detection the tokenizer was chosen from.
    pub detection: Detection,
    /// Whether tokens were produced.
    pub status: TokenizeStatus,
    /// Highlighting tokens: sorted by start, non-overlapping, non-empty,
    /// inside the body span.
    pub tokens: Vec<BodyToken>,
    /// Selection tokens beyond [`HttpMessage::tokens`](super::HttpMessage::tokens):
    /// sorted by start (outer before inner at equal starts); may nest.
    pub selectable: Vec<Token>,
    /// The multipart structure, when the body is multipart (whether parsed
    /// from the declared boundary or a sniffed one).
    pub multipart: Option<Multipart>,
}

/// Collects tokens, dropping empty spans.
#[derive(Debug, Default)]
pub(crate) struct Sink {
    pub tokens: Vec<BodyToken>,
    pub selectable: Vec<Token>,
}

impl Sink {
    pub(crate) fn tok(&mut self, kind: BodyTokenKind, span: Span) {
        if !span.is_empty() {
            self.tokens.push(BodyToken { kind, span });
        }
    }

    pub(crate) fn sel(&mut self, kind: TokenKind, span: Span) {
        if !span.is_empty() {
            self.selectable.push(Token { kind, span });
        }
    }
}

/// Highlighting tokens of `text` as a whole markup document (HTML when
/// `html`, else XML): the editor's tokenizer over a standalone buffer
/// (R4 `html.source`, spans are offsets into `text`). Linear time.
pub fn markup_tokens(text: &[u8], html: bool) -> Vec<BodyToken> {
    let mut sink = Sink::default();
    markup::tokenize(text, Span::new(0, text.len()), html, &mut sink);
    sink.tokens
}

/// Tokenizes the body of `p` (parsed from `buf`) according to `detection`.
pub fn tokenize(
    buf: &[u8],
    p: &ParsedMessage,
    detection: Detection,
    limits: &BodyLimits,
) -> BodyTokens {
    let body = p.body;
    let mut out = BodyTokens {
        detection,
        status: TokenizeStatus::Unstructured,
        tokens: Vec::new(),
        selectable: Vec::new(),
        multipart: None,
    };
    let kind = out.detection.kind;
    let structured = matches!(
        kind,
        BodyKind::Json
            | BodyKind::Html
            | BodyKind::Xml
            | BodyKind::FormUrlEncoded
            | BodyKind::Multipart { .. }
    );
    if !structured {
        return out;
    }
    if out.detection.is_encoded() {
        out.status = TokenizeStatus::Skipped(SkipReason::Encoded);
        return out;
    }
    if out.detection.bom.is_some_and(Bom::is_wide) {
        out.status = TokenizeStatus::Skipped(SkipReason::WideCharset);
        return out;
    }
    if body.len() > limits.max_tokenize_bytes {
        out.status = TokenizeStatus::Skipped(SkipReason::TooLarge {
            len: body.len(),
            limit: limits.max_tokenize_bytes,
        });
        return out;
    }
    if out.detection.chunked {
        return tokenize_chunked(buf, body, out);
    }
    let mut sink = Sink::default();
    match kind {
        BodyKind::Json => json::tokenize(buf, body, &mut sink),
        BodyKind::Html => markup::tokenize(buf, body, true, &mut sink),
        BodyKind::Xml => markup::tokenize(buf, body, false, &mut sink),
        BodyKind::FormUrlEncoded => {
            // As the declared form (QA-35): a trailing line break is not
            // part of the last value, sniffed or not.
            let (params, seps) = parse_params(buf, trim_line_breaks(buf, body), b'&', false);
            let already = p.body_param_format == Some(BodyParamFormat::UrlEncoded);
            for prm in &params {
                sink.tok(BodyTokenKind::FormName, prm.name);
                if let Some(eq) = prm.eq {
                    sink.tok(BodyTokenKind::FormDelimiter, eq);
                }
                if let Some(v) = prm.value {
                    sink.tok(BodyTokenKind::FormValue, v);
                }
                if !already {
                    sink.sel(TokenKind::BodyParamName, prm.name);
                    if let Some(v) = prm.value {
                        sink.sel(TokenKind::BodyParamValue, v);
                    }
                }
            }
            for s in seps {
                sink.tok(BodyTokenKind::FormDelimiter, s);
            }
        }
        BodyKind::Multipart { boundary } => {
            let mp = match &p.multipart {
                Some(mp) => Some(mp.clone()),
                None => {
                    let mp = boundary
                        .or_else(|| detect::sniff_boundary(buf, body))
                        .and_then(|b| parse_multipart(buf, body, b));
                    if let Some(mp) = &mp {
                        for prm in mp.params() {
                            sink.sel(TokenKind::BodyParamName, prm.name);
                            if let Some(v) = prm.value {
                                sink.sel(TokenKind::BodyParamValue, v);
                            }
                        }
                        for (k, s) in mp.extra_tokens() {
                            sink.sel(k, s);
                        }
                    }
                    mp
                }
            };
            let Some(mp) = mp else {
                return out;
            };
            multipart_tokens(&mp, &mut sink);
            out.multipart = Some(mp);
        }
        _ => {}
    }
    sink.tokens.sort_by_key(|t| t.span.start);
    sink.selectable
        .sort_by_key(|t| (t.span.start, std::cmp::Reverse(t.span.end)));
    out.tokens = sink.tokens;
    out.selectable = sink.selectable;
    out.status = TokenizeStatus::Tokenized;
    out
}

/// Tokenizes a chunked JSON/HTML/XML body over its de-chunked data and maps
/// the tokens back to raw offsets (see the [module docs](self)). Linear in
/// the body length; the caller has already applied the size limit.
fn tokenize_chunked(buf: &[u8], body: Span, mut out: BodyTokens) -> BodyTokens {
    let kind = out.detection.kind;
    let spans = match kind {
        BodyKind::Json | BodyKind::Html | BodyKind::Xml => {
            super::decode::chunk_data_spans(buf, body)
        }
        _ => None,
    };
    let Some(spans) = spans else {
        out.status = TokenizeStatus::Skipped(SkipReason::Chunked);
        return out;
    };
    let mut data = Vec::with_capacity(spans.iter().map(Span::len).sum());
    for s in &spans {
        data.extend_from_slice(s.slice(buf));
    }
    let whole = Span::new(0, data.len());
    let mut sink = Sink::default();
    match kind {
        BodyKind::Json => json::tokenize(&data, whole, &mut sink),
        BodyKind::Html => markup::tokenize(&data, whole, true, &mut sink),
        _ => markup::tokenize(&data, whole, false, &mut sink),
    }
    let map = ChunkMap::new(&spans);
    sink.tokens.sort_by_key(|t| t.span.start);
    for t in &sink.tokens {
        map.pieces(t.span, |span| {
            out.tokens.push(BodyToken { kind: t.kind, span });
        });
    }
    sink.selectable
        .sort_by_key(|t| (t.span.start, std::cmp::Reverse(t.span.end)));
    out.selectable = sink
        .selectable
        .iter()
        .filter_map(|t| map.whole(t.span).map(|span| Token { kind: t.kind, span }))
        .collect();
    out.status = TokenizeStatus::Tokenized;
    out
}

/// Maps offsets in concatenated chunk data back to raw-buffer spans.
struct ChunkMap<'a> {
    spans: &'a [Span],
    /// `starts[i]`: offset of `spans[i]`'s first byte in the data.
    starts: Vec<usize>,
}

impl<'a> ChunkMap<'a> {
    fn new(spans: &'a [Span]) -> Self {
        let mut at = 0;
        let starts = spans
            .iter()
            .map(|s| {
                let start = at;
                at += s.len();
                start
            })
            .collect();
        Self { spans, starts }
    }

    /// Index of the chunk holding data offset `x`.
    fn chunk(&self, x: usize) -> Option<usize> {
        self.starts.partition_point(|&s| s <= x).checked_sub(1)
    }

    /// Calls `f` with the raw span of each piece of the data span `d`, one
    /// per chunk it touches, in order.
    fn pieces(&self, d: Span, mut f: impl FnMut(Span)) {
        let mut x = d.start;
        let Some(mut i) = self.chunk(x) else {
            return;
        };
        while x < d.end {
            let (Some(raw), Some(&start)) = (self.spans.get(i), self.starts.get(i)) else {
                return;
            };
            let end = d.end.min(start + raw.len());
            if end > x {
                f(Span::new(
                    raw.start + (x - start),
                    raw.start + (end - start),
                ));
            }
            x = end;
            i += 1;
        }
    }

    /// The raw span of the data span `d` if it lies within one chunk.
    fn whole(&self, d: Span) -> Option<Span> {
        let i = self.chunk(d.start)?;
        let raw = self.spans.get(i)?;
        let start = *self.starts.get(i)?;
        (d.end <= start + raw.len())
            .then(|| Span::new(raw.start + (d.start - start), raw.start + (d.end - start)))
    }
}

fn multipart_tokens(mp: &Multipart, sink: &mut Sink) {
    for &d in &mp.delimiters {
        sink.tok(BodyTokenKind::MultipartBoundary, d);
    }
    for part in &mp.parts {
        let mut params: Vec<Span> = part.name.into_iter().chain(part.filename).collect();
        params.sort();
        for h in &part.headers {
            sink.tok(BodyTokenKind::PartHeaderName, h.name);
            if let Some(sep) = h.separator {
                sink.tok(BodyTokenKind::PartHeaderSeparator, sep);
            }
            // Split the value around any name/filename values inside it so
            // highlighting tokens never overlap.
            let mut pos = h.value.start;
            for &prm in params.iter().filter(|s| h.value.encloses(**s)) {
                if prm.start < pos {
                    continue;
                }
                sink.tok(BodyTokenKind::PartHeaderValue, Span::new(pos, prm.start));
                sink.tok(BodyTokenKind::PartParamValue, prm);
                pos = prm.end;
            }
            sink.tok(BodyTokenKind::PartHeaderValue, Span::new(pos, h.value.end));
        }
        sink.tok(BodyTokenKind::PartBody, part.body);
    }
}

#[cfg(test)]
mod qa_tests;
#[cfg(test)]
mod tests;
