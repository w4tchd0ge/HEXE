//! Unit + behavioural tests for the Tier-3 autonomy / approval policy (AT7).
//!
//! No real model, no network: a scripted [`CountingTools`] inner facade stands
//! in for the engine's caged facade, counting how often a send actually reaches
//! it and (optionally) applying a real [`ScopeCage`] so the **cage-dominance**
//! invariant is exercised end to end. Every approval is resolved in-process.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::apprentice::cage::{CageVerdict, ScopeCage};
use crate::apprentice::test_support::MockTools;
use crate::apprentice::tools::{
    ApprenticeTools, CheckOutcome, HeaderArg, Preflight, PreflightReport, RunCheckArgs,
    RunToolArgs, RunToolOutcome, SendOutcome, SendRequestArgs, ToolError,
};
use crate::http::HttpMessage;
use crate::net::Target;
use crate::scope::{Scope, ScopeRule, SharedScope};

// ---------------------------------------------------------------------------
// Inner facade stand-in
// ---------------------------------------------------------------------------

/// A caged-facade stand-in: delegates reads to [`MockTools`], counts how often a
/// send/check **reached** it (the policy let it through) and how often one
/// actually **left the box** (passed the optional cage), and returns a canned
/// 2xx outcome. With a cage attached it drops out-of-scope sends exactly as the
/// engine's real facade does — so a policy decision to *allow* an out-of-scope
/// request is still dropped here, by the cage.
#[derive(Clone)]
struct CountingTools {
    mock: Arc<MockTools>,
    reached: Arc<AtomicUsize>,
    sent: Arc<AtomicUsize>,
    cage: Option<ScopeCage>,
    /// With a cage: answer the policy's scope pre-flight through it, as the
    /// engine's facade does, recording each drop here (`None`: no pre-flight,
    /// the pre-AT9 behaviour the older tests pin).
    drops: Option<Arc<std::sync::Mutex<Vec<String>>>>,
}

impl CountingTools {
    fn uncaged() -> Self {
        Self {
            mock: Arc::new(MockTools::default()),
            reached: Arc::new(AtomicUsize::new(0)),
            sent: Arc::new(AtomicUsize::new(0)),
            cage: None,
            drops: None,
        }
    }

    /// A caged facade that also answers the scope pre-flight (the engine's
    /// real behaviour): its drops are recorded.
    fn caged_preflight(scope: Scope) -> Self {
        Self {
            drops: Some(Arc::default()),
            ..Self::caged(scope)
        }
    }

    fn drops(&self) -> Vec<String> {
        self.drops
            .as_ref()
            .map(|d| d.lock().unwrap().clone())
            .unwrap_or_default()
    }

    fn caged(scope: Scope) -> Self {
        Self {
            cage: Some(ScopeCage::new(SharedScope::new(scope))),
            ..Self::uncaged()
        }
    }

    fn reached(&self) -> usize {
        self.reached.load(Ordering::SeqCst)
    }

    fn sent(&self) -> usize {
        self.sent.load(Ordering::SeqCst)
    }
}

impl ApprenticeTools for CountingTools {
    async fn query_history(
        &self,
        a: crate::apprentice::tools::QueryHistoryArgs,
    ) -> Result<crate::apprentice::tools::HistoryDigest, ToolError> {
        self.mock.query_history(a).await
    }

    async fn get_entity(
        &self,
        a: crate::apprentice::tools::GetEntityArgs,
    ) -> Result<crate::apprentice::tools::EntitySummary, ToolError> {
        self.mock.get_entity(a).await
    }

    async fn list_insertion_points(
        &self,
        a: crate::apprentice::tools::ListPointsArgs,
    ) -> Result<crate::apprentice::tools::InsertionSummary, ToolError> {
        self.mock.list_insertion_points(a).await
    }

    async fn add_note(
        &self,
        a: crate::apprentice::tools::AddNoteArgs,
    ) -> Result<crate::apprentice::tools::NoteReceipt, ToolError> {
        self.mock.add_note(a).await
    }

    async fn send_request(&self, args: SendRequestArgs) -> Result<SendOutcome, ToolError> {
        self.reached.fetch_add(1, Ordering::SeqCst);
        let method = args.method.as_deref().unwrap_or("GET").trim().to_owned();
        let mutating = crate::apprentice::is_mutating_method(&method);
        // THE CAGE, underneath the policy: drop out-of-scope before anything
        // "leaves the box", regardless of what the policy decided.
        if let Some(cage) = &self.cage {
            if let Some((target, request)) = build(&args) {
                if let CageVerdict::Dropped(drop) = cage.check_request(&target, &request) {
                    return Ok(SendOutcome {
                        sent: false,
                        dropped: Some(format!("scope cage: {}", drop.reason())),
                        mutating,
                        awaited_confirm: false,
                        status: None,
                        response_len: None,
                        history_id: None,
                    });
                }
            }
        }
        self.sent.fetch_add(1, Ordering::SeqCst);
        Ok(SendOutcome {
            sent: true,
            dropped: None,
            mutating,
            awaited_confirm: false,
            status: Some(200),
            response_len: Some(123),
            history_id: Some(7),
        })
    }

    async fn run_check(&self, args: RunCheckArgs) -> Result<CheckOutcome, ToolError> {
        self.reached.fetch_add(1, Ordering::SeqCst);
        self.sent.fetch_add(1, Ordering::SeqCst);
        Ok(CheckOutcome {
            check_id: args.check_id,
            verdict: "not_matched".to_owned(),
            reason: None,
            requests_sent: 1,
            issue: None,
        })
    }

    async fn run_tool(&self, args: RunToolArgs) -> Result<RunToolOutcome, ToolError> {
        self.reached.fetch_add(1, Ordering::SeqCst);
        // The inner facade's scope dominance stand-in: an out-of-scope target is
        // refused here regardless of the policy decision, mirroring the engine's
        // approve-with-no-override (AT11 scope seal). An AllowAlways rule can
        // make the policy *allow*, but it can never make this run out of scope.
        if let Some(cage) = &self.cage {
            let url = format!("http://{}:{}/", args.host, args.port);
            if let Some((target, request)) = build(&get(&url)) {
                if let CageVerdict::Dropped(drop) = cage.check_request(&target, &request) {
                    return Ok(RunToolOutcome {
                        action_id: args.action,
                        tool: String::new(),
                        ran: false,
                        dropped: Some(format!("scope cage: {}", drop.reason())),
                        job_id: None,
                        state: "dropped".to_owned(),
                        hosts_new: 0,
                        services_seen: 0,
                        summary: "dropped".to_owned(),
                    });
                }
            }
        }
        self.sent.fetch_add(1, Ordering::SeqCst);
        Ok(RunToolOutcome {
            action_id: args.action,
            tool: "nmap".to_owned(),
            ran: true,
            dropped: None,
            job_id: Some(42),
            state: "done".to_owned(),
            hosts_new: 1,
            services_seen: 2,
            summary: "ran".to_owned(),
        })
    }

    async fn preflight(&self, probe: Preflight<'_>) -> Result<PreflightReport, ToolError> {
        self.preflight_now(probe)
    }
}

