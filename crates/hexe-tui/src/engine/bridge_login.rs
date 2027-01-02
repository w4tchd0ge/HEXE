//! Logins and tags from the browser (BX9, `docs/ux/hexglass.md` §11): the
//! bridge's `identity.save`, `tag.known` and `tag.add`. `replay.open` is
//! with the other sends ([`super::send`]).
//!
//! - **`identity.save`** keeps the session of the page the user is on as a
//!   Replay-as identity of the name they typed, bound to that origin. The
//!   cookies are the login; a storage token joins them only in the header a
//!   request of this browser carried it in. A name that exists is `exists`
//!   and changes nothing until the body says `replace`.
//! - **`tag.add`** tags a row of this browser, by the store's own rules;
//!   **`tag.known`** gives the names used before.
//!
//! **Credentials go one way.** An answer holds the name the user typed and
//! counts; no verb lists identities, and no error or log line has a value.
//! None of them sends traffic or changes the scope (the bridge invariant).

use std::collections::BTreeMap;
use std::sync::{MutexGuard, PoisonError};

use hexe_core::bridge::login::{parse_login, Login};
use hexe_core::bridge::protocol::{ErrorCode, Request};
use hexe_core::bridge::server::{Answer, Failure};
use hexe_core::creds::Secret;
use hexe_core::history::{HistoryId, HistoryQuery, SortColumn, SortDir, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::Target;
use hexe_core::replay::{Identity, IdentityError};
use hexe_core::scope::UrlParts;
use serde_json::{json, Value};

use super::capture::{capture_err, tell};
use super::{bad, EngineBridge};
use crate::engine::notice::EngineNotice;

/// Newest rows of the origin looked through for a token's header.
const LOOK_BACK: u32 = 50;
/// Shortest storage value taken for a token: a shorter one (`en`) could
/// stand in a header that has nothing to do with the login.
const MIN_TOKEN: usize = 16;
/// Bytes read of each: its head, without a body. A longer head is read as
/// far as this.
const HEAD_CAP: usize = 64 * 1024;
/// Longest `tag.add` text (bytes) and most tags in it.
const MAX_TAG_TEXT: usize = 2048;
const MAX_TAGS: usize = 16;

/// What HEXE kept for the browser, for the app's toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    /// A login, as an identity of that name.
    Login {
        /// The name the user typed.
        name: String,
        /// The page's host, with its port when it is not the scheme's own
        /// (checked).
        host: String,
    },
    /// Tags on an exchange.
    Tagged {
        /// The row.
        id: HistoryId,
        /// The names as stored.
        tags: Vec<String>,
    },
}

/// Headers a browser writes itself: what they hold is no login, even when
/// the page stores the same text.
fn browsers_own(low: &str) -> bool {
    ["accept", "sec-", "if-", "content-", "access-control-"]
        .iter()
        .any(|p| low.starts_with(p))
        || matches!(
            low,
            "user-agent" | "referer" | "origin" | "cache-control" | "pragma" | "range" | "dnt"
        )
}

/// A header that changes what the request does or where it goes: its method
/// (`X-HTTP-Method-Override`), its path (`X-Original-URL`), its host
/// (`X-Forwarded-Host`) or its way (`Proxy-…`). A page chooses its own
/// headers, so none of these becomes part of an identity, whatever it holds.
fn steers(low: &str) -> bool {
    const PARTS: &[&str] = &[
        "accel",
        "action",
        "backend",
        "cluster",
        "destination",
        "envoy",
        "forward",
        "host",
        "http2",
        "location",
        "method",
        "original",
        "overrid",
        "overwrite",
        "path",
        "proxy",
        "rewrite",
        "rout",
        "sendfile",
        "server",
        "target",
        "upstream",
        "url",
        "verb",
    ];
    PARTS.iter().any(|p| low.contains(p))
        || low
            .split(['-', '_', '.'])
            .any(|w| matches!(w, "ip" | "uri" | "via" | "hop" | "port"))
}

