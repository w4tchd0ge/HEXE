//! What an Oracle link answers (K10, `docs/ux/signals.md` §12).
//!
//! - [`LinkResponse`] is one response as the user writes it: read from text
//!   ([`LinkResponse::from_text`]) and checked like the server checks it.
//! - [`RuleList`] is what a server keeps for a client: an ordered list of
//!   rules, read and replaced as a whole (`docs/ORACLE.md`, "Custom
//!   responses"). HEXE writes one rule per link. Every other rule and every
//!   field it does not know stays as it was read.
//! - [`LinkRules`] is what a backend implements to offer this. Only
//!   hexe-oracle does so far.
//! - [`ResponseBook`] keeps the project's responses and the server's
//!   together.

use std::fmt;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::payload::NONCE_LEN;
use super::BoxFuture;

mod book;
#[cfg(test)]
mod book_tests;

pub(crate) use book::MAX_LINKS;
pub use book::{
    fingerprint, LinkState, Opened, Phase, ResponseBook, ResponsesSaved, ResponsesView, Row, Stale,
    EARLIER_CLIENT,
};

/// The first hexe-oracle release with editable responses, as shown to the
/// user. Nothing is decided by it: support is what the server says.
pub const SINCE_VERSION: &str = "0.4.3";
/// The feature's name in the server's `features`.
pub const FEATURE: &str = "oracle_responses";

/// Most headers of one response.
pub const MAX_HEADERS: usize = 32;
/// Longest header name.
pub const MAX_HEADER_NAME: usize = 64;
/// Longest header value.
pub const MAX_HEADER_VALUE: usize = 4096;
/// Longest reason phrase.
pub const MAX_REASON: usize = 256;
/// Largest body any server takes; its own limit is usually lower.
pub const MAX_BODY: usize = 1 << 20;
/// `Content-Type` when the user gives none.
const DEFAULT_TYPE: &str = "text/plain";

/// Headers the server computes for every response.
const COMPUTED: &[&str] = &[
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "proxy-connection",
    "te",
    "trailer",
    "upgrade",
];

/// What a link answers. [`Default`] is what one without a custom response
/// answers.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Wire", into = "Wire")]
pub struct LinkResponse {
    /// Status code, 200 to 599.
    pub status: u16,
    /// Reason phrase (`None`: the standard one).
    pub reason: Option<String>,
    /// The `Content-Type`, sent first.
    pub content_type: String,
    /// The other headers, in order.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
}

impl fmt::Debug for LinkResponse {
    /// Sizes only: a value or the body can hold a secret.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkResponse")
            .field("status", &self.status)
            .field("headers", &self.headers.len())
            .field("body", &self.body.len())
            .finish_non_exhaustive()
    }
}

impl Default for LinkResponse {
    fn default() -> Self {
        Self {
            status: 200,
            reason: None,
            content_type: DEFAULT_TYPE.to_owned(),
            headers: vec![
                ("Server".to_owned(), "hexe-oracle".to_owned()),
                ("Cache-Control".to_owned(), "no-store".to_owned()),
            ],
            body: b"hexe-oracle\n".to_vec(),
        }
    }
}

/// The `response` of a rule, as far as HEXE knows it.
#[derive(Serialize, Deserialize)]
struct Wire {
    status: u16,
    #[serde(default)]
    reason: Option<String>,
    content_type: String,
    headers: Vec<WireHeader>,
    body: String,
}

#[derive(Serialize, Deserialize)]
struct WireHeader {
    name: String,
    value: String,
}

impl TryFrom<Wire> for LinkResponse {
    type Error = String;

    fn try_from(w: Wire) -> Result<Self, String> {
        let headers = w.headers.into_iter().map(|h| (h.name, h.value)).collect();
        let response = Self {
            status: w.status,
            reason: w.reason,
            content_type: w.content_type,
            headers,
            body: STANDARD.decode(w.body).map_err(|e| e.to_string())?,
        };
        response.check().map_err(|p| p.text)?;
        Ok(response)
    }
}

