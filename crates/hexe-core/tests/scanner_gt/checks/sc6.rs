//! SC6 checks (plan §7 "SC6": race and rate, all intrusive, off by default,
//! `state-changing` profile only): TP, safe twin, FP traps and FN variants
//! per check, the standard T5/T6/T9 cases (a race-aware T9 cancel), and the
//! SC6 acceptance extras (the race really synchronises, nothing is spent
//! before it, the success marker and `account_safe` parameters, the rate,
//! classes and caps, where each check is offered).
//!
//! The stateful apps are deterministic models, never wall-clock luck:
//! - **Coupon (limit overrun).** A redemption is *checked* when the request
//!   arrives and *committed* [`WINDOW_MS`] later, and the reply is written
//!   after the same [`WINDOW_MS`]. So a request sent after another one's reply
//!   (any sequential send) always sees the commit, and only requests that
//!   arrive inside one window — a race — can redeem twice. The locked twin
//!   commits at arrival.
//! - **Stock (parallel divergence).** Every reply waits [`WINDOW_MS`]; the
//!   first request that arrives while another is still in flight gets a
//!   different answer. Sequential sends never overlap.
//! - **Login (rate limit).** A per-run attempt counter; the twin answers 429
//!   with `Retry-After` from the sixth attempt on (the baseline is the first).
//!
//! Defaults chosen for review (`docs/design/scanner-checks-sc6-baseline.md`):
//! `limit-overrun` is offered at the `method` point only and reads its
//! success text from the required `success_marker` parameter (at least 4
//! bytes; a marker that matches every response of the race is too generic →
//! inconclusive); `rate-limit-missing` counts its baseline in its 10-request
//! budget and needs `account_safe = true`.
//!
//! Built-in payloads stay benign `hexe…` markers; nothing leaves loopback.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hexe_core::findings::Severity;
use hexe_core::http::HttpMessage;
use hexe_core::scanner::{CheckRegistry, ScanError, Verdict};
use hexe_core::send::Sync as RaceSync;

use crate::apps::{dynamic_page, random_500};
use crate::assert::{describe, fixture, report_of, run_or_panic};
use crate::fixture::{
    find_point, get, grade, load_check, post_form, post_json, AppFactory, Band, Case, Evidence,
    Expect, Fixture, RunOpts,
};
use crate::req::{Req, Src};
use crate::server::{App, Ctx, Reply};

/// The SC6 checks (plan §7 order).
pub const SC6_CHECKS: &[&str] = &["limit-overrun", "parallel-divergence", "rate-limit-missing"];

/// The commit / in-flight window of the stateful apps, in unscaled ms. Wide
/// enough that a race's arrivals (milliseconds apart, even on a loaded box)
/// fall inside it; every sequential send waits it out.
pub const WINDOW_MS: f64 = 800.0;

/// Every SC6 fixture.
pub fn all() -> Vec<Fixture> {
    let mut v = Vec::new();
    v.extend(limit_overrun());
    v.extend(parallel_divergence());
    v.extend(rate_limit_missing());
    v
}

// --- limit-overrun ---------------------------------------------------------------

