//! Byte-exact HTTP/1.1 framing.
//!
//! This layer decides where one message ends and the next begins, and nothing
//! else: it never rewrites, re-cases or re-orders anything. Heads are read up
//! to the blank line (bounded by a size limit) and handed to
//! [`HttpMessage`]'s lenient parser; bodies are delimited per RFC 9112 §6
//! (`Content-Length`, `chunked`, or read-until-close for responses) and kept
//! **as received** — a chunked body keeps its chunk-size lines, extensions and
//! trailers. [`decode_chunked`] provides the de-chunked view on demand.
//!
//! The body state machine ([`BodyReader::step`]) is synchronous and works on
//! whatever bytes are buffered, so the same logic drives async streaming
//! ([`BodyReader::next`]) and offline decoding.

use std::io;
use std::ops::Range;

use bytes::{Bytes, BytesMut};
use tokio::io::{AsyncRead, AsyncWrite};

use super::io::BufConn;
use crate::http::HttpMessage;

/// Default bound on a message head (start-line + headers + blank line).
pub const DEFAULT_MAX_HEAD: usize = 256 * 1024;

/// Bound on one chunk-size line (size, extensions, terminator).
pub const MAX_CHUNK_LINE: usize = 4 * 1024;

/// Errors from reading or framing an HTTP/1 message.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FrameError {
    /// The peer closed the connection before sending any byte of a message.
    #[error("connection closed")]
    Closed,
    /// The peer closed the connection in the middle of a message.
    #[error("connection closed mid-message")]
    UnexpectedEof,
    /// The head did not end within the configured limit.
    #[error("message head exceeds {limit} bytes")]
    HeadTooLarge {
        /// The limit that was exceeded.
        limit: usize,
    },
    /// The start-line or a header is not valid HTTP/1.
    #[error("malformed message head: {0}")]
    MalformedHead(&'static str),
    /// `Content-Length` is unparsable or repeated with different values.
    #[error("invalid Content-Length")]
    InvalidContentLength,
    /// A request `Transfer-Encoding` that does not end in `chunked`.
    #[error("unsupported Transfer-Encoding")]
    UnsupportedTransferEncoding,
    /// A chunk-size line, chunk terminator or trailer is malformed.
    #[error("malformed chunked body: {0}")]
    InvalidChunk(&'static str),
    /// A read idled longer than the configured timeout.
    #[error("timed out")]
    Timeout,
    /// Socket error.
    #[error("i/o error: {0}")]
    Io(#[source] io::Error),
}

impl From<io::Error> for FrameError {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::TimedOut => Self::Timeout,
            io::ErrorKind::UnexpectedEof => Self::UnexpectedEof,
            _ => Self::Io(e),
        }
    }
}

/// How a message body is delimited on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framing {
    /// No body.
    Empty,
    /// Exactly this many bytes.
    Length(u64),
    /// `Transfer-Encoding: chunked`.
    Chunked,
    /// Everything until the peer closes (responses only).
    UntilClose,
}

/// Offset just past the head terminator (`\n\r\n` or `\n\n`) in `buf`, if
/// present. Scanning starts at `from` (a resume hint; anything before it has
/// already been checked).
pub(crate) fn find_head_end(buf: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while i < buf.len() {
        if buf.get(i) == Some(&b'\n') {
            match (buf.get(i + 1), buf.get(i + 2)) {
                (Some(b'\n'), _) => return Some(i + 2),
                (Some(b'\r'), Some(b'\n')) => return Some(i + 3),
                _ => {}
            }
        }
        i += 1;
    }
    None
}

/// Reads one message head (through the blank line) from `conn`.
///
/// With `skip_leading_blank_lines`, stray CRLFs before the start-line are
/// discarded (RFC 9112 §2.2 lets servers ignore them; clients send them after
/// some POST bodies). Fails with [`FrameError::Closed`] if the stream ends
/// before any byte of a message arrived.
pub async fn read_head<S: AsyncRead + AsyncWrite + Unpin>(
    conn: &mut BufConn<S>,
    max_head: usize,
    skip_leading_blank_lines: bool,
) -> Result<Bytes, FrameError> {
    let mut scanned: usize = 0;
    loop {
        if skip_leading_blank_lines {
            let lead = conn
                .buffer()
                .iter()
                .take_while(|b| **b == b'\r' || **b == b'\n')
                .count();
            // A start-line never begins with CR or LF, so these are noise.
            if lead > 0 {
                conn.discard(lead);
                scanned = 0;
            }
        }
        // Back up two bytes so a terminator split across reads is found.
        if let Some(end) = find_head_end(conn.buffer(), scanned.saturating_sub(2)) {
            if end > max_head {
                return Err(FrameError::HeadTooLarge { limit: max_head });
            }
            return Ok(conn.consume(end));
        }
        scanned = conn.buffer().len();
        if scanned > max_head {
            return Err(FrameError::HeadTooLarge { limit: max_head });
        }
        if conn.fill().await? == 0 {
            return Err(if conn.buffer().is_empty() {
                FrameError::Closed
            } else {
                FrameError::UnexpectedEof
            });
        }
    }
}

/// RFC 9110 `tchar`.
fn is_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

