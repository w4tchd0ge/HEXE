//! The context line's roles (`docs/arch/semantic-tree.md` §10): a lens's
//! `TabList` of items, its target (`EntityRef`, a `Button` while unset, a
//! `TextInput` while edited) and its attempts `List`, turned into the shared
//! [`ContextLine`] the shell draws (`shell.md` L7). What a node's text does
//! not carry (the strip's fitted titles, the target's split, the history
//! trail) comes from [`Hints`] keyed by node; what a click runs comes from
//! the lens's resolve table ([`Actions`]).
//!
//! Conventions of the roles here: a `Tab`'s `Primary` action is a press,
//! its `Secondary` the double click, its `Destructive` the middle click; a
//! `TabList`'s two `Navigation` actions are next and previous, in that
//! order; an attempt `ListItem` is keyed `Ordinal(i)` (attempt `i + 1`, its
//! value the status code or `failed`), `sending` or `draft`, and the list's
//! first `Navigation` action is the step back.

use std::collections::HashMap;

use hexe_core::tree::{ActionKind, NodeId, NodeKey, NodeState, Role};

use super::{Actions, Paint, PaintItem};
use crate::shell::context_line::{
    Attempt, AttemptState, Attempts, ContextLine, Field, Item, Marker, Switcher, TabNav,
    TargetSlot, Trail,
};
use crate::tree::{Node, Tree};

/// What the context line shows beyond its nodes' text (layout hints).
#[derive(Debug, Clone, Default)]
pub struct Hints {
    /// A `Tab`'s strip text (`+ ▶ (3) 4 GET /a ·A`) and whether its item
    /// is edited, by node.
    pub tabs: HashMap<NodeId, (String, bool)>,
    /// The target's scheme, authority and the unset prompt.
    pub target: Option<TargetHint>,
    /// The target slot shows focus.
    pub target_focused: bool,
    /// The history position at the right edge (`2/3`).
    pub trail: Option<String>,
    /// The attempt badged as Scry's anchor A.
    pub anchor: Option<NodeId>,
    /// The status line's position (`Recast › login · 1 of 3`).
    pub position: Option<String>,
}

/// The target slot's texts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TargetHint {
    /// `https://`.
    pub scheme: String,
    /// `app.example.test:8443`.
    pub authority: String,
    /// `not set · Ctrl+L or click to set it` while there is no target.
    pub unset: Option<String>,
}

/// The context line of a lens whose chip is `chip`: its item switcher from
/// `tabs`, its target from `target`, its attempts from `attempts`; `trail`
/// is the action the history position runs.
#[allow(clippy::too_many_arguments)] // the line's parts, each a node
pub fn line<'a>(
    chip: &'static str,
    tree: &Tree,
    tabs: Option<&Node>,
    target: Option<&Node>,
    attempts: Option<&Node>,
    trail: Option<crate::action::Action>,
    hints: &Hints,
    actions: &Actions<'_>,
    paint: &Paint<'a>,
) -> ContextLine<'a> {
    let mut line = ContextLine::chip(chip);
    if let Some(list) = tabs {
        line.switcher = Some(switcher(tree, list, hints, actions));
    }
    if let Some(t) = target {
        line.target = target_slot(t, hints, actions, paint);
        line.trail = hints.trail.clone().map(|text| Trail {
            text,
            action: trail,
        });
        line.attempts = attempts.and_then(|a| attempt_strip(tree, a, hints, actions));
        line.position = hints.position.clone();
    }
    line
}

/// The item switcher: every shown `Tab` (`HIDDEN` ones are folded away).
fn switcher(tree: &Tree, list: &Node, hints: &Hints, actions: &Actions<'_>) -> Switcher {
    let items = tree
        .children(list)
        .iter()
        .filter(|n| n.role == Role::Tab && !n.state.contains(NodeState::HIDDEN))
        .filter_map(|n| {
            let (label, edited) = hints.tabs.get(&n.id)?;
            let marker = if n.state.contains(NodeState::BUSY) {
                Some(Marker::Sending)
            } else if n.state.contains(NodeState::INVALID) {
                Some(Marker::Failed)
            } else if *edited {
                Some(Marker::Edited)
            } else {
                None
            };
            let press = actions.of_kind(n, ActionKind::Primary)?;
            let mut item = Item::view(
                label.clone(),
                n.state.contains(NodeState::SELECTED),
                press.clone(),
            )
            .marked(marker);
            if let (Some(double), Some(middle)) = (
                actions.of_kind(n, ActionKind::Secondary),
                actions.of_kind(n, ActionKind::Destructive),
            ) {
                item = item.tab(double.clone(), middle.clone());
            }
            Some(item)
        })
        .collect();
    let nav = actions.all_of_kind(list, ActionKind::Navigation);
    Switcher {
        items,
        tabs: match nav.as_slice() {
            [next, prev, ..] => Some(TabNav {
                prev: (*prev).clone(),
                next: (*next).clone(),
            }),
            _ => None,
        },
        plus: None,
        late: false,
    }
}

/// The target slot: the field while the node is a `TextInput` with an
/// [`PaintItem::Input`] payload, else the hint's texts.
fn target_slot<'a>(
    node: &Node,
    hints: &Hints,
    actions: &Actions<'_>,
    paint: &Paint<'a>,
) -> Option<TargetSlot<'a>> {
    let action = actions.of_kind(node, ActionKind::Secondary)?.clone();
    let editing = match (node.role.clone(), paint.get(node.id)) {
        (Role::TextInput, Some(PaintItem::Input(input))) => Some(Field::Line(input)),
        _ => None,
    };
    let hint = hints.target.clone().unwrap_or_default();
    Some(TargetSlot {
        scheme: hint.scheme,
        authority: hint.authority,
        path: String::new(),
        unset: hint.unset,
        editing,
        focused: hints.target_focused,
        action,
    })
}

/// The attempts strip from the attempts `List`.
fn attempt_strip(
    tree: &Tree,
    list: &Node,
    hints: &Hints,
    actions: &Actions<'_>,
) -> Option<Attempts> {
    let back = actions
        .all_of_kind(list, ActionKind::Navigation)
        .first()
        .map(|a| (*a).clone())?;
    let items = tree
        .children(list)
        .iter()
        .filter_map(|n| {
            let action = n
                .actions
                .first()
                .and_then(|a| actions.get(n.id, a.name.as_str()))?
                .clone();
            let (n_shown, state) = match &n.key {
                NodeKey::Ordinal(i) => {
                    let code = n.value.as_ref().and_then(|v| v.text.parse::<u16>().ok());
                    let state = code.map_or(AttemptState::Failed, AttemptState::Status);
                    (*i as usize + 1, state)
                }
                NodeKey::Slot(s) if s == "sending" => {
                    let total = list.count.map_or(0, |c| c.total as usize);
                    (total + 1, AttemptState::Sending)
                }
                NodeKey::Slot(s) if s == "draft" => (0, AttemptState::Draft),
                _ => return None,
            };
            Some(Attempt {
                n: n_shown,
                state,
                active: n.state.contains(NodeState::SELECTED),
                action,
                anchor: hints.anchor == Some(n.id),
            })
        })
        .collect();
    Some(Attempts { items, back })
}
