//! SC6 engine tests (plan §3 SC6, ideas §4.5 and §9), written before the
//! checks: the request budget holds against the race fan-out and the rate
//! probes (every copy and every repeat counts against `max_requests`, which
//! is never exceeded), a cancel stops a race round, and the `state-changing`
//! profile's core API (an intrusive built-in profile, never inside another
//! profile, offered only with intrusive checks enabled).
//!
//! The budget tests load small custom checks (independent of the SC6
//! built-ins) and run them through the same scope-attached runner as the
//! ground truth (`fixture::run`, in-scope listener only). Failures name
//! their reason: `budget`, `cancel`, `unimplemented: …`.

use hexe_core::scanner::{
    load_builtin_profiles, load_intrusive_builtin_profiles, offered_builtin_profiles,
    offered_profiles, Check, CheckRegistry, NoFileResolver, Profile, ProfileOffer, Verdict,
};

use crate::assert::describe;
use crate::checks::sc6::{coupon, redeem_form, stock, Coupon, CouponOpts, Div, SC6_CHECKS};
use crate::fixture::{app, get, Case, Expect, Fixture, Run, RunOpts};
use crate::req::Src;
use crate::server::Reply;

/// The profile id plan §3 SC6 names.
const STATE_CHANGING: &str = "state-changing";

// --- helpers ---------------------------------------------------------------------

/// A one-step race / repeat check with a detect that never fires.
fn race_check(
    payloads: &[&str],
    parallel: usize,
    repeat: usize,
    rate: Option<f64>,
    calibrate: bool,
    max: usize,
) -> Check {
    let payloads = payloads
        .iter()
        .map(|p| format!("\"{p}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let rate = rate.map(|r| format!("rate = {r:?}\n")).unwrap_or_default();
    let toml = format!(
        r#"
[check]
id = "sc6-engine"
name = "SC6 budget probe"
kind = "sequence"
severity = "info"
contexts = ["param.value"]
payloads = [{payloads}]

[check.detect]
on = "race"
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["never-there-sc6"]

[check.run]
calibrate = {calibrate}
max_requests = {max}

[[check.step]]
id = "race"
source = "insertion"
parallel = {parallel}
sync = "single_packet"
repeat = {repeat}
{rate}"#
    );
    Check::from_toml(toml.as_bytes(), &NoFileResolver)
        .unwrap_or_else(|e| panic!("HARNESS ERROR: the SC6 engine check does not load: {e}"))
}

fn shell(slug: &'static str) -> Fixture {
    Fixture::new(
        "sc6-engine",
        slug,
        Case::Tp,
        Expect::NoIssue,
        get("/api/1/search?q=shoes", &[]),
        "q",
        app(|_req, _ctx| Reply::ok("<html><body><p>ok</p></body></html>")),
    )
}

async fn go(f: &Fixture, check: Check, opts: RunOpts) -> Run {
    crate::assert::run_or_panic(
        f,
        RunOpts {
            check: Some(check),
            skip_offer_check: true,
            ..opts
        },
    )
    .await
}

/// The budget bar: the app never answered more than `max`, and the run
/// counted every request the app answered.
fn assert_budget(run: &Run, max: usize) {
    let sent = match &run.report {
        Ok(r) => r.requests_sent,
        Err(e) => panic!("run error: {e}"),
    };
    assert!(
        run.server.in_count() <= max,
        "budget: the app answered {} requests, max_requests {max}",
        run.server.in_count()
    );
    assert!(
        sent <= max,
        "budget: {sent} requests counted, max_requests {max}"
    );
    assert_eq!(
        sent,
        run.server.in_count(),
        "budget: {sent} counted, the app answered {}: a copy went uncounted",
        run.server.in_count()
    );
}

// --- budget: the race fan-out --------------------------------------------------------

/// Every copy of a race counts: 6 copies, 6 requests.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn race_fan_out_counts_every_copy() {
    let f = shell("race_count");
    let run = go(
        &f,
        race_check(&["hexeRace1"], 6, 1, None, false, 20),
        RunOpts::default(),
    )
    .await;
    assert_budget(&run, 20);
    assert_eq!(
        run.server.in_count(),
        6,
        "budget: the race sent {}",
        run.server.in_count()
    );
}

/// A race wider than the budget is cut to it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn race_fan_out_never_exceeds_max_requests() {
    let f = shell("race_cap");
    let run = go(
        &f,
        race_check(&["hexeRace1"], 8, 1, None, false, 5),
        RunOpts::default(),
    )
    .await;
    assert_budget(&run, 5);
}