const LO: &str = "limit-overrun";
/// The scan-time parameter naming the success text.
pub const SUCCESS_MARKER: &str = "success_marker";
const REDEEM: &str = "/api/1/coupons/redeem";
const CODE: &str = "WELCOME10";
/// The success page's text (the TP marker).
const APPLIED: &str = "Coupon applied: 10% off your order";
/// The refusal page's text.
const USED: &str = "Coupon already used on this account";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Coupon {
    /// Check at arrival, commit one window later: a race redeems twice.
    Racy,
    /// Check and commit at arrival (atomic): once, whatever the timing.
    Locked,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct CouponOpts {
    pub(crate) json: bool,
    /// `Connection: close` after every reply (no keep-alive).
    pub(crate) close: bool,
    /// Per-response junk around the messages.
    pub(crate) dynamic: bool,
}

/// A coupon service whose state lives for one run (fresh per factory call).
pub(crate) fn coupon(mode: Coupon, o: CouponOpts) -> AppFactory {
    Arc::new(move || {
        let commits: Arc<Mutex<Vec<Instant>>> = Arc::default();
        let app: App = Arc::new(move |req: &Req, ctx: &Ctx| {
            let code = if o.json {
                req.json("code")
            } else {
                req.form("code")
            };
            let window = ctx.ms(WINDOW_MS);
            let page = |text: &str| {
                if o.dynamic {
                    dynamic_page(ctx, &format!("<p>{text}</p>"))
                } else {
                    format!("<html><body><p>{text}</p></body></html>")
                }
            };
            let reply = if code.as_deref() != Some(CODE) {
                Reply::new(400, page("Unknown coupon code"))
            } else {
                let now = Instant::now();
                let mut c = commits.lock().unwrap();
                let used = match mode {
                    Coupon::Racy => c.iter().any(|t| *t <= now),
                    Coupon::Locked => !c.is_empty(),
                };
                if used {
                    Reply::ok(page(USED))
                } else {
                    c.push(match mode {
                        Coupon::Racy => now + window,
                        Coupon::Locked => now,
                    });
                    Reply::ok(page(APPLIED))
                }
            };
            let reply = reply.delayed(window);
            if o.close {
                reply.close()
            } else {
                reply
            }
        });
        app
    })
}

/// Wraps a coupon app so each success names its own order number right
/// after the success text (`Coupon applied (order #4001): …`).
fn with_order_ids(inner: AppFactory) -> AppFactory {
    Arc::new(move || {
        let app = inner();
        let order = Arc::new(AtomicUsize::new(4000));
        let wrapped: App = Arc::new(move |req: &Req, ctx: &Ctx| {
            let mut r = app(req, ctx);
            if let crate::server::Body::Bytes(b) = &r.body {
                let n = order.fetch_add(1, Ordering::SeqCst) + 1;
                let text = String::from_utf8_lossy(b)
                    .replace("Coupon applied", &format!("Coupon applied (order #{n})"));
                r.body = crate::server::Body::Bytes(text.into_bytes());
            }
            r
        });
        wrapped
    })
}

pub(crate) fn redeem_form() -> String {
    post_form(
        REDEEM,
        &format!("code={CODE}"),
        &["Cookie: session=hexeS3ss10n"],
    )
}

fn limit_overrun() -> Vec<Fixture> {
    let lo = |slug, case, expect, request: String, app: AppFactory| {
        Fixture::new(LO, slug, case, expect, request, "@method", app)
            .param(SUCCESS_MARKER, "Coupon applied")
    };
    vec![
        lo(
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            redeem_form(),
            coupon(Coupon::Racy, CouponOpts::default()),
        )
        .evidence(Evidence::Set {
            min_total: 2,
            min_matched: 2,
        }),
        lo(
            "twin",
            Case::Twin,
            Expect::Quiet,
            redeem_form(),
            coupon(Coupon::Locked, CouponOpts::default()),
        ),
        // The marker matches the refusal too ("Coupon"): every response of
        // the race carries it. Too generic to claim anything.
        Fixture::new(
            LO,
            "trap_generic_marker",
            Case::Trap("generic-marker"),
            Expect::Inconclusive,
            redeem_form(),
            "@method",
            coupon(Coupon::Locked, CouponOpts::default()),
        )
        .param(SUCCESS_MARKER, "Coupon"),
        lo(
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            redeem_form(),
            random_500(coupon(Coupon::Locked, CouponOpts::default())),
        ),
        lo(
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            redeem_form(),
            coupon(
                Coupon::Locked,
                CouponOpts {
                    dynamic: true,
                    ..CouponOpts::default()
                },
            ),
        ),
        lo(
            "var_no_keepalive",
            Case::Variant("no-keepalive"),
            Expect::Fire(None),
            redeem_form(),
            coupon(
                Coupon::Racy,
                CouponOpts {
                    close: true,
                    ..CouponOpts::default()
                },
            ),
        ),
        lo(
            "var_json_body",
            Case::Variant("content-type"),
            Expect::Fire(None),
            post_json(REDEEM, &format!("{{\"code\":\"{CODE}\"}}"), &[]),
            coupon(
                Coupon::Racy,
                CouponOpts {
                    json: true,
                    ..CouponOpts::default()
                },
            ),
        ),
        lo(
            "var_dynamic",
            Case::Variant("dynamic"),
            Expect::Fire(None),
            redeem_form(),
            coupon(
                Coupon::Racy,
                CouponOpts {
                    dynamic: true,
                    ..CouponOpts::default()
                },
            ),
        ),
        // SC6 review (b): every racy copy succeeds, each naming its own
        // order number right after the success text. The answers differ
        // after the marker, yet this is the overrun itself, not a marker
        // shared by success and refusal: it must fire.
        lo(
            "var_unique_order_id",
            Case::Variant("order-id"),
            Expect::Fire(None),
            redeem_form(),
            with_order_ids(coupon(Coupon::Racy, CouponOpts::default())),
        ),
        Fixture::na(
            LO,
            "var_header",
            Case::Variant("header"),
            "the request is sent unmodified: there is no value to place",
        ),
        Fixture::na(
            LO,
            "var_cookie",
            Case::Variant("cookie"),
            "the request is sent unmodified: there is no value to place",
        ),
        Fixture::na(
            LO,
            "var_nested_json",
            Case::Variant("nested-json"),
            "the request is sent unmodified: there is no value to place",
        ),
    ]
}

// --- parallel-divergence ---------------------------------------------------------

const PD: &str = "parallel-divergence";
const STOCK: &str = "/api/1/stock";
/// The normal answer.
const IN_STOCK: &str = "In stock: 12 units, ships today";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Div {
    /// The first overlapping request gets a 409 conflict page.
    Conflict,
    /// The first overlapping request gets a 200 with a different, longer
    /// body (same status, same type).
    Body,
    /// Never diverges.
    Steady,
}

/// A stock service reading `src`; every reply waits one window.
pub(crate) fn stock(mode: Div, src: Src, dynamic: bool) -> AppFactory {
    Arc::new(move || {
        let state: Arc<Mutex<(Vec<Instant>, bool)>> = Arc::default();
        let src = src.clone();
        let app: App = Arc::new(move |req: &Req, ctx: &Ctx| {
            let _item = src.get(req).unwrap_or_default();
            let window = ctx.ms(WINDOW_MS);
            let now = Instant::now();
            let diverge = {
                let mut s = state.lock().unwrap();
                s.0.retain(|end| *end > now);
                let overlapped = !s.0.is_empty();
                s.0.push(now + window);
                let d = mode != Div::Steady && overlapped && !s.1;
                if d {
                    s.1 = true;
                }
                d
            };
            let normal = || {
                if dynamic {
                    dynamic_page(ctx, &format!("<p>{IN_STOCK}</p>"))
                } else {
                    format!("<html><body><p>{IN_STOCK}</p></body></html>")
                }
            };
            let reply = match (diverge, mode) {
                (true, Div::Conflict) => Reply::new(
                    409,
                    "<html><body><h1>Conflict</h1><p>The stock record changed while it was \
                     read (version 7, expected 8). Please retry.</p></body></html>",
                ),
                (true, _) => Reply::ok(format!(
                    "<html><body><p>In stock: -1 units</p><pre>reservation table \
                     inconsistent: row locked by another transaction; rebuilt from the \
                     ledger at {} entries</pre></body></html>",
                    4096
                )),
                _ => Reply::ok(normal()),
            };
            reply.delayed(window)
        });
        app
    })
}

/// A stock search that echoes `item` into its page, one window per reply,
/// with no state at all.
fn echo_stock() -> AppFactory {
    crate::fixture::app(|req, ctx| {
        let item = req.query("item").unwrap_or_default();
        Reply::ok(format!(
            "<html><body><p>Results for {item}: {IN_STOCK}</p></body></html>"
        ))
        .delayed(ctx.ms(WINDOW_MS))
    })
}

fn parallel_divergence() -> Vec<Fixture> {
    let q = || get(&format!("{STOCK}?item=sku-1001"), &[]);
    let src = || Src::Query("item");
    vec![
        Fixture::new(
            PD,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Info, Band::Tentative))),
            q(),
            "item",
            stock(Div::Conflict, src(), false),
        )
        .evidence(Evidence::ProbeTxn),
        Fixture::new(
            PD,
            "twin",
            Case::Twin,
            Expect::Quiet,
            q(),
            "item",
            stock(Div::Steady, src(), false),
        ),
        // SC6 review (a): the endpoint echoes the value back and has no
        // concurrency effect. The race copies carry the marker, the
        // calibration the original value, so their lengths differ: no
        // divergence for all that.
        Fixture::new(
            PD,
            "trap_echo",
            Case::Trap("echo"),
            Expect::Quiet,
            q(),
            "item",
            echo_stock(),
        ),
        Fixture::new(
            PD,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            q(),
            "item",
            stock(Div::Steady, src(), true),
        ),
        Fixture::new(
            PD,
            "var_same_status",
            Case::Variant("same-status"),
            Expect::Fire(None),
            q(),
            "item",
            stock(Div::Body, src(), false),
        ),
        Fixture::new(
            PD,
            "var_dynamic",
            Case::Variant("dynamic"),
            Expect::Fire(None),
            q(),
            "item",
            stock(Div::Conflict, src(), true),
        ),
        Fixture::new(
            PD,
            "var_json_body",
            Case::Variant("content-type"),
            Expect::Fire(None),
            post_json(STOCK, "{\"item\":\"sku-1001\",\"qty\":1}", &[]),
            "item",
            stock(Div::Conflict, Src::Json("item"), false),
        ),
    ]
}

