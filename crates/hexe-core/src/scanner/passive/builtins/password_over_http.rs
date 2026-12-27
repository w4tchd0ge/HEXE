//! `password-over-http` (SR8 record
//! `docs/design/scanner/checks/password-over-http.md`; medium · certain, key
//! host + field): a request body with a password, sent over cleartext HTTP.
//! `password-in-get` covers a password in a URL and `basic-auth-over-http`
//! the `Authorization` header; this is the login form. A loopback target
//! has no network path to listen on and is quiet. The password is never
//! recorded.

use serde_json::Value;

use crate::findings::Severity;
use crate::http::Span;
use crate::net::Scheme;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::{util, MAX_KEYS_PER_ROW};
use super::{password_in_get::password_name, Native};

/// The largest JSON request body parsed.
const MAX_JSON: usize = 64 * 1024;

/// The check.
pub(super) fn check() -> Native {
    Native::new(
        "password-over-http",
        "Password sent over cleartext HTTP",
        judge,
    )
}

/// True for a target on this machine.
fn is_loopback(host: &str) -> bool {
    let h = host.trim_matches(['[', ']']).trim_end_matches('.');
    h.eq_ignore_ascii_case("localhost")
        || h.to_ascii_lowercase().ends_with(".localhost")
        || h.parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Starts of a name that asks for something to happen to a password. The
/// field may hold one, or be the button that was pressed.
const ACTIONS: &[&str] = &[
    "reset",
    "forgot",
    "forgotten",
    "change",
    "update",
    "set",
    "send",
    "show",
    "save",
    "request",
];

/// True when `value` could be the password typed into `name`: not a flag, a
/// mask or the label of a button (`reset_password=Send link`).
fn is_password(name: &str, value: &[u8]) -> bool {
    let action = name
        .split(['_', '-'])
        .next()
        .is_some_and(|w| ACTIONS.contains(&w));
    value.len() >= 4
        && value.iter().any(|b| *b != value[0])
        && !matches!(value, b"true" | b"false" | b"null")
        && !(action && value.iter().all(|b| b.is_ascii_alphabetic() || *b == b' '))
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    if input.target.scheme != Scheme::Http || is_loopback(&input.target.host) {
        return Vec::new();
    }
    let req = input.request;
    let mut found: Vec<(String, Span)> = Vec::new();
    for p in req.body_params() {
        if found.len() >= MAX_KEYS_PER_ROW {
            break;
        }
        let name = String::from_utf8_lossy(&util::percent_decode(req.span_bytes(p.name)))
            .to_ascii_lowercase();
        let Some(value) = p.value.filter(|_| password_name(&name)) else {
            continue;
        };
        if is_password(&name, &util::percent_decode(req.span_bytes(value)))
            && found.iter().all(|(n, _)| *n != name)
        {
            found.push((name, p.name));
        }
    }
    let body = req.body();
    if util::is_json(req) && body.len() <= MAX_JSON {
        if let Ok(doc) = serde_json::from_slice::<Value>(body) {
            let mut names = Vec::new();
            collect(&doc, &mut names);
            let base = req.body_span().start;
            for key in names {
                // The member's name is the evidence, never its value.
                let quoted = format!("\"{key}\"");
                let at = memchr::memmem::find(body, quoted.as_bytes()).unwrap_or(0);
                found.push((
                    key.to_ascii_lowercase(),
                    Span::new(base + at, base + (at + quoted.len()).min(body.len())),
                ));
            }
        }
    }
    found
        .into_iter()
        .map(|(name, span)| {
            PassiveHit::new(
                format!("Password `{name}` sent over cleartext HTTP"),
                Severity::Medium,
                0.9,
            )
            .detail(format!(
                "The request body carries `{name}` over plain HTTP: anyone on the path can read it. Serve the form and its target over HTTPS only. The value is not recorded."
            ))
            .span(FindingSide::Request, span)
            .item(name)
        })
        .collect()
}

/// Collects the names of the password members under `v` (depth bounded by
/// the parser, count by the runner's per-row key limit).
fn collect<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
    if out.len() >= MAX_KEYS_PER_ROW {
        return;
    }
    match v {
        Value::Array(items) => items.iter().for_each(|i| collect(i, out)),
        Value::Object(o) => {
            for (k, v) in o {
                match v {
                    Value::String(s) => {
                        let name = k.to_ascii_lowercase();
                        if out.len() < MAX_KEYS_PER_ROW
                            && !out.contains(&k.as_str())
                            && password_name(&name)
                            && is_password(&name, s.as_bytes())
                        {
                            out.push(k);
                        }
                    }
                    _ => collect(v, out),
                }
            }
        }
        _ => {}
    }
}
