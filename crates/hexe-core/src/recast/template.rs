//! Send to Recast with a session template (L7): the request a discovered
//! URL (an ffuf hit, a service's `/`) opens with in Recast. Nothing here
//! sends anything (rule 9); the caller opens a tab.
//!
//! # Precedence (user-approved, Phase L)
//!
//! 1. The history entry the user picked ([`TemplatePick::History`]).
//! 2. Otherwise the newest **same-origin** (scheme, host, port), **in-scope**
//!    Proxy or Recast request, preferring one that carries `Cookie` or
//!    `Authorization` and got a 2xx answer ([`best_candidate`]).
//! 3. Otherwise the originating ffuf run's own request: its `-X` method and
//!    `-H`/`-b` headers, read from the job's recorded argv
//!    ([`ffuf_request`]), when they carry anything.
//! 4. Otherwise a bare `GET` ([`plain_get`]), as the S5 example request.
//!
//! `[target] url_template = "plain"` ([`TemplateMode::Plain`]) skips 2 and
//! 3; an explicit pick still wins.
//!
//! # What a template keeps
//!
//! Fresh bytes are built; the history entry is never touched. The request
//! line becomes `GET <path?query> HTTP/1.1` and `Host` names the URL's
//! authority. Every other header is kept in order (Cookie, Authorization,
//! User-Agent, Accept-*, custom `X-*` …) except those that describe a body
//! or a condition (`Content-*`, `If-*`, `Range`), hop-by-hop and
//! connection headers (`Connection`, `Keep-Alive`, `TE`, `Trailer`,
//! `Transfer-Encoding`, `Upgrade`, `Expect`, `Proxy-*`, `Sec-WebSocket-*`,
//! `HTTP2-Settings`, and any header a `Connection` header names), a
//! header whose name is not a token (HTTP/2
//! pseudo-headers, junk) or whose value holds CR, LF or NUL. The body is
//! dropped. A head longer than [`MAX_HEAD`] (no blank line within it) is
//! not used.
//!
//! # Where it connects
//!
//! [`UrlSpot::for_url`] pins the connection like the example request
//! (L3/L5 decision): a URL on an IP literal connects there; a URL on a name
//! connects to the asset host's first scanned address (the one scope is
//! checked on), with the name only in `Host` and the SNI. No name is ever
//! resolved here; a host without a scanned address connects to its
//! validated name, as the example request does.
//!
//! # Origin
//!
//! A row is the same origin only when its connection (scheme, host, port,
//! as recorded) **and** its own `Host` header name the URL's origin (a
//! missing `Host` passes; two never do): a request that went here but
//! named another site carries that site's session.
//!
//! # Scope
//!
//! A history row is a candidate only when the policy says its host is
//! `Allowed`: a template whose host is out of scope (or excluded) is never
//! picked, not even explicitly.

use std::net::IpAddr;
use std::time::SystemTime;

use bytes::Bytes;
use serde::Deserialize;

use crate::actions::guard;
use crate::assets::validate::{self, ValueError};
use crate::assets::Host;
use crate::history::{
    HistoryId, HistoryQuery, HistoryResult, HistoryStore, HistorySummary, SortColumn, SortDir,
    ToolSource,
};
use crate::http::HttpMessage;
use crate::jobs::JobId;
use crate::net::{Scheme, Target};
use crate::tools::{Decision, TargetPolicy, FUZZ_KEYWORD};

/// Most same-origin rows offered in the picker.
pub const MAX_CANDIDATES: usize = 20;
/// Most bytes of a history request read as its head.
pub const MAX_HEAD: usize = 64 * 1024;
/// Most headers a template carries.
const MAX_HEADERS: usize = 100;
/// Longest header (name plus value) a template carries.
const MAX_HEADER_BYTES: usize = 8 * 1024;
/// Longest method taken from an ffuf command line.
const MAX_METHOD: usize = 32;

/// `[target] url_template`: what an automatic template is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TemplateMode {
    /// Carry the session of a same-origin history request (precedence 2–4).
    #[default]
    Session,
    /// Always a bare `GET`.
    Plain,
}

/// Which template to build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TemplatePick {
    /// The precedence, under this mode.
    Auto(TemplateMode),
    /// This history entry (the user's pick).
    History(HistoryId),
    /// A bare `GET` (the user's pick: `Plain GET (no session)`).
    Plain,
}