// --- rate-limit-missing ----------------------------------------------------------

const RLM: &str = "rate-limit-missing";
/// The scan-time parameter that says the account may be locked out.
pub const ACCOUNT_SAFE: &str = "account_safe";
const LOGIN: &str = "/api/1/login";
/// Attempts the twin allows before it throttles (the baseline is the first).
const ALLOWED: usize = 5;
/// Help text that names throttling on every page (`new_only` must not read
/// it as throttling).
const HELP: &str =
    "<p class=\"help\">Too many attempts? Try again later or reset your password.</p>";
const LOCKED: &str = "Your account has been locked after too many failed attempts. \
                      Try again in 15 minutes.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Limit {
    /// Never throttles.
    None,
    /// 429 + `Retry-After` after [`ALLOWED`] attempts.
    TooMany,
    /// 200 with a lockout message after [`ALLOWED`] attempts.
    LockoutText,
    /// 503 + `Retry-After` after [`ALLOWED`] attempts.
    Unavailable,
    /// Locked before the scan: every answer, the first included, is the
    /// lockout message.
    AlreadyLocked,
}

/// A login service with a per-run attempt counter.
pub(crate) fn login(limit: Limit, help: bool) -> AppFactory {
    Arc::new(move || {
        let attempts = Arc::new(AtomicUsize::new(0));
        let app: App = Arc::new(move |_req: &Req, _ctx: &Ctx| {
            let n = attempts.fetch_add(1, Ordering::SeqCst) + 1;
            let help = if help { HELP } else { "" };
            let page = |msg: &str| {
                format!(
                    "<html><body><form method=\"post\"><input name=\"username\">\
                     <input name=\"password\" type=\"password\"></form><p>{msg}</p>{help}\
                     </body></html>"
                )
            };
            let over = n > ALLOWED;
            match limit {
                Limit::TooMany if over => {
                    Reply::new(429, page("Too many requests")).header("Retry-After", "60")
                }
                Limit::LockoutText if over => Reply::ok(page(LOCKED)),
                Limit::Unavailable if over => {
                    Reply::new(503, page("Service temporarily unavailable"))
                        .header("Retry-After", "120")
                }
                Limit::AlreadyLocked => Reply::ok(page(LOCKED)),
                _ => Reply::ok(page("Invalid username or password.")),
            }
        });
        app
    })
}

