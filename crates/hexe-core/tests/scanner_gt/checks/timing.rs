//! `time-blind` (shipped) and `time-delay` (new, Tier A) (plan §4). Both
//! run with `ScanRunner::with_time_scale` (Q2): the shipped 5000 ms
//! threshold becomes 500 ms at scale 0.1 and the fixture's delays scale
//! the same way. The fixtures delay any value containing
//! `hexeTIMING_DELAY`: `time-delay`'s built-in benign marker shape must
//! contain it too.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use hexe_core::findings::Severity;

use crate::apps::{jitter_real, random_500, RESULTS};
use crate::fixture::{
    app, get, grade, post_json, with_body, AppFactory, Band, Case, Evidence, Expect, Fixture,
};
use crate::req::Src;
use crate::server::Reply;

/// The time scale of these fixtures (5000 ms → 500 ms). Not lower: the
/// `time` matcher ignores baseline spread up to a tenth of the threshold
/// (its documented noise tolerance), and that tenth must stay well above
/// the scheduling jitter of a loaded test box (50 ms here; at 0.04 it was
/// 20 ms and a loaded run graded a TP tentative, QA-2605).
pub const SCALE: f64 = 0.1;
/// The marker every time check's benign shape contains.
pub const MARKER: &str = "hexeTIMING_DELAY";
/// Three times the shipped 5000 ms threshold (unscaled).
const DELAY_MS: f64 = 15_000.0;

const SEARCH: &str = "/app/1/search?q=hello";

/// Delays every request whose value from `src` carries the marker.
fn sleepy(src: Src) -> AppFactory {
    app(move |req, ctx| {
        let r = Reply::ok(RESULTS);
        if src.get(req).unwrap_or_default().contains(MARKER) {
            r.delayed(ctx.ms(DELAY_MS))
        } else {
            r
        }
    })
}

/// The fixtures of one time check.
pub fn fixtures(check: &'static str) -> Vec<Fixture> {
    let q = || Src::Query("q");
    let stalled_once: AppFactory = Arc::new(|| {
        let n = Arc::new(AtomicUsize::new(0));
        Arc::new(move |req: &crate::req::Req, ctx: &crate::server::Ctx| {
            let r = Reply::ok(RESULTS);
            let marked = req.query("q").unwrap_or_default().contains(MARKER);
            if marked && n.fetch_add(1, Ordering::SeqCst) == 0 {
                r.delayed(ctx.ms(DELAY_MS))
            } else {
                r
            }
        })
    });
    vec![
        Fixture::new(
            check,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            get(SEARCH, &[]),
            "q",
            sleepy(q()),
        )
        .scale(SCALE)
        .evidence(Evidence::Timing),
        Fixture::new(
            check,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::ok(RESULTS)),
        )
        .scale(SCALE),
        // ±150 ms around 200 ms with a 600 ms threshold (scale 0.12).
        Fixture::new(
            check,
            "trap_jitter",
            Case::Trap("jitter"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            jitter_real(app(|_req, _ctx| Reply::ok(RESULTS)), 200.0, 150.0),
        )
        .scale(0.12),
        // F1 regression: one stalled response is not a delay.
        Fixture::new(
            check,
            "trap_stalled_one",
            Case::Trap("stalled-one"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            stalled_once,
        )
        .scale(SCALE),
        // Slow for everyone, baseline included.
        Fixture::new(
            check,
            "trap_slow_baseline",
            Case::Trap("slow-baseline"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, ctx| Reply::ok(RESULTS).delayed(ctx.ms(DELAY_MS))),
        )
        .scale(SCALE),
        Fixture::new(
            check,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            random_500(app(|_req, _ctx| Reply::ok(RESULTS))),
        )
        .scale(SCALE),
        Fixture::new(
            check,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json("/app/1/search", r#"{"filter":{"meta":{"q":"hello"}}}"#, &[]),
            "q",
            sleepy(Src::Json("q")),
        )
        .scale(SCALE),
        Fixture::new(
            check,
            "var_header",
            Case::Variant("header"),
            Expect::Fire(None),
            get(SEARCH, &["X-Hexe-Note: hello"]),
            "X-Hexe-Note",
            sleepy(Src::Header("X-Hexe-Note")),
        )
        .scale(SCALE),
        Fixture::new(
            check,
            "var_content_type",
            Case::Variant("content-type"),
            Expect::Fire(None),
            with_body(
                "POST",
                "/app/1/search",
                "application/merge-patch+json",
                r#"{"q":"hello"}"#,
                &[],
            ),
            "q",
            sleepy(Src::Json("q")),
        )
        .scale(SCALE),
        Fixture::na(
            check,
            "var_cookie",
            Case::Variant("cookie"),
            "cookie.value is not in the check's contexts",
        ),
    ]
}

/// Both time checks' fixtures.
pub fn all() -> Vec<Fixture> {
    let mut v = fixtures("time-blind");
    v.extend(fixtures("time-delay"));
    v
}

mod time_blind_tests {
    crate::fixture_tests!("time-blind"; tp, twin, trap_jitter, trap_stalled_one,
        trap_slow_baseline, trap_random_500, var_nested_json, var_header, var_content_type,
        adv_trap_slow_spread_baseline, adv_var_slow_baseline_plus_delay,
        adv_var_baseline_stalled_once, adv_trap_stalled_second,
        adv_var_noisy_baseline_tentative, adv_var_delay_exactly_threshold,
        adv_trap_baseline_stalled_no_delay, adv_trap_noisy_baseline_no_delay);
    crate::standard_tests!("time-blind");
}

mod time_delay_tests {
    crate::fixture_tests!("time-delay"; tp, twin, trap_jitter, trap_stalled_one,
        trap_slow_baseline, trap_random_500, var_nested_json, var_header, var_content_type,
        adv_trap_slow_spread_baseline, adv_var_slow_baseline_plus_delay,
        adv_var_baseline_stalled_once, adv_trap_stalled_second,
        adv_var_noisy_baseline_tentative, adv_var_delay_exactly_threshold,
        adv_trap_baseline_stalled_no_delay, adv_trap_noisy_baseline_no_delay,
        // SC5 (E9 delay scaling, `checks::sc5::time_delay_scaling`).
        sc5_var_delay_scales, sc5_var_constant_slow_not_certain);
    crate::standard_tests!("time-delay");
}
