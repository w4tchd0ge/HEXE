//! The Apprentice lens as a semantic tree (ST5,
//! `docs/arch/semantic-tree.md` §16 WP-T5, schema in
//! `docs/ux/apprentice.md` "Tree schema (ST5, as built)"): a pure function
//! of the lens's state. Under the window root sits `Lens(apprentice)`, and
//! under it the list column (the view's rows: inbox handoffs, the thread's
//! handoff rows and its thread switcher, today's tool calls, the cage, the
//! memory rows) and, while it is on screen, the detail with the selected
//! handoff's card and its buttons.
//!
//! The same builder makes the dispatcher's tree ([`lens_tree`]: the rows
//! of the last frame's body) and the frame's ([`build`] with the window
//! the frame draws), so the drawing reads its rows from the nodes and
//! places each click region as its node with the press it always had.
//! The card's rows are the window's shared component; the regions it
//! pushes are adopted as the card's nodes ([`Nodes::adopt_since`]).
//!
//! **Chain.** The focus path's contexts are the pane chain exactly (pinned
//! in the tests): the list `apprentice_inbox` → `list` → `apprentice`
//! (with `text_input` first while the activity filter is typed), the
//! detail `apprentice_inbox` → `apprentice`.
//!
//! **Origins (§12).** What a handoff, a tool call, a thread or memory line
//! says is untrusted text (the model's, read from the target), so it is
//! `Origin::Target`; kind words, states and button labels are HEXE's.
//!
//! **Agents and the confirm queue.** Nothing here is offered to agents:
//! every action is `Never`. In particular a card's Approve / Run / Deny /
//! Import / Accept / Discard (`ApprenticeCmd::Press`) never pass
//! [`crate::a11y::allow::agent_may_run`], so the `ui_act` tool cannot
//! approve a pending send or import a recipe; the queue stays fail-closed
//! (pinned by `tree_tests::no_card_button_is_agent_runnable`).
//!
//! [`Nodes::adopt_since`]: crate::tools::lens_tree::Nodes::adopt_since

use std::borrow::Cow;

use hexe_core::tree::{
    ActionKind, ActionName, ContextName, Count, NodeAction, NodeId, NodeKey, NodeSpec, NodeState,
    Role, TreeText,
};

use super::render;
use super::{ApprenticeLens, DETAIL, LIST};
use crate::action::Action;
use crate::apprentice::{ApprenticeCmd as Cmd, CardButton, LensTab};
use crate::keymap::Context;

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn owned(s: String) -> NodeKey {
    NodeKey::Slot(Cow::Owned(s))
}

fn ordinal(i: usize) -> NodeKey {
    NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX))
}

fn ctx(c: Context) -> ContextName {
    ContextName::new(c.name())
}

/// Longest text kept as a node value.
const SUMMARY: usize = 160;

fn cut(s: &str) -> String {
    if s.chars().count() <= SUMMARY {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(SUMMARY).collect();
        out.push('…');
        out
    }
}

/// The rows a frame shows of the view's list: `(first, how many)`, and
/// the body's width (the thread and memory rows are wrapped to it).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Window {
    pub first: usize,
    pub rows: usize,
    pub width: u16,
}

/// Node ids the drawing places.
pub(super) struct Ids;

impl Ids {
    /// `Lens(apprentice)`.
    pub fn lens() -> NodeId {
        NodeId::root(&crate::dispatch::root_key()).child(&slot("apprentice"))
    }
    /// Pane `pane`'s region.
    pub fn pane(pane: usize) -> NodeId {
        Self::lens().child(&slot(if pane == DETAIL { "detail" } else { "list" }))
    }
    /// The list column's rows.
    pub fn rows() -> NodeId {
        Self::pane(LIST).child(&slot("rows"))
    }
    /// The row of handoff `id` (inbox and thread).
    pub fn handoff(id: u64) -> NodeId {
        Self::rows().child(&handoff_key(id))
    }
    /// Memory row `i`.
    pub fn memory(i: usize) -> NodeId {
        Self::rows().child(&ordinal(i))
    }
    /// Thread `i` of the thread switcher.
    pub fn thread(i: usize) -> NodeId {
        Self::pane(LIST).child(&slot("threads")).child(&ordinal(i))
    }
    /// The shown card.
    pub fn card() -> NodeId {
        Self::pane(DETAIL).child(&slot("card"))
    }
    /// The card's button `which`.
    pub fn button(which: CardButton) -> NodeId {
        Self::card().child(&button_key(which))
    }
}

