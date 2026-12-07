//! `form-without-csrf-token` (plan §5, §17.6; info · tentative; key host +
//! form action): an HTML `<form method=post>` with no hidden field named
//! like an anti-CSRF token (in any attribute order, quoted or not), on a
//! response that does not set a `SameSite=Strict/Lax` session cookie.

use std::sync::OnceLock;

use regex::bytes::Regex;

use crate::findings::Severity;
use crate::http::Span;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// The most forms judged per page.
const MAX_FORMS: usize = 64;

/// The check.
pub(super) fn check() -> Native {
    Native::new(
        "form-without-csrf-token",
        "Form without an anti-CSRF token",
        judge,
    )
}

/// Words a token field's name contains.
const TOKEN_WORDS: &[&str] = &[
    "csrf",
    "xsrf",
    "token",
    "authenticity",
    "requestverification",
    "nonce",
    "__viewstate",
];

struct Patterns {
    form: Regex,
    end: Regex,
    input: Regex,
    attr: Regex,
}

fn patterns() -> Option<&'static Patterns> {
    static RE: OnceLock<Option<Patterns>> = OnceLock::new();
    RE.get_or_init(|| {
        Some(Patterns {
            form: Regex::new(r"(?i)<form(?:\s[^>]*)?>").ok()?,
            end: Regex::new(r"(?i)</form\s*>").ok()?,
            input: Regex::new(r"(?i)<input\b[^>]*>").ok()?,
            attr: Regex::new(
                r#"(?i)([a-z_:][-a-z0-9_:.]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>"'`=<]+))"#,
            )
            .ok()?,
        })
    })
    .as_ref()
}

/// A tag's attribute `name` (lower-cased name), if set.
fn attr(p: &Patterns, tag: &[u8], name: &str) -> Option<String> {
    p.attr.captures_iter(tag).find_map(|c| {
        let n = c.get(1)?;
        if !n.as_bytes().eq_ignore_ascii_case(name.as_bytes()) {
            return None;
        }
        let v = c.get(2).or(c.get(3)).or(c.get(4))?;
        Some(String::from_utf8_lossy(v.as_bytes()).into_owned())
    })
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response else {
        return Vec::new();
    };
    if !util::is_html(resp) {
        return Vec::new();
    }
    let Some(p) = patterns() else {
        return Vec::new();
    };
    let samesite_session = util::set_cookies(resp).iter().any(|c| {
        util::session_like(&c.name)
            && c.attr("samesite").is_some_and(|a| {
                let v = a.value.to_ascii_lowercase();
                v == "strict" || v == "lax"
            })
    });
    if samesite_session {
        return Vec::new();
    }
    let (body, base) = util::body(resp);
    let mut out: Vec<PassiveHit> = Vec::new();
    for m in p.form.find_iter(body).take(MAX_FORMS) {
        let tag = m.as_bytes();
        let post = attr(p, tag, "method").is_some_and(|v| v.trim().eq_ignore_ascii_case("post"));
        if !post {
            continue;
        }
        let rest = &body[m.end()..];
        let inner_end = p.end.find(rest).map_or(rest.len(), |e| e.start());
        let inner = &rest[..inner_end];
        let has_token = p.input.find_iter(inner).any(|i| {
            let t = i.as_bytes();
            let hidden = attr(p, t, "type").is_some_and(|v| v.eq_ignore_ascii_case("hidden"));
            let name = attr(p, t, "name").unwrap_or_default().to_ascii_lowercase();
            hidden && !name.is_empty() && TOKEN_WORDS.iter().any(|w| name.contains(w))
        });
        if has_token {
            continue;
        }
        let action = attr(p, tag, "action").unwrap_or_default();
        let action: String = action.chars().take(128).collect();
        if out
            .iter()
            .any(|h| h.item.as_deref() == Some(action.as_str()))
        {
            continue;
        }
        out.push(
            PassiveHit::new("Form without an anti-CSRF token", Severity::Info, 0.4)
                .detail(format!(
                    "A POST form (action `{action}`) has no hidden anti-CSRF token field, and the page sets no SameSite=Strict/Lax session cookie."
                ))
                .span(
                    FindingSide::Response,
                    Span::new(base + m.start(), base + m.end()),
                )
                .item(action),
        );
    }
    out
}
