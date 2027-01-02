//! `capture.state` and `credential.offer` (BX6, `docs/ux/hexglass.md` §9;
//! design D4, G4): the parser of the two untrusted bodies and the shapes the
//! browser-observation store keeps ([`super::observations`]).
//!
//! Everything here comes from a page through HEXE's browser: hostile by
//! design. The parser never panics (proptest below), caps every list and
//! string, and keeps a value only when the capture says `values: true` (a
//! value in a capture without it is refused, so a broken or forged worker
//! cannot slip one into the default capture).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::assets::validate::{self, HttpUrl};
use crate::net::Target;

/// Most cookies one capture takes.
pub const MAX_COOKIES: usize = 64;
/// Most keys per storage area.
pub const MAX_KEYS: usize = 128;
/// Most endpoints one capture takes.
pub const MAX_ENDPOINTS: usize = 512;
/// Longest cookie name or storage key (bytes).
pub const MAX_NAME: usize = 256;
/// Longest cookie value kept (bytes; a browser keeps at most 4096).
pub const MAX_COOKIE_VALUE: usize = 4096;
/// Longest storage value kept (bytes); a longer one is hashed whole by the
/// browser and sent with `value_omitted`.
pub const MAX_STORAGE_VALUE: usize = 16 * 1024;
/// Most value bytes one capture carries in all.
pub const MAX_VALUES_TOTAL: usize = 256 * 1024;
/// Longest token `credential.offer` takes (chars): what the credential
/// form's field holds, so the form never cuts it.
pub const MAX_OFFER_VALUE: usize = 2048;
/// Largest size a capture may report for one value (bytes).
pub(super) const MAX_SIZE: u64 = 1 << 30;

/// Why a body was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CaptureError {
    /// A field is wrong: `bad_body` naming it.
    #[error("{field}: {message}")]
    Bad {
        /// The field (`cookies`, `storage.local`, …).
        field: &'static str,
        /// What is wrong.
        message: &'static str,
    },
    /// Over [`MAX_VALUES_TOTAL`]: `too_large`.
    #[error("the captured values are over 256 KiB")]
    TooLarge,
}

pub(super) fn bad(field: &'static str, message: &'static str) -> CaptureError {
    CaptureError::Bad { field, message }
}

/// How a page named an endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum How {
    /// A `fetch` the page made (resource timing).
    Fetch,
    /// An `XMLHttpRequest` the page made.
    Xhr,
    /// A form's action.
    Form,
    /// A link's `href`.
    Link,
    /// The captured document itself.
    Page,
}

impl How {
    /// The wire word.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fetch => "fetch",
            Self::Xhr => "xhr",
            Self::Form => "form",
            Self::Link => "link",
            Self::Page => "page",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        [Self::Fetch, Self::Xhr, Self::Form, Self::Link, Self::Page]
            .into_iter()
            .find(|h| h.as_str() == s)
    }
}

/// One cookie as captured: its name, the value's size and SHA-256, its
/// flags, and the value only after "Capture values".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CookieObs {
    /// The name (page-reported).
    pub name: String,
    /// The value's length in bytes.
    pub size: u64,
    /// SHA-256 of the value, 64 lowercase hex.
    pub sha256: String,
    /// `HttpOnly` (a page script cannot read it; the extension can).
    #[serde(default)]
    pub http_only: bool,
    /// `Secure`.
    #[serde(default)]
    pub secure: bool,
    /// The value, only when the capture kept values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

/// One `localStorage` / `sessionStorage` key as captured.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageObs {
    /// The key (page-reported).
    pub key: String,
    /// The value's length in bytes.
    pub size: u64,
    /// SHA-256 of the value, 64 lowercase hex.
    pub sha256: String,
    /// The value looks like a JWT.
    #[serde(default)]
    pub jwt: bool,
    /// Values were kept, but this one was too long to carry.
    #[serde(default)]
    pub value_omitted: bool,
    /// The value, only when the capture kept values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

/// An endpoint a page named, as captured (not yet checked against the
/// scope).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedEndpoint {
    /// The URL, checked (no fragment).
    pub url: HttpUrl,
    /// How the page named it.
    pub how: How,
}

/// A parsed `capture.state` body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    /// The captured document's origin.
    pub origin: HttpUrl,
    /// The document the browser actually read (on `origin`): the scope is
    /// checked on it, so a path rule holds HEXE-side too.
    pub page: HttpUrl,
    /// Values were asked for (the second explicit choice, D4).
    pub values: bool,
    /// The cookies for the document.
    pub cookies: Vec<CookieObs>,
    /// `localStorage`.
    pub local: Vec<StorageObs>,
    /// `sessionStorage`.
    pub session: Vec<StorageObs>,
    /// The endpoints the page named.
    pub endpoints: Vec<CapturedEndpoint>,
}

/// `https://shop.example` for an origin (the scheme's default port left
/// out), the store's key.
pub fn origin_text(origin: &HttpUrl) -> String {
    Target::new(origin.scheme, origin.host.clone(), origin.port).to_string()
}

