//! Apprentice **Tier 3** — the worker stage (one one-shot driver run)
//! (`docs/design/apprentice-tier3.md` §1.2/§3.2, roadmap AT3).
//!
//! A worker is a **one-shot, confined executor** (roadmap §1 item 2): it claims
//! exactly one intent the planner emitted, carries it out over a strictly
//! smaller toolset — the read tools, the scope-caged send tools (`send_request`
//! / `run_check`, Tier 2 only) and the write-back tools (`write_fact` /
//! `report_finding`) — writes what it observed back to the exploration store,
//! and stops. It is offered **no planning tool, no memory, no tasks and no card
//! tool** ([`Role::Worker`], roadmap §3.2/§7.8), so it cannot re-plan: the
//! offer gate refuses `record_intent`, `set_goals`, `memory_*`, `task_start`,
//! `prove_goal` and the AP6 card tools before any dispatch.
//!
//! The §8-risk-2 **placement asymmetry**: the worker's single intent goes in the
//! **system** message so it survives context compaction (the planner's
//! situation goes in its *user* message — see [`planner`](super::planner)).
//! Pinned by a test on the assembled messages.
//!
//! The run reuses the planner module's shared stage substrate
//! ([`Tier3Facade`], [`post_round`], [`StageStop`], the dispatch helpers). It
//! runs a **bounded multi-round loop** ([`WORKER_MAX_ROUNDS`]): unlike the
//! planner's single round, a worker feeds each round's tool results back so the
//! model can read, send and then write its observation in the same run; it stops
//! when the model makes no more tool calls or the round bound is hit, then marks
//! the intent observed or failed. Never panics on model output.

use tokio_util::sync::CancellationToken;

use crate::apprentice::driver::run::ModelTransport;
use crate::apprentice::driver::wire::Message;
use crate::apprentice::driver::{self};
use crate::apprentice::role::{MemoryMode, Offer, Role};
use crate::apprentice::tier::Tier;
use crate::apprentice::tools::ApprenticeTools;

use super::planner::{
    clamp, dispatch_call_content, post_round, Dispatched, StageStop, Tier3Facade,
};
use super::store::Intent;

/// Round bound for a worker's one-shot run (roadmap §1.2: "execute exactly one
/// intent … and stop"). Generous enough to read, send and write back, bounded so
/// a looping model cannot run forever. Each round is one model request.
pub const WORKER_MAX_ROUNDS: u32 = 8;
/// Longest intent text placed in the worker's system message.
pub const MAX_INTENT_TEXT: usize = 4 * 1024;

/// The per-run parameters for a worker (bundled so the entry point stays
/// small): the worker id (for the claim/heartbeat), the tier it runs at (which
/// decides whether the two scope-caged send tools are offered) and the round
/// bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerParams {
    /// The worker's id, used to claim the intent and (in AT5) heartbeat it.
    pub worker_id: u64,
    /// The tier the worker runs at: at [`Tier::Send`] its offer includes the
    /// two scope-caged send tools; at Tier 1 it does not.
    pub tier: Tier,
    /// The round bound for this run (clamped to at least 1).
    pub max_rounds: u32,
}

impl WorkerParams {
    /// Parameters for `worker_id` at `tier`, with the default round bound.
    pub fn new(worker_id: u64, tier: Tier) -> Self {
        Self {
            worker_id,
            tier,
            max_rounds: WORKER_MAX_ROUNDS,
        }
    }
}

/// The result of one worker run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerRun {
    /// Rounds (model requests) made.
    pub rounds: u32,
    /// How many `write_fact` calls succeeded.
    pub facts_written: usize,
    /// How many `report_finding` calls succeeded.
    pub findings_reported: usize,
    /// Whether the intent finished [`super::store::IntentStatus::Observed`]
    /// (the model completed its step); `false` means it was marked `Failed`.
    pub observed: bool,
    /// Whether the model tried to name a tool outside the worker's offer (a
    /// planning / memory / task / card tool); such a call was refused before
    /// dispatch (the confinement held), it never re-planned.
    pub refused_out_of_role: bool,
    /// Why the run stopped early, if it did not read a clean reply.
    pub stop: Option<StageStop>,
}