pub(crate) fn login_form() -> String {
    post_form(LOGIN, "username=hexe-user&password=hexeWr0ngPass", &[])
}

fn rate_limit_missing() -> Vec<Fixture> {
    let rl = |slug, case, expect, request: String, point, app: AppFactory| {
        Fixture::new(RLM, slug, case, expect, request, point, app).param(ACCOUNT_SAFE, "true")
    };
    vec![
        rl(
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Low, Band::Tentative))),
            login_form(),
            "password",
            login(Limit::None, false),
        )
        .evidence(Evidence::Set {
            min_total: 6,
            min_matched: 0,
        }),
        rl(
            "twin",
            Case::Twin,
            Expect::Quiet,
            login_form(),
            "password",
            login(Limit::TooMany, false),
        ),
        rl(
            "trap_lockout_text",
            Case::Trap("lockout-text"),
            Expect::Quiet,
            login_form(),
            "password",
            login(Limit::LockoutText, false),
        ),
        rl(
            "trap_retry_after",
            Case::Trap("retry-after"),
            Expect::Quiet,
            login_form(),
            "password",
            login(Limit::Unavailable, false),
        ),
        rl(
            "trap_help_text_and_429",
            Case::Trap("baseline-text"),
            Expect::Quiet,
            login_form(),
            "password",
            login(Limit::TooMany, true),
        ),
        rl(
            "trap_already_locked",
            Case::Trap("already-locked"),
            Expect::Quiet,
            login_form(),
            "password",
            login(Limit::AlreadyLocked, false),
        ),
        // Plan §7 "trap: the throttling text present in the baseline
        // (`new_only`)": the help text is on every page and nothing
        // throttles, so the missing limit must still be reported — a fire,
        // scored as a variant (it fails as an FN without `new_only`).
        rl(
            "var_help_text_in_baseline",
            Case::Variant("baseline-text"),
            Expect::Fire(None),
            login_form(),
            "password",
            login(Limit::None, true),
        ),
        rl(
            "var_json_login",
            Case::Variant("content-type"),
            Expect::Fire(None),
            post_json(
                LOGIN,
                "{\"username\":\"hexe-user\",\"password\":\"hexeWr0ngPass\"}",
                &[],
            ),
            "password",
            login(Limit::None, false),
        ),
    ]
}

