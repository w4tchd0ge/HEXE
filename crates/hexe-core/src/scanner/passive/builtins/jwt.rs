//! The JWT checks (plan §5): `jwt-in-query` (low · certain; a JWT in a
//! query string, of the request or of a redirect's `Location`) and
//! `jwt-weak-claims` (medium for `alg: none`, else low · certain; key host +
//! issuer: an observed JWT with `alg: none`, no `exp`, or a lifetime over 30
//! days). A token must decode to a JSON header with an `alg` and three
//! parts; a JWE (five parts) and dotted non-JWT strings are skipped.

use std::sync::OnceLock;

use base64::Engine as _;
use regex::bytes::Regex;

use crate::findings::Severity;
use crate::http::{HttpMessage, Span};
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// Longest lifetime (`exp − iat`) not reported: 30 days.
const MAX_LIFETIME: i64 = 30 * 86_400;

/// `jwt-in-query`.
pub(super) fn in_query() -> Native {
    Native::new("jwt-in-query", "JWT in a URL", judge_query)
}

/// `jwt-weak-claims`.
pub(super) fn weak_claims() -> Native {
    Native::new("jwt-weak-claims", "JWT with weak claims", judge_claims)
}

fn token_re() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"eyJ[A-Za-z0-9_-]{4,4096}\.[A-Za-z0-9_-]{2,}\.[A-Za-z0-9_-]{0,2048}").ok()
    })
    .as_ref()
}

/// A decoded JWS.
struct Jwt {
    alg: String,
    claims: serde_json::Map<String, serde_json::Value>,
}

fn b64(part: &[u8]) -> Option<Vec<u8>> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(part.strip_suffix(b"=").unwrap_or(part))
        .ok()
}

/// Decodes the token at `m` in `hay` (`None`: not a JWS).
fn decode(hay: &[u8], start: usize, end: usize) -> Option<Jwt> {
    // A JWE has five parts: the match stopped at its third dot.
    if hay.get(end) == Some(&b'.') {
        return None;
    }
    let token = hay.get(start..end)?;
    let mut parts = token.split(|b| *b == b'.');
    let header: serde_json::Value = serde_json::from_slice(&b64(parts.next()?)?).ok()?;
    let header = header.as_object()?;
    if header.contains_key("enc") {
        return None;
    }
    let alg = header.get("alg")?.as_str()?.to_owned();
    let claims: serde_json::Value = serde_json::from_slice(&b64(parts.next()?)?).ok()?;
    Some(Jwt {
        alg,
        claims: claims.as_object()?.clone(),
    })
}

/// Every JWS in `hay` (at `base`).
fn tokens(hay: &[u8], base: usize) -> Vec<(Jwt, Span)> {
    let Some(re) = token_re() else {
        return Vec::new();
    };
    re.find_iter(hay)
        .take(16)
        .filter_map(|m| {
            decode(hay, m.start(), m.end())
                .map(|j| (j, Span::new(base + m.start(), base + m.end())))
        })
        .collect()
}

/// True when `value` holds a JWS.
pub(super) fn holds_token(value: &[u8]) -> bool {
    !tokens(value, 0).is_empty()
}

fn judge_query(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let mut found: Vec<(FindingSide, Span)> = Vec::new();
    for p in util::request_query(input.request) {
        let value = input.request.span_bytes(p.value_span);
        for (_, span) in tokens(value, p.value_span.start) {
            found.push((FindingSide::Request, span));
        }
    }
    if let Some(resp) = input.response {
        for l in util::lines(resp, "location") {
            if let Some((q, off)) = util::query_of(l.value) {
                for (_, span) in tokens(q, l.value_span.start + off) {
                    found.push((FindingSide::Response, span));
                }
            }
        }
    }
    let Some((side, span)) = found.first().copied() else {
        return Vec::new();
    };
    vec![PassiveHit::new("JWT in a URL", Severity::Low, 0.95)
        .detail("A bearer token travels in a query string, where logs, histories and Referer headers keep it.")
        .span(side, span)]
}

/// Where a message's tokens may be: its header values and (capped) body.
fn message_tokens(msg: &HttpMessage) -> Vec<(Jwt, Span)> {
    let mut out = Vec::new();
    if let Some(line) = msg.request_line() {
        if let Some(t) = line.target {
            out.extend(tokens(msg.span_bytes(t), t.start));
        }
    }
    for h in msg.headers() {
        out.extend(tokens(msg.span_bytes(h.value), h.value.start));
    }
    let (body, base) = util::body(msg);
    out.extend(tokens(body, base));
    out
}

fn judge_claims(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let mut found: Vec<(Jwt, FindingSide, Span)> = message_tokens(input.request)
        .into_iter()
        .map(|(j, s)| (j, FindingSide::Request, s))
        .collect();
    if let Some(resp) = input.response {
        found.extend(
            message_tokens(resp)
                .into_iter()
                .map(|(j, s)| (j, FindingSide::Response, s)),
        );
    }
    let mut out: Vec<PassiveHit> = Vec::new();
    for (jwt, side, span) in found {
        let num = |k: &str| jwt.claims.get(k).and_then(serde_json::Value::as_i64);
        let (problem, severity) = if jwt.alg.eq_ignore_ascii_case("none") {
            ("is unsigned (`alg: none`)".to_owned(), Severity::Medium)
        } else if num("exp").is_none() {
            ("never expires (no `exp`)".to_owned(), Severity::Low)
        } else if let (Some(exp), Some(iat)) = (num("exp"), num("iat")) {
            let days = exp.saturating_sub(iat) / 86_400;
            if exp.saturating_sub(iat) > MAX_LIFETIME {
                (format!("lives {days} days"), Severity::Low)
            } else {
                continue;
            }
        } else {
            continue;
        };
        let issuer = jwt
            .claims
            .get("iss")
            .and_then(serde_json::Value::as_str)
            .map_or_else(|| "-".to_owned(), |s| s.chars().take(64).collect());
        if out
            .iter()
            .any(|h| h.item.as_deref() == Some(issuer.as_str()))
        {
            continue;
        }
        out.push(
            PassiveHit::new(format!("JWT {problem}"), severity, 0.95)
                .detail(format!("An observed JWT (issuer `{issuer}`) {problem}."))
                .span(side, span)
                .item(issuer),
        );
    }
    out
}