/// Runs **one** worker: claims `intent` for `worker_id` (best effort — the
/// orchestrator may have claimed it already), places the intent in the
/// **system** message (§8 risk 2), offers the confined worker toolset from its
/// [`Role::Worker`] offer at `tier`, and loops the model up to `max_rounds`,
/// feeding each round's tool results back, until the model stops calling tools
/// or the bound is hit. Then it marks the intent observed (clean finish) or
/// failed (stopped early) and returns a bounded report.
///
/// This is the AT5 seam: the orchestrator's worker pool calls it with a claimed
/// intent. `facade` must be a [`Tier3Facade::worker`] bound to `intent.id`.
/// Never panics on model output.
pub async fn run_worker<R, M>(
    facade: &Tier3Facade<R>,
    transport: &M,
    model: &str,
    intent: &Intent,
    params: WorkerParams,
    cancel: &CancellationToken,
) -> WorkerRun
where
    R: ApprenticeTools,
    M: ModelTransport,
{
    debug_assert_eq!(
        facade.role(),
        Role::Worker,
        "run_worker needs a worker facade"
    );
    let tier = params.tier;
    let offer = worker_offer(tier);
    let store = facade.store();

    // Claim the intent if it is still pending (the orchestrator may already
    // hold the claim for this worker; either way the run proceeds).
    let _ = store.claim_intent(intent.id, params.worker_id);

    if cancel.is_cancelled() {
        store.finish_intent(intent.id, false, "cancelled before start");
        return WorkerRun {
            rounds: 0,
            facts_written: 0,
            findings_reported: 0,
            observed: false,
            refused_out_of_role: false,
            stop: Some(StageStop::Cancelled),
        };
    }

    let system = Message::System(worker_system_message(offer, intent));
    let user = Message::User(WORKER_KICKOFF.to_owned());
    let mut current: Vec<Message> = Vec::new();
    let max_rounds = params.max_rounds.max(1);

    let facts_before = store.facts().len();
    let mut findings_reported = 0usize;
    let mut refused_out_of_role = false;
    let mut stop: Option<StageStop> = None;
    let mut finished_clean = false;
    let mut rounds = 0u32;

    for round in 1..=max_rounds {
        if cancel.is_cancelled() {
            stop = Some(StageStop::Cancelled);
            break;
        }
        rounds = round;
        let mut messages = Vec::with_capacity(2 + current.len());
        messages.push(system.clone());
        messages.push(user.clone());
        messages.extend(current.iter().cloned());

        let round_out = match post_round(transport, model, &messages, offer, round, cancel).await {
            Ok(r) => r,
            Err(s) => {
                stop = Some(s);
                break;
            }
        };
        if round_out.calls.is_empty() {
            finished_clean = true;
            break;
        }
        current.push(Message::Assistant {
            content: round_out.text.clone(),
            tool_calls: round_out.calls.iter().map(|c| c.echo()).collect(),
        });
        let mut cancelled = false;
        for call in &round_out.calls {
            if cancel.is_cancelled() {
                cancelled = true;
                break;
            }
            let (content, outcome) = dispatch_call_content(facade, tier, call).await;
            match outcome {
                Dispatched::OutOfRole => refused_out_of_role = true,
                Dispatched::Ok => {
                    if call.shown_name() == "report_finding" {
                        findings_reported += 1;
                    }
                }
                Dispatched::Error => {}
            }
            current.push(Message::Tool {
                call_id: call.id.clone(),
                content,
            });
        }
        if cancelled {
            stop = Some(StageStop::Cancelled);
            break;
        }
    }

    let facts_written = store
        .facts()
        .len()
        .saturating_sub(facts_before)
        .saturating_sub(findings_reported);
    let observed = finished_clean && stop.is_none();
    let result = if observed {
        format!(
            "observed: {} fact(s), {} finding(s)",
            facts_written, findings_reported
        )
    } else {
        stop.as_ref()
            .map(StageStop::message)
            .unwrap_or_else(|| "stopped without finishing".to_owned())
    };
    store.finish_intent(intent.id, observed, &clamp(&result, 512));

    WorkerRun {
        rounds,
        facts_written,
        findings_reported,
        observed,
        refused_out_of_role,
        stop,
    }
}

