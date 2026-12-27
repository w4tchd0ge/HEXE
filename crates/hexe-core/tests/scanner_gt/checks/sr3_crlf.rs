//! `crlf-response-splitting` (SR3, roadmap §5 M3): TP, safe twin, FP traps
//! and variants, plus the roadmap cases — matched, not matched, inconclusive
//! (a response cut at the client's size limit) and the budget cap (a patched
//! `max_requests` that leaves the payload unsent ends inconclusive, never
//! "clean").
//!
//! Payload rule (user decision 2026-12-22, loosened globally): ONE minimal
//! non-destructive canary shape ships in-box — `hexe\r\nX-Hexe-Canary: hexe`,
//! a raw line break plus a harmless marker header name. It only breaks header
//! syntax: it runs nothing, reads no file, writes nothing, takes no data out
//! and overloads nothing. Concrete line-break encodings per context stay
//! user-supplied (`payloads = "@crlf.txt"` in a project copy). The runner
//! context-encodes the shape when splicing it into a request, so the wire
//! never carries a raw line break; the fixture apps decode it again. Header
//! points insert verbatim (`Encoding::None`), so there the line break splits
//! the REQUEST head and a hit proves nothing about the response — `var_header`
//! is N/A and `header.value` is out of the check's contexts (fix 2026-12-23).
//! `trap_body_reflection` pins the false-hit fix: the value reflected decoded
//! in the BODY at a line start stays quiet because the signature pattern is
//! anchored at `\A` and its line-walk cannot cross the head/body blank line.
//!
//! The fixture apps judge the RAW RESPONSE HEAD, not a marker word: the
//! vulnerable mock copies the decoded value into a response header without
//! stripping line breaks, so the server writes the marker onto its own header
//! line (the write path does no CR/LF validation); the safe twin strips CR/LF
//! first, so the marker stays mid-line inside `X-Note` and the line-anchored
//! signature never matches. The negative is `trap_quoted_error`: a page that
//! shows the marker at a line start on EVERY request (baseline included)
//! gives no finding (`new_only` subtracts what the baseline already shows).
//! Known limitation, recorded in the design record: the signature searches
//! the whole raw response, so an app that reflects the decoded shape into the
//! BODY at a line start also matches — a person confirms head placement via
//! the check's `verify` text. Nothing leaves loopback.

use hexe_core::findings::Severity;

use crate::apps::{dynamic_page, random_500, waf, GENERIC_500, RESULTS};
use crate::fixture::{
    app, get, grade, post_form, post_json, with_body, AppFactory, Band, Case, Evidence, Expect,
    Fixture,
};
use crate::req::Src;
use crate::server::{Body, Reply};

/// The CRLF response-splitting check (SR3 family; siblings in `sr3.rs` and
/// `sr3_xpath.rs`).
const CRLF: &str = "crlf-response-splitting";

const SEARCH: &str = "/app/1/search?q=hello";

/// The marker header line the canary shape plants after its line break; the
/// signature pattern anchors on this name at a line start.
const MARKER: &str = "X-Hexe-Canary: hexe";

/// Another family's error text (the cross-family trap): LDAP, not CRLF.
const LDAP_ERR: &str = "javax.naming.directory.InvalidSearchFilterException: unbalanced \
     parenthesis in search filter near 'hexeLDAP)'";

/// The vulnerable mock: copies the decoded value into a response header
/// without stripping line breaks. The server's write path does no CR/LF
/// validation, so a value carrying `\r\n` puts the marker on its own header
/// line in the raw response head.
fn splitting(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        Reply::ok(RESULTS).header("X-Note", v)
    })
}

/// The safe twin: strips CR and LF before copying the value into the header,
/// so the marker text stays mid-line inside `X-Note` and the line-anchored
/// signature never matches (the head structure is unchanged).
fn sanitizing(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        let clean: String = v.chars().filter(|c| *c != '\r' && *c != '\n').collect();
        Reply::ok(RESULTS).header("X-Note", clean)
    })
}

/// Another family's error text on a value carrying a line break: the CRLF
/// signature must not fire on it (no marker anywhere).
fn family_erroring(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        if v.contains('\n') {
            Reply::new(
                500,
                format!("<html><body><h1>Error</h1><pre>{LDAP_ERR}</pre></body></html>"),
            )
        } else {
            Reply::ok(RESULTS)
        }
    })
}

/// The client's body cap in the truncation fixture.
const TRUNC_CAP: usize = 4096;

/// A 200 whose body streams far past [`TRUNC_CAP`] (the client cuts it).
fn huge() -> Reply {
    let mut r = Reply::ok("");
    r.body = Body::Huge(256 * 1024);
    r
}