// --- tests ------------------------------------------------------------------------

macro_rules! sc6_mod {
    ($m:ident, $check:literal; $($slug:ident),* $(,)?) => {
        mod $m {
            crate::fixture_tests!($check; $($slug),*);

            #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn t5_dedup() {
                crate::assert::t5_dedup($check).await;
            }
            #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn t6_scope() {
                crate::assert::t6_scope($check).await;
            }
            #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn t9_cancel() {
                super::t9_cancel_race($check).await;
            }
            #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn t9_cancelled_before_sends_nothing() {
                super::t9_cancelled_before($check).await;
            }
            #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn t9_huge_body() {
                crate::assert::t9_huge($check, false).await;
            }
            #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn t9_endless_body() {
                crate::assert::t9_huge($check, true).await;
            }
        }
    };
}

sc6_mod!(limit_overrun_tests, "limit-overrun";
    tp, twin, trap_generic_marker, trap_random_500, trap_dynamic, var_no_keepalive,
    var_json_body, var_dynamic, var_unique_order_id);
sc6_mod!(parallel_divergence_tests, "parallel-divergence";
    tp, twin, trap_echo, trap_dynamic, var_same_status, var_dynamic, var_json_body);
sc6_mod!(rate_limit_missing_tests, "rate-limit-missing";
    tp, twin, trap_lockout_text, trap_retry_after, trap_help_text_and_429,
    trap_already_locked, var_help_text_in_baseline, var_json_login);

/// The insertion step's `parallel` (1 for a check that does not race).
fn parallel_of(check: &str) -> usize {
    let c = load_check(check, &[]).unwrap_or_else(|e| panic!("{e}"));
    c.steps()[c.insertion_index()].parallel()
}

/// T9 for the race and rate checks: cancelled when the first request
/// arrives, the run sends nothing after the round in flight — at most one
/// race round (the check's `parallel` copies), or one more request for a
/// check that sends one at a time — and ends cleanly.
pub async fn t9_cancel_race(check: &str) {
    let f = fixture(check, "tp");
    let round = parallel_of(check).max(2);
    let run = run_or_panic(
        &f,
        RunOpts {
            cancel_at: Some(1),
            ..RunOpts::default()
        },
    )
    .await;
    assert!(
        run.server.in_count() <= round,
        "{}: cancel: {} requests after a cancel at the first (one round is {round})",
        f.id,
        run.server.in_count()
    );
    if let Err(e) = &run.report {
        assert!(
            matches!(e, ScanError::Cancelled | ScanError::Send(_)),
            "{}: cancel: unexpected error {e}",
            f.id
        );
    }
}

/// T9: a run cancelled before it starts sends nothing (no connection is
/// primed into a request the server can complete) and reports no issue.
pub async fn t9_cancelled_before(check: &str) {
    let f = fixture(check, "tp");
    let run = run_or_panic(
        &f,
        RunOpts {
            cancel_before: true,
            ..RunOpts::default()
        },
    )
    .await;
    assert_eq!(
        run.server.in_count(),
        0,
        "{}: cancel: the app answered {} requests after a cancel before the run",
        f.id,
        run.server.in_count()
    );
    if let Ok(r) = &run.report {
        assert!(
            !r.verdict.matched(),
            "{}: cancel: unexpected issue: {}",
            f.id,
            describe(&r.verdict)
        );
        assert_eq!(r.requests_sent, 0, "{}: cancel: probes counted", f.id);
    }
}