/// Checks that a head the proxy received from a client is HTTP/1: a token
/// method, a target, an `HTTP/1.x` version, and `name: value` header lines.
/// (Bytes the user sends through [`crate::net::Client`] are not validated.)
///
/// Because the proxy forwards heads byte-exactly, anything another parser
/// could frame differently is refused rather than repaired (RFC 9112 §2.2,
/// §5.1, §5.2): bare CR or bare LF line endings, NUL, whitespace between a
/// field name and its colon, and obsolete line folding.
pub fn validate_request_head(msg: &HttpMessage) -> Result<(), FrameError> {
    let head_len = msg.len().saturating_sub(msg.body().len());
    let head = msg.as_bytes().get(..head_len).unwrap_or(b"");
    for (i, b) in head.iter().enumerate() {
        match b {
            b'\0' => return Err(FrameError::MalformedHead("NUL in head")),
            b'\r' if head.get(i + 1) != Some(&b'\n') => {
                return Err(FrameError::MalformedHead("bare CR in head"))
            }
            b'\n' if i == 0 || head.get(i - 1) != Some(&b'\r') => {
                return Err(FrameError::MalformedHead("bare LF line ending"))
            }
            _ => {}
        }
    }
    for h in msg.headers() {
        if h.folded {
            return Err(FrameError::MalformedHead("obsolete line folding"));
        }
        if h.separator
            .is_some_and(|s| msg.span_bytes(s).first() != Some(&b':'))
        {
            return Err(FrameError::MalformedHead(
                "whitespace between header name and colon",
            ));
        }
    }
    let line = msg
        .request_line()
        .ok_or(FrameError::MalformedHead("no request line"))?;
    let method = msg.span_bytes(line.method);
    if method.is_empty() || !method.iter().copied().all(is_tchar) {
        return Err(FrameError::MalformedHead("invalid method"));
    }
    let target = line
        .target
        .map(|t| msg.span_bytes(t))
        .ok_or(FrameError::MalformedHead("missing request target"))?;
    if target.is_empty() || target.iter().any(|b| b.is_ascii_control() || *b == b' ') {
        return Err(FrameError::MalformedHead("invalid request target"));
    }
    match line.version.map(|v| msg.span_bytes(v)) {
        Some(b"HTTP/1.1") | Some(b"HTTP/1.0") => {}
        _ => return Err(FrameError::MalformedHead("unsupported HTTP version")),
    }
    validate_headers(msg)
}

/// Checks that a head received from an upstream server is an HTTP/1 response.
pub fn validate_response_head(msg: &HttpMessage) -> Result<(), FrameError> {
    let line = msg
        .status_line()
        .ok_or(FrameError::MalformedHead("no status line"))?;
    if !msg.span_bytes(line.version).starts_with(b"HTTP/1.") {
        return Err(FrameError::MalformedHead("not an HTTP/1 status line"));
    }
    let code = line.status_code.map(|c| msg.span_bytes(c)).unwrap_or(b"");
    if code.len() != 3 || !code.iter().all(u8::is_ascii_digit) {
        return Err(FrameError::MalformedHead("invalid status code"));
    }
    validate_headers(msg)
}

fn validate_headers(msg: &HttpMessage) -> Result<(), FrameError> {
    for h in msg.headers() {
        let name = msg.span_bytes(h.name);
        if h.separator.is_none() || name.is_empty() || !name.iter().copied().all(is_tchar) {
            return Err(FrameError::MalformedHead("invalid header line"));
        }
    }
    Ok(())
}