fn handoff_key(id: u64) -> NodeKey {
    owned(format!("handoff-{id}"))
}

fn button_key(which: CardButton) -> NodeKey {
    owned(format!("{which:?}").to_lowercase())
}

/// The node a region the card component pushed belongs to (its row's
/// press or one of its buttons).
pub(super) fn card_node(target: &crate::hit::HitTarget) -> Option<NodeId> {
    use crate::hit::HitTarget;
    match target {
        HitTarget::Button(a) | HitTarget::ReleaseButton(a) => match **a {
            Action::Apprentice(Cmd::Press(_, which)) => Some(Ids::button(which)),
            Action::Apprentice(Cmd::FocusCard(_)) => Some(Ids::card()),
            _ => None,
        },
        _ => None,
    }
}

/// The tree and its resolve table.
pub(super) struct Built {
    /// `Lens(apprentice)`.
    pub spec: NodeSpec,
    /// Every node action and the [`Action`] it resolves to.
    pub resolve: Vec<(NodeId, ActionName, Action)>,
}

/// The node action for `action` on node `id`, recorded in `resolve`.
fn act(
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
    id: NodeId,
    action: Action,
    kind: ActionKind,
) -> NodeAction {
    let name = action.id();
    let a =
        NodeAction::new(name, action.title(), kind).agent(crate::shell::tree::exposure(&action));
    resolve.push((id, ActionName::new(name), action));
    a
}

/// The view's word (the lens's value, the list region's label).
fn view_label(view: LensTab) -> &'static str {
    match view {
        LensTab::Inbox => "Inbox",
        LensTab::Thread => "Thread",
        LensTab::Activity => "Activity",
        LensTab::Cage => "Cage",
        LensTab::Memory => "Memory",
    }
}

