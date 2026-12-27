//! `xxe-file-read` (M4/SR4, roadmap §5 M4): TP (error leg), safe twin, FP
//! traps and variants, plus the roadmap cases — matched, not matched,
//! inconclusive (a response cut at the client's size limit) and the budget
//! cap (a patched `max_requests` that leaves payloads unsent ends
//! inconclusive, never "clean").
//!
//! Payloads (task payload rule: "XXE names a made-up canary file"): the
//! entity document naming the made-up canary path `file:///hexe-canary-9f2e7c1b.txt`
//! (exists nowhere — a vulnerable parser's read attempt fails and leaks an
//! error naming the path; zero real file content is read) and the plain
//! document `<r>hexe</r>`, which realizes the record's control document
//! inside the payload set. Concrete per-parser syntax stays user-supplied
//! (`payloads = "@file"`).
//!
//! Plumbing (recon, no engine change): the documents ride as VALUES at
//! value points — the target application decodes query/form/JSON encoding
//! before parsing the field as XML, so the parser sees the raw document
//! (the mocks read the decoded value via `Src`). Raw-body XML endpoints
//! (the body IS the document) are not covered by value points; that needs
//! a raw-body send mode — engine gap listed in REPORT.md.
//!
//! The fixture apps judge the DOCUMENT SHAPE, not a marker word: the
//! vulnerable mock answers the entity document with a public libxml2-style
//! error naming the path (error leg, `tp`) or — in `var_content` — with the
//! made-up canary file's content marker (content leg); the safe twin
//! refuses DOCTYPE uniformly (`DOCTYPE is disallowed`, deliberately NOT a
//! pattern). `trap_echo` pins the record's false-positive case: an app
//! echoing the submitted XML back shows the canary path but no error phrase
//! and no file content, so the signature misses. `trap_quoted_error` pins
//! `new_only` (a help page showing the error phrase on every answer stays
//! quiet; identical answers do not trip `refuse_generic`). Detection ships
//! mode "all" (signature AND diff) where the record says "or" — a lone diff
//! fires on WAF block pages; the record's Built note records the deviation.
//! No [check.hints] table (QA-2821 contract). Nothing leaves loopback.

use hexe_core::findings::Severity;

use crate::apps::{dynamic_page, random_500, GENERIC_500, RESULTS};
use crate::fixture::{
    app, get, grade, post_form, post_json, AppFactory, Band, Case, Evidence, Expect, Fixture,
};
use crate::req::Src;
use crate::server::{Body, Reply};

/// The XXE check (M4 family; siblings in `sr4_negative.rs`, `sr3*.rs`).
const XXE: &str = "xxe-file-read";

/// The made-up canary file path — exists nowhere.
const CANARY_PATH: &str = "file:///hexe-canary-9f2e7c1b.txt";

/// The made-up canary file's expected content marker (fires only if a
/// parser actually read and reflected file content).
const CANARY_CONTENT: &str = "hexe-canary-content-7f3a9b2c";

/// The public libxml2 I/O warning phrase (signature pattern).
const LIBXML_ERR: &str = "failed to load external entity";

/// Another family's error text (the cross-family trap): LDAP, not XML.
const LDAP_ERR: &str = "javax.naming.directory.InvalidSearchFilterException: unbalanced \
     parenthesis in search filter near 'hexeLDAP)'";

/// Baseline request: a non-XML value, so error phrases and content markers
/// are new versus the baseline in every firing fixture.
const SEARCH: &str = "/app/1/parse?doc=hello";

/// Static refusal for non-XML values.
const INVALID_XML: &str = "<html><body><h2>Error</h2><p>Invalid XML</p></body></html>";

/// The vulnerable mock, error leg: the entity document draws a public
/// libxml2-style error naming the canary path; the plain document parses
/// fine; non-XML values are refused with a static 400.
fn resolving(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        if v.contains(CANARY_PATH) {
            Reply::new(
                500,
                format!("<html><body><pre>I/O warning : {LIBXML_ERR} \"{CANARY_PATH}\"</pre></body></html>"),
            )
        } else if v.contains("<r>") {
            Reply::ok("<html><body><h2>Parsed</h2><p>Document accepted</p></body></html>")
        } else {
            Reply::new(400, INVALID_XML)
        }
    })
}

