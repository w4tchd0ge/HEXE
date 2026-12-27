//! `negative-value-accepted` (M4/SR4, roadmap §5 M4): TP, safe twin, FP
//! traps and variants, plus the roadmap cases — matched, not matched,
//! inconclusive (a response cut at the client's size limit) and the budget
//! cap (a patched `max_requests` that leaves payloads unsent ends
//! inconclusive, never "clean").
//!
//! Payloads (coordinator Review 3, 2026-12-23): fixed numeric shapes —
//! `-1`, `0`, `999999999999`. The record wanted @base-derived twins
//! (negate/zero/above-max); the engine has no such derivations (derive.rs),
//! so fixed shapes ship and the gap is listed in REPORT.md.
//!
//! INTRUSIVE (`class = "intrusive"` in the TOML): off by default, in no
//! default profile; the description and verify text warn that a hit may
//! already have changed data on the target.
//!
//! The success markers are a REQUIRED scan-time parameter
//! (`success_markers`, at least 4 characters): every fixture that runs
//! supplies it via `.param(MARKER_PARAM, MARKER)`; without it the run is
//! refused before any send — pinned by the standalone tests
//! `nv_without_markers_is_refused_before_any_send` and
//! `nv_short_marker_is_refused_before_any_send` (mirroring sc6.rs), which
//! also assert zero requests reached the server. This deviates from the
//! record's "inconclusive without success markers" wording (the engine
//! refuses pre-send instead); the record's Built note records it.
//!
//! The fixture apps judge the NUMERIC SHAPE, not a marker word: the
//! vulnerable mock accepts any integer with the success-marker page and
//! refuses non-numeric values with a static 400 page; the safe twin
//! refuses everything with one static 400 page. Every firing fixture uses
//! a non-numeric baseline value (`quantity=hello`) so the marker is new
//! versus the baseline (`new_only`). `trap_quoted_marker` pins that a help
//! page showing the marker on EVERY answer stays quiet (`new_only`
//! subtracts the baseline; the identical answers do not trip
//! `refuse_generic`, which needs different words after the match).
//! `trap_waf_numbers` pins that a WAF blocking the numeric shapes keeps
//! the run quiet. No [check.hints] table (QA-2821: a numeric value hint
//! would match `next=5`). Nothing leaves loopback.

use hexe_core::findings::Severity;
use hexe_core::scanner::ScanError;

use crate::apps::{dynamic_page, random_500, GENERIC_500, RESULTS};
use crate::assert::{describe, fixture, run_or_panic};
use crate::fixture::{
    app, get, grade, post_form, post_json, AppFactory, Band, Case, Evidence, Expect, Fixture,
    RunOpts,
};
use crate::req::Src;
use crate::server::{Body, Reply};

/// The negative-value check (M4 family; the SR3 siblings live in `sr3*.rs`).
const NEG: &str = "negative-value-accepted";

/// The scan-time parameter naming the workflow's success markers.
const MARKER_PARAM: &str = "success_markers";

/// The success-marker text the fixtures supply as the parameter value.
const MARKER: &str = "Order accepted";

/// Baseline request: a NON-numeric value, so the success marker is new
/// versus the baseline in every firing fixture.
const SEARCH: &str = "/app/1/cart?quantity=hello";

/// Another family's error text (the cross-family trap): LDAP, not
/// business-logic validation.
const LDAP_ERR: &str = "javax.naming.directory.InvalidSearchFilterException: unbalanced \
     parenthesis in search filter near 'hexeLDAP)'";

