//! SC6 adversarial cases (phase 4, QA): hostile fixtures for the race and
//! rate checks — slow, hanging and chunked replies, a marker split across
//! reads, a 429 in the middle of a race or a run, `Connection: close`,
//! oversized parameters, CR/LF and regex metacharacters in parameters — and
//! the coordinator's reading of the generic-marker rule pinned from both
//! sides. Every run is scope-attached to the in-scope listener only; the
//! budget and "no panic, ends in time" bars hold on each.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hexe_core::scanner::{ScanError, Verdict};
use hexe_core::send::SendParams;

use crate::assert::{describe, fixture, report_of, run_or_panic};
use crate::checks::sc6::{
    coupon, login, Coupon, CouponOpts, Limit, ACCOUNT_SAFE, SUCCESS_MARKER, WINDOW_MS,
};
use crate::fixture::{budget, Fixture, Run, RunOpts};
use crate::req::Req;
use crate::server::{App, Body, Ctx, Reply};

const LO: &str = "limit-overrun";
const PD: &str = "parallel-divergence";
const RLM: &str = "rate-limit-missing";

/// One instance of a factory's app.
fn one(f: crate::fixture::AppFactory) -> App {
    f()
}

/// Wraps `inner` so the `n`-th request (1-based, arrival order) gets
/// `special` instead.
fn nth(inner: App, n: usize, special: impl Fn(&Req, &Ctx) -> Reply + Send + Sync + 'static) -> App {
    let seen = Arc::new(AtomicUsize::new(0));
    Arc::new(move |req: &Req, ctx: &Ctx| {
        let k = seen.fetch_add(1, Ordering::SeqCst) + 1;
        if k == n {
            special(req, ctx)
        } else {
            inner(req, ctx)
        }
    })
}

/// The standing bars: nothing out of scope, the stated budget, counted ==
/// answered, and the run ended in time.
fn bars(f: &Fixture, run: &Run) {
    assert_eq!(run.server.out_count(), 0, "{}: scope", f.id);
    let max = budget(f.check);
    assert!(
        run.server.in_count() <= max,
        "{}: budget: {} answered",
        f.id,
        run.server.in_count()
    );
    if let Ok(r) = &run.report {
        assert!(
            r.requests_sent <= max,
            "{}: budget: {} counted",
            f.id,
            r.requests_sent
        );
    }
    assert!(
        run.elapsed < Duration::from_secs(25),
        "{}: took {:?}",
        f.id,
        run.elapsed
    );
}

fn with_app(app: App) -> RunOpts {
    RunOpts {
        app: Some(app),
        ..RunOpts::default()
    }
}

fn verdict(f: &Fixture, run: &Run) -> Verdict {
    report_of(f, run).verdict.clone()
}

// --- the generic-marker rule (coordinator decision, both sides) --------------------

/// Every copy succeeds with an identical answer (no limit held at all
/// under the race): the marker matches every response, the answers do not
/// differ, so the issue still fires.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn generic_rule_all_identical_successes_still_fire() {
    let f = fixture(LO, "tp");
    let run = run_or_panic(&f, RunOpts::default()).await;
    bars(&f, &run);
    let r = report_of(&f, &run);
    let issue = r
        .issue()
        .unwrap_or_else(|| panic!("no issue: {}", describe(&r.verdict)));
    let sum = issue.hit.set_summary.as_ref().expect("a set summary");
    assert_eq!(
        sum.matched, sum.total,
        "this side needs every copy to succeed ({} of {})",
        sum.matched, sum.total
    );
}

/// A marker shared by success and refusal ("Coupon") over answers that
/// differ: inconclusive, with the too-generic reason.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn generic_rule_shared_marker_over_differing_answers_is_inconclusive() {
    let f = fixture(LO, "trap_generic_marker");
    let run = run_or_panic(&f, RunOpts::default()).await;
    bars(&f, &run);
    match verdict(&f, &run) {
        Verdict::Inconclusive { reason } => {
            assert!(reason.contains("generic"), "reason: {reason}")
        }
        v => panic!("{}: {}", f.id, describe(&v)),
    }
}

