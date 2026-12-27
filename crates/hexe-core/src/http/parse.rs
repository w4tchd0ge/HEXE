//! Lenient, span-exact parser for HTTP/1-style message text.
//!
//! The parser never fails and never touches the bytes it reads: whatever the
//! input, it produces a [`ParsedMessage`] whose every [`Span`] is in bounds.
//! Malformed input degrades gracefully (a header line without `:` becomes a
//! name-only header, a missing blank line yields an empty body, and so on),
//! because an intercepting proxy has to display whatever it is handed.
//!
//! Line endings are recognised as CRLF or bare LF; each line records which one
//! it used so edits can preserve the original style. A lone CR is ordinary
//! line content.

use super::multipart::{parse_multipart, unquote, Multipart};
use super::span::Span;
use super::token::{Region, Token, TokenKind};

/// Whether a message is a request or a response; decides start-line parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MessageKind {
    /// A request: `METHOD target VERSION`.
    Request,
    /// A response: `VERSION code reason`.
    Response,
}

/// The terminator recorded for one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LineEnding {
    /// `\r\n`.
    Crlf,
    /// A bare `\n`.
    Lf,
    /// The line runs to the end of the buffer with no terminator.
    Missing,
}

impl LineEnding {
    /// The terminator bytes (empty for [`LineEnding::Missing`]).
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::Crlf => b"\r\n",
            Self::Lf => b"\n",
            Self::Missing => b"",
        }
    }
}

/// The line-ending style of a message's head (start-line, headers, blank line).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LineEndingStyle {
    /// Every terminated head line ends in CRLF.
    Crlf,
    /// Every terminated head line ends in a bare LF.
    Lf,
    /// Both CRLF and bare LF occur.
    Mixed,
    /// No head line is terminated (e.g. a lone start-line).
    None,
}

/// The protocol version named in the start-line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HttpVersion {
    /// `HTTP/1.0`.
    Http10,
    /// `HTTP/1.1`.
    Http11,
    /// `HTTP/2` or `HTTP/2.0`: displayed as synthesised HTTP/1-style text.
    Http2,
    /// `HTTP/3` or `HTTP/3.0`.
    Http3,
    /// Anything else (kept verbatim in the raw bytes).
    Other,
}

impl HttpVersion {
    /// Classifies a version token such as `HTTP/1.1`.
    pub fn from_token(token: &[u8]) -> Self {
        match token {
            b"HTTP/1.0" => Self::Http10,
            b"HTTP/1.1" => Self::Http11,
            b"HTTP/2" | b"HTTP/2.0" => Self::Http2,
            b"HTTP/3" | b"HTTP/3.0" => Self::Http3,
            _ => Self::Other,
        }
    }
}

/// One physical line: content plus terminator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    /// The line's bytes, excluding the terminator.
    pub content: Span,
    /// The terminator bytes (empty when [`LineEnding::Missing`]).
    pub ending: Span,
    /// Which terminator was used.
    pub line_ending: LineEnding,
}

/// A `name[=value]` pair: query and body parameters, cookies, cookie attributes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Param {
    /// The whole pair, from the first byte of the name to the end of the value.
    pub span: Span,
    /// The name (raw, percent-encoding left as-is).
    pub name: Span,
    /// The `=` delimiter, if present.
    pub eq: Option<Span>,
    /// The value (raw); `None` without `=`, empty for `name=`.
    pub value: Option<Span>,
}

/// The parsed request-line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestLine {
    /// The method token (may be empty for an empty start-line).
    pub method: Span,
    /// The request-target, if any. Embedded spaces are kept in the target.
    pub target: Option<Span>,
    /// The version token, if the line ends in something starting `HTTP/`.
    pub version: Option<Span>,
    /// Scheme of an absolute-form target (`http` in `http://h/p`).
    pub scheme: Option<Span>,
    /// Authority of an absolute-form or `CONNECT` authority-form target.
    pub authority: Option<Span>,
    /// The host inside [`RequestLine::authority`] (user info and port
    /// excluded; an IPv6 literal keeps its brackets).
    pub host: Option<Span>,
    /// The port inside [`RequestLine::authority`], if it names one.
    pub port: Option<Span>,
    /// The path (empty for authority-form targets).
    pub path: Span,
    /// Non-empty `/`-separated path segments, without the slashes.
    pub path_segments: Vec<Span>,
    /// The `?` that starts the query.
    pub query_delimiter: Option<Span>,
    /// The query string after `?` (up to `#` or the end of the target).
    pub query: Option<Span>,
    /// Query parameters in order; empty pieces (`a&&b`) produce no entry.
    pub query_params: Vec<Param>,
    /// The `&` delimiters between query parameters.
    pub query_separators: Vec<Span>,
    /// The fragment after `#`, if a client sent one.
    pub fragment: Option<Span>,
}

