//! Automatic insertion-point discovery (Ritual's Auto §, the Scanner).
//!
//! By default only parameters, cookies, path segments and body values are
//! points; header values are opt-in ([`DiscoverOptions::headers`]) and
//! never include framing, routing or hop-by-hop headers.

use super::{validate, Context, Encoding, HeaderClass, InsertionPoint};
use crate::http::{
    BodyKind, BodyParamFormat, BodyToken, BodyTokenKind, HttpMessage, Param, SkipReason, Span,
    TokenizeStatus,
};

/// Headers whose values are never points: changing them breaks framing or
/// routing, they are hop-by-hop (a proxy consumes them), or (`Cookie`) they
/// are covered value by value.
const SKIPPED_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "transfer-encoding",
    "content-type",
    "cookie",
    // Hop-by-hop (RFC 9110 §7.6.1), plus the non-standard ones in the wild.
    "connection",
    "keep-alive",
    "proxy-connection",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "upgrade",
];

/// What [`discover_with`] looks for beyond the default set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiscoverOptions {
    /// Header values too (except framing, routing, hop-by-hop and `Cookie`).
    pub headers: bool,
    /// The `Host` header's value as a [`Context::HeaderHost`] point
    /// (`header:Host`). Off for Ritual's Auto (changing `Host` re-routes the
    /// request); the scanner reveal turns it on so Host-only checks are
    /// offered.
    pub host: bool,
}

/// Why the body contributed no insertion points although it may hold some.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BodySkip {
    /// The body is content-encoded (gzip, …).
    Encoded,
    /// The body carries chunk framing; offsets would straddle chunk sizes.
    Chunked,
    /// The body is too large to tokenize (see [`crate::http::BodyLimits`]).
    TooLarge,
    /// The body starts with a UTF-16/32 byte-order mark.
    WideCharset,
}

/// The result of [`discover`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Discovery {
    /// Points in span order, pairwise non-overlapping.
    pub points: Vec<InsertionPoint>,
    /// The multipart body had more parts or part headers than are modelled
    /// ([`crate::http::Multipart::truncated`]); later parts have no points.
    pub multipart_truncated: bool,
    /// Why body points were not looked for, if they were not.
    pub body_skipped: Option<BodySkip>,
}

/// Finds the default insertion points in `msg`: query and body parameter
/// values, multipart part bodies, cookie values, path segments and JSON
/// string/number/literal values. Valueless parameters (`?flag`) get none.
/// Header values are not points here; see [`discover_with`].
pub fn discover(msg: &HttpMessage) -> Discovery {
    discover_with(msg, DiscoverOptions::default())
}

/// [`discover`], plus header values when `options.headers` is set (never
/// framing/routing headers, hop-by-hop headers or `Cookie`).
pub fn discover_with(msg: &HttpMessage, options: DiscoverOptions) -> Discovery {
    let mut out = Discovery::default();
    let mut points = Vec::new();
    let mut push = |span: Span, context: Context, name: String, encoding: Encoding| {
        if let Ok(p) = InsertionPoint::new(msg, span, context, name, encoding) {
            points.push(p);
        }
    };
    let lossy = |s: Span| String::from_utf8_lossy(msg.span_bytes(s)).into_owned();

    if let Some(line) = msg.request_line() {
        for (i, seg) in line.path_segments.iter().enumerate() {
            push(
                *seg,
                Context::PathSegment,
                format!("path[{i}]"),
                Encoding::UrlPath,
            );
        }
        for p in &line.query_params {
            if let Some(v) = p.value {
                push(v, Context::ParamValue, lossy(p.name), Encoding::UrlForm);
            }
        }
    }
    for h in msg.headers() {
        let name = msg.span_bytes(h.name);
        if options.host && h.separator.is_some() && name.eq_ignore_ascii_case(b"host") {
            push(h.value, Context::HeaderHost, lossy(h.name), Encoding::None);
            continue;
        }
        if !options.headers
            || h.separator.is_none()
            || SKIPPED_HEADERS
                .iter()
                .any(|s| name.eq_ignore_ascii_case(s.as_bytes()))
        {
            continue;
        }
        let context = Context::HeaderValue(HeaderClass::classify(name));
        push(h.value, context, lossy(h.name), Encoding::None);
    }
    for c in msg.cookies() {
        if let Some(v) = c.pair.value {
            push(
                v,
                Context::CookieValue,
                lossy(c.pair.name),
                Encoding::Cookie,
            );
        }
    }

    out.body_skipped = body_points(msg, &mut out.multipart_truncated, &mut push, &lossy);

    points.sort_by_key(|p| (p.span.start, p.span.end));
    // Defensive: keep the set valid even if two views ever overlap.
    let mut kept: Vec<InsertionPoint> = Vec::with_capacity(points.len());
    for p in points {
        let mut spans: Vec<Span> = kept.last().map(|k| k.span).into_iter().collect();
        spans.push(p.span);
        if validate(msg.as_bytes(), &spans).is_ok() {
            kept.push(p);
        }
    }
    out.points = kept;
    out
}

