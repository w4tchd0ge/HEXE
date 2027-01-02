//! The shared [`Step`]: one request plus its `capture` → `rewrite` wiring.
//!
//! A step is the atom both Recast binding and scanner sequence checks are built
//! from (spec §6/§8): `Recast bound group = steps + send plan`,
//! `Scanner sequence = steps + send plan + payloads + detect`. This module owns
//! the request-under-test, the captures it pulls from its response and the
//! rewrites it patches in from earlier captures — everything but payloads and
//! the matcher, which the scanner adds on top.

use std::time::Duration;

use serde::de::value::{MapAccessDeserializer, SeqAccessDeserializer};
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserialize as _;

use crate::http::{HttpError, HttpMessage, Span};
use crate::insertion::{
    discover_with, Context, ContextQuery, DiscoverOptions, Discovery, Encoding, HeaderClass,
    InsertionPoint,
};
use crate::net::Target;

use super::vars::Vars;

/// Where a step's request comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepSource {
    /// The request under test — payloads land at the hovered insertion point
    /// (scanner) or it is the bound tab's own request (Recast).
    Insertion,
    /// A request the check/binding defines verbatim (with `{{var}}`
    /// interpolation).
    Template,
}

/// Which bytes of a response a capture reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaptureSource {
    /// The response body.
    #[default]
    Body,
    /// The whole response (head + body).
    All,
}

/// How a capture pulls a value out of its [`CaptureSource`].
#[derive(Debug, Clone)]
pub enum CaptureVia {
    /// A regex over the source bytes; capture group 1 if present, else the
    /// whole match.
    Regex(Box<regex::bytes::Regex>),
    /// A dotted path (`a.b.0.c`) into a JSON body; the addressed scalar is the
    /// value.
    Json(String),
    /// A named response header's value (the source is ignored).
    Header(String),
}

/// A value a step lifts out of its response into the variable namespace.
#[derive(Debug, Clone)]
pub struct Capture {
    /// The variable name later steps reference as `{{name}}`.
    pub name: String,
    /// Which response bytes to read (ignored by [`CaptureVia::Header`]).
    pub source: CaptureSource,
    /// How to extract the value.
    pub via: CaptureVia,
    /// A missing required capture stops the sequence with
    /// [`StepError::MissingCapture`] (spec: an `inconclusive` verdict, which
    /// the matcher layer maps later).
    pub required: bool,
}

/// A context-addressed location a [`Rewrite`] patches: a dotted label of
/// the insertion taxonomy ([`crate::insertion::Context`]), by context
/// (`method`, `path.full`, `header.append`), by name (`body.form.csrf`,
/// `cookie.session`, `body.json.role`) or by a qualifier naming the point
/// (`param.value:id`, `header.value:X-CSRF`). Resolved against the rendered
/// request at send time (SC4.b).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PointLabel(pub String);

impl PointLabel {
    /// Wraps a dotted label (e.g. `header.value:Host`, `body.form.csrf`).
    pub fn new(label: impl Into<String>) -> Self {
        Self(label.into())
    }

