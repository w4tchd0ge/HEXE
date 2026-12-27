//! T2-A: the Familiar's MCP stream bound to the engine's tool facade.
//!
//! A Familiar is an agent runtime on another, untrusted host. After its bind
//! (`hexe_core::familiar`), the mux's MCP stream is served here by the same
//! dispatcher every other caller goes through, over the **existing Tier-3
//! worker surface**. Nothing here adds a tool or a second tool system.
//!
//! # The binding
//!
//! - **Role:** [`Role::Worker`]. The facade is built by the one production
//!   worker assembly, `tier3_worker_facades`: a worker
//!   [`EngineApprenticeTools`] (its Tier-2 operator confirm off) **always
//!   wrapped in the [`AutonomyPolicy`]**, so a send, a check or an external
//!   tool run is confirmed exactly once, by the policy, and the [`ScopeCage`]
//!   stays on underneath. A bare worker facade is never served: its
//!   `run_tool` has no confirm of its own.
//! - **Tier:** the caller's choice per session (the operator's opt-in). At
//!   [`Tier::ReadOnly`] the worker's offer holds no target-touching tool; the
//!   send tools and the external-tool shell exist only at [`Tier::Send`].
//! - **`allowed_tools`:** narrows the worker's offer and never widens it
//!   (`hexe_core::apprentice::ToolAllow`).
//!
//! # What is not built here
//!
//! The host connection and its token (T3) and the Familiar tab (T4). Until
//! T4 shows `policy.requests()`, a send the policy parks waits unanswered and
//! is never sent (fail-closed); it is withdrawn when the Familiar hangs up.
//! `write_fact` / `report_finding` are offered to a worker but answer
//! "not active" outside an exploration run, as they do for any caller.
//!
//! [`ScopeCage`]: hexe_core::apprentice::ScopeCage

use std::sync::{Arc, Mutex as StdMutex};

use hexe_core::actions::replay::CancellationToken;
use hexe_core::apprentice::tier3::{AutonomyPolicy, InnerFacades, PolicyFacade};
use hexe_core::apprentice::{Role, Tier};
use hexe_core::familiar::{self, BindContext, McpServeError, StreamEndpoint};

use super::super::notice::NoticeTx;
use super::{
    notify_changed, record, record_call, tier3_worker_facades, ApprenticeApi,
    EngineApprenticeTools, ServerState,
};

/// The activity-log kind of the Familiar's own lines.
const ACTIVITY_KIND: &str = "familiar";

/// One bound Familiar session's MCP service, ready to serve its stream.
pub struct FamiliarMcp {
    /// The worker facade under the autonomy policy.
    tools: PolicyFacade<EngineApprenticeTools>,
    tier: Tier,
    /// The bind's allow-list, as the Familiar was told it.
    allowed: Vec<String>,
    /// Withdraws what this session has parked on the policy.
    cancel: CancellationToken,
    state: Arc<StdMutex<ServerState>>,
    ui: NoticeTx,
}

impl ApprenticeApi<'_> {
    /// Builds the MCP service for one bound Familiar session: a Tier-3 worker
    /// facade over the project's stores, under `policy`, at `tier`, narrowed
    /// by the bind's `allowed_tools`. Refuses in the example project, without
    /// an open project, and without an upstream client.
    ///
    /// The caller owns `policy` (and shows its pending approvals); the scope
    /// in `context` is what the Familiar was *told*, never what is enforced:
    /// every send is checked against the live project scope by the cage.
    pub fn familiar_mcp(
        &self,
        context: &BindContext,
        tier: Tier,
        policy: Arc<AutonomyPolicy>,
    ) -> Result<FamiliarMcp, String> {
        self.handle.refuse_in_example("The Familiar is")?;
        let inner = &self.handle.inner;
        if inner.history.is_none() {
            return Err("no project is open".into());
        }
        let facades = tier3_worker_facades(inner, policy)
            .ok_or_else(|| "the Familiar needs an upstream client".to_string())?;
        let cancel = CancellationToken::new();
        let tools = facades.make_for(&cancel, None);
        debug_assert_eq!(
            hexe_core::apprentice::ApprenticeTools::role(&tools),
            Role::Worker
        );
        Ok(FamiliarMcp {
            tools,
            tier,
            allowed: context.allowed_tools.clone(),
            cancel,
            state: self.slot().state.clone(),
            ui: inner.ui.clone(),
        })
    }
}

impl FamiliarMcp {
    /// The tools this session reaches (what its `tools/list` answers).
    pub fn tool_names(&self) -> Vec<String> {
        familiar::effective_tool_names(self.tier, &self.allowed)
    }

    /// Serves the session's MCP stream until the Familiar hangs up or the mux
    /// closes. Every call is an activity line, as for any other caller. When
    /// the service ends (or this future is dropped), what the session has
    /// waiting on the policy is withdrawn: nothing is sent after it is gone.
    pub async fn serve(self, mcp: StreamEndpoint) -> Result<(), McpServeError> {
        // Fires on every way out, a dropped future included.
        let _withdraw = self.cancel.clone().drop_guard();
        record(
            &self.state,
            ACTIVITY_KIND,
            format!("MCP stream bound as a worker ({})", self.tier.label()),
            false,
        );
        notify_changed(&self.ui);
        let served = familiar::serve_mcp(
            &self.tools,
            self.tier,
            &self.allowed,
            mcp,
            |tool, is_error| {
                record_call(
                    &self.state,
                    &self.ui,
                    &hexe_core::apprentice::driver::wire::display_name(tool),
                    is_error,
                );
            },
        )
        .await;
        record(
            &self.state,
            ACTIVITY_KIND,
            match &served {
                Ok(()) => "MCP stream closed".to_owned(),
                Err(e) => format!("MCP stream closed: {e}"),
            },
            served.is_err(),
        );
        notify_changed(&self.ui);
        served
    }
}

#[cfg(test)]
#[path = "apprentice_familiar_tests.rs"]
mod tests;
