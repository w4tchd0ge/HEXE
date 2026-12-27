//! `mixed-content-observed` (SR5 record
//! `docs/design/scanner/checks/mixed-content-observed.md`; low, key
//! host + path): mixed content observed in traffic, judged from observed
//! bytes only — never a request. Two cases:
//!
//! - an HTTPS HTML page (not a redirect) whose markup loads a subresource
//!   over plain HTTP: `src` of script/img/iframe/media, `srcset`,
//!   `object data`, `video poster`, `link href` with a fetching `rel`
//!   (stylesheet, icon, preload, …) and `form action` (the record's
//!   reference contexts), confidence 0.9. `a`/`area href` is navigation,
//!   not mixed content; comments and raw text (inline scripts, prose) are
//!   skipped; a protocol-relative `//host` URL inherits HTTPS; or
//! - a plain-HTTP request whose `Referer` page was served over HTTPS
//!   (the G8 pair context, parsed by the same [`Referrer`] reader),
//!   confidence 0.7 — a top-level navigation cannot be told from a
//!   subresource passively, hence firm, not certain.
//!
//! URLs are recorded as paths with query values masked; the referrer
//! scheme unknown (relative or non-http(s) value) is inconclusive and
//! quiet, as is a body cut before any reference. Duplicate `Referer`
//! lines take the first, consistent with the other checks. Severity: the
//! record states none; low, like the sibling cleartext checks
//! (`http-no-https-redirect`, `cookie-sent-over-http`), because current
//! browsers block active and upgrade passive mixed content.

use std::ops::ControlFlow;

use crate::findings::Severity;
use crate::http::Span;
use crate::net::Scheme;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::{util, Referrer};
use super::{markup, Native};

/// The check.
pub(super) fn check() -> Native {
    Native::new("mixed-content-observed", "Mixed content observed", judge)
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    match input.target.scheme {
        Scheme::Https => judge_page(input),
        Scheme::Http => judge_request(input),
    }
}

/// Case A: an HTTPS page referencing a cleartext subresource.
fn judge_page(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response else {
        return Vec::new();
    };
    // A redirect or informational body is never rendered as a page, and
    // 204/304 carry none.
    if resp
        .status_code()
        .is_some_and(|s| s < 200 || (300..400).contains(&s))
        || !util::is_html(resp)
    {
        return Vec::new();
    }
    let (body, base) = util::body(resp);
    let Some(r) = find_cleartext_ref(body) else {
        return Vec::new();
    };
    let tag = String::from_utf8_lossy(&body[r.tag.0..r.tag.1]).to_ascii_lowercase();
    let attr = String::from_utf8_lossy(&body[r.attr.0..r.attr.1]).to_ascii_lowercase();
    let path = url_path(&body[r.url.0..r.url.1]);
    vec![
        PassiveHit::new("Mixed content observed", Severity::Low, 0.9)
            .detail(format!(
                "The HTTPS page loads a subresource over plain HTTP (<{tag} {attr}>): {path} (query masked). Active content (scripts, iframes, stylesheets) lets a network attacker alter the secure page; passive content (images, media) leaks behaviour. Current browsers block or upgrade most of it, hence low."
            ))
            .span(
                FindingSide::Response,
                Span::new(base + r.attr.0, base + r.url.1),
            )
            .per_path(),
    ]
}

/// Case B: a plain-HTTP request whose Referer page was HTTPS.
fn judge_request(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    // The first Referer line wins, consistent with the other checks.
    let Some(h) = util::first(input.request, "referer") else {
        return Vec::new();
    };
    let value = h.value.trim_ascii();
    if !Referrer::from_value(value).is_secure() {
        // No referrer, a relative value, or a non-https scheme: the
        // referring page's scheme is unknown — inconclusive, quiet.
        return Vec::new();
    }
    let path = url_path(value);
    vec![
        PassiveHit::new("Mixed content observed", Severity::Low, 0.7)
            .detail(format!(
                "The request travelled over plain HTTP although its Referer page was served over HTTPS ({path}, query masked). A subresource loaded this way can be read or altered by anyone on the path; a top-level navigation cannot be distinguished from one passively."
            ))
            .span(FindingSide::Request, h.line)
            .per_path(),
    ]
}

/// The path of an absolute URL value, query and fragment masked; `/` when
/// the URL names no path. Panic-free on arbitrary bytes.
fn url_path(url: &[u8]) -> String {
    let after_scheme = url.iter().position(|b| *b == b'/').and_then(|first| {
        // skip "//" of the scheme, then the authority
        let rest = &url[first..];
        if rest.len() >= 2 && rest[1] == b'/' {
            let authority = &rest[2..];
            authority
                .iter()
                .position(|b| *b == b'/')
                .map(|p| &authority[p..])
        } else {
            None
        }
    });
    let Some(path) = after_scheme else {
        return "/".to_owned();
    };
    let end = path
        .iter()
        .position(|b| *b == b'?' || *b == b'#')
        .unwrap_or(path.len());
    let path = &path[..end];
    if path.is_empty() {
        "/".to_owned()
    } else {
        String::from_utf8_lossy(path).into_owned()
    }
}