/// Comma-separated, trimmed, lower-cased tokens of every header named `name`.
pub fn header_tokens(msg: &HttpMessage, name: &str) -> Vec<Vec<u8>> {
    msg.headers_named(name)
        .flat_map(|h| msg.span_bytes(h.value).split(|b| *b == b','))
        .map(|t| t.trim_ascii().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect()
}

/// The single `Content-Length` value, if present; repeated values must agree.
fn content_length(msg: &HttpMessage) -> Result<Option<u64>, FrameError> {
    let mut found: Option<u64> = None;
    for h in msg.headers_named("content-length") {
        for part in msg.span_bytes(h.value).split(|b| *b == b',') {
            let part = part.trim_ascii();
            if part.is_empty() || part.len() > 19 || !part.iter().all(u8::is_ascii_digit) {
                return Err(FrameError::InvalidContentLength);
            }
            let n = std::str::from_utf8(part)
                .ok()
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or(FrameError::InvalidContentLength)?;
            match found {
                Some(prev) if prev != n => return Err(FrameError::InvalidContentLength),
                _ => found = Some(n),
            }
        }
    }
    Ok(found)
}

/// Body framing of a request head (RFC 9112 §6.3; `Transfer-Encoding` wins
/// over `Content-Length`).
pub fn request_framing(msg: &HttpMessage) -> Result<Framing, FrameError> {
    let te = header_tokens(msg, "transfer-encoding");
    if let Some(last) = te.last() {
        // `chunked` must be applied exactly once, last (RFC 9112 §6.1).
        let chunked_count = te.iter().filter(|t| t.as_slice() == b"chunked").count();
        return if last == b"chunked" && chunked_count == 1 {
            Ok(Framing::Chunked)
        } else {
            Err(FrameError::UnsupportedTransferEncoding)
        };
    }
    Ok(match content_length(msg)? {
        Some(0) | None => Framing::Empty,
        Some(n) => Framing::Length(n),
    })
}

/// Body framing of a response head, given the request method it answers.
pub fn response_framing(msg: &HttpMessage, request_method: &[u8]) -> Result<Framing, FrameError> {
    let status = msg.status_code().unwrap_or(0);
    if request_method.eq_ignore_ascii_case(b"HEAD")
        || (100..200).contains(&status)
        || status == 204
        || status == 304
        || (request_method.eq_ignore_ascii_case(b"CONNECT") && (200..300).contains(&status))
    {
        return Ok(Framing::Empty);
    }
    let te = header_tokens(msg, "transfer-encoding");
    if let Some(last) = te.last() {
        return Ok(if last == b"chunked" {
            Framing::Chunked
        } else {
            Framing::UntilClose
        });
    }
    Ok(match content_length(msg)? {
        Some(0) => Framing::Empty,
        Some(n) => Framing::Length(n),
        None => Framing::UntilClose,
    })
}

/// True if peers could reasonably disagree about where `msg`'s body ends
/// even though hexe picked a framing: `Transfer-Encoding` together with
/// `Content-Length`, `Transfer-Encoding` on HTTP/1.0, or a framing header
/// written with obsolete folding or whitespace before its colon.
///
/// The proxy relays such messages byte-exactly (it is a testing tool) but
/// closes the connections on both sides afterwards (RFC 9112 §6.1, §6.3),
/// so a peer that framed differently cannot leak bytes into a later
/// exchange.
pub fn framing_is_ambiguous(msg: &HttpMessage) -> bool {
    let mut te = false;
    let mut cl = false;
    for h in msg.headers() {
        let name = msg.span_bytes(h.name);
        let is_te = name.eq_ignore_ascii_case(b"transfer-encoding");
        let is_cl = name.eq_ignore_ascii_case(b"content-length");
        if !(is_te || is_cl) {
            continue;
        }
        te |= is_te;
        cl |= is_cl;
        let odd_separator = h
            .separator
            .is_some_and(|s| msg.span_bytes(s).first() != Some(&b':'));
        if h.folded || odd_separator {
            return true;
        }
    }
    let v10 = match msg.kind() {
        crate::http::MessageKind::Request => msg
            .request_line()
            .and_then(|l| l.version)
            .is_some_and(|v| msg.span_bytes(v) == b"HTTP/1.0"),
        crate::http::MessageKind::Response => msg
            .status_line()
            .is_some_and(|l| msg.span_bytes(l.version) == b"HTTP/1.0"),
    };
    te && (cl || v10)
}

/// True if the body stored in a complete request is exactly what its head
/// declares (e.g. still true after a hook edit). When false, an upstream
/// will read a different body end, so the connection must not be reused.
pub fn request_body_matches_framing(msg: &HttpMessage) -> bool {
    request_framing(msg).is_ok_and(|f| body_matches(f, msg.body()))
}

/// True if there are bytes behind the end of the body `msg`'s head declares
/// (or no telling where it ends): a peer would read them as the next
/// request. A body that is still incomplete does not count.
pub fn request_overruns_framing(msg: &HttpMessage) -> bool {
    let body = msg.body();
    match request_framing(msg) {
        Ok(Framing::Empty) => !body.is_empty(),
        Ok(Framing::Length(n)) => u64::try_from(body.len()).is_ok_and(|len| len > n),
        Ok(Framing::Chunked) => {
            let mut reader = BodyReader::strict(Framing::Chunked, usize::MAX);
            let mut pos = 0;
            loop {
                let rest = body.get(pos..).unwrap_or(b"");
                match reader.step(rest, false) {
                    Ok(Step::Done) => return pos < body.len(),
                    Ok(Step::Piece { consumed, .. }) => pos += consumed,
                    Ok(Step::NeedMore) => return false,
                    Err(_) => return true,
                }
            }
        }
        Ok(Framing::UntilClose) | Err(_) => true,
    }
}

/// True if the body stored in a complete response is exactly what its head
/// declares for a request made with `request_method` (e.g. still true after
/// an intercept edit). When false, the client would read a different body
/// end, so the connection must be closed after sending it. Read-until-close
/// framing never "matches" (that connection closes anyway).
pub fn response_body_matches_framing(msg: &HttpMessage, request_method: &[u8]) -> bool {
    response_framing(msg, request_method).is_ok_and(|f| body_matches(f, msg.body()))
}

/// True if `body` is exactly one complete body framed as `framing`
/// (chunked bodies checked strictly).
fn body_matches(framing: Framing, body: &[u8]) -> bool {
    match framing {
        Framing::Empty => body.is_empty(),
        Framing::Length(n) => u64::try_from(body.len()).is_ok_and(|len| len == n),
        Framing::Chunked => {
            let mut reader = BodyReader::strict(Framing::Chunked, usize::MAX);
            let mut pos = 0;
            loop {
                let rest = body.get(pos..).unwrap_or(b"");
                match reader.step(rest, true) {
                    Ok(Step::Done) => return pos == body.len(),
                    Ok(Step::Piece { consumed, .. }) => pos += consumed,
                    Ok(Step::NeedMore) | Err(_) => return false,
                }
            }
        }
        Framing::UntilClose => false,
    }
}

/// True if `msg` ends its connection: `Connection: close`, or HTTP/1.0
/// without `Connection: keep-alive`.
pub fn wants_close(msg: &HttpMessage) -> bool {
    let tokens = header_tokens(msg, "connection");
    if tokens.iter().any(|t| t == b"close") {
        return true;
    }
    let v10 = match msg.kind() {
        crate::http::MessageKind::Request => msg
            .request_line()
            .and_then(|l| l.version)
            .map(|v| msg.span_bytes(v) == b"HTTP/1.0")
            .unwrap_or(false),
        crate::http::MessageKind::Response => msg
            .status_line()
            .map(|l| msg.span_bytes(l.version) == b"HTTP/1.0")
            .unwrap_or(false),
    };
    v10 && !tokens.iter().any(|t| t == b"keep-alive")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Length(u64),
    ChunkSize,
    ChunkData(u64),
    ChunkDataEnd,
    Trailers { seen: usize },
    UntilClose,
    Done,
}

/// One step of the body state machine over the buffered bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// More input is needed.
    NeedMore,
    /// `consumed` raw bytes form the next piece; `data` (a sub-range of them)
    /// is payload (empty for chunk-size lines, terminators and trailers).
    Piece {
        /// Raw bytes to consume.
        consumed: usize,
        /// Payload range within those bytes.
        data: Range<usize>,
    },
    /// The body is complete.
    Done,
}