/// Why a template is a bare `GET`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlainWhy {
    /// No usable same-origin Proxy or Recast request.
    NoHistory,
    /// Same-origin requests exist, but their host is not in scope.
    OutOfScope,
    /// The user picked `Plain GET`.
    Chosen,
    /// `[target] url_template = "plain"`.
    Setting,
    /// The history could not be read.
    Unavailable,
}

/// Where a template came from (the Recast notice line says it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateSource {
    /// A history request.
    History {
        /// Its row.
        id: HistoryId,
        /// The tool that recorded it.
        tool: ToolSource,
        /// Its method.
        method: String,
        /// Its path and query.
        path: String,
        /// When it was sent.
        started: SystemTime,
        /// Its response status.
        status: Option<u16>,
        /// Notable headers carried (`Cookie`, `Authorization`, `X-*`).
        carried: Vec<String>,
        /// The user picked it (rather than the precedence).
        picked: bool,
    },
    /// The ffuf run that found the URL.
    Ffuf {
        /// The job.
        job: JobId,
        /// Notable headers carried.
        carried: Vec<String>,
    },
    /// A bare `GET`.
    Plain(PlainWhy),
    /// The operation an API description names (OPENAPI): its example
    /// values. It never carries a session.
    Description {
        /// Its path, query and body values, for Ritual.
        points: Vec<std::ops::Range<usize>>,
        /// A credential in it is a placeholder.
        placeholder: bool,
    },
}

impl TemplateSource {
    /// The notable headers carried (empty for a bare `GET`).
    pub fn carried(&self) -> &[String] {
        match self {
            Self::History { carried, .. } | Self::Ffuf { carried, .. } => carried,
            Self::Plain(_) | Self::Description { .. } => &[],
        }
    }
}

/// One same-origin, in-scope history request the picker offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateCandidate {
    /// Its row.
    pub id: HistoryId,
    /// The tool that recorded it.
    pub tool: ToolSource,
    /// Its method (lossy, as stored).
    pub method: String,
    /// Its path and query (lossy, as stored).
    pub path: String,
    /// Its response status.
    pub status: Option<u16>,
    /// When it was sent.
    pub started: SystemTime,
    /// It carries `Cookie` or `Authorization`.
    pub session: bool,
    /// It carries a non-empty `Cookie`.
    pub cookie: bool,
    /// It carries a non-empty `Authorization`.
    pub authorization: bool,
}

/// A request built for Recast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Templated {
    /// The request (fresh bytes).
    pub request: HttpMessage,
    /// Where it connects (pinned, see the module docs).
    pub target: Target,
    /// Where the template came from.
    pub source: TemplateSource,
    /// What the picker offers, newest first.
    pub candidates: Vec<TemplateCandidate>,
}

/// Why no request was built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TemplateError {
    /// The URL is not a strict `http(s)` URL.
    #[error("not a usable URL: {0}")]
    Url(#[from] ValueError),
    /// The picked history entry no longer exists.
    #[error("history entry {0} is gone")]
    Gone(HistoryId),
    /// The picked entry is for another origin.
    #[error("history entry {0} is for another origin")]
    OtherOrigin(HistoryId),
    /// The picked entry's host is not in scope.
    #[error("history entry {0} is not in scope")]
    OutOfScope(HistoryId),
    /// The picked entry has no complete, usable request head.
    #[error("history entry {0} has no usable request")]
    Unusable(HistoryId),
}

/// The URL a request is built for, and where it connects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlSpot {
    /// `http` or `https`.
    pub scheme: Scheme,
    /// The host as the `Host` header names it (no brackets, no port).
    pub host: String,
    /// The port.
    pub port: u16,
    /// Path and query, starting with `/`.
    pub path: String,
    /// Where the connection goes.
    pub target: Target,
}

impl UrlSpot {
    /// The spot for `url` (strictly validated) on asset host `host`, pinned
    /// as the module docs say.
    pub fn for_url(url: &str, host: Option<&Host>) -> Result<Self, TemplateError> {
        Self::for_url_at(url, host.and_then(scanned_address))
    }