// --- limit-overrun: hostile replies ------------------------------------------------

/// The success text split across two chunks (two reads) is still found.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lo_marker_split_across_reads_still_fires() {
    let f = fixture(LO, "tp");
    let inner = one(coupon(Coupon::Racy, CouponOpts::default()));
    let app: App = Arc::new(move |req: &Req, ctx: &Ctx| {
        let r = inner(req, ctx);
        let Body::Bytes(b) = &r.body else { return r };
        match crate::req::find(b, b"Coupon applied") {
            Some(at) => r.clone().chunked_at(&[at + 6]),
            None => r,
        }
    });
    let run = run_or_panic(&f, with_app(app)).await;
    bars(&f, &run);
    let v = verdict(&f, &run);
    assert!(v.matched(), "{}: no issue: {}", f.id, describe(&v));
}

/// One copy answered 429 in the middle of the race: the others still
/// redeemed twice or more, so the overrun is still reported.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lo_a_429_mid_race_still_fires() {
    let f = fixture(LO, "tp");
    let app = nth(
        one(coupon(Coupon::Racy, CouponOpts::default())),
        3,
        |_, ctx| {
            Reply::new(429, "Too many requests")
                .header("Retry-After", "1")
                .delayed(ctx.ms(WINDOW_MS))
        },
    );
    let run = run_or_panic(&f, with_app(app)).await;
    bars(&f, &run);
    let v = verdict(&f, &run);
    assert!(v.matched(), "{}: no issue: {}", f.id, describe(&v));
}

/// A locked coupon with a 429 mid-race stays quiet (one success).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lo_locked_with_a_429_mid_race_is_quiet() {
    let f = fixture(LO, "twin");
    let app = nth(
        one(coupon(Coupon::Locked, CouponOpts::default())),
        3,
        |_, _| Reply::new(429, "Too many requests").header("Retry-After", "1"),
    );
    let run = run_or_panic(&f, with_app(app)).await;
    bars(&f, &run);
    let v = verdict(&f, &run);
    assert!(!v.matched(), "{}: unexpected issue: {}", f.id, describe(&v));
}

/// One copy of the race never finishes its body (a stalled reply): the run
/// ends within the timeout, never panics, and does not call a locked coupon
/// an overrun.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lo_a_stalled_copy_ends_in_time() {
    for (slug, mode) in [("tp", Coupon::Racy), ("twin", Coupon::Locked)] {
        let f = fixture(LO, slug);
        let app = nth(one(coupon(mode, CouponOpts::default())), 2, |_, _| {
            let mut r = Reply::ok("");
            r.body = Body::Endless;
            r
        });
        let run = run_or_panic(
            &f,
            RunOpts {
                app: Some(app),
                params: Some(SendParams {
                    timeout: Some(Duration::from_secs(3)),
                    max_response_body: None,
                }),
                ..RunOpts::default()
            },
        )
        .await;
        bars(&f, &run);
        if mode == Coupon::Locked {
            let v = verdict(&f, &run);
            assert!(!v.matched(), "{}: unexpected issue: {}", f.id, describe(&v));
        }
    }
}

/// Slow replies (each copy answered after 2 windows): the race still
/// overlaps at the app, so it still fires.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lo_slow_replies_still_fire() {
    let f = fixture(LO, "tp");
    let inner = one(coupon(Coupon::Racy, CouponOpts::default()));
    let app: App = Arc::new(move |req: &Req, ctx: &Ctx| inner(req, ctx).delayed(ctx.ms(WINDOW_MS)));
    let run = run_or_panic(&f, with_app(app)).await;
    bars(&f, &run);
    let v = verdict(&f, &run);
    assert!(v.matched(), "{}: no issue: {}", f.id, describe(&v));
}

// --- limit-overrun: hostile parameters ---------------------------------------------

async fn lo_with_marker(slug: &str, marker: &str) -> (Fixture, Run) {
    let f = fixture(LO, slug);
    let run = run_or_panic(
        &f,
        RunOpts {
            check_params: Some(vec![(SUCCESS_MARKER, marker.to_owned())]),
            ..RunOpts::default()
        },
    )
    .await;
    (f, run)
}

