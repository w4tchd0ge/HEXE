//! `cookie-flags` (plan §5, §17.3; low · firm, tentative for a cookie that
//! is not session-like by name but carries a random-looking value; key host
//! and cookie name): a cookie set without `Secure` (on HTTPS), `HttpOnly`
//! or `SameSite`, or with `SameSite=None` and no `Secure`. Deletion cookies
//! and low-entropy preference cookies are not reported.

use crate::findings::Severity;
use crate::net::Scheme;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// The check.
pub(super) fn check() -> Native {
    Native::new("cookie-flags", "Cookie without security flags", judge)
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response else {
        return Vec::new();
    };
    let https = input.target.scheme == Scheme::Https;
    let mut out = Vec::new();
    for c in util::set_cookies(resp) {
        if c.name.is_empty() || c.is_deletion() {
            continue;
        }
        let session = util::session_like(&c.name);
        if !session
            && (!util::high_entropy(c.value.as_bytes())
                || util::preference_value(c.value.as_bytes()))
        {
            continue;
        }
        let secure = c.has("secure");
        let mut missing = Vec::new();
        if https && !secure {
            missing.push("Secure");
        }
        if !c.has("httponly") {
            missing.push("HttpOnly");
        }
        match c.attr("samesite").map(|a| a.value.to_ascii_lowercase()) {
            None => missing.push("SameSite"),
            Some(v) if v == "none" && !secure => missing.push("Secure (SameSite=None)"),
            Some(_) => {}
        }
        if missing.is_empty() {
            continue;
        }
        let confidence = if session { 0.75 } else { 0.45 };
        out.push(
            PassiveHit::new(
                format!("Cookie `{}` without {}", c.name, missing.join(", ")),
                Severity::Low,
                confidence,
            )
            .detail(format!(
                "The cookie `{}` is set without {}.",
                c.name,
                missing.join(", ")
            ))
            .span(FindingSide::Response, c.line)
            .item(c.name.clone()),
        );
    }
    out
}
