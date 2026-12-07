//! `cacheable-sensitive` (plan §5; low · firm; key host + path template): a
//! response that a shared cache may store although it is personal — it
//! sets a cookie, or answers a request carrying `Authorization` or a
//! session cookie — because `Cache-Control` says `public` or `s-maxage`, or
//! there is no `Cache-Control` and `Expires` lies in the future.

use crate::findings::Severity;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// The check.
pub(super) fn check() -> Native {
    Native::new(
        "cacheable-sensitive",
        "Personal response is cacheable",
        judge,
    )
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response else {
        return Vec::new();
    };
    let sets_cookie = util::set_cookies(resp).iter().any(|c| !c.is_deletion());
    let auth = input.request.header("authorization").is_some();
    let session = input.request.cookies().iter().any(|c| {
        util::session_like(&String::from_utf8_lossy(
            input.request.span_bytes(c.pair.name),
        ))
    });
    if !(sets_cookie || auth || session) {
        return Vec::new();
    }
    let cc = util::lines(resp, "cache-control");
    let directives: Vec<String> = cc
        .iter()
        .flat_map(|l| {
            String::from_utf8_lossy(l.value)
                .split(',')
                .map(|d| d.trim().to_ascii_lowercase())
                .collect::<Vec<_>>()
        })
        .collect();
    let has = |name: &str| {
        directives
            .iter()
            .any(|d| d == name || d.starts_with(&format!("{name}=")))
    };
    let evidence = if has("private") || has("no-store") {
        return Vec::new();
    } else if has("public") || has("s-maxage") {
        cc.iter()
            .find(|l| {
                let v = String::from_utf8_lossy(l.value).to_ascii_lowercase();
                v.contains("public") || v.contains("s-maxage")
            })
            .map(|l| l.line)
    } else if cc.is_empty() {
        util::first(resp, "expires")
            .filter(|e| util::expires_in_future(e.value))
            .map(|e| e.line)
    } else {
        None
    };
    let Some(span) = evidence else {
        return Vec::new();
    };
    let why = if sets_cookie {
        "sets a cookie"
    } else if auth {
        "answers an authenticated request"
    } else {
        "answers a request with a session cookie"
    };
    vec![
        PassiveHit::new("Personal response is cacheable", Severity::Low, 0.75)
            .detail(format!(
            "The response {why} but lets a shared cache store it: another user may be served it."
        ))
            .span(FindingSide::Response, span)
            .per_path(),
    ]
}
