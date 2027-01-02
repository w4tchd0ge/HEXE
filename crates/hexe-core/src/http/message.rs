//! The raw-bytes-authoritative [`HttpMessage`].

use std::borrow::Cow;
use std::fmt;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, OnceLock};

use bytes::Bytes;

use super::body::{self, BodyLimits, BodyTokens, Detection};
use super::parse::{
    parse, Cookie, Header, HttpVersion, LineEnding, MessageKind, Param, ParsedMessage, RequestLine,
    SetCookie, StatusLine,
};
use super::span::Span;
use super::token::{Region, Token};
use super::HttpError;

/// One HTTP request or response, stored as the exact bytes seen or sent.
///
/// The raw buffer is the message; everything else is a view. Parsed fields are
/// computed lazily on first access, cached, and carry [`Span`]s back into the
/// buffer. Every mutation rewrites the bytes and drops the cache. Parsing
/// never fails: arbitrary bytes produce a best-effort, in-bounds view.
///
/// HTTP/2 messages use the same type: their text is synthesised HTTP/1-style
/// (see [`HttpMessage::h2_request`]) and the start-line names `HTTP/2`, which
/// tells the wire layer to frame it as HTTP/2 rather than send it verbatim.
#[derive(Clone)]
pub struct HttpMessage {
    kind: MessageKind,
    raw: Bytes,
    parsed: OnceLock<Arc<ParsedMessage>>,
    limits: BodyLimits,
    detection: OnceLock<Arc<Detection>>,
    body_tokens: OnceLock<Arc<BodyTokens>>,
    /// The body bytes are a decoded view (playtest E6): the head still
    /// names the codings the wire carried, the body no longer has them.
    decoded_body: bool,
    /// Only the first bytes of a longer message ([`Self::first_bytes`]).
    cut: bool,
    /// What the user wrote ([`typed`](super::typed)); nothing by default.
    pub(super) typed: Vec<Span>,
}

impl fmt::Debug for HttpMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpMessage")
            .field("kind", &self.kind)
            .field("len", &self.raw.len())
            .field(
                "start_line",
                &self.span_text(self.parsed().start_line.content),
            )
            .finish()
    }
}

impl PartialEq for HttpMessage {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind && self.raw == other.raw
    }
}

impl Eq for HttpMessage {}

impl HttpMessage {
    /// Wraps raw bytes as a message of the given kind.
    pub fn new(kind: MessageKind, raw: impl Into<Bytes>) -> Self {
        Self {
            kind,
            raw: raw.into(),
            parsed: OnceLock::new(),
            limits: BodyLimits::default(),
            detection: OnceLock::new(),
            body_tokens: OnceLock::new(),
            decoded_body: false,
            cut: false,
            typed: Vec::new(),
        }
    }

    /// At most the first `limit` bytes, sharing the buffer: what a viewer
    /// that shows part of a long message holds. A shorter message is
    /// returned as it is; a part says so ([`Self::is_cut`]), so that a
    /// reader does not take the viewer's end for the message's.
    pub fn first_bytes(&self, limit: usize) -> Self {
        if self.raw.len() <= limit {
            return self.clone();
        }
        let mut out = Self::new(self.kind, self.raw.slice(..limit));
        out.decoded_body = self.decoded_body;
        out.cut = true;
        out
    }

    /// True for a viewer's part of a longer message
    /// ([`Self::first_bytes`]).
    pub fn is_cut(&self) -> bool {
        self.cut
    }

    /// Marks the message as a **decoded view** (playtest E6,
    /// [`decode::decoded_view`](super::decode::decoded_view)): its head is
    /// as received, its body has the transfer and content codings undone.
    /// Body detection then reads the body as it is, whatever
    /// `Content-Encoding` and `Transfer-Encoding` say. A view for a reader,
    /// never bytes to send or store.
    pub fn with_decoded_body(mut self) -> Self {
        self.decoded_body = true;
        self.detection = OnceLock::new();
        self.body_tokens = OnceLock::new();
        self
    }

    /// True for a decoded view ([`Self::with_decoded_body`]): the bytes
    /// differ from the ones on the wire.
    pub fn body_is_decoded(&self) -> bool {
        self.decoded_body
    }

