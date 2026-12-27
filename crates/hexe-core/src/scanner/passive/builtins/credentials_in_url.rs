//! `credentials-in-url` (plan §5, §17.2; medium · firm; key host +
//! parameter): a credential in a URL — `user:pass@` in the request target,
//! or a query parameter named like a password, key, token or session with a
//! value — in the request line or in a `Referer`. URLs end up in logs,
//! histories and Referer headers. A parameter named just `token` may be a
//! CSRF token on a GET form, so it is reported tentative. A secret-looking
//! value in the `Referer` of a request to another host is reported once, by
//! `referer-leakage`. A `Referer` that names a page out of scope is not read:
//! that URL is another site's (SCANNER-1).

use crate::findings::Severity;
use crate::http::Span;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::{referer_leakage, Native};

/// The check.
pub(super) fn check() -> Native {
    Native::new("credentials-in-url", "Credentials in a URL", judge)
}

/// Parameter names that carry a credential (compared decoded, lower case).
pub(super) const NAMES: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "pass",
    "secret",
    "client_secret",
    "api_key",
    "apikey",
    "api-key",
    "access_key",
    "access_token",
    "refresh_token",
    "auth_token",
    "id_token",
    "token",
    "session",
    "sessionid",
    "session_id",
    "sid",
    "auth",
];

/// A credential-named pair of `query` (spans absolute via `base`).
fn credential_pairs(query: &[util::Pair], base: usize) -> Vec<(String, Span)> {
    query
        .iter()
        .filter(|p| !p.value.is_empty())
        .filter_map(|p| {
            let name = String::from_utf8_lossy(&util::percent_decode(&p.name)).to_ascii_lowercase();
            NAMES
                .contains(&name.as_str())
                .then(|| (name, Span::new(base + p.span.start, base + p.span.end)))
        })
        .collect()
}

fn hit(name: &str, side: FindingSide, span: Span, where_: &str) -> PassiveHit {
    let confidence = if name == "token" { 0.45 } else { 0.75 };
    PassiveHit::new(
        format!("Credential `{name}` in a URL"),
        Severity::Medium,
        confidence,
    )
    .detail(format!(
        "The {where_} carries `{name}` with a value; URLs are logged, kept in histories and sent on in Referer headers."
    ))
    .span(side, span)
    .item(name.to_owned())
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let req = input.request;
    let mut out = Vec::new();
    if let Some(line) = req.request_line() {
        if let Some(target) = line.target {
            let t = req.span_bytes(target);
            // `scheme://user:pass@host` in an absolute-form target.
            if let Some(rest) = t.windows(3).position(|w| w == b"://").map(|i| i + 3) {
                let auth_end = t[rest..]
                    .iter()
                    .position(|b| matches!(b, b'/' | b'?' | b'#'))
                    .map_or(t.len(), |i| rest + i);
                if let Some(at) = t[rest..auth_end].iter().rposition(|b| *b == b'@') {
                    let info = &t[rest..rest + at];
                    if info.contains(&b':') && !info.ends_with(b":") {
                        let span = Span::new(target.start + rest, target.start + rest + at + 1);
                        out.push(hit("userinfo", FindingSide::Request, span, "request URL"));
                    }
                }
            }
        }
    }
    for (name, span) in credential_pairs(&util::request_query(req), 0) {
        out.push(hit(&name, FindingSide::Request, span, "request URL"));
    }
    // A secret the Referer carries to another host is `referer-leakage`'s.
    let leaked = referer_leakage::leaks(input);
    for r in util::lines(req, "referer") {
        if input.names_page_out_of_scope(r.value) {
            continue;
        }
        if let Some((q, off)) = util::query_of(r.value) {
            let base = r.value_span.start + off;
            for (name, span) in credential_pairs(&util::pairs(q), base) {
                if leaked.iter().any(|l| l.name == name) {
                    continue;
                }
                out.push(hit(&name, FindingSide::Request, span, "Referer URL"));
            }
        }
    }
    out
}