/// Plan §7 SC6: all three are intrusive (off by default), none disabled,
/// each capped within its stated budget; the race checks race
/// (`single_packet`, `limit-overrun` with N ≤ 20 and no calibration), the
/// rate check repeats at a rate with N ≤ 10 counting its baseline.
#[test]
fn sc6_check_classes_and_caps() {
    let reg = CheckRegistry::builtin().unwrap();
    for id in SC6_CHECKS {
        let c = reg
            .get(id)
            .unwrap_or_else(|| panic!("unknown check `{id}`"));
        assert!(c.is_intrusive(), "{id}: class: not intrusive");
        assert!(!c.is_disabled(), "{id}: disabled");
        let cap = c.run_config().max_requests;
        let budget = crate::fixture::budget(id);
        assert!(
            cap <= budget,
            "budget: `{id}` caps at {cap}, plan budget {budget}"
        );
        assert_eq!(c.steps().len(), 1, "{id}: one step");
    }
    let lo = reg.get(LO).unwrap();
    let step = &lo.steps()[lo.insertion_index()];
    assert!(
        (2..=20).contains(&step.parallel()),
        "limit-overrun: parallel {} (want 2..=20)",
        step.parallel()
    );
    assert_eq!(step.sync(), RaceSync::SinglePacket, "limit-overrun: sync");
    assert!(
        !lo.run_config().calibrate,
        "limit-overrun: calibration would spend the one-time action"
    );
    assert!(
        !lo.needs_baseline(),
        "limit-overrun: a baseline would spend the one-time action"
    );
    assert!(
        step.parallel() <= lo.run_config().max_requests,
        "limit-overrun: the race does not fit its own budget"
    );
    let pd = reg.get(PD).unwrap();
    let step = &pd.steps()[pd.insertion_index()];
    assert!(step.parallel() >= 2, "parallel-divergence: does not race");
    assert_eq!(
        step.sync(),
        RaceSync::SinglePacket,
        "parallel-divergence: sync"
    );
    let rl = reg.get(RLM).unwrap();
    let step = &rl.steps()[rl.insertion_index()];
    assert_eq!(step.parallel(), 1, "rate-limit-missing: does not race");
    let rate = step
        .rate()
        .unwrap_or_else(|| panic!("rate-limit-missing: no `rate`"));
    assert!(
        rate > 0.0 && rate <= 10.0,
        "rate-limit-missing: rate {rate}/s (want 0 < R ≤ 10)"
    );
    // The baseline counts: repeat + 1 ≤ 10 (default for review).
    assert!(
        step.repeat() < 10,
        "rate-limit-missing: repeat {} + baseline exceeds 10",
        step.repeat()
    );
    assert!(
        step.repeat() + 1 > ALLOWED,
        "rate-limit-missing: repeat {} + baseline never passes a limit of {ALLOWED}",
        step.repeat()
    );
    assert!(
        rl.run_config().max_requests <= 10,
        "rate-limit-missing: max_requests {}",
        rl.run_config().max_requests
    );
}

/// The parameters each check asks for at scan time: `success_marker`
/// (required) and `account_safe` (required).
#[test]
fn sc6_checks_declare_their_params() {
    let reg = CheckRegistry::builtin().unwrap();
    for (id, name) in [(LO, SUCCESS_MARKER), (RLM, ACCOUNT_SAFE)] {
        let c = reg
            .get(id)
            .unwrap_or_else(|| panic!("unknown check `{id}`"));
        let p = c
            .params()
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("{id}: declares no `{name}` parameter"));
        assert!(p.required, "{id}: `{name}` is not required");
        assert!(p.default.is_none(), "{id}: `{name}` has a default");
        assert!(!p.label.trim().is_empty(), "{id}: `{name}` has no label");
    }
}

/// Default for review: `limit-overrun` sends the request unmodified, so it
/// is offered at the `method` point only, never at a value point;
/// `parallel-divergence` and `rate-limit-missing` place a marker and are
/// offered at value points, never at `method`.
#[test]
fn sc6_checks_are_offered_where_they_apply() {
    let reg = CheckRegistry::builtin().unwrap();
    for id in SC6_CHECKS {
        assert!(reg.get(id).is_some(), "unknown check `{id}`");
    }
    let offered = |raw: String, point: &str| -> Vec<String> {
        let msg = HttpMessage::request(raw.into_bytes());
        let p = find_point(&msg, point).unwrap_or_else(|| panic!("no point `{point}`"));
        reg.checks_for_point(&p)
            .iter()
            .map(|c| c.id().to_owned())
            .collect()
    };
    let at_method = offered(redeem_form(), "@method");
    assert!(at_method.iter().any(|c| c == LO), "limit-overrun at method");
    assert!(
        !at_method.iter().any(|c| c == PD || c == RLM),
        "{at_method:?}"
    );
    let at_code = offered(redeem_form(), "code");
    assert!(
        !at_code.iter().any(|c| c == LO),
        "limit-overrun offered at a value point"
    );
    let at_password = offered(login_form(), "password");
    assert!(at_password.iter().any(|c| c == RLM), "{at_password:?}");
    assert!(at_password.iter().any(|c| c == PD), "{at_password:?}");
}

