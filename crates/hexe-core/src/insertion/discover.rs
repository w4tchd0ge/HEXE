//! Automatic insertion-point discovery (Ritual's Auto points, the Scanner).
//!
//! By default only parameters, cookies, path segments and body values are
//! points; header values are opt-in ([`DiscoverOptions::headers`]) and
//! never include framing, routing or hop-by-hop headers. The SC4 structural
//! points (method, whole path, path suffix, appended header / parameter /
//! form field / JSON member, raw JSON value, parameter names and JSON keys)
//! are opt-in too ([`DiscoverOptions::structural`]) and kept apart in
//! [`Discovery::structural`], since they overlap the value points.

use std::collections::{HashMap, HashSet};

use super::{validate, Context, Encoding, HeaderClass, InsertionPoint};
use crate::http::{
    BodyKind, BodyParamFormat, BodyToken, BodyTokenKind, HttpMessage, Param, RequestLine,
    SkipReason, Span, TokenizeStatus,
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
    /// SC4.a structural points (`method`, `path.full`, `path.suffix`,
    /// `header.append`, `param.append`, `body.form.append`,
    /// `body.json.append`, `body.json.raw`, plus the names and keys
    /// `param.name`, `body.form.name`, `body.json.key`) in
    /// [`Discovery::structural`]. Off by default; the scanner reveal shows
    /// them as their own row.
    pub structural: bool,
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

/// Longest json-path a JSON point carries, in bytes; also the deepest
/// nesting. A path is never cut: a value past this gets no point, so no
/// shortened path can address the wrong value later. The value can still be
/// selected by hand (a byte range).
pub const MAX_JSON_PATH: usize = 1024;
/// Most JSON value points of one request (as many as a form body's
/// parameters, [`crate::http`]'s `MAX_BODY_PARAMS`).
pub const MAX_JSON_POINTS: usize = 65_536;
/// Most bytes the json-paths of all value points of one request take
/// together. Every value repeats the path of its containers, so without a
/// total a small body could ask for gigabytes.
pub const MAX_JSON_PATH_BYTES: usize = 8 * 1024 * 1024;

/// JSON points [`discover_with`] left out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JsonOmitted {
    /// Points whose json-path is over [`MAX_JSON_PATH`]. They are missing
    /// from the middle of the list, so "the first point named x" may not be
    /// the first one in the body.
    pub long_paths: usize,
    /// The body holds more values than [`MAX_JSON_POINTS`] or
    /// [`MAX_JSON_PATH_BYTES`] allow; the points are its first ones.
    pub truncated: bool,
}

impl JsonOmitted {
    /// True if anything was left out.
    pub const fn any(self) -> bool {
        self.long_paths > 0 || self.truncated
    }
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
    /// JSON values and structural points left out by the limits.
    pub json_omitted: JsonOmitted,
    /// SC4.a structural points (only with [`DiscoverOptions::structural`]).
    /// Each is valid on its own (rule 7: an empty or whole span); they may
    /// overlap [`points`](Self::points) and each other, since a scan uses
    /// one point at a time.
    pub structural: Vec<InsertionPoint>,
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
    let mut structural = Structural::new(msg, options.structural);