/// The vulnerable mock, content leg (`var_content`): the entity reference
/// draws the made-up canary file's content marker (simulating a read).
fn reading(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        if v.contains("&hexe;") {
            Reply::ok(format!(
                "<html><body><h2>Parsed</h2><p>File content: {CANARY_CONTENT}</p></body></html>"
            ))
        } else if v.contains("<r>") {
            Reply::ok("<html><body><h2>Parsed</h2><p>Document accepted</p></body></html>")
        } else {
            Reply::new(400, INVALID_XML)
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

/// Every `xxe-file-read` fixture.
pub fn all() -> Vec<Fixture> {
    let q = || Src::Query("doc");
    vec![
        // TP (error leg): the entity document draws the public error phrase
        // naming the canary path (new versus baseline) and diverges from the
        // controls; the plain document parses without error and does not
        // fire on its own (mode "all").
        Fixture::new(
            XXE,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            get(SEARCH, &[]),
            "doc",
            resolving(q()),
        )
        .evidence(Evidence::Span(LIBXML_ERR)),
        // The safe twin: DOCTYPE refused uniformly — no error phrase, no
        // content marker; mode "all" keeps it quiet even where the refusal
        // page diverges from the controls.
        Fixture::new(
            XXE,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(SEARCH, &[]),
            "doc",
            app(move |req, _ctx| {
                let v = req.query("doc").unwrap_or_default(); // decoded
                if v.contains("<!DOCTYPE") {
                    Reply::new(
                        400,
                        "<html><body><h2>Error</h2><p>DOCTYPE is disallowed</p></body></html>",
                    )
                } else if v.contains("<r>") {
                    Reply::ok("<html><body><h2>Parsed</h2><p>Document accepted</p></body></html>")
                } else {
                    Reply::new(400, INVALID_XML)
                }
            }),
        ),
        // A help page showing the error phrase on EVERY answer (baseline
        // included) gives no finding — `new_only` subtracts the baseline;
        // identical answers do not trip `refuse_generic`.
        Fixture::new(
            XXE,
            "trap_quoted_error",
            Case::Trap("quoted-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "doc",
            app(move |_req, _ctx| {
                Reply::ok(format!(
                    "<h2>Help</h2><p>\"{LIBXML_ERR}\" means the parser could not fetch a resource — contact support</p>"
                ))
            }),
        ),
        // The record's false-positive case: an app echoing the submitted XML
        // back shows the canary path but no error phrase and no file content,
        // so the signature misses and mode "all" keeps the run quiet.
        Fixture::new(
            XXE,
            "trap_echo",
            Case::Trap("echo"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "doc",
            app(move |req, _ctx| {
                let v = req.query("doc").unwrap_or_default(); // decoded
                Reply::ok(format!("<html><body><pre>{v}</pre></body></html>"))
            }),
        ),
        Fixture::new(
            XXE,
            "trap_generic_error",
            Case::Trap("generic-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "doc",
            app(|_req, _ctx| Reply::new(500, GENERIC_500)),
        ),
        Fixture::new(
            XXE,
            "trap_no_reflection",
            Case::Trap("no-reflection"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "doc",
            app(|_req, _ctx| Reply::ok(RESULTS)),
        ),
        Fixture::new(
            XXE,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "doc",
            app(|_req, ctx| Reply::ok(dynamic_page(ctx, ""))),
        ),
        Fixture::new(
            XXE,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "doc",
            random_500(app(|_req, _ctx| Reply::ok(RESULTS))),
        ),
        // A WAF that blocks XML shapes (`<`, `&`): the block page carries no
        // error phrase and no content marker, so the signature misses.
        Fixture::new(
            XXE,
            "trap_waf_xml",
            Case::Trap("waf-block"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "doc",
            app(move |req, _ctx| {
                let v = req.query("doc").unwrap_or_default(); // decoded
                if v.contains('<') || v.contains('&') {
                    Reply::new(403, "<html><body><h1>Blocked</h1></body></html>")
                } else {
                    Reply::new(400, INVALID_XML)
                }
            }),
        ),
        // Another family's error text on an entity document.
        Fixture::new(
            XXE,
            "trap_other_family",
            Case::Trap("other-family"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "doc",
            app(move |req, _ctx| {
                let v = req.query("doc").unwrap_or_default(); // decoded
                if v.contains("<!ENTITY") {
                    Reply::new(
                        500,
                        format!("<html><body><h1>Error</h1><pre>{LDAP_ERR}</pre></body></html>"),
                    )
                } else {
                    Reply::new(400, INVALID_XML)
                }
            }),
        ),
        // Content leg: the entity reference draws the canary content marker
        // (simulating a file read) — new versus baseline and diverging.
        Fixture::new(
            XXE,
            "var_content",
            Case::Variant("content"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "doc",
            reading(q()),
        )
        .evidence(Evidence::Span(CANARY_CONTENT)),
        // Variants at the other in-context value points; baselines stay
        // non-XML so phrases and markers are new.
        Fixture::new(
            XXE,
            "var_form",
            Case::Variant("form"),
            Expect::Fire(None),
            post_form("/app/1/parse", "doc=hello", &[]),
            "doc",
            resolving(Src::Form("doc")),
        ),
        Fixture::new(
            XXE,
            "var_json",
            Case::Variant("json"),
            Expect::Fire(None),
            post_json("/app/1/parse", r#"{"doc":"hello"}"#, &[]),
            "doc",
            resolving(Src::Json("doc")),
        ),
        // The probe travels percent-encoded in the query; the app reads the
        // decoded value (`Req::query` decodes).
        Fixture::new(
            XXE,
            "var_encoded",
            Case::Variant("encoded"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "doc",
            resolving(q()),
        ),
        // A response cut at the client's size limit is not judged.
        Fixture::new(
            XXE,
            "inconclusive_truncated",
            Case::Twin,
            Expect::InconclusiveBecause("size limit"),
            get(SEARCH, &[]),
            "doc",
            app(move |req, _ctx| {
                let v = req.query("doc").unwrap_or_default(); // decoded
                if v.contains("<!ENTITY") {
                    huge()
                } else {
                    Reply::new(400, INVALID_XML)
                }
            }),
        )
        .client_cap(TRUNC_CAP),
        // Budget cap: the baseline and the two controls fit, the second
        // payload does not — the run ends inconclusive, never "clean".
        Fixture::new(
            XXE,
            "budget_cut",
            Case::Twin,
            Expect::InconclusiveBecause("budget exhausted"),
            get(SEARCH, &[]),
            "doc",
            app(|_req, _ctx| Reply::ok(RESULTS)),
        )
        .patch("max_requests = 20", "max_requests = 4"),
        Fixture::na(
            XXE,
            "var_cookie",
            Case::Variant("cookie"),
            "cookie.value is not in the check's contexts",
        ),
        Fixture::na(
            XXE,
            "var_header",
            Case::Variant("header"),
            "header.value is not in the check's contexts",
        ),
        Fixture::na(
            XXE,
            "var_multipart",
            Case::Variant("multipart"),
            "body.multipart.value is not in the check's contexts",
        ),
        Fixture::na(
            XXE,
            "var_second_order",
            Case::Variant("second-order"),
            "the check does not claim second-order entity resolution",
        ),
    ]
}

crate::fixture_tests!(
    "xxe-file-read";
    tp, twin, trap_quoted_error, trap_echo, trap_generic_error, trap_no_reflection,
    trap_dynamic, trap_random_500, trap_waf_xml, trap_other_family, var_content, var_form,
    var_json, var_encoded, inconclusive_truncated, budget_cut
);
crate::standard_tests!("xxe-file-read");
