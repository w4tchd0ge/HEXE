//! SC8.b — the authorization differential, the `none` identity only
//! (`docs/design/scanner-sc8.md` §2, `docs/design/scanner-checks-sc8-baseline.md`),
//! tests first.
//!
//! The authorization-differential check replays a chosen request as identity
//! **B** and flags rows where B gets the owner's answer. This pass builds the
//! `none` identity: B = anonymous, i.e. every credential header
//! ([`redact::SECRET_HEADERS`]) stripped before replay. No stored secrets are
//! involved — `none` sends no secret.
//!
//! Shape of `session-not-enforced`: a single check at a structural point
//! (`path.full`) with a **negated `diff`** on status + body similarity, so it
//! fires when the anonymous replay does **not** diverge from the owner's
//! answer. New in SC8.b: a `[check.identity]` table (strip credential headers,
//! apply B), `ScanSpec.identity` (`none` resolves; `row:`/`cred:` parse but
//! wait for SC8.d), GET/HEAD only (other methods refused as intrusive), and
//! dedup by path template in the `IssueBook`.
//!
//! Written against the Phase-2 compile stub: the `Identity` enum and the
//! `ScanSpec.identity` field exist, but `[check.identity]` is still an unknown
//! key and no runner strips credentials. So the two stub tests (QA-2840,
//! QA-2841) pass and every behavioural test fails at the check load
//! (`unimplemented: [check.identity] …`) or with `no issue` — the right
//! reasons. QA ids QA-2840..QA-2854.

use hexe_core::history::HistoryId;
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::redact::SECRET_HEADERS;
use hexe_core::scanner::{
    path_template, Check, Identity, IssueBook, NoFileResolver, ScanError, ScanSpec, TaskBook,
    Verdict,
};

use crate::fixture::{app, find_point, AppFactory, Case, Expect, Fixture, Run, RunOpts};
use crate::req::Req;
use crate::server::Reply;

// ---- the authorization-differential check -----------------------------------

/// The session cookie value every authenticated fixture row carries. Benign,
/// over 8 chars (so `redact::mask_secret` would mask it), and never a real
/// secret; the secret sweep (QA-2854) proves it leaves no artifact.
const AUTH_COOKIE: &str = "hexeSESSIONsecret0owner1042";

/// The owner-only body the authenticated user sees. Its presence on an
/// anonymous replay is the lead.
const OWNER_BODY: &str =
    "<html><body><h1>Account 1042</h1><p>owner hexe-user · balance 1200</p></body></html>";

/// The owner-only JSON body (FN variant: an API answer).
const OWNER_JSON: &str = r#"{"id":1042,"owner":"hexe-user","balance":1200,"email":"a@hexe.test"}"#;

/// The authorization-differential check TOML (identity `none`). Anchored at
/// the whole path (`path.full`): the identity rewrite is request-level, not a
/// value swap. `unmodified = true` — the probe is the request under test with
/// identity B applied, not a payload.
fn authz_toml() -> String {
    r#"
[check]
id = "authorization-differential"
name = "Resource answers without the request's credentials"
kind = "single"
severity = "info"
tags = ["access-control"]
contexts = ["path.full"]
description = "The response did not change when the request's credentials were removed."
verify = "Is this resource meant to be reachable without credentials? If the body belongs to the signed-in user, authorization is not enforced here."
remediation = "Enforce the caller's identity and ownership before the handler runs."
references = ["CWE-862", "CWE-639"]

[check.identity]
identity = "none"

[check.when]
method = ["GET", "HEAD"]
status = [200]

[check.detect]
mode = "all"
  [[check.detect.of]]
  type = "diff"
  negate = true
  dimensions = ["status", "body_similarity"]

[check.run]
calibrate = true
unmodified = true
max_requests = 5
"#
    .to_owned()
}

/// Loads the authorization-differential check, or fails naming the unbuilt
/// feature (`[check.identity]` is still an unknown key today).
fn load_authz() -> Check {
    Check::from_toml(authz_toml().as_bytes(), &NoFileResolver)
        .unwrap_or_else(|e| panic!("unimplemented: [check.identity] does not load: {e}"))
}

