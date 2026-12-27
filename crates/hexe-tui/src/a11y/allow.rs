//! The agent action allowlist (`docs/arch/semantic-tree.md` §12.3).
//!
//! A tree action reaches an agent (`ui_act`) or a local assistive
//! technology (an AT-SPI action request) only when **both** hold:
//!
//! 1. the node offers it with an exposure an agent may be offered
//!    ([`listed`]: `Read`, or `Act` and named in [`ACT_TABLE`], which is
//!    empty today), and
//! 2. the [`Action`] it resolves to is in the reviewed table
//!    [`agent_may_run`] — checked on the action itself, so a builder that
//!    marks the wrong action `Read` still cannot expose it.
//!
//! Nothing that sends traffic, starts a Ritual or a scan, forwards or drops
//! an intercepted message, writes a file or changes scope is in either
//! table: those stay on the Apprentice's domain tools with their tier, the
//! scope cage and hexe's confirm. The resolved action then runs through
//! [`crate::app::AppState::apply`], the path a key press takes.

use hexe_core::tree::{AgentExposure, NodeId, NodeState};

use crate::action::{Action, CastSettingsCmd, FindCmd};
use crate::dispatch::View;
use crate::tree::Node;

/// `Act` actions an agent may run, one by one (reviewed; empty today).
pub const ACT_TABLE: &[&str] = &[];

/// Whether a node action with exposure `agent` named `name` is offered to
/// agents at all.
pub fn listed(agent: AgentExposure, name: &str) -> bool {
    match agent {
        AgentExposure::Read => true,
        AgentExposure::Act => ACT_TABLE.contains(&name),
        AgentExposure::Never => false,
    }
}

/// The reviewed table: whether an agent may run `action` from the tree.
/// Navigation only — a lens, a place, a menu or an overlay opened, a tab
/// or a view chosen.
pub fn agent_may_run(action: &Action) -> bool {
    crate::shell::tree::exposure(action) == AgentExposure::Read
        || matches!(
            action,
            Action::RecastTabNext
                | Action::RecastTabPrev
                | Action::RecastSelectTab(_)
                | Action::PivotOpen
                // A message's display mode (peek, brief, raw, hex, decoded).
                | Action::View(_)
                // A message pane's view switch item (the message role).
                | Action::MessageView { .. }
                // A message pane's find: open it, walk the matches, close
                // it. It marks bytes and changes none (replace is not here).
                | Action::Find(FindCmd::Open | FindCmd::Next | FindCmd::Prev | FindCmd::Close)
                | Action::PaneFind {
                    cmd: FindCmd::Open | FindCmd::Next | FindCmd::Prev | FindCmd::Close,
                    ..
                }
                | Action::CastSettings(
                    CastSettingsCmd::Toggle
                        | CastSettingsCmd::ViewSelection
                        | CastSettingsCmd::ViewRequest
                        | CastSettingsCmd::ViewResponse
                        | CastSettingsCmd::ViewOptions
                )
        )
        // Recast's tab list (recast.md §H): the list or its search box
        // shown, the places put back, a step between the marked search
        // hits. The mouse's row presses are not offered.
        || matches!(action, Action::RecastList(c) if !c.is_mouse())
        // Signals (signals.md §9): its list or filter shown, a step between
        // returns; a message press is what it is anywhere else.
        || match action {
            Action::Signals(crate::action::SignalsCmd::InPane { action, .. }) => {
                agent_may_run(action)
            }
            Action::Signals(c) => !c.is_mouse(),
            _ => false,
        }
}

/// Why a tree action was not run (worded for the agent).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// No such node in the current window.
    #[error("no node `{0}` in the current window")]
    NoNode(String),
    /// The node is hidden or disabled now.
    #[error("the node is not shown or not enabled now")]
    NotShown,
    /// The node does not offer the action.
    #[error("the node does not offer `{0}`")]
    NotOffered(String),
    /// A dialog, a menu or a mode is open.
    #[error("a dialog, a menu or a mode is open; the operator closes it")]
    Busy,
    /// Offered, but not to agents.
    #[error("`{0}` is not offered to agents")]
    NotAllowed(String),
}

/// Node `id` when it and its ancestors are shown and enabled now.
fn shown(view: &View, id: NodeId) -> Result<&Node, Refusal> {
    let tree = view.tree();
    let node = tree
        .get(id)
        .ok_or_else(|| Refusal::NoNode(id.to_string()))?;
    let mut at = Some(node);
    while let Some(n) = at {
        if n.state.contains(NodeState::HIDDEN) || n.state.contains(NodeState::DISABLED) {
            return Err(Refusal::NotShown);
        }
        at = tree.parent(n);
    }
    Ok(node)
}

/// The [`Action`] node `id` runs as `name`, with no allowlist: only for the
/// full-control socket ([`crate::watch::control`]). Everyone else goes
/// through [`resolve`].
pub fn resolve_any(view: &View, id: NodeId, name: &str) -> Result<Action, Refusal> {
    shown(view, id)?;
    view.resolve(id, name)
        .cloned()
        .ok_or_else(|| Refusal::NotOffered(name.to_owned()))
}

/// The [`Action`] node `id` runs as `name` for an agent, or why not. The
/// node and its ancestors must be shown and enabled now.
pub fn resolve(view: &View, id: NodeId, name: &str) -> Result<Action, Refusal> {
    let node = shown(view, id)?;
    let offered = node
        .actions
        .iter()
        .find(|a| a.name.as_str() == name)
        .ok_or_else(|| Refusal::NotOffered(name.to_owned()))?;
    if !listed(offered.agent, name) {
        return Err(Refusal::NotAllowed(name.to_owned()));
    }
    let action = view
        .resolve(id, name)
        .ok_or_else(|| Refusal::NotOffered(name.to_owned()))?;
    if !agent_may_run(action) {
        return Err(Refusal::NotAllowed(name.to_owned()));
    }
    Ok(action.clone())
}