/// True when `value` is the token alone or after an authentication scheme:
/// a page that writes more around it writes more into the identity.
fn bears(value: &str, token: &str) -> bool {
    const SCHEMES: &[&str] = &[
        "bearer", "token", "jwt", "apikey", "api-key", "basic", "session",
    ];
    let scheme = match value.split_once(' ') {
        _ if value == token => return true,
        Some((scheme, rest)) if rest == token => scheme,
        _ => return false,
    };
    SCHEMES.iter().any(|s| scheme.eq_ignore_ascii_case(s))
}

/// The headers of `requests` (newest first) that carried one of `tokens`,
/// as they were sent, and how many tokens none carried.
fn token_headers(requests: &[HttpMessage], tokens: &[Secret]) -> (Vec<(String, Secret)>, usize) {
    let mut found: Vec<(String, Secret)> = Vec::new();
    let mut unused = 0usize;
    for token in tokens {
        let seen = requests
            .iter()
            .filter(|_| token.len() >= MIN_TOKEN)
            .find_map(|r| {
                r.headers().iter().find_map(|h| {
                    let name = std::str::from_utf8(r.span_bytes(h.name)).ok()?;
                    let value = std::str::from_utf8(r.span_bytes(h.value)).ok()?;
                    let low = name.to_ascii_lowercase();
                    let ours = !browsers_own(&low) && !steers(&low) && bears(value, token.expose());
                    let value = Secret::new(value);
                    (ours && Identity::carries_header(name, &value))
                        .then(|| (name.to_owned(), value))
                })
            });
        match seen {
            Some((name, _)) if found.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) => {}
            Some(header) => found.push(header),
            None => unused = unused.saturating_add(1),
        }
    }
    (found, unused)
}

/// The head in `raw`, the start of a request: up to its empty line, else
/// (a head over the cap) its whole lines.
fn head_only(raw: &[u8]) -> HttpMessage {
    let blank = raw.windows(4).position(|w| w == b"\r\n\r\n");
    let end = match blank {
        Some(at) => at.saturating_add(4),
        None => raw
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(0, |at| at.saturating_add(1)),
    };
    HttpMessage::request(raw.get(..end).unwrap_or_default().to_vec())
}

/// An identity's refusal as the reply's failure. No text holds a value.
fn identity_err(e: &IdentityError) -> Failure {
    match e {
        IdentityError::Taken(_) => Failure::new(ErrorCode::Exists, e.to_string()),
        IdentityError::BadName | IdentityError::Reserved => bad("name", &e.to_string()),
        IdentityError::TooMuch | IdentityError::TooLarge => {
            Failure::new(ErrorCode::TooLarge, e.to_string())
        }
        IdentityError::NotLoaded => Failure::new(ErrorCode::Internal, e.to_string()),
        _ => bad("cookies", "this login cannot be kept as an identity"),
    }
}