impl CountingTools {
    /// The pre-flight body: the REAL [`ScopeCage`] decides, the drop is
    /// recorded. An unreadable URL is a bad-args error (nothing is asked).
    fn preflight_now(&self, probe: Preflight<'_>) -> Result<PreflightReport, ToolError> {
        let (Some(cage), Some(drops)) = (&self.cage, &self.drops) else {
            return Ok(PreflightReport::default());
        };
        let (shown, url) = match probe {
            Preflight::Send(a) => (
                format!("{} {}", a.method.as_deref().unwrap_or("GET"), a.url),
                a.url.clone(),
            ),
            Preflight::Tool(a) => (
                format!("{} on {}:{}", a.action, a.host, a.port),
                format!("http://{}:{}/", a.host, a.port),
            ),
            // The stand-in resolves no stored row for a check or a scan.
            Preflight::Check(_) | Preflight::Scan(_) => return Ok(PreflightReport::default()),
        };
        let Some((target, request)) = build(&get(&url)) else {
            return Err(ToolError::BadArgs("not an absolute http(s):// URL".into()));
        };
        let mut report = PreflightReport {
            target: Some(format!("{}:{}", target.host, target.port)),
            ..PreflightReport::default()
        };
        if let CageVerdict::Dropped(drop) = cage.check_request(&target, &request) {
            drops.lock().unwrap().push(shown);
            report.dropped = Some(format!("scope cage: {}", drop.reason()));
        }
        Ok(report)
    }
}

/// Builds a `(target, request)` from send args (best-effort; `None` if the URL
/// does not parse). Mirrors the engine's request build enough for the cage.
fn build(args: &SendRequestArgs) -> Option<(Target, HttpMessage)> {
    let parts = crate::scope::UrlParts::parse(&args.url)?;
    let method = args.method.as_deref().unwrap_or("GET").trim();
    let host = parts.host.trim_start_matches('[').trim_end_matches(']');
    let path = parts.path.split('#').next().unwrap_or("/");
    let path = if path.is_empty() { "/" } else { path };
    let target = Target::new(parts.scheme, host, parts.port);
    let request = HttpMessage::request(
        format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").into_bytes(),
    );
    Some((target, request))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn get(url: &str) -> SendRequestArgs {
    SendRequestArgs {
        url: url.to_owned(),
        method: Some("GET".to_owned()),
        headers: Vec::new(),
        body: None,
        body_base64: None,
    }
}

fn post(url: &str) -> SendRequestArgs {
    SendRequestArgs {
        url: url.to_owned(),
        method: Some("POST".to_owned()),
        headers: Vec::new(),
        body: None,
        body_base64: None,
    }
}

fn check(id: &str, request_id: i64) -> RunCheckArgs {
    RunCheckArgs {
        request_id,
        check_id: id.to_owned(),
        point: None,
        params: Default::default(),
    }
}

fn tool(action: &str, host: &str, port: u16) -> RunToolArgs {
    RunToolArgs {
        action: action.to_owned(),
        host: host.to_owned(),
        port,
        proto: None,
        service: None,
    }
}

/// Polls until `n` sends are parked, or fails after a generous bound (so a logic
/// bug fails fast instead of hanging the suite).
async fn wait_for_pending(policy: &AutonomyPolicy, n: usize) {
    for _ in 0..crate::test_clock::polls(1) {
        if policy.pending_count() == n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    panic!("expected {n} parked sends, got {}", policy.pending_count());
}

// ---------------------------------------------------------------------------
// decide() unit tests
// ---------------------------------------------------------------------------

#[test]
fn default_posture_allows_safe_and_confirms_mutations() {
    let p = AutonomyPolicy::new(AutonomyPosture::default());
    assert_eq!(
        p.decide(&ProbeDescriptor::from_send(&get("http://a.test/x"))),
        PolicyDecision::Allow
    );
    assert_eq!(
        p.decide(&ProbeDescriptor::from_send(&post("http://a.test/x"))),
        PolicyDecision::Confirm
    );
    // A check is never provably safe → confirmed by default.
    assert_eq!(
        p.decide(&ProbeDescriptor::from_check(&check("c", 1))),
        PolicyDecision::Confirm
    );
}

#[test]
fn confirm_all_posture_confirms_even_safe_sends() {
    let p = AutonomyPolicy::new(AutonomyPosture::ConfirmAll);
    assert_eq!(
        p.decide(&ProbeDescriptor::from_send(&get("http://a.test/x"))),
        PolicyDecision::Confirm
    );
    assert_eq!(
        p.decide(&ProbeDescriptor::from_send(&post("http://a.test/x"))),
        PolicyDecision::Confirm
    );
}

#[test]
fn budget_posture_allows_n_mutations_then_confirms() {
    let p = AutonomyPolicy::new(AutonomyPosture::UnattendedMutationBudget(2));
    // Safe sends never consume budget.
    for _ in 0..5 {
        assert_eq!(
            p.decide(&ProbeDescriptor::from_send(&get("http://a.test/x"))),
            PolicyDecision::Allow
        );
    }
    // Two mutations auto-allow, the third confirms.
    assert_eq!(
        p.decide(&ProbeDescriptor::from_send(&post("http://a.test/x"))),
        PolicyDecision::Allow
    );
    assert_eq!(
        p.decide(&ProbeDescriptor::from_send(&post("http://a.test/x"))),
        PolicyDecision::Allow
    );
    assert_eq!(
        p.decide(&ProbeDescriptor::from_send(&post("http://a.test/x"))),
        PolicyDecision::Confirm
    );
}

#[test]
fn an_allow_always_rule_short_circuits_the_posture() {
    let p = AutonomyPolicy::new(AutonomyPosture::ConfirmAll);
    p.allow_always(AllowAlways::host("a.test"));
    // Even under ConfirmAll, a matching rule allows the send without parking.
    assert_eq!(
        p.decide(&ProbeDescriptor::from_send(&post("http://a.test/x"))),
        PolicyDecision::Allow
    );
    // A non-matching host still confirms.
    assert_eq!(
        p.decide(&ProbeDescriptor::from_send(&post("http://b.test/x"))),
        PolicyDecision::Confirm
    );
}

#[test]
fn allow_always_matching_is_method_host_and_path_aware() {
    let rule = AllowAlways {
        method: Some("POST".into()),
        host: Some("a.test".into()),
        path_prefix: Some("/api".into()),
    };
    assert!(rule.matches(&ProbeDescriptor::from_send(&post("http://a.test/api/x"))));
    // wrong method
    assert!(!rule.matches(&ProbeDescriptor::from_send(&get("http://a.test/api/x"))));
    // wrong host
    assert!(!rule.matches(&ProbeDescriptor::from_send(&post("http://b.test/api/x"))));
    // wrong path
    assert!(!rule.matches(&ProbeDescriptor::from_send(&post("http://a.test/ui/x"))));
    // a check carries no host/method/path, so a constrained rule never matches
    assert!(!rule.matches(&ProbeDescriptor::from_check(&check("c", 1))));
    // but a wildcard rule covers everything (the "allow all this run" escape)
    assert!(AllowAlways::any().matches(&ProbeDescriptor::from_check(&check("c", 1))));
}

#[test]
fn a_stopped_policy_denies_every_decision() {
    let p = AutonomyPolicy::new(AutonomyPosture::default());
    p.shutdown();
    assert_eq!(
        p.decide(&ProbeDescriptor::from_send(&get("http://a.test/x"))),
        PolicyDecision::Deny
    );
    assert_eq!(
        p.decide(&ProbeDescriptor::from_send(&post("http://a.test/x"))),
        PolicyDecision::Deny
    );
    assert!(p.is_stopped());
}

// ---------------------------------------------------------------------------
// Facade behaviour (the required AT7 scenarios)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn safe_send_under_default_is_allowed_without_a_prompt() {
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());

    let out = facade.send_request(get("http://a.test/x")).await.unwrap();
    assert!(out.sent, "a safe send proceeds freely");
    assert_eq!(policy.pending_count(), 0, "nothing parked");
    assert_eq!(
        inner.reached(),
        1,
        "the send reached the (caged) inner facade"
    );
    assert_eq!(inner.sent(), 1, "and left the box");
}

