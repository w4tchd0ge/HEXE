//! Post-receive hooks on the history store: the [`HookObserver`] runs the
//! enabled post-receive hooks over every row as it is recorded (the one
//! place every producer's traffic enters the store) and reports each flag
//! with the row's id.
//!
//! Script hooks (P0.5) do not run here: the observer only picks the ones
//! that apply (filters, the scope guard) and hands a capped copy of the
//! exchange to their worker ([`super::script`]), so a slow script never
//! delays an insert.

use crate::apprentice::cage::{CageVerdict, ScopeCage};
use crate::history::{HistoryId, InsertObserver, ToolSource};
use crate::http::HttpMessage;
use crate::net::Target;
use crate::scope::SharedScope;
use crate::vars::SharedVars;

use super::script::ScriptExchange;
use super::{Hook, HookAction, HookPhase, HookReport, HookSet, SharedHooks};

/// Longest request line the scope guard reads.
const MAX_LINE: usize = 8 * 1024;

/// Runs the post-receive hooks over each inserted history row and reports
/// a [`HookReport::Flagged`] per match to the [`SharedHooks`] sink.
#[derive(Debug, Clone)]
pub struct HookObserver {
    hooks: SharedHooks,
    scope: Option<SharedScope>,
    vars: Option<SharedVars>,
}

impl HookObserver {
    /// An observer over `hooks` (no scope: a script hook then sees only the
    /// hosts its `host` filter names).
    pub fn new(hooks: SharedHooks) -> Self {
        Self {
            hooks,
            scope: None,
            vars: None,
        }
    }

    /// The project scope the script hooks' guard reads (strictly, as the
    /// Apprentice's cage does: an empty scope has nothing in it).
    #[must_use]
    pub fn with_scope(mut self, scope: SharedScope) -> Self {
        self.scope = Some(scope);
        self
    }

    /// The user's variables a `host`-filtered script hook may read.
    #[must_use]
    pub fn with_vars(mut self, vars: SharedVars) -> Self {
        self.vars = Some(vars);
        self
    }

    /// True when `request` to `target` is in the project scope (its request
    /// line only, read strictly).
    fn in_scope(&self, target: &Target, request: &[u8]) -> bool {
        let Some(scope) = &self.scope else {
            return false;
        };
        let end = request
            .windows(2)
            .take(MAX_LINE)
            .position(|w| w == b"\r\n")
            .unwrap_or_else(|| request.len().min(MAX_LINE));
        let mut line = request.get(..end).unwrap_or_default().to_vec();
        line.extend_from_slice(b"\r\n\r\n");
        let head = HttpMessage::request(line);
        matches!(
            ScopeCage::new(scope.clone()).check_request(target, &head),
            CageVerdict::Allowed
        )
    }

    /// The enabled, running script hooks of `set` that apply to an
    /// exchange of `tool` with `target`: filters pass, and the host is in
    /// scope or the hook names it with `host`.
    fn scripts_for(
        &self,
        set: &HookSet,
        tool: &ToolSource,
        target: &Target,
        request: &[u8],
    ) -> Vec<Hook> {
        let mut scoped: Option<bool> = None;
        let mut out = Vec::new();
        for (_, hook) in set.iter() {
            let HookAction::Script { script } = &hook.action else {
                continue;
            };
            if script.stopped() || !hook.applies(tool, &target.host) {
                continue;
            }
            if hook.host.is_none() && !*scoped.get_or_insert_with(|| self.in_scope(target, request))
            {
                continue;
            }
            out.push(hook.clone());
        }
        out
    }
}

impl InsertObserver for HookObserver {
    fn observe_insert(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        request: &[u8],
        response: Option<&[u8]>,
    ) {
        let set = self.hooks.get();
        if !set.has_enabled(HookPhase::PostReceive) {
            return;
        }
        for flag in set.post_receive(source, target, request, response) {
            self.hooks.report(HookReport::Flagged { row: id, flag });
        }
        let scripts = self.scripts_for(&set, source, target, request);
        if !scripts.is_empty() {
            let ex = ScriptExchange::capture(id, source, target, request, response);
            self.hooks.enqueue_scripts(ex, scripts, self.vars.clone());
        }
    }
}