/// Adds body points; returns why the body was skipped, if it was.
fn body_points(
    msg: &HttpMessage,
    truncated: &mut bool,
    push: &mut impl FnMut(Span, Context, String, Encoding),
    lossy: &impl Fn(Span) -> String,
) -> Option<BodySkip> {
    if msg.body_span().is_empty() {
        return None;
    }
    let detection = msg.body_detection();
    if detection.is_encoded() {
        return Some(BodySkip::Encoded);
    }
    if detection.chunked {
        return Some(BodySkip::Chunked);
    }
    let p = msg.parsed();
    // Declared form / multipart bodies are parsed with the head.
    match p.body_param_format {
        Some(BodyParamFormat::UrlEncoded) => {
            form_points(&p.body_params, push, lossy);
            return None;
        }
        Some(BodyParamFormat::Multipart { .. }) if p.multipart.is_some() => {
            if let Some(mp) = &p.multipart {
                *truncated = mp.truncated;
                multipart_points(&mp.params(), push, lossy);
            }
            return None;
        }
        _ => {}
    }
    let tokens = msg.body_tokens();
    match tokens.status {
        TokenizeStatus::Skipped(SkipReason::TooLarge { .. }) => return Some(BodySkip::TooLarge),
        TokenizeStatus::Skipped(SkipReason::WideCharset) => return Some(BodySkip::WideCharset),
        TokenizeStatus::Skipped(SkipReason::Encoded) => return Some(BodySkip::Encoded),
        _ => {}
    }
    match tokens.detection.kind {
        BodyKind::Json => json_points(msg, &tokens.tokens, push),
        // JSON sent as `text/plain` (or another `text/*`): the declared type
        // wins for display, but the body is JSON to the server that parses it,
        // so walk it as JSON when it sniffs and tokenizes as JSON. A real text
        // body never sniffs as JSON, so it keeps no points.
        BodyKind::PlainText
            if tokens.detection.declared == Some(BodyKind::PlainText)
                && tokens.detection.sniffed == Some(BodyKind::Json) =>
        {
            let mut detection = tokens.detection.clone();
            detection.kind = BodyKind::Json;
            let json = crate::http::body::tokenize(
                msg.as_bytes(),
                msg.parsed(),
                detection,
                &msg.body_limits(),
            );
            match json.status {
                TokenizeStatus::Tokenized => json_points(msg, &json.tokens, push),
                TokenizeStatus::Skipped(SkipReason::TooLarge { .. }) => {
                    return Some(BodySkip::TooLarge)
                }
                _ => {}
            }
        }
        BodyKind::FormUrlEncoded => {
            // Sniffed form body: names and values from the lexical tokens.
            let mut name = None;
            for t in &tokens.tokens {
                match t.kind {
                    BodyTokenKind::FormName => name = Some(t.span),
                    BodyTokenKind::FormValue => push(
                        t.span,
                        Context::BodyFormValue,
                        name.take().map(lossy).unwrap_or_default(),
                        Encoding::UrlForm,
                    ),
                    _ => {}
                }
            }
        }
        BodyKind::Multipart { .. } => {
            if let Some(mp) = &tokens.multipart {
                *truncated = mp.truncated;
                multipart_points(&mp.params(), push, lossy);
            }
        }
        _ => {}
    }
    None
}

fn form_points(
    params: &[Param],
    push: &mut impl FnMut(Span, Context, String, Encoding),
    lossy: &impl Fn(Span) -> String,
) {
    for p in params {
        if let Some(v) = p.value {
            push(v, Context::BodyFormValue, lossy(p.name), Encoding::UrlForm);
        }
    }
}