/// The parsed status-line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusLine {
    /// The version token (first token on the line; may be empty).
    pub version: Span,
    /// The status code token, if present.
    pub status_code: Option<Span>,
    /// The reason phrase (rest of the line, trailing whitespace trimmed).
    pub reason: Option<Span>,
}

/// The start-line, interpreted per [`MessageKind`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartLine {
    /// A request-line.
    Request(Box<RequestLine>),
    /// A status-line.
    Response(StatusLine),
}

/// One header field, possibly spanning obsolete folded continuation lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// The logical line: name through the last continuation, excluding the
    /// final terminator.
    pub line: Span,
    /// The field name (trailing whitespace before `:` excluded).
    pub name: Span,
    /// `:` plus surrounding whitespace; `None` for a line without a colon.
    pub separator: Option<Span>,
    /// The value with surrounding whitespace trimmed. With obsolete line
    /// folding the inner line breaks are part of the value.
    pub value: Span,
    /// The final terminator.
    pub ending: Span,
    /// Which terminator ends the logical line.
    pub line_ending: LineEnding,
    /// True if continuation lines were folded into this header.
    pub folded: bool,
}

impl Header {
    /// The full logical line including its terminator.
    pub const fn full_span(&self) -> Span {
        Span::new(self.line.start, self.ending.end)
    }
}

/// One cookie from a `Cookie` request header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cookie {
    /// Index into [`ParsedMessage::headers`] of the header it came from.
    pub header_index: usize,
    /// The cookie's name/value pair (values may contain `=`).
    pub pair: Param,
}

/// One `Set-Cookie` response header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetCookie {
    /// Index into [`ParsedMessage::headers`] of the header it came from.
    pub header_index: usize,
    /// The cookie being set.
    pub pair: Param,
    /// Attributes such as `Path=/` or `HttpOnly`, in order.
    pub attributes: Vec<Param>,
}

/// How the body carries parameters, decided from `Content-Type`.
///
/// Url-encoded bodies are parsed into [`ParsedMessage::body_params`];
/// multipart bodies with a boundary are split into parts
/// ([`ParsedMessage::multipart`], see [`super::multipart`]) whose named parts
/// also become body params. Finer body structure (JSON, markup) comes from
/// [`super::body`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyParamFormat {
    /// `application/x-www-form-urlencoded`.
    UrlEncoded,
    /// `multipart/*`, with the span of the `boundary` parameter value if present.
    Multipart {
        /// The raw boundary value (quotes included if the sender quoted it).
        boundary: Option<Span>,
    },
}

/// All span-exact views of one raw message. Produced lazily and cached by
/// [`HttpMessage`](super::HttpMessage).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMessage {
    /// The start-line as a physical line.
    pub start_line: Line,
    /// The interpreted start-line.
    pub start: StartLine,
    /// Header fields in wire order (duplicates kept).
    pub headers: Vec<Header>,
    /// The empty line ending the head, if present (its terminator bytes).
    pub blank_line: Option<Span>,
    /// Everything after the blank line; empty at the end of the buffer when
    /// there is no blank line.
    pub body: Span,
    /// Cookies from every `Cookie` header.
    pub cookies: Vec<Cookie>,
    /// Every `Set-Cookie` header.
    pub set_cookies: Vec<SetCookie>,
    /// How the body carries parameters, if it does.
    pub body_param_format: Option<BodyParamFormat>,
    /// Parts of a `multipart/*` body with a usable boundary (checklist C2).
    pub multipart: Option<Multipart>,
    /// Body parameters: url-encoded pairs, or named multipart parts (name =
    /// the `name="…"` value inside the quotes, value = the part body, `eq` =
    /// `None`; [`Param::span`] then runs from the name to the end of the
    /// part body).
    pub body_params: Vec<Param>,
    /// The `&` delimiters between body parameters.
    pub body_param_separators: Vec<Span>,
    /// True if a url-encoded body has more than [`MAX_BODY_PARAMS`]
    /// parameters; the excess is not modelled.
    pub body_params_truncated: bool,
    /// Line-ending style of the head.
    pub line_ending_style: LineEndingStyle,
    /// Contiguous region classification tiling the whole buffer, in order.
    pub regions: Vec<(Span, Region)>,
    /// Every non-empty token, sorted by start offset (tokens may nest).
    pub tokens: Vec<Token>,
}