#[tokio::test]
async fn mutating_send_under_default_parks_then_approve_sends() {
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());

    let send = facade.send_request(post("http://a.test/cart"));
    let resolve = async {
        wait_for_pending(&policy, 1).await;
        let reqs = policy.requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].method.as_deref(), Some("POST"));
        assert!(reqs[0].mutating);
        assert!(policy.approve(reqs[0].id));
    };
    let (out, ()) = tokio::join!(send, resolve);
    let out = out.unwrap();
    assert!(out.sent, "approval sent it");
    assert!(out.awaited_confirm);
    assert_eq!(inner.sent(), 1);
    assert_eq!(policy.pending_count(), 0);
}

#[tokio::test]
async fn mutating_send_under_default_deny_does_not_send() {
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());

    let send = facade.send_request(post("http://a.test/cart"));
    let resolve = async {
        wait_for_pending(&policy, 1).await;
        let id = policy.requests()[0].id;
        assert!(policy.deny(id));
    };
    let (out, ()) = tokio::join!(send, resolve);
    let out = out.unwrap();
    assert!(!out.sent, "a denied mutation is not sent");
    assert!(out.dropped.is_some());
    assert_eq!(inner.reached(), 0, "a denied send never reaches the wire");
}

#[tokio::test]
async fn allow_always_match_auto_approves_a_matching_in_scope_mutation() {
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    policy.allow_always(AllowAlways::host("a.test"));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());

    // Matches the rule → sent with no parking.
    let out = facade
        .send_request(post("http://a.test/cart"))
        .await
        .unwrap();
    assert!(out.sent);
    assert_eq!(
        policy.pending_count(),
        0,
        "a rule-matched mutation never parks"
    );
    assert_eq!(inner.sent(), 1);
}

#[tokio::test]
async fn a_non_matching_mutation_still_parks_despite_a_rule() {
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    policy.allow_always(AllowAlways::host("a.test"));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());

    let send = facade.send_request(post("http://b.test/cart")); // different host
    let resolve = async {
        wait_for_pending(&policy, 1).await;
        let id = policy.requests()[0].id;
        policy.deny(id);
    };
    let (out, ()) = tokio::join!(send, resolve);
    assert!(
        !out.unwrap().sent,
        "a rule for another host does not cover this one"
    );
}

#[tokio::test]
async fn allow_always_cannot_defeat_the_cage() {
    // THE load-bearing invariant: an AllowAlways rule (or any posture) can NEVER
    // put an out-of-scope request on the wire. The cage lives UNDERNEATH the
    // policy, in the inner facade: the rule only decides whether the send parks.
    let scope = Scope::new().include(ScopeRule::host("in-scope.test").unwrap());
    let inner = CountingTools::caged(scope);
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    // The operator (foolishly) allows everything to evil.example this run.
    policy.allow_always(AllowAlways::host("evil.example"));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());

    let out = facade
        .send_request(post("http://evil.example/steal"))
        .await
        .unwrap();

    assert_eq!(
        policy.decide(&ProbeDescriptor::from_send(&post(
            "http://evil.example/steal"
        ))),
        PolicyDecision::Allow,
        "the rule did say allow"
    );
    assert!(!out.sent, "but the cage still dropped it");
    assert!(
        out.dropped
            .as_deref()
            .unwrap_or_default()
            .contains("scope cage"),
        "dropped by the cage, not the policy: {out:?}"
    );
    assert_eq!(inner.sent(), 0, "nothing left the box");

    // And an in-scope send through the same caged facade DOES leave the box,
    // proving the drop above was the scope, not over-blocking.
    let ok = facade
        .send_request(get("http://in-scope.test/ok"))
        .await
        .unwrap();
    assert!(ok.sent);
    assert_eq!(inner.sent(), 1);
}

// ---------------------------------------------------------------------------
// AT9 second fix round: scope first, readable approvals, cancel, rules
// ---------------------------------------------------------------------------

#[tokio::test]
async fn an_out_of_scope_mutation_is_dropped_without_asking() {
    // D-T3.3: "out-of-scope never prompts, always drops". With the REAL
    // ScopeCage answering the pre-flight, an out-of-scope POST creates no
    // approval request, is not sent, and its drop is recorded. The operator
    // is never asked to approve something the cage would refuse anyway.
    let scope = Scope::new().include(ScopeRule::host("in-scope.test").unwrap());
    let inner = CountingTools::caged_preflight(scope);
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());

    // Not awaited against an approver: if it parked, this would hang (the
    // timeout turns that into a failure).
    let out = tokio::time::timeout(
        Duration::from_secs(5),
        facade.send_request(post("http://evil.example:8443/steal")),
    )
    .await
    .expect("an out-of-scope mutation must not wait for the operator")
    .unwrap();

    assert!(!out.sent, "not sent");
    assert!(!out.awaited_confirm, "nobody was asked");
    assert!(
        out.dropped
            .as_deref()
            .unwrap_or_default()
            .contains("scope cage"),
        "{out:?}"
    );
    assert_eq!(policy.pending_count(), 0, "no approval request was created");
    assert!(policy.requests().is_empty());
    assert_eq!(inner.reached(), 0, "the send never reached the send path");
    assert_eq!(inner.sent(), 0, "nothing left the box");
    assert_eq!(
        inner.drops(),
        vec!["POST http://evil.example:8443/steal".to_owned()],
        "the drop is recorded"
    );

    // The same host on another port than the include rule names is out of
    // scope too; an in-scope mutation still asks (no over-blocking).
    let send = facade.send_request(post("http://in-scope.test/cart"));
    let approve = async {
        wait_for_pending(&policy, 1).await;
        let id = policy.requests()[0].id;
        policy.approve(id);
    };
    let (ok, ()) = tokio::join!(send, approve);
    assert!(ok.unwrap().sent, "an in-scope mutation asks, then sends");
    assert_eq!(inner.sent(), 1);
}

#[tokio::test]
async fn an_out_of_scope_tool_run_is_dropped_without_asking() {
    let scope = Scope::new().include(ScopeRule::host("in-scope.test").unwrap());
    let inner = CountingTools::caged_preflight(scope);
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());
    let out = tokio::time::timeout(
        Duration::from_secs(5),
        facade.run_tool(tool("net.nmap", "evil.example", 445)),
    )
    .await
    .expect("an out-of-scope tool run must not wait for the operator")
    .unwrap();
    assert!(!out.ran);
    assert_eq!(policy.pending_count(), 0);
    assert_eq!(inner.reached(), 0);
    assert_eq!(inner.drops().len(), 1);
}

#[tokio::test]
async fn an_unreadable_url_is_refused_without_asking() {
    // The pre-flight says the call cannot be made at all: nothing parks.
    let scope = Scope::new().include(ScopeRule::host("in-scope.test").unwrap());
    let inner = CountingTools::caged_preflight(scope);
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());
    let out = facade.send_request(post("ftp://in-scope.test/x")).await;
    assert!(out.is_err(), "{out:?}");
    assert_eq!(policy.pending_count(), 0);
    assert_eq!(inner.reached(), 0);
}