    /// [`Self::for_url`] with the asset host's scanned address already
    /// known (`pin`, L11: the job is built after the host object is gone).
    pub fn for_url_at(url: &str, pin: Option<IpAddr>) -> Result<Self, TemplateError> {
        let u = validate::http_url(url)?;
        let target = if u.host.parse::<IpAddr>().is_ok() {
            u.net_target()
        } else {
            match pin {
                Some(ip) => {
                    let mut t = Target::new(u.scheme, ip.to_string(), u.port);
                    if u.scheme == Scheme::Https {
                        t.sni_override = Some(u.host.clone());
                    }
                    t
                }
                None => u.net_target(),
            }
        };
        Ok(Self {
            scheme: u.scheme,
            host: u.host,
            port: u.port,
            path: u.target,
            target,
        })
    }

    /// `host[:port]` for the `Host` header.
    pub fn authority(&self) -> String {
        Target::new(self.scheme, self.host.clone(), self.port).authority()
    }

    /// `scheme://authority/path`.
    pub fn url(&self) -> String {
        format!(
            "{}{}",
            Target::new(self.scheme, self.host.clone(), self.port),
            self.path
        )
    }

    /// The scanned address the connection is pinned to, when it differs
    /// from the URL's host (a URL on a name; see [`Self::for_url`]).
    pub fn pinned_host(&self) -> Option<&str> {
        (self.target.host.parse::<IpAddr>().is_ok()
            && !self.target.host.eq_ignore_ascii_case(&self.host))
        .then_some(self.target.host.as_str())
    }

    /// Whether history row `s` was recorded for this origin's connection:
    /// the URL's host, or (L7 review b) the address it is pinned to (a
    /// Recast send of a pinned request is recorded under the address;
    /// its `Host` header must then name the URL's host, see
    /// [`host_header_matches`]).
    pub fn same_origin(&self, s: &HistorySummary) -> bool {
        s.scheme == self.scheme
            && s.port == self.port
            && (s.host.eq_ignore_ascii_case(&self.host)
                || self
                    .pinned_host()
                    .is_some_and(|p| s.host.eq_ignore_ascii_case(p)))
    }

    /// Whether row `s` was recorded under the pinned address rather than
    /// the URL's host (its `Host` header is then required).
    fn via_pin(&self, s: &HistorySummary) -> bool {
        !s.host.eq_ignore_ascii_case(&self.host)
    }
}

/// The asset host's first scanned address, if it passes validation (the
/// one the example request pins to).
pub fn scanned_address(host: &Host) -> Option<IpAddr> {
    let a = host.addresses.first()?;
    let ip = validate::ip(&a.to_string()).ok()?;
    guard(&ip.to_string(), true).ok()?;
    Some(ip)
}

/// The bare `GET` for `spot` (as the S5 example request and ffuf replay).
pub fn plain_get(spot: &UrlSpot) -> HttpMessage {
    plain_get_for(&spot.path, &spot.authority())
}

/// The bare `GET` of `path` with `Host: authority`.
pub fn plain_get_for(path: &str, authority: &str) -> HttpMessage {
    HttpMessage::request(
        format!(
            "GET {path} HTTP/1.1\r\nHost: {authority}\r\nAccept: */*\r\nConnection: close\r\n\r\n"
        )
        .into_bytes(),
    )
}

/// Whether `b` is an RFC 9110 `tchar`.
pub(crate) fn is_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

/// Whether a header named `name` is left out of a template.
fn dropped(name: &[u8]) -> bool {
    let n = name.to_ascii_lowercase();
    let starts = |p: &[u8]| n.starts_with(p);
    matches!(
        n.as_slice(),
        b"host"
            | b"range"
            | b"transfer-encoding"
            | b"te"
            | b"trailer"
            | b"connection"
            | b"keep-alive"
            | b"upgrade"
            | b"expect"
            | b"http2-settings"
    ) || starts(b"content-")
        || starts(b"if-")
        || starts(b"proxy-")
        || starts(b"sec-websocket-")
}

/// Whether a header may be written into a template at all.
fn writable(name: &[u8], value: &[u8]) -> bool {
    !name.is_empty()
        && name.iter().all(|b| is_tchar(*b))
        && !value.iter().any(|b| matches!(b, b'\r' | b'\n' | 0))
        && name.len().saturating_add(value.len()) <= MAX_HEADER_BYTES
}