    /// The raw label.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Patches a captured value into a context-addressed point of the request
/// (spec §6: "the same `body.form.csrf` labels that drive Sigils also patch in
/// a captured token"). `value` may contain `{{var}}` placeholders.
#[derive(Debug, Clone)]
pub struct Rewrite {
    /// Where to patch.
    pub point: PointLabel,
    /// The replacement text (interpolated before it is applied).
    pub value: String,
}

/// One step of a send plan.
#[derive(Debug, Clone)]
pub struct Step {
    /// Where the request comes from.
    pub source: StepSource,
    /// The request bytes (may contain `{{var}}` placeholders).
    pub request: HttpMessage,
    /// Values to lift from this step's response.
    pub captures: Vec<Capture>,
    /// Captured values to patch into this step's request before it is sent.
    pub rewrites: Vec<Rewrite>,
    /// Whether the shared cookie jar is applied to this step's request and its
    /// `Set-Cookie`s absorbed. Opt-out for isolated-session checks (spec §6).
    pub use_cookie_jar: bool,
    /// Where this step goes; `None` is the plan's target (Q3: a Recast group
    /// may mix targets, so each member names its own). The scanner and every
    /// single-target caller leave it `None`.
    pub target: Option<Target>,
    /// Bound on this step's exchange; `None` uses the plan's
    /// [`SendParams::timeout`](super::SendParams::timeout).
    pub timeout: Option<Duration>,
    /// Rewrite `Content-Length` to the body length **after** rendering
    /// (a `{{var}}` changes the body length), unless the request is framed
    /// HTTP/2 or HTTP/3. Off by default.
    pub fix_content_length: bool,
    /// Fill the user's variables (P0.2) into this step's request, for its
    /// own target under the scope rule ([`UserVars`](crate::vars::UserVars),
    /// QA-2431). Off by default: only a request the user wrote (a Recast
    /// group member) sets it, never a check's template (a check never reads
    /// a user variable; the scanner fills the base request itself).
    pub user_vars: bool,
}

impl Step {
    /// A template step for `request` with no captures or rewrites, using the
    /// shared cookie jar. `request` is the caller's own text: every
    /// `{{name}}` in it is a variable. A request that may be recorded goes
    /// through [`Step::user_request`].
    pub fn template(request: HttpMessage) -> Self {
        Self {
            source: StepSource::Template,
            request: request.typed(),
            captures: Vec::new(),
            rewrites: Vec::new(),
            use_cookie_jar: true,
            target: None,
            timeout: None,
            fix_content_length: false,
            user_vars: false,
        }
    }

    /// A step for a request of the user's (a Recast group member): the
    /// user's variables fill it (see [`Step::user_vars`]), and only the
    /// `{{name}}`s the user wrote are variables
    /// ([`HttpMessage::variables`]).
    pub fn user_request(request: HttpMessage) -> Self {
        Self {
            request: request.clone(),
            user_vars: true,
            ..Self::template(request)
        }
    }

    /// An insertion step for `request` (the request under test).
    pub fn insertion(request: HttpMessage) -> Self {
        Self {
            source: StepSource::Insertion,
            ..Self::template(request)
        }
    }

    /// Adds a capture.
    #[must_use]
    pub fn with_capture(mut self, capture: Capture) -> Self {
        self.captures.push(capture);
        self
    }

    /// Adds a rewrite.
    #[must_use]
    pub fn with_rewrite(mut self, rewrite: Rewrite) -> Self {
        self.rewrites.push(rewrite);
        self
    }

    /// Sends this step to `target` instead of the plan's target.
    #[must_use]
    pub fn with_target(mut self, target: Target) -> Self {
        self.target = Some(target);
        self
    }

    /// Bounds this step's exchange by `timeout`.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Fixes `Content-Length` after rendering (see
    /// [`Step::fix_content_length`]).
    #[must_use]
    pub fn with_content_length_fix(mut self) -> Self {
        self.fix_content_length = true;
        self
    }

    /// Opts this step out of the shared cookie jar.
    #[must_use]
    pub fn without_cookie_jar(mut self) -> Self {
        self.use_cookie_jar = false;
        self
    }