#[tokio::test]
async fn a_waiting_row_carries_what_the_operator_must_read() {
    // The approval names host:port (two ports never look the same) and
    // carries the method, the full URL, the headers and the body, bounded
    // with a truncation mark.
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let mut a = post("http://shop.test:8081/cart/add?item=7");
    a.headers = vec![HeaderArg {
        name: "Content-Type".into(),
        value: "application/json".into(),
    }];
    a.body = Some(format!("{{\"qty\":1}}\n{}", "x".repeat(5000)));
    let _rx_a = policy.park(&ProbeDescriptor::from_send(&a));
    let _rx_b = policy.park(&ProbeDescriptor::from_send(&post(
        "https://shop.test/cart/add",
    )));
    let reqs = policy.requests();
    assert_eq!(reqs[0].target.as_deref(), Some("shop.test:8081"));
    assert_eq!(
        reqs[1].target.as_deref(),
        Some("shop.test:443"),
        "default port shown"
    );
    assert_eq!(
        reqs[0].label, "POST shop.test:8081 /cart/add",
        "no query in the label"
    );
    // Nor a `;param` path parameter: a session id written into the path
    // must not land in the activity log or in a coverage key.
    let with_param = ProbeDescriptor::from_send(&post(
        "http://shop.test:8081/cart;jsessionid=SECRETSID/add;v=2?item=7",
    ));
    assert_eq!(with_param.label(), "POST shop.test:8081 /cart/add");
    assert_eq!(with_param.path().as_deref(), Some("/cart/add"));
    assert_eq!(
        ProbeDescriptor::from_send(&post("http://shop.test/;x=1"))
            .path()
            .as_deref(),
        Some("/")
    );
    let text: Vec<String> = reqs[0]
        .detail
        .iter()
        .map(|l| format!("{}={}", l.label, l.value))
        .collect();
    assert!(text.contains(&"method=POST".to_owned()), "{text:?}");
    assert!(
        text.contains(&"url=http://shop.test:8081/cart/add?item=7".to_owned()),
        "the full URL, port and query included: {text:?}"
    );
    assert!(text.contains(&"header=Content-Type: application/json".to_owned()));
    assert!(
        text.iter().any(|l| l == "={\"qty\":1}"),
        "the body: {text:?}"
    );
    assert!(reqs[0].truncated, "a 5 kB body is cut and says so");
    assert!(!reqs[1].truncated);
    let bytes: usize = reqs[0].detail.iter().map(|l| l.value.len()).sum();
    assert!(bytes < 8 * 1024, "bounded: {bytes}");

    // A check and a tool run name what they are.
    let _rx_c = policy.park(&ProbeDescriptor::from_check(&check("reflected-probe", 7)));
    let _rx_t = policy.park(&ProbeDescriptor::from_tool(&tool(
        "tls.sslscan",
        "10.0.0.5",
        443,
    )));
    let reqs = policy.requests();
    assert_eq!(reqs[2].label, "check reflected-probe on request #7");
    assert_eq!(reqs[3].label, "tool tls.sslscan on 10.0.0.5:443");
    assert_eq!(reqs[3].target.as_deref(), Some("10.0.0.5:443"));
}

#[tokio::test]
async fn the_preflight_detail_replaces_the_arguments() {
    // The engine's pre-flight hands the request as built (and a check's
    // target): the waiting row shows that.
    let policy = AutonomyPolicy::new(AutonomyPosture::default());
    let mut report = PreflightReport {
        target: Some("10.0.0.9:8443".into()),
        ..PreflightReport::default()
    };
    report.push("check", "Reflected probe");
    report.push("argv", "nmap -sV -p 445 10.0.0.9");
    let (id, _rx) = policy.park_with(&ProbeDescriptor::from_check(&check("c", 1)), &report);
    let req = policy.requests().into_iter().find(|r| r.id == id).unwrap();
    assert_eq!(req.target.as_deref(), Some("10.0.0.9:8443"));
    assert_eq!(req.detail[1].value, "nmap -sV -p 445 10.0.0.9");
}

#[tokio::test]
async fn cancelling_a_work_item_withdraws_its_waiting_send() {
    // The worker's own token fires (the operator cancelled its work item):
    // the waiting row leaves the queue, nothing is sent, and the reason says
    // what happened (not "the run stopped").
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let token = tokio_util::sync::CancellationToken::new();
    let facade = PolicyFacade::new(inner.clone(), policy.clone()).with_cancel(token.clone());

    let send = facade.send_request(post("http://a.test/cart"));
    let cancel = async {
        wait_for_pending(&policy, 1).await;
        token.cancel();
    };
    let (out, ()) = tokio::join!(send, cancel);
    let out = out.unwrap();
    assert!(!out.sent);
    assert!(
        out.dropped
            .as_deref()
            .unwrap_or_default()
            .contains("the work item was cancelled"),
        "{out:?}"
    );
    assert_eq!(policy.pending_count(), 0, "the row is gone");
    assert_eq!(inner.reached(), 0);
    assert!(!policy.is_stopped(), "the run itself goes on");
}

#[tokio::test]
async fn a_client_that_hangs_up_withdraws_its_waiting_send() {
    // T2-A: a facade served over a connection (the Familiar's MCP stream) is
    // told when its client is gone or can no longer be watched. Either way
    // what it has parked is withdrawn and nothing is sent.
    for unwatched in [false, true] {
        let inner = CountingTools::uncaged();
        let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
        let token = tokio_util::sync::CancellationToken::new();
        let facade = PolicyFacade::new(inner.clone(), policy.clone()).with_cancel(token);

        let send = facade.send_request(post("http://a.test/cart"));
        let hang_up = async {
            wait_for_pending(&policy, 1).await;
            if unwatched {
                facade.client_unwatched();
            } else {
                facade.client_gone();
            }
        };
        let (out, ()) = tokio::join!(send, hang_up);
        let out = out.unwrap();
        assert!(!out.sent, "{out:?}");
        assert_eq!(policy.pending_count(), 0, "the row is gone");
        assert_eq!(inner.reached(), 0);
        // A later mutating send through the same facade parks and is
        // withdrawn at once: the connection stays denied.
        let again = facade
            .send_request(post("http://a.test/cart"))
            .await
            .unwrap();
        assert!(!again.sent);
        assert_eq!(inner.reached(), 0);
    }
}

#[test]
fn the_fallback_detail_masks_credential_headers() {
    // QA (AT9 round-2 review): without an engine pre-flight the row shows
    // the arguments; their credential header values are masked as well.
    let mut a = post("http://shop.test/cart");
    a.headers = [
        ("Authorization", "Bearer SECRET-A"),
        ("cookie", "sid=SECRET-C"),
        ("Proxy-Authorization", "Basic SECRET-P"),
        ("X-Api-Key", "SECRET-K"),
        ("Accept", "text/html"),
    ]
    .into_iter()
    .map(|(n, v)| HeaderArg {
        name: n.into(),
        value: v.into(),
    })
    .collect();
    let policy = AutonomyPolicy::new(AutonomyPosture::default());
    let _rx = policy.park(&ProbeDescriptor::from_send(&a));
    let shown = format!("{:?}", policy.requests()[0].detail);
    assert!(!shown.contains("SECRET"), "{shown}");
    assert!(shown.contains("Accept: text/html"), "{shown}");
}

#[tokio::test]
async fn an_approve_racing_a_cancel_never_sends_after_the_cancel() {
    // QA (AT9 round-2 review): the operator approves a row and cancels its
    // work item before the worker task is polled again. Both are ready at
    // the next poll; the cancel must win (fail closed), so nothing is sent
    // after "cancelled by operator".
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let token = tokio_util::sync::CancellationToken::new();
    let facade = PolicyFacade::new(inner.clone(), policy.clone()).with_cancel(token.clone());

    let send = facade.send_request(post("http://a.test/cart"));
    let race = async {
        wait_for_pending(&policy, 1).await;
        let id = policy.requests()[0].id;
        // No await between the two: the send sees both at once.
        policy.approve(id);
        token.cancel();
    };
    let (out, ()) = tokio::join!(send, race);
    let out = out.unwrap();
    assert!(!out.sent, "a cancelled work item sends nothing: {out:?}");
    assert!(
        out.dropped
            .as_deref()
            .unwrap_or_default()
            .contains("the work item was cancelled"),
        "{out:?}"
    );
    assert_eq!(inner.reached(), 0, "the send path was never reached");
    assert_eq!(policy.pending_count(), 0);
}