impl ParsedMessage {
    /// The request-line, if this is a request.
    pub fn request_line(&self) -> Option<&RequestLine> {
        match &self.start {
            StartLine::Request(r) => Some(r.as_ref()),
            StartLine::Response(_) => None,
        }
    }

    /// The status-line, if this is a response.
    pub fn status_line(&self) -> Option<&StatusLine> {
        match &self.start {
            StartLine::Response(s) => Some(s),
            StartLine::Request(_) => None,
        }
    }

    /// Span of the header block (all header lines with terminators), if any.
    pub fn header_block(&self) -> Option<Span> {
        let first = self.headers.first()?;
        let last = self.headers.last()?;
        Some(Span::new(first.line.start, last.ending.end))
    }
}

pub(crate) const fn is_ws(b: u8) -> bool {
    b == b' ' || b == b'\t'
}

/// Byte at `i`, or `None` past the end.
pub(crate) fn at(buf: &[u8], i: usize) -> Option<u8> {
    buf.get(i).copied()
}

/// First offset in `span` whose byte satisfies `pred`, else `span.end`.
pub(crate) fn find_in(buf: &[u8], span: Span, pred: impl Fn(u8) -> bool) -> usize {
    span.slice(buf)
        .iter()
        .position(|&b| pred(b))
        .map_or(span.end, |p| span.start + p)
}

/// `span` with leading whitespace removed.
pub(crate) fn trim_start(buf: &[u8], span: Span) -> Span {
    Span::new(find_in(buf, span, |b| !is_ws(b)), span.end)
}

/// `span` with trailing whitespace removed.
pub(crate) fn trim_end(buf: &[u8], span: Span) -> Span {
    let s = span.slice(buf);
    let keep = s.iter().rposition(|&b| !is_ws(b)).map_or(0, |p| p + 1);
    Span::new(span.start, span.start + keep)
}

pub(crate) fn trim(buf: &[u8], span: Span) -> Span {
    trim_end(buf, trim_start(buf, span))
}

/// Whitespace inside a header value, including the CR/LF that obsolete line
/// folding leaves between continuation lines.
const fn is_lws(b: u8) -> bool {
    is_ws(b) || b == b'\r' || b == b'\n'
}

/// `span` with leading and trailing [`is_lws`] bytes removed.
pub(crate) fn trim_lws(buf: &[u8], span: Span) -> Span {
    let start = find_in(buf, span, |b| !is_lws(b));
    let s = Span::new(start, span.end).slice(buf);
    let keep = s.iter().rposition(|&b| !is_lws(b)).map_or(0, |p| p + 1);
    Span::new(start, start + keep)
}

/// `span` without its trailing CR and LF bytes. Many tools end a form body
/// with a line break; it is not part of the last value (QA-35).
pub(crate) fn trim_line_breaks(buf: &[u8], span: Span) -> Span {
    let s = span.slice(buf);
    let keep = s
        .iter()
        .rposition(|&b| b != b'\r' && b != b'\n')
        .map_or(0, |p| p + 1);
    Span::new(span.start, span.start + keep)
}

/// Reads the line starting at `from`.
fn next_line(buf: &[u8], from: usize) -> Line {
    let rest = buf.get(from..).unwrap_or_default();
    match rest.iter().position(|&b| b == b'\n') {
        Some(p) => {
            let nl = from + p;
            if p > 0 && at(buf, nl - 1) == Some(b'\r') {
                Line {
                    content: Span::new(from, nl - 1),
                    ending: Span::new(nl - 1, nl + 1),
                    line_ending: LineEnding::Crlf,
                }
            } else {
                Line {
                    content: Span::new(from, nl),
                    ending: Span::new(nl, nl + 1),
                    line_ending: LineEnding::Lf,
                }
            }
        }
        None => {
            let end = buf.len().max(from);
            Line {
                content: Span::new(from, end),
                ending: Span::empty(end),
                line_ending: LineEnding::Missing,
            }
        }
    }
}

/// At most this many parameters (and separators) of a url-encoded body are
/// modelled; the rest of the body stays plain bytes. Bodies are parsed
/// eagerly on untrusted traffic of any size, and each parameter costs about
/// 60 times the two bytes it can be written in.
pub const MAX_BODY_PARAMS: usize = 65_536;

