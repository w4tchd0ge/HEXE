//! SC6 review regressions (tests first, coordinator 2026-12-07). The two
//! detection cases that are fixtures live in the catalogue
//! (`parallel-divergence/trap_echo`, `limit-overrun/var_unique_order_id`);
//! here: (c) a rerun whose lowered `max_requests` cuts `rate-limit-missing`
//! short is inconclusive, never "never throttled", and `Profile::run`
//! itself refuses intrusive members (defence in depth: the default run is
//! the one with intrusive checks off).

use std::time::Duration;

use hexe_core::history::{HistoryStore, StoreOptions};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::scanner::{
    load_intrusive_builtin_profiles, CheckRegistry, InsertionTarget, RunOverrides, ScanRunner,
    Verdict,
};
use hexe_core::scope::{Scope, ScopeRule, SharedScope};
use hexe_core::send::SendEngine;
use tokio_util::sync::CancellationToken;

use crate::assert::{describe, fixture, report_of, run_or_panic};
use crate::checks::sc6::{login, login_form, Limit};
use crate::fixture::{find_point, load_check, RunOpts};
use crate::server::{Ctx, Server};

/// (c) A Rerun with changes lowering `max_requests` to 5: the baseline and
/// four attempts never reach a limit of five, so the run cannot say the
/// endpoint is never throttled — inconclusive, budget exhausted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rlm_rerun_with_a_lower_budget_is_inconclusive() {
    let f = fixture("rate-limit-missing", "tp");
    let check = load_check(f.check, &[])
        .unwrap_or_else(|e| panic!("{e}"))
        .with_overrides(&RunOverrides {
            max_requests: Some(5),
            ..RunOverrides::default()
        })
        .expect("override");
    let run = run_or_panic(
        &f,
        RunOpts {
            check: Some(check),
            ..RunOpts::default()
        },
    )
    .await;
    let r = report_of(&f, &run);
    assert!(
        run.server.in_count() <= 5,
        "budget: {}",
        run.server.in_count()
    );
    match &r.verdict {
        Verdict::Inconclusive { reason } if reason.contains("budget") => {}
        v => panic!(
            "{}: a run cut to 5 of its 10 attempts ended {} (want inconclusive, budget)",
            f.id,
            describe(v)
        ),
    }
}

/// Defence in depth: `Profile::run` on the `state-changing` profile runs
/// none of its intrusive members (each outcome a refusal naming
/// "intrusive"), and nothing reaches the target — whatever params a caller
/// could not pass.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn profile_run_refuses_intrusive_members() {
    let profile = load_intrusive_builtin_profiles()
        .expect("load")
        .into_iter()
        .find(|p| p.id() == "state-changing")
        .expect("the state-changing profile");
    let server = Server::start(
        login(Limit::None, false)(),
        Ctx::new("sc6-review/profile", 1.0),
    )
    .await
    .expect("bind");
    let scope = SharedScope::new(
        Scope::new().include(
            ScopeRule::host("127.0.0.1")
                .and_then(|r| r.with_ports(&server.in_addr.port().to_string()))
                .expect("scope"),
        ),
    );
    let history = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .expect("history");
    let client = Client::new(ClientConfig {
        read_timeout: Duration::from_secs(5),
        ..ClientConfig::default()
    })
    .expect("client");
    let runner = ScanRunner::new(SendEngine::new(client))
        .with_scope(scope)
        .with_history(history);
    let msg = HttpMessage::request(login_form().into_bytes());
    let point = find_point(&msg, "password").expect("point");
    let target = InsertionTarget::at_point(
        Target::new(Scheme::Http, "127.0.0.1", server.in_addr.port()),
        msg,
        point,
    );
    let mut registry = CheckRegistry::builtin().expect("checks");
    profile.register_into(&mut registry);
    let outcomes = profile
        .run(
            &runner,
            &target,
            &registry,
            "sc6-review",
            &CancellationToken::new(),
        )
        .await;
    assert!(!outcomes.is_empty(), "the profile selected nothing");
    for o in &outcomes {
        match &o.result {
            Err(e) => assert!(
                e.to_string().to_ascii_lowercase().contains("intrusive"),
                "{}: refused, but not as intrusive: {e}",
                o.check_id
            ),
            Ok(r) => panic!(
                "{}: Profile::run ran an intrusive member: {}",
                o.check_id,
                describe(&r.verdict)
            ),
        }
    }
    assert_eq!(server.in_count(), 0, "a member reached the target");
}
