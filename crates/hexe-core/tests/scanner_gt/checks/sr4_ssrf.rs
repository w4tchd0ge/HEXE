//! `ssrf-internal-reach` (M4/SR4, roadmap §5 M4, CWE-918): TP, safe twins,
//! FP traps and the roadmap cases — matched (the fetch handler answers the
//! internal-style canary differently from the external one and from the
//! original value), not matched (uniform refusal; no fetch behaviour —
//! the record wanted inconclusive for no-fetch, the pair judge reads
//! b ≈ a as no differential: deviation pinned here), the echo trap (answers
//! differing only by their own echo stay quiet — the default canary
//! controls set the diff floor, the boolean-differential precedent),
//! inconclusive (the internal answer cut at the client's size limit) and
//! the budget cap (a pair is sent whole or not at all; the second pair
//! refused ends inconclusive, never "clean").
//!
//! Elli's SSRF decision 2026-12-26 (task checks-2.md): the in-box shapes
//! are FIXED — pair a stays the reserved TEST-NET-1 address
//! `http://192.0.2.1/hexe{{nonce}}`, pair b is ONLY loopback on the
//! normally closed discard/echo ports `http://127.0.0.1:9/hexe{{nonce}}`
//! and `http://127.0.0.1:7/hexe{{nonce}}` (no other spelling, no other
//! port; no RFC1918, link-local or cloud-metadata addresses). Real target
//! lists stay in the user's own file — a project copy editing the pair
//! strings (the pair mechanism excludes a payloads list; a built-in
//! cannot use @file). Class STANDARD (not intrusive).
//!
//! The signal is a LEAD: a different answer for the internal-style
//! address is not proof of a fetch — a validator refusing internal names
//! with its own distinct error text looks the same and WOULD fire (the
//! known false-positive class; the verify text demands manual
//! confirmation, and REPORT.md records the closed-port-vs-refusal
//! ambiguity without loosening the judgement, per Elli). The uniform
//! refusal twin pins the safe side.
//!
//! Pair semantics (judge_pair, runner.rs:1213-1300): a must not match the
//! detect and no diff member may diverge on a (a behaves like the
//! baseline); b must differ from a itself and match the full detect
//! against baseline+controls. The mocks therefore answer the external
//! canary exactly like the original value (both "external" hosts) and the
//! internal canary with a distinct page. Nothing leaves loopback: the
//! mocks never dial out — they judge the URL string only.

use hexe_core::findings::Severity;

use crate::fixture::{
    app, get, grade, post_form, post_json, AppFactory, Band, Case, Evidence, Expect, Fixture,
};
use crate::req::{Req, Src};
use crate::server::{Body, Ctx, Reply};

/// The ssrf-internal-reach check (M4 family; the SR3 siblings live in `sr3*.rs`).
const SSRF: &str = "ssrf-internal-reach";

/// The point name (the URL parameter / field / member).
const POINT: &str = "url";

/// The original value at the point: an ordinary external URL.
const ORIGINAL: &str = "http://example.com/start";

/// The external answer (original value and the TEST-NET canary alike).
const PAGE_EXTERNAL: &str = "<html><body><h1>Fetch failed</h1><p>remote host \
     unreachable</p></body></html>";

/// The internal answer (loopback canary): distinct text and length.
const PAGE_INTERNAL: &str = "<html><body><h1>Fetch failed</h1><p>upstream connect \
     error: connection refused by the destination</p></body></html>";

/// A static page no value ever changes (the no-fetch / budget apps).
const STATIC_PAGE: &str = "<html><body><h1>Shop</h1><p>Fresh offers every day.</p></body></html>";

/// The client's body cap in the truncation fixture.
const TRUNC_CAP: usize = 4096;

/// A 200 whose body streams far past [`TRUNC_CAP`] (the client cuts it).
fn huge() -> Reply {
    let mut r = Reply::ok("");
    r.body = Body::Huge(256 * 1024);
    r
}