/// Splits `span` on `sep` into `name[=value]` pairs plus the separator spans.
/// With `trim_ws`, whitespace (and CR/LF left by obsolete line folding)
/// around pieces, names and values is excluded (cookie syntax); otherwise everything is kept raw (query/form syntax).
pub(crate) fn parse_params(
    buf: &[u8],
    span: Span,
    sep: u8,
    trim_ws: bool,
) -> (Vec<Param>, Vec<Span>) {
    let (params, seps, _) = parse_params_max(buf, span, sep, trim_ws, usize::MAX);
    (params, seps)
}

/// The parameters of a url-encoded body, at most [`MAX_BODY_PARAMS`]; true
/// if there were more.
pub(crate) fn parse_form(buf: &[u8], body: Span) -> (Vec<Param>, Vec<Span>, bool) {
    let body = trim_line_breaks(buf, body);
    parse_params_max(buf, body, b'&', false, MAX_BODY_PARAMS)
}

/// [`parse_params`], stopping after `max` pieces (empty ones count: each
/// has a separator); the last value says whether it stopped early.
fn parse_params_max(
    buf: &[u8],
    span: Span,
    sep: u8,
    trim_ws: bool,
    max: usize,
) -> (Vec<Param>, Vec<Span>, bool) {
    let mut params = Vec::new();
    let mut seps = Vec::new();
    let mut i = span.start;
    loop {
        let end = find_in(buf, Span::new(i, span.end), |b| b == sep);
        let mut piece = Span::new(i, end);
        if trim_ws {
            piece = trim_lws(buf, piece);
        }
        if !piece.is_empty() {
            let eq = find_in(buf, piece, |b| b == b'=');
            let param = if eq < piece.end {
                let (mut name, mut value) =
                    (Span::new(piece.start, eq), Span::new(eq + 1, piece.end));
                if trim_ws {
                    name = trim_lws(buf, name);
                    value = trim_lws(buf, value);
                }
                Param {
                    span: piece,
                    name,
                    eq: Some(Span::new(eq, eq + 1)),
                    value: Some(value),
                }
            } else {
                Param {
                    span: piece,
                    name: piece,
                    eq: None,
                    value: None,
                }
            };
            params.push(param);
        }
        if end < span.end {
            if seps.len() + 1 >= max {
                return (params, seps, true);
            }
            seps.push(Span::new(end, end + 1));
            i = end + 1;
        } else {
            break;
        }
    }
    (params, seps, false)
}

/// One `name[=value]` parameter of a structured header value such as
/// `Content-Type` or `Content-Disposition` (`; charset="utf-8"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HeaderParam {
    /// The parameter name (whitespace trimmed).
    pub name: Span,
    /// The raw value, quotes included.
    pub raw_value: Option<Span>,
    /// The value with surrounding quotes removed (escapes left as-is).
    pub value: Option<Span>,
}

/// Splits a header-parameter list on `;`, honouring quoted strings (a `;`
/// inside `"…"` does not split, `\"` does not close). Linear and lenient: an
/// unterminated quote runs to the end of `span`.
pub(crate) fn parse_header_params(buf: &[u8], span: Span) -> Vec<HeaderParam> {
    let end = span.end.min(buf.len());
    let mut out = Vec::new();
    let mut i = span.start;
    while i < end {
        while i < end && matches!(at(buf, i), Some(b';' | b' ' | b'\t' | b'\r' | b'\n')) {
            i += 1;
        }
        if i >= end {
            break;
        }
        let name_start = i;
        while i < end && !matches!(at(buf, i), Some(b'=' | b';')) {
            i += 1;
        }
        let name = trim_lws(buf, Span::new(name_start, i));
        let mut param = HeaderParam {
            name,
            raw_value: None,
            value: None,
        };
        if at(buf, i) == Some(b'=') {
            i += 1;
            while i < end && at(buf, i).is_some_and(is_ws) {
                i += 1;
            }
            if i < end && at(buf, i) == Some(b'"') {
                let open = i;
                i += 1;
                let mut closed = false;
                while i < end {
                    match at(buf, i) {
                        Some(b'\\') => i += 2,
                        Some(b'"') => {
                            closed = true;
                            break;
                        }
                        _ => i += 1,
                    }
                }
                let inner_end = i.min(end);
                let raw_end = if closed { inner_end + 1 } else { inner_end };
                param.raw_value = Some(Span::new(open, raw_end));
                param.value = Some(Span::new(open + 1, inner_end));
                i = raw_end;
                while i < end && at(buf, i) != Some(b';') {
                    i += 1;
                }
            } else {
                let value_start = i;
                while i < end && at(buf, i) != Some(b';') {
                    i += 1;
                }
                let v = trim_lws(buf, Span::new(value_start, i));
                param.raw_value = Some(v);
                param.value = Some(v);
            }
        }
        out.push(param);
    }
    out
}