impl EngineBridge {
    fn asked(&self) -> MutexGuard<'_, Option<(String, String)>> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The heads of the newest requests of this browser to `origin`, for the
    /// headers its tokens went out in. No body is read.
    async fn sent_to(&self, login: &Login) -> Vec<HttpMessage> {
        let (Ok(history), Some(port)) = (self.history(), self.browser_port()) else {
            return Vec::new();
        };
        let o = &login.origin;
        let query = HistoryQuery {
            host: Some(o.host.clone()),
            scheme: Some(o.scheme),
            port: Some(o.port),
            sources: vec![ToolSource::Proxy],
            sort: (SortColumn::Id, SortDir::Desc),
            limit: LOOK_BACK,
            ..HistoryQuery::default()
        };
        let rows = history.query(query).await.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "Hexglass: history unreadable for a login");
            Vec::new()
        });
        let ours = rows.iter().filter(|s| s.listener_port == Some(port));
        let ids = ours.map(|s| s.id).collect();
        let heads = history.request_heads(ids, HEAD_CAP).await;
        let heads = heads.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "Hexglass: requests unreadable for a login");
            Vec::new()
        });
        heads.iter().map(|(_, raw)| head_only(raw)).collect()
    }

    /// `identity.save`: the page's session, kept as a named identity.
    pub(super) async fn identity_save(&self, req: &Request) -> Result<Answer, Failure> {
        let login = parse_login(&req.body).map_err(capture_err)?;
        self.need_project()?;
        let p = &login.page;
        self.need_in_scope(&UrlParts::new(p.scheme, &p.host, p.port, &p.target))?;
        let all = login.cookies.len();
        let mut cookies = login.cookies.clone();
        cookies.retain(|(n, v)| Identity::carries_cookie(n, v));
        let skipped = all.saturating_sub(cookies.len());
        let mut paths: BTreeMap<_, _> = login.cookie_paths.iter().cloned().collect();
        paths.retain(|n, _| cookies.iter().any(|(c, _)| c == n));
        let (headers, unused) = if login.tokens.is_empty() {
            (Vec::new(), 0)
        } else {
            token_headers(&self.sent_to(&login).await, &login.tokens)
        };
        if cookies.is_empty() && headers.is_empty() {
            return Err(bad("cookies", "no login on this page"));
        }
        let o = &login.origin;
        let target = Target::new(o.scheme, o.host.clone(), o.port);
        let origin = target.to_string();
        // A yes holds for the login that was asked about, once.
        let this = (origin.clone(), login.name.trim().to_owned());
        let asked = self.asked().take();
        let replace = login.replace && asked.as_ref() == Some(&this);
        let counts = (cookies.len(), headers.len());
        let (name, replaced) = self
            .handle
            .identity_create(&login.name, &origin, headers, cookies, paths, replace)
            .map_err(|e| {
                if matches!(e, IdentityError::Taken(_)) {
                    *self.asked() = Some(this);
                }
                identity_err(&e)
            })?;
        tracing::info!(
            cookies = counts.0,
            headers = counts.1,
            replaced,
            "Hexglass: the browser saved a login"
        );
        let kept = Kept::Login {
            name: name.clone(),
            host: target.authority(),
        };
        tell(
            &self.handle.inner.ui,
            EngineNotice::BrowserKept(Box::new(kept)),
        )
        .await;
        Ok((
            "ok",
            json!({
                "name": name,
                "cookies": counts.0,
                "headers": counts.1,
                "replaced": replaced,
                "unused_tokens": unused,
                "skipped": skipped,
            }),
        ))
    }

    /// `tag.known`: the names used before, most recent first.
    pub(super) async fn tag_known(&self) -> Result<Answer, Failure> {
        self.need_project()?;
        let names = self.handle.known_tags(usize::MAX).await.map_err(|e| {
            tracing::warn!(error = %e, "Hexglass: tags unreadable");
            Failure::new(ErrorCode::Internal, "the tags could not be read")
        })?;
        Ok(("ok", json!({ "tags": names })))
    }

    /// `tag.add`: tags on this page's exchange.
    pub(super) async fn tag_add(&self, req: &Request) -> Result<Answer, Failure> {
        let text = req
            .body
            .get("tag")
            .and_then(Value::as_str)
            .filter(|t| t.len() <= MAX_TAG_TEXT)
            .ok_or_else(|| bad("tag", "A tag is 1 to 64 characters"))?;
        let mut names = Vec::new();
        for part in text.split(',').filter(|p| !p.trim().is_empty()) {
            names.push(hexe_core::tag::normalise(part).map_err(|e| bad("tag", &e.to_string()))?);
        }
        if names.is_empty() || names.len() > MAX_TAGS {
            return Err(bad("tag", "A tag is 1 to 64 characters"));
        }
        let id = self.strict_row(req).await?;
        let rows = self
            .handle
            .add_tags(vec![id], names.clone())
            .await
            .map_err(|e| bad("tag", &e))?;
        let now = rows.into_iter().find(|(r, _)| *r == id).map(|(_, t)| t);
        let kept = Kept::Tagged { id, tags: names };
        tell(
            &self.handle.inner.ui,
            EngineNotice::BrowserKept(Box::new(kept)),
        )
        .await;
        Ok(("ok", json!({ "tags": now.unwrap_or_default() })))
    }
}

#[cfg(test)]
#[path = "bridge_login_tests.rs"]
mod tests;
