//! Custom responses: what a client's payload links answer (K10,
//! `docs/ORACLE.md` "Custom responses").
//!
//! A client has one ordered list of [`Rule`]s, read and replaced as a whole.
//! Its version goes up by one with every change and a writer names the one
//! it read, so two editors cannot overwrite each other unseen. Document,
//! rule and response have the shape Coven's Oracle API uses. This server
//! matches on one payload per rule and refuses what it does not do yet
//! (other matchers, patterns, placeholders) instead of ignoring it.
//!
//! Lists live in memory and, with a `state_dir`, in
//! `<state_dir>/responses/<correlation id>.json` (0600). They end with the
//! client's registration. Each is stored with a hash of the access token it
//! was saved with: one without the current token counts as not there.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::correlate::{self, CORRELATION_LEN, ID_LEN};
use crate::store::{b64, write_private};

/// The feature's name in the `features` list of `health`.
pub const FEATURE: &str = "oracle_responses";
/// Most headers of one response.
pub const MAX_HEADERS: usize = 32;
/// Longest header name.
pub const MAX_HEADER_NAME: usize = 64;
/// Longest header value, `content_type` included.
pub const MAX_HEADER_VALUE: usize = 4096;
/// Longest reason phrase.
pub const MAX_REASON: usize = 256;
/// Largest body the format allows; the configured limit is at most this.
pub const MAX_BODY: usize = 1 << 20;
/// Longest rule id.
const MAX_RULE_ID: usize = 32;

/// Headers the server refuses to send for a client, and why.
const REFUSED: &[(&str, &str)] = &[
    ("content-length", COMPUTED),
    ("transfer-encoding", COMPUTED),
    ("connection", COMPUTED),
    ("keep-alive", COMPUTED),
    ("proxy-connection", COMPUTED),
    ("te", COMPUTED),
    ("trailer", COMPUTED),
    ("upgrade", COMPUTED),
    ("content-type", "belongs in content_type"),
    ("clear-site-data", "reaches beyond the payload's host"),
];
const COMPUTED: &str = "is set by the server";

/// Limits of the stored lists (`[responses]` in the config).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Rules per client.
    pub per_client: usize,
    /// Rules in all.
    pub total: usize,
    /// Bytes of one body.
    pub body_bytes: usize,
    /// Bytes of one client's list, as JSON.
    pub client_bytes: usize,
    /// Bytes of all lists, as JSON.
    pub total_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            per_client: 64,
            total: 10_000,
            body_bytes: 64 << 10,
            client_bytes: 4 << 20,
            total_bytes: 64 << 20,
        }
    }
}

/// One rule: which requests it matches and what they get.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// Its name, unique in the list.
    pub id: String,
    /// What it matches.
    #[serde(rename = "match")]
    pub matcher: Matcher,
    /// What it answers.
    pub response: Response,
}

/// What a rule matches. The fields this server cannot match on are part of
/// the format and have to be empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Matcher {
    /// The 13 characters after the correlation id in the payload.
    pub payload_id: Option<String>,
    /// The payload's custom text.
    pub custom: Option<String>,
    /// The request's host.
    pub host: Option<String>,
    /// The request's method.
    pub method: Option<String>,
    /// The request's path and query.
    pub path: Option<String>,
}

/// A response as the client wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Response {
    /// Status code, 200 to 599.
    pub status: u16,
    /// Reason phrase (`None`: the standard one).
    #[serde(default)]
    pub reason: Option<String>,
    /// The `Content-Type` header.
    pub content_type: String,
    /// The other headers, in order.
    pub headers: Vec<Header>,
    /// The body.
    #[serde(with = "b64")]
    pub body: Vec<u8>,
    /// Placeholders in the body (not supported: refused).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub template: bool,
}

/// One header line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Header {
    /// Name.
    pub name: String,
    /// Value.
    pub value: String,
}

/// Why a new list was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// Not JSON.
    Malformed,
    /// The document or a rule breaks the format.
    Invalid {
        /// Which rule (`None`: the document).
        rule: Option<usize>,
        /// Which field.
        field: String,
        /// What is wrong with it.
        reason: String,
    },
    /// Over a limit.
    Limit {
        /// The limit's key in `[responses]`.
        limit: &'static str,
        /// Its value.
        cap: usize,
        /// The rule that is over it, when it is one.
        rule: Option<usize>,
    },
    /// The list is at another version than the writer read.
    Conflict {
        /// The version it is at.
        current: u64,
    },
    /// The state directory did not take it.
    Storage,
}

/// A field of a rule and what is wrong with it.
struct Bad(String, String);

fn bad(field: impl Into<String>, reason: impl Into<String>) -> Bad {
    Bad(field.into(), reason.into())
}

