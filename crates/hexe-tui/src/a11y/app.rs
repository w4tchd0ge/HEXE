//! The export on the UI thread (ST4): `[a11y] enabled`, publishing after a
//! drawn frame, AT-SPI action requests, and the Apprentice's
//! `ui_snapshot` / `ui_act` requests. Every tree action runs only through
//! [`allow::resolve`] and then [`AppState::apply`], the path a key press
//! takes.

use std::time::{Duration, Instant};

use hexe_core::apprentice::tools::ToolError;
use hexe_core::apprentice::ui_tools::{UiActArgs, UiActOutcome, UiSnapshot, UiSnapshotArgs};
use hexe_core::tree::NodeId;

use super::allow::{self, Refusal};
use super::map::ExportTree;
use super::snapshot::ui_snapshot;
use crate::app::AppState;
use crate::engine::ui_tree::{UiBridge, UiRequest};
use crate::toast::ToastLevel;

/// How often the loop looks for AT-SPI requests while the export runs.
const A11Y_POLL: Duration = Duration::from_millis(100);

impl AppState {
    /// Applies `[a11y] enabled` (at start and on a reload).
    pub(crate) fn a11y_configure(&mut self, enabled: bool) {
        if let Some(why) = self.a11y.configure(enabled) {
            self.toast(why, ToastLevel::Warn);
        }
    }

    /// After a drawn frame: publishes the window's tree when it changed.
    /// Nothing is built while the export is off.
    pub(crate) fn a11y_drawn(&mut self) {
        if !self.a11y.active() {
            return;
        }
        let view = self.window_view();
        self.a11y.frame(view.as_ref());
    }

    /// When the loop must look at the export again (only while it runs).
    pub(crate) fn a11y_due(&self) -> Option<Instant> {
        self.a11y.active().then(|| Instant::now() + A11Y_POLL)
    }

    /// Reports a stopped export and runs the requests that arrived.
    pub(crate) fn a11y_tick(&mut self) {
        if let Some(why) = self.a11y.poll_failure() {
            tracing::warn!(%why, "accessibility export stopped");
            self.toast(
                format!("Accessibility export stopped · {why}"),
                ToastLevel::Error,
            );
        }
        for request in self.a11y.take_requests() {
            if let Err(why) = self.run_tree_action(request.node, request.action.as_str()) {
                tracing::info!(%why, "accessibility action refused");
            }
        }
    }

    /// Serves the Apprentice's queued `ui_snapshot` / `ui_act` requests.
    pub(crate) fn serve_ui_requests(&mut self) {
        if let Some(bridge) = self.engine.as_ref().map(|e| e.ui_tree()) {
            self.serve_ui_bridge(&bridge);
        }
    }

    /// Serves `bridge`'s queue (the engine's, or a test's).
    pub(crate) fn serve_ui_bridge(&mut self, bridge: &UiBridge) {
        for request in bridge.take() {
            match request {
                UiRequest::Snapshot(args, reply) => {
                    let _ = reply.send(Ok(self.ui_snapshot(&args)));
                }
                UiRequest::Act(args, reply) => {
                    let _ = reply.send(self.ui_act(&args));
                }
            }
        }
    }

    /// The visible window for an agent (§12 exposure filter).
    pub(crate) fn ui_snapshot(&self, args: &UiSnapshotArgs) -> UiSnapshot {
        match self.window_view() {
            Some(view) => ui_snapshot(&ExportTree::of(view.tree()), args.budget()),
            None => UiSnapshot::default(),
        }
    }

    /// Runs one agent node action, or says why not.
    pub(crate) fn ui_act(&mut self, args: &UiActArgs) -> Result<UiActOutcome, ToolError> {
        let id = u64::from_str_radix(args.node.trim(), 16)
            .map(NodeId)
            .map_err(|_| ToolError::BadArgs(format!("`{}` is not a node id", args.node)))?;
        self.run_tree_action(id, &args.action)
            .map_err(|r| match r {
                Refusal::NoNode(_) => ToolError::NotFound(r.to_string()),
                _ => ToolError::Unavailable(r.to_string()),
            })?;
        Ok(UiActOutcome {
            node: id.to_string(),
            action: args.action.clone(),
        })
    }

    /// Resolves `name` on node `id` through the allowlist and runs it as a
    /// key press would. Refused while a dialog, a menu or a mode is open:
    /// the operator closes those.
    fn run_tree_action(&mut self, id: NodeId, name: &str) -> Result<(), Refusal> {
        if self.overlay.is_some() || self.mode.is_some() {
            return Err(Refusal::Busy);
        }
        let view = self
            .window_view()
            .ok_or_else(|| Refusal::NoNode(id.to_string()))?;
        let action = allow::resolve(&view, id, name)?;
        self.apply(action);
        self.dirty = true;
        Ok(())
    }
}