/// The worker's single intent placed in the **system** message (§8 risk 2): the
/// static worker system prompt, then the one assigned step. The step never goes
/// in the user message, so compaction (which keeps the system prompt) cannot
/// drop it.
fn worker_system_message(offer: Offer, intent: &Intent) -> String {
    let base = driver::prompt::system_prompt(offer);
    format!(
        "{base}\n\nYour assigned step (carry out exactly this one step, record what you observed, then stop):\n{}",
        clamp(intent.text.trim(), MAX_INTENT_TEXT)
    )
}

/// The worker's fixed user kickoff — never the intent (which lives in the
/// system message).
const WORKER_KICKOFF: &str = "Carry out your assigned step now.";

/// The worker's [`Offer`]: [`Role::Worker`], memory off (it uses the exploration
/// store, not the AP6 conversational memory), no tasks. At [`Tier::Send`] its
/// offer includes the two scope-caged send tools; at Tier 1 it does not.
pub fn worker_offer(tier: Tier) -> Offer {
    Offer {
        tier,
        role: Role::Worker,
        memory: MemoryMode::Off,
        tasks: false,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::sync::Arc;

    use super::super::planner::testkit::*;
    use super::super::planner::{run_planner_round, Situation};
    use super::*;
    use crate::apprentice::test_support::MockTools;
    use crate::apprentice::tier3::store::{ExplorationStore, IntentStatus, Provenance};
    use crate::apprentice::tools::{self, offered, tool_offered, SendOutcome, SendRequestArgs};

    /// An inner facade that also answers `send_request` with a canned, recorded
    /// exchange (as the engine's Tier-2 facade would), so the worker's send →
    /// log-activity → verifiable-fact path can be exercised without a socket.
    #[derive(Default)]
    struct SendingTools {
        inner: MockTools,
    }

    impl ApprenticeTools for SendingTools {
        async fn query_history(
            &self,
            a: tools::QueryHistoryArgs,
        ) -> Result<tools::HistoryDigest, tools::ToolError> {
            self.inner.query_history(a).await
        }
        async fn get_entity(
            &self,
            a: tools::GetEntityArgs,
        ) -> Result<tools::EntitySummary, tools::ToolError> {
            self.inner.get_entity(a).await
        }
        async fn list_insertion_points(
            &self,
            a: tools::ListPointsArgs,
        ) -> Result<tools::InsertionSummary, tools::ToolError> {
            self.inner.list_insertion_points(a).await
        }
        async fn add_note(
            &self,
            a: tools::AddNoteArgs,
        ) -> Result<tools::NoteReceipt, tools::ToolError> {
            self.inner.add_note(a).await
        }
        async fn send_request(&self, _a: SendRequestArgs) -> Result<SendOutcome, tools::ToolError> {
            Ok(SendOutcome {
                sent: true,
                dropped: None,
                mutating: false,
                awaited_confirm: false,
                status: Some(200),
                response_len: Some(321),
                history_id: Some(7),
            })
        }
    }

    fn worker_facade(store: Arc<ExplorationStore>, intent_id: u64) -> Tier3Facade<SendingTools> {
        Tier3Facade::worker(SendingTools::default(), store, intent_id)
    }

    fn an_intent(store: &Arc<ExplorationStore>) -> Intent {
        store.add_intent(None, "Send GET /api/users?id=2 and compare to id=1")
    }

    // -- confinement (§8 risk 8) ---------------------------------------------

    #[test]
    fn the_worker_offer_is_exactly_the_confined_set() {
        // At Tier 2 the worker is offered exactly: the three read tools, the two
        // scope-caged send tools, the two write-back tools, the external-tool
        // shell (`run_tool`, AT11) and the three active-engagement tools
        // (`oast`/`canary`/`scan`, T2-C) — and nothing of the planner's, the AP6
        // memory/task/card tools or prove_goal.
        let names: Vec<&str> = offered(worker_offer(Tier::Send)).map(|t| t.name).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(
            sorted,
            vec![
                "canary",
                "get_entity",
                "list_insertion_points",
                "oast",
                "query_history",
                "report_finding",
                "run_check",
                "run_tool",
                "scan",
                "send_request",
                "write_fact",
            ],
            "worker confined set at Tier 2"
        );
        // Excludes every planning / memory / task / card / judgment tool.
        for forbidden in [
            "record_intent",
            "set_goals",
            "set_constraints",
            "add_test_scope",
            "prove_goal",
            "memory_list",
            "memory_read",
            "memory_write",
            "memory_delete",
            "task_start",
            "add_note",
            "cook_recipe",
            "propose_cast",
        ] {
            assert!(
                tool_offered(forbidden, worker_offer(Tier::Send)).is_none(),
                "worker must not be offered {forbidden}"
            );
        }
        // At Tier 1 the worker loses the two send tools and the external-tool
        // shell (all target-touching), nothing else changes.
        let t1: Vec<&str> = offered(worker_offer(Tier::ReadOnly))
            .map(|t| t.name)
            .collect();
        assert!(
            !t1.contains(&"send_request")
                && !t1.contains(&"run_check")
                && !t1.contains(&"run_tool")
                // The active-engagement tools are a Tier-2 opt-in too (T2-C).
                && !t1.contains(&"oast")
                && !t1.contains(&"canary")
                && !t1.contains(&"scan")
        );
        assert!(t1.contains(&"write_fact") && t1.contains(&"query_history"));
    }

    // -- asymmetry (§8 risk 2) -----------------------------------------------

    #[tokio::test]
    async fn the_intent_is_in_the_system_message_not_the_user_message() {
        let store = Arc::new(ExplorationStore::new());
        let intent = an_intent(&store);
        let facade = worker_facade(store.clone(), intent.id);
        // The model finishes at once (no tool call); we only inspect the request.
        let script = Script::new(vec![sse(&[finish_event()])]);
        let cancel = CancellationToken::new();
        run_worker(
            &facade,
            &script,
            "qwen-test",
            &intent,
            WorkerParams::new(1, Tier::Send),
            &cancel,
        )
        .await;

        let req = &script.requests()[0];
        let messages = req["messages"].as_array().unwrap();
        let system = messages.iter().find(|m| m["role"] == "system").unwrap()["content"]
            .as_str()
            .unwrap();
        let user = messages.iter().find(|m| m["role"] == "user").unwrap()["content"]
            .as_str()
            .unwrap();
        assert!(
            system.contains("Send GET /api/users?id=2"),
            "intent must be in the system message: {system}"
        );
        assert!(
            !user.contains("/api/users?id=2"),
            "intent must not be in the user message: {user}"
        );
    }

    // -- happy path: planner round → worker run → write-back -----------------

    #[tokio::test]
    async fn planner_emits_then_worker_executes_and_writes_back() {
        let store = Arc::new(ExplorationStore::new());

        // One planner round emits an intent.
        let planner = Tier3Facade::planner(MockTools::default(), store.clone());
        let plan_script = Script::new(vec![sse(&[call_event(
            0,
            "i0",
            "record_intent",
            r#"{"text":"Send GET /api/users?id=2 and write what you see"}"#,
        )])]);
        let cancel = CancellationToken::new();
        let round = run_planner_round(
            &planner,
            &plan_script,
            "m",
            &Situation::new("find an IDOR on /api/users"),
            Tier::ReadOnly,
            &cancel,
        )
        .await;
        assert_eq!(round.recorded_intents, 1);
        let intent = round.intents[0].clone();
        assert_eq!(intent.status, IntentStatus::Pending);

        // One worker run: it sends (recorded as txn 7), then writes a fact
        // citing txn 7, then finishes.
        let worker = worker_facade(store.clone(), intent.id);
        let work_script = Script::new(vec![
            // round 1: send the request
            sse(&[call_event(
                0,
                "s0",
                "send_request",
                r#"{"url":"http://shop.example/api/users?id=2"}"#,
            )]),
            // round 2: write the observed fact, citing the recorded transaction
            sse(&[call_event(
                0,
                "f0",
                "write_fact",
                r#"{"text":"id=2 returned another user's record","source":"observation","confidence":"high","evidence":[7]}"#,
            )]),
            // round 3: nothing more to do
            sse(&[finish_event()]),
        ]);
        let run = run_worker(
            &worker,
            &work_script,
            "m",
            &intent,
            WorkerParams::new(1, Tier::Send),
            &cancel,
        )
        .await;

        assert!(run.stop.is_none(), "{run:?}");
        assert!(run.observed, "the worker finished cleanly");
        assert!(!run.refused_out_of_role);
        assert_eq!(run.facts_written, 1);
        assert_eq!(run.rounds, 3);

        // The intent is now Observed.
        let intent = store.intent(intent.id).unwrap();
        assert_eq!(intent.status, IntentStatus::Observed);

        // The fact is in the store, tied to the intent, and **server-verified**
        // because txn 7 was recorded by the real send (not by the model's
        // claim).
        let facts = store.facts();
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].intent_id, Some(intent.id));
        assert_eq!(facts[0].provenance, Provenance::Verified);
        assert_eq!(facts[0].evidence, vec![crate::matcher::TransactionId(7)]);
    }

    #[tokio::test]
    async fn an_uncited_fact_is_recorded_unverified() {
        // A worker that writes a fact without recorded-activity evidence gets
        // Unverified provenance — the model cannot self-certify.
        let store = Arc::new(ExplorationStore::new());
        let intent = an_intent(&store);
        let facade = worker_facade(store.clone(), intent.id);
        let script = Script::new(vec![
            sse(&[call_event(
                0,
                "f0",
                "write_fact",
                r#"{"text":"I think there is an IDOR","source":"inference","confidence":"low"}"#,
            )]),
            sse(&[finish_event()]),
        ]);
        let cancel = CancellationToken::new();
        let run = run_worker(
            &facade,
            &script,
            "m",
            &intent,
            WorkerParams::new(1, Tier::Send),
            &cancel,
        )
        .await;
        assert!(run.observed);
        assert_eq!(run.facts_written, 1);
        let facts = store.facts();
        assert_eq!(facts[0].provenance, Provenance::Unverified);
    }

    // -- confinement at dispatch: a planning tool call is refused ------------

    #[tokio::test]
    async fn a_planning_tool_call_is_refused_before_dispatch() {
        // The worker model tries to record an intent (re-plan); the offer gate
        // refuses it, nothing is planned, and the run still finishes.
        let store = Arc::new(ExplorationStore::new());
        let intent = an_intent(&store);
        let facade = worker_facade(store.clone(), intent.id);
        let script = Script::new(vec![
            sse(&[call_event(
                0,
                "p0",
                "record_intent",
                r#"{"text":"actually, let me plan something else"}"#,
            )]),
            sse(&[finish_event()]),
        ]);
        let cancel = CancellationToken::new();
        let run = run_worker(
            &facade,
            &script,
            "m",
            &intent,
            WorkerParams::new(1, Tier::Send),
            &cancel,
        )
        .await;

        assert!(run.refused_out_of_role, "{run:?}");
        // No *new* intent was planned by the worker (only the one it executes).
        assert_eq!(store.intents().len(), 1);
    }

    // -- robustness: no panic on a malformed reply, and the intent fails -----

    #[tokio::test]
    async fn a_malformed_reply_does_not_panic_and_fails_the_intent() {
        let store = Arc::new(ExplorationStore::new());
        let intent = an_intent(&store);
        let facade = worker_facade(store.clone(), intent.id);
        let script = Script::new(vec![Reply {
            status: 200,
            content_type: Some("application/json"),
            body: b"}{ garbage not json".to_vec(),
        }]);
        let cancel = CancellationToken::new();
        let run = run_worker(
            &facade,
            &script,
            "m",
            &intent,
            WorkerParams::new(1, Tier::Send),
            &cancel,
        )
        .await;
        assert!(run.stop.is_some());
        assert!(!run.observed);
        assert_eq!(
            store.intent(intent.id).unwrap().status,
            IntentStatus::Failed
        );
    }

    #[tokio::test]
    async fn cancellation_fails_the_intent_without_a_request() {
        let store = Arc::new(ExplorationStore::new());
        let intent = an_intent(&store);
        let facade = worker_facade(store.clone(), intent.id);
        let script = Script::new(vec![sse(&[finish_event()])]);
        let cancel = CancellationToken::new();
        cancel.cancel();
        let run = run_worker(
            &facade,
            &script,
            "m",
            &intent,
            WorkerParams::new(1, Tier::Send),
            &cancel,
        )
        .await;
        assert_eq!(run.stop, Some(StageStop::Cancelled));
        assert!(script.requests().is_empty());
        assert_eq!(
            store.intent(intent.id).unwrap().status,
            IntentStatus::Failed
        );
    }

    // -- activity + coverage (AT9 second fix round) --------------------------

    #[tokio::test]
    async fn a_real_send_is_logged_and_covered_without_query_or_body() {
        // Coverage is recorded where the worker actually tested something, and
        // the activity log names the method, host:port, path and status of a
        // sent request: never its query values, never a body.
        let store = Arc::new(ExplorationStore::new());
        let intent = an_intent(&store);
        let facade = worker_facade(store.clone(), intent.id);
        let args = SendRequestArgs {
            url: "http://shop.test:8081/api/users?id=2&token=SECRET".into(),
            method: Some("GET".into()),
            headers: Vec::new(),
            body: Some("BODYBYTES".into()),
            body_base64: None,
        };
        facade.send_request(args.clone()).await.unwrap();
        facade.send_request(args).await.unwrap();

        let log = store.activity();
        let sent: Vec<&str> = log.iter().map(|a| a.summary.as_str()).collect();
        assert_eq!(
            sent,
            vec![
                "sent GET shop.test:8081 /api/users → 200",
                "sent GET shop.test:8081 /api/users → 200"
            ]
        );
        assert!(!format!("{log:?}").contains("SECRET"));
        assert!(!format!("{log:?}").contains("BODYBYTES"));
        // The row is still recorded activity for the provenance gate.
        assert!(store
            .recorded_txns()
            .contains(&crate::matcher::TransactionId(7)));
        // One coverage key, hit twice.
        let cov = store.coverage();
        assert_eq!(cov.len(), 1, "{cov:?}");
        assert_eq!(cov[0].key, "GET shop.test:8081 /api/users");
        assert_eq!(cov[0].hits, 2);
    }

    #[tokio::test]
    async fn a_request_that_was_not_sent_is_logged_and_never_covered() {
        // A cage drop (or a denial) is in the activity log with its reason,
        // and nothing that did not go out counts as coverage.
        struct Dropping;
        impl ApprenticeTools for Dropping {
            async fn query_history(
                &self,
                _a: tools::QueryHistoryArgs,
            ) -> Result<tools::HistoryDigest, tools::ToolError> {
                Err(tools::ToolError::Unavailable("test".into()))
            }
            async fn get_entity(
                &self,
                _a: tools::GetEntityArgs,
            ) -> Result<tools::EntitySummary, tools::ToolError> {
                Err(tools::ToolError::Unavailable("test".into()))
            }
            async fn list_insertion_points(
                &self,
                _a: tools::ListPointsArgs,
            ) -> Result<tools::InsertionSummary, tools::ToolError> {
                Err(tools::ToolError::Unavailable("test".into()))
            }
            async fn add_note(
                &self,
                _a: tools::AddNoteArgs,
            ) -> Result<tools::NoteReceipt, tools::ToolError> {
                Err(tools::ToolError::Unavailable("test".into()))
            }
            async fn send_request(
                &self,
                a: SendRequestArgs,
            ) -> Result<SendOutcome, tools::ToolError> {
                let denied = a.url.contains("denied");
                Ok(SendOutcome {
                    sent: false,
                    dropped: Some(if denied {
                        "the operator denied the send".to_owned()
                    } else {
                        "scope cage: out of scope (no include rule covers it)".to_owned()
                    }),
                    mutating: true,
                    awaited_confirm: denied,
                    status: None,
                    response_len: None,
                    history_id: None,
                })
            }
        }
        let store = Arc::new(ExplorationStore::new());
        let intent = an_intent(&store);
        let facade = Tier3Facade::worker(Dropping, store.clone(), intent.id);
        let post = |url: &str| SendRequestArgs {
            url: url.into(),
            method: Some("POST".into()),
            headers: Vec::new(),
            body: None,
            body_base64: None,
        };
        facade
            .send_request(post("http://evil.test:9/x"))
            .await
            .unwrap();
        facade
            .send_request(post("http://shop.test/denied"))
            .await
            .unwrap();
        let log = store.activity();
        assert_eq!(
            log[0].summary,
            "not sent POST evil.test:9 /x · scope cage: out of scope (no include rule covers it)"
        );
        assert_eq!(
            log[0].kind,
            crate::apprentice::tier3::store::ActivityKind::Note
        );
        assert_eq!(
            log[1].summary,
            "not sent POST shop.test:80 /denied · the operator denied the send"
        );
        assert_eq!(
            log[1].kind,
            crate::apprentice::tier3::store::ActivityKind::Operator
        );
        assert!(store.coverage().is_empty(), "nothing went out");
        assert!(store.recorded_txns().is_empty());
    }
}