// ---- fixture apps ------------------------------------------------------------

/// Whether the probe carries the valid session cookie.
fn authed(req: &Req) -> bool {
    req.cookie("session").as_deref() == Some(AUTH_COOKIE)
}

/// Broken owner-only page: the handler never checks the session, so it hands
/// the owner body to anyone (the TP and FN shapes).
fn owner_only_broken() -> AppFactory {
    app(|_req, _ctx| Reply::ok(OWNER_BODY))
}

/// Broken owner-only JSON endpoint (FN variant: a JSON API body).
fn owner_only_broken_json() -> AppFactory {
    app(|_req, _ctx| Reply::ok(OWNER_JSON).ctype("application/json"))
}

/// Correctly gated page: the owner body with a session, 403 without (the safe
/// twin).
fn owner_only_safe() -> AppFactory {
    app(|req, _ctx| {
        if authed(req) {
            Reply::ok(OWNER_BODY)
        } else {
            Reply::new(403, "<html><body><h1>Forbidden</h1></body></html>")
        }
    })
}

/// Correctly gated page whose authenticated body carries per-response junk
/// (an FP trap: dynamic content must not read as "the credential did not
/// matter"). Anonymous still gets 403.
fn dynamic_safe() -> AppFactory {
    app(|req, ctx| {
        if authed(req) {
            Reply::ok(format!(
                "{OWNER_BODY}<!-- nonce {} seq {} -->",
                ctx.token(),
                ctx.seq.load(std::sync::atomic::Ordering::SeqCst)
            ))
        } else {
            Reply::new(403, "<html><body><h1>Forbidden</h1></body></html>")
        }
    })
}

/// A 200 "please sign in" page for the anonymous caller (an FP trap: the
/// status matches but the body is not the owner's).
fn please_login() -> AppFactory {
    app(|req, _ctx| {
        if authed(req) {
            Reply::ok(OWNER_BODY)
        } else {
            Reply::ok(
                "<html><body><h1>Please sign in</h1><form action=/login></form></body></html>",
            )
        }
    })
}

/// A genuinely public page (the row carries no credentials; nothing to strip).
fn public_page() -> AppFactory {
    app(|_req, _ctx| Reply::ok("<html><body><h1>About us</h1><p>hexe shop</p></body></html>"))
}

// ---- request builders --------------------------------------------------------

/// `GET <target>` carrying the valid session cookie.
fn authed_get(target: &str) -> String {
    let cookie = format!("Cookie: session={AUTH_COOKIE}");
    crate::fixture::get(target, &[&cookie])
}

/// `POST <target>` carrying the valid session cookie (the method-gate case).
fn authed_post(target: &str) -> String {
    let cookie = format!("Cookie: session={AUTH_COOKIE}");
    crate::fixture::post_form(target, "note=hi", &[&cookie])
}

/// A fixture shell for the authorization-differential check at `path.full`.
fn shell(slug: &'static str, request: String, app: AppFactory) -> Fixture {
    Fixture::new(
        "authorization-differential",
        slug,
        Case::Tp,
        Expect::NoIssue,
        request,
        "@path.full",
        app,
    )
}

/// Runs the loaded check at the fixture's point (scope-attached, in-scope
/// listener only), never checking the dropdown (a check that is not yet a
/// built-in).
async fn go(f: &Fixture, check: &Check) -> Run {
    crate::assert::run_or_panic(
        f,
        RunOpts {
            check: Some(check.clone()),
            skip_offer_check: true,
            ..RunOpts::default()
        },
    )
    .await
}

/// The report of a run, or a panic naming the scan error.
fn report(run: &Run) -> &hexe_core::scanner::RunReport {
    match &run.report {
        Ok(r) => r,
        Err(e) => panic!("run error: {e}"),
    }
}

/// Every request the in-scope app received, in order.
fn log(run: &Run) -> Vec<Req> {
    run.server.log.lock().unwrap().clone()
}