/// Percent-encode a value for a fixture URL (non-alphanumerics as %XX).
fn enc(v: &str) -> String {
    v.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// The request under test: the original external URL at the point.
fn original_request() -> String {
    get(&format!("/fetch?url={}", enc(ORIGINAL)), &[])
}

/// The fetch handler: answers loopback URLs with the internal page,
/// everything else with the external page. It judges the URL string only
/// — the mock never dials out.
fn fetch_app(src: Src) -> AppFactory {
    app(move |req: &Req, _ctx: &Ctx| {
        let v = src.get(req).unwrap_or_default();
        if v.contains("127.0.0.1") {
            Reply::ok(PAGE_INTERNAL)
        } else {
            Reply::ok(PAGE_EXTERNAL)
        }
    })
}

/// Every `ssrf-internal-reach` fixture.
pub fn all() -> Vec<Fixture> {
    let q = || Src::Query(POINT);
    vec![
        // TP: the internal canary is answered with a distinct page while
        // the external canary answers exactly like the original value —
        // a behaves like the baseline, b differs from a and from the
        // baseline, no 5xx: the pair fires.
        Fixture::new(
            SSRF,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            original_request(),
            POINT,
            fetch_app(q()),
        )
        .evidence(Evidence::ProbeTxn),
        // Safe twin: a validator refusing every URL with one uniform page
        // — a and b answer alike, no differential.
        Fixture::new(
            SSRF,
            "twin_uniform_refusal",
            Case::Twin,
            Expect::Quiet,
            original_request(),
            POINT,
            app(|_req: &Req, _ctx: &Ctx| {
                Reply::new(400, "<html><body><h1>URL not allowed</h1></body></html>")
            }),
        ),
        // Safe twin: no fetch behaviour at all — a static page for every
        // value. The record wanted INCONCLUSIVE here; the pair judge reads
        // b ≈ a as no differential (not-matched). Deviation pinned here and
        // in the record's Built note; no engine change made.
        Fixture::new(
            SSRF,
            "twin_no_fetch",
            Case::Twin,
            Expect::Quiet,
            original_request(),
            POINT,
            app(|_req: &Req, _ctx: &Ctx| Reply::ok(STATIC_PAGE)),
        ),
        // Trap: an echo app — the answers differ only by their own echo
        // (the URL string). The default canary controls set the diff floor
        // low enough to absorb it (the boolean-differential trap_echo
        // precedent): quiet. UNVERIFIED until green — the floor math is
        // flagged in the commit message.
        Fixture::new(
            SSRF,
            "trap_echo",
            Case::Trap("echo"),
            Expect::Quiet,
            original_request(),
            POINT,
            app(|req: &Req, _ctx: &Ctx| {
                let v = req.query(POINT).unwrap_or_default();
                Reply::ok(format!("<html><body><p>You fetched: {v}</p></body></html>"))
            }),
        ),
        // The internal answer cut at the client's size limit is not judged.
        Fixture::new(
            SSRF,
            "inconclusive_truncated",
            Case::Twin,
            Expect::InconclusiveBecause("size limit"),
            original_request(),
            POINT,
            app(|req: &Req, _ctx: &Ctx| {
                let v = req.query(POINT).unwrap_or_default();
                if v.contains("127.0.0.1") {
                    huge()
                } else {
                    Reply::ok(PAGE_EXTERNAL)
                }
            }),
        )
        .client_cap(TRUNC_CAP),
        // Budget cap: a static page never fires, so both pairs are
        // attempted; the patched cap fits the baseline, the controls and
        // the first pair only — the second pair is refused whole and the
        // run ends inconclusive ("budget exhausted · 1 of 2 pairs sent").
        Fixture::new(
            SSRF,
            "budget_cut",
            Case::Twin,
            Expect::InconclusiveBecause("budget exhausted"),
            original_request(),
            POINT,
            app(|_req: &Req, _ctx: &Ctx| Reply::ok(STATIC_PAGE)),
        )
        .patch("max_requests = 10", "max_requests = 5"),
        // Variants at the other in-context value points.
        Fixture::new(
            SSRF,
            "var_form",
            Case::Variant("form"),
            Expect::Fire(None),
            post_form("/fetch", &format!("url={}", enc(ORIGINAL)), &[]),
            POINT,
            fetch_app(Src::Form(POINT)),
        ),
        Fixture::new(
            SSRF,
            "var_json",
            Case::Variant("json"),
            Expect::Fire(None),
            post_json("/fetch", &format!(r#"{{"url":"{ORIGINAL}"}}"#), &[]),
            POINT,
            fetch_app(Src::Json(POINT)),
        ),
        Fixture::na(
            SSRF,
            "var_header",
            Case::Variant("header"),
            "header.value is not in the check's contexts",
        ),
        Fixture::na(
            SSRF,
            "var_cookie",
            Case::Variant("cookie"),
            "cookie.value is not in the check's contexts",
        ),
    ]
}

crate::fixture_tests!(
    "ssrf-internal-reach";
    tp, twin_uniform_refusal, twin_no_fetch, trap_echo, inconclusive_truncated,
    budget_cut, var_form, var_json
);
crate::standard_tests!("ssrf-internal-reach");