/// Calibration spends budget first; the race gets only what is left.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn race_after_calibration_fits_what_is_left() {
    let f = shell("race_after_calibration");
    let run = go(
        &f,
        race_check(&["hexeRace1"], 8, 1, None, true, 6),
        RunOpts::default(),
    )
    .await;
    assert_budget(&run, 6);
}

/// `parallel × repeat` never exceeds the budget.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn race_times_repeat_never_exceeds_max_requests() {
    let f = shell("race_repeat");
    let run = go(
        &f,
        race_check(&["hexeRace1"], 4, 4, None, false, 10),
        RunOpts::default(),
    )
    .await;
    assert_budget(&run, 10);
}

/// Several payloads, each a race: the run stops at the budget, and a race
/// cut below its own width (or a payload never raced) is not a clean miss:
/// `Inconclusive("budget exhausted")` (default for review; plan §14 R2).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn races_cut_by_the_budget_are_inconclusive() {
    let f = shell("race_payloads");
    let run = go(
        &f,
        race_check(
            &["hexeRace1", "hexeRace2", "hexeRace3"],
            4,
            1,
            None,
            false,
            9,
        ),
        RunOpts::default(),
    )
    .await;
    assert_budget(&run, 9);
    let r = run.report.as_ref().unwrap();
    match &r.verdict {
        Verdict::Inconclusive { reason } if reason.contains("budget exhausted") => {}
        v => panic!(
            "budget: a race cut by the budget ended {} (want inconclusive, budget exhausted)",
            describe(v)
        ),
    }
}

// --- budget: the rate probes ---------------------------------------------------------

/// `repeat` at a `rate` stops at the budget and counts every probe.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rate_probes_never_exceed_max_requests() {
    let f = shell("rate_cap");
    let run = go(
        &f,
        race_check(&["hexeRate1"], 1, 20, Some(200.0), false, 6),
        RunOpts::default(),
    )
    .await;
    assert_budget(&run, 6);
}

/// The baseline and controls count too: with calibration the repeats get
/// only what is left.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rate_probes_share_the_budget_with_the_baseline() {
    let f = shell("rate_baseline");
    let run = go(
        &f,
        race_check(&["hexeRate1"], 1, 20, Some(200.0), true, 6),
        RunOpts::default(),
    )
    .await;
    assert_budget(&run, 6);
}

// --- cancel --------------------------------------------------------------------------

/// Cancelled before the run, a race primes nothing the server can complete.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn race_cancelled_before_sends_nothing() {
    let f = shell("race_cancel_before");
    let run = go(
        &f,
        race_check(&["hexeRace1"], 6, 1, None, false, 20),
        RunOpts {
            cancel_before: true,
            ..RunOpts::default()
        },
    )
    .await;
    assert_eq!(
        run.server.in_count(),
        0,
        "cancel: the app answered {} requests",
        run.server.in_count()
    );
}

/// Cancelled when the first copy arrives, the round in flight lands and no
/// later payload's race is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn race_cancelled_mid_run_sends_no_further_round() {
    let f = shell("race_cancel_mid");
    let run = go(
        &f,
        race_check(
            &["hexeRace1", "hexeRace2", "hexeRace3"],
            4,
            1,
            None,
            false,
            20,
        ),
        RunOpts {
            cancel_at: Some(1),
            ..RunOpts::default()
        },
    )
    .await;
    assert!(
        run.server.in_count() <= 4,
        "cancel: {} requests after a cancel inside the first round of 4",
        run.server.in_count()
    );
}

// --- the state-changing profile ------------------------------------------------------

fn state_changing() -> Profile {
    load_intrusive_builtin_profiles()
        .expect("intrusive built-in profiles load")
        .into_iter()
        .find(|p| p.id() == STATE_CHANGING)
        .unwrap_or_else(|| panic!("unimplemented: no built-in `{STATE_CHANGING}` profile"))
}