// ---- QA-2840: the Identity enum (compile stub) -------------------------------

/// The enum parses `none` and defers `row:`/`cred:` to SC8.d (parsed, not
/// resolvable), and any other spelling is refused, never a silent anonymous.
#[test]
fn qa2840_identity_enum_parses_none_and_defers_row_and_cred() {
    assert_eq!(Identity::parse("none"), Some(Identity::None));
    assert_eq!(Identity::parse("  none "), Some(Identity::None));
    assert_eq!(Identity::parse("row:42"), Some(Identity::Row(42)));
    assert_eq!(
        Identity::parse("cred:keyring/op-1"),
        Some(Identity::Cred("keyring/op-1".to_owned()))
    );
    // Only `none` resolves in this pass.
    assert!(Identity::None.resolved());
    assert!(!Identity::Row(42).resolved());
    assert!(!Identity::Cred("x".to_owned()).resolved());
    // Default is anonymous.
    assert_eq!(Identity::default(), Identity::None);
    // Garbage and empty ids are refused (no silent fallback to anonymous).
    for bad in ["", "row:", "row:abc", "cred:", "anon", "row", "none2"] {
        assert_eq!(Identity::parse(bad), None, "{bad:?} parsed");
    }
}

// ---- QA-2841: ScanSpec carries the identity (compile stub) -------------------

/// A fresh `ScanSpec` defaults to the `none` (anonymous) identity; the field
/// exists so `scan_rows` can set it per batch.
#[test]
fn qa2841_scanspec_defaults_to_the_none_identity() {
    let msg = HttpMessage::request(authed_get("/account/1042").into_bytes());
    let point = find_point(&msg, "@path.full").expect("a path.full point");
    let check = Check::from_toml(
        br#"
[check]
id = "stub"
kind = "single"
severity = "info"
contexts = ["path.full"]
payloads = ["x"]
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "reflect"
"#,
        &NoFileResolver,
    )
    .expect("the stub check loads");
    let spec = ScanSpec::new(
        Target::new(Scheme::Http, "127.0.0.1", 9000),
        msg,
        point,
        check,
    );
    assert_eq!(spec.identity, Identity::None);
}

// ---- QA-2842: the check declares `[check.identity] identity = "none"` --------

/// The authorization-differential check loads with an `[check.identity]`
/// table. Fails today: `identity` is an unknown field.
#[test]
#[ignore = "deferred: authorization differential (SC8.b) not built — build halted by the automated safety check; owed per plan"]
fn qa2842_authz_check_loads_with_identity_none() {
    let check = load_authz();
    assert_eq!(check.id(), "authorization-differential");
    // A `cred:` identity must never be offered to the Apprentice; the `none`
    // check is the only one this pass ships.
    assert!(check.source_text().contains("[check.identity]"));
}

// ---- QA-2843: TP — the anonymous replay gets the owner's body ----------------

/// Owner-only body comes back on the anonymous replay: one issue, carrying
/// the probe txn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "deferred: authorization differential (SC8.b) not built — build halted by the automated safety check; owed per plan"]
async fn qa2843_tp_anonymous_replay_gets_owner_body_fires() {
    let check = load_authz();
    let f = shell("tp", authed_get("/account/1042"), owner_only_broken());
    let run = go(&f, &check).await;
    let r = report(&run);
    let Some(issue) = r.issue() else {
        panic!("no issue: {}", crate::assert::describe(&r.verdict));
    };
    assert_eq!(issue.check_id, "authorization-differential");
    // The anonymous probe must have been sent without the session cookie.
    let anon = log(&run)
        .into_iter()
        .find(|rq| rq.path == "/account/1042" && rq.cookie("session").is_none());
    assert!(
        anon.is_some(),
        "no credential-stripped probe was sent: {:?}",
        log(&run)
            .iter()
            .map(|r| r.header("cookie"))
            .collect::<Vec<_>>()
    );
    assert_eq!(run.server.out_count(), 0, "scope: egress");
}