impl Response {
    /// The bytes sent for a request with `method`. `HEAD` gets the head
    /// alone; 204, 205 and 304 never have a body.
    pub fn wire(&self, method: &str) -> Vec<u8> {
        let reason = self
            .reason
            .as_deref()
            .unwrap_or_else(|| standard_reason(self.status));
        let mut out = format!(
            "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\n",
            self.status, self.content_type
        )
        .into_bytes();
        for h in &self.headers {
            out.extend_from_slice(format!("{}: {}\r\n", h.name, h.value).as_bytes());
        }
        let bodiless = matches!(self.status, 204 | 205 | 304);
        // RFC 9110 §8.6: none with 204; with 304 it would have to be the
        // length a 200 has.
        if !matches!(self.status, 204 | 304) {
            let len = if bodiless { 0 } else { self.body.len() };
            out.extend_from_slice(format!("Content-Length: {len}\r\n").as_bytes());
        }
        out.extend_from_slice(b"Connection: close\r\n\r\n");
        if !bodiless && method != "HEAD" {
            out.extend_from_slice(&self.body);
        }
        out
    }

    fn check(&self) -> Result<(), Bad> {
        if !(200..=599).contains(&self.status) {
            return Err(bad("response.status", "must be 200 to 599"));
        }
        if let Some(reason) = &self.reason {
            text(reason, MAX_REASON).map_err(|why| bad("response.reason", why))?;
        }
        if self.content_type.trim().is_empty() {
            return Err(bad("response.content_type", "must not be empty"));
        }
        text(&self.content_type, MAX_HEADER_VALUE)
            .map_err(|why| bad("response.content_type", why))?;
        if self.headers.len() > MAX_HEADERS {
            return Err(bad(
                "response.headers",
                format!("has more than {MAX_HEADERS} headers"),
            ));
        }
        for (i, h) in self.headers.iter().enumerate() {
            header_name(&h.name).map_err(|why| bad(format!("response.headers[{i}].name"), why))?;
            text(&h.value, MAX_HEADER_VALUE)
                .map_err(|why| bad(format!("response.headers[{i}].value"), why))?;
            let cookie = ["set-cookie", "set-cookie2"]
                .iter()
                .any(|n| h.name.eq_ignore_ascii_case(n));
            if cookie && has_domain(&h.value) {
                return Err(bad(
                    format!("response.headers[{i}].value"),
                    "a cookie with Domain reaches beyond the payload's host",
                ));
            }
        }
        if self.template {
            return Err(bad(
                "response.template",
                "placeholders are not supported by this server",
            ));
        }
        Ok(())
    }
}

/// Text that goes into the head: bounded, without control characters.
fn text(s: &str, max: usize) -> Result<(), String> {
    if s.len() > max {
        return Err(format!("is longer than {max} bytes"));
    }
    if s.bytes().any(|b| b.is_ascii_control()) {
        return Err("has a control character".into());
    }
    Ok(())
}

fn header_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > MAX_HEADER_NAME {
        return Err(format!("must have 1 to {MAX_HEADER_NAME} characters"));
    }
    // RFC 9110 §5.6.2: a token.
    let token = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
    if !name.bytes().all(token) {
        return Err("is not a header name".into());
    }
    match REFUSED.iter().find(|(n, _)| name.eq_ignore_ascii_case(n)) {
        Some((_, why)) => Err((*why).to_owned()),
        None => Ok(()),
    }
}

/// Whether a `Set-Cookie` value has a `Domain` attribute.
fn has_domain(value: &str) -> bool {
    value.split(';').skip(1).any(|attribute| {
        let name = attribute.split('=').next().unwrap_or_default();
        name.trim().eq_ignore_ascii_case("domain")
    })
}

impl Matcher {
    fn check(&self) -> Result<(), Bad> {
        for (field, value) in [
            ("match.custom", &self.custom),
            ("match.host", &self.host),
            ("match.method", &self.method),
            ("match.path", &self.path),
        ] {
            if value.is_some() {
                return Err(bad(field, "is not supported by this server"));
            }
        }
        let one = self.payload_id.as_deref().is_some_and(|id| {
            id.len() == ID_LEN - CORRELATION_LEN
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        });
        if !one {
            return Err(bad(
                "match.payload_id",
                "must be the 13 characters of one payload: this server has no patterns",
            ));
        }
        Ok(())
    }
}

/// Reads one rule and checks it.
fn rule_from(value: Value) -> Result<Rule, Bad> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Parts {
        id: String,
        #[serde(rename = "match")]
        matcher: Value,
        response: Value,
    }
    let shape = |field: &'static str| {
        move |e: serde_json::Error| bad(field, e.to_string().chars().take(200).collect::<String>())
    };
    let Parts {
        id,
        matcher,
        response,
    } = serde_json::from_value(value).map_err(shape("rule"))?;
    let rule = Rule {
        id,
        matcher: serde_json::from_value(matcher).map_err(shape("match"))?,
        response: serde_json::from_value(response).map_err(shape("response"))?,
    };
    let name = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    let ok = rule.id.len() <= MAX_RULE_ID
        && rule.id.bytes().next().is_some_and(name)
        && rule.id.bytes().all(|b| name(b) || b == b'_' || b == b'-');
    if !ok {
        return Err(bad(
            "id",
            "must be 1 to 32 of a-z, 0-9, _ and -, starting with a letter or digit",
        ));
    }
    rule.matcher.check()?;
    rule.response.check()?;
    Ok(rule)
}