/// Byte ranges into the body of one cleartext subresource reference.
struct Ref {
    tag: (usize, usize),
    attr: (usize, usize),
    url: (usize, usize),
}

/// `link rel` tokens that make the browser fetch the `href` as a
/// subresource (`canonical`, `alternate`, … are only links).
const LINK_FETCH_RELS: [&[u8]; 6] = [
    b"stylesheet",
    b"icon",
    b"preload",
    b"modulepreload",
    b"prefetch",
    b"manifest",
];

/// True when attribute `attr` of start tag `tag` loads a subresource (or,
/// for `form action`, submits the page's data) — the mixed-content
/// contexts. `a`/`area href` is navigation and never matches. `link_fetches`
/// is [`fetching_link`]'s answer for the tag.
fn is_subresource(tag: &[u8], attr: &[u8], link_fetches: bool) -> bool {
    let t = |n: &[u8]| tag.eq_ignore_ascii_case(n);
    let a = |n: &[u8]| attr.eq_ignore_ascii_case(n);
    if a(b"src") {
        return [
            &b"script"[..],
            b"img",
            b"iframe",
            b"frame",
            b"embed",
            b"audio",
            b"video",
            b"source",
            b"track",
            b"input",
        ]
        .iter()
        .any(|n| t(n));
    }
    if a(b"srcset") {
        return t(b"img") || t(b"source");
    }
    if a(b"data") {
        return t(b"object");
    }
    if a(b"poster") {
        return t(b"video");
    }
    if a(b"action") {
        return t(b"form");
    }
    a(b"href") && link_fetches
}

/// True when `tag` is a `link` whose `rel` makes the browser fetch it. Reads
/// the whole `rel`, so it is asked once for a tag, never once for each
/// attribute: a target can write a long `rel` beside thousands of `href`s.
fn fetching_link(tag: &[u8], rel: Option<&[u8]>) -> bool {
    tag.eq_ignore_ascii_case(b"link")
        && rel
            .unwrap_or_default()
            .split(|b| b.is_ascii_whitespace())
            .any(|tok| LINK_FETCH_RELS.iter().any(|r| find_ci(tok, r)))
}

/// True when `needle` occurs in `tok`, ASCII case-insensitive
/// (`apple-touch-icon` holds `icon`).
fn find_ci(tok: &[u8], needle: &[u8]) -> bool {
    util::find_ci(tok, needle).is_some()
}

/// The first cleartext subresource reference in `body`, read tag by tag
/// ([`markup::walk`]: comments and raw text are skipped, so `http://` in
/// prose, comments or inline code never matches), where only the attribute
/// contexts of [`is_subresource`] count. A protocol-relative `//host` URL
/// inherits HTTPS and is not cleartext.
fn find_cleartext_ref(body: &[u8]) -> Option<Ref> {
    let mut found = None;
    markup::walk(body, |tag, attrs| {
        let name = &body[tag.0..tag.1];
        let link_fetches = fetching_link(name, markup::attr(body, attrs, b"rel"));
        for a in attrs {
            let Some((vs, ve)) = a.value else {
                continue;
            };
            if !is_subresource(name, &body[a.name.0..a.name.1], link_fetches) {
                continue;
            }
            if let Some(url) = cleartext_url(body, vs, ve) {
                found = Some(Ref {
                    tag,
                    attr: a.name,
                    url,
                });
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    });
    found
}

/// The first `http://` URL in the attribute value `body[vs..ve]` (a
/// `srcset` lists several, comma-separated), as a byte range; `None` when
/// every URL is https, relative or protocol-relative.
fn cleartext_url(body: &[u8], vs: usize, ve: usize) -> Option<(usize, usize)> {
    const HTTP: &[u8] = b"http://";
    let mut s = vs;
    while s < ve {
        let part_end = body[s..ve]
            .iter()
            .position(|b| *b == b',')
            .map_or(ve, |p| s + p);
        let mut u = s;
        while u < part_end && body[u].is_ascii_whitespace() {
            u += 1;
        }
        if body[u..part_end].len() >= HTTP.len()
            && body[u..u + HTTP.len()].eq_ignore_ascii_case(HTTP)
        {
            let url_end = body[u..part_end]
                .iter()
                .position(|b| b.is_ascii_whitespace())
                .map_or(part_end, |p| u + p);
            return Some((u, url_end));
        }
        s = part_end + 1;
    }
    None
}
