//! A request and its response where only one of them fits (PT042-A P14,
//! `docs/ux/message-views.md` §4): one message at a time, and the switch
//! between them in its rule.
//!
//! ```text
//! ━ ▸ Request  Response · 97 B ━━━━━━━━━━━━━━━ raw  decoded  render ━
//! ```
//!
//! The switch is a `TabList` keyed [`key`] beside the two message nodes,
//! each `Tab` shows (and focuses) its message; the message not shown is
//! `HIDDEN`. The hosts (Recast, Traffic, the Log) say when one is shown and
//! which; what fits is decided here, once.

use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, NodeAction, NodeId, NodeKey, NodeSpec, NodeState, Role,
    TreeText,
};
use ratatui::layout::Rect;
use ratatui::text::Span;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::Part;
use crate::action::{Action, MessageCmd};
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::tree::Tree;
use crate::ui::roles::Actions;

/// Fewest rows a request over its response takes: under it each would have
/// fewer than ten rows of text between its rule and its bottom bar, and
/// one of them is shown at a time. A 24-row terminal is under it.
pub const BOTH_MIN_ROWS: u16 = 24;

/// What the two messages are called: the switch's labels, and what their
/// titles begin with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Names {
    /// The first message's (the request's).
    pub first: &'static str,
    /// The second's.
    pub second: &'static str,
}

/// An exchange's messages.
const EXCHANGE: Names = Names {
    first: "Request",
    second: "Response",
};

/// True when a request and a response one above the other do not both fit
/// in `rows` rows. Side by side each has the full height: both fit.
pub fn one_fits(side_by_side: bool, rows: u16) -> bool {
    !side_by_side && rows < BOTH_MIN_ROWS
}

/// The switch's key.
pub fn key() -> NodeKey {
    NodeKey::slot("message")
}

/// The switch as a node under `parent`; `response`: which one is shown.
/// The switch is agent-readable (changing which message shows reads, it
/// never sends); a host whose whole surface is closed to agents (Ritual,
/// rule 10) uses [`node_agent`] with [`AgentExposure::Never`].
pub fn node(
    parent: NodeId,
    response: bool,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    node_named(
        EXCHANGE,
        parent,
        response,
        resolve,
        AgentExposure::Read,
        false,
    )
}

/// [`node`] with the agent exposure the host gives the switch (`Never`
/// where the tool offers agents nothing, as Ritual does), and with the
/// shown message leading the switch so the focus marker names it
/// (`▸ Response`, enter_or_double_click_on_a_result_reads_the_response).
pub fn node_agent(
    parent: NodeId,
    response: bool,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
    agent: AgentExposure,
) -> NodeSpec {
    node_named(EXCHANGE, parent, response, resolve, agent, true)
}

/// [`node`] for two messages with their own names (Signals: the request
/// that carried a token, and what came back). `shown_first` puts the shown
/// message's tab first (so the pane's `▸` marker sits on it); otherwise the
/// request leads, then the response.
pub fn node_named(
    names: Names,
    parent: NodeId,
    response: bool,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
    agent: AgentExposure,
    shown_first: bool,
) -> NodeSpec {
    let id = parent.child(&key());
    let mut offer = |at: NodeId, cmd: MessageCmd, kind: ActionKind| {
        let action = Action::Message(cmd);
        resolve.push((at, ActionName::new(action.id()), action.clone()));
        NodeAction::new(action.id(), action.title(), kind).agent(agent)
    };
    let mut list = NodeSpec::new(key(), Role::TabList, TreeText::hexe("Message shown"))
        .action(offer(id, MessageCmd::Switch, ActionKind::Secondary));
    let tabs = [
        ("request", names.first, MessageCmd::Request, !response),
        ("response", names.second, MessageCmd::Response, response),
    ];
    // Shown-first only moves the response ahead; the request already leads
    // when it is the shown one.
    let order = if shown_first && response {
        [1, 0]
    } else {
        [0, 1]
    };
    for i in order {
        let (slot, label, cmd, on) = tabs[i];
        let k = NodeKey::slot(slot);
        let action = offer(id.child(&k), cmd, ActionKind::Primary);
        let mut tab = NodeSpec::new(k, Role::Tab, TreeText::hexe(label)).action(action);
        if on {
            tab = tab.state(NodeState::SELECTED);
        }
        list = list.child(tab);
    }
    list
}

/// `title` (`Request · 97 B`, `Response · 200`) with both names in front.
pub fn title(title: &str) -> String {
    title_named(EXCHANGE, title)
}

/// [`title`] for two messages called `names`.
pub fn title_named(names: Names, title: &str) -> String {
    let both = format!("{}  {}", names.first, names.second);
    match title
        .strip_prefix(names.first)
        .or_else(|| title.strip_prefix(names.second))
    {
        Some(rest) => format!("{both}{rest}"),
        // A title that gave its name up for a note.
        None => format!("{both} · {title}"),
    }
}

/// Draws the switch over the names of [`title`] in the rule on the top row
/// of `rect`, the shown one as the active tab.
#[allow(clippy::too_many_arguments)] // a drawing helper's inputs
pub fn draw(
    tree: &Tree,
    list: NodeId,
    actions: &Actions<'_>,
    focused: bool,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let Some(list) = tree.get(list) else {
        return;
    };
    // `─ ` (and `▸ `) before the first name, one cell of padding a name.
    let mut x = rect.x.saturating_add(if focused { 3 } else { 1 });
    for tab in tree.children(list) {
        let text = format!(" {} ", tab.label.text);
        let w = crate::ui::width(&text);
        let r = Rect::new(x, rect.y, w, 1).intersection(rect);
        let style = if tab.state.contains(NodeState::SELECTED) {
            theme.active_subtab()
        } else {
            theme.muted()
        };
        frame.render_widget(Paragraph::new(Span::styled(text, style)), r);
        let press = actions
            .of_kind(tab, ActionKind::Primary)
            .map(|a| HitTarget::Button(Box::new(a.clone())));
        hits.place_node(r, tab.id, Part::Body, press);
        x = x.saturating_add(w);
    }
}