/// One piece of a body as it appeared on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyPiece {
    /// The raw bytes (framing included).
    pub raw: Bytes,
    /// The payload bytes within `raw` (de-chunked).
    pub data: Bytes,
}

/// Incremental reader for one framed body.
#[derive(Debug, Clone)]
pub struct BodyReader {
    state: State,
    max_trailers: usize,
    /// Reject chunked-framing leniencies (see [`BodyReader::strict`]).
    strict: bool,
}

/// Position of the first `\n` in `buf`.
fn find_lf(buf: &[u8]) -> Option<usize> {
    buf.iter().position(|b| *b == b'\n')
}

/// Strict mode: `line` (through its `\n`) must end in CRLF and contain no
/// other CR, LF or control byte except HTAB. Returns the line content.
fn strict_line(line: &[u8]) -> Result<&[u8], FrameError> {
    let content = line
        .strip_suffix(b"\r\n")
        .ok_or(FrameError::InvalidChunk("bare LF in chunked framing"))?;
    if content.iter().any(|b| b.is_ascii_control() && *b != b'\t') {
        return Err(FrameError::InvalidChunk("control byte in chunked framing"));
    }
    Ok(content)
}

/// Strict mode: after the hex size only `[ BWS ";" chunk-ext ]` may follow
/// (RFC 9112 §7.1.1); trailing whitespace without an extension is refused.
fn strict_after_size(rest: &[u8]) -> Result<(), FrameError> {
    let ext = rest.trim_ascii_start();
    if rest.is_empty() || ext.first() == Some(&b';') {
        Ok(())
    } else {
        Err(FrameError::InvalidChunk("junk after chunk size"))
    }
}

/// Parses the hex size at the start of a chunk-size line.
fn parse_chunk_size(line: &[u8]) -> Result<u64, FrameError> {
    let digits: &[u8] = {
        let end = line
            .iter()
            .position(|b| !b.is_ascii_hexdigit())
            .unwrap_or(line.len());
        line.get(..end).unwrap_or(b"")
    };
    if digits.is_empty() {
        return Err(FrameError::InvalidChunk("missing chunk size"));
    }
    // Anything after the digits must be whitespace, an extension, or the
    // line terminator.
    match line.get(digits.len()) {
        None | Some(b';') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n') => {}
        Some(_) => return Err(FrameError::InvalidChunk("invalid chunk size")),
    }
    let s =
        std::str::from_utf8(digits).map_err(|_| FrameError::InvalidChunk("invalid chunk size"))?;
    u64::from_str_radix(s, 16).map_err(|_| FrameError::InvalidChunk("chunk size overflows"))
}

impl BodyReader {
    /// A reader for a body framed as `framing`. `max_trailers` bounds the
    /// trailer section of a chunked body.
    pub fn new(framing: Framing, max_trailers: usize) -> Self {
        let state = match framing {
            Framing::Empty | Framing::Length(0) => State::Done,
            Framing::Length(n) => State::Length(n),
            Framing::Chunked => State::ChunkSize,
            Framing::UntilClose => State::UntilClose,
        };
        Self {
            state,
            max_trailers,
            strict: false,
        }
    }

    /// Like [`BodyReader::new`], but chunked framing must be exactly RFC
    /// 9112 §7.1: CRLF terminators only, nothing but `BWS ";" ext` after a
    /// chunk size, and no control bytes in extensions or trailers. The proxy
    /// reads client request bodies this way, because it forwards them
    /// byte-exactly and an upstream that resolves a leniency differently
    /// (bare LF, junk after the size) would see a different body end.
    pub fn strict(framing: Framing, max_trailers: usize) -> Self {
        Self {
            strict: true,
            ..Self::new(framing, max_trailers)
        }
    }

    /// True once the whole body has been read.
    pub fn is_done(&self) -> bool {
        self.state == State::Done
    }

    /// True between the last chunk of a chunked body and its end: what is
    /// read next is a trailer line (or the blank line after them).
    pub fn in_trailers(&self) -> bool {
        matches!(self.state, State::Trailers { .. })
    }