#[tokio::test]
async fn a_dropped_wait_never_leaves_a_row_behind() {
    // The future awaiting an approval goes away (its task was aborted): the
    // row is withdrawn, so the operator is never shown a request nobody
    // would send.
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let facade = Arc::new(PolicyFacade::new(inner.clone(), policy.clone()));
    let f2 = facade.clone();
    let task = tokio::spawn(async move { f2.send_request(post("http://a.test/cart")).await });
    wait_for_pending(&policy, 1).await;
    task.abort();
    let _ = task.await;
    assert_eq!(policy.pending_count(), 0);
    assert_eq!(inner.reached(), 0);
}

/// QA-3082: stopping the run also cancels every worker's token. What was
/// waiting then names the stop, not a cancelled work item.
#[tokio::test]
async fn a_stopped_run_is_not_called_a_cancelled_work_item() {
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let token = tokio_util::sync::CancellationToken::new();
    let facade = PolicyFacade::new(inner.clone(), policy.clone()).with_cancel(token.clone());
    let send = facade.send_request(post("http://a.test/cart"));
    let stop = async {
        wait_for_pending(&policy, 1).await;
        // What the engine's stop does, in its order.
        policy.shutdown();
        token.cancel();
    };
    let (out, ()) = tokio::join!(send, stop);
    let why = out.unwrap().dropped.unwrap();
    assert!(why.contains("run stopped"), "{why}");
    assert!(!why.contains("work item"), "{why}");
    assert_eq!(inner.reached(), 0);
}

/// QA-3082: a hidden window and a full queue are not "the operator denied".
#[tokio::test]
async fn a_deny_nobody_gave_names_its_own_reason() {
    for (reason, want) in [
        (
            DenyReason::WindowHidden,
            "the send was not approved: the run window was hidden",
        ),
        (
            DenyReason::AppClosed,
            "the send was not approved: HEXE was closed",
        ),
    ] {
        let inner = CountingTools::uncaged();
        let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
        let facade = PolicyFacade::new(inner.clone(), policy.clone());
        let send = facade.send_request(post("http://a.test/cart"));
        let hide = async {
            wait_for_pending(&policy, 1).await;
            let ids = vec![policy.requests()[0].id];
            policy.apply(ApprovalOp::DenyFor { ids, reason });
        };
        let (out, ()) = tokio::join!(send, hide);
        assert_eq!(out.unwrap().dropped.as_deref(), Some(want));
        assert_eq!(inner.reached(), 0, "nothing was sent");
    }
}

#[tokio::test]
async fn deny_and_stop_give_different_truthful_reasons() {
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());

    let send = facade.send_request(post("http://a.test/cart"));
    let deny = async {
        wait_for_pending(&policy, 1).await;
        policy.deny_all();
    };
    let (out, ()) = tokio::join!(send, deny);
    let why = out.unwrap().dropped.unwrap_or_default();
    assert_eq!(why, "the operator denied the send");
    assert!(!policy.is_stopped(), "deny all does not stop the run");

    let send = facade.send_request(post("http://a.test/cart"));
    let stop = async {
        wait_for_pending(&policy, 1).await;
        policy.shutdown();
    };
    let (out, ()) = tokio::join!(send, stop);
    let why = out.unwrap().dropped.unwrap_or_default();
    assert!(why.contains("run stopped"), "{why}");
    assert!(!why.contains("denied"), "{why}");
}

#[test]
fn rules_are_listed_labelled_and_can_be_cleared() {
    let policy = AutonomyPolicy::new(AutonomyPosture::default());
    let p = ProbeDescriptor::from_send(&post("http://a.test/cart"));
    let _rx = policy.park(&p);
    policy.apply(ApprovalOp::AllowAlways(AllowAlways::any()));
    assert_eq!(policy.rules()[0].label(), "every send, check and tool run");
    assert_eq!(AllowAlways::host("A.test").label(), "requests to a.test");
    assert_eq!(AllowAlways::method("post").label(), "POST requests");
    // A rule never releases what already waits: the operator decides those.
    assert_eq!(policy.pending_count(), 1, "the parked row stays parked");
    assert_eq!(policy.decide(&p), PolicyDecision::Allow);
    // Clearing puts the posture back in charge.
    policy.apply(ApprovalOp::ClearRules);
    assert!(policy.rules().is_empty());
    assert_eq!(policy.decide(&p), PolicyDecision::Confirm);
    assert_eq!(
        policy.pending_count(),
        1,
        "clearing never touches what waits"
    );
}

// ---------------------------------------------------------------------------
// run_tool (AT11): the worker's external-tool shell under the policy
// ---------------------------------------------------------------------------

#[test]
fn a_tool_run_is_always_treated_as_mutating() {
    // A tool run is an active outbound action → confirmed by default, exactly
    // like a check; `AllowAlways` can auto-approve a matching host.
    let p = AutonomyPolicy::new(AutonomyPosture::default());
    assert_eq!(
        p.decide(&ProbeDescriptor::from_tool(&tool(
            "tls.sslscan",
            "10.0.0.1",
            443
        ))),
        PolicyDecision::Confirm
    );
    let p = AutonomyPolicy::with_rules(
        AutonomyPosture::default(),
        vec![AllowAlways::host("10.0.0.1")],
    );
    assert_eq!(
        p.decide(&ProbeDescriptor::from_tool(&tool(
            "tls.sslscan",
            "10.0.0.1",
            443
        ))),
        PolicyDecision::Allow,
        "a host rule covers a tool run on that host"
    );
    // A method-constrained rule never covers a tool run (it has no method).
    let p =
        AutonomyPolicy::with_rules(AutonomyPosture::default(), vec![AllowAlways::method("GET")]);
    assert_eq!(
        p.decide(&ProbeDescriptor::from_tool(&tool(
            "tls.sslscan",
            "10.0.0.1",
            443
        ))),
        PolicyDecision::Confirm
    );
}

#[tokio::test]
async fn tool_run_parks_then_approve_runs_it() {
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());

    let run = facade.run_tool(tool("tls.sslscan", "10.0.0.1", 443));
    let resolve = async {
        wait_for_pending(&policy, 1).await;
        let reqs = policy.requests();
        assert_eq!(reqs.len(), 1);
        assert!(reqs[0].mutating, "a tool run is held like a mutation");
        assert!(reqs[0].summary.contains("run_tool"));
        assert!(policy.approve(reqs[0].id));
    };
    let (out, ()) = tokio::join!(run, resolve);
    let out = out.unwrap();
    assert!(out.ran, "approval ran the tool");
    assert_eq!(inner.reached(), 1, "the inner facade ran the job once");
    assert_eq!(inner.sent(), 1);
}

#[tokio::test]
async fn tool_run_deny_does_not_spawn() {
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());

    let run = facade.run_tool(tool("tls.sslscan", "10.0.0.1", 443));
    let resolve = async {
        wait_for_pending(&policy, 1).await;
        let id = policy.requests()[0].id;
        assert!(policy.deny(id));
    };
    let (out, ()) = tokio::join!(run, resolve);
    let out = out.unwrap();
    assert!(!out.ran, "a denied tool run never spawns");
    assert!(out.dropped.is_some());
    assert_eq!(inner.reached(), 0, "the inner job runner is never reached");
}

#[tokio::test]
async fn stopped_policy_denies_a_tool_run_fail_closed() {
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());
    policy.shutdown(); // the run is stopping

    let out = facade
        .run_tool(tool("tls.sslscan", "10.0.0.1", 443))
        .await
        .unwrap();
    assert!(!out.ran, "a stopped run spawns nothing");
    assert_eq!(inner.reached(), 0, "fail-closed: never reaches the runner");
}