/// Splits a header value into its media/disposition type (before the first
/// `;`, trimmed) and the span of the parameter list after it.
pub(crate) fn split_header_value(buf: &[u8], value: Span) -> (Span, Span) {
    let semi = find_in(buf, value, |b| b == b';');
    (
        trim(buf, Span::new(value.start, semi)),
        Span::new(semi, value.end),
    )
}

fn parse_request_line(buf: &[u8], line: Span) -> RequestLine {
    let line = trim_end(buf, line);
    let method = Span::new(line.start, find_in(buf, line, is_ws));
    let rest = trim_start(buf, Span::new(method.end, line.end));
    let mut rl = RequestLine {
        method,
        target: None,
        version: None,
        scheme: None,
        authority: None,
        host: None,
        port: None,
        path: Span::empty(method.end),
        path_segments: Vec::new(),
        query_delimiter: None,
        query: None,
        query_params: Vec::new(),
        query_separators: Vec::new(),
        fragment: None,
    };
    if rest.is_empty() {
        return rl;
    }
    // Version is the last whitespace-separated token if it looks like one;
    // everything between method and version is the target (spaces and all),
    // so malformed targets used in testing stay intact.
    let last_ws = rest.slice(buf).iter().rposition(|&b| is_ws(b));
    let target = match last_ws {
        Some(p)
            if Span::new(rest.start + p + 1, rest.end)
                .slice(buf)
                .starts_with(b"HTTP/") =>
        {
            rl.version = Some(Span::new(rest.start + p + 1, rest.end));
            trim_end(buf, Span::new(rest.start, rest.start + p))
        }
        _ => rest,
    };
    rl.target = Some(target);
    parse_target(buf, target, &mut rl);
    rl
}

fn parse_target(buf: &[u8], t: Span, rl: &mut RequestLine) {
    let tb = t.slice(buf);
    let mut path_start = t.start;
    if rl.method.slice(buf).eq_ignore_ascii_case(b"CONNECT") && !tb.starts_with(b"/") {
        rl.authority = Some(t);
        (rl.host, rl.port) = split_authority(buf, t);
        rl.path = Span::empty(t.end);
        return;
    }
    if !tb.starts_with(b"/") {
        if let Some(p) = tb.windows(3).position(|w| w == b"://") {
            let scheme_ok = p > 0
                && tb
                    .get(..p)
                    .unwrap_or_default()
                    .iter()
                    .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'));
            if scheme_ok {
                rl.scheme = Some(Span::new(t.start, t.start + p));
                let auth_start = t.start + p + 3;
                let auth_end = find_in(buf, Span::new(auth_start, t.end), |b| {
                    matches!(b, b'/' | b'?' | b'#')
                });
                let authority = Span::new(auth_start, auth_end);
                rl.authority = Some(authority);
                (rl.host, rl.port) = split_authority(buf, authority);
                path_start = auth_end;
            }
        }
    }
    let path_end = find_in(buf, Span::new(path_start, t.end), |b| {
        b == b'?' || b == b'#'
    });
    rl.path = Span::new(path_start, path_end);
    let mut seg_start = path_start;
    for i in path_start..=path_end {
        if i == path_end || at(buf, i) == Some(b'/') {
            if i > seg_start {
                rl.path_segments.push(Span::new(seg_start, i));
            }
            seg_start = i + 1;
        }
    }
    let mut frag_from = path_end;
    if path_end < t.end && at(buf, path_end) == Some(b'?') {
        rl.query_delimiter = Some(Span::new(path_end, path_end + 1));
        let q = Span::new(
            path_end + 1,
            find_in(buf, Span::new(path_end + 1, t.end), |b| b == b'#'),
        );
        let (params, seps) = parse_params(buf, q, b'&', false);
        rl.query = Some(q);
        rl.query_params = params;
        rl.query_separators = seps;
        frag_from = q.end;
    }
    if frag_from < t.end && at(buf, frag_from) == Some(b'#') {
        rl.fragment = Some(Span::new(frag_from + 1, t.end));
    }
}

