//! `cookie-domain-broad` (plan §5; info · firm; key host + cookie name): a
//! cookie whose `Domain` is a parent of the host that set it, so every
//! other host under that domain receives it.

use crate::findings::Severity;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// The check.
pub(super) fn check() -> Native {
    Native::new(
        "cookie-domain-broad",
        "Cookie scoped to a parent domain",
        judge,
    )
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response else {
        return Vec::new();
    };
    let host = input.target.host.trim_end_matches('.').to_ascii_lowercase();
    let mut out = Vec::new();
    for c in util::set_cookies(resp) {
        if c.name.is_empty() || c.is_deletion() {
            continue;
        }
        let Some(attr) = c.attr("domain") else {
            continue;
        };
        let domain = attr
            .value
            .trim()
            .trim_start_matches('.')
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if domain.is_empty() || !domain.contains('.') || domain == host {
            continue;
        }
        if !host.ends_with(&format!(".{domain}")) {
            continue;
        }
        out.push(
            PassiveHit::new(
                format!("Cookie `{}` scoped to {domain}", c.name),
                Severity::Info,
                0.75,
            )
            .detail(format!(
                "`{host}` sets `{}` for the whole of `{domain}`: every host under it receives the cookie.",
                c.name
            ))
            .span(FindingSide::Response, attr.span)
            .item(c.name.clone()),
        );
    }
    out
}