/// Multipart parts: the payload replaces the part *body* (`Param::value`),
/// never `Param::span`, which starts at the `name="…"` inside the part
/// headers.
fn multipart_points(
    params: &[Param],
    push: &mut impl FnMut(Span, Context, String, Encoding),
    lossy: &impl Fn(Span) -> String,
) {
    for p in params {
        if let Some(v) = p.value {
            push(
                v,
                Context::BodyMultipartValue,
                lossy(p.name),
                Encoding::None,
            );
        }
    }
}

/// A JSON container on the walk stack, so each value's json-path can be built.
enum JsonFrame {
    /// Inside an object; `key` is the current member's key (set by the last
    /// `JsonKey`, cleared by `,`).
    Object { key: Option<String> },
    /// Inside an array; `index` is the position of the next element.
    Array { index: usize },
}

/// JSON leaf values: string contents (quotes excluded, JSON-escaped
/// payloads), numbers and literals (raw payloads). Named after the key just
/// before them, if any; each carries its full json-path
/// ([`Context::BodyJsonValue`]) built from the container stack (e.g.
/// `user.roles[0]`).
fn json_points(
    msg: &HttpMessage,
    toks: &[BodyToken],
    push: &mut impl FnMut(Span, Context, String, Encoding),
) {
    let mut key: Option<Span> = None;
    let mut index = 0usize;
    let mut stack: Vec<JsonFrame> = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        let (span, encoding) = match t.kind {
            BodyTokenKind::JsonPunctuation => {
                match msg.span_bytes(t.span) {
                    b"{" => stack.push(JsonFrame::Object { key: None }),
                    b"[" => stack.push(JsonFrame::Array { index: 0 }),
                    b"}" | b"]" => {
                        stack.pop();
                    }
                    b"," => {
                        if let Some(JsonFrame::Object { key }) = stack.last_mut() {
                            *key = None;
                        }
                    }
                    _ => {}
                }
                continue;
            }
            BodyTokenKind::JsonKey => {
                let inner = Span::new(t.span.start.saturating_add(1), t.span.end.saturating_sub(1));
                key = Some(inner);
                if let Some(JsonFrame::Object { key: frame_key }) = stack.last_mut() {
                    *frame_key = Some(String::from_utf8_lossy(msg.span_bytes(inner)).into_owned());
                }
                continue;
            }
            BodyTokenKind::JsonString => {
                // Quotes excluded; an unterminated string has no closing one
                // (a trailing `\"` is an escaped quote, not the closing one).
                let closed = t.span.len() >= 2 && closes_string(msg.span_bytes(t.span));
                let end = if closed { t.span.end - 1 } else { t.span.end };
                (
                    Span::new(t.span.start.saturating_add(1), end),
                    Encoding::JsonString,
                )
            }
            BodyTokenKind::JsonNumber | BodyTokenKind::JsonLiteral => (t.span, Encoding::None),
            _ => continue,
        };
        // The key names this value only if `key :` directly precedes it.
        let keyed = i >= 2
            && toks
                .get(i - 2)
                .is_some_and(|k| k.kind == BodyTokenKind::JsonKey)
            && toks
                .get(i - 1)
                .is_some_and(|c| msg.span_bytes(c.span) == b":");
        let name = match key.filter(|_| keyed) {
            Some(k) => String::from_utf8_lossy(msg.span_bytes(k)).into_owned(),
            None => format!("json[{index}]"),
        };
        index += 1;
        let path = json_path(&stack);
        // After reading an array element, advance to the next index.
        if let Some(JsonFrame::Array { index }) = stack.last_mut() {
            *index += 1;
        }
        push(span, Context::BodyJsonValue(path), name, encoding);
    }
}

/// The json-path of the value currently at the top of `stack`
/// (`user.roles[0]`; empty for a root-level scalar).
fn json_path(stack: &[JsonFrame]) -> String {
    let mut out = String::new();
    for frame in stack {
        match frame {
            JsonFrame::Object { key } => {
                let key = key.as_deref().unwrap_or("?");
                if !out.is_empty() {
                    out.push('.');
                }
                out.push_str(key);
            }
            JsonFrame::Array { index } => {
                out.push('[');
                out.push_str(&index.to_string());
                out.push(']');
            }
        }
    }
    out
}

/// True if a JSON string token (opening quote included) ends with an
/// unescaped closing quote: an even number of backslashes precedes it.
fn closes_string(token: &[u8]) -> bool {
    let Some(inner) = token.get(1..).and_then(|t| t.strip_suffix(b"\"")) else {
        return false;
    };
    inner.iter().rev().take_while(|&&b| b == b'\\').count() % 2 == 0
}