impl From<LinkResponse> for Wire {
    fn from(r: LinkResponse) -> Self {
        let header = |(name, value)| WireHeader { name, value };
        Self {
            status: r.status,
            reason: r.reason,
            content_type: r.content_type,
            headers: r.headers.into_iter().map(header).collect(),
            body: STANDARD.encode(r.body),
        }
    }
}

/// A part of a response as it is edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The status line.
    Status,
    /// The headers.
    Headers,
    /// The body.
    Body,
}

/// Why a response cannot be sent as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Where.
    pub part: Part,
    /// What, in words for the user.
    pub text: String,
}

fn problem(part: Part, text: impl Into<String>) -> Problem {
    Problem {
        part,
        text: text.into(),
    }
}

impl LinkResponse {
    /// Reads a response as typed: `302` or `302 Found`, one `Name: value`
    /// per line, and the body's bytes.
    pub fn from_text(status: &str, headers: &[u8], body: &[u8]) -> Result<Self, Problem> {
        let (code, reason) = status
            .trim()
            .split_once([' ', '\t'])
            .unwrap_or((status.trim(), ""));
        let status = code
            .parse()
            .ok()
            .filter(|_| code.len() == 3)
            .ok_or_else(status_problem)?;
        let reason = reason.trim();
        let mut out = Self {
            status,
            reason: (!reason.is_empty() && reason != standard_reason(status))
                .then(|| reason.to_owned()),
            content_type: String::new(),
            headers: Vec::new(),
            body: Vec::new(),
        };
        for (i, line) in headers.split(|b| *b == b'\n').enumerate() {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line.iter().all(|b| matches!(b, b' ' | b'\t')) {
                continue;
            }
            let at = |why: &str| problem(Part::Headers, format!("Line {}: {why}", i + 1));
            let line = std::str::from_utf8(line).map_err(|_| at("not UTF-8 text"))?;
            let (name, value) = line.split_once(':').ok_or_else(|| at("no colon"))?;
            let value = value.trim_matches([' ', '\t']);
            if name.eq_ignore_ascii_case("content-type") {
                if !out.content_type.is_empty() {
                    return Err(at("Content-Type is there twice"));
                }
                if value.is_empty() {
                    return Err(at("Content-Type has no value"));
                }
                check_value(value).map_err(|why| at(&why))?;
                value.clone_into(&mut out.content_type);
                continue;
            }
            check_header(name, value).map_err(|why| at(&why))?;
            out.headers.push((name.to_owned(), value.to_owned()));
        }
        if out.content_type.is_empty() {
            DEFAULT_TYPE.clone_into(&mut out.content_type);
        }
        body.clone_into(&mut out.body);
        out.check()?;
        Ok(out)
    }

    /// The status as it is edited: `302 Found`.
    pub fn status_text(&self) -> String {
        let reason = self
            .reason
            .as_deref()
            .unwrap_or_else(|| standard_reason(self.status));
        format!("{} {reason}", self.status).trim_end().to_owned()
    }

    /// The headers as they are edited, in the order they are sent.
    pub fn header_text(&self) -> String {
        let mut out = format!("Content-Type: {}\n", self.content_type);
        for (name, value) in &self.headers {
            out.push_str(name);
            out.push_str(": ");
            out.push_str(value);
            out.push('\n');
        }
        out
    }

    /// Whether the server sends the body: never with 204, 205 and 304.
    pub fn sends_body(&self) -> bool {
        !matches!(self.status, 204 | 205 | 304)
    }