    /// Wraps raw bytes as a request.
    pub fn request(raw: impl Into<Bytes>) -> Self {
        Self::new(MessageKind::Request, raw)
    }

    /// Wraps raw bytes as a response.
    pub fn response(raw: impl Into<Bytes>) -> Self {
        Self::new(MessageKind::Response, raw)
    }

    /// Wraps raw bytes, guessing the kind: a buffer starting `HTTP/` is a
    /// response, anything else a request.
    pub fn detect(raw: impl Into<Bytes>) -> Self {
        let raw = raw.into();
        let kind = if raw.starts_with(b"HTTP/") {
            MessageKind::Response
        } else {
            MessageKind::Request
        };
        Self::new(kind, raw)
    }

    /// Request or response.
    pub fn kind(&self) -> MessageKind {
        self.kind
    }

    /// The authoritative raw bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.raw
    }

    /// The raw buffer (cheap to clone).
    pub fn raw(&self) -> &Bytes {
        &self.raw
    }

    /// Consumes the message, returning its raw buffer.
    pub fn into_bytes(self) -> Bytes {
        self.raw
    }

    /// Length of the raw buffer in bytes.
    pub fn len(&self) -> usize {
        self.raw.len()
    }

    /// True if the raw buffer is empty.
    pub fn is_empty(&self) -> bool {
        self.raw.is_empty()
    }

    /// Lossy UTF-8 view of the whole message (display only).
    pub fn to_text_lossy(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.raw)
    }

    /// The bytes under `span` (empty if out of bounds).
    pub fn span_bytes(&self, span: Span) -> &[u8] {
        span.slice(&self.raw)
    }

    /// Lossy text under `span` (empty if out of bounds).
    pub fn span_text(&self, span: Span) -> Cow<'_, str> {
        span.text(&self.raw)
    }

    /// All parsed views, computed on first use and cached until mutation.
    pub fn parsed(&self) -> &ParsedMessage {
        self.parsed
            .get_or_init(|| Arc::new(parse(&self.raw, self.kind)))
    }

    // ---- start-line -------------------------------------------------------

    /// The request-line, if this is a request.
    pub fn request_line(&self) -> Option<&RequestLine> {
        self.parsed().request_line()
    }

    /// The status-line, if this is a response.
    pub fn status_line(&self) -> Option<&StatusLine> {
        self.parsed().status_line()
    }

    /// Request method bytes (requests only).
    pub fn method(&self) -> Option<&[u8]> {
        self.request_line().map(|r| self.span_bytes(r.method))
    }

    /// Request path bytes, raw (requests only).
    pub fn path(&self) -> Option<&[u8]> {
        self.request_line().map(|r| self.span_bytes(r.path))
    }

    /// Version span from the start-line, if present.
    pub fn version_span(&self) -> Option<Span> {
        match &self.parsed().start {
            super::parse::StartLine::Request(r) => r.version,
            super::parse::StartLine::Response(s) => (!s.version.is_empty()).then_some(s.version),
        }
    }

    /// The protocol version named on the start-line.
    pub fn version(&self) -> Option<HttpVersion> {
        self.version_span()
            .map(|s| HttpVersion::from_token(self.span_bytes(s)))
    }

    /// Numeric status code (responses only; `None` if absent or not numeric).
    pub fn status_code(&self) -> Option<u16> {
        let span = self.status_line()?.status_code?;
        std::str::from_utf8(self.span_bytes(span))
            .ok()?
            .parse()
            .ok()
    }

    // ---- headers ----------------------------------------------------------

    /// All headers in wire order.
    pub fn headers(&self) -> &[Header] {
        &self.parsed().headers
    }

    /// Headers whose name matches `name` (ASCII case-insensitive).
    pub fn headers_named<'a, 'n>(
        &'a self,
        name: &'n str,
    ) -> impl Iterator<Item = &'a Header> + use<'a, 'n> {
        self.headers().iter().filter(move |h| {
            self.span_bytes(h.name)
                .eq_ignore_ascii_case(name.as_bytes())
        })
    }

    /// The first header named `name` (ASCII case-insensitive).
    pub fn header(&self, name: &str) -> Option<&Header> {
        self.headers_named(name).next()
    }

    /// Value bytes of the first header named `name`.
    pub fn header_value(&self, name: &str) -> Option<&[u8]> {
        self.header(name).map(|h| self.span_bytes(h.value))
    }

    /// The line ending new head lines should use: the start-line's, else the
    /// first header's, else CRLF.
    pub fn preferred_line_ending(&self) -> LineEnding {
        let p = self.parsed();
        std::iter::once(p.start_line.line_ending)
            .chain(p.headers.iter().map(|h| h.line_ending))
            .find(|e| *e != LineEnding::Missing)
            .unwrap_or(LineEnding::Crlf)
    }

    // ---- parameters and body ----------------------------------------------

    /// Query parameters (requests only; empty otherwise).
    pub fn query_params(&self) -> &[Param] {
        self.request_line()
            .map_or(&[][..], |r| r.query_params.as_slice())
    }

    /// Cookies from all `Cookie` headers.
    pub fn cookies(&self) -> &[Cookie] {
        &self.parsed().cookies
    }

    /// All `Set-Cookie` headers.
    pub fn set_cookies(&self) -> &[SetCookie] {
        &self.parsed().set_cookies
    }

    /// Url-encoded body parameters.
    pub fn body_params(&self) -> &[Param] {
        &self.parsed().body_params
    }

    /// Span of the body.
    pub fn body_span(&self) -> Span {
        self.parsed().body
    }

    /// Body bytes.
    pub fn body(&self) -> &[u8] {
        self.span_bytes(self.body_span())
    }

    // ---- body content (C2) -------------------------------------------------

    /// The limits used for body detection and tokenizing.
    pub fn body_limits(&self) -> BodyLimits {
        self.limits
    }

    /// Changes the body limits, dropping cached detection and body tokens.
    pub fn set_body_limits(&mut self, limits: BodyLimits) {
        self.limits = limits;
        self.detection = OnceLock::new();
        self.body_tokens = OnceLock::new();
    }

    /// Returns the message with different body limits.
    pub fn with_body_limits(mut self, limits: BodyLimits) -> Self {
        self.set_body_limits(limits);
        self
    }

    /// What the body contains, computed on first use and cached until
    /// mutation (see [`body::detect`]).
    pub fn body_detection(&self) -> &Detection {
        self.detection.get_or_init(|| {
            Arc::new(body::detect_with(
                &self.raw,
                self.parsed(),
                &self.limits,
                self.decoded_body,
            ))
        })
    }

    /// Span-exact body structure for the detected kind, computed on first
    /// use and cached until mutation (see [`body::tokenize`]).
    pub fn body_tokens(&self) -> &BodyTokens {
        self.body_tokens.get_or_init(|| {
            Arc::new(body::tokenize(
                &self.raw,
                self.parsed(),
                self.body_detection().clone(),
                &self.limits,
            ))
        })
    }

    /// True once body tokens have been computed (tests check laziness).
    #[cfg(test)]
    pub(crate) fn body_tokens_cached(&self) -> bool {
        self.body_tokens.get().is_some()
    }

    // ---- classification ---------------------------------------------------

    /// Region tiling of the buffer, in order.
    pub fn regions(&self) -> &[(Span, Region)] {
        &self.parsed().regions
    }

    /// The region containing `offset`. Offsets at or past the end report the
    /// region a cursor there would type into: `Body` once the head is
    /// terminated, otherwise the region of the last byte (`StartLine` for an
    /// empty buffer).
    pub fn region_at(&self, offset: usize) -> Region {
        let regions = self.regions();
        if offset >= self.len() {
            if self.parsed().blank_line.is_some() {
                return Region::Body;
            }
            return regions.last().map_or(Region::StartLine, |(_, r)| *r);
        }
        let idx = regions.partition_point(|(s, _)| s.start <= offset);
        regions
            .get(idx.saturating_sub(1))
            .map_or(Region::StartLine, |(_, r)| *r)
    }

    /// All tokens, sorted by start (outer before inner at equal starts).
    pub fn tokens(&self) -> &[Token] {
        &self.parsed().tokens
    }

    /// Selectable body tokens (JSON, markup, sniffed form/multipart) if
    /// `span` reaches into the body; empty otherwise, so head-only queries
    /// never trigger body tokenizing.
    fn body_selectable_for(&self, span: Span) -> &[Token] {
        if span.end > self.body_span().start || span.start >= self.body_span().start {
            &self.body_tokens().selectable
        } else {
            &[]
        }
    }

    /// The innermost token containing `offset`, if any: head tokens, body
    /// parameters, and the body's structural tokens
    /// ([`BodyTokens::selectable`]).
    pub fn token_at(&self, offset: usize) -> Option<Token> {
        let body = self.body_selectable_for(Span::new(offset, offset.saturating_add(1)));
        self.tokens()
            .iter()
            .chain(body)
            .filter(|t| t.span.contains(offset))
            .min_by_key(|t| t.span.len())
            .copied()
    }

    /// The logical line containing `offset`, excluding its terminator: the
    /// start-line, a header (with folded continuations), the blank line (an
    /// empty span), or one line of the body.
    pub fn line_at(&self, offset: usize) -> Option<Span> {
        let p = self.parsed();
        if offset > self.len() {
            return None;
        }
        if offset < p.start_line.ending.end {
            return Some(p.start_line.content);
        }
        if let Some(h) = p.headers.iter().find(|h| h.full_span().contains(offset)) {
            return Some(h.line);
        }
        let Some(blank) = p.blank_line else {
            // Only reachable at `offset == len` with an unterminated head:
            // the cursor sits at the end of the last line.
            return Some(p.headers.last().map_or(p.start_line.content, |h| h.line));
        };
        if blank.contains(offset) {
            return Some(Span::empty(blank.start));
        }
        // In the body (or at its end): split on LF, dropping a CR before it.
        let body = p.body.slice(&self.raw);
        let rel = offset.saturating_sub(p.body.start).min(body.len());
        let start = body
            .get(..rel)
            .and_then(|b| b.iter().rposition(|&c| c == b'\n'))
            .map_or(0, |i| i + 1);
        let end = match body
            .get(rel..)
            .and_then(|b| b.iter().position(|&c| c == b'\n'))
        {
            Some(i) if rel + i > start && body.get(rel + i - 1) == Some(&b'\r') => rel + i - 1,
            Some(i) => rel + i,
            None => body.len(),
        };
        Some(Span::new(start, end).offset(p.body.start))
    }

    /// The section containing `offset`: start-line, header block, blank line
    /// or body (each including terminators).
    pub fn section_at(&self, offset: usize) -> Span {
        let p = self.parsed();
        let sl = Span::new(0, p.start_line.ending.end);
        match self.region_at(offset) {
            Region::StartLine => sl,
            Region::HeaderName | Region::HeaderSeparator | Region::HeaderValue => {
                p.header_block().unwrap_or(sl)
            }
            Region::BlankLine => p.blank_line.unwrap_or(sl),
            Region::Body => p.body,
        }
    }

    /// One step of selection expansion (see the [`token`](super::token) module
    /// docs): the smallest token, line, section or whole message that encloses
    /// `selection` and is strictly larger than it.
    pub fn expand_selection(&self, selection: Span) -> Span {
        let whole = Span::new(0, self.len());
        let line = self.line_at(selection.start);
        let section = self.section_at(selection.start);
        self.tokens()
            .iter()
            .chain(self.body_selectable_for(selection))
            .map(|t| t.span)
            .chain(line)
            .chain([section, whole])
            .filter(|c| c.encloses(selection) && c.len() > selection.len())
            .min_by_key(Span::len)
            .unwrap_or(whole)
    }

    // ---- mutation ---------------------------------------------------------

    /// Drops every cache derived from the raw bytes (after a mutation).
    fn invalidate(&mut self) {
        self.parsed = OnceLock::new();
        self.detection = OnceLock::new();
        self.body_tokens = OnceLock::new();
    }

    /// Applies non-overlapping edits (sorted by start) in one pass and drops
    /// the parse cache.
    fn splice(&mut self, mut edits: Vec<(Span, Vec<u8>)>) -> Result<(), HttpError> {
        edits.sort_by_key(|(s, _)| (s.start, s.end));
        let len = self.raw.len();
        let mut prev_end = 0;
        for (s, _) in &edits {
            if s.end > len || s.start > s.end {
                return Err(HttpError::SpanOutOfBounds { span: *s, len });
            }
            if s.start < prev_end {
                return Err(HttpError::OverlappingEdits { span: *s });
            }
            prev_end = s.end;
        }
        if !self.typed.is_empty() {
            self.typed = super::typed::shift(&self.typed, &edits);
        }
        // Fast path (QA-940): a single edit that ends at the buffer's end
        // on a uniquely-owned buffer is applied in place, reusing the
        // allocation. Appending one byte at a time to a long line (typing)
        // is then amortized O(1) instead of rebuilding — and reparsing —
        // the whole buffer on every keystroke. A shared buffer (a highlight
        // job holds a clone) or an interior edit falls through to the
        // allocate-and-copy path below, which is unchanged.
        if let [(span, bytes)] = edits.as_slice() {
            if span.end == len {
                match std::mem::take(&mut self.raw).try_into_mut() {
                    Ok(mut buf) => {
                        buf.truncate(span.start);
                        buf.extend_from_slice(bytes);
                        self.raw = buf.freeze();
                        self.invalidate();
                        return Ok(());
                    }
                    // Not unique: put it back and rebuild below.
                    Err(shared) => self.raw = shared,
                }
            }
        }
        let added: usize = edits.iter().map(|(_, b)| b.len()).sum();
        let mut out = Vec::with_capacity(len + added);
        let mut pos = 0;
        for (s, bytes) in &edits {
            out.extend_from_slice(Span::new(pos, s.start).slice(&self.raw));
            out.extend_from_slice(bytes);
            pos = s.end;
        }
        out.extend_from_slice(Span::new(pos, len).slice(&self.raw));
        self.raw = Bytes::from(out);
        self.invalidate();
        Ok(())
    }

    /// Replaces the bytes under `span` with `bytes` (no other byte changes).
    pub fn replace_span(&mut self, span: Span, bytes: &[u8]) -> Result<(), HttpError> {
        self.splice(vec![(span, bytes.to_vec())])
    }

    /// Applies several non-overlapping edits in one pass. Every span is
    /// interpreted against the *current* buffer, so callers (Ritual's
    /// Paired and Combinations attacks, Scanner) need not shift later offsets by
    /// earlier length changes. Order of `edits` does not matter; adjacent
    /// spans are allowed, overlapping ones are rejected and leave the
    /// message untouched.
    pub fn replace_spans(&mut self, edits: Vec<(Span, Vec<u8>)>) -> Result<(), HttpError> {
        self.splice(edits)
    }

    /// Returns a copy with `span` replaced by `bytes`.
    pub fn with_replaced_span(&self, span: Span, bytes: &[u8]) -> Result<Self, HttpError> {
        let mut m = self.clone();
        m.replace_span(span, bytes)?;
        Ok(m)
    }

    /// Sets the first header named `name` (case-insensitive) to `value`,
    /// keeping its name casing and separator, and replacing any folded
    /// continuation and trailing whitespace. Later duplicates are left alone
    /// (duplicate headers are a legitimate test case). If no such header
    /// exists, `name: value` is appended to the end of the header block using
    /// [`preferred_line_ending`](Self::preferred_line_ending).
    ///
    /// # Raw insertion (intentional)
    ///
    /// `value` is inserted verbatim. CR, LF, NUL and other control bytes are
    /// **not** rejected or escaped, so a value such as `b"x\r\nX-Evil: 1"`
    /// injects an extra header line. That is deliberate: header-injection
    /// and request-smuggling tests need exactly this. Callers that build
    /// headers from untrusted, non-test input must validate it themselves.
    /// The same applies to `name` and to [`add_header`](Self::add_header).
    pub fn set_header(&mut self, name: &str, value: &[u8]) -> Result<(), HttpError> {
        let existing = self.header(name).copied();
        match existing {
            Some(h) => match h.separator {
                Some(sep) => self.replace_span(Span::new(sep.end, h.line.end), value),
                None => {
                    let mut bytes = b": ".to_vec();
                    bytes.extend_from_slice(value);
                    self.replace_span(Span::new(h.name.end, h.line.end), &bytes)
                }
            },
            None => self.add_header(name, value),
        }
    }

    /// Appends `name: value` at the end of the header block, even if a header
    /// of that name already exists. `name` and `value` are inserted verbatim
    /// (CR/LF included; see [`set_header`](Self::set_header)).
    pub fn add_header(&mut self, name: &str, value: &[u8]) -> Result<(), HttpError> {
        let ending = self.preferred_line_ending().as_bytes();
        let p = self.parsed();
        let at = p.blank_line.map_or(self.len(), |b| b.start);
        let mut bytes = Vec::with_capacity(name.len() + value.len() + 6);
        if p.blank_line.is_none() && !self.raw.ends_with(b"\n") {
            bytes.extend_from_slice(ending);
        }
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(b": ");
        bytes.extend_from_slice(value);
        bytes.extend_from_slice(ending);
        self.replace_span(Span::empty(at), &bytes)
    }

    /// Removes every header named `name` (case-insensitive), terminators
    /// included. Returns how many were removed.
    pub fn remove_header(&mut self, name: &str) -> Result<usize, HttpError> {
        let edits: Vec<(Span, Vec<u8>)> = self
            .headers_named(name)
            .map(|h| (h.full_span(), Vec::new()))
            .collect();
        let n = edits.len();
        if n > 0 {
            self.splice(edits)?;
        }
        Ok(n)
    }

    /// Replaces the body. If the head has no terminating blank line and the
    /// new body is non-empty, the blank line is added first.
    pub fn set_body(&mut self, body: &[u8]) -> Result<(), HttpError> {
        let p = self.parsed();
        if p.blank_line.is_some() || body.is_empty() {
            let span = p.body;
            return self.replace_span(span, body);
        }
        let ending = self.preferred_line_ending().as_bytes();
        let mut bytes = Vec::with_capacity(body.len() + 4);
        if !self.raw.ends_with(b"\n") {
            bytes.extend_from_slice(ending);
        }
        bytes.extend_from_slice(ending);
        bytes.extend_from_slice(body);
        self.replace_span(Span::empty(self.len()), &bytes)
    }

    /// A mutable handle on a copy of the body, written back (via
    /// [`set_body`](Self::set_body)) when the handle is dropped.
    pub fn body_mut(&mut self) -> BodyMut<'_> {
        let buf = self.body().to_vec();
        BodyMut { msg: self, buf }
    }

    /// Returns a copy whose `Content-Length` matches the body length.
    ///
    /// The message itself is never changed. Recast and Ritual apply this
    /// per cast by default (playtest B7; a per-tab / per-attack switch
    /// turns it off, and the request pane says what the cast will write).
    /// The copy is unchanged if the head names `Transfer-Encoding` in any
    /// spelling ([`names_transfer_encoding`](Self::names_transfer_encoding):
    /// a request that tests framing keeps every length as written), or if
    /// the body is empty and there is no `Content-Length` to correct.
    /// Duplicate `Content-Length` headers beyond the first are removed.
    ///
    /// The copy is also unchanged whenever
    /// [`content_length_mismatch`](Self::content_length_mismatch) finds
    /// nothing to fix (a `Content-Length: 016` over 16 bytes stays as
    /// written), so an indicator built on that check and this fix agree.
    pub fn with_updated_content_length(&self) -> Result<Self, HttpError> {
        let mut m = self.clone();
        if m.content_length_mismatch().is_none() {
            return Ok(m);
        }
        let body_len = m.body().len();
        let dups: Vec<(Span, Vec<u8>)> = m
            .headers_named("content-length")
            .skip(1)
            .map(|h| (h.full_span(), Vec::new()))
            .collect();
        if !dups.is_empty() {
            m.splice(dups)?;
        }
        m.set_header("Content-Length", body_len.to_string().as_bytes())?;
        Ok(m)
    }
}