/// Every `crlf-response-splitting` fixture.
pub fn all() -> Vec<Fixture> {
    let q = || Src::Query("q");
    vec![
        // TP: the in-box canary alone (`hexe\r\nX-Hexe-Canary: hexe`) puts
        // the marker on its own header line in the raw response head, new
        // versus the baseline.
        Fixture::new(
            CRLF,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            get(SEARCH, &[]),
            "q",
            splitting(q()),
        )
        .evidence(Evidence::Span("X-Hexe-Canary")),
        // The safe twin: CR/LF stripped before the header copy.
        Fixture::new(
            CRLF,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            sanitizing(q()),
        ),
        Fixture::new(
            CRLF,
            "trap_generic_error",
            Case::Trap("generic-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::new(500, GENERIC_500)),
        ),
        // The negative: a page that shows the marker at a line start on
        // EVERY request (baseline included) gives no finding — `new_only`
        // subtracts what the baseline already shows. (Mid-line mentions
        // never match the line-anchored pattern at all.)
        Fixture::new(
            CRLF,
            "trap_quoted_error",
            Case::Trap("quoted-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            {
                let marker = MARKER;
                app(move |_req, _ctx| {
                    Reply::ok(format!(
                        "<h2>Troubleshooting</h2>\r\n{marker}\r\n<p>If you see this header, contact support</p>"
                    ))
                })
            },
        ),
        // False-hit trap (fix 2026-12-23, added red-first): the value
        // reflected DECODED in the BODY at a line start — our own payload
        // puts the marker at a line start, so the old whole-response pattern
        // fired on any such page. Under the head-anchored pattern
        // (`\A(?:[^\r\n]+\r?\n)+X-Hexe-Canary:`) the line-walk cannot cross
        // the blank line, so this stays quiet.
        Fixture::new(
            CRLF,
            "trap_body_reflection",
            Case::Trap("body-reflection"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(move |req, _ctx| {
                let v = req.query("q").unwrap_or_default(); // decoded
                Reply::ok(format!("<h2>Results</h2>\r\n{v}\r\n<p>end</p>"))
            }),
        ),
        Fixture::new(
            CRLF,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            random_500(app(|_req, _ctx| Reply::ok(RESULTS))),
        ),
        // A WAF that blocks the canary shape (it carries a line break and
        // other non-alphanumerics): the block page carries no marker, so the
        // signature misses and the run stays quiet.
        Fixture::new(
            CRLF,
            "trap_waf",
            Case::Trap("waf-block"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            waf(splitting(q()), q()),
        ),
        // Another family's error text on a value carrying a line break.
        Fixture::new(
            CRLF,
            "trap_other_family",
            Case::Trap("other-family"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            family_erroring(q()),
        ),
        // A fresh dynamic page (tokens, timestamps) on every request.
        Fixture::new(
            CRLF,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, ctx| Reply::ok(dynamic_page(ctx, ""))),
        ),
        Fixture::new(
            CRLF,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json("/app/1/search", r#"{"filter":{"meta":{"q":"hello"}}}"#, &[]),
            "q",
            splitting(Src::Json("q")),
        ),
        Fixture::new(
            CRLF,
            "var_form",
            Case::Variant("form"),
            Expect::Fire(None),
            post_form("/app/1/search", "q=hello", &[]),
            "q",
            splitting(Src::Form("q")),
        ),
        Fixture::new(
            CRLF,
            "var_cookie",
            Case::Variant("cookie"),
            Expect::Fire(None),
            get(SEARCH, &["Cookie: pref=hello"]),
            "pref",
            splitting(Src::Cookie("pref")),
        ),
        // Header points insert payloads verbatim (`Encoding::None`), so the
        // line break splits our own REQUEST head and the server just
        // receives one more header — a hit proves nothing about the
        // response (fix 2026-12-23). `header.value` is out of the check's
        // contexts; this point is not applicable.
        Fixture::na(
            CRLF,
            "var_header",
            Case::Variant("header"),
            "header points insert verbatim (Encoding::None): the line break splits our own request head, so a hit proves nothing about the response",
        ),
        // The probe travels percent-encoded in the query; the app reads the
        // decoded value (`Req::query` decodes) and copies it into a header.
        Fixture::new(
            CRLF,
            "var_encoded",
            Case::Variant("encoded"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "q",
            splitting(q()),
        ),
        Fixture::new(
            CRLF,
            "var_content_type",
            Case::Variant("content-type"),
            Expect::Fire(None),
            with_body(
                "POST",
                "/app/1/search",
                "text/plain",
                r#"{"q":"hello"}"#,
                &[],
            ),
            "q",
            splitting(Src::Json("q")),
        ),
        // A response cut at the client's size limit is not judged.
        Fixture::new(
            CRLF,
            "inconclusive_truncated",
            Case::Twin,
            Expect::InconclusiveBecause("size limit"),
            get(SEARCH, &[]),
            "q",
            app(move |req, _ctx| {
                let v = req.query("q").unwrap_or_default(); // decoded
                if v.contains('\n') {
                    huge()
                } else {
                    Reply::ok(RESULTS)
                }
            }),
        )
        .client_cap(TRUNC_CAP),
        // Budget cap: the baseline and the two controls fit, the payload
        // does not — the run ends inconclusive, never "clean".
        Fixture::new(
            CRLF,
            "budget_cut",
            Case::Twin,
            Expect::InconclusiveBecause("budget exhausted"),
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::ok(RESULTS)),
        )
        .patch("max_requests = 20", "max_requests = 3"),
        Fixture::na(
            CRLF,
            "var_second_order",
            Case::Variant("second-order"),
            "the check does not claim second-order splitting",
        ),
    ]
}

crate::fixture_tests!(
    "crlf-response-splitting";
    tp, twin, trap_generic_error, trap_quoted_error, trap_body_reflection, trap_random_500,
    trap_waf, trap_other_family, trap_dynamic, var_nested_json, var_form, var_cookie,
    var_encoded, var_content_type, inconclusive_truncated, budget_cut
);
crate::standard_tests!("crlf-response-splitting");