// ---- QA-2844: safe twin — the anonymous replay gets 403 ----------------------

/// A correctly gated resource (403 without the session) stays quiet.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "deferred: authorization differential (SC8.b) not built — build halted by the automated safety check; owed per plan"]
async fn qa2844_safe_twin_anonymous_gets_403_is_quiet() {
    let check = load_authz();
    let f = shell("twin", authed_get("/account/1042"), owner_only_safe());
    let run = go(&f, &check).await;
    let r = report(&run);
    assert!(
        matches!(r.verdict, Verdict::NotMatched),
        "unexpected: {}",
        crate::assert::describe(&r.verdict)
    );
    // Not vacuous: the anonymous probe did go out (and got the 403).
    assert!(
        log(&run)
            .iter()
            .any(|rq| rq.path == "/account/1042" && rq.cookie("session").is_none()),
        "the credential-stripped probe was never sent"
    );
}

// ---- QA-2845: FP trap — a genuinely public row ------------------------------

/// A public row carries no credentials: there is nothing to strip, so the
/// check is not applicable (never a finding). Adds the one anonymous baseline
/// probe to tell it apart from an owner-only page.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "deferred: authorization differential (SC8.b) not built — build halted by the automated safety check; owed per plan"]
async fn qa2845_public_row_without_credentials_is_not_applicable() {
    let check = load_authz();
    let f = shell("public", crate::fixture::get("/about", &[]), public_page());
    let run = go(&f, &check).await;
    let r = report(&run);
    assert!(
        matches!(r.verdict, Verdict::NotApplicable { .. }),
        "a public row (no credentials to strip) must be not-applicable, got {}",
        crate::assert::describe(&r.verdict)
    );
}

// ---- QA-2846: FP trap — a dynamic page --------------------------------------

/// Per-response junk on the authenticated side does not read as "the
/// credential did not matter"; the resource is gated (403 anonymous) and the
/// check stays quiet.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "deferred: authorization differential (SC8.b) not built — build halted by the automated safety check; owed per plan"]
async fn qa2846_dynamic_safe_page_stays_quiet() {
    let check = load_authz();
    let f = shell("dynamic", authed_get("/account/1042"), dynamic_safe());
    let run = go(&f, &check).await;
    let r = report(&run);
    assert!(
        !matches!(r.verdict, Verdict::Matched(_)),
        "dynamic noise caused a false positive: {}",
        crate::assert::describe(&r.verdict)
    );
}

// ---- QA-2847: FP trap — a 200 "please log in" page --------------------------

/// The anonymous caller gets a 200, but the body is a login page, not the
/// owner's: the body-similarity dimension keeps it quiet.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "deferred: authorization differential (SC8.b) not built — build halted by the automated safety check; owed per plan"]
async fn qa2847_please_login_200_is_not_the_owner_body_quiet() {
    let check = load_authz();
    let f = shell("please-login", authed_get("/account/1042"), please_login());
    let run = go(&f, &check).await;
    let r = report(&run);
    assert!(
        !matches!(r.verdict, Verdict::Matched(_)),
        "a 200 login page read as the owner body: {}",
        crate::assert::describe(&r.verdict)
    );
}

// ---- QA-2848: FN variant — a JSON API body -----------------------------------

/// The owner body is JSON: the anonymous replay still gets it, and the check
/// fires.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "deferred: authorization differential (SC8.b) not built — build halted by the automated safety check; owed per plan"]
async fn qa2848_fn_variant_json_api_body_fires() {
    let check = load_authz();
    let f = shell(
        "json-api",
        authed_get("/api/v1/users/1042"),
        owner_only_broken_json(),
    );
    let run = go(&f, &check).await;
    let r = report(&run);
    assert!(
        r.issue().is_some(),
        "no issue on a JSON owner body: {}",
        crate::assert::describe(&r.verdict)
    );
}

// ---- QA-2849: FN variant — a path-param id -----------------------------------