/// Whether a header named `name` is worth naming in the notice.
fn notable(name: &[u8]) -> bool {
    let n = name.to_ascii_lowercase();
    n == b"cookie" || n == b"authorization" || n.starts_with(b"x-")
}

/// `x-api-key` → `X-Api-Key` (h2 history stores names lowercased).
fn display_name(name: &[u8]) -> String {
    let s = String::from_utf8_lossy(name);
    s.split('-')
        .map(|part| {
            let mut c = part.chars();
            match c.next() {
                // `format!` rather than `String + &String`: the `smartstring`
                // crate (pulled in by `rhai`) adds an `Add<SmartString> for
                // String` impl, which makes the `+`-operator RHS coercion from
                // `&String` to `&str` ambiguous.
                Some(f) => format!(
                    "{}{}",
                    f.to_ascii_uppercase(),
                    c.as_str().to_ascii_lowercase()
                ),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// Adds `name` to `carried` once (case-insensitively).
fn note(carried: &mut Vec<String>, name: &[u8]) {
    if notable(name) {
        let shown = display_name(name);
        if !carried.iter().any(|c| c.eq_ignore_ascii_case(&shown)) {
            carried.push(shown);
        }
    }
}

/// The head of a recorded request: the bytes up to and including its blank
/// line, or `None` if it has none within `raw` (cut at [`MAX_HEAD`], or
/// not a request).
fn head_of(raw: &[u8]) -> Option<&[u8]> {
    let crlf = raw.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4);
    let lf = raw.windows(2).position(|w| w == b"\n\n").map(|i| i + 2);
    let end = match (crlf, lf) {
        (Some(a), Some(b)) => a.min(b),
        (a, b) => a.or(b)?,
    };
    raw.get(..end)
}

/// Writes `method path HTTP/1.1`, `Host` and `headers` (each checked).
fn assemble<'a>(
    method: &str,
    path: &str,
    authority: &str,
    headers: impl Iterator<Item = (&'a [u8], &'a [u8])>,
) -> (HttpMessage, Vec<String>) {
    let mut out = format!("{method} {path} HTTP/1.1\r\nHost: {authority}\r\n").into_bytes();
    let mut carried = Vec::new();
    let mut n = 0;
    for (name, value) in headers {
        if n >= MAX_HEADERS {
            break;
        }
        if dropped(name) || !writable(name, value) {
            continue;
        }
        out.extend_from_slice(name);
        out.extend_from_slice(b": ");
        out.extend_from_slice(value);
        out.extend_from_slice(b"\r\n");
        note(&mut carried, name);
        n += 1;
    }
    out.extend_from_slice(b"\r\n");
    (HttpMessage::request(out), carried)
}

/// The template request for `path` on `authority` from a recorded request
/// (`raw`: at least its head), and the notable headers it carries; `None`
/// if `raw` has no complete head.
pub fn template_request(
    path: &str,
    authority: &str,
    raw: &[u8],
) -> Option<(HttpMessage, Vec<String>)> {
    let head = head_of(raw)?;
    let msg = HttpMessage::request(Bytes::copy_from_slice(head));
    // Headers a `Connection` header names are hop-by-hop too (RFC 9110
    // §7.6.1): they were meant for the proxy hop that recorded them.
    let hop: Vec<Vec<u8>> = msg
        .headers()
        .iter()
        .filter(|h| {
            h.separator.is_some() && msg.span_bytes(h.name).eq_ignore_ascii_case(b"connection")
        })
        .flat_map(|h| msg.span_bytes(h.value).split(|b| *b == b','))
        .map(|t| t.trim_ascii().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    let headers = msg
        .headers()
        .iter()
        .filter(|h| h.separator.is_some())
        .map(|h| (msg.span_bytes(h.name), msg.span_bytes(h.value)))
        .filter(|(name, _)| !hop.iter().any(|t| name.eq_ignore_ascii_case(t)));
    Some(assemble("GET", path, authority, headers))
}

/// Whether a recorded request carries a session (`Cookie` or
/// `Authorization` with a value).
fn has_session(raw: &[u8]) -> bool {
    let (cookie, auth) = session_headers(raw);
    cookie || auth
}

/// Whether a recorded request carries a non-empty `Cookie` and a
/// non-empty `Authorization` (the picker names them, L7 review 4).
fn session_headers(raw: &[u8]) -> (bool, bool) {
    let Some(head) = head_of(raw) else {
        return (false, false);
    };
    let msg = HttpMessage::request(Bytes::copy_from_slice(head));
    let has = |want: &[u8]| {
        msg.headers().iter().any(|h| {
            h.separator.is_some()
                && msg.span_bytes(h.name).eq_ignore_ascii_case(want)
                && !msg.span_bytes(h.value).is_empty()
        })
    };
    (has(b"cookie"), has(b"authorization"))
}

/// Whether row `s` may serve as a template for `spot` (same origin, a Proxy
/// or Recast request, its host `Allowed` by `policy`).
fn eligible(spot: &UrlSpot, s: &HistorySummary, policy: &dyn TargetPolicy) -> bool {
    spot.same_origin(s)
        && matches!(s.source, ToolSource::Proxy | ToolSource::Recast)
        && policy.check(&s.host.to_ascii_lowercase()) == Decision::Allowed
        // A row under the pinned address carries the name's session: the
        // name must be in scope too.
        && (!spot.via_pin(s) || policy.check(&spot.host.to_ascii_lowercase()) == Decision::Allowed)
}

/// Whether the recorded request's own `Host` header names `spot`'s origin
/// too (or it has none, as HTTP/1.0): a request whose connection went to
/// this origin but whose `Host` named another site (a spoofed or vhost
/// `Host`, a CONNECT tunnel to one name carrying another's request)
/// carries that other site's session, which must not move here. Two
/// `Host` headers, or one that does not parse, never match. With
/// `required` (a row recorded under the pinned address) a missing `Host`
/// does not match either.
fn host_header_matches(spot: &UrlSpot, raw: &[u8], required: bool) -> bool {
    let Some(head) = head_of(raw) else {
        return false;
    };
    let msg = HttpMessage::request(Bytes::copy_from_slice(head));
    let mut hosts = msg
        .headers()
        .iter()
        .filter(|h| msg.span_bytes(h.name).eq_ignore_ascii_case(b"host"));
    let Some(h) = hosts.next() else {
        return !required;
    };
    if hosts.next().is_some() || h.separator.is_none() {
        return false;
    }
    let Ok(value) = std::str::from_utf8(msg.span_bytes(h.value)) else {
        return false;
    };
    let value = value.trim_matches([' ', '\t']);
    let (name, port) = if let Some(v6) = value.strip_prefix('[') {
        let Some((addr, after)) = v6.split_once(']') else {
            return false;
        };
        let port = match after {
            "" => None,
            p => match p.strip_prefix(':') {
                Some(p) => Some(p),
                None => return false,
            },
        };
        match validate::ip(addr) {
            Ok(ip) => (ip.to_string(), port),
            Err(_) => return false,
        }
    } else {
        let (h, p) = match value.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (value, None),
        };
        let name = match validate::ip(h) {
            Ok(ip) if ip.is_ipv4() => ip.to_string(),
            Ok(_) => return false,
            Err(_) => match validate::hostname(h) {
                Ok(n) => n,
                Err(_) => return false,
            },
        };
        (name, p)
    };
    let port = match port {
        None => spot.scheme.default_port(),
        Some(p) => match p.parse::<u16>() {
            Ok(p) => p,
            Err(_) => return false,
        },
    };
    port == spot.port && name.eq_ignore_ascii_case(&spot.host)
}

/// [`eligible`], and the request has a complete head whose `Host` agrees
/// ([`host_header_matches`]).
fn usable(spot: &UrlSpot, s: &HistorySummary, raw: &[u8], policy: &dyn TargetPolicy) -> bool {
    eligible(spot, s, policy) && host_header_matches(spot, raw, spot.via_pin(s))
}

/// The candidates among `rows` (eligible, with a complete head), newest
/// first, at most [`MAX_CANDIDATES`].
pub fn candidates(
    spot: &UrlSpot,
    rows: &[(HistorySummary, Bytes)],
    policy: &dyn TargetPolicy,
) -> Vec<TemplateCandidate> {
    let mut out: Vec<TemplateCandidate> = rows
        .iter()
        .filter(|(s, raw)| usable(spot, s, raw, policy))
        .map(|(s, raw)| TemplateCandidate {
            id: s.id,
            tool: s.source.clone(),
            method: s.method.clone(),
            path: s.url.clone(),
            status: s.status,
            started: s.started,
            session: has_session(raw),
            cookie: session_headers(raw).0,
            authorization: session_headers(raw).1,
        })
        .collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.id));
    out.dedup_by_key(|c| c.id);
    out.truncate(MAX_CANDIDATES);
    out
}