/// The marker is literal text: regex metacharacters never widen it. On the
/// locked twin "Coupon.*used" read as a regex would match nine refusals.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lo_marker_metacharacters_are_literal() {
    for marker in ["Coupon.*used", "(Coupon|already)", "((((", "Coupon \\w+"] {
        let (f, run) = lo_with_marker("twin", marker).await;
        bars(&f, &run);
        match &run.report {
            Ok(r) => assert!(
                !r.verdict.matched(),
                "{}: marker {marker:?} read as a pattern: {}",
                f.id,
                describe(&r.verdict)
            ),
            Err(ScanError::ParamRefused { name, .. }) => assert_eq!(name, SUCCESS_MARKER),
            Err(e) => panic!("{}: marker {marker:?}: {e}", f.id),
        }
    }
}

/// An oversized marker is refused before any send.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lo_oversized_marker_is_refused_before_any_send() {
    let (f, run) = lo_with_marker("tp", &"Coupon applied ".repeat(400)).await;
    match &run.report {
        Err(ScanError::ParamRefused { name, .. }) => assert_eq!(name, SUCCESS_MARKER),
        Err(e) => panic!("{}: {e}", f.id),
        Ok(r) => panic!("{}: a 6 KB marker ran: {}", f.id, describe(&r.verdict)),
    }
    assert_eq!(run.server.in_count(), 0, "{}: sent", f.id);
}

/// CR/LF in the marker never reaches a request (it is only ever a pattern)
/// and never panics: refused, or the run sends the request unmodified.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lo_crlf_marker_never_reaches_a_request() {
    let (f, run) = lo_with_marker("tp", "Coupon applied\r\nX-Injected: hexe").await;
    bars(&f, &run);
    for r in run.server.log.lock().unwrap().iter() {
        assert!(
            crate::req::find(&r.raw, b"X-Injected").is_none(),
            "{}: the marker reached a request",
            f.id
        );
    }
    if let Err(e) = &run.report {
        assert!(
            matches!(e, ScanError::ParamRefused { .. }),
            "{}: unexpected error {e}",
            f.id
        );
    }
}

// --- rate-limit-missing --------------------------------------------------------------

/// One 429 in the middle of the run (attempt 4 only) is throttling: quiet.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rlm_a_single_429_mid_run_is_quiet() {
    let f = fixture(RLM, "tp");
    let app = nth(one(login(Limit::None, false)), 4, |_, _| {
        Reply::new(429, "<html><body><p>Slow down.</p></body></html>").header("Retry-After", "2")
    });
    let run = run_or_panic(&f, with_app(app)).await;
    bars(&f, &run);
    let v = verdict(&f, &run);
    assert!(!v.matched(), "{}: unexpected issue: {}", f.id, describe(&v));
}

/// `Connection: close` on every answer: each attempt needs a new
/// connection; the missing limit is still reported.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rlm_connection_close_still_fires() {
    let f = fixture(RLM, "tp");
    let inner = one(login(Limit::None, false));
    let app: App = Arc::new(move |req: &Req, ctx: &Ctx| inner(req, ctx).close());
    let run = run_or_panic(&f, with_app(app)).await;
    bars(&f, &run);
    let v = verdict(&f, &run);
    assert!(v.matched(), "{}: no issue: {}", f.id, describe(&v));
}

/// Slow answers (300 ms each) do not let the run outpace its rate or its
/// budget, and the missing limit is still reported.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rlm_slow_replies_still_fire() {
    let f = fixture(RLM, "tp");
    let inner = one(login(Limit::None, false));
    let app: App =
        Arc::new(move |req: &Req, ctx: &Ctx| inner(req, ctx).delayed(Duration::from_millis(300)));
    let run = run_or_panic(&f, with_app(app)).await;
    bars(&f, &run);
    let v = verdict(&f, &run);
    assert!(v.matched(), "{}: no issue: {}", f.id, describe(&v));
}