    if let Some(line) = msg.request_line() {
        line_structural(msg, line, &mut structural);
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

    header_append(msg, &mut structural);
    out.body_skipped = body_points(
        msg,
        &mut out.multipart_truncated,
        &mut out.json_omitted,
        &mut push,
        &mut structural,
        &lossy,
    );
    out.structural = structural.points;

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
    omitted: &mut JsonOmitted,
    push: &mut impl FnMut(Span, Context, String, Encoding),
    structural: &mut Structural<'_>,
    lossy: &impl Fn(Span) -> String,
) -> Option<BodySkip> {
    if msg.body_span().is_empty() {
        // An empty declared form body still takes a new field.
        if msg.parsed().body_param_format == Some(BodyParamFormat::UrlEncoded) {
            form_structural(msg, &[], structural);
        }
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
            let names: Vec<Span> = p.body_params.iter().map(|p| p.name).collect();
            form_structural(msg, &names, structural);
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
        BodyKind::Json => json_points(msg, &tokens.tokens, omitted, push, structural),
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
                TokenizeStatus::Tokenized => {
                    json_points(msg, &json.tokens, omitted, push, structural)
                }
                TokenizeStatus::Skipped(SkipReason::TooLarge { .. }) => {
                    return Some(BodySkip::TooLarge)
                }
                _ => {}
            }
        }
        BodyKind::FormUrlEncoded => {
            // Sniffed form body: names and values from the lexical tokens.
            let mut name = None;
            let mut names = Vec::new();
            for t in &tokens.tokens {
                match t.kind {
                    BodyTokenKind::FormName => {
                        name = Some(t.span);
                        names.push(t.span);
                    }
                    BodyTokenKind::FormValue => push(
                        t.span,
                        Context::BodyFormValue,
                        name.take().map(lossy).unwrap_or_default(),
                        Encoding::UrlForm,
                    ),
                    _ => {}
                }
            }
            form_structural(msg, &names, structural);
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

impl JsonFrame {
    /// The bytes [`json_path`] adds for this frame after `base` bytes.
    fn step_len(&self, base: usize) -> usize {
        match self {
            Self::Object { key } => key.as_ref().map_or(1, String::len) + usize::from(base > 0),
            Self::Array { index } => {
                let digits = index.checked_ilog10().unwrap_or(0) + 1;
                usize::try_from(digits)
                    .unwrap_or(usize::MAX)
                    .saturating_add(2)
            }
        }
    }
}

/// The open containers. Each is kept with the length of the path to it, so
/// a path over [`MAX_JSON_PATH`] is known without building it.
#[derive(Default)]
struct JsonStack {
    frames: Vec<JsonFrame>,
    /// The path length of each frame's container.
    bases: Vec<usize>,
}

impl JsonStack {
    /// The path length of the value the innermost container is at.
    fn path_len(&self) -> usize {
        match (self.frames.last(), self.bases.last()) {
            (Some(frame), Some(&base)) => base.saturating_add(frame.step_len(base)),
            _ => 0,
        }
    }

    fn push(&mut self, frame: JsonFrame) {
        self.bases.push(self.path_len());
        self.frames.push(frame);
    }

    fn pop(&mut self) -> Option<JsonFrame> {
        self.bases.pop();
        self.frames.pop()
    }

    fn last_mut(&mut self) -> Option<&mut JsonFrame> {
        self.frames.last_mut()
    }

    /// The path of the current value; `None` over [`MAX_JSON_PATH`].
    fn path(&self) -> Option<String> {
        let fits = self.path_len() <= MAX_JSON_PATH && self.frames.len() <= MAX_JSON_PATH;
        fits.then(|| json_path(&self.frames))
    }

    /// The path of the innermost container; `None` over [`MAX_JSON_PATH`].
    fn container_path(&self) -> Option<String> {
        let outer = self
            .frames
            .get(..self.frames.len().saturating_sub(1))
            .unwrap_or(&[]);
        let len = self.bases.last().copied().unwrap_or(0);
        (len <= MAX_JSON_PATH && outer.len() <= MAX_JSON_PATH).then(|| json_path(outer))
    }
}

/// JSON leaf values: string contents (quotes excluded, JSON-escaped
/// payloads), numbers and literals (raw payloads). Named after the key just
/// before them, if any; each carries its full json-path
/// ([`Context::BodyJsonValue`]) built from the container stack (e.g.
/// `user.roles[0]`).
///
/// With structural points on, also: each closed object's
/// [`Context::BodyJsonAppend`] point (just before its `}`, named and pathed
/// by the object's json-path, root `""`), each leaf's whole
/// [`Context::BodyJsonRaw`] value (quotes included, pathed by its
/// container) and each key's [`Context::BodyJsonKey`] (quotes excluded).
///
/// What the limits ([`MAX_JSON_PATH`], [`MAX_JSON_POINTS`],
/// [`MAX_JSON_PATH_BYTES`]) leave out is noted in `omitted`.
fn json_points(
    msg: &HttpMessage,
    toks: &[BodyToken],
    omitted: &mut JsonOmitted,
    push: &mut impl FnMut(Span, Context, String, Encoding),
    structural: &mut Structural<'_>,
) {
    let mut key: Option<Span> = None;
    let mut index = 0usize;
    let mut stack = JsonStack::default();
    let (mut values, mut path_bytes) = (0usize, 0usize);
    // Open objects: (open order, json-path, has a member yet). Only on the
    // structural walk; the path only for the first
    // [`MAX_STRUCTURAL_PER_FAMILY`] objects opened (QA-2636: later ones
    // offer no append point, and pay no path).
    let mut objects: Vec<(usize, Option<String>, bool)> = Vec::new();
    let mut opened = 0usize;
    let mut appends: Vec<(usize, InsertionPoint)> = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        let (span, encoding) = match t.kind {
            BodyTokenKind::JsonPunctuation => {
                match msg.span_bytes(t.span) {
                    b"{" => {
                        if structural.on {
                            let mut path = None;
                            if opened < MAX_STRUCTURAL_PER_FAMILY {
                                path = stack.path();
                                omitted.long_paths += usize::from(path.is_none());
                            }
                            objects.push((opened, path, false));
                            opened += 1;
                        }
                        stack.push(JsonFrame::Object { key: None });
                    }
                    b"[" => stack.push(JsonFrame::Array { index: 0 }),
                    b"}" => {
                        if matches!(stack.pop(), Some(JsonFrame::Object { .. })) {
                            if let Some((order, Some(path), members)) = objects.pop() {
                                let point = structural.point(
                                    Span::new(t.span.start, t.span.start),
                                    Context::BodyJsonAppend(path.clone()),
                                    path,
                                    Encoding::JsonMember { comma: members },
                                );
                                appends.extend(point.map(|p| (order, p)));
                            }
                        }
                    }
                    b"]" => {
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
                if let Some((_, _, members)) = objects.last_mut() {
                    *members = true;
                }
                if closes_string(msg.span_bytes(t.span))
                    && t.span.len() >= 2
                    && !structural.full(&Context::BodyJsonKey)
                {
                    structural.add(
                        inner,
                        Context::BodyJsonKey,
                        String::from_utf8_lossy(msg.span_bytes(inner)).into_owned(),
                        Encoding::JsonString,
                    );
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
        // The raw value (quotes included), pathed by its container (no
        // path built once the family is full).
        if structural.on && !structural.full(&Context::BodyJsonRaw(String::new())) {
            match stack.container_path() {
                Some(container) => structural.add(
                    t.span,
                    Context::BodyJsonRaw(container),
                    name.clone(),
                    Encoding::None,
                ),
                None => omitted.long_paths += 1,
            }
        }
        // Once a total is reached no later value gets a point, so the
        // points stay the first ones of the body.
        let path = if omitted.truncated {
            None
        } else {
            stack.path()
        };
        if path.is_none() && !omitted.truncated {
            omitted.long_paths += 1;
        }
        // After reading an array element, advance to the next index.
        if let Some(JsonFrame::Array { index }) = stack.last_mut() {
            *index += 1;
        }
        let Some(path) = path else { continue };
        if values >= MAX_JSON_POINTS || path_bytes + path.len() > MAX_JSON_PATH_BYTES {
            omitted.truncated = true;
            continue;
        }
        values += 1;
        path_bytes += path.len();
        push(span, Context::BodyJsonValue(path), name, encoding);
    }
    // Outer objects close last; list them in the order they open (root first).
    appends.sort_by_key(|(order, _)| *order);
    structural
        .points
        .extend(appends.into_iter().map(|(_, point)| point));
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

/// The most structural points of one family (one [`Context`] kind:
/// `param.name`, `param.append`, `body.form.name`, …) discovery returns. A
/// hostile request with 100k parameters still yields at most this many per
/// family, so the reveal, its strip (`×99+`) and the dropdown stay cheap on
/// the UI thread; later instances are not offered.
pub const MAX_STRUCTURAL_PER_FAMILY: usize = 256;

/// The structural points being collected (only when the option is on).
struct Structural<'a> {
    msg: &'a HttpMessage,
    on: bool,
    points: Vec<InsertionPoint>,
    /// Points kept per family, for [`MAX_STRUCTURAL_PER_FAMILY`].
    per_family: HashMap<std::mem::Discriminant<Context>, usize>,
}

impl<'a> Structural<'a> {
    fn new(msg: &'a HttpMessage, on: bool) -> Self {
        Self {
            msg,
            on,
            points: Vec::new(),
            per_family: HashMap::new(),
        }
    }

    /// True once `context`'s family holds [`MAX_STRUCTURAL_PER_FAMILY`].
    fn full(&self, context: &Context) -> bool {
        self.per_family
            .get(&std::mem::discriminant(context))
            .is_some_and(|&n| n >= MAX_STRUCTURAL_PER_FAMILY)
    }

    /// The checked point, if structural points are on and the span is valid.
    fn point(
        &self,
        span: Span,
        context: Context,
        name: String,
        encoding: Encoding,
    ) -> Option<InsertionPoint> {
        if !self.on {
            return None;
        }
        InsertionPoint::new(self.msg, span, context, name, encoding).ok()
    }

    /// Adds a point (silently skipping an invalid span: rule 7, and one
    /// past its family's [`MAX_STRUCTURAL_PER_FAMILY`]).
    fn add(&mut self, span: Span, context: Context, name: String, encoding: Encoding) {
        if self.full(&context) {
            return;
        }
        let family = std::mem::discriminant(&context);
        if let Some(p) = self.point(span, context, name, encoding) {
            self.points.push(p);
            *self.per_family.entry(family).or_insert(0) += 1;
        }
    }
}

/// The distinct names among `names` (by raw bytes, first occurrence order,
/// at most [`MAX_STRUCTURAL_PER_FAMILY`]), or one empty name when there are
/// none: one append point each, as `(label, raw bytes)`. The label is for
/// display; the raw bytes are what the append repeats (SC4 review item 10).
/// Linear (a hash set), so 100k names cost one pass, not a quadratic scan on
/// the UI thread.
fn distinct_names<'m>(msg: &'m HttpMessage, names: &[Span]) -> Vec<(String, &'m [u8])> {
    let mut seen: HashSet<&[u8]> = HashSet::new();
    let mut out: Vec<(String, &[u8])> = Vec::new();
    for &n in names {
        if out.len() >= MAX_STRUCTURAL_PER_FAMILY {
            break;
        }
        let bytes = msg.span_bytes(n);
        if seen.insert(bytes) {
            out.push((String::from_utf8_lossy(bytes).into_owned(), bytes));
        }
    }
    if out.is_empty() {
        return vec![(String::new(), &[])];
    }
    out
}

/// Request-line structural points: `method`, `path.full`, `path.suffix`,
/// `param.name` and `param.append`.
fn line_structural(msg: &HttpMessage, line: &RequestLine, s: &mut Structural<'_>) {
    if !s.on {
        return;
    }
    if !line.method.is_empty() {
        s.add(
            line.method,
            Context::Method,
            "method".to_owned(),
            Context::Method.default_encoding(),
        );
    }
    if line.path.is_empty() {
        return; // authority-form (`CONNECT h:443`) or no target: no path
    }
    s.add(
        line.path,
        Context::PathFull,
        "path".to_owned(),
        Context::PathFull.default_encoding(),
    );
    let end = Span::new(line.path.end, line.path.end);
    s.add(
        end,
        Context::PathSuffix,
        "path".to_owned(),
        Context::PathSuffix.default_encoding(),
    );
    for p in line.query_params.iter().filter(|p| !p.name.is_empty()) {
        s.add(
            p.name,
            Context::ParamName,
            String::from_utf8_lossy(msg.span_bytes(p.name)).into_owned(),
            Encoding::UrlForm,
        );
    }
    // Where a new pair goes: the end of the query, or (no `?`) the end of
    // the path, before any fragment.
    let (at, lead) = match (line.query_delimiter, line.query) {
        (_, Some(q)) if !q.is_empty() => {
            let lead = if msg.span_bytes(q).ends_with(b"&") {
                ""
            } else {
                "&"
            };
            (q.end, lead)
        }
        (Some(d), _) => (line.query.map_or(d.end, |q| q.end), ""),
        (None, _) => (line.path.end, "?"),
    };
    let names: Vec<Span> = line.query_params.iter().map(|p| p.name).collect();
    for (label, raw) in distinct_names(msg, &names) {
        s.add(
            Span::new(at, at),
            Context::ParamAppend,
            label,
            Encoding::AppendPair {
                name: raw.to_vec(),
                lead: lead.to_owned(),
            },
        );
    }
}

/// `header.append`: an empty point where the blank line ending the head
/// starts, so the new line goes after the last header.
fn header_append(msg: &HttpMessage, s: &mut Structural<'_>) {
    if !s.on {
        return;
    }
    if let Some(blank) = msg.parsed().blank_line {
        s.add(
            Span::new(blank.start, blank.start),
            Context::HeaderAppend,
            String::new(),
            Encoding::HeaderLine,
        );
    }
}

/// Form-body structural points: each field's `body.form.name` and one
/// `body.form.append` per distinct name at the end of the body.
fn form_structural(msg: &HttpMessage, names: &[Span], s: &mut Structural<'_>) {
    if !s.on {
        return;
    }
    for &n in names {
        s.add(
            n,
            Context::BodyFormName,
            String::from_utf8_lossy(msg.span_bytes(n)).into_owned(),
            Encoding::UrlForm,
        );
    }
    let body = msg.body_span();
    let bytes = msg.span_bytes(body);
    let lead = if bytes.is_empty() || bytes.ends_with(b"&") {
        ""
    } else {
        "&"
    };
    for (label, raw) in distinct_names(msg, names) {
        s.add(
            Span::new(body.end, body.end),
            Context::BodyFormAppend,
            label,
            Encoding::AppendPair {
                name: raw.to_vec(),
                lead: lead.to_owned(),
            },
        );
    }
}