/// The row precedence 2 picks among `rows`: eligible with a complete head;
/// carrying a session and answered 2xx beats a session alone, which beats
/// 2xx alone; ties go to the newest.
pub fn best_candidate<'a>(
    spot: &UrlSpot,
    rows: &'a [(HistorySummary, Bytes)],
    policy: &dyn TargetPolicy,
) -> Option<&'a (HistorySummary, Bytes)> {
    rows.iter()
        .filter(|(s, raw)| usable(spot, s, raw, policy))
        .max_by_key(|(s, raw)| {
            let ok = s.status.is_some_and(|c| (200..300).contains(&c));
            (u8::from(has_session(raw)) * 2 + u8::from(ok), s.id)
        })
}

/// The session template for a tool run on `spot`'s origin (L11, ffuf with
/// your session): [`best_candidate`] when it carries a `Cookie` or
/// `Authorization` (a template without one has nothing to add), else
/// `None`.
pub fn session_candidate<'a>(
    spot: &UrlSpot,
    rows: &'a [(HistorySummary, Bytes)],
    policy: &dyn TargetPolicy,
) -> Option<&'a (HistorySummary, Bytes)> {
    best_candidate(spot, rows, policy).filter(|(_, raw)| has_session(raw))
}

/// The session request for `path` (with ffuf's `FUZZ`, L11) built from
/// history row `id` among `rows`, checked exactly as an explicit pick
/// ([`build`] with [`TemplatePick::History`]: same origin, Proxy or
/// Recast, in scope now, `Host` agreeing); the head bytes, `GET path
/// HTTP/1.1` with `Host` the spot's authority, and the notable headers.
pub fn session_request(
    spot: &UrlSpot,
    id: HistoryId,
    path: &str,
    rows: &[(HistorySummary, Bytes)],
    policy: &dyn TargetPolicy,
) -> Result<(Vec<u8>, Vec<String>), TemplateError> {
    build(spot, TemplatePick::History(id), rows, None, policy)?;
    let (_, raw) = rows
        .iter()
        .find(|(s, _)| s.id == id)
        .ok_or(TemplateError::Gone(id))?;
    if !has_session(raw) {
        return Err(TemplateError::Unusable(id));
    }
    let (msg, carried) =
        template_request(path, &spot.authority(), raw).ok_or(TemplateError::Unusable(id))?;
    Ok((msg.raw().to_vec(), carried))
}