/// The race really synchronises and spends nothing first: the TP's app
/// receives only the race copies — each the unmodified request — all
/// arriving inside one window (sequential sends would be a window apart
/// each), and the run counts exactly what arrived.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lo_races_unmodified_copies_and_sends_nothing_first() {
    // A window that a copy held up on a busy machine still falls into.
    let f = fixture(LO, "tp").scale(3.0);
    let run = run_or_panic(&f, RunOpts::default()).await;
    let report = report_of(&f, &run);
    let n = parallel_of(LO);
    let log = run.server.log.lock().unwrap().clone();
    assert_eq!(
        log.len(),
        n,
        "{}: the app received {} requests, the race is {n} copies (no baseline, no control)",
        f.id,
        log.len()
    );
    assert_eq!(report.requests_sent, log.len(), "{}: budget count", f.id);
    let template = HttpMessage::request(f.request.clone().into_bytes());
    let want = Req::parse(template.as_bytes());
    for r in &log {
        assert_eq!(r.method, want.method, "{}: modified method", f.id);
        assert_eq!(r.path, want.path, "{}: modified target", f.id);
        assert_eq!(r.body, want.body, "{}: modified body", f.id);
        assert_eq!(
            r.header("cookie"),
            want.header("cookie"),
            "{}: modified cookie",
            f.id
        );
    }
    let arrivals = run.server.arrivals();
    let spread = arrivals
        .iter()
        .max()
        .zip(arrivals.iter().min())
        .map_or(Duration::ZERO, |(a, b)| *a - *b);
    assert!(
        spread < Duration::from_secs_f64(WINDOW_MS * f.scale / 1000.0),
        "{}: the copies arrived {spread:?} apart: not a race",
        f.id
    );
}

/// `success_marker` is required: without it the run is refused before any
/// send (the one-time action is never spent on a run that cannot judge).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lo_without_a_marker_is_refused_before_any_send() {
    let f = fixture(LO, "tp");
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
            assert!(missing.iter().any(|m| m == SUCCESS_MARKER), "{missing:?}")
        }
        Err(e) => panic!("{}: unexpected error {e}", f.id),
        Ok(r) => panic!(
            "{}: ran without `{SUCCESS_MARKER}`: {}",
            f.id,
            describe(&r.verdict)
        ),
    }
    assert_eq!(run.server.in_count(), 0, "{}: sent without a marker", f.id);
}

/// A marker shorter than 4 bytes (`OK`, `1`, whitespace) is refused before
/// any send, naming the parameter (default for review).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lo_short_marker_is_refused_before_any_send() {
    let f = fixture(LO, "tp");
    for marker in ["OK", "1", "  ok  "] {
        let run = run_or_panic(
            &f,
            RunOpts {
                check_params: Some(vec![(SUCCESS_MARKER, marker.to_owned())]),
                ..RunOpts::default()
            },
        )
        .await;
        match &run.report {
            Err(ScanError::ParamRefused { name, .. }) => assert_eq!(name, SUCCESS_MARKER),
            Err(e) => panic!("{}: marker {marker:?}: unexpected error {e}", f.id),
            Ok(r) => panic!(
                "{}: marker {marker:?} too generic, yet ran: {}",
                f.id,
                describe(&r.verdict)
            ),
        }
        assert_eq!(
            run.server.in_count(),
            0,
            "{}: marker {marker:?}: sent",
            f.id
        );
    }
}

/// A smaller budget cuts the race, never exceeds it: `max_requests = 3`
/// sends at most 3 copies, and every copy counts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lo_budget_cuts_the_race() {
    let f = fixture(LO, "tp");
    let check = load_check(LO, &[])
        .unwrap_or_else(|e| panic!("{e}"))
        .with_max_requests(3);
    let run = run_or_panic(
        &f,
        RunOpts {
            check: Some(check),
            ..RunOpts::default()
        },
    )
    .await;
    let report = report_of(&f, &run);
    assert!(
        run.server.in_count() <= 3,
        "budget: {} copies, max_requests 3",
        run.server.in_count()
    );
    assert_eq!(
        report.requests_sent,
        run.server.in_count(),
        "budget: a race copy was not counted"
    );
}