/// A chunked answer that cuts the throttling text across reads is still
/// read as throttling.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rlm_throttling_text_split_across_reads_is_quiet() {
    let f = fixture(RLM, "twin");
    let inner = one(login(Limit::LockoutText, false));
    let app: App = Arc::new(move |req: &Req, ctx: &Ctx| {
        let r = inner(req, ctx);
        let Body::Bytes(b) = &r.body else { return r };
        match crate::req::find(b, b"too many failed") {
            Some(at) => r.clone().chunked_at(&[at + 4]),
            None => r,
        }
    });
    let run = run_or_panic(&f, with_app(app)).await;
    bars(&f, &run);
    let v = verdict(&f, &run);
    assert!(!v.matched(), "{}: unexpected issue: {}", f.id, describe(&v));
}

/// `account_safe`: ` TRUE ` (trimmed, case folded) runs; CR/LF, an
/// oversized value or `true` plus junk are refused before any send.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rlm_account_safe_hostile_values() {
    let f = fixture(RLM, "tp");
    let go = |v: String| {
        let f = f.clone();
        async move {
            run_or_panic(
                &f,
                RunOpts {
                    check_params: Some(vec![(ACCOUNT_SAFE, v)]),
                    ..RunOpts::default()
                },
            )
            .await
        }
    };
    let run = go(" TRUE ".into()).await;
    bars(&f, &run);
    assert!(
        verdict(&f, &run).matched(),
        "` TRUE ` should run: {}",
        describe(&verdict(&f, &run))
    );
    for bad in [
        "true\r\nX-Injected: 1".to_owned(),
        "true".repeat(1000),
        "truex".to_owned(),
        "tru".to_owned(),
    ] {
        let run = go(bad.clone()).await;
        match &run.report {
            Err(ScanError::ParamRefused { name, .. }) => assert_eq!(name, ACCOUNT_SAFE),
            Ok(r) if matches!(r.verdict, Verdict::NotApplicable { .. }) => {}
            Err(e) => panic!("{bad:.20?}: unexpected error {e}"),
            Ok(r) => panic!("{bad:.20?} ran: {}", describe(&r.verdict)),
        }
        assert_eq!(run.server.in_count(), 0, "{bad:.20?}: sent");
    }
}

// --- parallel-divergence ---------------------------------------------------------------

/// `Connection: close` and slow answers: the divergence under the race is
/// still seen; a steady app stays quiet.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pd_connection_close_and_slow_replies() {
    for (slug, fire) in [("tp", true), ("twin", false)] {
        let f = fixture(PD, slug);
        let inner = (f.app)();
        let app: App = Arc::new(move |req: &Req, ctx: &Ctx| {
            inner(req, ctx).delayed(Duration::from_millis(200)).close()
        });
        let run = run_or_panic(&f, with_app(app)).await;
        bars(&f, &run);
        let v = verdict(&f, &run);
        assert_eq!(v.matched(), fire, "{}: {}", f.id, describe(&v));
    }
}

/// A stalled copy in the race: the run ends in time and does not report a
/// steady app.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pd_a_stalled_copy_ends_in_time() {
    let f = fixture(PD, "twin");
    let arrivals: Arc<Mutex<Vec<Instant>>> = Arc::default();
    // (arrival order only)
    let inner = (f.app)();
    let a = arrivals.clone();
    let app: App = Arc::new(move |req: &Req, ctx: &Ctx| {
        let n = {
            let mut a = a.lock().unwrap();
            a.push(Instant::now());
            a.len()
        };
        // The sixth request is a race copy (after baseline + 2 controls).
        if n == 6 {
            let mut r = Reply::ok("");
            r.body = Body::Endless;
            r
        } else {
            inner(req, ctx)
        }
    });
    let run = run_or_panic(
        &f,
        RunOpts {
            app: Some(app),
            params: Some(SendParams {
                timeout: Some(Duration::from_secs(3)),
                max_response_body: None,
            }),
            ..RunOpts::default()
        },
    )
    .await;
    bars(&f, &run);
    let v = verdict(&f, &run);
    assert!(
        !v.matched(),
        "{}: a stalled copy read as divergence: {}",
        f.id,
        describe(&v)
    );
}