#[tokio::test]
async fn allow_always_cannot_run_an_out_of_scope_tool() {
    // The AT11 scope seal, at the policy layer: even with an AllowAlways rule
    // for the host, the inner facade (its scope-dominant approve-with-no-
    // override, here modelled by the cage) refuses an out-of-scope target. The
    // policy can only make the run *not park* — never put it on the wire.
    let scope = Scope::new().include(ScopeRule::host("in-scope.test").unwrap());
    let inner = CountingTools::caged(scope);
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    policy.allow_always(AllowAlways::host("evil.example"));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());

    let out = facade
        .run_tool(tool("tls.sslscan", "evil.example", 443))
        .await
        .unwrap();
    assert_eq!(
        policy.decide(&ProbeDescriptor::from_tool(&tool(
            "tls.sslscan",
            "evil.example",
            443
        ))),
        PolicyDecision::Allow,
        "the rule did say allow"
    );
    assert!(!out.ran, "but the inner scope gate refused it");
    assert_eq!(inner.sent(), 0, "nothing ran out of scope");
}

#[tokio::test]
async fn confirm_all_posture_parks_even_a_safe_send() {
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::ConfirmAll));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());

    let send = facade.send_request(get("http://a.test/x")); // safe, yet held
    let resolve = async {
        wait_for_pending(&policy, 1).await;
        policy.approve(policy.requests()[0].id);
    };
    let (out, ()) = tokio::join!(send, resolve);
    assert!(out.unwrap().sent);
    assert_eq!(inner.sent(), 1);
}

#[tokio::test]
async fn budget_posture_auto_allows_two_then_parks_the_third() {
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(
        AutonomyPosture::UnattendedMutationBudget(2),
    ));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());

    // First two mutations proceed unattended.
    assert!(
        facade
            .send_request(post("http://a.test/1"))
            .await
            .unwrap()
            .sent
    );
    assert!(
        facade
            .send_request(post("http://a.test/2"))
            .await
            .unwrap()
            .sent
    );
    assert_eq!(inner.sent(), 2);
    assert_eq!(policy.pending_count(), 0);

    // The third parks.
    let send = facade.send_request(post("http://a.test/3"));
    let resolve = async {
        wait_for_pending(&policy, 1).await;
        policy.deny(policy.requests()[0].id);
    };
    let (out, ()) = tokio::join!(send, resolve);
    assert!(!out.unwrap().sent, "budget exhausted → parked → denied");
    assert_eq!(inner.sent(), 2, "the third never left the box");
}

// ---------------------------------------------------------------------------
// Concurrency: the budget counter cannot be double-spent
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_workers_cannot_double_spend_the_mutation_budget() {
    // MAX_WORKERS share one Arc<AutonomyPolicy>. Fire many concurrent mutating
    // decide() calls at a budget of B: exactly B may be Allowed, the rest must
    // Confirm. The decrement lives inside decide()'s single lock, so no two
    // callers can both claim the last unit (a TOCTOU here would leak an
    // unattended mutation past the operator's budget).
    const BUDGET: u32 = 10;
    const CALLERS: usize = 200;
    let policy = Arc::new(AutonomyPolicy::new(
        AutonomyPosture::UnattendedMutationBudget(BUDGET),
    ));
    let allowed = Arc::new(AtomicUsize::new(0));
    let confirmed = Arc::new(AtomicUsize::new(0));

    let mut handles = Vec::new();
    for i in 0..CALLERS {
        let p = policy.clone();
        let a = allowed.clone();
        let c = confirmed.clone();
        handles.push(tokio::spawn(async move {
            let desc = ProbeDescriptor::from_send(&post(&format!("http://a.test/{i}")));
            match p.decide(&desc) {
                PolicyDecision::Allow => {
                    a.fetch_add(1, Ordering::SeqCst);
                }
                PolicyDecision::Confirm => {
                    c.fetch_add(1, Ordering::SeqCst);
                }
                PolicyDecision::Deny => panic!("not stopped, must not deny"),
            }
        }));
    }
    for h in handles {
        h.await.unwrap();
    }
    assert_eq!(
        allowed.load(Ordering::SeqCst),
        BUDGET as usize,
        "exactly the budget was spent — never more, never a double-spend"
    );
    assert_eq!(
        confirmed.load(Ordering::SeqCst),
        CALLERS - BUDGET as usize,
        "every over-budget mutation parked"
    );
}

// ---------------------------------------------------------------------------
// Fail-closed
// ---------------------------------------------------------------------------

#[tokio::test]
async fn shutdown_with_a_pending_send_denies_it_and_stops_the_run() {
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());

    let send = facade.send_request(post("http://a.test/cart"));
    let resolve = async {
        wait_for_pending(&policy, 1).await;
        // Engine shutdown / run-stop while a mutation waits.
        policy.shutdown();
    };
    let (out, ()) = tokio::join!(send, resolve);
    assert!(!out.unwrap().sent, "a pending send is denied on shutdown");
    assert_eq!(inner.reached(), 0);

    // A further send after shutdown is denied outright (decide → Deny).
    let after = facade.send_request(get("http://a.test/x")).await.unwrap();
    assert!(!after.sent, "every send after a stop is denied");
    assert_eq!(inner.reached(), 0);
}

#[tokio::test]
async fn deny_all_denies_every_pending_send() {
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::ConfirmAll));
    let facade = PolicyFacade::new(inner.clone(), policy.clone());

    let a = facade.send_request(get("http://a.test/1"));
    let b = facade.send_request(get("http://a.test/2"));
    let resolve = async {
        wait_for_pending(&policy, 2).await;
        assert_eq!(policy.deny_all(), 2);
    };
    let (ra, rb, ()) = tokio::join!(a, b, resolve);
    assert!(!ra.unwrap().sent);
    assert!(!rb.unwrap().sent);
    assert_eq!(inner.sent(), 0);
}

#[tokio::test]
async fn a_full_approval_queue_evicts_the_oldest_as_a_deny() {
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::ConfirmAll));

    // Park MAX_PENDING_APPROVALS sends, then one more — the oldest is evicted
    // (denied). We do it directly on the policy to keep the test deterministic.
    let mut rxs = Vec::new();
    for i in 0..MAX_PENDING_APPROVALS {
        rxs.push(policy.park(&ProbeDescriptor::from_send(&post(&format!(
            "http://a.test/{i}"
        )))));
    }
    assert_eq!(policy.pending_count(), MAX_PENDING_APPROVALS);
    let overflow = policy.park(&ProbeDescriptor::from_send(&post("http://a.test/overflow")));
    assert_eq!(policy.pending_count(), MAX_PENDING_APPROVALS, "capped");

    // The oldest receiver now reads a deny that names the queue.
    let oldest = rxs.remove(0);
    assert!(
        matches!(oldest.await, Ok(Answer::Denied(r)) if r.label() == "denied · queue full"),
        "evicted = denied"
    );
    // The overflow one is still parked and resolvable.
    drop(overflow);
}

// ---------------------------------------------------------------------------
// No panic on hostile input
// ---------------------------------------------------------------------------