    /// Builds the request to send: `{{var}}` interpolation over the whole
    /// request, then every [`Rewrite`] applied in one span pass.
    pub(crate) fn render(&self, vars: &Vars) -> Result<HttpMessage, StepError> {
        // A value with CR/LF may not land in the head (QA-1840): it would
        // split a header into new ones (or a second request on a kept
        // connection). The body takes raw bytes as they are.
        // Only what the template's author wrote is read: text that came
        // with a recorded request is sent as it is.
        let mut msg = vars
            .fill_request(&self.request, head_end(self.request.as_bytes()))
            .map_err(StepError::UnsafeValue)?;
        if self.rewrites.is_empty() {
            return Ok(msg);
        }
        let mut edits: Vec<(Span, Vec<u8>)> = Vec::with_capacity(self.rewrites.len());
        let points = RewritePoints::new(&msg);
        let head = msg.body_span().start;
        for rw in &self.rewrites {
            let Some(point) = points.address(&rw.point)? else {
                // An unknown or absent label is skipped, never faked; the
                // caller reports it through `unresolved_rewrites`.
                tracing::debug!(point = %rw.point.as_str(), "rewrite point unresolved");
                continue;
            };
            let in_head = point.span.start < head;
            // A value is context-encoded like a payload. In the head a
            // variable holding CR/LF is refused (QA-1840) and the encoded
            // value checked again (a literal line break in a raw header
            // value); in the body the encoding takes care of it.
            let value = vars
                .interpolate_checked(rw.value.as_bytes(), if in_head { usize::MAX } else { 0 })
                .map_err(StepError::UnsafeValue)?;
            let encoded = point.encode(&value);
            // QA-2631: an empty method leaves ` /a HTTP/1.1`; refused.
            if matches!(point.context, Context::Method) && encoded.is_empty() {
                return Err(StepError::UnsafeValue(rw.point.as_str().to_owned()));
            }
            // SC4 review item 7: no appended `Content-Length` /
            // `Transfer-Encoding` (an ambiguous body length).
            if matches!(point.encoding, Encoding::HeaderLine)
                && crate::insertion::names_framing_header(&value)
            {
                return Err(StepError::UnsafeValue(rw.point.as_str().to_owned()));
            }
            if in_head && splits_line(&point.encoding, &encoded) {
                return Err(StepError::UnsafeValue(rw.point.as_str().to_owned()));
            }
            edits.push((point.span, encoded));
        }
        // A body rewrite changes the body length; a `Content-Length` that
        // was right before it must stay right after it, or the server reads
        // a short/long body and the kept connection desyncs. A template
        // whose length was already off (a deliberate framing test) is left
        // as written, and HTTP/2 and HTTP/3 frame the body themselves.
        let body_edited = edits.iter().any(|(span, _)| span.start >= head);
        let framed = matches!(
            msg.version(),
            Some(crate::http::HttpVersion::Http2 | crate::http::HttpVersion::Http3)
        );
        let length_was_right = msg.content_length_mismatch().is_none();
        // Spans are against `msg`'s current bytes; `replace_spans` shifts the
        // rest itself. Overlapping points are rejected there.
        msg.replace_spans(edits).map_err(StepError::Rewrite)?;
        if body_edited && !framed && length_was_right {
            msg = msg
                .with_updated_content_length()
                .map_err(StepError::Rewrite)?;
        }
        Ok(msg)
    }

    /// The rewrites whose label resolves to no point in `request` (SC4.b:
    /// an unknown or absent label is skipped **and reported**, never faked).
    pub fn unresolved_rewrites(&self, request: &HttpMessage) -> Vec<&PointLabel> {
        self.rewrites
            .iter()
            .filter(|rw| !matches!(RewritePoints::new(request).address(&rw.point), Ok(Some(_))))
            .map(|rw| &rw.point)
            .collect()
    }