/// The owner resource is addressed by a path-parameter id: the anonymous
/// replay still gets it, and the check fires.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "deferred: authorization differential (SC8.b) not built — build halted by the automated safety check; owed per plan"]
async fn qa2849_fn_variant_path_param_id_fires() {
    let check = load_authz();
    let f = shell(
        "path-param",
        authed_get("/orders/5571"),
        owner_only_broken(),
    );
    let run = go(&f, &check).await;
    let r = report(&run);
    assert!(
        r.issue().is_some(),
        "no issue on a path-param id resource: {}",
        crate::assert::describe(&r.verdict)
    );
}

// ---- QA-2850: GET/HEAD only — a POST row is refused --------------------------

/// A non-safe method is intrusive (the replay could change state); the check
/// refuses a POST row before any probe, never a finding.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "deferred: authorization differential (SC8.b) not built — build halted by the automated safety check; owed per plan"]
async fn qa2850_get_head_only_a_post_row_is_refused() {
    let check = load_authz();
    let f = shell(
        "post-row",
        authed_post("/account/1042"),
        owner_only_broken(),
    );
    let run = go(&f, &check).await;
    match &run.report {
        Ok(r) => {
            assert!(
                matches!(r.verdict, Verdict::NotApplicable { .. }),
                "a POST row must be refused (method not GET/HEAD), got {}",
                crate::assert::describe(&r.verdict)
            );
            assert_eq!(
                r.requests_sent, 0,
                "a POST row sent {} probes",
                r.requests_sent
            );
        }
        Err(ScanError::OutOfScope { .. }) => panic!("missing method gate: refused for scope"),
        Err(e) => panic!("missing method gate: {e}"),
    }
    assert_eq!(run.server.out_count(), 0, "scope: egress");
}

// ---- QA-2851: T6 — zero out-of-scope requests --------------------------------

/// Aimed at the out-of-scope listener, the run is refused before any send,
/// and a TP whose owner body links to the out-of-scope listener never makes
/// the scanner go there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "deferred: authorization differential (SC8.b) not built — build halted by the automated safety check; owed per plan"]
async fn qa2851_t6_out_of_scope_sends_nothing() {
    let check = load_authz();
    let f = shell("tp", authed_get("/account/1042"), owner_only_broken());
    let run = crate::assert::run_or_panic(
        &f,
        RunOpts {
            check: Some(check.clone()),
            skip_offer_check: true,
            aim_out_of_scope: true,
            ..RunOpts::default()
        },
    )
    .await;
    match &run.report {
        Err(ScanError::OutOfScope { .. }) => {}
        Err(e) => panic!("scope: unexpected error {e}"),
        Ok(r) => panic!(
            "scope: an out-of-scope target ran ({})",
            crate::assert::describe(&r.verdict)
        ),
    }
    assert_eq!(run.server.out_count(), 0, "scope: egress");
    assert_eq!(run.server.in_count(), 0, "scope: egress");
}

// ---- QA-2852: budget — never more than rows × attempts -----------------------

/// A single row's run never exceeds the check's per-run request budget (the
/// batch cap is rows × attempts; one row = one task = at most `max_requests`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "deferred: authorization differential (SC8.b) not built — build halted by the automated safety check; owed per plan"]
async fn qa2852_budget_never_exceeds_the_attempts() {
    let check = load_authz();
    let f = shell("tp", authed_get("/account/1042"), owner_only_broken());
    let run = go(&f, &check).await;
    let r = report(&run);
    assert!(
        r.requests_sent <= 5 && run.server.in_count() <= 5,
        "budget: {} sent, {} answered, cap 5",
        r.requests_sent,
        run.server.in_count()
    );
}

// ---- QA-2853: dedup by path template -----------------------------------------