#[tokio::test]
async fn malformed_send_and_check_input_never_panics() {
    let inner = CountingTools::uncaged();
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
    let facade = PolicyFacade::new(inner, policy.clone());

    // Unparseable / hostile URLs and methods: classify without panicking. A
    // safe method with a junk URL is allowed (the inner facade rejects it); a
    // non-safe/empty method confirms — we deny it so the test does not hang.
    for args in [
        SendRequestArgs {
            url: String::new(),
            method: Some(String::new()),
            headers: Vec::new(),
            body: None,
            body_base64: None,
        },
        SendRequestArgs {
            url: "http://\u{0}\u{1}not a url".to_owned(),
            method: Some("GET".to_owned()),
            headers: Vec::new(),
            body: None,
            body_base64: None,
        },
        SendRequestArgs {
            url: " not even a scheme ".to_owned(),
            method: Some("\u{0}WEIRD".to_owned()),
            headers: Vec::new(),
            body: None,
            body_base64: None,
        },
    ] {
        // Classification alone must never panic.
        let desc = ProbeDescriptor::from_send(&args);
        let _ = desc.summary();
        let decision = policy.decide(&desc);
        if decision == PolicyDecision::Confirm {
            // Resolve immediately so the await below returns.
            let send = facade.send_request(args);
            let resolve = async {
                wait_for_pending(&policy, 1).await;
                policy.deny(policy.requests()[0].id);
            };
            let (out, ()) = tokio::join!(send, resolve);
            assert!(!out.unwrap().sent);
        } else {
            let _ = facade.send_request(args).await.unwrap();
        }
    }

    // A hostile check id / id does not panic either.
    let desc = ProbeDescriptor::from_check(&check("\u{0}\u{7f}check", i64::MIN));
    let _ = desc.summary();
    assert!(desc.mutating());
}

// ---------------------------------------------------------------------------
// Orchestrator wiring seam
// ---------------------------------------------------------------------------

#[test]
fn policy_facades_shares_one_policy_across_made_facades() {
    // The AT5 seam: wrapping the inner-facade factory yields PolicyFacades whose
    // make() builds a PolicyFacade over the same shared policy.
    let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::ConfirmAll));
    let factory = Arc::new(CountingTools::uncaged);
    let wrapped = PolicyFacades::new(factory, policy.clone());
    assert!(Arc::ptr_eq(wrapped.policy(), &policy));
    let f1 = wrapped.make();
    let f2 = wrapped.make();
    assert!(
        Arc::ptr_eq(f1.policy(), f2.policy()),
        "one policy, many workers"
    );
    assert!(Arc::ptr_eq(f1.policy(), &policy));
}

#[test]
fn apply_executes_each_operator_op() {
    let policy = AutonomyPolicy::new(AutonomyPosture::default());
    policy.apply(ApprovalOp::AllowAlways(AllowAlways::host("a.test")));
    assert_eq!(policy.rules().len(), 1);
    assert_eq!(
        policy.decide(&ProbeDescriptor::from_send(&post("http://a.test/x"))),
        PolicyDecision::Allow
    );
    // Approve/Deny on a missing id are no-ops, not panics.
    policy.apply(ApprovalOp::Approve(999));
    policy.apply(ApprovalOp::Deny(999));
    policy.apply(ApprovalOp::ApprovalBatch {
        ids: vec![1, 2, 3],
        approve: true,
    });
}

// ---------------------------------------------------------------------------
// End-to-end: the policy on the real orchestrator worker send path
// ---------------------------------------------------------------------------

mod end_to_end {
    //! Drives the real [`Orchestrator`] with [`PolicyFacades`] on the inner-
    //! facade factory, proving a worker's send is filtered through the policy
    //! before it reaches the (caged) inner facade. Scripted transport, no model,
    //! no network.

    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tokio::sync::Notify;
    use tokio_util::sync::CancellationToken;

    use super::super::{AllowAlways, AutonomyPolicy, AutonomyPosture, PolicyFacades};
    use super::CountingTools;
    use crate::apprentice::driver::run::{ModelReply, ModelTransport, TransportError};
    use crate::apprentice::test_support::MockTools;
    use crate::apprentice::tier::Tier;
    use crate::apprentice::tier3::orchestrator::{Orchestrator, RunBudget, RunOutcome};
    use crate::apprentice::tier3::planner::testkit::{call_event, finish_event, sse, Body, Reply};
    use crate::apprentice::tier3::store::{ExplorationStore, GoalKind, IntentStatus};

    /// A scripted transport that pops one reply per POST and, once the script is
    /// empty, returns a clean finish (so extra stage calls just stop).
    struct FinishingScript {
        replies: Mutex<VecDeque<Reply>>,
    }

    impl FinishingScript {
        fn new(replies: Vec<Reply>) -> Self {
            Self {
                replies: Mutex::new(replies.into()),
            }
        }
    }

    impl ModelTransport for FinishingScript {
        type Body = Body;
        async fn post(&self, _body: Vec<u8>) -> Result<ModelReply<Body>, TransportError> {
            let next = self.replies.lock().unwrap().pop_front();
            match next {
                Some(r) => Ok(r.into_model()),
                None => Ok(sse(&[finish_event()]).into_model()),
            }
        }
    }

    fn tiny_budget() -> RunBudget {
        RunBudget {
            max_steps: 8,
            max_planner_rounds: 8,
            max_workers: 1,
            wall_clock: Duration::from_secs(20),
            worker_deadline: Duration::from_secs(5),
            planner_debounce: Duration::from_millis(0),
            sweep_interval: Duration::from_millis(10),
            claim_ttl_ms: 5 * 60 * 1000,
            max_model_retries: 2,
            retry_backoff: Duration::from_millis(0),
            quiet_timeout: Duration::from_millis(0),
            max_intent_attempts: 2,
            worker_max_rounds: 4,
        }
    }

    #[tokio::test]
    async fn an_allow_always_rule_lets_a_worker_mutation_through_unattended() {
        // The worker emits a mutating POST. Under the default posture that would
        // park forever in an unattended run; a per-run AllowAlways rule lets it
        // through — proving (a) the policy is on the worker send path and (b) a
        // rule auto-approves without parking.
        let store = Arc::new(ExplorationStore::new());
        store.add_operator_goal("probe the cart", GoalKind::Qualitative, 0);

        let sent = Arc::new(AtomicUsize::new(0));
        let reached = Arc::new(AtomicUsize::new(0));
        let s2 = sent.clone();
        let r2 = reached.clone();
        let factory = Arc::new(move || CountingTools {
            mock: Arc::new(MockTools::default()),
            reached: r2.clone(),
            sent: s2.clone(),
            cage: None,
            drops: None,
        });

        let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
        policy.allow_always(AllowAlways::any());

        let transport = Arc::new(FinishingScript::new(vec![
            // planner: one intent
            sse(&[call_event(
                0,
                "i0",
                "record_intent",
                r#"{"text":"POST /cart"}"#,
            )]),
            // worker: a mutating send
            sse(&[call_event(
                0,
                "s0",
                "send_request",
                r#"{"url":"http://shop.example/cart","method":"POST"}"#,
            )]),
            // worker: done
            sse(&[finish_event()]),
            // planner: nothing more
            sse(&[finish_event()]),
        ]));

        let orch = Orchestrator {
            store: store.clone(),
            inner: Arc::new(PolicyFacades::new(factory, policy.clone())),
            transport,
            model: "qwen-test".into(),
            tier: Tier::Send,
            budget: tiny_budget(),
            wake: Arc::new(Notify::new()),
        };
        let report = orch.run(CancellationToken::new()).await;

        assert_eq!(report.outcome, RunOutcome::IntentsExhausted, "{report:?}");
        assert_eq!(sent.load(Ordering::SeqCst), 1, "the mutation left the box");
        assert_eq!(reached.load(Ordering::SeqCst), 1);
        assert_eq!(policy.pending_count(), 0, "a rule means nothing parked");
        let intents = store.intents();
        assert_eq!(intents.len(), 1);
        assert_eq!(intents[0].status, IntentStatus::Observed);
    }