    /// The checks of `hexe-oracle`, so that a mistake is found before
    /// anything is sent.
    pub fn check(&self) -> Result<(), Problem> {
        if !(200..=599).contains(&self.status) {
            return Err(status_problem());
        }
        if let Some(reason) = &self.reason {
            if reason.len() > MAX_REASON {
                let why = format!("The status text is longer than {MAX_REASON} bytes");
                return Err(problem(Part::Status, why));
            }
            if reason.bytes().any(|b| b.is_ascii_control()) {
                return Err(problem(
                    Part::Status,
                    "The status text has a control character",
                ));
            }
        }
        if self.content_type.trim().is_empty() {
            return Err(problem(Part::Headers, "Content-Type has no value"));
        }
        check_value(&self.content_type)
            .map_err(|why| problem(Part::Headers, format!("Content-Type: {why}")))?;
        if self.headers.len() > MAX_HEADERS {
            let why = format!("More than {MAX_HEADERS} headers besides Content-Type");
            return Err(problem(Part::Headers, why));
        }
        for (name, value) in &self.headers {
            check_header(name, value).map_err(|why| problem(Part::Headers, why))?;
        }
        if self.body.len() > MAX_BODY {
            let (has, most) = sizes(self.body.len(), MAX_BODY);
            let why = format!("The body has {has}, at most {most} is possible");
            return Err(problem(Part::Body, why));
        }
        Ok(())
    }

    /// The rule's `response`, with the fields of `old` HEXE does not know.
    fn over(&self, old: Option<&Value>) -> Value {
        let mut out = match old {
            Some(Value::Object(old)) => old.clone(),
            _ => Map::new(),
        };
        if let Ok(Value::Object(own)) = serde_json::to_value(self) {
            out.extend(own);
        }
        Value::Object(out)
    }
}

fn status_problem() -> Problem {
    problem(Part::Status, "The status is a number from 200 to 599")
}

fn check_value(value: &str) -> Result<(), String> {
    if value.len() > MAX_HEADER_VALUE {
        return Err(format!("the value is longer than {MAX_HEADER_VALUE} bytes"));
    }
    if value.bytes().any(|b| b.is_ascii_control()) {
        return Err("the value has a control character".to_owned());
    }
    Ok(())
}

fn check_header(name: &str, value: &str) -> Result<(), String> {
    let is = |other: &str| name.eq_ignore_ascii_case(other);
    // RFC 9110 §5.6.2: a token.
    let token = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
    if name.is_empty() || !name.bytes().all(token) {
        return Err("not a header name before the colon".to_owned());
    }
    if name.len() > MAX_HEADER_NAME {
        return Err(format!("the name is longer than {MAX_HEADER_NAME} bytes"));
    }
    if COMPUTED.iter().any(|c| is(c)) {
        return Err(format!("the server sets {name} itself"));
    }
    if is("content-type") {
        return Err("Content-Type is there twice".to_owned());
    }
    if is("clear-site-data") {
        return Err(format!("{name} reaches beyond this link"));
    }
    let domain = |attribute: &str| {
        let name = attribute.split('=').next().unwrap_or_default();
        name.trim().eq_ignore_ascii_case("domain")
    };
    if (is("set-cookie") || is("set-cookie2")) && value.split(';').skip(1).any(domain) {
        return Err("a cookie with Domain reaches beyond this link".to_owned());
    }
    check_value(value)
}

/// `have` and `most` in readable sizes; in bytes when they read the same.
fn sizes(have: usize, most: usize) -> (String, String) {
    let text = |n: usize| {
        // Shown with one decimal.
        #[allow(clippy::cast_precision_loss)]
        let n_f = n as f64;
        match n {
            0..=1023 => format!("{n} B"),
            1024..=1_048_575 => format!("{:.1} KiB", n_f / 1024.0),
            _ => format!("{:.1} MiB", n_f / 1_048_576.0),
        }
    };
    let out = (text(have), text(most));
    if out.0 == out.1 {
        return (format!("{have} B"), format!("{most} B"));
    }
    out
}

/// The standard reason phrase the server sends for `status`, empty when
/// there is none.
pub fn standard_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        207 => "Multi-Status",
        208 => "Already Reported",
        226 => "IM Used",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        305 => "Use Proxy",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        417 => "Expectation Failed",
        418 => "I'm a teapot",
        421 => "Misdirected Request",
        422 => "Unprocessable Entity",
        423 => "Locked",
        424 => "Failed Dependency",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        506 => "Variant Also Negotiates",
        507 => "Insufficient Storage",
        508 => "Loop Detected",
        510 => "Not Extended",
        511 => "Network Authentication Required",
        _ => "",
    }
}

