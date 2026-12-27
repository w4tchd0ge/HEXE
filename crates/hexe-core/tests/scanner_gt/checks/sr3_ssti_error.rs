//! `ssti-error-signal` (SR3, roadmap §5 M3) — the ERROR-TEXT leg after the
//! 2026-12-23 split (coordinator Review 2): the check schema applies detect
//! mode check-wide and cannot nest per-member logic, so the smallest way to
//! let the evaluated product alone suffice (it lives in
//! `ssti-expression-eval`, fixtures in `sr3_ssti.rs`) while error texts
//! still need the diff is two checks — this one keeps the family
//! error-dialect configuration (mode "all": new_only signature AND diff).
//!
//! Payload rule (coordinator, 2026-12-23): in-box shapes are division-by-zero
//! probes inside common delimiters — `{{1234/0}}`, `${1234/0}` — nothing else
//! inside the delimiters. Engine syntax beyond the common delimiters stays
//! user-supplied (`payloads = "@ssti.txt"`). Error-text patterns are sourced
//! from public language/library documentation, never from payload
//! repositories.
//!
//! The fixture apps judge the ARITHMETIC SHAPE, not a marker word: the
//! vulnerable mock answers division shapes (`/`) with an engine-style error
//! page and echoes anything else verbatim (escaped); the safe twin escapes
//! and echoes everything verbatim. `trap_help_text` pins Review 2 item 4b (a
//! page that says "division by zero" in its help text on EVERY answer stays
//! quiet — `new_only` subtracts what the baseline already shows); `trap_waf`
//! pins mode "all" (a WAF block page diverges from the controls — the diff
//! member can fire alone — but carries no engine error text, so the signature
//! misses and the run stays quiet). Nothing leaves loopback.

use hexe_core::findings::Severity;

use crate::apps::{waf, GENERIC_500, RESULTS};
use crate::fixture::{app, get, grade, AppFactory, Band, Case, Evidence, Expect, Fixture};
use crate::req::Src;
use crate::server::Reply;

/// The SSTI error-leg check (SR3 family; the product leg's fixtures live in
/// `sr3_ssti.rs`).
const SSTI_ERR: &str = "ssti-error-signal";

const SEARCH: &str = "/app/1/search?q=hello";

/// The engine-style error text the mock raises for the division probes —
/// public Python/Twig error semantics, sourced independently of any payload
/// repository.
const ENGINE_ERR: &str = "division by zero";

/// HTML-escape a value for the verbatim-echo paths.
fn escape(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The vulnerable mock: judges the arithmetic shape — division shapes (`/`)
/// raise an engine-style error page, anything else is echoed verbatim
/// (escaped).
fn erroring(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        if v.contains('/') {
            Reply::new(
                500,
                format!("<html><body><h1>Error</h1><pre>{ENGINE_ERR}</pre></body></html>"),
            )
        } else {
            Reply::ok(format!(
                "<html><body><h2>Results</h2><p>{}</p></body></html>",
                escape(&v)
            ))
        }
    })
}

/// The safe twin: escapes and echoes the value verbatim — the literal
/// expression in the answer is reflection, not a hit.
fn echoing(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        Reply::ok(format!(
            "<html><body><h2>Results</h2><p>{}</p></body></html>",
            escape(&v)
        ))
    })
}

/// Every `ssti-error-signal` fixture (error leg).
pub fn all() -> Vec<Fixture> {
    let q = || Src::Query("q");
    vec![
        // TP: the in-box division probes alone — engine error text new versus
        // the baseline AND a response that diverges from the calibrated
        // controls (mode "all": both members must fire).
        Fixture::new(
            SSTI_ERR,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            get(SEARCH, &[]),
            "q",
            erroring(q()),
        )
        .evidence(Evidence::Span(ENGINE_ERR)),
        // The safe twin: escapes and echoes verbatim — the literal probe in
        // the answer is reflection, not a hit (no engine error text).
        Fixture::new(
            SSTI_ERR,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            echoing(q()),
        ),
        // Review 2 item 4b: a page that says "division by zero" in its help
        // text on EVERY answer (baseline included) gives no finding —
        // `new_only` subtracts what the baseline already shows.
        Fixture::new(
            SSTI_ERR,
            "trap_help_text",
            Case::Trap("help-text"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            {
                let err = ENGINE_ERR;
                app(move |_req, _ctx| {
                    Reply::ok(format!(
                        "<h2>Help</h2><p>\"{err}\" means a template tried to divide by zero — contact support</p>"
                    ))
                })
            },
        ),
        Fixture::new(
            SSTI_ERR,
            "trap_generic_error",
            Case::Trap("generic-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::new(500, GENERIC_500)),
        ),
        // A WAF that blocks the shapes (they carry delimiters and operators,
        // not ASCII alphanumerics): the block page diverges from the controls
        // (the diff member can fire alone) but carries no engine error text,
        // so the signature misses and mode "all" keeps the run quiet.
        Fixture::new(
            SSTI_ERR,
            "trap_waf",
            Case::Trap("waf-block"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            waf(erroring(q()), q()),
        ),
        // Budget cap: the baseline and the two controls fit, the second
        // payload does not — the run ends inconclusive, never "clean".
        Fixture::new(
            SSTI_ERR,
            "budget_cut",
            Case::Twin,
            Expect::InconclusiveBecause("budget exhausted"),
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::ok(RESULTS)),
        )
        .patch("max_requests = 20", "max_requests = 4"),
    ]
}

crate::fixture_tests!(
    "ssti-error-signal";
    tp, twin, trap_help_text, trap_generic_error, trap_waf, budget_cut
);
crate::standard_tests!("ssti-error-signal");
