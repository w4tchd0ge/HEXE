//! A pane's rule (§10): the header row of a `RequestView`, `ResponseView`
//! or `Region`, drawn as the shared message rule (`peek::message_rule`,
//! `shell.md` L5): the widest of the title forms that fits (layout hints,
//! widest first), the pane's view `TabList` as the switch on the right,
//! and a cue drawn into the rule's run. The rule's row is recorded in the
//! layout map as the node's header.

use hexe_core::tree::{ActionKind, NodeKey, NodeState, Role};
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::Frame;

use super::{Actions, Part};
use crate::action::Action;
use crate::hit::HitMap;
use crate::theme::Theme;
use crate::tree::{Node, Tree};

/// The view switch of `pane`: its `TabList` child keyed `view`, each `Tab`
/// as (label, its `Primary` action, `SELECTED`). Empty when it has none.
pub fn switch<'t>(
    tree: &'t Tree,
    pane: &Node,
    actions: &Actions<'_>,
) -> Vec<(&'t str, Action, bool)> {
    let Some(list) = tree
        .children(pane)
        .iter()
        .find(|n| n.role == Role::TabList && n.key == NodeKey::slot("view"))
    else {
        return Vec::new();
    };
    tree.children(list)
        .iter()
        .filter_map(|t| {
            let a = actions.of_kind(t, ActionKind::Primary)?;
            Some((
                t.label.text.as_str(),
                a.clone(),
                t.state.contains(NodeState::SELECTED),
            ))
        })
        .collect()
}

/// Draws `node`'s rule on the top row of `rect` (the pane) and returns
/// the content area under it.
#[allow(clippy::too_many_arguments)] // the shared rule's inputs
pub fn draw(
    node: &Node,
    titles: &[String],
    switch: &[(&str, Action, bool)],
    caveat: bool,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Rect {
    draw_noted(node, titles, switch, caveat, None, rect, frame, hits, theme)
}

/// [`draw`] with `note` (a row's comment, muted) in the rule's free run
/// (ST5: Traffic's pair at the bottom).
#[allow(clippy::too_many_arguments)] // the shared rule's inputs
pub fn draw_noted(
    node: &Node,
    titles: &[String],
    switch: &[(&str, Action, bool)],
    caveat: bool,
    note: Option<&str>,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Rect {
    let focused = node.state.contains(NodeState::FOCUSED);
    let inner = crate::tools::peek::message_rule(
        titles, switch, focused, caveat, note, rect, frame, hits, theme,
    );
    hits.place(Rect { height: 1, ..rect }, node.id, Part::Header);
    inner
}

/// Draws `cue` into the free run of the rule on `rect`'s top row.
pub fn cue(cue: &Line, rect: Rect, frame: &mut Frame) {
    crate::tools::border::draw_in_rule(cue, rect, frame.buffer_mut());
}