/// The ffuf run's own request: its `-X` method and `-H` / `-b` headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FfufRequest {
    /// The job.
    pub job: JobId,
    /// `-X`, if not `GET`.
    pub method: Option<String>,
    /// `-H name: value` and `-b cookies` (as `Cookie`), in order.
    pub headers: Vec<(String, Vec<u8>)>,
}

/// Reads an ffuf command line (`argv[0]` first, as the job recorded it).
/// Headers, cookies or a method that hold a wordlist keyword (`FUZZ`, or a
/// `-w path:KW` one) are skipped: they were different on every request.
/// So are values the job store masked (`«redacted»`, `«cred:…»`): the
/// recorded argv never holds the secret itself.
/// `None` when nothing is left to carry.
pub fn ffuf_request(job: JobId, argv: &[String]) -> Option<FfufRequest> {
    // Only ffuf's own flags mean this (`-b` is something else elsewhere).
    let program = argv.first()?;
    let base = program.rsplit(['/', '\\']).next().unwrap_or(program);
    if !base.to_ascii_lowercase().contains("ffuf") {
        return None;
    }
    let mut pairs: Vec<(&str, &str)> = Vec::new();
    let mut it = argv.iter().skip(1);
    while let Some(arg) = it.next() {
        let Some(flag) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')) else {
            continue;
        };
        let (flag, inline) = match flag.split_once('=') {
            Some((f, v)) => (f, Some(v)),
            None => (flag, None),
        };
        if !matches!(flag, "H" | "X" | "b" | "w") {
            continue;
        }
        let value = match inline {
            Some(v) => v,
            None => match it.next() {
                Some(v) => v.as_str(),
                None => break,
            },
        };
        pairs.push((flag, value));
    }
    let mut keywords = vec![FUZZ_KEYWORD.to_owned()];
    for (flag, value) in &pairs {
        if *flag == "w" {
            if let Some((_, kw)) = value.rsplit_once(':') {
                if !kw.is_empty() && !kw.contains('/') {
                    keywords.push(kw.to_owned());
                }
            }
        }
    }
    let fuzzed = |s: &str| keywords.iter().any(|k| s.contains(k.as_str()));
    // The job store keeps the command with its secrets masked
    // (`Authorization: «redacted»`, `«cred:admin»`): such a value is not
    // the one ffuf sent, so it is never carried.
    let masked = |s: &str| s.contains(crate::redact::REDACTED) || s.contains("«cred:");
    let mut method = None;
    let mut headers = Vec::new();
    for (flag, value) in pairs {
        if fuzzed(value) || masked(value) {
            continue;
        }
        match flag {
            "X" => {
                let m = value.trim();
                if !m.is_empty() && m.len() <= MAX_METHOD && m.bytes().all(is_tchar) {
                    method = (!m.eq_ignore_ascii_case("GET")).then(|| m.to_owned());
                }
            }
            "H" => {
                if let Some((name, v)) = value.split_once(':') {
                    let name = name.trim();
                    let v = v.trim();
                    if !dropped(name.as_bytes()) && writable(name.as_bytes(), v.as_bytes()) {
                        headers.push((name.to_owned(), v.as_bytes().to_vec()));
                    }
                }
            }
            "b" => {
                let v = value.trim();
                if !v.is_empty() && writable(b"Cookie", v.as_bytes()) {
                    headers.push(("Cookie".to_owned(), v.as_bytes().to_vec()));
                }
            }
            _ => {}
        }
    }
    if method.is_none() && headers.is_empty() {
        return None;
    }
    headers.truncate(MAX_HEADERS);
    Some(FfufRequest {
        job,
        method,
        headers,
    })
}

