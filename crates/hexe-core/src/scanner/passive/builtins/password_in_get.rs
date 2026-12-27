//! `password-in-get` (plan §5; medium · firm; key host + parameter): a GET
//! request with a password in its query — a parameter named like a
//! password, a field a GET form on the host marks `type=password`, or a
//! `"password"` member of JSON carried in a query value. Empty values and
//! names like `password_policy` are skipped; the password is never in the
//! issue's text.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock, PoisonError};

use regex::bytes::Regex;

use crate::findings::Severity;
use crate::http::Span;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// The most learned password field names (host, name) kept.
const MAX_FIELDS: usize = 4096;

/// The check (learns password fields from the forms it sees).
pub(super) fn check() -> Native {
    let learned: Mutex<HashSet<(String, String)>> = Mutex::new(HashSet::new());
    Native::new(
        "password-in-get",
        "Password in a GET request",
        move |input| judge(input, &learned),
    )
}

/// Names that hold a password.
pub(super) fn password_name(name: &str) -> bool {
    matches!(
        name,
        "password" | "passwd" | "pwd" | "pass" | "passphrase" | "passcode"
    ) || name.ends_with("_password")
        || name.ends_with("-password")
        || name.ends_with("_passwd")
        || (name.starts_with("password") && name[8..].bytes().all(|b| b.is_ascii_digit()))
}

fn input_re() -> Option<&'static (Regex, Regex, Regex)> {
    static RE: OnceLock<Option<(Regex, Regex, Regex)>> = OnceLock::new();
    RE.get_or_init(|| {
        Some((
            Regex::new(r"(?i)<input\b[^>]*>").ok()?,
            Regex::new(r#"(?i)\btype\s*=\s*["']?password\b"#).ok()?,
            Regex::new(r#"(?i)\bname\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>"']+))"#).ok()?,
        ))
    })
    .as_ref()
}

/// Learns the password fields of `input`'s HTML response.
fn learn(input: &PassiveInput<'_>, learned: &Mutex<HashSet<(String, String)>>) {
    let Some(resp) = input.response else {
        return;
    };
    if !util::is_html(resp) {
        return;
    }
    let Some((tag, ty, name)) = input_re() else {
        return;
    };
    let (body, _) = util::body(resp);
    let host = input.target.host.to_ascii_lowercase();
    let mut set = learned.lock().unwrap_or_else(PoisonError::into_inner);
    for m in tag.find_iter(body).take(512) {
        let t = m.as_bytes();
        if !ty.is_match(t) {
            continue;
        }
        let Some(c) = name.captures(t) else {
            continue;
        };
        let Some(n) = c.get(1).or(c.get(2)).or(c.get(3)) else {
            continue;
        };
        if set.len() < MAX_FIELDS {
            set.insert((
                host.clone(),
                String::from_utf8_lossy(n.as_bytes()).to_ascii_lowercase(),
            ));
        }
    }
}

/// True when a decoded query value is JSON with a non-empty `"password"`.
fn json_password(value: &[u8]) -> bool {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(value) else {
        return false;
    };
    let Some(obj) = v.as_object() else {
        return false;
    };
    obj.iter().any(|(k, v)| {
        password_name(&k.to_ascii_lowercase()) && v.as_str().is_some_and(|s| !s.is_empty())
    })
}

fn judge(input: &PassiveInput<'_>, learned: &Mutex<HashSet<(String, String)>>) -> Vec<PassiveHit> {
    learn(input, learned);
    if !input
        .request
        .method()
        .is_some_and(|m| m.eq_ignore_ascii_case(b"GET"))
    {
        return Vec::new();
    }
    let host = input.target.host.to_ascii_lowercase();
    let mut out = Vec::new();
    for p in util::request_query(input.request) {
        if p.value.is_empty() {
            continue;
        }
        let name = String::from_utf8_lossy(&util::percent_decode(&p.name)).to_ascii_lowercase();
        let named = password_name(&name)
            || learned
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(&(host.clone(), name.clone()));
        let json = !named && json_password(&util::percent_decode(&p.value));
        if !named && !json {
            continue;
        }
        let span = if json {
            p.span
        } else {
            // The name and `=`: the value itself stays out of the evidence.
            Span::new(p.span.start, p.value_span.start)
        };
        out.push(
            PassiveHit::new(
                format!("Password in a GET request (`{name}`)"),
                Severity::Medium,
                0.75,
            )
            .detail(format!(
                "The query parameter `{name}` carries a password: URLs are logged and kept in histories."
            ))
            .span(FindingSide::Request, span)
            .item(name),
        );
    }
    out
}