/// Host and port of an authority `[userinfo@]host[:port]`. The host keeps
/// an IPv6 literal's brackets; a port is only split off when everything
/// after the last `:` is digits (so an unbracketed IPv6 address stays one
/// host). Empty parts are `None`. Lenient: never fails.
pub(crate) fn split_authority(buf: &[u8], a: Span) -> (Option<Span>, Option<Span>) {
    let end = a.end.min(buf.len());
    let bytes = buf.get(a.start..end).unwrap_or_default();
    let host_start = a.start + bytes.iter().rposition(|&b| b == b'@').map_or(0, |i| i + 1);
    let rest = buf.get(host_start..end).unwrap_or_default();
    let non_empty = |s: Span| (!s.is_empty()).then_some(s);
    if rest.first() == Some(&b'[') {
        return match rest.iter().position(|&b| b == b']') {
            Some(close) => {
                let host = Span::new(host_start, host_start + close + 1);
                // Digits only, as for an unbracketed host (`[::1]:x` names
                // no port).
                let port = (rest.get(close + 1) == Some(&b':')
                    && rest
                        .get(close + 2..)
                        .is_some_and(|p| p.iter().all(u8::is_ascii_digit)))
                .then(|| Span::new(host.end + 1, end))
                .and_then(non_empty);
                (Some(host), port)
            }
            None => (non_empty(Span::new(host_start, end)), None),
        };
    }
    match rest.iter().rposition(|&b| b == b':') {
        Some(colon)
            if rest
                .get(colon + 1..)
                .is_some_and(|p| p.iter().all(u8::is_ascii_digit))
                && rest.iter().filter(|&&b| b == b':').count() == 1 =>
        {
            let host = Span::new(host_start, host_start + colon);
            let port = Span::new(host.end + 1, end);
            (non_empty(host), non_empty(port))
        }
        _ => (non_empty(Span::new(host_start, end)), None),
    }
}

fn parse_status_line(buf: &[u8], line: Span) -> StatusLine {
    let line = trim_end(buf, line);
    let version = Span::new(line.start, find_in(buf, line, is_ws));
    let rest = trim_start(buf, Span::new(version.end, line.end));
    let code_end = find_in(buf, rest, is_ws);
    let status_code = (code_end > rest.start).then(|| Span::new(rest.start, code_end));
    let reason = trim_start(buf, Span::new(code_end, rest.end));
    StatusLine {
        version,
        status_code,
        reason: (!reason.is_empty()).then_some(reason),
    }
}

pub(crate) fn parse_header(buf: &[u8], line: Line) -> Header {
    let c = line.content;
    let colon = find_in(buf, c, |b| b == b':');
    let (name, separator, value) = if colon < c.end {
        let name = trim_end(buf, Span::new(c.start, colon));
        let value_start = find_in(buf, Span::new(colon + 1, c.end), |b| !is_ws(b));
        let sep = Span::new(name.end, value_start);
        (
            name,
            Some(sep),
            trim_end(buf, Span::new(value_start, c.end)),
        )
    } else {
        (c, None, Span::empty(c.end))
    };
    Header {
        line: c,
        name,
        separator,
        value,
        ending: line.ending,
        line_ending: line.line_ending,
        folded: false,
    }
}

/// Folds continuation `line` into `h` (obsolete line folding).
pub(crate) fn fold_into(buf: &[u8], h: &mut Header, line: Line) {
    let start = if h.value.is_empty() {
        trim_start(buf, line.content).start
    } else {
        h.value.start
    };
    h.value = trim_end(buf, Span::new(start, line.content.end));
    h.line = Span::new(h.line.start, line.content.end);
    h.ending = line.ending;
    h.line_ending = line.line_ending;
    h.folded = true;
}

pub(crate) fn header_is(buf: &[u8], h: &Header, name: &[u8]) -> bool {
    h.name.slice(buf).eq_ignore_ascii_case(name)
}

fn body_param_format(buf: &[u8], headers: &[Header]) -> Option<BodyParamFormat> {
    let ct = headers
        .iter()
        .find(|h| header_is(buf, h, b"content-type"))?;
    let (media, params) = split_header_value(buf, ct.value);
    let media = media.slice(buf);
    if media.eq_ignore_ascii_case(b"application/x-www-form-urlencoded") {
        return Some(BodyParamFormat::UrlEncoded);
    }
    if media.len() >= 10
        && media
            .get(..10)
            .is_some_and(|m| m.eq_ignore_ascii_case(b"multipart/"))
    {
        let boundary = parse_header_params(buf, params)
            .iter()
            .find(|p| p.name.slice(buf).eq_ignore_ascii_case(b"boundary"))
            .and_then(|p| p.raw_value);
        return Some(BodyParamFormat::Multipart { boundary });
    }
    None
}