/// Parses an origin: an absolute http(s) URL with nothing after its
/// authority but an optional `/`.
pub fn parse_origin(s: &str) -> Option<HttpUrl> {
    let u = validate::http_url(s).ok()?;
    let after = s.split_once("://")?.1;
    let tail = &after[after.find('/').unwrap_or(after.len())..];
    (u.target == "/" && (tail.is_empty() || tail == "/") && !s.contains(['?', '#'])).then_some(u)
}

pub(super) fn origin_of(body: &Map<String, Value>) -> Result<HttpUrl, CaptureError> {
    body.get("origin")
        .and_then(Value::as_str)
        .and_then(parse_origin)
        .ok_or_else(|| bad("origin", "origin must be an http(s) origin"))
}

pub(super) fn flag(
    o: &Map<String, Value>,
    k: &str,
    field: &'static str,
) -> Result<bool, CaptureError> {
    match o.get(k) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(field, "flags are true or false")),
    }
}

fn size(o: &Map<String, Value>, field: &'static str) -> Result<u64, CaptureError> {
    o.get("size")
        .and_then(Value::as_u64)
        .filter(|n| *n <= MAX_SIZE)
        .ok_or_else(|| bad(field, "size must be a byte count"))
}

/// A SHA-256 as the store keeps it: 64 lowercase hex digits.
pub(super) fn sha_ok(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A storage key: 1–256 bytes.
pub(super) fn storage_key(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_NAME
}

fn sha(o: &Map<String, Value>, field: &'static str) -> Result<String, CaptureError> {
    o.get("sha256")
        .and_then(Value::as_str)
        .filter(|s| sha_ok(s))
        .map(str::to_owned)
        .ok_or_else(|| bad(field, "sha256 must be 64 lowercase hex digits"))
}

/// The value of an entry: refused without `values`, capped with it.
fn value(
    o: &Map<String, Value>,
    values: bool,
    max: usize,
    field: &'static str,
    total: &mut usize,
) -> Result<Option<String>, CaptureError> {
    match o.get("value") {
        None | Some(Value::Null) => Ok(None),
        Some(_) if !values => Err(bad(field, "a value needs values: true")),
        Some(Value::String(v)) if v.len() <= max => {
            *total = total.saturating_add(v.len());
            if *total > MAX_VALUES_TOTAL {
                return Err(CaptureError::TooLarge);
            }
            Ok(Some(v.clone()))
        }
        Some(_) => Err(bad(field, "a value is a string within its cap")),
    }
}

/// A cookie name: 1–256 bytes, no control character, `;` or `=`.
pub(super) fn cookie_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_NAME
        && !s.chars().any(|c| c.is_control() || c == ';' || c == '=')
}

pub(super) fn list<'a>(
    v: Option<&'a Value>,
    max: usize,
    field: &'static str,
) -> Result<&'a [Value], CaptureError> {
    match v {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) if a.len() <= max => Ok(a),
        Some(Value::Array(_)) => Err(bad(field, "too many entries")),
        Some(_) => Err(bad(field, "must be a list")),
    }
}

fn cookies(
    body: &Map<String, Value>,
    values: bool,
    total: &mut usize,
) -> Result<Vec<CookieObs>, CaptureError> {
    const F: &str = "cookies";
    let mut out: Vec<CookieObs> = Vec::new();
    for c in list(body.get(F), MAX_COOKIES, F)? {
        let o = c
            .as_object()
            .ok_or_else(|| bad(F, "each cookie is an object"))?;
        let name = o
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| cookie_name(n))
            .ok_or_else(|| bad(F, "a cookie needs a name"))?;
        let cookie = CookieObs {
            name: name.to_owned(),
            size: size(o, F)?,
            sha256: sha(o, F)?,
            http_only: flag(o, "http_only", F)?,
            secure: flag(o, "secure", F)?,
            value: value(o, values, MAX_COOKIE_VALUE, F, total)?,
        };
        // Two cookies of one name (another path or domain): the first,
        // the one a browser sends first, stands for the name.
        if !out.iter().any(|x| x.name == cookie.name) {
            out.push(cookie);
        }
    }
    Ok(out)
}

fn area(
    v: Option<&Value>,
    values: bool,
    field: &'static str,
    total: &mut usize,
) -> Result<Vec<StorageObs>, CaptureError> {
    let mut out: Vec<StorageObs> = Vec::new();
    for e in list(v, MAX_KEYS, field)? {
        let o = e
            .as_object()
            .ok_or_else(|| bad(field, "each key is an object"))?;
        let key = o
            .get("key")
            .and_then(Value::as_str)
            .filter(|k| storage_key(k))
            .ok_or_else(|| bad(field, "a key is 1 to 256 bytes"))?;
        let item = StorageObs {
            key: key.to_owned(),
            size: size(o, field)?,
            sha256: sha(o, field)?,
            jwt: flag(o, "jwt", field)?,
            value_omitted: values && flag(o, "value_omitted", field)?,
            value: value(o, values, MAX_STORAGE_VALUE, field, total)?,
        };
        if !out.iter().any(|x| x.key == item.key) {
            out.push(item);
        }
    }
    Ok(out)
}

