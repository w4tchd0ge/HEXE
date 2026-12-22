//! `cookie-sent-over-http` (SR5 record
//! `docs/design/scanner/checks/cookie-sent-over-http.md`; low · certain,
//! key host + cookie name): a cookie with a non-empty value travelling over
//! cleartext HTTP — `Set-Cookie` on an observed http:// response or
//! `Cookie` on an observed http:// request. Deletion cookies (empty value,
//! Max-Age ≤ 0, Expires in the past) are inconclusive and stay quiet. The
//! value is never recorded: only the name and the fact of cleartext
//! transmission reach the issue.

use crate::findings::Severity;
use crate::http::Span;
use crate::net::Scheme;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// The check.
pub(super) fn check() -> Native {
    Native::new(
        "cookie-sent-over-http",
        "Cookie sent over cleartext HTTP",
        judge,
    )
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    // The target always carries a scheme, so the record's "unknown scheme"
    // inconclusive case cannot occur here; HTTPS exchanges are quiet.
    if input.target.scheme != Scheme::Http {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Some(resp) = input.response {
        for c in util::set_cookies(resp) {
            if c.name.is_empty() || c.is_deletion() {
                continue;
            }
            out.push(hit(&c.name, FindingSide::Response, c.line, "Set-Cookie"));
        }
    }
    let req = input.request;
    for c in req.cookies() {
        let name = String::from_utf8_lossy(req.span_bytes(c.pair.name));
        let has_value = c.pair.value.is_some_and(|v| !req.span_bytes(v).is_empty());
        if name.is_empty() || !has_value {
            continue;
        }
        let line = req
            .headers()
            .get(c.header_index)
            .map_or(c.pair.span, |h| h.line);
        out.push(hit(&name, FindingSide::Request, line, "Cookie"));
    }
    out
}

/// One hit: the name and the fact of cleartext transmission, never the value.
fn hit(name: &str, side: FindingSide, line: Span, header: &str) -> PassiveHit {
    PassiveHit::new(
        format!("Cookie `{name}` sent over cleartext HTTP"),
        Severity::Low,
        0.95,
    )
    .detail(format!(
        "The cookie `{name}` travels over plain HTTP in the {header} header; anyone on the path can read it. The value is not recorded."
    ))
    .span(side, line)
    .item(name.to_owned())
}