    /// Advances over `buf` (bytes available now); `eof` says no more will
    /// ever arrive. Never consumes more than `buf.len()`.
    pub fn step(&mut self, buf: &[u8], eof: bool) -> Result<Step, FrameError> {
        match self.state {
            State::Done => Ok(Step::Done),
            State::Length(remaining) | State::ChunkData(remaining) => {
                if buf.is_empty() {
                    return if eof {
                        Err(FrameError::UnexpectedEof)
                    } else {
                        Ok(Step::NeedMore)
                    };
                }
                let n = usize::try_from(remaining)
                    .unwrap_or(usize::MAX)
                    .min(buf.len());
                let left = remaining - n as u64;
                self.state = match (self.state, left) {
                    (State::Length(_), 0) => State::Done,
                    (State::Length(_), l) => State::Length(l),
                    (_, 0) => State::ChunkDataEnd,
                    (_, l) => State::ChunkData(l),
                };
                Ok(Step::Piece {
                    consumed: n,
                    data: 0..n,
                })
            }
            State::UntilClose => {
                if buf.is_empty() {
                    if eof {
                        self.state = State::Done;
                        Ok(Step::Done)
                    } else {
                        Ok(Step::NeedMore)
                    }
                } else {
                    Ok(Step::Piece {
                        consumed: buf.len(),
                        data: 0..buf.len(),
                    })
                }
            }
            State::ChunkSize => match find_lf(buf) {
                Some(lf) => {
                    let line = buf.get(..=lf).unwrap_or(buf);
                    if line.len() > MAX_CHUNK_LINE {
                        return Err(FrameError::InvalidChunk("chunk-size line too long"));
                    }
                    let size = parse_chunk_size(line)?;
                    if self.strict {
                        let content = strict_line(line)?;
                        let digits = content.iter().take_while(|b| b.is_ascii_hexdigit()).count();
                        strict_after_size(content.get(digits..).unwrap_or(b""))?;
                    }
                    self.state = if size == 0 {
                        State::Trailers { seen: 0 }
                    } else {
                        State::ChunkData(size)
                    };
                    Ok(Step::Piece {
                        consumed: line.len(),
                        data: 0..0,
                    })
                }
                None if buf.len() > MAX_CHUNK_LINE => {
                    Err(FrameError::InvalidChunk("chunk-size line too long"))
                }
                None if eof => Err(FrameError::UnexpectedEof),
                None => Ok(Step::NeedMore),
            },
            State::ChunkDataEnd => match (buf.first(), buf.get(1)) {
                (Some(b'\n'), _) if self.strict => {
                    Err(FrameError::InvalidChunk("bare LF after chunk data"))
                }
                (Some(b'\n'), _) => {
                    self.state = State::ChunkSize;
                    Ok(Step::Piece {
                        consumed: 1,
                        data: 0..0,
                    })
                }
                (Some(b'\r'), Some(b'\n')) => {
                    self.state = State::ChunkSize;
                    Ok(Step::Piece {
                        consumed: 2,
                        data: 0..0,
                    })
                }
                (Some(b'\r'), None) | (None, _) if !eof => Ok(Step::NeedMore),
                (None, _) | (Some(b'\r'), None) => Err(FrameError::UnexpectedEof),
                _ => Err(FrameError::InvalidChunk("missing CRLF after chunk data")),
            },
            State::Trailers { seen } => match find_lf(buf) {
                Some(lf) => {
                    let len = lf + 1;
                    let seen = seen + len;
                    if seen > self.max_trailers {
                        return Err(FrameError::InvalidChunk("trailers too large"));
                    }
                    if self.strict {
                        strict_line(buf.get(..len).unwrap_or(buf))?;
                    }
                    let blank = matches!(buf.get(..len), Some(b"\n") | Some(b"\r\n"));
                    self.state = if blank {
                        State::Done
                    } else {
                        State::Trailers { seen }
                    };
                    Ok(Step::Piece {
                        consumed: len,
                        data: 0..0,
                    })
                }
                None if seen + buf.len() > self.max_trailers => {
                    Err(FrameError::InvalidChunk("trailers too large"))
                }
                None if eof => Err(FrameError::UnexpectedEof),
                None => Ok(Step::NeedMore),
            },
        }
    }

    /// Reads the next raw piece of the body from `conn`; `None` when done.
    pub async fn next<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        conn: &mut BufConn<S>,
    ) -> Result<Option<BodyPiece>, FrameError> {
        let mut eof = false;
        loop {
            match self.step(conn.buffer(), eof)? {
                Step::Done => return Ok(None),
                Step::Piece { consumed, data } => {
                    let raw = conn.consume(consumed);
                    let data = raw.slice(data.start.min(raw.len())..data.end.min(raw.len()));
                    return Ok(Some(BodyPiece { raw, data }));
                }
                Step::NeedMore => {
                    if conn.fill().await? == 0 {
                        eof = true;
                    }
                }
            }
        }
    }
}

/// A body read up to an in-memory limit.
#[derive(Debug)]
pub struct LimitedBody {
    /// Raw bytes read so far (the whole body when `complete`).
    pub raw: BytesMut,
    /// False if the limit was hit; the reader can continue streaming.
    pub complete: bool,
}

/// Reads raw body pieces into memory until the body ends or more than
/// `limit` bytes have been buffered.
pub async fn read_body_limited<S: AsyncRead + AsyncWrite + Unpin>(
    conn: &mut BufConn<S>,
    reader: &mut BodyReader,
    limit: usize,
) -> Result<LimitedBody, FrameError> {
    let mut raw = BytesMut::new();
    let complete = read_body_into(conn, reader, |n| n <= limit, &mut raw).await?;
    Ok(LimitedBody { raw, complete })
}