    /// Runs this step's captures over `response` into `vars`. Returns why
    /// optional captures were left out unread
    /// ([`StepError::CaptureTooLarge`]); a required one is an error.
    pub(crate) fn capture_into(
        &self,
        response: &HttpMessage,
        vars: &mut Vars,
    ) -> Result<Vec<String>, StepError> {
        let mut unread = Vec::new();
        for cap in &self.captures {
            let got = match extract(response, cap) {
                Err(e) if !cap.required => {
                    unread.push(e.to_string());
                    continue;
                }
                got => got?,
            };
            match got {
                Some(value) => vars.set(cap.name.clone(), value),
                None if cap.required => return Err(StepError::MissingCapture(cap.name.clone())),
                None => tracing::debug!(name = %cap.name, "optional capture not found"),
            }
        }
        Ok(unread)
    }
}

/// Why rendering or capturing a step failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StepError {
    /// A `required` capture produced nothing.
    #[error("required capture {0:?} was not found in the response")]
    MissingCapture(String),
    /// A required JSON capture names an object or array in a body over
    /// [`MAX_JSON_CAPTURE_BODY`]: it is there, but was not read. For an
    /// optional capture this is only a note
    /// ([`StepRun::unread`](super::StepRun::unread)) and the step goes on.
    #[error(
        "capture {name:?} not read: it is an object or array in a JSON response of {len} bytes, over the limit of {limit}"
    )]
    CaptureTooLarge {
        /// The capture's name.
        name: String,
        /// The response body's length.
        len: usize,
        /// The limit.
        limit: usize,
    },
    /// A rewrite addresses a JSON value, and the request's JSON is over the
    /// limits of point discovery ([`crate::insertion::JsonOmitted`]): the
    /// label could name another value than the one meant. Nothing was sent.
    #[error(
        "{0:?} is not a safe address: the request's JSON has more or deeper values than are listed"
    )]
    UnsafePoint(String),
    /// A rewrite could not be spliced in (overlapping points, bad span).
    #[error("applying a rewrite: {0}")]
    Rewrite(#[source] HttpError),
    /// A variable's value holds CR or LF and its placeholder sits in the
    /// request head (QA-1840); nothing was sent.
    #[error("{{{{{0}}}}} holds a line break and sits in the request head")]
    UnsafeValue(String),
}

/// Where the head of `request` ends (just past the blank line), or its
/// length when there is no blank line (all of it is head).
fn head_end(request: &[u8]) -> usize {
    let crlf = request
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|p| p + 4);
    let lf = request.windows(2).position(|w| w == b"\n\n").map(|p| p + 2);
    match (crlf, lf) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => request.len(),
    }
}

/// Largest response a [`CaptureVia::Json`] takes a whole **object or array**
/// from: that value is parsed into a tree, which can take some forty times
/// its size in memory. A string, number or literal is read from a response
/// of any size (the client's own response cap bounds it).
pub const MAX_JSON_CAPTURE_BODY: usize = 2 * 1024 * 1024;

/// What a json-path leads to.
enum JsonRead {
    Missing,
    /// The value's bytes ([`json_scalar`]).
    Found(Vec<u8>),
    /// An object or array, in a body too large to build it.
    TooLarge,
}

/// Reads the value at `path` (`a.b.0`), skipping everything else, so no
/// tree of the body is built.
fn read_json(body: &[u8], path: &str) -> JsonRead {
    let path: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
    let at = JsonAt {
        path: &path,
        tree: body.len() <= MAX_JSON_CAPTURE_BODY,
    };
    let mut de = serde_json::Deserializer::from_slice(body);
    match at.deserialize(&mut de) {
        Ok(read) if de.end().is_ok() => read,
        _ => JsonRead::Missing, // not JSON
    }
}

/// Walks to `path` in the value being read.
#[derive(Clone, Copy)]
struct JsonAt<'p> {
    path: &'p [&'p str],
    /// Whether an object or array at the end of the path may be built.
    tree: bool,
}

impl JsonAt<'_> {
    /// A scalar: the value if the path ends here.
    fn scalar(self, value: impl Into<serde_json::Value>) -> JsonRead {
        if self.path.is_empty() {
            JsonRead::Found(json_scalar(&value.into()))
        } else {
            JsonRead::Missing
        }
    }
}

