//! Mixed content observed in traffic (SR5 record
//! `docs/design/scanner/checks/mixed-content-observed.md`): an HTTPS page
//! referencing a subresource over plain HTTP in a reference-shaped
//! context (src, link href, form action — not prose, comments or `<a href>`), or a plain-HTTP request whose
//! Referer page was served over HTTPS. URLs are recorded as paths with
//! query values masked; duplicate Referer lines take the first (consistent
//! with the other checks).

use hexe_core::findings::Severity;

use crate::fixture::{get, grade, Band, Case, Expect};
use crate::passive::{
    html, in_req, in_resp, json, resp, session_value, Ex, PassiveFixture as F, HARDENED, PAGE,
};

fn fire(s: Severity, b: Band) -> Expect {
    Expect::Fire(Some(grade(s, b)))
}

const FIRE: Expect = Expect::Fire(None);
const QUIET: Expect = Expect::Quiet;

/// An HTTPS HTML page with `body` and the hardened headers.
fn page(body: &str) -> Ex {
    Ex::https(get("/", &[]), html(HARDENED, body))
}

/// Every mixed-content fixture.
pub fn all() -> Vec<F> {
    let c = "mixed-content-observed";
    let secret = session_value(7);
    vec![
        // Matched: an HTTPS page with a cleartext script reference.
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Low, Band::Certain),
            page("<html><body><script src=\"http://cdn.test/x.js\"></script></body></html>"),
        )
        .evidence(in_resp("http://cdn.test/x.js")),
        // Not matched: every reference is https or relative.
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            page("<html><body><script src=\"https://cdn.test/x.js\"></script><img src=\"/i.png\"></body></html>"),
        ),
        // http:// in prose, not in a reference attribute: quiet.
        F::new(
            c,
            "trap_prose",
            Case::Trap("prose"),
            QUIET,
            page("<html><body><p>See http://example.test/docs for details</p></body></html>"),
        ),
        // An HTTPS request with an HTTPS referrer: quiet.
        F::new(
            c,
            "trap_https_referrer_over_https",
            Case::Trap("https-referrer-over-https"),
            QUIET,
            Ex::https(
                get("/", &["Referer: https://shop.test/account"]),
                html(HARDENED, PAGE),
            ),
        ),
        // Matched on the pair side: a plain-HTTP request whose referrer
        // page was HTTPS (firm — a top-level navigation cannot be told
        // from a subresource passively); the query value is masked.
        F::new(
            c,
            "var_http_request_https_referrer",
            Case::Variant("http-request-https-referrer"),
            fire(Severity::Low, Band::Firm),
            Ex::http(
                get(
                    "/img/pixel.png",
                    &[&format!("Referer: https://shop.test/account?token={secret}")],
                ),
                html(HARDENED, PAGE),
            ),
        )
        .evidence(in_req("Referer: https://shop.test"))
        .masked(secret.clone()),
        // A plain-HTTP request whose referrer was also plain HTTP: quiet.
        F::new(
            c,
            "trap_http_referrer",
            Case::Trap("http-referrer"),
            QUIET,
            Ex::http(
                get("/img/pixel.png", &["Referer: http://shop.test/account"]),
                html(HARDENED, PAGE),
            ),
        ),
        // No referrer at all: quiet.
        F::new(
            c,
            "trap_no_referrer",
            Case::Trap("no-referrer"),
            QUIET,
            Ex::http(get("/img/pixel.png", &[]), html(HARDENED, PAGE)),
        ),
        // A relative referrer: scheme unknown, inconclusive, quiet.
        F::new(
            c,
            "trap_relative_referrer",
            Case::Trap("relative-referrer"),
            QUIET,
            Ex::http(
                get("/img/pixel.png", &["Referer: /account"]),
                html(HARDENED, PAGE),
            ),
        ),
        // Passive mixed content: a cleartext image on an HTTPS page.
        F::new(
            c,
            "var_image_passive",
            Case::Variant("image-passive"),
            fire(Severity::Low, Band::Certain),
            page("<html><body><img src=\"http://cdn.test/pixel.png\"></body></html>"),
        ),
        // A JSON body mentioning http:// is data, not a page reference.
        F::new(
            c,
            "trap_non_html",
            Case::Trap("non-html"),
            QUIET,
            Ex::https(
                get("/api/items", &[]),
                json(HARDENED, "{\"doc\":\"http://cdn.test/x.js\"}"),
            ),
        ),
        // Body cut before any reference: inconclusive, quiet.
        F::new(
            c,
            "trap_truncated_body",
            Case::Trap("truncated-body"),
            QUIET,
            Ex::https(
                get("/", &[]),
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 9999\r\n\r\n<html><body><p>cut",
            ),
        ),
        // Malformed markup with a complete attribute: still reference-shaped.
        F::new(
            c,
            "var_malformed_markup",
            Case::Variant("malformed-markup"),
            fire(Severity::Low, Band::Certain),
            page("<html><body><script src=\"http://cdn.test/x.js\""),
        ),
        // Redaction: the URL's query value never reaches the issue.
        F::new(
            c,
            "var_masked_query",
            Case::Variant("masked-query"),
            fire(Severity::Low, Band::Certain),
            page(&format!(
                "<html><body><img src=\"http://cdn.test/pixel.png?token={secret}\"></body></html>"
            )),
        )
        .masked(secret.clone()),
        // Two cleartext references on one page: one issue per host+path.
        F::new(
            c,
            "var_duplicate_refs",
            Case::Variant("duplicate-refs"),
            FIRE,
            page("<html><body><script src=\"http://cdn.test/a.js\"></script><img src=\"http://cdn.test/b.png\"></body></html>"),
        ),
        // Duplicate Referer lines: the first wins (consistent with the
        // other checks) — https first fires…
        F::new(
            c,
            "var_duplicate_referer_first_https",
            Case::Variant("duplicate-referer-first-https"),
            fire(Severity::Low, Band::Firm),
            Ex::http(
                get(
                    "/img/pixel.png",
                    &[
                        "Referer: https://shop.test/a",
                        "Referer: http://shop.test/b",
                    ],
                ),
                html(HARDENED, PAGE),
            ),
        ),
        // …and http first stays quiet.
        F::new(
            c,
            "trap_duplicate_referer_first_http",
            Case::Trap("duplicate-referer-first-http"),
            QUIET,
            Ex::http(
                get(
                    "/img/pixel.png",
                    &[
                        "Referer: http://shop.test/a",
                        "Referer: https://shop.test/b",
                    ],
                ),
                html(HARDENED, PAGE),
            ),
        ),
        // Review traps (SR5 land): navigation, comments, inline code,
        // protocol-relative URLs and redirects are not mixed content.
        F::new(
            c,
            "trap_anchor_href",
            Case::Trap("anchor-href"),
            QUIET,
            page("<html><body><a href=\"http://partner.test/\">Partner</a><area href=\"http://x.test/\"></body></html>"),
        ),
        F::new(
            c,
            "trap_link_canonical",
            Case::Trap("link-canonical"),
            QUIET,
            page("<html><head><link rel=\"canonical\" href=\"http://shop.test/\"></head></html>"),
        ),
        F::new(
            c,
            "trap_comment",
            Case::Trap("comment"),
            QUIET,
            page("<html><body><!-- <script src=\"http://cdn.test/old.js\"></script> --></body></html>"),
        ),
        F::new(
            c,
            "trap_inline_script_text",
            Case::Trap("inline-script-text"),
            QUIET,
            page("<html><body><script>var u = '<img src=\"http://cdn.test/x\">';</script><p>src=http://x.test/</p></body></html>"),
        ),
        F::new(
            c,
            "trap_protocol_relative",
            Case::Trap("protocol-relative"),
            QUIET,
            page("<html><body><script src=\"//cdn.test/x.js\"></script></body></html>"),
        ),
        F::new(
            c,
            "trap_redirect_body",
            Case::Trap("redirect-body"),
            QUIET,
            Ex::https(
                get("/", &[]),
                resp(
                    301,
                    &["Content-Type: text/html", "Location: http://shop.test/"],
                    "<html><body><script src=\"http://cdn.test/x.js\"></script></body></html>",
                ),
            ),
        ),
        F::new(
            c,
            "var_link_stylesheet",
            Case::Variant("link-stylesheet"),
            fire(Severity::Low, Band::Certain),
            page("<html><head><link href=\"http://cdn.test/s.css\" rel=\"stylesheet\"></head></html>"),
        )
        .evidence(in_resp("http://cdn.test/s.css")),
        F::new(
            c,
            "var_srcset_later_candidate",
            Case::Variant("srcset-later-candidate"),
            fire(Severity::Low, Band::Certain),
            page("<html><body><img srcset=\"/a.png 1x, http://cdn.test/b.png 2x\"></body></html>"),
        )
        .evidence(in_resp("http://cdn.test/b.png")),
        F::new(
            c,
            "var_unquoted_upper_case",
            Case::Variant("unquoted-upper-case"),
            fire(Severity::Low, Band::Certain),
            page("<HTML><BODY><IFRAME SRC=HTTP://cdn.test/f></IFRAME></BODY></HTML>"),
        ),
    ]
}

crate::passive_tests!(mixed_content_observed_tests, "mixed-content-observed";
    tp, twin, trap_prose, trap_https_referrer_over_https,
    var_http_request_https_referrer, trap_http_referrer, trap_no_referrer,
    trap_relative_referrer, var_image_passive, trap_non_html, trap_truncated_body,
    var_malformed_markup, var_masked_query, var_duplicate_refs,
    var_duplicate_referer_first_https, trap_duplicate_referer_first_http,
    trap_anchor_href, trap_link_canonical, trap_comment, trap_inline_script_text,
    trap_protocol_relative, trap_redirect_body, var_link_stylesheet,
    var_srcset_later_candidate, var_unquoted_upper_case);