/// [`read_body_limited`] into `raw`, which keeps what was read when this
/// fails; the value says whether the body is complete.
pub async fn read_body_into<S: AsyncRead + AsyncWrite + Unpin>(
    conn: &mut BufConn<S>,
    reader: &mut BodyReader,
    mut fits: impl FnMut(usize) -> bool,
    raw: &mut BytesMut,
) -> Result<bool, FrameError> {
    let start = raw.len();
    while let Some(piece) = reader.next(conn).await? {
        raw.extend_from_slice(&piece.raw);
        if !fits(raw.len() - start) && !reader.is_done() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// De-chunks a complete raw chunked body (chunk extensions and trailers are
/// dropped). Trailing bytes after the final chunk are ignored.
pub fn decode_chunked(raw: &[u8]) -> Result<Vec<u8>, FrameError> {
    let mut reader = BodyReader::new(Framing::Chunked, usize::MAX);
    let mut out = Vec::with_capacity(raw.len());
    let mut pos = 0;
    loop {
        let rest = raw.get(pos..).unwrap_or(b"");
        match reader.step(rest, true)? {
            Step::Done => return Ok(out),
            Step::NeedMore => return Err(FrameError::UnexpectedEof),
            Step::Piece { consumed, data } => {
                out.extend_from_slice(rest.get(data).unwrap_or(b""));
                pos += consumed;
            }
        }
    }
}

/// The payload of a complete HTTP/1 message: the body de-chunked if the head
/// says `chunked` (falling back to the raw body if it does not decode).
pub fn decoded_body(msg: &HttpMessage) -> Vec<u8> {
    let chunked = header_tokens(msg, "transfer-encoding")
        .last()
        .is_some_and(|t| t == b"chunked");
    if chunked {
        if let Ok(body) = decode_chunked(msg.body()) {
            return body;
        }
    }
    msg.body().to_vec()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use proptest::prelude::*;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use tokio::io::ReadBuf;

    /// A reader that hands out its input in predetermined pieces.
    struct Pieces {
        chunks: std::collections::VecDeque<Vec<u8>>,
    }

    impl AsyncRead for Pieces {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            if let Some(mut c) = self.chunks.pop_front() {
                let n = c.len().min(buf.remaining());
                buf.put_slice(&c[..n]);
                if n < c.len() {
                    self.chunks.push_front(c.split_off(n));
                }
            }
            Poll::Ready(Ok(()))
        }
    }

    impl AsyncWrite for Pieces {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            b: &[u8],
        ) -> Poll<io::Result<usize>> {
            Poll::Ready(Ok(b.len()))
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    fn conn_split(input: &[u8], cuts: &[usize]) -> BufConn<Pieces> {
        let mut chunks = std::collections::VecDeque::new();
        let mut last = 0;
        let mut cuts: Vec<usize> = cuts.iter().map(|c| c % (input.len() + 1)).collect();
        cuts.sort_unstable();
        for c in cuts {
            if c > last {
                chunks.push_back(input[last..c].to_vec());
                last = c;
            }
        }
        chunks.push_back(input[last..].to_vec());
        BufConn::new(Pieces { chunks }, None)
    }

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
    }

    async fn read_message(
        conn: &mut BufConn<Pieces>,
        method: Option<&[u8]>,
    ) -> Result<(Bytes, Vec<u8>), FrameError> {
        let head = read_head(conn, DEFAULT_MAX_HEAD, method.is_none()).await?;
        let msg = HttpMessage::detect(head.clone());
        let framing = match method {
            None => request_framing(&msg)?,
            Some(m) => response_framing(&msg, m)?,
        };
        let mut reader = BodyReader::new(framing, DEFAULT_MAX_HEAD);
        let body = read_body_limited(conn, &mut reader, usize::MAX).await?;
        Ok((head, body.raw.to_vec()))
    }

    #[test]
    fn head_terminators() {
        assert_eq!(find_head_end(b"GET / HTTP/1.1\r\n\r\nX", 0), Some(18));
        assert_eq!(find_head_end(b"GET / HTTP/1.1\n\nX", 0), Some(16));
        assert_eq!(find_head_end(b"GET / HTTP/1.1\r\nA: b\r\n", 0), None);
    }

    #[test]
    fn keep_alive_with_two_requests_in_one_buffer() {
        rt().block_on(async {
            let input =
                b"POST /a HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc\r\nGET /b HTTP/1.1\r\n\r\n";
            let mut c = conn_split(input, &[]);
            let (h, b) = read_message(&mut c, None).await.unwrap();
            assert!(h.starts_with(b"POST /a"));
            assert_eq!(b, b"abc");
            let (h, b) = read_message(&mut c, None).await.unwrap();
            assert!(h.starts_with(b"GET /b"));
            assert!(b.is_empty());
            assert!(matches!(
                read_message(&mut c, None).await,
                Err(FrameError::Closed)
            ));
        });
    }

    #[test]
    fn head_too_large() {
        rt().block_on(async {
            let input = vec![b'a'; 2000];
            let mut c = conn_split(&input, &[100, 500]);
            let err = read_head(&mut c, 1000, true).await.unwrap_err();
            assert!(matches!(err, FrameError::HeadTooLarge { limit: 1000 }));
        });
    }

    #[test]
    fn truncated_head_is_unexpected_eof() {
        rt().block_on(async {
            let mut c = conn_split(b"GET / HTTP/1.1\r\nHost: x", &[]);
            let err = read_head(&mut c, 1000, true).await.unwrap_err();
            assert!(matches!(err, FrameError::UnexpectedEof));
        });
    }

    #[test]
    fn chunked_raw_kept_and_decoded() {
        let body = b"3;ext=1\r\nabc\r\n0A\r\n0123456789\r\n0\r\nX-T: 1\r\n\r\n";
        assert_eq!(decode_chunked(body).unwrap(), b"abc0123456789");
        rt().block_on(async {
            let mut input = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
            input.extend_from_slice(body);
            input.extend_from_slice(b"NEXT");
            let mut c = conn_split(&input, &[3, 50, 51, 60]);
            let (_, raw) = read_message(&mut c, Some(b"GET")).await.unwrap();
            assert_eq!(raw, body);
            assert_eq!(c.buffer(), b"NEXT");
        });
    }

    #[test]
    fn chunked_errors() {
        assert!(decode_chunked(b"zz\r\n").is_err());
        assert!(decode_chunked(b"3\r\nabcX").is_err());
        assert!(decode_chunked(b"3\r\nab").is_err());
        assert!(decode_chunked(b"FFFFFFFFFFFFFFFFFF\r\n").is_err());
        assert!(decode_chunked(&[b'1'; MAX_CHUNK_LINE + 2]).is_err());
    }

    #[test]
    fn response_framing_rules() {
        let r = |s: &[u8]| HttpMessage::response(s.to_vec());
        assert_eq!(
            response_framing(&r(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n"), b"HEAD").unwrap(),
            Framing::Empty
        );
        assert_eq!(
            response_framing(&r(b"HTTP/1.1 304 NM\r\nContent-Length: 5\r\n\r\n"), b"GET").unwrap(),
            Framing::Empty
        );
        assert_eq!(
            response_framing(&r(b"HTTP/1.1 200 OK\r\n\r\n"), b"GET").unwrap(),
            Framing::UntilClose
        );
        assert_eq!(
            response_framing(
                &r(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nTransfer-Encoding: gzip, chunked\r\n\r\n"),
                b"GET"
            )
            .unwrap(),
            Framing::Chunked
        );
        assert!(response_framing(
            &r(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Length: 6\r\n\r\n"),
            b"GET"
        )
        .is_err());
        assert_eq!(
            response_framing(
                &r(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Length: 5\r\n\r\n"),
                b"GET"
            )
            .unwrap(),
            Framing::Length(5)
        );
    }

    #[test]
    fn request_validation() {
        let q = |s: &[u8]| HttpMessage::request(s.to_vec());
        assert!(validate_request_head(&q(b"GET http://a/ HTTP/1.1\r\nHost: a\r\n\r\n")).is_ok());
        assert!(validate_request_head(&q(b"\x16\x03\x01\x02\x00\r\n\r\n")).is_err());
        assert!(validate_request_head(&q(b"GET / HTTP/2\r\n\r\n")).is_err());
        assert!(validate_request_head(&q(b"GET / HTTP/1.1\r\nnocolon\r\n\r\n")).is_err());
        assert!(request_framing(&q(b"POST / HTTP/1.1\r\nContent-Length: -1\r\n\r\n")).is_err());
        assert!(
            request_framing(&q(b"POST / HTTP/1.1\r\nTransfer-Encoding: gzip\r\n\r\n")).is_err()
        );
    }

    #[test]
    fn connection_close_rules() {
        let q = |s: &[u8]| HttpMessage::request(s.to_vec());
        assert!(!wants_close(&q(b"GET / HTTP/1.1\r\n\r\n")));
        assert!(wants_close(&q(
            b"GET / HTTP/1.1\r\nConnection: Keep-Alive, Close\r\n\r\n"
        )));
        assert!(wants_close(&q(b"GET / HTTP/1.0\r\n\r\n")));
        assert!(!wants_close(&q(
            b"GET / HTTP/1.0\r\nConnection: keep-alive\r\n\r\n"
        )));
    }

    fn chunked_strategy() -> impl Strategy<Value = (Vec<u8>, Vec<u8>)> {
        prop::collection::vec(prop::collection::vec(any::<u8>(), 1..40), 0..6).prop_map(|chunks| {
            let mut raw = Vec::new();
            let mut decoded = Vec::new();
            for c in &chunks {
                raw.extend_from_slice(format!("{:x}\r\n", c.len()).as_bytes());
                raw.extend_from_slice(c);
                raw.extend_from_slice(b"\r\n");
                decoded.extend_from_slice(c);
            }
            raw.extend_from_slice(b"0\r\n\r\n");
            (raw, decoded)
        })
    }

    proptest! {
        #[test]
        fn framing_is_independent_of_read_boundaries(
            (body, decoded) in chunked_strategy(),
            fixed in prop::collection::vec(any::<u8>(), 0..300),
            cuts in prop::collection::vec(any::<usize>(), 0..20),
        ) {
            let mut input = b"POST /x HTTP/1.1\r\nX-A: 1\r\nx-a: 2\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
            input.extend_from_slice(&body);
            input.extend_from_slice(format!("PUT /y HTTP/1.1\r\nContent-Length: {}\r\n\r\n", fixed.len()).as_bytes());
            input.extend_from_slice(&fixed);
            let mut c = conn_split(&input, &cuts);
            let (first, second) = rt().block_on(async {
                let a = read_message(&mut c, None).await.unwrap();
                let b = read_message(&mut c, None).await.unwrap();
                (a, b)
            });
            prop_assert!(first.0.ends_with(b"chunked\r\n\r\n"));
            prop_assert_eq!(&first.1, &body);
            prop_assert_eq!(decode_chunked(&first.1).unwrap(), decoded);
            prop_assert!(second.0.starts_with(b"PUT /y"));
            prop_assert_eq!(second.1, fixed);
        }

        #[test]
        fn step_never_panics_on_garbage(input in prop::collection::vec(any::<u8>(), 0..200)) {
            let _ = decode_chunked(&input);
            let _ = decode_strict(&input);
        }

        #[test]
        fn strict_accepts_every_well_formed_chunked_body((body, decoded) in chunked_strategy()) {
            prop_assert_eq!(decode_strict(&body).unwrap(), decoded);
        }

        #[test]
        fn request_head_validation_never_panics(input in prop::collection::vec(any::<u8>(), 0..200)) {
            let msg = HttpMessage::request(input);
            let _ = validate_request_head(&msg);
            let _ = framing_is_ambiguous(&msg);
            let _ = request_body_matches_framing(&msg);
        }

        #[test]
        fn response_framing_check_never_panics(input in prop::collection::vec(any::<u8>(), 0..200)) {
            let msg = HttpMessage::response(input);
            let _ = response_body_matches_framing(&msg, b"GET");
            let _ = response_body_matches_framing(&msg, b"HEAD");
        }
    }

    /// [`decode_chunked`] with the strict reader.
    fn decode_strict(raw: &[u8]) -> Result<Vec<u8>, FrameError> {
        let mut reader = BodyReader::strict(Framing::Chunked, usize::MAX);
        let mut out = Vec::new();
        let mut pos = 0;
        loop {
            let rest = raw.get(pos..).unwrap_or(b"");
            match reader.step(rest, true)? {
                Step::Done => return Ok(out),
                Step::NeedMore => return Err(FrameError::UnexpectedEof),
                Step::Piece { consumed, data } => {
                    out.extend_from_slice(&rest[data]);
                    pos += consumed;
                }
            }
        }
    }

    #[test]
    fn strict_chunked_rejects_leniencies_the_lenient_reader_accepts() {
        for body in [
            &b"5 junk\r\nabcde\r\n0\r\n\r\n"[..],
            b"5 \r\nabcde\r\n0\r\n\r\n",
            b"5\nabcde\r\n0\r\n\r\n",
            b"2\r\nxx\n0\r\n\r\n",
            b"0\r\n\n",
            b"0\r\nX-T: 1\n\r\n",
            b"0\r\nX-T: a\rb\r\n\r\n",
        ] {
            assert!(decode_chunked(body).is_ok(), "{body:?} is lenient-ok");
            assert!(decode_strict(body).is_err(), "{body:?} is strict-error");
        }
        for body in [&b"2;a\nxx\r\n0\r\n\r\n"[..], b"2;a\x00\r\nxx\r\n0\r\n\r\n"] {
            assert!(decode_strict(body).is_err(), "{body:?}");
        }
        assert_eq!(
            decode_strict(b"0A ;a=\"b\"\t; c\r\n0123456789\r\n0\r\nT: 1\r\n\r\n").unwrap(),
            b"0123456789"
        );
    }

    #[test]
    fn request_heads_with_parser_differentials_are_rejected() {
        let q = |s: &[u8]| HttpMessage::request(s.to_vec());
        for bad in [
            &b"POST / HTTP/1.1\r\nTransfer-Encoding : chunked\r\n\r\n"[..],
            b"POST / HTTP/1.1\r\nTransfer-Encoding:\r\n chunked\r\n\r\n",
            b"POST / HTTP/1.1\r\nX: y\rTransfer-Encoding: chunked\r\n\r\n",
            b"POST / HTTP/1.1\nTransfer-Encoding: chunked\n\n",
            b"POST / HTTP/1.1\r\nHost: a\n\r\n",
            b"GET / HTTP/1.1\r\nX: a\0b\r\n\r\n",
        ] {
            assert!(
                validate_request_head(&q(bad)).is_err(),
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
        assert!(validate_request_head(&q(b"GET / HTTP/1.1\r\nX:\ty \r\n\r\n")).is_ok());
        assert!(request_framing(&q(
            b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked, chunked\r\n\r\n"
        ))
        .is_err());
        assert_eq!(
            request_framing(&q(
                b"POST / HTTP/1.1\r\nTransfer-Encoding: gzip, chunked\r\n\r\n"
            ))
            .unwrap(),
            Framing::Chunked
        );
    }

    #[test]
    fn ambiguous_framing_detection() {
        let q = |s: &[u8]| HttpMessage::request(s.to_vec());
        let r = |s: &[u8]| HttpMessage::response(s.to_vec());
        assert!(framing_is_ambiguous(&q(
            b"POST / HTTP/1.1\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n"
        )));
        assert!(framing_is_ambiguous(&q(
            b"POST / HTTP/1.0\r\nTransfer-Encoding: chunked\r\n\r\n"
        )));
        assert!(framing_is_ambiguous(&r(
            b"HTTP/1.1 200 OK\r\nContent-Length:\r\n 5\r\n\r\n"
        )));
        assert!(framing_is_ambiguous(&r(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding : chunked\r\n\r\n"
        )));
        assert!(!framing_is_ambiguous(&q(
            b"POST / HTTP/1.1\r\nContent-Length: 1\r\n\r\nx"
        )));
        assert!(!framing_is_ambiguous(&r(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n"
        )));
    }

    #[test]
    fn body_must_match_declared_framing() {
        let q = |s: &[u8]| HttpMessage::request(s.to_vec());
        assert!(request_body_matches_framing(&q(b"GET / HTTP/1.1\r\n\r\n")));
        assert!(request_body_matches_framing(&q(
            b"POST / HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc"
        )));
        assert!(request_body_matches_framing(&q(
            b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n1\r\nx\r\n0\r\n\r\n"
        )));
        // A hook edit that left the head stale.
        assert!(!request_body_matches_framing(&q(
            b"POST / HTTP/1.1\r\nContent-Length: 3\r\n\r\nabcdef"
        )));
        assert!(!request_body_matches_framing(&q(
            b"GET / HTTP/1.1\r\n\r\nGET /smuggled HTTP/1.1\r\n\r\n"
        )));
        assert!(!request_body_matches_framing(&q(
            b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\nEXTRA"
        )));
    }

    #[test]
    fn response_body_must_match_declared_framing() {
        let r = |s: &[u8]| HttpMessage::response(s.to_vec());
        let ok = |s: &[u8], m: &[u8]| response_body_matches_framing(&r(s), m);
        assert!(ok(
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi",
            b"GET"
        ));
        assert!(ok(b"HTTP/1.1 204 No Content\r\n\r\n", b"GET"));
        // HEAD and 304 carry no body whatever Content-Length says.
        assert!(ok(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n", b"HEAD"));
        assert!(ok(
            b"HTTP/1.1 304 Not Modified\r\nContent-Length: 9\r\n\r\n",
            b"GET"
        ));
        assert!(ok(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n0\r\n\r\n",
            b"GET"
        ));
        assert!(!ok(
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhiya",
            b"GET"
        ));
        assert!(!ok(
            b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhi",
            b"GET"
        ));
        assert!(!ok(
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi",
            b"HEAD"
        ));
        assert!(!ok(b"HTTP/1.1 204 No Content\r\n\r\nx", b"GET"));
        assert!(!ok(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n",
            b"GET"
        ));
        // Read-until-close and unparseable framing never "match".
        assert!(!ok(b"HTTP/1.1 200 OK\r\n\r\nbody", b"GET"));
        assert!(!ok(b"HTTP/1.1 200 OK\r\nContent-Length: x\r\n\r\n", b"GET"));
    }
}