/// Reads the body of a `PUT`: an object with `rules`. Its other fields are
/// ignored, so a document can be sent back as it was read.
pub fn parse_rules(body: &[u8], limits: &Limits) -> Result<Vec<Rule>, Refused> {
    let document: Value = serde_json::from_slice(body).map_err(|_| Refused::Malformed)?;
    let Value::Object(mut document) = document else {
        return Err(no_rules());
    };
    let Some(Value::Array(rules)) = document.remove("rules") else {
        return Err(no_rules());
    };
    if rules.len() > limits.per_client {
        return Err(Refused::Limit {
            limit: "max_per_client",
            cap: limits.per_client,
            rule: None,
        });
    }
    let mut out: Vec<Rule> = Vec::with_capacity(rules.len());
    for (i, value) in rules.into_iter().enumerate() {
        let rule = rule_from(value).map_err(|Bad(field, reason)| Refused::Invalid {
            rule: Some(i),
            field,
            reason,
        })?;
        if rule.response.body.len() > limits.body_bytes {
            return Err(Refused::Limit {
                limit: "max_body_bytes",
                cap: limits.body_bytes,
                rule: Some(i),
            });
        }
        if out.iter().any(|r| r.id == rule.id) {
            return Err(Refused::Invalid {
                rule: Some(i),
                field: "id".into(),
                reason: "is used twice".into(),
            });
        }
        out.push(rule);
    }
    Ok(out)
}

fn no_rules() -> Refused {
    Refused::Invalid {
        rule: None,
        field: "rules".into(),
        reason: "must be a list".into(),
    }
}

/// One client's list.
#[derive(Debug, Clone)]
struct List {
    version: u64,
    updated_at: Option<String>,
    rules: Arc<Vec<Rule>>,
    /// Size of the rules as JSON.
    bytes: usize,
}

/// A list as its file has it.
#[derive(Debug, Serialize, Deserialize)]
struct Stored {
    /// Hash of the access token it was saved with.
    #[serde(default)]
    token: Option<String>,
    version: u64,
    #[serde(default)]
    updated_at: Option<String>,
    rules: Vec<Rule>,
}

/// The document `GET` and `PUT` answer with.
#[derive(Serialize)]
struct Document<'a> {
    client: &'a str,
    version: u64,
    rules: &'a [Rule],
    /// Who changed it last: this server has no accounts.
    updated_by: Option<&'a str>,
    updated_at: Option<&'a str>,
}