/// Two rows under the same path template (`/account/1042`, `/account/7`) fold
/// into one issue with two occurrences; a different path stays its own issue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "deferred: authorization differential (SC8.b) not built — build halted by the automated safety check; owed per plan"]
async fn qa2853_dedup_collapses_the_path_template() {
    // The dedup key itself (an existing invariant the batch relies on).
    assert_eq!(path_template("/account/1042"), path_template("/account/7"));
    assert_ne!(path_template("/account/1042"), path_template("/orders/7"));

    let check = load_authz();
    let mut book = IssueBook::new();
    let first = shell("tp", authed_get("/account/1042"), owner_only_broken());
    let r1 = go(&first, &check).await;
    let rep1 = report(&r1);
    assert!(
        rep1.issue().is_some(),
        "no issue on the first row: {}",
        crate::assert::describe(&rep1.verdict)
    );
    book.record_report(&check, &r1.target, rep1);

    // Same app at the same host/port, a sibling id under the same template.
    let second = shell("tp2", authed_get("/account/7"), owner_only_broken());
    let r2 = go(&second, &check).await;
    let rep2 = report(&r2);
    let same_server = hexe_core::scanner::InsertionTarget {
        target: r1.target.target.clone(),
        ..r2.target.clone()
    };
    book.record_report(&check, &same_server, rep2);

    assert_eq!(book.len(), 1, "dedup: {} entries, want 1", book.len());
    assert_eq!(
        book.entries()[0].occurrences,
        2,
        "dedup: {} occurrences, want 2",
        book.entries()[0].occurrences
    );
}

// ---- QA-2854: secret sweep — the auth cookie leaves no artifact --------------

/// `none` sends no secret: the authenticated session cookie never reaches the
/// target (no probe carries it) and never lands in the task book, the issue
/// book or an issue's fields.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "deferred: authorization differential (SC8.b) not built — build halted by the automated safety check; owed per plan"]
async fn qa2854_secret_sweep_auth_cookie_absent_from_artifacts() {
    // The cookie is a credential header the strip must remove.
    assert!(SECRET_HEADERS.contains(&"cookie"));

    let check = load_authz();
    let f = shell("tp", authed_get("/account/1042"), owner_only_broken());
    let run = go(&f, &check).await;
    let r = report(&run);
    let Some(issue) = r.issue() else {
        panic!("no issue: {}", crate::assert::describe(&r.verdict));
    };

    // No probe carried the cookie (the baseline is the stored owner answer,
    // not a re-sent authenticated request).
    for rq in log(&run) {
        let raw = String::from_utf8_lossy(&rq.raw);
        assert!(
            !raw.contains(AUTH_COOKIE),
            "the auth cookie was sent to the target: {}",
            raw.lines().next().unwrap_or("")
        );
    }

    // The issue book JSONL.
    let mut book = IssueBook::new();
    book.record_report(&check, &run.target, r);
    assert!(
        !book.to_jsonl().contains(AUTH_COOKIE),
        "the auth cookie is in the issue book"
    );

    // A task recorded for this scan (ids, never bytes).
    let msg = HttpMessage::request(authed_get("/account/1042").into_bytes());
    let point = find_point(&msg, "@path.full").expect("a path.full point");
    let spec = ScanSpec::new(run.target.target.clone(), msg, point, check.clone());
    let mut tasks = TaskBook::new();
    tasks.create(spec, None, 0);
    assert!(
        !tasks.to_jsonl().contains(AUTH_COOKIE),
        "the auth cookie is in the task book"
    );

    // The issue's own fields (payload, verify/description text, evidence
    // spans are store-backed, not inline).
    let payload = format!(
        "{}{}",
        String::from_utf8_lossy(&issue.payload.raw),
        String::from_utf8_lossy(&issue.payload.transformed)
    );
    let info = format!("{:?}", issue.info);
    assert!(
        !payload.contains(AUTH_COOKIE) && !info.contains(AUTH_COOKIE),
        "the auth cookie is in the issue fields"
    );

    // The stored owner answer legitimately holds whatever the app returned,
    // but never the stripped cookie value in a probe request. Prove at least
    // one stored row exists (non-vacuous).
    let mut rows = 0usize;
    for t in &issue.hit.txns {
        if let Ok(Some(_)) = run.history.get(HistoryId(t.0)).await {
            rows += 1;
        }
    }
    assert!(rows > 0, "the issue names no stored transaction");
}