/// Builds the lens. `show_focus`: mark the focused pane's node `FOCUSED`
/// (the dispatcher always does; an overlay hides the mark only).
pub(super) fn build(lens: &ApprenticeLens, w: Window, show_focus: bool) -> Built {
    let mut resolve = Vec::new();
    let detail_focus = lens.detail_focused();
    let list_on = show_focus && !detail_focus && !lens.filtering;
    let (trust, warn) = render::header_line(lens);
    let label = view_label(lens.view);

    // The list column.
    let mut region = NodeSpec::new(slot("list"), Role::Region, TreeText::hexe(label))
        .context(ctx(Context::List))
        .value(TreeText::hexe(trust))
        .state(NodeState::FOCUSABLE);
    if warn {
        region = region.description(TreeText::hexe("data leaves this box"));
    }
    if lens.view == LensTab::Thread && lens.data.snap.threads.len() > 1 {
        let snap = &lens.data.snap;
        let mut tabs = NodeSpec::new(slot("threads"), Role::TabList, TreeText::hexe("Threads"));
        for (i, t) in snap.threads.iter().take(usize::from(u8::MAX)).enumerate() {
            let mut tab = NodeSpec::new(
                ordinal(i),
                Role::Tab,
                TreeText::hexe(crate::apprentice::strip_label(t)),
            )
            .action(act(
                &mut resolve,
                Ids::thread(i),
                Action::Apprentice(Cmd::ShowThreadAt(u8::try_from(i).unwrap_or(u8::MAX))),
                ActionKind::Primary,
            ));
            if t.id == snap.shown_thread {
                tab = tab.state(NodeState::SELECTED);
            }
            tabs = tabs.child(tab);
        }
        region = region.child(tabs);
    }
    let (role, list_label) = match lens.view {
        LensTab::Cage => (Role::Document, "Cage"),
        _ => (Role::List, "Rows"),
    };
    let mut rows = NodeSpec::new(slot("rows"), role, TreeText::hexe(list_label))
        .context(ctx(Context::ApprenticeInbox));
    let mut row_focused = false;
    match lens.view {
        LensTab::Inbox => {
            rows = rows.count(Count {
                total: lens.rows.len() as u64,
                first_shown: w.first as u64,
            });
            for r in lens.rows.iter().skip(w.first).take(w.rows) {
                let mut item = NodeSpec::new(
                    handoff_key(r.id),
                    Role::ListItem,
                    TreeText::hexe(r.kind.label()),
                )
                .value(TreeText::target(cut(&r.what)))
                .description(TreeText::hexe(if r.needs {
                    format!("{} · needs you", r.state)
                } else {
                    r.state.to_owned()
                }));
                if lens.sel == Some(r.id) {
                    let mut state = NodeState::SELECTED;
                    if list_on {
                        state |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                        row_focused = true;
                    }
                    item = item.state(state);
                }
                rows = rows.child(item);
            }
        }
        LensTab::Thread => {
            // One item per handoff row in the window (a summary may wrap).
            let lines = &lens.thread_lines;
            rows = rows.count(Count {
                total: lines.len() as u64,
                first_shown: w.first as u64,
            });
            let mut seen: Vec<u64> = Vec::new();
            for l in lines.iter().skip(w.first).take(w.rows) {
                let Some(id) = l.handoff else {
                    continue;
                };
                if seen.contains(&id) {
                    continue;
                }
                seen.push(id);
                let text: String = l.segs.iter().map(|s| s.text.as_str()).collect();
                let mut item = NodeSpec::new(
                    handoff_key(id),
                    Role::ListItem,
                    TreeText::target(cut(text.trim())),
                );
                if lens.thread_sel == Some(id) {
                    let mut state = NodeState::SELECTED;
                    if list_on {
                        state |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                        row_focused = true;
                    }
                    item = item.state(state);
                }
                rows = rows.child(item);
            }
        }
        LensTab::Activity => {
            let theme = crate::theme::Theme::default();
            let all = render::activity_rows(lens, &theme);
            rows = rows.count(Count {
                total: all.len() as u64,
                first_shown: w.first as u64,
            });
            for (i, r) in all.iter().enumerate().skip(w.first).take(w.rows) {
                let mut item =
                    NodeSpec::new(ordinal(i), Role::ListItem, TreeText::hexe(r.what.clone()))
                        .value(TreeText::target(cut(&r.detail)))
                        .description(TreeText::hexe(format!(
                            "{}{}",
                            r.time,
                            r.result
                                .as_ref()
                                .map_or_else(String::new, |(w, _)| format!(" · {w}"))
                        )));
                item = item.state(NodeState::EMPTY);
                rows = rows.child(item);
            }
        }
        LensTab::Cage => {
            rows = rows
                .value(TreeText::hexe(render::tier_words(lens)))
                .state(NodeState::READ_ONLY);
        }
        LensTab::Memory => {
            let lines = render::memory_lines(lens, w.width);
            rows = rows.count(Count {
                total: lines.len() as u64,
                first_shown: w.first as u64,
            });
            for (i, l) in lines.iter().enumerate().skip(w.first).take(w.rows) {
                let text: String = l.segs.iter().map(|s| s.text.as_str()).collect();
                let mut item = NodeSpec::new(
                    ordinal(i),
                    Role::ListItem,
                    TreeText::target(cut(text.trim())),
                );
                if let Some(a) = &l.action {
                    item = item.action(act(
                        &mut resolve,
                        Ids::memory(i),
                        a.clone(),
                        ActionKind::Primary,
                    ));
                }
                if l.marked {
                    item = item.state(NodeState::SELECTED);
                }
                rows = rows.child(item);
            }
        }
    }
    let mut state = rows.state | NodeState::FOCUSABLE;
    if list_on && !row_focused {
        state |= NodeState::FOCUSED;
    }
    rows = rows.state(state);
    if lens.view == LensTab::Activity || lens.filtering {
        // The filter field (typed on the context line).
        let mut input = NodeSpec::new(slot("filter"), Role::TextInput, TreeText::hexe("Filter"))
            .value(TreeText::hexe(lens.filter.text().to_owned()));
        if lens.filtering {
            input = input.context(ctx(Context::TextInput)).state(if show_focus {
                NodeState::FOCUSABLE | NodeState::FOCUSED
            } else {
                NodeState::FOCUSABLE
            });
        } else {
            input = input.state(NodeState::FOCUSABLE);
        }
        rows = rows.child(input);
    }
    region = region.child(rows);

    let mut root = NodeSpec::new(
        slot("apprentice"),
        Role::Lens(Cow::Borrowed("apprentice")),
        TreeText::hexe("Apprentice"),
    )
    .value(TreeText::hexe(label.to_lowercase()))
    .context(ctx(Context::Apprentice))
    .child(region);

    // The detail with the selected handoff's card.
    if lens.detail_shown() {
        let mut detail = NodeSpec::new(slot("detail"), Role::Region, TreeText::hexe("Handed over"))
            .context(ctx(Context::ApprenticeInbox));
        let mut state = NodeState::FOCUSABLE;
        if show_focus && detail_focus {
            state |= NodeState::FOCUSED;
        }
        detail = detail.state(state);
        if let Some(c) = lens.card.as_ref() {
            let title: String = c.title.iter().map(|s| s.text.as_str()).collect();
            let mut card =
                NodeSpec::new(slot("card"), Role::Article, TreeText::hexe(c.kind.label()))
                    .value(TreeText::target(cut(title.trim())))
                    .description(TreeText::hexe(c.right.text.clone()))
                    .action(act(
                        &mut resolve,
                        Ids::card(),
                        Action::Apprentice(Cmd::FocusCard(c.id)),
                        ActionKind::Secondary,
                    ));
            if c.pending {
                card = card.state(NodeState::BUSY);
            }
            let filled = c.filled(lens.button);
            for (i, b) in c.buttons.iter().enumerate() {
                let mut node = NodeSpec::new(
                    button_key(b.which),
                    Role::Button,
                    TreeText::hexe(b.label.clone()),
                )
                .action(act(
                    &mut resolve,
                    Ids::button(b.which),
                    Action::Apprentice(Cmd::Press(c.id, b.which)),
                    ActionKind::Primary,
                ));
                let mut st = NodeState::EMPTY;
                if !b.enabled {
                    st |= NodeState::DISABLED;
                    if let Some(why) = &b.why {
                        node = node.description(TreeText::hexe(why.clone()));
                    }
                }
                if filled == Some(i) {
                    st |= NodeState::SELECTED;
                }
                card = card.child(node.state(st));
            }
            detail = detail.child(card);
        }
        root = root.child(detail);
    }
    Built {
        spec: root,
        resolve,
    }
}