impl<'de> DeserializeSeed<'de> for JsonAt<'_> {
    type Value = JsonRead;

    fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<JsonRead, D::Error> {
        de.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for JsonAt<'_> {
    type Value = JsonRead;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E>(self, v: bool) -> Result<JsonRead, E> {
        Ok(self.scalar(v))
    }

    fn visit_i64<E>(self, v: i64) -> Result<JsonRead, E> {
        Ok(self.scalar(v))
    }

    fn visit_u64<E>(self, v: u64) -> Result<JsonRead, E> {
        Ok(self.scalar(v))
    }

    fn visit_f64<E>(self, v: f64) -> Result<JsonRead, E> {
        Ok(self.scalar(v))
    }

    fn visit_str<E>(self, v: &str) -> Result<JsonRead, E> {
        Ok(self.scalar(v))
    }

    fn visit_unit<E>(self) -> Result<JsonRead, E> {
        Ok(self.scalar(()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<JsonRead, A::Error> {
        let Some((first, rest)) = self.path.split_first() else {
            if self.tree {
                let value = serde_json::Value::deserialize(SeqAccessDeserializer::new(seq))?;
                return Ok(JsonRead::Found(json_scalar(&value)));
            }
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            return Ok(JsonRead::TooLarge);
        };
        if let Ok(index) = first.parse::<usize>() {
            for _ in 0..index {
                if seq.next_element::<IgnoredAny>()?.is_none() {
                    return Ok(JsonRead::Missing);
                }
            }
            let read = seq.next_element_seed(JsonAt { path: rest, ..self })?;
            if read.is_some() {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
            }
            return Ok(read.unwrap_or(JsonRead::Missing));
        }
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(JsonRead::Missing)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<JsonRead, A::Error> {
        let Some((first, rest)) = self.path.split_first() else {
            if self.tree {
                let value = serde_json::Value::deserialize(MapAccessDeserializer::new(map))?;
                return Ok(JsonRead::Found(json_scalar(&value)));
            }
            while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
            return Ok(JsonRead::TooLarge);
        };
        // Of a repeated key the last one counts, as in a parsed tree.
        let mut read = JsonRead::Missing;
        while let Some(key) = map.next_key::<String>()? {
            if key == *first {
                read = map.next_value_seed(JsonAt { path: rest, ..self })?;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(read)
    }
}

/// Pulls a capture's value out of `response`, or `None` if it is not there.
fn extract(response: &HttpMessage, cap: &Capture) -> Result<Option<Vec<u8>>, StepError> {
    Ok(match &cap.via {
        CaptureVia::Header(name) => response.header_value(name).map(<[u8]>::to_vec),
        CaptureVia::Regex(re) => {
            let hay = match cap.source {
                CaptureSource::Body => response.body(),
                CaptureSource::All => response.as_bytes(),
            };
            re.captures(hay)
                .and_then(|caps| caps.get(1).or_else(|| caps.get(0)))
                .map(|m| m.as_bytes().to_vec())
        }
        CaptureVia::Json(path) => {
            let body = response.body();
            match read_json(body, path) {
                JsonRead::Found(value) => Some(value),
                JsonRead::Missing => None,
                JsonRead::TooLarge => {
                    return Err(StepError::CaptureTooLarge {
                        name: cap.name.clone(),
                        len: body.len(),
                        limit: MAX_JSON_CAPTURE_BODY,
                    })
                }
            }
        }
    })
}

/// A JSON scalar's bytes (strings unquoted; objects/arrays serialised).
fn json_scalar(value: &serde_json::Value) -> Vec<u8> {
    match value {
        serde_json::Value::String(s) => s.clone().into_bytes(),
        serde_json::Value::Null => Vec::new(),
        other => other.to_string().into_bytes(),
    }
}

/// True if a rewrite label names no point (QA-2632): it ends in `.` or `:`
/// (an empty name) or its base before `:` has no segment (`.`, `...`, `:`).
/// `ContextQuery::parse` drops empty segments, and a query with none is a
/// prefix of every context, so such a label would address the first point.
fn degenerate_label(label: &str) -> bool {
    if label.ends_with('.') || label.ends_with(':') {
        return true;
    }
    let base = label.split_once(':').map_or(label, |(base, _)| base);
    base.split('.').all(|seg| seg.trim().is_empty())
}

/// True if an encoded rewrite value would break a head line: any CR or LF,
/// except the one line ending a [`Encoding::HeaderLine`] adds itself.
fn splits_line(encoding: &Encoding, encoded: &[u8]) -> bool {
    let body = match encoding {
        Encoding::HeaderLine => encoded.strip_suffix(b"\r\n").unwrap_or(encoded),
        _ => encoded,
    };
    body.iter().any(|b| matches!(b, b'\r' | b'\n'))
}

/// The points of one request a [`PointLabel`] can address (SC4.b, roadmap
/// N2): every value point (headers and `Host` included) and every
/// structural point, discovered once.
struct RewritePoints<'a> {
    request: &'a HttpMessage,
    discovery: Discovery,
}

impl<'a> RewritePoints<'a> {
    fn new(request: &'a HttpMessage) -> Self {
        let discovery = discover_with(
            request,
            DiscoverOptions {
                headers: true,
                host: true,
                structural: true,
            },
        );
        Self { request, discovery }
    }

    /// [`Self::resolve`], refusing a JSON address when discovery left JSON
    /// points out: the first match may then not be the first in the body,
    /// and a miss may only mean "not listed". A value found by its whole
    /// json-path is safe: paths are never cut.
    fn address(&self, label: &PointLabel) -> Result<Option<InsertionPoint>, StepError> {
        let point = self.resolve(label);
        let omitted = self.discovery.json_omitted;
        let unsafe_point = match &point {
            Some(p) => {
                let path = label.as_str().trim().strip_prefix("body.json.");
                let whole_path = path.is_some() && p.context.json_path() == path;
                omitted.long_paths > 0
                    && !whole_path
                    && p.context.taxonomy().starts_with("body.json")
            }
            None => {
                let l = label.as_str().trim().to_ascii_lowercase();
                omitted.any() && (l == "body" || l.starts_with("body.json"))
            }
        };
        if unsafe_point {
            return Err(StepError::UnsafePoint(label.as_str().to_owned()));
        }
        Ok(point)
    }

    /// Resolves a [`PointLabel`] to the first point it addresses, in this
    /// order:
    ///
    /// 1. A structural label (`method`, `path.full`, `path.suffix`,
    ///    `header.append`, `param.append`, `body.form.append`,
    ///    `body.json.append`, `body.json.raw`) — its first such point.
    /// 2. A header by name: `header.value:Name`, `header:Name` or
    ///    `header.Name` address the first `Name` header's value (any header,
    ///    framing ones included, as before).
    /// 3. A value point by taxonomy ([`ContextQuery::matches_point`]: the
    ///    label, or one level deeper by name, `body.form.csrf`), by a
    ///    qualifier naming it (`param.value:id`), or a JSON value by its
    ///    json-path (`body.json.user.role`).
    /// 4. A name or key point (`param.name`, `body.form.name`,
    ///    `body.json.key`) by its label.
    ///
    /// Anything else is `None`.
    fn resolve(&self, label: &PointLabel) -> Option<InsertionPoint> {
        let label = label.as_str().trim();
        if label.is_empty() || degenerate_label(label) {
            return None;
        }
        if let Some(ctx) = Context::from_taxonomy(label).filter(Context::is_structural) {
            let want = ctx.taxonomy();
            return self
                .discovery
                .structural
                .iter()
                .find(|p| p.context.taxonomy() == want)
                .cloned();
        }
        if let Some(point) = self.header_by_name(label) {
            return Some(point);
        }
        let query = ContextQuery::parse(label);
        let named = label
            .split_once(':')
            .map(|(base, name)| (ContextQuery::parse(base), name));
        let json_path = label
            .strip_prefix("body.json.")
            .filter(|rest| !rest.is_empty() && !matches!(*rest, "key" | "value"));
        let by_value = self.discovery.points.iter().find(|p| {
            query.matches_point(p)
                || named.as_ref().is_some_and(|(base, name)| {
                    // `param.value:id`: a qualifier names an unqualified point.
                    p.context.taxonomy().find(':').is_none()
                        && base.matches(&p.context)
                        && p.name == *name
                })
                || json_path.is_some_and(|path| p.context.json_path() == Some(path))
        });
        if let Some(point) = by_value {
            return Some(point.clone());
        }
        self.discovery
            .structural
            .iter()
            .find(|p| query.matches(&p.context))
            .cloned()
    }

    /// `header.value:Name`, `header:Name`, `header.Name`: the first `Name`
    /// header's value, if the request has one.
    fn header_by_name(&self, label: &str) -> Option<InsertionPoint> {
        let rest = label
            .strip_prefix("header.value:")
            .or_else(|| label.strip_prefix("header:"))
            .or_else(|| label.strip_prefix("header."))?;
        let name = rest.trim();
        if name.is_empty() {
            return None;
        }
        let header = self.request.header(name)?;
        let header_name = self.request.span_bytes(header.name);
        let context = if header_name.eq_ignore_ascii_case(b"host") {
            Context::HeaderHost
        } else {
            Context::HeaderValue(HeaderClass::classify(header_name))
        };
        InsertionPoint::new(self.request, header.value, context, name, Encoding::None).ok()
    }
}

#[cfg(test)]
mod sc4_tests;

#[cfg(test)]
mod sc4_adv_tests;

#[cfg(test)]
mod sc4_fix_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn resp(bytes: &[u8]) -> HttpMessage {
        HttpMessage::response(bytes.to_vec())
    }

    #[test]
    fn regex_capture_prefers_group_one() {
        let cap = Capture {
            name: "csrf".into(),
            source: CaptureSource::Body,
            via: CaptureVia::Regex(Box::new(
                regex::bytes::Regex::new(r#"name="csrf" value="([^"]+)""#).unwrap(),
            )),
            required: true,
        };
        let r = resp(b"HTTP/1.1 200 OK\r\n\r\n<input name=\"csrf\" value=\"TOK\">");
        assert_eq!(extract(&r, &cap).unwrap(), Some(b"TOK".to_vec()));
    }

    #[test]
    fn json_capture_navigates_path() {
        let cap = Capture {
            name: "id".into(),
            source: CaptureSource::Body,
            via: CaptureVia::Json("data.items.1.id".into()),
            required: false,
        };
        let r =
            resp(b"HTTP/1.1 200 OK\r\n\r\n{\"data\":{\"items\":[{\"id\":\"a\"},{\"id\":\"b\"}]}}");
        assert_eq!(extract(&r, &cap).unwrap(), Some(b"b".to_vec()));
    }

    #[test]
    fn header_capture_reads_value() {
        let cap = Capture {
            name: "loc".into(),
            source: CaptureSource::Body,
            via: CaptureVia::Header("Location".into()),
            required: true,
        };
        let r = resp(b"HTTP/1.1 302 Found\r\nLocation: /next\r\n\r\n");
        assert_eq!(extract(&r, &cap).unwrap(), Some(b"/next".to_vec()));
    }

    #[test]
    fn missing_required_capture_errors() {
        let step = Step::template(HttpMessage::request(b"GET / HTTP/1.1\r\n\r\n".to_vec()))
            .with_capture(Capture {
                name: "x".into(),
                source: CaptureSource::Body,
                via: CaptureVia::Header("Nope".into()),
                required: true,
            });
        let mut vars = Vars::new();
        let r = resp(b"HTTP/1.1 200 OK\r\n\r\n");
        assert!(matches!(
            step.capture_into(&r, &mut vars),
            Err(StepError::MissingCapture(n)) if n == "x"
        ));
    }

    #[test]
    fn rewrite_patches_a_header_point() {
        let step = Step::insertion(HttpMessage::request(
            b"GET / HTTP/1.1\r\nHost: h\r\nX-CSRF: old\r\n\r\n".to_vec(),
        ))
        .with_rewrite(Rewrite {
            point: PointLabel::new("header.value:X-CSRF"),
            value: "{{csrf}}".into(),
        });
        let mut vars = Vars::new();
        vars.set("csrf", b"NEW".to_vec());
        let out = step.render(&vars).unwrap();
        assert_eq!(out.header_value("X-CSRF"), Some(&b"NEW"[..]));
    }

    #[test]
    fn unresolved_point_is_skipped() {
        let step = Step::insertion(HttpMessage::request(
            b"POST / HTTP/1.1\r\nHost: h\r\n\r\nbody".to_vec(),
        ))
        .with_rewrite(Rewrite {
            point: PointLabel::new("body.form.csrf"),
            value: "X".into(),
        });
        // F3 not landed: the request is unchanged rather than mangled.
        let out = step.render(&Vars::new()).unwrap();
        assert_eq!(out.body(), b"body");
    }
}