impl HttpMessage {
    /// True if a head line names `Transfer-Encoding` in any spelling: the
    /// parsed header, and the spellings servers disagree about, which a
    /// tester writes on purpose (a leading space or tab, a control byte or
    /// space before the colon, `_` for `-`, a line with no colon, a folded
    /// line). The rule: on any line after the start-line, the ASCII letters
    /// before the first `:` (the whole line when it has none), lowercased,
    /// contain `transferencoding`. Lengths of such a message are left
    /// alone by [`with_updated_content_length`](Self::with_updated_content_length).
    pub fn names_transfer_encoding(&self) -> bool {
        if self.header("transfer-encoding").is_some() {
            return true;
        }
        const NAME: &[u8] = b"transferencoding";
        let raw = self.as_bytes();
        let head = raw.get(..raw.len().saturating_sub(self.body().len()));
        head.unwrap_or(raw)
            .split(|b| *b == b'\n')
            .skip(1)
            .any(|line| {
                let name = line.split(|b| *b == b':').next().unwrap_or(line);
                // Cheap reject: a name this short cannot hold it.
                if name.len() < NAME.len() {
                    return false;
                }
                let letters: Vec<u8> = name
                    .iter()
                    .filter(|b| b.is_ascii_alphabetic())
                    .map(u8::to_ascii_lowercase)
                    .collect();
                letters.windows(NAME.len()).any(|w| w == NAME)
            })
    }

