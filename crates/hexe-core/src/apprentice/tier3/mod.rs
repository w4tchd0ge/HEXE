//! Apprentice **Tier 3** — the autonomous goal-driven exploration layer
//! (`docs/design/apprentice-tier3.md`, Phase AT).
//!
//! Tier 3 is a planner→worker autonomy layer **on top of** the AP6 driver
//! ([`super::driver`]): a planner stage decides, a confined worker stage acts,
//! and both read and write a durable **exploration store** of goals, intents,
//! facts and coverage. This module holds the parts the roadmap marks as
//! model-free and testable first (AT2):
//!
//! - [`store`] — the exploration store: [`Goal`], [`Intent`], [`Fact`],
//!   [`Coverage`] and an append-only [`Activity`] log in an
//!   [`ExplorationStore`]. It is **DB-backed in the one engagement DB**
//!   (roadmap D-T3.5, the F5 pattern): [`ExplorationStore::open`] opens its own
//!   connection on the shared file (WAL, 0600) and keeps its schema version in
//!   the shared `subsystem_schema` table, so a run is **resumable after a
//!   restart**. [`ExplorationStore::new`] keeps a private in-memory backend for
//!   the gates and tests; the JSON round-trip and hard caps are unchanged.
//! - [`gates`] — the provenance / evidence / `prove_goal` quality gates
//!   (roadmap §3.3/§3.4, AT2). **No model**: every gate is a pure function over
//!   the store, so a goal is only ever "proven" on recorded, evidence-bound
//!   activity, never on model prose.
//! - [`prompts`] — the verbatim planner/worker/decompose prompt and gate text
//!   (roadmap §6, AT1). *"The prompts and gates are the product."* The §2.3
//!   planner decision-flow, the §2.4 worker write-back + adversarial-gate +
//!   quality-bar rules, the §2.5 `prove_goal` refusals and the §3.5
//!   untrusted-content tails are held as `&'static str` constants, each pinned
//!   against a recorded fixture by a byte-match test so a later accidental edit
//!   fails CI. Pure data + pure functions; no model, no network.
//! - [`envelope`] — the untrusted-data envelope (AT6, §3.5/§7.3): the per-message
//!   nonce-framed `[[DATA … ]]`/`[[END_DATA …]]` wrapping, the marker
//!   neutraliser, the tool-output boundary and the two code-owned prompt tails,
//!   all pure functions + verbatim static data pinned by byte-match tests, so a
//!   malicious target cannot smuggle instructions into the model's context.
//! - [`decompose`] — the goal-decomposition / task-seeding **setup stage**
//!   (roadmap §2.1/§2.2, AT4): a short, bounded model loop over a strictly
//!   confined toolset (`set_goals`/`set_constraints`/`add_test_scope` only) that
//!   seeds goals, constraints and test scope before anything runs. It exposes
//!   **no send tool**; recorded test scope feeds the [`ScopeCage`](super::ScopeCage),
//!   never bypasses it.
//!
//! Security posture carried from Tiers 1–2 and the roadmap §2:
//! - **Retrieval, not ingestion.** Facts and activity carry references to the
//!   transaction store by id, never inline raw bytes.
//! - **Provenance is server-attached.** A fact whose evidence matches no
//!   recorded activity is stamped [`Provenance::Unverified`] by code, whatever
//!   the model claimed.
//! - **The gates refuse, they do not trust.** `prove_goal` enumerates every
//!   refusal path ([`gates::ProveRefusal`]); a goal with an unbound, unverified,
//!   duplicate or ignored finding, or an unmet quantitative target, cannot pass.
//! - **Never panic on untrusted input.** The store clamps and the gates return
//!   typed refusals; nothing here unwraps on model or tool output.

pub mod decompose;
pub mod envelope;
pub mod gates;
pub mod hunt_prompts;
pub mod orchestrator;
pub mod planner;
pub mod policy;
pub mod prompts;
pub mod remote;
pub mod store;
pub mod tool_run;
pub mod worker;

pub use decompose::{
    run_decompose, Constraint, ConstraintKind, DecomposeFacade, DecomposeGoal, DecomposeReport,
    DecomposeStop, SeedStore,
};
pub use envelope::{
    append_tail, frame, frame_tool_output, neutralise, neutralise_str, tail_for_role,
    EnvelopeError, Nonce,
};
pub use gates::{
    check_provenance, finding_clears_bar, prove_goal, ProveOutcome, ProveRefusal, QualityFailure,
};
pub use hunt_prompts::{
    cells_for, CoverageCell, DirLoadReport as HuntPromptDirLoadReport, HuntPrompt,
    HuntPromptLibrary, PromptFileError, PromptSource, ATTRIBUTION as HUNT_PROMPT_ATTRIBUTION,
    PORT_VERSION as HUNT_PROMPT_PORT_VERSION,
};
pub use orchestrator::{
    default_situation, InnerFacades, Orchestrator, RunBudget, RunControl, RunOutcome, RunReport,
    RunSignalFn,
};
pub use planner::{
    planner_offer, run_planner_round, PlannerRound, Situation, StageStop, Tier3Facade,
};
pub use policy::{
    AllowAlways, ApprovalOp, ApprovalRequest, AutonomyPolicy, AutonomyPosture, PolicyDecision,
    PolicyFacade, PolicyFacades, ProbeDescriptor, ProbeKind, MAX_PENDING_APPROVALS,
};
pub use remote::{
    authorize_endpoint, EndpointPosture, RemoteRefused, UploadDisclosure, UploadItem,
};
pub use store::{
    Activity, ActivityKind, Confidence, Coverage, ExplorationResult, ExplorationStore,
    ExplorationStoreError, Fact, FactSource, Goal, GoalKind, GoalStatus, Intent, IntentStatus,
    Provenance,
};
pub use tool_run::{approve_in_scope, prepare_worker_tool_run, ToolRunRefusal};
pub use worker::{run_worker, worker_offer, WorkerParams, WorkerRun, WORKER_MAX_ROUNDS};

/// Milliseconds since the Unix epoch, saturating to 0 before 1970 (shared by
/// the store's timestamps; mirrors [`super::notes`]).
pub(crate) fn now_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