/// Offset where the head of `buf` ends and its body starts: just past the
/// first blank line after the start line, or `buf.len()` when there is none
/// (all of it is head). The same rule [`parse`] applies for either message
/// kind (`parse(buf, kind).body.start`), without parsing anything else.
pub fn head_end(buf: &[u8]) -> usize {
    let len = buf.len();
    let start_line = next_line(buf, 0);
    if start_line.line_ending == LineEnding::Missing {
        return len;
    }
    let mut pos = start_line.ending.end;
    while pos < len {
        let line = next_line(buf, pos);
        pos = line.ending.end;
        if line.content.is_empty() {
            return line.ending.end;
        }
        if line.line_ending == LineEnding::Missing {
            break;
        }
    }
    len
}

/// Parses `buf` as a message of the given kind. Never fails, never panics.
pub fn parse(buf: &[u8], kind: MessageKind) -> ParsedMessage {
    let len = buf.len();
    let start_line = next_line(buf, 0);
    let start = match kind {
        MessageKind::Request => {
            StartLine::Request(Box::new(parse_request_line(buf, start_line.content)))
        }
        MessageKind::Response => StartLine::Response(parse_status_line(buf, start_line.content)),
    };

    let mut headers: Vec<Header> = Vec::new();
    let mut blank_line = None;
    let mut pos = start_line.ending.end;
    let mut endings = vec![start_line.line_ending];
    if start_line.line_ending != LineEnding::Missing {
        while pos < len {
            let line = next_line(buf, pos);
            endings.push(line.line_ending);
            pos = line.ending.end;
            if line.content.is_empty() {
                blank_line = Some(line.ending);
                break;
            }
            let continues = at(buf, line.content.start).is_some_and(is_ws);
            match headers.last_mut() {
                Some(prev) if continues => fold_into(buf, prev, line),
                _ => headers.push(parse_header(buf, line)),
            }
            if line.line_ending == LineEnding::Missing {
                break;
            }
        }
    }
    let body = match blank_line {
        Some(b) => Span::new(b.end, len),
        None => Span::empty(len),
    };

    let mut cookies = Vec::new();
    let mut set_cookies = Vec::new();
    for (i, h) in headers.iter().enumerate() {
        if header_is(buf, h, b"cookie") {
            let (pairs, _) = parse_params(buf, h.value, b';', true);
            cookies.extend(pairs.into_iter().map(|pair| Cookie {
                header_index: i,
                pair,
            }));
        } else if header_is(buf, h, b"set-cookie") {
            let (mut pairs, _) = parse_params(buf, h.value, b';', true);
            if !pairs.is_empty() {
                let pair = pairs.remove(0);
                set_cookies.push(SetCookie {
                    header_index: i,
                    pair,
                    attributes: pairs,
                });
            }
        }
    }

    let body_param_format = body_param_format(buf, &headers);
    let mut multipart = None;
    let mut body_params_truncated = false;
    let (body_params, body_param_separators) = match body_param_format {
        Some(BodyParamFormat::UrlEncoded) => {
            let (params, seps, truncated) = parse_form(buf, body);
            body_params_truncated = truncated;
            (params, seps)
        }
        Some(BodyParamFormat::Multipart {
            boundary: Some(raw),
        }) => {
            multipart = parse_multipart(buf, body, unquote(buf, raw));
            let params = multipart
                .as_ref()
                .map(Multipart::params)
                .unwrap_or_default();
            (params, Vec::new())
        }
        _ => (Vec::new(), Vec::new()),
    };

    let has_crlf = endings.contains(&LineEnding::Crlf);
    let has_lf = endings.contains(&LineEnding::Lf);
    let line_ending_style = match (has_crlf, has_lf) {
        (true, true) => LineEndingStyle::Mixed,
        (true, false) => LineEndingStyle::Crlf,
        (false, true) => LineEndingStyle::Lf,
        (false, false) => LineEndingStyle::None,
    };

    let mut parsed = ParsedMessage {
        start_line,
        start,
        headers,
        blank_line,
        body,
        cookies,
        set_cookies,
        body_param_format,
        multipart,
        body_params,
        body_param_separators,
        body_params_truncated,
        line_ending_style,
        regions: Vec::new(),
        tokens: Vec::new(),
    };
    parsed.regions = build_regions(&parsed);
    parsed.tokens = build_tokens(buf, &parsed);
    parsed
}