    /// How `Content-Length` disagrees with the body, or `None` when
    /// [`with_updated_content_length`](Self::with_updated_content_length)
    /// would change nothing: a `Transfer-Encoding` frames the body, a single
    /// `Content-Length` equals the body length, or there is neither a
    /// `Content-Length` nor a body. Reads the head only (cheap per edit).
    pub fn content_length_mismatch(&self) -> Option<LengthMismatch> {
        if self.names_transfer_encoding() {
            return None;
        }
        let body = self.body().len();
        let mut lengths = self.headers_named("content-length");
        let declared = match (lengths.next(), lengths.next()) {
            (None, _) if body == 0 => return None,
            (None, _) => DeclaredLength::Missing,
            (Some(_), Some(_)) => DeclaredLength::Repeated,
            (Some(h), None) => match parse_decimal(self.span_bytes(h.value)) {
                Some(n) if u64::try_from(body).is_ok_and(|b| b == n) => return None,
                Some(n) => DeclaredLength::Value(n),
                None => DeclaredLength::Invalid,
            },
        };
        Some(LengthMismatch { declared, body })
    }
}

/// What a message's `Content-Length` says, when it disagrees with the body
/// ([`HttpMessage::content_length_mismatch`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclaredLength {
    /// No `Content-Length` over a non-empty body.
    Missing,
    /// A value that is not a plain decimal number.
    Invalid,
    /// More than one `Content-Length` header.
    Repeated,
    /// A single, different length.
    Value(u64),
}

