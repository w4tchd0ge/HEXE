//! `cookie-prefix-violation` (plan §5; low · certain): a `__Host-` cookie
//! with a `Domain`, a path other than `/` or no `Secure`, or a `__Secure-`
//! cookie without `Secure` (browsers match the prefixes case-insensitively
//! and refuse such cookies, so the application's protection is not there).

use crate::findings::Severity;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// The check.
pub(super) fn check() -> Native {
    Native::new(
        "cookie-prefix-violation",
        "Cookie prefix rules broken",
        judge,
    )
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for c in util::set_cookies(resp) {
        let lower = c.name.to_ascii_lowercase();
        let secure = c.has("secure");
        let mut broken = Vec::new();
        if lower.starts_with("__host-") {
            if !secure {
                broken.push("no Secure");
            }
            if c.has("domain") {
                broken.push("a Domain");
            }
            if c.attr("path").is_none_or(|p| p.value.trim() != "/") {
                broken.push("a Path other than /");
            }
        } else if lower.starts_with("__secure-") && !secure {
            broken.push("no Secure");
        } else {
            continue;
        }
        if broken.is_empty() {
            continue;
        }
        out.push(
            PassiveHit::new(
                format!("Cookie `{}` breaks its prefix rules", c.name),
                Severity::Low,
                0.95,
            )
            .detail(format!(
                "`{}` is set with {}; browsers refuse it.",
                c.name,
                broken.join(", ")
            ))
            .span(FindingSide::Response, c.line)
            .item(c.name.clone()),
        );
    }
    out
}
