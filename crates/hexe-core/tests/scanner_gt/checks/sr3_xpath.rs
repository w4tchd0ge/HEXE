//! `xpath-injection-signal` (SR3, roadmap §5 M3): TP, safe twin, FP traps and
//! FN variants, plus the four roadmap cases — matched, not matched,
//! inconclusive (a response cut at the client's size limit) and the budget
//! cap (a patched `max_requests` that leaves payloads unsent ends
//! inconclusive, never "clean").
//!
//! User decision 2026-12-22 (payload rule loosened for all checks): the
//! in-box probes are minimal non-destructive syntax breakers — `hexeXPath(`
//! and `hexeXPath)`, one unbalanced parenthesis each, no wildcards, nothing
//! that widens or changes a query; working exploit strings stay
//! user-supplied. The fixture apps therefore judge EXPRESSION SYNTAX, not a
//! marker word: the vulnerable mock builds `//users[<value>]` by raw
//! interpolation into predicate position and errors when that expression is
//! unbalanced; the safe twin binds the value as an XPath variable
//! (parameterised XPath), so the value never enters the expression text and
//! no finding ever fires. The negative is `trap_quoted_error`: an app
//! showing an XPath error on every request gives no finding (`new_only`
//! subtracts what the baseline already shows). Nothing leaves loopback.

use hexe_core::findings::Severity;

use crate::apps::{dynamic_page, random_500, waf, GENERIC_500, RESULTS};
use crate::fixture::{
    app, get, grade, post_form, post_json, with_body, AppFactory, Band, Case, Evidence, Expect,
    Fixture,
};
use crate::req::Src;
use crate::server::{Body, Reply};

/// The XPath injection signal check (SR3 family; sibling of
/// `ldap-injection-signal` in `sr3.rs`).
const XPATH: &str = "xpath-injection-signal";

const SEARCH: &str = "/app/1/search?q=hello";

/// The XPath parser error text the vulnerable mock leaks (the lxml shape: a
/// bad predicate raises `XPathSyntaxError: Invalid predicate`).
const XPATH_ERR: &str = "lxml.etree.XPathSyntaxError: Invalid predicate";

/// A generic XPath-ish error text only the check's low-weight generic
/// pattern matches (lowered to tentative, like the SQL family's generic
/// pattern).
const XPATH_GENERIC_ERR: &str = "XPath query failed: expression error near the given value";

/// Another family's error text (the cross-family trap): LDAP, not XPath —
/// the sibling check's own leaked text.
const LDAP_ERR: &str = "javax.naming.directory.InvalidSearchFilterException: unbalanced \
     parenthesis in search filter near 'hexeLDAP)'";

/// The expression a vulnerable app builds from the value: raw interpolation
/// into predicate position, so a parenthesis in the value unbalances the
/// expression and the parser errors.
fn expr_of(value: &str) -> String {
    format!("//users[{value}]")
}

/// True when the expression built from `value` is unbalanced — the
/// vulnerable signal: the mock fails on expression syntax, not on a marker
/// word.
fn unbalanced(value: &str) -> bool {
    let e = expr_of(value);
    e.matches('(').count() != e.matches(')').count()
}

/// A 500 with `error` when the expression built from the value is
/// unbalanced, else the results page.
fn erroring(src: Src, error: &'static str) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        if unbalanced(&v) {
            Reply::new(
                500,
                format!("<html><body><h1>Error</h1><pre>{error}</pre></body></html>"),
            )
        } else {
            Reply::ok(RESULTS)
        }
    })
}