/// Plan §3 SC6 / ideas §9: the `state-changing` profile bundles the three
/// SC6 checks, every member is intrusive, and every member loads.
#[test]
fn state_changing_profile_bundles_the_race_and_rate_checks() {
    let p = state_changing();
    assert!(p.member_errors().is_empty(), "{:?}", p.member_errors());
    let mut registry = CheckRegistry::builtin().expect("built-in checks load");
    p.register_into(&mut registry);
    assert!(
        p.missing_members(&registry).is_empty(),
        "{:?}",
        p.missing_members(&registry)
    );
    let ids = p.member_ids();
    for c in SC6_CHECKS {
        assert!(ids.contains(c), "`{STATE_CHANGING}` lacks `{c}`: {ids:?}");
    }
    for check in p.selected_checks(&registry) {
        assert!(
            check.is_intrusive(),
            "`{STATE_CHANGING}` bundles non-intrusive `{}`",
            check.id()
        );
    }
    // The race must not be cut by the profile's per-member cap.
    if let Some(cap) = p.options().max_requests {
        assert!(
            cap >= 20,
            "`{STATE_CHANGING}` caps members at {cap} (< limit-overrun's 20)"
        );
    }
}

/// Never part of another profile: no ordinary built-in profile is the
/// `state-changing` one or bundles any of its members (the Apprentice's
/// `scan` resolves profiles from `load_builtin_profiles` only).
#[test]
fn state_changing_is_never_inside_another_profile() {
    let ordinary = load_builtin_profiles().expect("built-in profiles load");
    for p in &ordinary {
        assert_ne!(
            p.id(),
            STATE_CHANGING,
            "`{STATE_CHANGING}` among the ordinary profiles"
        );
        let mut registry = CheckRegistry::builtin().expect("built-in checks load");
        p.register_into(&mut registry);
        for c in p.selected_checks(&registry) {
            assert!(
                !SC6_CHECKS.contains(&c.id()) && !c.is_intrusive(),
                "profile `{}` bundles `{}`",
                p.id(),
                c.id()
            );
        }
        for id in p.member_ids() {
            assert!(
                !SC6_CHECKS.contains(&id),
                "profile `{}` names `{id}`",
                p.id()
            );
        }
    }
    for p in load_intrusive_builtin_profiles().expect("intrusive profiles load") {
        assert!(
            !ordinary.iter().any(|o| o.id() == p.id()),
            "`{}` is both intrusive and ordinary",
            p.id()
        );
    }
}

/// Offered only with intrusive checks enabled; without them the offer is
/// exactly today's `offered_builtin_profiles`.
#[test]
fn state_changing_is_offered_only_with_intrusive_checks() {
    for oast_backend in [false, true] {
        let off = offered_profiles(ProfileOffer {
            oast_backend,
            intrusive_checks: false,
        })
        .expect("offer");
        let ids = |v: &[Profile]| v.iter().map(|p| p.id().to_owned()).collect::<Vec<_>>();
        assert_eq!(
            ids(&off),
            ids(&offered_builtin_profiles(oast_backend).expect("offer")),
            "oast {oast_backend}: the offer without intrusive checks changed"
        );
        for p in &off {
            let mut registry = CheckRegistry::builtin().expect("built-in checks load");
            p.register_into(&mut registry);
            assert!(
                !p.selected_checks(&registry)
                    .iter()
                    .any(|c| c.is_intrusive()),
                "`{}` offered with intrusive checks off",
                p.id()
            );
        }
        let on = offered_profiles(ProfileOffer {
            oast_backend,
            intrusive_checks: true,
        })
        .expect("offer");
        assert!(
            on.iter().any(|p| p.id() == STATE_CHANGING),
            "unimplemented: `{STATE_CHANGING}` not offered with intrusive checks on (oast {oast_backend}): {:?}",
            ids(&on)
        );
        for p in &off {
            assert!(
                on.iter().any(|q| q.id() == p.id()),
                "`{}` dropped when intrusive checks are on",
                p.id()
            );
        }
    }
}

