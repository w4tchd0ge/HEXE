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
//! | GET    | `health`      | `{"service","version","domain","features","oracle_responses"}` (no auth) |
//! | POST   | `register`    | `{"correlation_id","domain","boot"}`             |
//! | GET    | `poll?after=N&boot=B` | [`PollAnswer`](crate::store::PollAnswer) |
//! | POST   | `deregister`  | `{"ok":true}`                                    |
//! | GET    | `responses`   | the client's list of [custom responses](crate::responses) and its `ETag` |
//! | PUT    | `responses`   | the same after replacing it; needs `If-Match`, and the token when there is one |
//!
//! Errors are `{"error": "…"}` with 400 (bad request), 401 (no/bad key or
//! token), 403 (cleartext), 404 (`unknown client`: register again), 429
//! (rate limited) or 507 (registration table full). Those of `responses`
//! also have a `code` and, where there is more to say, `details`.

use std::net::SocketAddr;
use std::time::SystemTime;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::json;

use crate::config::CustomResponses;
use crate::correlate::{self, KEY_LEN};
use crate::http::{response, response_with, Head, Read};
use crate::responses::{Refused, Responses, FEATURE};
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

/// An error of the `responses` endpoint: `code` is what a program acts on.
fn refuse(
    status: u16,
    reason: &str,
    code: &str,
    message: &str,
    details: serde_json::Value,
) -> Vec<u8> {
    let body = json!({ "error": message, "code": code, "details": details });
    json_reply(status, reason, &body)
}

/// Whether `head` carries the access token, if this server has one.
fn token_ok(shared: &Shared, head: &Head) -> bool {
    shared.config.api_token.as_ref().is_none_or(|expected| {
        let given = head.header(TOKEN_HEADER).unwrap_or_default();
        correlate::ct_eq_bytes(given, expected.as_bytes())
    })
}

/// The endpoint `head` asks for.
fn endpoint(head: &Head) -> &str {
    head.path().get(PREFIX.len()..).unwrap_or_default()
}

/// How much of a request to the API is read: the list of a registered client
/// may be larger than a captured request. Its token is checked later, so
/// that a wrong one gets an answer and not a reset connection.
pub fn request_cap(shared: &Shared, head: &Head) -> usize {
    let own = shared.config.limits.max_http_request_bytes;
    match &shared.responses {
        Some(responses)
            if head.method == "PUT"
                && endpoint(head) == "responses"
                && bearer_key(head)
                    .is_some_and(|key| shared.store.client(&key, SystemTime::now()).is_some()) =>
        {
            own.max(head.end.saturating_add(responses.limits().client_bytes))
        }
        _ => own,
    }
}

/// The version an `If-Match: "<n>"` names.
fn if_match(value: &[u8]) -> Option<u64> {
    let value = std::str::from_utf8(value).ok()?;
    let number = value.strip_prefix('"')?.strip_suffix('"')?;
    let digits = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| number.parse().ok())?
}

/// `client`'s list with its version as `ETag`.
fn list_reply(responses: &Responses, client: &str) -> Vec<u8> {
    let (json, version) = responses.document(client);
    let etag = format!("ETag: \"{version}\"\r\n");
    response_with(200, "OK", "application/json", &etag, &json)
}