/// Whether a client's links can have responses of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    /// Yes.
    Yes,
    /// This kind of server has no such feature.
    Missing,
    /// The server's operator switched it off.
    SwitchedOff,
    /// Off, because the server has no access token.
    NoAccessToken,
}

impl Support {
    /// Why not, in words for the user; `None` for yes.
    pub fn problem(self) -> Option<String> {
        match self {
            Self::Yes => None,
            Self::Missing => Some(format!(
                "This Oracle server has no editable responses · hexe-oracle has them from version {SINCE_VERSION}"
            )),
            Self::SwitchedOff => Some("Switched off on the Oracle server".to_owned()),
            Self::NoAccessToken => Some("Off: the Oracle server has no access token".to_owned()),
        }
    }
}

/// Why a server refused a list. Sending it again changes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// It wants an access token and HEXE has none.
    NoToken,
    /// It refused HEXE's access token.
    WrongToken,
    /// Custom responses were switched off.
    SwitchedOff,
    /// More links than it keeps per client.
    Links(usize),
    /// A body over its limit (bytes).
    Body(usize),
    /// All responses of the client together are over its limit (bytes).
    List(usize),
    /// Its limit for all clients is reached.
    Full,
    /// Anything else: the server's text, one line, untrusted.
    Other(String),
}

impl Refusal {
    /// The reason in words for the user, for a link that has `response`.
    fn words(&self, response: Option<&LinkResponse>) -> String {
        match self {
            Self::NoToken => "The server wants an access token · Settings › Oracle".to_owned(),
            Self::WrongToken => {
                "The server refused the access token · Settings › Oracle".to_owned()
            }
            Self::SwitchedOff => "Switched off on the Oracle server".to_owned(),
            Self::Links(most) => format!("The server keeps {most} edited links per project"),
            Self::Body(most) => {
                let (has, most) = sizes(response.map_or(0, |r| r.body.len()), *most);
                format!("The body has {has}, the server takes {most}")
            }
            Self::List(most) => {
                let most = sizes(0, *most).1;
                format!("The server takes {most} for all links of a project")
            }
            Self::Full => "The server has no room for more responses".to_owned(),
            Self::Other(text) => format!("The server says: {text}"),
        }
    }
}

/// Why a call of [`LinkRules`] failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RulesError {
    /// It can work later: no connection, rate limited, a server error. In
    /// words for the user.
    Passing(String),
    /// The list was changed since it was read.
    Changed,
    /// The server refused it.
    Refused(Refusal),
}

/// The responses of one client's links on its server.
pub trait LinkRules: Send + Sync {
    /// Names the server's present memory of this client: it changes when
    /// the server was restarted or had forgotten the client. What was read
    /// before then no longer counts.
    fn run(&self) -> String;

    /// Whether the server offers this, read from what it says it can do.
    fn support(&self) -> BoxFuture<'_, Result<Support, RulesError>>;

    /// The client's rules.
    fn read(&self) -> BoxFuture<'_, Result<RuleList, RulesError>>;

    /// Replaces them, when they are still at `version`. Returns the list as
    /// the server has it now.
    fn replace<'a>(
        &'a self,
        version: u64,
        rules: &'a [Value],
    ) -> BoxFuture<'a, Result<RuleList, RulesError>>;
}

/// A client's rules as its server has them, first match first.
#[derive(Clone, PartialEq, Default)]
pub struct RuleList {
    /// Counts the changes (0: never had a list).
    pub version: u64,
    /// The rules, each as it was read.
    pub rules: Vec<Value>,
}

impl fmt::Debug for RuleList {
    /// Counts only: a rule can hold a secret.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuleList")
            .field("version", &self.version)
            .field("rules", &self.rules.len())
            .finish()
    }
}

/// How a rule relates to one link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    /// It is about this link and nothing else.
    Own,
    /// It is about this link, under a further condition.
    Narrower,
    /// It is about more links than this one.
    Broader,
    /// It never matches this link.
    Not,
}