/// The window of the list column for a body `body` (the last frame's for
/// the dispatcher, this frame's for the drawing).
pub(super) fn window(lens: &ApprenticeLens, body: ratatui::layout::Rect) -> Window {
    let h = usize::from(body.height);
    let first = match lens.view {
        LensTab::Inbox => {
            if h > 0 {
                crate::ui::kit::scrollbar::follow_top(lens.sel_index().unwrap_or(0), h)
            } else {
                0
            }
        }
        LensTab::Thread => render::thread_top(lens, lens.thread_lines.len(), h),
        LensTab::Activity => {
            let n = render::activity_rows(lens, &crate::theme::Theme::default()).len();
            lens.activity_top.min(n.saturating_sub(h))
        }
        LensTab::Cage => 0,
        LensTab::Memory => {
            let n = render::memory_lines(lens, body.width).len();
            lens.mem_top.min(n.saturating_sub(h))
        }
    };
    Window {
        first,
        rows: h,
        width: body.width,
    }
}

/// The lens subtree for the dispatcher ([`crate::tools::ToolView::tree`]):
/// the last frame's window, focus as logic.
pub(super) fn lens_tree(lens: &ApprenticeLens) -> crate::dispatch::LensTree {
    let built = build(lens, window(lens, lens.body), true);
    crate::dispatch::LensTree {
        spec: built.spec,
        resolve: built.resolve,
    }
}

/// The lens's tree in the snapshot format (the capture harness).
#[cfg(test)]
pub(crate) fn snapshot_of(state: &crate::app::AppState) -> Option<String> {
    let lens = state
        .tools
        .get(crate::tools::ToolId::Apprentice.index())?
        .tree();
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(lens.spec);
    Some(crate::tree::snapshot(
        &crate::tree::TreeBuilder::new().build(root),
    ))
}