/// The safe twin: parameterised XPath — the expression text is fixed and
/// the input is bound as the variable `$value`, so it never enters the
/// expression and no probe shape can unbalance it.
fn bound(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let expression = "//users[$value]";
        let value = src.get(req).unwrap_or_default();
        let _bound = (expression, value);
        Reply::ok(RESULTS)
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

/// Every `xpath-injection-signal` fixture.
pub fn all() -> Vec<Fixture> {
    let q = || Src::Query("q");
    vec![
        // TP: the built-in probes alone (`hexeXPath(` / `hexeXPath)`)
        // unbalance the expression the mock builds and the parser error
        // text is new versus the baseline.
        Fixture::new(
            XPATH,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            get(SEARCH, &[]),
            "q",
            erroring(q(), XPATH_ERR),
        )
        .evidence(Evidence::Span("XPathSyntaxError")),
        // The safe twin: parameterised XPath, the value bound as a variable.
        Fixture::new(
            XPATH,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            bound(q()),
        ),
        Fixture::new(
            XPATH,
            "trap_generic_error",
            Case::Trap("generic-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::new(500, GENERIC_500)),
        ),
        // The negative: an app showing the XPath error text on EVERY request
        // (baseline included) gives no finding — `new_only` subtracts what
        // the baseline already shows.
        Fixture::new(
            XPATH,
            "trap_quoted_error",
            Case::Trap("quoted-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            {
                let err = XPATH_ERR;
                app(move |_req, _ctx| {
                    Reply::ok(format!(
                        "<h2>Troubleshooting</h2><p>If you see this message, contact support:</p><pre>{err}</pre>"
                    ))
                })
            },
        ),
        Fixture::new(
            XPATH,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            random_500(app(|_req, _ctx| Reply::ok(RESULTS))),
        ),
        // A WAF that blocks the probe shapes (they carry a parenthesis, which
        // is not ASCII alphanumeric): the block page carries no XPath error
        // text, so the signature member misses and the run stays quiet (the
        // diff member alone never matches: mode = "all").
        Fixture::new(
            XPATH,
            "trap_waf",
            Case::Trap("waf-block"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            waf(erroring(q(), XPATH_ERR), q()),
        ),
        // Another family's error text on an unbalanced expression: the XPath
        // patterns must not fire on it.
        Fixture::new(
            XPATH,
            "trap_other_family",
            Case::Trap("other-family"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            erroring(q(), LDAP_ERR),
        ),
        // A fresh dynamic page (tokens, timestamps) on every request.
        Fixture::new(
            XPATH,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, ctx| Reply::ok(dynamic_page(ctx, ""))),
        ),
        Fixture::new(
            XPATH,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json("/app/1/search", r#"{"filter":{"meta":{"q":"hello"}}}"#, &[]),
            "q",
            erroring(Src::Json("q"), XPATH_ERR),
        ),
        Fixture::new(
            XPATH,
            "var_form",
            Case::Variant("form"),
            Expect::Fire(None),
            post_form("/app/1/search", "q=hello", &[]),
            "q",
            erroring(Src::Form("q"), XPATH_ERR),
        ),
        Fixture::new(
            XPATH,
            "var_cookie",
            Case::Variant("cookie"),
            Expect::Fire(None),
            get(SEARCH, &["Cookie: pref=hello"]),
            "pref",
            erroring(Src::Cookie("pref"), XPATH_ERR),
        ),
        Fixture::new(
            XPATH,
            "var_header",
            Case::Variant("header"),
            Expect::Fire(None),
            get(SEARCH, &["X-Hexe-Note: hello"]),
            "X-Hexe-Note",
            erroring(Src::Header("X-Hexe-Note"), XPATH_ERR),
        ),
        // The probe travels percent-encoded in the query; the app reads the
        // decoded value (`Req::query` decodes) and the expression it builds
        // from it is unbalanced.
        Fixture::new(
            XPATH,
            "var_encoded",
            Case::Variant("encoded"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "q",
            erroring(q(), XPATH_ERR),
        ),
        Fixture::new(
            XPATH,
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
            erroring(Src::Json("q"), XPATH_ERR),
        ),
        // Only the generic pattern matches: the issue is lowered to
        // tentative, like the SQL family's generic-only variant.
        Fixture::new(
            XPATH,
            "var_generic_pattern_lowered",
            Case::Variant("generic-only"),
            Expect::Fire(Some(grade(Severity::High, Band::Tentative))),
            get(SEARCH, &[]),
            "q",
            erroring(q(), XPATH_GENERIC_ERR),
        ),
        // A response cut at the client's size limit is not judged.
        Fixture::new(
            XPATH,
            "inconclusive_truncated",
            Case::Twin,
            Expect::InconclusiveBecause("size limit"),
            get(SEARCH, &[]),
            "q",
            app(move |req, _ctx| {
                let v = req.query("q").unwrap_or_default(); // decoded
                if unbalanced(&v) {
                    huge()
                } else {
                    Reply::ok(RESULTS)
                }
            }),
        )
        .client_cap(TRUNC_CAP),
        // Budget cap: the baseline and the two controls fit, the second
        // payload does not — the run ends inconclusive, never "clean".
        Fixture::new(
            XPATH,
            "budget_cut",
            Case::Twin,
            Expect::InconclusiveBecause("budget exhausted"),
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::ok(RESULTS)),
        )
        .patch("max_requests = 20", "max_requests = 4"),
        Fixture::na(
            XPATH,
            "var_second_order",
            Case::Variant("second-order"),
            "the check does not claim second-order errors",
        ),
    ]
}

crate::fixture_tests!(
    "xpath-injection-signal";
    tp, twin, trap_generic_error, trap_quoted_error, trap_random_500, trap_waf,
    trap_other_family, trap_dynamic, var_nested_json, var_form, var_cookie, var_header,
    var_encoded, var_content_type, var_generic_pattern_lowered, inconclusive_truncated,
    budget_cut
);
crate::standard_tests!("xpath-injection-signal");