fn endpoints(body: &Map<String, Value>) -> Result<Vec<CapturedEndpoint>, CaptureError> {
    const F: &str = "endpoints";
    let mut out: Vec<CapturedEndpoint> = Vec::new();
    for e in list(body.get(F), MAX_ENDPOINTS, F)? {
        let o = e
            .as_object()
            .ok_or_else(|| bad(F, "each endpoint is an object"))?;
        let url = o
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| bad(F, "an endpoint url is a string"))?;
        let how = o
            .get("how")
            .and_then(Value::as_str)
            .and_then(How::parse)
            .ok_or_else(|| bad(F, "how is fetch, xhr, form, link or page"))?;
        // A URL HEXE cannot file (not http(s), user info, a name it does
        // not take) is the page's oddity, not a broken capture: skipped.
        if let Ok(url) = validate::http_url(url) {
            out.push(CapturedEndpoint { url, how });
        }
    }
    Ok(out)
}

/// The document the browser read: `page_url`, required, an http(s) URL on
/// `origin`. HEXE checks the scope on it (a path rule as well as a host
/// rule), not on the origin alone.
pub(super) fn page_of(
    body: &Map<String, Value>,
    origin: &HttpUrl,
) -> Result<HttpUrl, CaptureError> {
    let u = match body.get("page_url") {
        Some(Value::String(u)) => u,
        None | Some(Value::Null) => return Err(bad("page_url", "the page's URL is needed")),
        Some(_) => return Err(bad("page_url", "must be a string")),
    };
    let p = validate::http_url(u).map_err(|_| bad("page_url", "not an http(s) URL"))?;
    if (p.scheme, p.host.as_str(), p.port) != (origin.scheme, origin.host.as_str(), origin.port) {
        return Err(bad("page_url", "the page is not on the origin"));
    }
    Ok(p)
}

/// Parses a `capture.state` body (untrusted).
pub fn parse_capture(body: &Map<String, Value>) -> Result<Capture, CaptureError> {
    let origin = origin_of(body)?;
    let values = flag(body, "values", "values")?;
    let page = page_of(body, &origin)?;
    let mut total = 0usize;
    let cookies = cookies(body, values, &mut total)?;
    let (local, session) = match body.get("storage") {
        None | Some(Value::Null) => (Vec::new(), Vec::new()),
        Some(Value::Object(s)) => (
            area(s.get("local"), values, "storage.local", &mut total)?,
            area(s.get("session"), values, "storage.session", &mut total)?,
        ),
        Some(_) => return Err(bad("storage", "storage is an object")),
    };
    Ok(Capture {
        origin,
        page,
        values,
        cookies,
        local,
        session,
        endpoints: endpoints(body)?,
    })
}

/// Where an offered token came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferFrom {
    /// A cookie.
    Cookie,
    /// `localStorage`.
    Local,
    /// `sessionStorage`.
    Session,
}

impl OfferFrom {
    /// The wire word, also the label's (`cookie`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cookie => "cookie",
            Self::Local => "localStorage",
            Self::Session => "sessionStorage",
        }
    }
}

/// A parsed `credential.offer` body: one token for the credential form.
/// `value` is a secret: never log it.
#[derive(Clone, PartialEq, Eq)]
pub struct Offer {
    /// The page's origin.
    pub origin: HttpUrl,
    /// The document the token was read on (on `origin`; the scope is
    /// checked on it).
    pub page: HttpUrl,
    /// Where the token was.
    pub from: OfferFrom,
    /// Its cookie name or storage key (page-reported).
    pub name: String,
    /// The token.
    pub value: String,
}

impl std::fmt::Debug for Offer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Offer")
            .field("origin", &origin_text(&self.origin))
            .field("from", &self.from)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Parses a `credential.offer` body (untrusted).
pub fn parse_offer(body: &Map<String, Value>) -> Result<Offer, CaptureError> {
    let origin = origin_of(body)?;
    let page = page_of(body, &origin)?;
    let from = match body.get("from").and_then(Value::as_str) {
        Some("cookie") => OfferFrom::Cookie,
        Some("local") => OfferFrom::Local,
        Some("session") => OfferFrom::Session,
        _ => return Err(bad("from", "from is cookie, local or session")),
    };
    let name = body
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty() && n.len() <= MAX_NAME)
        .ok_or_else(|| bad("name", "a name is 1 to 256 bytes"))?;
    let value = body
        .get("value")
        .and_then(Value::as_str)
        .filter(|v| {
            !v.is_empty()
                && v.chars().count() <= MAX_OFFER_VALUE
                && !v.chars().any(char::is_control)
        })
        .ok_or_else(|| bad("value", "the token is 1 to 2048 characters, no control"))?;
    Ok(Offer {
        origin,
        page,
        from,
        name: name.to_owned(),
        value: value.to_owned(),
    })
}

#[cfg(test)]
#[path = "capture_tests.rs"]
mod tests;
