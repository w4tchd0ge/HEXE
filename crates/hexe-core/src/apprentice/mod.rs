//! The Apprentice (§11): HEXE as a local MCP server for a separate local LLM.
//!
//! **Tier 1 only (M10): the agent touches the target zero times.** This module
//! is the engine-side substrate — the MCP protocol ([`protocol`]), the
//! read-only tool set and the request/response facade the server binds to
//! ([`tools`]), and the quarantined, attributed agent-notes layer
//! ([`notes`]). The TUI binds the facade to its `EngineHandle` stores (D0.3 —
//! "just another operator") and owns the local-only, opt-in transport and the
//! review drawer.
//!
//! **Tier 2 (M11): scope-caged send.** A deliberate operator opt-in exposes two
//! more tools — `send_request` and `run_check` — gated by the deterministic
//! in-code [`ScopeCage`] ([`cage`]): every request the agent would send is
//! checked against the project scope and **dropped before it leaves the box**
//! if out of scope. State-changing requests are held for operator confirmation.
//! The [`Tier`] the server runs at decides which tools are even listed or
//! dispatchable ([`tools::tools_for`]).
//!
//! Security posture, made true in code and asserted by the tests:
//! - **No target-touching tool at Tier 1.** [`tools::TOOLS`] holds exactly
//!   `query_history`, `get_entity`, `list_insertion_points`, `add_note`,
//!   `cook_recipe`; none can emit a packet
//!   ([`tools::exposes_no_target_tool`]). `send_request` / `run_check` live in
//!   [`tools::TIER2_TOOLS`] and are unreachable until [`Tier::Send`] is opted in.
//! - **The cage, not the prompt.** Out-of-scope agent sends are dropped by
//!   [`ScopeCage`] at the request layer, independent of any model output.
//! - **Retrieval, not ingestion.** Every tool result is bounded (counts,
//!   digests, capped samples); raw history bytes never cross the boundary.
//! - **Quarantined, attributed notes.** Agent notes carry
//!   [`notes::NoteSource::Apprentice`] and are born
//!   [`notes::NoteStatus::Quarantined`], a distinct layer the operator reviews.
//! - **No panic on hostile MCP input** ([`protocol`]).
//!
//! **Handoffs (AP1).** Everything the Apprentice hands over — a recipe, a
//! note, a held send or check, a refusal — is recorded as a typed
//! [`handoff::Handoff`] HEXE builds from the tool result (never from model
//! text) into a bounded [`HandoffLog`] the engine persists beside the notes.

pub mod cage;
pub mod cast_tool;
pub mod driver;
pub mod handoff;
pub mod memory;
pub mod namer;
pub mod notes;
pub mod observer;
pub mod protocol;
pub mod role;
pub mod tier;
pub mod tier3;
pub mod tools;
pub mod ui_tools;

pub use cage::{CageDrop, CageVerdict, ScopeCage};
pub use handoff::{
    Handoff, HandoffDraft, HandoffKind, HandoffList, HandoffLog, HandoffState, Payload,
};
pub use notes::{AgentNote, NoteSource, NoteStatus, NoteStore};
pub use protocol::{
    serve_connection, serve_connection_allowing, ToolAllow, PROTOCOL_VERSION, SERVER_NAME,
};
pub use role::{MemoryMode, Offer, Role};
pub use tier::Tier;
pub use tier3::{
    Confidence, ExplorationStore, ExplorationStoreError, Fact, FactSource, Goal, GoalKind,
    GoalStatus, Intent, IntentStatus, ProveOutcome, ProveRefusal, Provenance,
};
pub use tools::{
    background_offers_no_target_tool, exposes_no_target_tool, is_mutating_method, AddNoteArgs,
    AddTestScopeArgs, ApprenticeTools, CheckOutcome, ConstraintInput, ConstraintsReceipt,
    CookRecipeArgs, EntitySummary, FactReceipt, FindingReceipt, GetEntityArgs, GoalInput,
    GoalsReceipt, HistoryDigest, InsertionSummary, IntentReceipt, ListPointsArgs, NoteReceipt,
    QueryHistoryArgs, RecipeShare, RecordIntentArgs, ReportFindingArgs, RunCheckArgs, RunToolArgs,
    RunToolOutcome, SendOutcome, SendRequestArgs, SetConstraintsArgs, SetGoalsArgs,
    TestScopeReceipt, ToolDef, ToolError, WriteFactArgs, DECOMPOSE_TOOLS, TIER2_TOOLS, TIER3_TOOLS,
    TOOLS, WORKER_SHELL_TOOL_DEFS,
};

#[cfg(test)]
pub(crate) mod test_support;

#[cfg(test)]
mod tests;
