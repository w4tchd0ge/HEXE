//! The polling API, authenticated by the client's secret key.
//!
//! All endpoints live under [`PREFIX`] and answer JSON. The key travels as
//! `Authorization: Bearer <base64 key>` over HTTPS (cleartext HTTP is
//! refused unless `[api] allow_plain_http`); the server derives the
//! correlation id from it and compares a verifier of it in constant time, so
//! a key can only ever read its own payloads' interactions. When an access
//! token is configured, registering also needs `X-Hexe-Oracle-Token`
//! (compared in constant time).
//!
//! | method | path          | answer                                           |
//! |--------|---------------|--------------------------------------------------|
//! | GET    | `health`      | `{"service","version","domain"}` (no auth)       |
//! | POST   | `register`    | `{"correlation_id","domain","boot"}`             |
//! | GET    | `poll?after=N&boot=B` | [`PollAnswer`](crate::store::PollAnswer) |
//! | POST   | `deregister`  | `{"ok":true}`                                    |
//!
//! Errors are `{"error": "…"}` with 400 (bad request), 401 (no/bad key or
//! token), 403 (cleartext), 404 (`unknown client`: register again), 429
//! (rate limited) or 507 (registration table full).

use std::net::SocketAddr;
use std::time::SystemTime;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::json;

use crate::correlate::{self, KEY_LEN};
use crate::http::{response, Head};
use crate::server::Shared;
use crate::store::{PollError, RegisterOutcome};

/// The API path prefix.
pub const PREFIX: &str = "/_oracle/v1/";

/// The access-token header.
pub const TOKEN_HEADER: &str = "x-hexe-oracle-token";

fn json_reply(status: u16, reason: &str, body: &serde_json::Value) -> Vec<u8> {
    let bytes = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    response(status, reason, "application/json", &bytes)
}

fn error(status: u16, reason: &str, message: &str) -> Vec<u8> {
    json_reply(status, reason, &json!({ "error": message }))
}

/// The key from `Authorization: Bearer <base64>`.
fn bearer_key(head: &Head) -> Option<[u8; KEY_LEN]> {
    let v = head.header("authorization")?;
    let v = std::str::from_utf8(v).ok()?;
    let (scheme, rest) = v.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") || rest.len() > 128 {
        return None;
    }
    let bytes = STANDARD.decode(rest.trim().as_bytes()).ok()?;
    bytes.try_into().ok()
}

fn query_param<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}

/// Answers one API request.
pub async fn handle(
    shared: &Shared,
    head: &Head,
    _raw: &[u8],
    remote: SocketAddr,
    tls: bool,
) -> Vec<u8> {
    if !shared.api_limit.allow(remote.ip()) {
        return error(429, "Too Many Requests", "rate limited");
    }
    let endpoint = head.path().get(PREFIX.len()..).unwrap_or_default();
    if endpoint == "health" && head.method == "GET" {
        return json_reply(
            200,
            "OK",
            &json!({
                "service": "hexe-oracle",
                "version": env!("CARGO_PKG_VERSION"),
                "domain": shared.config.domain,
            }),
        );
    }
    if !tls && !shared.config.api_plain_http {
        return error(
            403,
            "Forbidden",
            "the polling API is served over HTTPS only",
        );
    }
    let Some(key) = bearer_key(head) else {
        return error(401, "Unauthorized", "missing or malformed key");
    };
    let now = SystemTime::now();
    match (head.method.as_str(), endpoint) {
        ("POST", "register") => {
            if let Some(expected) = &shared.config.api_token {
                let given = head.header(TOKEN_HEADER).unwrap_or_default();
                if !correlate::ct_eq_bytes(given, expected.as_bytes()) {
                    return error(401, "Unauthorized", "invalid access token");
                }
            }
            match shared.store.register(&key, now) {
                RegisterOutcome::Created | RegisterOutcome::Existing => {
                    let corr = correlate::correlation_id(&key);
                    tracing::info!(%remote, correlation = %corr, "client registered");
                    json_reply(
                        200,
                        "OK",
                        &json!({
                            "correlation_id": corr,
                            "domain": shared.config.domain,
                            "boot": shared.store.boot(),
                        }),
                    )
                }
                RegisterOutcome::Full => {
                    error(507, "Insufficient Storage", "registration table is full")
                }
            }
        }
        ("GET", "poll") => {
            let after = query_param(head.query(), "after")
                .and_then(|a| a.parse::<u64>().ok())
                .unwrap_or(0);
            let boot = query_param(head.query(), "boot");
            match shared.store.poll(&key, after, boot, now) {
                Ok(answer) => {
                    let body = serde_json::to_value(&answer).unwrap_or_default();
                    json_reply(200, "OK", &body)
                }
                Err(PollError::Unknown) => error(404, "Not Found", "unknown client"),
            }
        }
        ("POST", "deregister") => {
            if shared.store.deregister(&key) {
                json_reply(200, "OK", &json!({ "ok": true }))
            } else {
                error(404, "Not Found", "unknown client")
            }
        }
        _ => error(400, "Bad Request", "unknown endpoint"),
    }
}