/// The lists of all clients.
#[derive(Debug)]
pub struct Responses {
    limits: Limits,
    /// Hash of the current access token.
    token: Option<String>,
    dir: Option<PathBuf>,
    lists: Mutex<HashMap<String, List>>,
    /// Held while a list is checked, written and swapped in, so that the
    /// file and the memory agree and a version is given out once.
    writing: Mutex<()>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Responses {
    /// The lists in `<state_dir>/responses` whose client is `registered`;
    /// the files of others are removed. A list saved without the current
    /// access `token`, or one that breaks today's limits, is not read: its
    /// file stays until its client saves again.
    pub fn open(
        limits: Limits,
        token: Option<&str>,
        state_dir: Option<&Path>,
        registered: impl Fn(&str) -> bool,
    ) -> std::io::Result<Self> {
        let out = Self {
            limits,
            token: token.map(correlate::token_hash),
            dir: state_dir.map(|d| d.join("responses")),
            lists: Mutex::new(HashMap::new()),
            writing: Mutex::new(()),
        };
        let Some(dir) = &out.dir else {
            return Ok(out);
        };
        std::fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        let mut lists = HashMap::new();
        let (mut count, mut bytes, mut unread) = (0usize, 0usize, 0usize);
        for entry in std::fs::read_dir(dir)?.flatten() {
            let path = entry.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let client = name.strip_suffix(".json").unwrap_or("");
            if !correlate::is_correlation_shape(client) {
                continue;
            }
            if !registered(client) {
                remove(&path);
                continue;
            }
            let Some(list) = out.read(&path) else {
                unread += 1;
                continue;
            };
            count += list.rules.len();
            bytes += list.bytes;
            if count > limits.total || bytes > limits.total_bytes {
                tracing::warn!(
                    "more custom responses stored than [responses] allows; the rest is not served"
                );
                break;
            }
            lists.insert(client.to_owned(), list);
        }
        if unread > 0 {
            tracing::warn!(
                unread,
                "stored custom responses not served: saved without the current access token, or not valid any more"
            );
        }
        *lock(&out.lists) = lists;
        Ok(out)
    }

    fn read(&self, path: &Path) -> Option<List> {
        // Twice the limit: room for the file's own fields and escapes.
        let max = u64::try_from(self.limits.client_bytes.saturating_mul(2)).unwrap_or(u64::MAX);
        if std::fs::metadata(path).ok()?.len() > max {
            return None;
        }
        let stored: Stored = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        if self.token.is_some() && stored.token != self.token {
            return None;
        }
        // The same check as for a new list: the file is not trusted.
        let json = rules_json(&stored.rules)?;
        let rules = parse_rules(&json, &self.limits).ok()?;
        Some(List {
            version: stored.version,
            updated_at: stored.updated_at.filter(|t| t.len() <= 32),
            bytes: json.len(),
            rules: Arc::new(rules),
        })
    }

    /// The configured limits.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// The bytes payload `nonce` of `client` answers a `method` request
    /// with, when a rule matches it.
    pub fn answer(&self, client: &str, nonce: &str, method: &str) -> Option<Vec<u8>> {
        let rules = lock(&self.lists).get(client)?.rules.clone();
        rules
            .iter()
            .find(|r| r.matcher.payload_id.as_deref() == Some(nonce))
            .map(|r| r.response.wire(method))
    }

    /// `client`'s list as JSON, and its version (0: never had one).
    pub fn document(&self, client: &str) -> (Vec<u8>, u64) {
        let list = lock(&self.lists).get(client).cloned();
        let document = Document {
            client,
            version: list.as_ref().map_or(0, |l| l.version),
            rules: list.as_ref().map_or(&[], |l| l.rules.as_slice()),
            updated_by: None,
            updated_at: list.as_ref().and_then(|l| l.updated_at.as_deref()),
        };
        let json = serde_json::to_vec(&document).unwrap_or_else(|_| b"{}".to_vec());
        (json, document.version)
    }

    /// Replaces `client`'s list, which has to be at version `expected`, by
    /// the rules in `body`. It is on disk when this returns.
    pub fn replace(
        &self,
        client: &str,
        expected: u64,
        body: &[u8],
        now: SystemTime,
    ) -> Result<(), Refused> {
        let rules = parse_rules(body, &self.limits)?;
        let json = rules_json(&rules).ok_or(Refused::Storage)?;
        let over = |limit, cap| Refused::Limit {
            limit,
            cap,
            rule: None,
        };
        if json.len() > self.limits.client_bytes {
            return Err(over("max_client_bytes", self.limits.client_bytes));
        }
        let _writing = lock(&self.writing);
        let (current, others, other_bytes) = {
            let lists = lock(&self.lists);
            let others = lists.iter().filter(|(c, _)| c.as_str() != client);
            let (count, bytes) =
                others.fold((0, 0), |(n, b), (_, l)| (n + l.rules.len(), b + l.bytes));
            (lists.get(client).map_or(0, |l| l.version), count, bytes)
        };
        if current != expected {
            return Err(Refused::Conflict { current });
        }
        if !rules.is_empty() {
            if others + rules.len() > self.limits.total {
                return Err(over("max_total", self.limits.total));
            }
            if other_bytes + json.len() > self.limits.total_bytes {
                return Err(over("max_total_bytes", self.limits.total_bytes));
            }
        }
        let stored = Stored {
            token: self.token.clone(),
            version: current.saturating_add(1),
            updated_at: Some(rfc3339(now)),
            rules,
        };
        if let Some(path) = self.path(client) {
            let written = serde_json::to_vec(&stored)
                .map_err(std::io::Error::other)
                .and_then(|bytes| write_private(&path, &bytes));
            if let Err(e) = written {
                tracing::error!(error = %e, "custom responses not saved");
                return Err(Refused::Storage);
            }
        }
        let list = List {
            version: stored.version,
            updated_at: stored.updated_at,
            rules: Arc::new(stored.rules),
            bytes: json.len(),
        };
        lock(&self.lists).insert(client.to_owned(), list);
        Ok(())
    }

    /// Removes `client`'s list and its file.
    pub fn forget(&self, client: &str) {
        let _writing = lock(&self.writing);
        lock(&self.lists).remove(client);
        if let Some(path) = self.path(client) {
            remove(&path);
        }
    }

    /// Removes the lists of clients that are not `registered` any more.
    pub fn retain(&self, registered: impl Fn(&str) -> bool) {
        let gone: Vec<String> = lock(&self.lists)
            .keys()
            .filter(|c| !registered(c))
            .cloned()
            .collect();
        for client in gone {
            self.forget(&client);
        }
    }

    fn path(&self, client: &str) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join(format!("{client}.json")))
    }
}

fn rules_json(rules: &[Rule]) -> Option<Vec<u8>> {
    #[derive(Serialize)]
    struct Rules<'a> {
        rules: &'a [Rule],
    }
    serde_json::to_vec(&Rules { rules }).ok()
}

fn remove(path: &Path) {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            tracing::warn!(error = %e, "a client's custom responses not removed from disk");
        }
        _ => {}
    }
}