/// The request for `spot` from the ffuf run's own request.
pub fn ffuf_template(spot: &UrlSpot, f: &FfufRequest) -> (HttpMessage, Vec<String>) {
    assemble(
        f.method.as_deref().unwrap_or("GET"),
        &spot.path,
        &spot.authority(),
        f.headers.iter().map(|(n, v)| (n.as_bytes(), v.as_slice())),
    )
}

/// A bare `GET` result.
fn plain(spot: &UrlSpot, why: PlainWhy, candidates: Vec<TemplateCandidate>) -> Templated {
    Templated {
        request: plain_get(spot),
        target: spot.target.clone(),
        source: TemplateSource::Plain(why),
        candidates,
    }
}

/// The request of `method` for `spot` with the values of `sketch`, from an
/// API description (OPENAPI, [`crate::apispec`]).
pub fn described(spot: &UrlSpot, method: &str, sketch: &crate::apispec::Sketch) -> Templated {
    let built = crate::apispec::build(method, spot, sketch);
    let placeholder = crate::apispec::has_placeholder(built.request.as_bytes());
    Templated {
        request: built.request,
        target: spot.target.clone(),
        source: TemplateSource::Description {
            points: built.points,
            placeholder,
        },
        candidates: Vec::new(),
    }
}

/// A result from history row `s` (whose head is complete).
fn from_row(
    spot: &UrlSpot,
    s: &HistorySummary,
    raw: &[u8],
    picked: bool,
    candidates: Vec<TemplateCandidate>,
) -> Option<Templated> {
    let (request, carried) = template_request(&spot.path, &spot.authority(), raw)?;
    Some(Templated {
        request,
        target: spot.target.clone(),
        source: TemplateSource::History {
            id: s.id,
            tool: s.source.clone(),
            method: s.method.clone(),
            path: s.url.clone(),
            started: s.started,
            status: s.status,
            carried,
            picked,
        },
        candidates,
    })
}