impl RuleList {
    /// Reads the server's document.
    pub fn parse(document: &[u8]) -> Option<Self> {
        #[derive(Deserialize)]
        struct Document {
            version: u64,
            rules: Vec<Value>,
        }
        let Document { version, rules } = serde_json::from_slice(document).ok()?;
        Some(Self { version, rules })
    }

    /// The links (13 characters each) with a rule of their own.
    fn links(&self) -> impl Iterator<Item = &str> {
        self.rules.iter().filter_map(own_link)
    }

    /// What `link` answers by its own rule: `None` without one, `Err` when
    /// HEXE cannot read it.
    pub(crate) fn get(&self, link: &str) -> Result<Option<LinkResponse>, ()> {
        let Some(rule) = self.rules.iter().find(|r| own_link(r) == Some(link)) else {
            return Ok(None);
        };
        rule.get("response")
            .and_then(|r| LinkResponse::deserialize(r).ok())
            .map_or(Err(()), |r| Ok(Some(r)))
    }

    /// Whether another rule matches `link` as well.
    fn also_matched(&self, link: &str) -> bool {
        self.rules
            .iter()
            .any(|r| matches!(fit(r, link), Fit::Narrower | Fit::Broader))
    }

    /// The rules with `link` answering `response` (`None`: no rule of its
    /// own). The rule goes before the first broader one.
    fn with(mut self, link: &str, response: Option<&LinkResponse>) -> Self {
        let at = self.rules.iter().position(|r| own_link(r) == Some(link));
        let old = at.and_then(|i| self.rules.get(i)).cloned();
        let broader = |rules: &[Value]| rules.iter().position(|r| fit(r, link) == Fit::Broader);
        let stays = at.filter(|i| broader(&self.rules).is_none_or(|b| *i < b));
        if let (Some(i), Some(response)) = (stays, response) {
            if let Some(rule) = self.rules.get_mut(i) {
                rule["response"] = response.over(rule.get("response"));
            }
            return self;
        }
        self.rules.retain(|r| own_link(r) != Some(link));
        if let Some(response) = response {
            let rule = match old {
                Some(mut rule) => {
                    rule["response"] = response.over(rule.get("response"));
                    rule
                }
                None => json!({
                    "id": self.free_id(link),
                    "match": {
                        "payload_id": link, "custom": null, "host": null, "method": null, "path": null,
                    },
                    "response": response.over(None),
                }),
            };
            let at = broader(&self.rules).unwrap_or(self.rules.len());
            self.rules.insert(at, rule);
        }
        self
    }

    /// `link`, or `link-2` and so on when another rule has that id.
    fn free_id(&self, link: &str) -> String {
        let used = |id: &str| {
            self.rules
                .iter()
                .any(|r| r.get("id").and_then(Value::as_str) == Some(id))
        };
        // One more try than there are rules always finds one.
        (2..self.rules.len() + 3)
            .map(|n| format!("{link}-{n}"))
            .fold(
                link.to_owned(),
                |id, next| if used(&id) { next } else { id },
            )
    }
}

/// The link a rule is about when it is about that one alone.
fn own_link(rule: &Value) -> Option<&str> {
    let matcher = rule.get("match")?.as_object()?;
    let id = matcher.get("payload_id")?.as_str()?;
    let one = id.len() == NONCE_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    let alone = matcher
        .iter()
        .all(|(k, v)| k == "payload_id" || v.is_null());
    (one && alone).then_some(id)
}

fn fit(rule: &Value, link: &str) -> Fit {
    if own_link(rule) == Some(link) {
        return Fit::Own;
    }
    let Some(matcher) = rule.get("match").and_then(Value::as_object) else {
        return Fit::Not;
    };
    match matcher.get("payload_id") {
        None | Some(Value::Null) => Fit::Broader,
        Some(Value::String(id)) if id == link => Fit::Narrower,
        Some(Value::String(id)) if glob(id.as_bytes(), link.as_bytes()) => Fit::Broader,
        Some(_) => Fit::Not,
    }
}