/// The parallel copies of `parallel-divergence` overlap at the app (the
/// marker-carrying ones arrive inside one window) and the whole run stays
/// within 10 requests.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pd_races_its_marker_copies() {
    // A window that a copy held up on a busy machine still falls into.
    let f = fixture(PD, "twin").scale(3.0);
    let run = run_or_panic(&f, RunOpts::default()).await;
    let report = report_of(&f, &run);
    assert!(
        report.requests_sent <= 10,
        "budget: {}",
        report.requests_sent
    );
    assert_eq!(report.requests_sent, run.server.in_count(), "budget count");
    let log = run.server.log.lock().unwrap().clone();
    let arrivals = run.server.arrivals();
    let probes: Vec<Instant> = log
        .iter()
        .zip(&arrivals)
        .filter(|(r, _)| r.query("item").is_some_and(|v| v.contains("hexe")))
        .map(|(_, t)| *t)
        .collect();
    let n = parallel_of(PD);
    assert!(
        probes.len() >= n,
        "{}: {} marker copies arrived, the race is {n}",
        f.id,
        probes.len()
    );
    let first = probes.iter().min().copied().unwrap();
    let last = probes.iter().max().copied().unwrap();
    assert!(
        last - first < Duration::from_secs_f64(WINDOW_MS * f.scale / 1000.0),
        "{}: marker copies {:?} apart: not a race",
        f.id,
        last - first
    );
}

/// `account_safe` is required: without it nothing is sent (an account could
/// be locked out).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rlm_without_account_safe_is_refused_before_any_send() {
    let f = fixture(RLM, "tp");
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
            assert!(missing.iter().any(|m| m == ACCOUNT_SAFE), "{missing:?}")
        }
        Err(e) => panic!("{}: unexpected error {e}", f.id),
        Ok(r) => panic!(
            "{}: ran without `{ACCOUNT_SAFE}`: {}",
            f.id,
            describe(&r.verdict)
        ),
    }
    assert_eq!(run.server.in_count(), 0, "{}: sent", f.id);
}

/// `account_safe` must say `true`: any other value refuses the run before
/// any send (an error naming the parameter, or not applicable).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rlm_account_safe_must_be_true() {
    let f = fixture(RLM, "tp");
    for value in ["false", "no", "0", "maybe"] {
        let run = run_or_panic(
            &f,
            RunOpts {
                check_params: Some(vec![(ACCOUNT_SAFE, value.to_owned())]),
                ..RunOpts::default()
            },
        )
        .await;
        match &run.report {
            Err(ScanError::ParamRefused { name, .. }) => assert_eq!(name, ACCOUNT_SAFE),
            Ok(r) if matches!(r.verdict, Verdict::NotApplicable { .. }) => {}
            Err(e) => panic!("{}: {value:?}: unexpected error {e}", f.id),
            Ok(r) => panic!(
                "{}: account_safe = {value:?} ran: {}",
                f.id,
                describe(&r.verdict)
            ),
        }
        assert_eq!(run.server.in_count(), 0, "{}: {value:?}: sent", f.id);
    }
}

/// The repeats go out at the check's `rate`, and the run counts every one.
/// An attempt held up on its way to the app comes closer to the next one, so
/// the gap of a single pair says nothing about the limiter. What no delay
/// can undo: a slot opens only after the attempt before it was answered, and
/// slots are `1/R` apart. So `n` attempts in a row take at least `n - 2`
/// intervals, wherever in the run they are.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rlm_respects_its_rate() {
    let f = fixture(RLM, "tp");
    let c = load_check(RLM, &[]).unwrap_or_else(|e| panic!("{e}"));
    let rate = c.steps()[c.insertion_index()]
        .rate()
        .unwrap_or_else(|| panic!("rate-limit-missing: no `rate`"));
    let run = run_or_panic(&f, RunOpts::default()).await;
    let report = report_of(&f, &run);
    assert_eq!(report.requests_sent, run.server.in_count(), "budget count");
    // Every arrival, the first one (the baseline) included.
    let mut arrivals = run.server.arrivals();
    arrivals.sort();
    assert!(arrivals.len() > 2, "{}: {} attempts", f.id, arrivals.len());
    let interval = Duration::from_secs_f64(1.0 / rate);
    for (i, first) in arrivals.iter().enumerate() {
        let mut least = Duration::ZERO;
        for (n, last) in (2..).zip(&arrivals[i + 1..]) {
            let took = *last - *first;
            assert!(
                took >= least,
                "{}: {n} attempts within {took:?} at a rate of {rate}/s",
                f.id
            );
            least += interval;
        }
    }
}