/// Builds the request for `spot` (see the module docs). `rows` are history
/// rows with their request heads (any order; [`load_rows`] reads them);
/// `ffuf` is the originating run's request, if known.
pub fn build(
    spot: &UrlSpot,
    pick: TemplatePick,
    rows: &[(HistorySummary, Bytes)],
    ffuf: Option<&FfufRequest>,
    policy: &dyn TargetPolicy,
) -> Result<Templated, TemplateError> {
    let offered = candidates(spot, rows, policy);
    match pick {
        TemplatePick::Plain => Ok(plain(spot, PlainWhy::Chosen, offered)),
        TemplatePick::Auto(TemplateMode::Plain) => Ok(plain(spot, PlainWhy::Setting, offered)),
        TemplatePick::History(id) => {
            let Some((s, raw)) = rows.iter().find(|(s, _)| s.id == id) else {
                return Err(TemplateError::Gone(id));
            };
            if !spot.same_origin(s) || !matches!(s.source, ToolSource::Proxy | ToolSource::Recast) {
                return Err(TemplateError::OtherOrigin(id));
            }
            if !eligible(spot, s, policy) {
                return Err(TemplateError::OutOfScope(id));
            }
            if head_of(raw).is_some() && !host_header_matches(spot, raw, spot.via_pin(s)) {
                return Err(TemplateError::OtherOrigin(id));
            }
            from_row(spot, s, raw, true, offered).ok_or(TemplateError::Unusable(id))
        }
        TemplatePick::Auto(TemplateMode::Session) => {
            if let Some(t) = best_candidate(spot, rows, policy)
                .and_then(|(s, raw)| from_row(spot, s, raw, false, offered.clone()))
            {
                return Ok(t);
            }
            if let Some(f) = ffuf {
                let (request, carried) = ffuf_template(spot, f);
                return Ok(Templated {
                    request,
                    target: spot.target.clone(),
                    source: TemplateSource::Ffuf {
                        job: f.job,
                        carried,
                    },
                    candidates: offered,
                });
            }
            let why = if rows.iter().any(|(s, _)| {
                spot.same_origin(s)
                    && matches!(s.source, ToolSource::Proxy | ToolSource::Recast)
                    && !eligible(spot, s, policy)
            }) {
                PlainWhy::OutOfScope
            } else {
                PlainWhy::NoHistory
            };
            Ok(plain(spot, why, offered))
        }
    }
}

/// The history queries for `spot`'s candidates: its origin, Proxy and
/// Recast rows, newest first; a second one for the pinned address
/// ([`UrlSpot::pinned_host`]), whose rows must name the URL's host.
pub fn candidate_queries(spot: &UrlSpot) -> Vec<HistoryQuery> {
    std::iter::once(spot.host.as_str())
        .chain(spot.pinned_host())
        .map(|h| candidate_query_for(spot, h))
        .collect()
}

/// [`candidate_queries`] for one recorded host.
fn candidate_query_for(spot: &UrlSpot, host: &str) -> HistoryQuery {
    HistoryQuery {
        host: Some(host.to_owned()),
        scheme: Some(spot.scheme),
        port: Some(spot.port),
        sources: vec![ToolSource::Proxy, ToolSource::Recast],
        sort: (SortColumn::Id, SortDir::Desc),
        limit: u32::try_from(MAX_CANDIDATES * 2).unwrap_or(u32::MAX),
        ..HistoryQuery::default()
    }
}

/// Reads the rows [`build`] needs for `spot` (and the picked one, wherever
/// it is), with at most [`MAX_HEAD`] bytes of each request.
pub async fn load_rows(
    store: &HistoryStore,
    spot: &UrlSpot,
    pick: TemplatePick,
) -> HistoryResult<Vec<(HistorySummary, Bytes)>> {
    let mut ids: Vec<HistoryId> = Vec::new();
    for q in candidate_queries(spot) {
        ids.extend(store.query(q).await?.iter().map(|s| s.id));
    }
    ids.sort_by_key(|id| std::cmp::Reverse(*id));
    ids.dedup();
    ids.truncate(MAX_CANDIDATES * 2);
    if let TemplatePick::History(id) = pick {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    store.request_heads(ids, MAX_HEAD).await
}

#[cfg(test)]
#[path = "template_tests.rs"]
mod tests;