/// The vulnerable mock: accepts ANY integer with the success-marker page
/// (no range validation), refuses non-numeric values with a static 400.
fn accepting(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        match v.parse::<i64>() {
            Ok(_) => Reply::ok(format!(
                "<html><body><h2>{MARKER}</h2><p>Quantity {v} recorded</p></body></html>"
            )),
            Err(_) => Reply::new(
                400,
                "<html><body><h2>Error</h2><p>Quantity must be a number</p></body></html>",
            ),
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

/// Every `negative-value-accepted` fixture.
pub fn all() -> Vec<Fixture> {
    let q = || Src::Query("quantity");
    vec![
        // TP: the fixed numeric shapes alone — accepted with the success
        // marker (new versus the non-numeric baseline) and diverging from
        // the refused controls; mode "all" needs both members.
        Fixture::new(
            NEG,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            get(SEARCH, &[]),
            "quantity",
            accepting(q()),
        )
        .param(MARKER_PARAM, MARKER)
        .evidence(Evidence::Span(MARKER)),
        // The safe twin: one static refusal page for every value — no
        // marker, no divergence.
        Fixture::new(
            NEG,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(SEARCH, &[]),
            "quantity",
            app(|_req, _ctx| {
                Reply::new(
                    400,
                    "<html><body><h2>Error</h2><p>Quantity is not valid</p></body></html>",
                )
            }),
        )
        .param(MARKER_PARAM, MARKER),
        // A help page showing the success marker on EVERY answer (baseline
        // included) gives no finding — `new_only` subtracts what the
        // baseline already shows; the identical answers do not trip
        // `refuse_generic` (it needs different words after the match).
        Fixture::new(
            NEG,
            "trap_quoted_marker",
            Case::Trap("quoted-marker"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "quantity",
            app(move |_req, _ctx| {
                Reply::ok(format!(
                    "<h2>Help</h2><p>\"{MARKER}\" confirms your order — contact support</p>"
                ))
            }),
        )
        .param(MARKER_PARAM, MARKER),
        Fixture::new(
            NEG,
            "trap_generic_error",
            Case::Trap("generic-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "quantity",
            app(|_req, _ctx| Reply::new(500, GENERIC_500)),
        )
        .param(MARKER_PARAM, MARKER),
        // A no-reflection app reads quiet — the engine's inconclusive
        // verdicts come from truncation, budget and generic refusal.
        Fixture::new(
            NEG,
            "trap_no_reflection",
            Case::Trap("no-reflection"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "quantity",
            app(|_req, _ctx| Reply::ok(RESULTS)),
        )
        .param(MARKER_PARAM, MARKER),
        // A fresh dynamic page (tokens, timestamps) on every request.
        Fixture::new(
            NEG,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "quantity",
            app(|_req, ctx| Reply::ok(dynamic_page(ctx, ""))),
        )
        .param(MARKER_PARAM, MARKER),
        Fixture::new(
            NEG,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "quantity",
            random_500(app(|_req, _ctx| Reply::ok(RESULTS))),
        )
        .param(MARKER_PARAM, MARKER),
        // A WAF that blocks the numeric shapes (`-1` carries a sign, `0` is
        // one character, the far-too-large value is long): the block page
        // carries no success marker, so the signature misses and mode "all"
        // keeps the run quiet.
        Fixture::new(
            NEG,
            "trap_waf_numbers",
            Case::Trap("waf-block"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "quantity",
            app(move |req, _ctx| {
                let v = req.query("quantity").unwrap_or_default(); // decoded
                if v.starts_with('-') || v.len() < 2 || v.len() > 6 {
                    Reply::new(403, "<html><body><h1>Blocked</h1></body></html>")
                } else {
                    Reply::new(
                        400,
                        "<html><body><h2>Error</h2><p>Quantity must be a number</p></body></html>",
                    )
                }
            }),
        )
        .param(MARKER_PARAM, MARKER),
        // Another family's error text on a numeric shape.
        Fixture::new(
            NEG,
            "trap_other_family",
            Case::Trap("other-family"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "quantity",
            app(move |req, _ctx| {
                let v = req.query("quantity").unwrap_or_default(); // decoded
                match v.parse::<i64>() {
                    Ok(_) => Reply::new(
                        500,
                        format!("<html><body><h1>Error</h1><pre>{LDAP_ERR}</pre></body></html>"),
                    ),
                    Err(_) => Reply::new(
                        400,
                        "<html><body><h2>Error</h2><p>Quantity must be a number</p></body></html>",
                    ),
                }
            }),
        )
        .param(MARKER_PARAM, MARKER),
        // Variants at the other in-context value points; every baseline
        // value stays non-numeric so the marker is new.
        Fixture::new(
            NEG,
            "var_form",
            Case::Variant("form"),
            Expect::Fire(None),
            post_form("/app/1/cart", "quantity=hello", &[]),
            "quantity",
            accepting(Src::Form("quantity")),
        )
        .param(MARKER_PARAM, MARKER),
        Fixture::new(
            NEG,
            "var_json",
            Case::Variant("json"),
            Expect::Fire(None),
            post_json("/app/1/cart", r#"{"quantity":"hello"}"#, &[]),
            "quantity",
            accepting(Src::Json("quantity")),
        )
        .param(MARKER_PARAM, MARKER),
        // The probe travels percent-encoded in the query; the app reads the
        // decoded value (`Req::query` decodes).
        Fixture::new(
            NEG,
            "var_encoded",
            Case::Variant("encoded"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "quantity",
            accepting(q()),
        )
        .param(MARKER_PARAM, MARKER),
        // A response cut at the client's size limit is not judged.
        Fixture::new(
            NEG,
            "inconclusive_truncated",
            Case::Twin,
            Expect::InconclusiveBecause("size limit"),
            get(SEARCH, &[]),
            "quantity",
            app(move |req, _ctx| {
                let v = req.query("quantity").unwrap_or_default(); // decoded
                match v.parse::<i64>() {
                    Ok(_) => huge(),
                    Err(_) => Reply::new(
                        400,
                        "<html><body><h2>Error</h2><p>Quantity must be a number</p></body></html>",
                    ),
                }
            }),
        )
        .param(MARKER_PARAM, MARKER)
        .client_cap(TRUNC_CAP),
        // Budget cap: the baseline and the two controls fit, the second
        // payload does not — the run ends inconclusive, never "clean".
        Fixture::new(
            NEG,
            "budget_cut",
            Case::Twin,
            Expect::InconclusiveBecause("budget exhausted"),
            get(SEARCH, &[]),
            "quantity",
            app(|_req, _ctx| Reply::ok(RESULTS)),
        )
        .param(MARKER_PARAM, MARKER)
        .patch("max_requests = 20", "max_requests = 4"),
        Fixture::na(
            NEG,
            "var_cookie",
            Case::Variant("cookie"),
            "cookie.value is not in the check's contexts",
        ),
        Fixture::na(
            NEG,
            "var_header",
            Case::Variant("header"),
            "header.value is not in the check's contexts",
        ),
        Fixture::na(
            NEG,
            "var_multipart",
            Case::Variant("multipart"),
            "body.multipart.value is not in the check's contexts",
        ),
        Fixture::na(
            NEG,
            "var_second_order",
            Case::Variant("second-order"),
            "the check does not claim second-order validation",
        ),
    ]
}

crate::fixture_tests!(
    "negative-value-accepted";
    tp, twin, trap_quoted_marker, trap_generic_error, trap_no_reflection, trap_dynamic,
    trap_random_500, trap_waf_numbers, trap_other_family, var_form, var_json, var_encoded,
    inconclusive_truncated, budget_cut
);
crate::standard_tests!("negative-value-accepted");

/// `success_markers` is required: without it the run is refused before any
/// send (an intrusive check never spends traffic on a run that cannot
/// judge). Mirrors `lo_without_a_marker_is_refused_before_any_send` in
/// sc6.rs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nv_without_markers_is_refused_before_any_send() {
    let f = fixture(NEG, "tp");
    let run = run_or_panic(
        &f,
        RunOpts {
            check_params: Some(Vec::new()),
            ..RunOpts::default()
        },
    )
    .await;
    match &run.report {
        Err(ScanError::MissingParams { missing, .. }) => {
            assert!(missing.iter().any(|m| m == MARKER_PARAM), "{missing:?}")
        }
        Err(e) => panic!("{}: unexpected error {e}", f.id),
        Ok(r) => panic!(
            "{}: ran without `{MARKER_PARAM}`: {}",
            f.id,
            describe(&r.verdict)
        ),
    }
    assert_eq!(run.server.in_count(), 0, "{}: sent without markers", f.id);
}

/// A marker shorter than 4 bytes (`OK`, `1`, whitespace) is refused before
/// any send, naming the parameter. Mirrors `lo_short_marker_is_refused_
/// before_any_send` in sc6.rs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nv_short_marker_is_refused_before_any_send() {
    let f = fixture(NEG, "tp");
    for marker in ["OK", "1", "  ok  "] {
        let run = run_or_panic(
            &f,
            RunOpts {
                check_params: Some(vec![(MARKER_PARAM, marker.to_owned())]),
                ..RunOpts::default()
            },
        )
        .await;
        match &run.report {
            Err(ScanError::ParamRefused { name, .. }) => assert_eq!(name, MARKER_PARAM),
            Err(e) => panic!("{}: marker {marker:?}: unexpected error {e}", f.id),
            Ok(r) => panic!(
                "{}: marker {marker:?} too short, yet ran: {}",
                f.id,
                describe(&r.verdict)
            ),
        }
        assert_eq!(
            run.server.in_count(),
            0,
            "{}: sent with a short marker {marker:?}",
            f.id
        );
    }
}