fn build_regions(p: &ParsedMessage) -> Vec<(Span, Region)> {
    let mut out = Vec::with_capacity(2 + p.headers.len() * 3);
    let mut push = |s: Span, r: Region| {
        if !s.is_empty() {
            out.push((s, r));
        }
    };
    push(
        Span::new(p.start_line.content.start, p.start_line.ending.end),
        Region::StartLine,
    );
    for h in &p.headers {
        push(Span::new(h.line.start, h.name.end), Region::HeaderName);
        let value_from = match h.separator {
            Some(sep) => {
                push(sep, Region::HeaderSeparator);
                sep.end
            }
            None => h.name.end,
        };
        push(Span::new(value_from, h.ending.end), Region::HeaderValue);
    }
    if let Some(b) = p.blank_line {
        push(b, Region::BlankLine);
    }
    push(p.body, Region::Body);
    out
}

/// The inside of a double-quoted value (`"x y"` → `x y`), if it is one.
fn quoted_inner(buf: &[u8], v: Span) -> Option<Span> {
    let b = v.slice(buf);
    (b.len() > 2 && b.first() == Some(&b'"') && b.last() == Some(&b'"'))
        .then(|| Span::new(v.start + 1, v.end - 1))
}

fn build_tokens(buf: &[u8], p: &ParsedMessage) -> Vec<Token> {
    let mut out = Vec::new();
    let mut push = |kind: TokenKind, span: Span| {
        if !span.is_empty() {
            out.push(Token { kind, span });
        }
    };
    let mut push_pair = |name_kind: TokenKind, value_kind: TokenKind, pair: &Param| {
        push(name_kind, pair.name);
        if let Some(v) = pair.value {
            push(value_kind, v);
            if value_kind == TokenKind::CookieValue {
                if let Some(inner) = quoted_inner(buf, v) {
                    push(TokenKind::CookieValueContent, inner);
                }
            }
        }
    };
    use TokenKind as K;
    match &p.start {
        StartLine::Request(rl) => {
            for qp in &rl.query_params {
                push_pair(K::QueryParamName, K::QueryParamValue, qp);
            }
        }
        StartLine::Response(_) => {}
    }
    for c in &p.cookies {
        push_pair(K::CookieName, K::CookieValue, &c.pair);
    }
    for c in &p.set_cookies {
        push_pair(K::CookieName, K::CookieValue, &c.pair);
        for a in &c.attributes {
            push_pair(K::CookieAttributeName, K::CookieAttributeValue, a);
        }
    }
    for bp in &p.body_params {
        push_pair(K::BodyParamName, K::BodyParamValue, bp);
    }
    if let Some(mp) = &p.multipart {
        for (kind, span) in mp.extra_tokens() {
            push(kind, span);
        }
    }
    match &p.start {
        StartLine::Request(rl) => {
            push(K::Method, rl.method);
            if let Some(a) = rl.authority {
                push(K::Authority, a);
                // A host that is the whole authority adds nothing to select.
                if let Some(h) = rl.host.filter(|h| *h != a) {
                    push(K::Host, h);
                }
                if let Some(port) = rl.port {
                    push(K::Port, port);
                }
            }
            for &s in &rl.path_segments {
                push(K::PathSegment, s);
            }
            if let Some(f) = rl.fragment {
                push(K::Fragment, f);
            }
            if let Some(v) = rl.version {
                push(K::Version, v);
            }
        }
        StartLine::Response(sl) => {
            push(K::Version, sl.version);
            if let Some(c) = sl.status_code {
                push(K::StatusCode, c);
            }
            if let Some(r) = sl.reason {
                push(K::ReasonPhrase, r);
            }
        }
    }
    for h in &p.headers {
        if h.separator.is_some() {
            push(K::HeaderName, h.name);
        }
        push(K::HeaderValue, h.value);
        // `Host: h:8080` selects the host on a double-click, then the value.
        if header_is(buf, h, b"host") {
            let (host, port) = split_authority(buf, h.value);
            if let Some(host) = host.filter(|s| *s != h.value) {
                push(K::Host, host);
            }
            if let Some(port) = port {
                push(K::Port, port);
            }
        }
    }
    // Outer tokens before inner ones at the same start, so a scan for the
    // innermost containing token can stop early.
    out.sort_by_key(|t| (t.span.start, std::cmp::Reverse(t.span.end)));
    out
}