/// A `Content-Length` that does not match the body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LengthMismatch {
    /// What the head declares.
    pub declared: DeclaredLength,
    /// The body's length in bytes.
    pub body: usize,
}

/// A plain decimal (ASCII digits only, at least one, no overflow).
fn parse_decimal(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() {
        return None;
    }
    bytes.iter().try_fold(0u64, |n, b| {
        if b.is_ascii_digit() {
            n.checked_mul(10)?.checked_add(u64::from(b - b'0'))
        } else {
            None
        }
    })
}

/// Write-back handle returned by [`HttpMessage::body_mut`].
pub struct BodyMut<'a> {
    msg: &'a mut HttpMessage,
    buf: Vec<u8>,
}

impl fmt::Debug for BodyMut<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BodyMut")
            .field("len", &self.buf.len())
            .finish()
    }
}

impl Deref for BodyMut<'_> {
    type Target = Vec<u8>;
    fn deref(&self) -> &Vec<u8> {
        &self.buf
    }
}

impl DerefMut for BodyMut<'_> {
    fn deref_mut(&mut self) -> &mut Vec<u8> {
        &mut self.buf
    }
}

impl Drop for BodyMut<'_> {
    fn drop(&mut self) {
        let buf = std::mem::take(&mut self.buf);
        // Cannot fail: the body span comes from the message's own parse, so
        // it is in bounds and the edit is a single span.
        let _ = self.msg.set_body(&buf);
    }
}