// --- harness sanity: the fixture models under today's race engine ---------------------
//
// These pass before the SC6 checks exist: they prove the deterministic
// models do what the fixtures claim with the engine as it is (a custom race
// at the `code` value re-sending the coupon code itself), so a failing SC6
// fixture later points at the check, not at the model.

/// A custom check that sends `payload` at the point, `parallel` copies at
/// once (or `repeat` one after another) and fires when `pattern` matches at
/// least `min` responses of the set.
fn model_check(payload: &str, parallel: usize, repeat: usize, pattern: &str, min: usize) -> Check {
    let toml = format!(
        r#"
[check]
id = "sc6-model"
name = "SC6 model probe"
kind = "sequence"
severity = "info"
contexts = ["param.value", "body.form.value"]
payloads = ["{payload}"]

[check.detect]
on = "race"
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["{pattern}"]
  min_matched = {min}

[check.run]
calibrate = false
max_requests = 20

[[check.step]]
id = "race"
source = "insertion"
parallel = {parallel}
sync = "single_packet"
repeat = {repeat}
"#
    );
    Check::from_toml(toml.as_bytes(), &NoFileResolver)
        .unwrap_or_else(|e| panic!("HARNESS ERROR: the model check does not load: {e}"))
}

async fn model_fires(f: &Fixture, check: Check) -> bool {
    let run = go(f, check, RunOpts::default()).await;
    match &run.report {
        Ok(r) => r.verdict.matched(),
        Err(e) => panic!("HARNESS ERROR: {e}"),
    }
}

fn coupon_shell(slug: &'static str, mode: Coupon) -> Fixture {
    Fixture::new(
        "sc6-model",
        slug,
        Case::Tp,
        Expect::NoIssue,
        redeem_form(),
        "code",
        coupon(mode, CouponOpts::default()),
    )
}

/// The racy coupon redeems twice under a race, never when sent one after
/// another; the locked twin redeems once either way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn model_coupon_double_spends_only_under_a_race() {
    let race = || model_check("WELCOME10", 6, 1, "Coupon applied", 2);
    let serial = || model_check("WELCOME10", 1, 6, "Coupon applied", 2);
    assert!(
        model_fires(&coupon_shell("racy_race", Coupon::Racy), race()).await,
        "HARNESS ERROR: the racy coupon did not double-spend under a race"
    );
    assert!(
        !model_fires(&coupon_shell("racy_serial", Coupon::Racy), serial()).await,
        "HARNESS ERROR: the racy coupon double-spent without a race"
    );
    assert!(
        !model_fires(&coupon_shell("locked_race", Coupon::Locked), race()).await,
        "HARNESS ERROR: the locked coupon double-spent"
    );
    let mut no_keepalive = coupon_shell("racy_close", Coupon::Racy);
    no_keepalive.app = coupon(
        Coupon::Racy,
        CouponOpts {
            close: true,
            ..CouponOpts::default()
        },
    );
    assert!(
        model_fires(&no_keepalive, race()).await,
        "HARNESS ERROR: the racy coupon without keep-alive did not double-spend"
    );
}

/// The stock service diverges once under a race and never sequentially.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn model_stock_diverges_only_under_a_race() {
    let shell = |slug, mode| {
        Fixture::new(
            "sc6-model",
            slug,
            Case::Tp,
            Expect::NoIssue,
            get("/api/1/stock?item=sku-1001", &[]),
            "item",
            stock(mode, Src::Query("item"), false),
        )
    };
    let race = || model_check("hexeP4r", 6, 1, "Conflict", 1);
    let serial = || model_check("hexeP4r", 1, 6, "Conflict", 1);
    assert!(
        model_fires(&shell("conflict_race", Div::Conflict), race()).await,
        "HARNESS ERROR: the stock model did not diverge under a race"
    );
    assert!(
        !model_fires(&shell("conflict_serial", Div::Conflict), serial()).await,
        "HARNESS ERROR: the stock model diverged without a race"
    );
    assert!(
        !model_fires(&shell("steady_race", Div::Steady), race()).await,
        "HARNESS ERROR: the steady stock model diverged"
    );
}