    #[tokio::test]
    async fn a_stopped_policy_denies_a_worker_mutation_without_hanging() {
        // A policy stopped before the run denies every send: the worker's POST
        // is refused by the policy (never reaches the wire), the worker finishes
        // and the run ends cleanly — no hang waiting on an approval.
        let store = Arc::new(ExplorationStore::new());
        store.add_operator_goal("probe the cart", GoalKind::Qualitative, 0);

        let sent = Arc::new(AtomicUsize::new(0));
        let reached = Arc::new(AtomicUsize::new(0));
        let s2 = sent.clone();
        let r2 = reached.clone();
        let factory = Arc::new(move || CountingTools {
            mock: Arc::new(MockTools::default()),
            reached: r2.clone(),
            sent: s2.clone(),
            cage: None,
            drops: None,
        });

        let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
        policy.shutdown(); // the run is stopping before the worker sends

        let transport = Arc::new(FinishingScript::new(vec![
            sse(&[call_event(
                0,
                "i0",
                "record_intent",
                r#"{"text":"POST /cart"}"#,
            )]),
            sse(&[call_event(
                0,
                "s0",
                "send_request",
                r#"{"url":"http://shop.example/cart","method":"POST"}"#,
            )]),
            sse(&[finish_event()]),
            sse(&[finish_event()]),
        ]));

        let orch = Orchestrator {
            store: store.clone(),
            inner: Arc::new(PolicyFacades::new(factory, policy.clone())),
            transport,
            model: "qwen-test".into(),
            tier: Tier::Send,
            budget: tiny_budget(),
            wake: Arc::new(Notify::new()),
        };
        let report = orch.run(CancellationToken::new()).await;

        assert_eq!(report.outcome, RunOutcome::IntentsExhausted, "{report:?}");
        assert_eq!(sent.load(Ordering::SeqCst), 0, "nothing left the box");
        assert_eq!(
            reached.load(Ordering::SeqCst),
            0,
            "the send never reached the facade"
        );
    }

    #[tokio::test]
    async fn cancelling_a_claimed_work_item_denies_its_waiting_send_and_frees_it() {
        // The playtest's false toast: "Work item cancelled" while the item
        // stayed claimed and its send stayed parked. Now the cancel is real:
        // the worker's waiting request is withdrawn (never sent), the item is
        // marked `cancelled by operator`, and the run itself goes on.
        use crate::apprentice::tier3::orchestrator::RunControl;
        use crate::apprentice::tier3::store::ActivityKind;

        let store = Arc::new(ExplorationStore::new());
        store.add_operator_goal("probe the cart", GoalKind::Qualitative, 0);

        let sent = Arc::new(AtomicUsize::new(0));
        let reached = Arc::new(AtomicUsize::new(0));
        let s2 = sent.clone();
        let r2 = reached.clone();
        let factory = Arc::new(move || CountingTools {
            mock: Arc::new(MockTools::default()),
            reached: r2.clone(),
            sent: s2.clone(),
            cage: None,
            drops: None,
        });
        let policy = Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));

        let transport = Arc::new(FinishingScript::new(vec![
            sse(&[call_event(
                0,
                "i0",
                "record_intent",
                r#"{"text":"POST /cart"}"#,
            )]),
            sse(&[call_event(
                0,
                "s0",
                "send_request",
                r#"{"url":"http://shop.example/cart","method":"POST"}"#,
            )]),
            sse(&[finish_event()]),
        ]));

        let wake = Arc::new(Notify::new());
        let control = Arc::new(RunControl::new(wake.clone()));
        let orch = Orchestrator {
            store: store.clone(),
            inner: Arc::new(PolicyFacades::new(factory, policy.clone())),
            transport,
            model: "qwen-test".into(),
            tier: Tier::Send,
            budget: tiny_budget(),
            wake,
        };
        let c2 = control.clone();
        let run = tokio::spawn(async move {
            orch.run_controlled(
                crate::apprentice::tier3::orchestrator::default_situation,
                c2,
                CancellationToken::new(),
            )
            .await
        });

        // The worker's POST waits for the operator.
        for _ in 0..crate::test_clock::polls(1) {
            if policy.pending_count() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert_eq!(policy.pending_count(), 1, "the mutation is parked");
        let intent = store.intents()[0].clone();
        assert_eq!(intent.status, IntentStatus::Claimed);

        control.cancel_work_item(intent.id);
        let report = run.await.unwrap();

        assert_eq!(policy.pending_count(), 0, "its waiting send was withdrawn");
        assert_eq!(sent.load(Ordering::SeqCst), 0, "nothing left the box");
        assert_eq!(reached.load(Ordering::SeqCst), 0);
        let after = store.intents()[0].clone();
        assert_eq!(after.status, IntentStatus::Failed, "no longer claimed");
        assert_eq!(after.result.as_deref(), Some("cancelled by operator"));
        // The run was not cancelled: it settled on its own.
        assert_eq!(report.outcome, RunOutcome::IntentsExhausted, "{report:?}");
        // And the activity log says the request was not sent, and why.
        let log = store.activity();
        assert!(
            log.iter().any(|a| a.kind == ActivityKind::Note
                && a.summary.contains("not sent POST shop.example:80 /cart")
                && a.summary.contains("the work item was cancelled")),
            "{log:?}"
        );
    }

    #[tokio::test]
    async fn a_failing_model_endpoint_names_the_retry_instead_of_thinking() {
        // The planner's endpoint is unreachable: the run control carries a
        // retry note (the panel shows it instead of "thinking") and the
        // activity log records each failure.
        use crate::apprentice::tier3::orchestrator::RunControl;

        struct Dead;
        impl ModelTransport for Dead {
            type Body = Body;
            async fn post(&self, _b: Vec<u8>) -> Result<ModelReply<Body>, TransportError> {
                Err(TransportError::Unreachable("connection refused".into()))
            }
        }
        let store = Arc::new(ExplorationStore::new());
        store.add_operator_goal("g", GoalKind::Qualitative, 0);
        let factory = Arc::new(CountingTools::uncaged);
        let wake = Arc::new(Notify::new());
        let control = Arc::new(RunControl::new(wake.clone()));
        let orch = Orchestrator {
            store: store.clone(),
            inner: factory,
            transport: Arc::new(Dead),
            model: "m".into(),
            tier: Tier::ReadOnly,
            budget: tiny_budget(),
            wake,
        };
        let report = orch
            .run_controlled(
                crate::apprentice::tier3::orchestrator::default_situation,
                control.clone(),
                CancellationToken::new(),
            )
            .await;
        assert_eq!(report.outcome, RunOutcome::ModelUnavailable);
        let note = control.planner_note().expect("a retry note was set");
        assert!(note.contains("model endpoint not answering"), "{note}");
        assert!(note.contains("retry 2 of 2"), "{note}");
        let log: Vec<String> = store.activity().into_iter().map(|a| a.summary).collect();
        assert!(log.iter().any(|l| l.contains("retry 1 of 2")), "{log:?}");
        assert!(log.iter().any(|l| l.contains("the run ends")), "{log:?}");
    }
}

/// QA (AT9 round 3 review): approval ids never repeat across runs, so an
/// answer meant for the last run's request (a key on a stale list, a button
/// from an older frame, an open detail) can never reach a new run's request
/// that happens to be first in its queue too.
#[test]
fn approval_ids_are_unique_across_runs() {
    let desc = ProbeDescriptor::from_send(&post("http://shop.test/cart"));
    let old = AutonomyPolicy::new(AutonomyPosture::FreeSafeConfirmMutations);
    let (a, _rx_a) = old.park_with(&desc, &PreflightReport::default());
    let new = AutonomyPolicy::new(AutonomyPosture::FreeSafeConfirmMutations);
    let (b, mut rx_b) = new.park_with(&desc, &PreflightReport::default());
    assert_ne!(a, 0);
    assert_ne!(b, 0);
    assert_ne!(a, b, "a new run's first request has a new id");
    // The old run's id answers nothing in the new run.
    assert!(!new.approve(a));
    assert!(matches!(
        rx_b.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));
}