/// `t` as `2026-12-07T10:00:00Z` (up to the year 9999).
fn rfc3339(t: SystemTime) -> String {
    let secs = t
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
        .min(253_402_300_799);
    let (mut days, rest) = (secs / 86_400, secs % 86_400);
    let leap = |y: u64| (y.is_multiple_of(4) && !y.is_multiple_of(100)) || y.is_multiple_of(400);
    let mut year = 1970;
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let february = 28 + u64::from(leap(year));
    let mut month = 1;
    for len in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < len {
            break;
        }
        days -= len;
        month += 1;
    }
    format!(
        "{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}Z",
        days + 1,
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

/// The standard reason phrase of `status` (IANA registry), empty when it
/// has none.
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;
    use std::time::Duration;

    const NONCE: &str = "abcdefghijklm";

    fn rule(id: &str, nonce: &str, body: &str) -> Value {
        json!({
            "id": id,
            "match": {"payload_id": nonce},
            "response": {
                "status": 200, "content_type": "text/plain", "headers": [],
                "body": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, body),
            },
        })
    }

    fn put(rules: Vec<Value>) -> Vec<u8> {
        serde_json::to_vec(&json!({ "rules": rules })).unwrap()
    }

    fn client(n: u8) -> String {
        correlate::correlation_id(&[n; 32])
    }

    fn memory(limits: Limits) -> Responses {
        Responses::open(limits, None, None, |_| true).unwrap()
    }

    fn save(r: &Responses, c: &str, version: u64, rules: Vec<Value>) -> Result<(), Refused> {
        r.replace(c, version, &put(rules), SystemTime::now())
    }

    /// The reason a rule with `response` changed by `change` is refused.
    fn refusal(change: impl Fn(&mut Value)) -> (String, String) {
        let mut r = rule("a", NONCE, "x");
        change(&mut r);
        match parse_rules(&put(vec![r]), &Limits::default()) {
            Err(Refused::Invalid {
                rule: Some(0),
                field,
                reason,
            }) => (field, reason),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_list_reads_back_as_the_document_it_was_saved_with() {
        let r = memory(Limits::default());
        let c = client(1);
        let (empty, version) = r.document(&c);
        let empty: Value = serde_json::from_slice(&empty).unwrap();
        assert_eq!((version, &empty["version"]), (0, &json!(0)));
        assert_eq!(empty["rules"], json!([]));

        let full = json!({
            "id": NONCE,
            "match": {"payload_id": NONCE, "custom": null, "host": null, "method": null, "path": null},
            "response": {
                "status": 302, "reason": null, "content_type": "text/plain",
                "headers": [{"name": "Location", "value": "https://example.org/landing"}],
                "body": "bW92ZWQK",
            },
        });
        r.replace(
            &c,
            0,
            &put(vec![full.clone()]),
            UNIX_EPOCH + Duration::from_secs(1_796_637_600),
        )
        .unwrap();
        let (doc, version) = r.document(&c);
        assert_eq!(version, 1);
        assert_eq!(
            serde_json::from_slice::<Value>(&doc).unwrap(),
            json!({
                "client": c, "version": 1, "rules": [full],
                "updated_by": null, "updated_at": "2026-12-07T10:00:00Z",
            })
        );
        // The document can be sent back as it is: its other fields are ignored.
        r.replace(&c, 1, &doc, SystemTime::now()).unwrap();
        // An empty list removes all rules and is a version like any other.
        save(&r, &c, 2, vec![]).unwrap();
        assert_eq!(r.document(&c).1, 3);
        assert!(r.answer(&c, NONCE, "GET").is_none());
    }

    #[test]
    fn a_writer_with_an_old_version_changes_nothing() {
        let r = memory(Limits::default());
        let c = client(1);
        save(&r, &c, 0, vec![rule("a", NONCE, "first")]).unwrap();
        for stale in [0, 2] {
            assert_eq!(
                save(&r, &c, stale, vec![]),
                Err(Refused::Conflict { current: 1 })
            );
        }
        assert!(r.answer(&c, NONCE, "GET").unwrap().ends_with(b"first"));
    }

    #[test]
    fn a_rule_answers_only_its_payload_and_its_client() {
        let r = memory(Limits::default());
        let (a, b) = (client(1), client(2));
        let other = "bbbbbbbbbbbbb";
        // Two rules for one payload: the first wins.
        let rules = vec![rule("a", NONCE, "one"), rule("b", NONCE, "two")];
        save(&r, &a, 0, rules).unwrap();
        assert!(r.answer(&a, NONCE, "GET").unwrap().ends_with(b"one"));
        assert!(r.answer(&a, other, "GET").is_none());
        assert!(r.answer(&b, NONCE, "GET").is_none());
        r.forget(&a);
        assert!(r.answer(&a, NONCE, "GET").is_none());
        assert_eq!(r.document(&a).1, 0);
    }

    #[test]
    fn the_wire_has_what_was_written_and_the_servers_two_headers() {
        let mut r = Response {
            status: 302,
            reason: None,
            content_type: "text/html".into(),
            headers: vec![Header {
                name: "Location".into(),
                value: "https://example.org/é".into(),
            }],
            body: b"moved\n".to_vec(),
            template: false,
        };
        let wire = |r: &Response, method: &str| String::from_utf8(r.wire(method)).unwrap();
        let head = "HTTP/1.1 302 Found\r\nContent-Type: text/html\r\nLocation: https://example.org/é\r\nContent-Length: 6\r\nConnection: close\r\n\r\n";
        assert_eq!(wire(&r, "GET"), format!("{head}moved\n"));
        // HEAD says how long the body would be and does not send it.
        assert_eq!(wire(&r, "HEAD"), head);
        for status in [204, 304] {
            r.status = status;
            let w = wire(&r, "GET");
            assert!(!w.contains("Content-Length"), "{w}");
            assert!(w.ends_with("\r\n\r\n"), "{w}");
        }
        r.status = 205;
        let w = wire(&r, "GET");
        assert!(w.contains("Content-Length: 0\r\n") && w.ends_with("\r\n\r\n"));
        // A reason of its own, and a status without a standard one.
        r.status = 299;
        assert!(wire(&r, "GET").starts_with("HTTP/1.1 299 \r\n"));
        r.reason = Some("Fine by me".into());
        assert!(wire(&r, "GET").starts_with("HTTP/1.1 299 Fine by me\r\n"));
    }

    #[test]
    fn broken_responses_are_refused_with_the_field() {
        for status in [0, 100, 101, 199, 600, 999] {
            let (field, _) = refusal(|r| r["response"]["status"] = json!(status));
            assert_eq!(field, "response.status", "{status}");
        }
        for (name, why) in [
            ("Content-Length", "set by the server"),
            ("transfer-encoding", "set by the server"),
            ("CONNECTION", "set by the server"),
            ("Upgrade", "set by the server"),
            ("Content-Type", "content_type"),
            ("Clear-Site-Data", "beyond"),
            ("", "characters"),
            ("X Y", "not a header name"),
            ("X:Y", "not a header name"),
            ("X\r\nY", "not a header name"),
            ("Ä", "not a header name"),
        ] {
            let (field, reason) =
                refusal(|r| r["response"]["headers"] = json!([{"name": name, "value": "v"}]));
            assert_eq!(field, "response.headers[0].name", "{name}");
            assert!(reason.contains(why), "{name}: {reason}");
        }
        for value in ["a\r\nX: y", "a\nb", "a\rb", "a\0b", "a\u{7f}b", "a\tb"] {
            let (field, reason) =
                refusal(|r| r["response"]["headers"] = json!([{"name": "X", "value": value}]));
            assert_eq!(field, "response.headers[0].value", "{value:?}");
            assert!(reason.contains("control character"), "{reason}");
            let (field, _) = refusal(|r| r["response"]["reason"] = json!(value));
            assert_eq!(field, "response.reason");
            let (field, _) = refusal(|r| r["response"]["content_type"] = json!(value));
            assert_eq!(field, "response.content_type");
        }
        for value in [
            "a=b; Domain=oast.test",
            "a=b;domain=oast.test",
            "a=b; Path=/; DOMAIN = .oast.test",
            "a=b; domain",
        ] {
            for name in ["Set-Cookie", "set-cookie2"] {
                let (_, reason) =
                    refusal(|r| r["response"]["headers"] = json!([{"name": name, "value": value}]));
                assert!(reason.contains("Domain"), "{value}: {reason}");
            }
        }
        // A cookie of the payload's own host is fine, whatever its value says.
        let mut ok = rule("a", NONCE, "x");
        ok["response"]["headers"] =
            json!([{"name": "Set-Cookie", "value": "domain=1; Path=/; HttpOnly"}]);
        assert!(parse_rules(&put(vec![ok]), &Limits::default()).is_ok());
        assert_eq!(
            refusal(|r| r["response"]["content_type"] = json!(" ")).0,
            "response.content_type"
        );
        let many: Vec<Value> = (0..=MAX_HEADERS)
            .map(|i| json!({"name": format!("X-{i}"), "value": ""}))
            .collect();
        assert_eq!(
            refusal(|r| r["response"]["headers"] = json!(many)).0,
            "response.headers"
        );
        let long = "v".repeat(MAX_HEADER_VALUE + 1);
        refusal(|r| r["response"]["headers"] = json!([{"name": "X", "value": long}]));
        refusal(|r| r["response"]["body"] = json!("not base64!"));
    }

    #[test]
    fn what_this_server_does_not_do_is_refused_not_ignored() {
        for field in ["custom", "host", "method", "path"] {
            let (at, reason) = refusal(|r| r["match"][field] = json!("x"));
            assert_eq!(at, format!("match.{field}"));
            assert!(reason.contains("not supported"), "{reason}");
        }
        for pattern in [
            json!("*"),
            json!("abc*"),
            json!(null),
            json!("ABCDEFGHIJKLM"),
        ] {
            assert_eq!(
                refusal(|r| r["match"]["payload_id"] = pattern.clone()).0,
                "match.payload_id"
            );
        }
        assert_eq!(refusal(|r| r["match"] = json!({})).0, "match.payload_id");
        assert_eq!(
            refusal(|r| r["response"]["template"] = json!(true)).0,
            "response.template"
        );
        // A field nobody knows would not do what its writer expects.
        assert!(refusal(|r| r["response"]["delay_ms"] = json!(5))
            .1
            .contains("delay_ms"));
        assert!(refusal(|r| r["match"]["port"] = json!(5))
            .1
            .contains("port"));
        assert!(refusal(|r| r["enabled"] = json!(true))
            .1
            .contains("enabled"));
        for missing in ["status", "content_type", "headers", "body"] {
            let (at, reason) = refusal(|r| {
                r["response"].as_object_mut().unwrap().remove(missing);
            });
            assert_eq!(at, "response");
            assert!(reason.contains(missing), "{reason}");
        }
    }

    #[test]
    fn ids_are_checked_and_unique() {
        let nonce = "bbbbbbbbbbbbb";
        for id in ["", "-a", "_a", "A", "a b", &"a".repeat(33)] {
            assert_eq!(refusal(|r| r["id"] = json!(id)).0, "id", "{id:?}");
        }
        let twice = put(vec![rule("a", NONCE, ""), rule("a", nonce, "")]);
        assert!(matches!(
            parse_rules(&twice, &Limits::default()),
            Err(Refused::Invalid { rule: Some(1), .. })
        ));
        for body in [&b"{"[..], b"", b"\xff"] {
            assert_eq!(
                parse_rules(body, &Limits::default()),
                Err(Refused::Malformed)
            );
        }
        for body in [&b"[]"[..], b"{}", b"{\"rules\":{}}", b"null"] {
            assert!(matches!(
                parse_rules(body, &Limits::default()),
                Err(Refused::Invalid { rule: None, .. })
            ));
        }
    }

    #[test]
    fn limits_name_themselves() {
        let limits = Limits {
            per_client: 2,
            total: 3,
            body_bytes: 10,
            client_bytes: 700,
            total_bytes: 900,
        };
        let r = memory(limits);
        let (a, b) = (client(1), client(2));
        let n = |i: u8| format!("aaaaaaaaaaaa{i}");
        let limit = |e: Result<(), Refused>| match e {
            Err(Refused::Limit { limit, cap, rule }) => (limit, cap, rule),
            other => panic!("{other:?}"),
        };
        let many = (0..3)
            .map(|i| rule(&format!("r{i}"), &n(i), ""))
            .collect::<Vec<_>>();
        assert_eq!(
            limit(save(&r, &a, 0, many)),
            ("max_per_client", 2, None),
            "rules of one client"
        );
        let big = vec![rule("r0", &n(0), ""), rule("r1", &n(1), "12345678901")];
        assert_eq!(limit(save(&r, &a, 0, big)), ("max_body_bytes", 10, Some(1)));
        let mut wide = rule("r0", &n(0), "");
        wide["response"]["headers"] = json!([{"name": "X", "value": "v".repeat(700)}]);
        assert_eq!(
            limit(save(&r, &a, 0, vec![wide])),
            ("max_client_bytes", 700, None)
        );
        save(
            &r,
            &a,
            0,
            vec![rule("r0", &n(0), ""), rule("r1", &n(1), "")],
        )
        .unwrap();
        let two = vec![rule("r0", &n(0), ""), rule("r1", &n(1), "")];
        assert_eq!(limit(save(&r, &b, 0, two)), ("max_total", 3, None));
        let mut wide = rule("r0", &n(0), "");
        wide["response"]["headers"] = json!([{"name": "X", "value": "v".repeat(420)}]);
        assert_eq!(
            limit(save(&r, &b, 0, vec![wide])),
            ("max_total_bytes", 900, None)
        );
        // Refused lists left nothing behind.
        assert_eq!(r.document(&b).1, 0);
        // Its own old list does not count against a client.
        save(
            &r,
            &a,
            1,
            vec![rule("r0", &n(0), ""), rule("r1", &n(1), "")],
        )
        .unwrap();
    }

    #[test]
    fn lists_survive_a_restart_owner_only_and_end_with_the_registration() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (client(1), client(2));
        let open = |registered: &[String]| {
            let registered = registered.to_vec();
            Responses::open(Limits::default(), None, Some(dir.path()), move |c| {
                registered.iter().any(|r| r == c)
            })
            .unwrap()
        };
        let r = open(&[]);
        save(&r, &a, 0, vec![rule("a", NONCE, "kept")]).unwrap();
        save(&r, &b, 0, vec![rule("b", NONCE, "gone")]).unwrap();
        let file = |c: &str| dir.path().join("responses").join(format!("{c}.json"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&file(&a)), 0o600);
            assert_eq!(mode(&dir.path().join("responses")), 0o700);
        }
        // Client b is not registered any more.
        let r = open(std::slice::from_ref(&a));
        assert!(r.answer(&a, NONCE, "GET").unwrap().ends_with(b"kept"));
        assert_eq!(r.document(&a).1, 1);
        assert!(!file(&b).exists());
        r.retain(|_| false);
        assert!(r.answer(&a, NONCE, "GET").is_none() && !file(&a).exists());
        // A damaged file is not served and does not stop the server.
        std::fs::write(file(&a), b"{not json").unwrap();
        std::fs::write(file(&b), b"{\"version\":1,\"rules\":[{}]}").unwrap();
        let r = open(&[a.clone(), b.clone()]);
        assert!(r.answer(&a, NONCE, "GET").is_none());
        save(&r, &a, 0, vec![rule("a", NONCE, "again")]).unwrap();
        assert!(open(std::slice::from_ref(&a))
            .answer(&a, NONCE, "GET")
            .is_some());
    }

    // What was saved while the server was open could be a stranger's: with a
    // token it is served only once it was saved with that token.
    #[test]
    fn a_list_saved_without_the_current_token_is_not_there() {
        let dir = tempfile::tempdir().unwrap();
        let c = client(1);
        let open = |token: Option<&str>| {
            Responses::open(Limits::default(), token, Some(dir.path()), |_| true).unwrap()
        };
        let served = |r: &Responses| r.answer(&c, NONCE, "GET").is_some();
        save(&open(None), &c, 0, vec![rule("a", NONCE, "open")]).unwrap();
        assert!(served(&open(None)));

        let r = open(Some("one"));
        assert!(!served(&r));
        assert_eq!(r.document(&c).1, 0, "its client sends it again");
        // A typo in the token file loses nothing.
        assert!(served(&open(None)));
        save(&r, &c, 0, vec![rule("a", NONCE, "with token")]).unwrap();
        assert!(served(&r) && served(&open(Some("one"))));
        // A changed token stops what was saved with the old one.
        assert!(!served(&open(Some("two"))));
        // The token itself is not on disk.
        let file = dir.path().join("responses").join(format!("{c}.json"));
        assert!(!std::fs::read_to_string(file).unwrap().contains("\"one\""));
    }

    #[test]
    fn a_list_over_todays_limits_is_not_served() {
        let dir = tempfile::tempdir().unwrap();
        let c = client(1);
        let open = |body_bytes| {
            let limits = Limits {
                body_bytes,
                ..Limits::default()
            };
            Responses::open(limits, None, Some(dir.path()), |_| true).unwrap()
        };
        save(&open(100), &c, 0, vec![rule("a", NONCE, "0123456789")]).unwrap();
        assert!(open(9).answer(&c, NONCE, "GET").is_none());
        assert!(open(10).answer(&c, NONCE, "GET").is_some());
    }

    #[test]
    fn a_list_that_cannot_be_written_is_not_served() {
        let dir = tempfile::tempdir().unwrap();
        let c = client(1);
        let r = Responses::open(Limits::default(), None, Some(dir.path()), |_| true).unwrap();
        std::fs::remove_dir(dir.path().join("responses")).unwrap();
        assert_eq!(
            save(&r, &c, 0, vec![rule("a", NONCE, "x")]),
            Err(Refused::Storage)
        );
        assert!(r.answer(&c, NONCE, "GET").is_none());
        assert_eq!(r.document(&c).1, 0);
    }

    #[test]
    fn dates() {
        let at = |secs| rfc3339(UNIX_EPOCH + Duration::from_secs(secs));
        assert_eq!(at(0), "1970-01-01T00:00:00Z");
        assert_eq!(at(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(at(1_709_251_199), "2024-02-29T23:59:59Z");
        assert_eq!(at(4_107_542_400), "2100-03-01T00:00:00Z");
        assert_eq!(at(u64::MAX >> 1), "9999-12-31T23:59:59Z");
    }

    proptest! {
        #[test]
        fn arbitrary_documents_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
            let _ = parse_rules(&bytes, &Limits::default());
        }

        /// Whatever a client writes: once accepted, its response is one
        /// head with the lines it wrote, and the body follows the length.
        #[test]
        fn an_accepted_response_cannot_break_its_framing(
            status in 0u16..700,
            reason in proptest::option::of(".{0,12}"),
            name in "[ -~]{0,8}|X-[a-z]{1,6}|[a-zA-Z-]{1,18}",
            value in ".{0,20}",
            content_type in ".{0,12}",
            body in proptest::collection::vec(any::<u8>(), 0..40),
        ) {
            let r = Response {
                status, reason, content_type,
                headers: vec![Header { name, value }],
                body: body.clone(),
                template: false,
            };
            if r.check().is_err() {
                return Ok(());
            }
            let wire = r.wire("GET");
            let end = crate::http::head_end(&wire).unwrap();
            let head = &wire[..end];
            prop_assert_eq!(head.iter().filter(|b| **b == b'\n').count(), {
                // Status line, two of the response, Content-Length unless it
                // may not have one, Connection, the empty line.
                5 + usize::from(!matches!(status, 204 | 304))
            });
            let sent = if matches!(status, 204 | 205 | 304) { &[][..] } else { &body[..] };
            prop_assert_eq!(&wire[end..], sent);
        }
    }
}