/// Whether `pattern` (`*`: any run, `?`: one byte) matches the whole `text`.
fn glob(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    // Where the last `*` stands and how far it has eaten.
    let mut star: Option<(usize, usize)> = None;
    while let Some(&b) = text.get(t) {
        match pattern.get(p) {
            Some(b'*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(&c) if c == b'?' || c == b => {
                p += 1;
                t += 1;
            }
            _ => match star {
                Some((at, eaten)) => {
                    star = Some((at, eaten + 1));
                    p = at + 1;
                    t = eaten + 1;
                }
                None => return false,
            },
        }
    }
    pattern
        .get(p..)
        .is_none_or(|rest| rest.iter().all(|b| *b == b'*'))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const LINK: &str = "abcdefghijklm";
    const OTHER: &str = "bbbbbbbbbbbbb";

    fn text(status: &str, headers: &str, body: &str) -> Result<LinkResponse, Problem> {
        LinkResponse::from_text(status, headers.as_bytes(), body.as_bytes())
    }

    fn why(status: &str, headers: &str) -> (Part, String) {
        let p = text(status, headers, "").unwrap_err();
        (p.part, p.text)
    }

    fn ids(list: &RuleList) -> Vec<&str> {
        list.rules
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn a_response_is_read_as_typed() {
        let r = text(
            "302 Found",
            "Location: https://example.org/a:b\r\n\r\nX-Empty:\ncontent-type:  text/html \n",
            "moved\r\n",
        )
        .unwrap();
        assert_eq!((r.status, r.reason.as_deref()), (302, None));
        assert_eq!(r.content_type, "text/html");
        let header = |n: &str, v: &str| (n.to_owned(), v.to_owned());
        assert_eq!(
            r.headers,
            [
                header("Location", "https://example.org/a:b"),
                header("X-Empty", "")
            ]
        );
        assert_eq!(r.body, b"moved\r\n");
        assert_eq!(r.status_text(), "302 Found");
        assert_eq!(
            r.header_text(),
            "Content-Type: text/html\nLocation: https://example.org/a:b\nX-Empty: \n"
        );

        let r = text(" 299 ", "", "").unwrap();
        assert_eq!(
            (r.status_text().as_str(), r.content_type.as_str()),
            ("299", "text/plain")
        );
        let r = text("200  Fine by me", "", "").unwrap();
        assert_eq!(r.status_text(), "200 Fine by me");
        assert!(!text("204", "", "x").unwrap().sends_body());
    }

    #[test]
    fn mistakes_are_named_with_their_place() {
        for status in ["", "x", "99", "199", "600", "2000", "+200", "-20", "20O"] {
            assert_eq!(why(status, "").0, Part::Status, "{status:?}");
        }
        assert_eq!(why("200 a\u{7f}", "").0, Part::Status);
        for (headers, want) in [
            ("X: 1\n\nnope", "Line 3: no colon"),
            ("X Y: 1", "Line 1: not a header name before the colon"),
            (": 1", "Line 1: not a header name before the colon"),
            (" X: 1", "Line 1: not a header name before the colon"),
            ("X: a\rb", "Line 1: the value has a control character"),
            (
                "Content-Length: 5",
                "Line 1: the server sets Content-Length itself",
            ),
            (
                "TRANSFER-ENCODING: x",
                "Line 1: the server sets TRANSFER-ENCODING itself",
            ),
            (
                "Connection: close",
                "Line 1: the server sets Connection itself",
            ),
            (
                "Clear-Site-Data: *",
                "Line 1: Clear-Site-Data reaches beyond this link",
            ),
            (
                "Set-Cookie: a=b; path=/; DOMAIN =x",
                "Line 1: a cookie with Domain reaches beyond this link",
            ),
            (
                "Content-Type: a\ncontent-type: b",
                "Line 2: Content-Type is there twice",
            ),
            ("Content-Type:", "Line 1: Content-Type has no value"),
        ] {
            assert_eq!(
                why("200", headers),
                (Part::Headers, want.to_owned()),
                "{headers:?}"
            );
        }
        let many = "X: 1\n".repeat(MAX_HEADERS + 1);
        assert_eq!(
            why("200", &many).1,
            "More than 32 headers besides Content-Type"
        );
        assert_eq!(
            LinkResponse::from_text("200", b"X: \xff", b"")
                .unwrap_err()
                .text,
            "Line 1: not UTF-8 text"
        );
        let big = vec![0; MAX_BODY + 1];
        let p = LinkResponse::from_text("200", b"", &big).unwrap_err();
        assert_eq!(
            (p.part, p.text.as_str()),
            (
                Part::Body,
                "The body has 1048577 B, at most 1048576 B is possible"
            )
        );
    }

    #[test]
    fn a_response_never_prints_its_content() {
        let r = text("200", "X-Token: secret-value", "secret-body").unwrap();
        assert!(!format!("{r:?}").contains("secret"));
        let list = RuleList::default().with(LINK, Some(&r));
        assert!(!format!("{list:?}").contains("secret"));
    }

    #[test]
    fn a_links_rule_is_written_in_the_servers_shape() {
        let r = text("302", "Location: https://example.org/landing", "moved\n").unwrap();
        let list = RuleList::default().with(LINK, Some(&r));
        assert_eq!(
            list.rules,
            [json!({
                "id": LINK,
                "match": {"payload_id": LINK, "custom": null, "host": null, "method": null, "path": null},
                "response": {
                    "status": 302, "reason": null, "content_type": "text/plain",
                    "headers": [{"name": "Location", "value": "https://example.org/landing"}],
                    "body": "bW92ZWQK",
                },
            })]
        );
        assert_eq!(list.get(LINK), Ok(Some(r)));
        assert_eq!(list.get(OTHER), Ok(None));
        assert_eq!(list.links().collect::<Vec<_>>(), [LINK]);
        assert!(list.with(LINK, None).rules.is_empty());
    }

    // Someone else's rules, and what a newer server puts into HEXE's own.
    #[test]
    fn other_rules_and_unknown_fields_stay_as_they_were() {
        let document = json!({
            "client": "c", "version": 7, "updated_by": "u",
            "rules": [
                {"id": "post", "match": {"payload_id": LINK, "method": "POST"}, "response": {"x": 1}},
                {"id": "own", "note": "n", "match": {"payload_id": LINK, "host": null}, "response": {
                    "status": 200, "content_type": "a/b", "headers": [], "body": "",
                    "template": true, "delay_ms": 5}},
                {"id": LINK, "match": {"payload_id": OTHER}, "response": {}},
                {"id": "all", "match": {}, "response": {"y": 2}},
            ],
        });
        let list = RuleList::parse(document.to_string().as_bytes()).unwrap();
        assert_eq!(list.version, 7);
        assert!(list.also_matched(LINK) && list.also_matched(OTHER));
        let r = text("404", "", "gone").unwrap();
        let new = list.clone().with(LINK, Some(&r));
        assert_eq!(ids(&new), ["post", "own", LINK, "all"]);
        for i in [0, 2, 3] {
            assert_eq!(new.rules[i], list.rules[i]);
        }
        let own = &new.rules[1];
        assert_eq!(own["note"], "n");
        assert_eq!(own["response"]["status"], 404);
        assert_eq!(own["response"]["template"], true);
        assert_eq!(own["response"]["delay_ms"], 5);
        assert_eq!(ids(&new.with(LINK, None)), ["post", LINK, "all"]);

        // A rule HEXE cannot read is neither taken nor guessed at.
        assert_eq!(list.get(OTHER), Err(()));
        // The id of the link is taken by another rule.
        let third = "ccccccccccccc";
        let taken = json!([
            {"id": third, "match": {"payload_id": OTHER}, "response": {}},
            {"id": format!("{third}-2"), "match": {"payload_id": OTHER}, "response": {}},
        ]);
        let list = RuleList {
            version: 1,
            rules: taken.as_array().unwrap().clone(),
        };
        let new = list.with(third, Some(&r));
        assert_eq!(new.rules[2]["id"], format!("{third}-3"));
    }

    #[test]
    fn a_links_rule_stands_before_the_broader_ones() {
        let r = LinkResponse::default();
        let rule = |id: &str, payload: Value| json!({"id": id, "match": {"payload_id": payload, "path": null}, "response": {}});
        let list = |rules: Vec<Value>| RuleList { version: 1, rules };
        let all = rule("all", json!("*"));
        let some = rule("some", json!("abc*"));
        let other = rule("other", json!(OTHER));
        let new = list(vec![other.clone(), some.clone(), all.clone()]).with(LINK, Some(&r));
        assert_eq!(ids(&new), ["other", LINK, "some", "all"]);
        // Its own rule behind a broader one never answered: it moves.
        let behind = list(vec![all, rule("own", json!(LINK)), other]);
        assert_eq!(ids(&behind.with(LINK, Some(&r))), ["own", "all", "other"]);
        let last = list(vec![rule("other", json!(OTHER))]).with(LINK, Some(&r));
        assert_eq!(ids(&last), ["other", LINK]);
        assert!(!last.also_matched(LINK));
    }

    #[test]
    fn globs() {
        for (pattern, matches) in [
            ("*", true),
            ("**", true),
            ("abcdefghijklm", true),
            ("abc*", true),
            ("*klm", true),
            ("*def*", true),
            ("a?c*", true),
            ("?????????????", true),
            ("a*c*m", true),
            ("abcdefghijklm*", true),
            ("", false),
            ("abc", false),
            ("????????????", false),
            ("*x*", false),
            ("b*", false),
            ("*l", false),
        ] {
            assert_eq!(
                glob(pattern.as_bytes(), LINK.as_bytes()),
                matches,
                "{pattern}"
            );
        }
        assert!(glob(b"", b"") && glob(b"*", b"") && !glob(b"?", b""));
    }

    #[test]
    fn refusals_name_the_number() {
        let r = LinkResponse {
            body: vec![0; 92_160],
            ..LinkResponse::default()
        };
        assert_eq!(
            Refusal::Body(65_536).words(Some(&r)),
            "The body has 90.0 KiB, the server takes 64.0 KiB"
        );
        assert_eq!(
            Refusal::Links(64).words(None),
            "The server keeps 64 edited links per project"
        );
    }

    proptest! {
        #[test]
        fn typed_text_never_panics(
            status in ".{0,12}",
            headers in proptest::collection::vec(any::<u8>(), 0..200),
        ) {
            let _ = LinkResponse::from_text(&status, &headers, b"");
        }

        /// What is accepted reads back the same, from its text and from JSON.
        #[test]
        fn an_accepted_response_reads_back(
            status in "[2-5][0-9]{2}( [ -~]{0,10})?",
            headers in "(([A-Za-z-]{1,12}|Content-Type|Set-Cookie): ?[ -~é]{0,20}\r?\n){0,4}",
            body in proptest::collection::vec(any::<u8>(), 0..60),
        ) {
            let Ok(r) = LinkResponse::from_text(&status, headers.as_bytes(), &body) else {
                return Ok(());
            };
            let again = LinkResponse::from_text(&r.status_text(), r.header_text().as_bytes(), &r.body);
            prop_assert_eq!(again, Ok(r.clone()));
            let json = serde_json::to_string(&r).unwrap();
            prop_assert_eq!(serde_json::from_str::<LinkResponse>(&json).unwrap(), r);
        }

        #[test]
        fn documents_and_rules_never_panic(
            bytes in proptest::collection::vec(any::<u8>(), 0..200),
            id in proptest::option::of("[a-z*?]{0,14}"),
            matcher in any::<bool>(),
        ) {
            let _ = RuleList::parse(&bytes);
            let rule = if matcher {
                json!({"id": 5, "match": {"payload_id": id}})
            } else {
                json!([id])
            };
            let list = RuleList { version: 1, rules: vec![rule.clone(), Value::Null] };
            let _ = (list.get(LINK), list.also_matched(LINK));
            let new = list.with(LINK, Some(&LinkResponse::default()));
            prop_assert_eq!(new.get(LINK), Ok(Some(LinkResponse::default())));
            // What was there is still there, once each.
            if fit(&rule, LINK) != Fit::Own {
                prop_assert_eq!(new.rules.iter().filter(|r| **r == rule).count(), 1);
            }
        }
    }
}