/// `PUT responses`: replaces `client`'s list.
fn replace_list(
    shared: &Shared,
    responses: &Responses,
    client: &str,
    head: &Head,
    read: &Read,
) -> Vec<u8> {
    if !token_ok(shared, head) {
        return refuse(
            401,
            "Unauthorized",
            "invalid_token",
            "saving a response needs the server's access token",
            json!(null),
        );
    }
    let Some(value) = head.header("if-match") else {
        return refuse(
            428,
            "Precondition Required",
            "precondition_required",
            "If-Match with the version you read is missing",
            json!(null),
        );
    };
    let Some(expected) = if_match(value) else {
        return refuse(
            400,
            "Bad Request",
            "invalid_if_match",
            "If-Match must be one quoted version, like \"3\"",
            json!(null),
        );
    };
    let cap = responses.limits().client_bytes;
    let too_large = |limit: &str, cap: usize, rule: Option<usize>| {
        let mut details = json!({ "limit": limit, "cap": cap });
        if let Some(rule) = rule {
            details["rule_index"] = json!(rule);
        }
        refuse(
            413,
            "Payload Too Large",
            "payload_too_large",
            &format!("larger than {limit} = {cap} bytes"),
            details,
        )
    };
    if head.header("content-length").is_none() {
        return refuse(
            411,
            "Length Required",
            "length_required",
            "send the list with a Content-Length",
            json!(null),
        );
    }
    let body = read.raw.get(head.end..).unwrap_or_default();
    if read.truncated {
        // Cut at the cap, or the client went away: then nobody reads this.
        return too_large("max_client_bytes", cap, None);
    }
    match responses.replace(client, expected, body, SystemTime::now()) {
        Ok(()) => {
            tracing::info!(correlation = %client, "custom responses changed");
            list_reply(responses, client)
        }
        Err(Refused::Malformed) => refuse(
            400,
            "Bad Request",
            "invalid_json",
            "the body is not JSON",
            json!(null),
        ),
        Err(Refused::Invalid {
            rule,
            field,
            reason,
        }) => refuse(
            422,
            "Unprocessable Entity",
            "invalid_request",
            &format!("{field} {reason}"),
            json!({ "rule_index": rule, "field": field, "reason": reason }),
        ),
        Err(Refused::Limit { limit, cap, rule }) => {
            if matches!(limit, "max_body_bytes" | "max_client_bytes") {
                return too_large(limit, cap, rule);
            }
            refuse(
                507,
                "Insufficient Storage",
                "quota_exceeded",
                &format!("more than {limit} = {cap}"),
                json!({ "limit": limit, "cap": cap }),
            )
        }
        Err(Refused::Conflict { current }) => {
            let body = json!({
                "error": "the list was changed since it was read",
                "code": "version_conflict",
                "details": { "version": current },
            });
            let json = serde_json::to_vec(&body).unwrap_or_default();
            let etag = format!("ETag: \"{current}\"\r\n");
            response_with(409, "Conflict", "application/json", &etag, &json)
        }
        Err(Refused::Storage) => refuse(
            500,
            "Internal Server Error",
            "storage",
            "the server could not store it",
            json!(null),
        ),
    }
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

/// Answers one API request, `read` with its `head`.
pub async fn handle(
    shared: &Shared,
    head: &Head,
    read: &Read,
    remote: SocketAddr,
    tls: bool,
) -> Vec<u8> {
    if !shared.api_limit.allow(remote.ip()) {
        return error(429, "Too Many Requests", "rate limited");
    }
    let endpoint = endpoint(head);
    if endpoint == "health" && head.method == "GET" {
        let (features, enabled, why) = match shared.config.responses {
            CustomResponses::On(_) => (json!([FEATURE]), true, None),
            CustomResponses::SwitchedOff => (json!([]), false, Some("switched_off")),
            CustomResponses::NoAccessToken => (json!([]), false, Some("no_access_token")),
        };
        return json_reply(
            200,
            "OK",
            &json!({
                "service": "hexe-oracle",
                "version": env!("CARGO_PKG_VERSION"),
                "domain": shared.config.domain,
                "features": features,
                // Why the feature is not in the list, for this server only.
                "oracle_responses": { "enabled": enabled, "why": why },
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
            if !token_ok(shared, head) {
                return error(401, "Unauthorized", "invalid access token");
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
                if let Some(responses) = &shared.responses {
                    responses.forget(&correlate::correlation_id(&key));
                }
                json_reply(200, "OK", &json!({ "ok": true }))
            } else {
                error(404, "Not Found", "unknown client")
            }
        }
        ("GET" | "PUT", "responses") => {
            let Some(client) = shared.store.client(&key, now) else {
                return error(404, "Not Found", "unknown client");
            };
            let Some(responses) = &shared.responses else {
                return refuse(
                    403,
                    "Forbidden",
                    "responses_off",
                    "custom responses are switched off on this server",
                    json!(null),
                );
            };
            if head.method == "GET" {
                list_reply(responses, &client)
            } else {
                replace_list(shared, responses, &client, head, read)
            }
        }
        _ => error(400, "Bad Request", "unknown endpoint"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn if_match_is_one_quoted_version() {
        assert_eq!(if_match(b"\"0\""), Some(0));
        assert_eq!(if_match(b"\"17\""), Some(17));
        for bad in [
            &b"3"[..],
            b"\"\"",
            b"*",
            b"W/\"3\"",
            b"\"3\", \"4\"",
            b"\"-1\"",
            b"\"+1\"",
            b"\"99999999999999999999\"",
            b"\"",
            b"\xff",
            b"",
        ] {
            assert_eq!(if_match(bad), None, "{bad:?}");
        }
    }
}
