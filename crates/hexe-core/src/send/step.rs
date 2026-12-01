//! The shared [`Step`]: one request plus its `capture` → `rewrite` wiring.
//!
//! A step is the atom both Recast binding and scanner sequence checks are built
//! from (spec §6/§8): `Recast bound group = steps + send plan`,
//! `Scanner sequence = steps + send plan + payloads + detect`. This module owns
//! the request-under-test, the captures it pulls from its response and the
//! rewrites it patches in from earlier captures — everything but payloads and
//! the matcher, which the scanner adds on top.

use std::time::Duration;

use crate::http::{HttpError, HttpMessage, Span};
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

/// A context-addressed location a [`Rewrite`] patches.
///
/// The addressing scheme is the spec's hierarchical context taxonomy (F3). That
/// type does not exist on `main` yet, so this is a newtype over its dotted
/// string label, swappable for the real taxonomy once F3 lands.
// TODO(F3): replace the inner `String` with the hierarchical context-label type
// and route resolution through the pluggable insertion detectors.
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
    /// shared cookie jar.
    pub fn template(request: HttpMessage) -> Self {
        Self {
            source: StepSource::Template,
            request,
            captures: Vec::new(),
            rewrites: Vec::new(),
            use_cookie_jar: true,
            target: None,
            timeout: None,
            fix_content_length: false,
            user_vars: false,
        }
    }

    /// Fills the user's variables into this step (see [`Step::user_vars`]).
    #[must_use]
    pub fn with_user_vars(mut self) -> Self {
        self.user_vars = true;
        self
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
        let template = self.request.as_bytes();
        // A value with CR/LF may not land in the head (QA-1840): it would
        // split a header into new ones (or a second request on a kept
        // connection). The body takes raw bytes as they are.
        let interpolated = vars
            .interpolate_checked(template, head_end(template))
            .map_err(StepError::UnsafeValue)?;
        let mut msg = HttpMessage::request(interpolated);
        if self.rewrites.is_empty() {
            return Ok(msg);
        }
        let mut edits: Vec<(Span, Vec<u8>)> = Vec::with_capacity(self.rewrites.len());
        for rw in &self.rewrites {
            match resolve_point(&msg, &rw.point) {
                // Every resolvable point is a header value: the head.
                Some(span) => edits.push((
                    span,
                    vars.interpolate_checked(rw.value.as_bytes(), usize::MAX)
                        .map_err(StepError::UnsafeValue)?,
                )),
                None => {
                    // F3 not landed: an unresolved label is skipped, not faked.
                    tracing::debug!(point = %rw.point.as_str(), "rewrite point unresolved (pending F3 taxonomy)");
                }
            }
        }
        // Spans are against `msg`'s current bytes; `replace_spans` shifts the
        // rest itself. Overlapping points are rejected there.
        msg.replace_spans(edits).map_err(StepError::Rewrite)?;
        Ok(msg)
    }

    /// Runs this step's captures over `response` into `vars`.
    pub(crate) fn capture_into(
        &self,
        response: &HttpMessage,
        vars: &mut Vars,
    ) -> Result<(), StepError> {
        for cap in &self.captures {
            match extract(response, cap) {
                Some(value) => vars.set(cap.name.clone(), value),
                None if cap.required => return Err(StepError::MissingCapture(cap.name.clone())),
                None => tracing::debug!(name = %cap.name, "optional capture not found"),
            }
        }
        Ok(())
    }
}

/// Why rendering or capturing a step failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StepError {
    /// A `required` capture produced nothing.
    #[error("required capture {0:?} was not found in the response")]
    MissingCapture(String),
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

/// Pulls a capture's value out of `response`, or `None` if it is not there.
fn extract(response: &HttpMessage, cap: &Capture) -> Option<Vec<u8>> {
    match &cap.via {
        CaptureVia::Header(name) => response.header_value(name).map(<[u8]>::to_vec),
        CaptureVia::Regex(re) => {
            let hay = match cap.source {
                CaptureSource::Body => response.body(),
                CaptureSource::All => response.as_bytes(),
            };
            let caps = re.captures(hay)?;
            let m = caps.get(1).or_else(|| caps.get(0))?;
            Some(m.as_bytes().to_vec())
        }
        CaptureVia::Json(path) => {
            let value: serde_json::Value = serde_json::from_slice(response.body()).ok()?;
            json_path(&value, path).map(json_scalar)
        }
    }
}

/// Navigates a dotted path (`a.b.0`) into a JSON value.
fn json_path<'a>(root: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    let mut cur = root;
    for seg in path.split('.').filter(|s| !s.is_empty()) {
        cur = match cur {
            serde_json::Value::Object(map) => map.get(seg)?,
            serde_json::Value::Array(arr) => arr.get(seg.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(cur)
}

/// A JSON scalar's bytes (strings unquoted; objects/arrays serialised).
fn json_scalar(value: &serde_json::Value) -> Vec<u8> {
    match value {
        serde_json::Value::String(s) => s.clone().into_bytes(),
        serde_json::Value::Null => Vec::new(),
        other => other.to_string().into_bytes(),
    }
}

/// Resolves a [`PointLabel`] to a byte span in `request`.
///
/// Pending F3, only header-value labels are resolvable (the one taxonomy
/// mapping that is unambiguous from parsed headers): `header.value:Name`,
/// `header:Name` or `header.Name` address the first `Name` header's value.
/// Every other label returns `None` and its rewrite is skipped.
fn resolve_point(request: &HttpMessage, point: &PointLabel) -> Option<Span> {
    let label = point.as_str();
    let rest = label
        .strip_prefix("header.value:")
        .or_else(|| label.strip_prefix("header:"))
        .or_else(|| label.strip_prefix("header."))?;
    let name = rest.trim();
    if name.is_empty() {
        return None;
    }
    request.header(name).map(|h| h.value)
}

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
        assert_eq!(extract(&r, &cap), Some(b"TOK".to_vec()));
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
        assert_eq!(extract(&r, &cap), Some(b"b".to_vec()));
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
        assert_eq!(extract(&r, &cap), Some(b"/next".to_vec()));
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
