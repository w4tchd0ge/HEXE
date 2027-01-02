//! Recast's semantic tree (ST2, `docs/arch/semantic-tree.md` §17, schema
//! in `docs/ux/recast.md` "Tree schema"): a pure function of Recast's
//! state. Under the window root sits `Place(recast)`; under it the tab
//! list, and for the shown item a `TabPanel` keyed by its tab id holding
//! the target, the attempts, the cast bar, the request | response split
//! and the Cast Settings region; Recast's dialogs are `Dialog`s.
//!
//! Next to the [`NodeSpec`] the builder returns the side tables that are
//! never in the tree: the [`Action`] each node action resolves to (the
//! lens's resolve table, §7, which ST3's dispatcher reads), the toolbar's
//! layout hints, and the ids the renderer needs. Keys come from domain ids
//! (`RecastTab(id)`, `Insertion{start,end}`); only header lines, attempts
//! and Cast Settings rows, which have none, use `Ordinal`.
//!
//! Text a target wrote (titles taken from the request line, the request
//! and response summaries, headers, body lines, insertion bytes, group
//! names) is `Origin::Target`; HEXE's own labels are `Origin::Hexe`. No
//! action that sends traffic is agent-exposed (§12): `Read` only for
//! focus-like actions (select a tab, switch a view, open Cast Settings,
//! pivot).

use std::borrow::Cow;

use hexe_core::graph::view::EntityRef;
use hexe_core::http::HttpMessage;
use hexe_core::recast::{HistoryView, RecastTab};
use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, Count, NodeAction, NodeId, NodeKey,
    NodeSpec, NodeState, Role, TreeText,
};

use super::layout::RecastLayout;
use super::{bar, Modal, Recast, TabUi, REQUEST, RESPONSE};
use crate::action::{Action, CastSettingsCmd, GroupCmd, InsertionCmd};
use crate::editor::{Editor, OverlayKind};
use crate::keymap::Context;
use crate::render_view::RenderCmd;
use crate::shell::quick_menu::ShellCmd;
use crate::tools::ToolView as _;
use crate::ui::roles::message::{find, pair};
use crate::ui::roles::toolbar::{Hint, Hints, Tone};

/// Longest summary or body line kept as a node value (cells-ish; the
/// builder caps every text at 4 KiB anyway).
const SUMMARY_CHARS: usize = 120;
/// Most header lines described per message.
const MAX_HEADERS: usize = 64;

/// What the builder reads besides Recast itself.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TreeCx<'a> {
    /// One message is shown at a time (P14).
    pub one: bool,
    /// Focus is drawn (no overlay of the app holds it).
    pub show_focus: bool,
    /// `[scope] manual_enforcement` (the bar's note).
    pub scope_enforced: bool,
    /// The live insertion key Cast Settings names.
    pub points_key: Option<&'a str>,
    /// The view's page (`← Places`, the search, the tab list) is drawn;
    /// else only the tab list is there, for the context line's switcher.
    pub page: bool,
    /// The page is drawn on the left bar: its nodes are the bar's entries
    /// (`#rail/recast-back`, `#rail/recast-list`, [`ToolView::side_entry`]),
    /// not the view's.
    ///
    /// [`ToolView::side_entry`]: crate::tools::ToolView::side_entry
    pub rail: bool,
}

/// Ids the renderer looks nodes up by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ids {
    /// `Place(recast)`.
    pub place: NodeId,
    /// The cast bar.
    pub bar: NodeId,
    /// The request and response views (`[request, response]`), when an
    /// item is shown.
    pub panes: Option<[NodeId; 2]>,
    /// The split that holds them.
    pub split: Option<NodeId>,
    /// The Cast Settings region, when an item is shown.
    pub settings: Option<NodeId>,
    /// The request | response divider, when an item is shown.
    pub divider: Option<NodeId>,
    /// The item `TabList`.
    pub tabs: NodeId,
    /// The view's page (its entries' parent).
    pub page: NodeId,
    /// The target, when an item is shown.
    pub target: Option<NodeId>,
    /// The attempts list, when the item has attempts.
    pub attempts: Option<NodeId>,
    /// The template notice, when the item came from a template.
    pub template: Option<NodeId>,
    /// The response's not-kept notice, when there is one.
    pub not_kept: Option<NodeId>,
    /// The empty state, when no item is shown.
    pub empty: Option<NodeId>,
    /// Recast's own dialog (rename, paste), when open.
    pub dialog: Option<NodeId>,
    /// The rename dialog's name field, when open.
    pub dialog_field: Option<NodeId>,
    /// The `From the browser` line (BX5), when the shown tab has one.
    pub browser: Option<NodeId>,
}

/// One frame's Recast tree and its side tables.
#[derive(Debug, Clone)]
pub(crate) struct RecastTree {
    /// The tree (the window root).
    pub spec: NodeSpec,
    /// Every node action and the [`Action`] it resolves to (the
    /// dispatcher reads it, `crate::dispatch`; a click on a cast bar
    /// button runs what it says there).
    pub resolve: Vec<(NodeId, ActionName, Action)>,
    /// The cast bar's layout hints.
    pub hints: Hints,
    /// Ids the renderer needs.
    pub ids: Ids,
}

impl RecastTree {
    /// The action node `id` offers as `name`, if it does.
    #[allow(dead_code)] // ST3's dispatcher; tests
    pub(crate) fn resolve(&self, id: NodeId, name: &str) -> Option<&Action> {
        self.resolve
            .iter()
            .find(|(n, a, _)| *n == id && a.as_str() == name)
            .map(|(_, _, act)| act)
    }
}

/// The builder's working state: the resolve table as it grows.
pub(crate) struct B {
    pub(super) resolve: Vec<(NodeId, ActionName, Action)>,
}

impl B {
    /// `action` on node `id` under its keymap id and title.
    pub(crate) fn act(
        &mut self,
        id: NodeId,
        action: Action,
        kind: ActionKind,
        agent: AgentExposure,
    ) -> NodeAction {
        let name = action.id();
        let a = NodeAction::new(name, action.title(), kind).agent(agent);
        self.resolve.push((id, ActionName::new(name), action));
        a
    }

    /// `action` on node `id` under a navigation name (`nav.confirm`).
    pub(crate) fn named(
        &mut self,
        id: NodeId,
        name: &'static str,
        label: &'static str,
        action: Action,
        kind: ActionKind,
        agent: AgentExposure,
    ) -> NodeAction {
        self.resolve.push((id, ActionName::new(name), action));
        NodeAction::new(name, label, kind).agent(agent)
    }
}

/// The keymap context `c` as a node's context (what the dispatcher's
/// chain reads, ST3).
pub(super) fn ctx(c: Context) -> ContextName {
    ContextName::new(c.name())
}

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn node(key: NodeKey, role: Role, label: &'static str) -> NodeSpec {
    NodeSpec::new(key, role, TreeText::hexe(label))
}

/// `text` cut to [`SUMMARY_CHARS`] characters with hidden characters shown
/// as `·` (the snapshot escapes the rest), as a target's text.
pub(super) fn target_text(text: &str) -> TreeText {
    TreeText::target(super::display_text(text, SUMMARY_CHARS as u16))
}

/// `POST /login HTTP/1.1 · 312 B`, `200 OK · 1.2 KiB`: a message's first
/// line and size.
fn summary(msg: &HttpMessage, extra: &[String]) -> TreeText {
    let bytes = msg.as_bytes();
    let end = bytes
        .iter()
        .position(|b| *b == b'\r' || *b == b'\n')
        .unwrap_or(bytes.len())
        .min(SUMMARY_CHARS * 4);
    let first = String::from_utf8_lossy(bytes.get(..end).unwrap_or_default());
    let mut parts = vec![first.into_owned()];
    parts.push(super::bytes_label(bytes.len()));
    parts.extend(extra.iter().cloned());
    target_text(&parts.join(" · "))
}

/// Recast's tree for this frame.
pub(crate) fn build(r: &Recast, cx: &TreeCx<'_>) -> RecastTree {
    let mut b = B {
        resolve: Vec::new(),
    };
    let root_key = slot("root");
    let root = NodeId::root(&root_key);
    let place_id = root.child(&slot("recast"));
    let mut place = NodeSpec::new(
        slot("recast"),
        Role::Place(Cow::Borrowed("recast")),
        TreeText::hexe("Recast"),
    )
    .context(ContextName::new(crate::keymap::Context::Recast.name()));
    // The view's page (F9, §8.2): `← Places`, the search, the count and
    // the tab list. While it is not drawn (the places are shown, or the
    // frame is too narrow for a left bar) the list stays, for the context
    // line's switcher.
    let (page, ids_tabs) = super::tabs::page(r, place_id, cx.page, cx.show_focus, &mut b);
    if cx.rail {
        // On the left bar the page's nodes are the bar's: drop the
        // view's copy and what it resolved.
        b.resolve.clear();
        // `Tab` at the view's edge stays in the view while its page
        // shows, so the way into the bar is offered here: help and the
        // palette list `shell.rail_focus` for Recast (it focuses the tab
        // list). Agents use the list's own `recast.tabs_focus`.
        place = place.action(b.act(
            place_id,
            Action::Shell(crate::shell::quick_menu::ShellCmd::RailFocus),
            ActionKind::Secondary,
            AgentExposure::Never,
        ));
    } else {
        place = place.child(page);
    }

    let (panel_id, panel) = match r.set.active() {
        Some(tab) => {
            let id = place_id.child(&NodeKey::RecastTab(tab.id().0));
            (id, Some(tab))
        }
        None => (place_id, None),
    };
    let (bar_node, hints, bar_id) = cast_bar(r, cx, panel_id, &mut b);
    let mut ids = Ids {
        place: place_id,
        bar: bar_id,
        panes: None,
        split: None,
        settings: None,
        divider: None,
        tabs: ids_tabs,
        page: place_id.child(&slot(super::tabs::PAGE)),
        target: None,
        attempts: None,
        template: None,
        not_kept: None,
        empty: None,
        dialog: None,
        dialog_field: None,
        browser: None,
    };
    match (panel, r.active_ui()) {
        (Some(tab), Some((_, ui))) => {
            let mut p = NodeSpec::new(
                NodeKey::RecastTab(tab.id().0),
                Role::TabPanel,
                TreeText::hexe(format!("#{}", tab.id().0)),
            );
            if let Some(t) = &ui.template {
                let id = panel_id.child(&slot("template"));
                ids.template = Some(id);
                let (text, _) = super::template::notice_text(t);
                p = p.child(
                    node(slot("template"), Role::Label, "Template")
                        .value(target_text(&text))
                        .action(b.act(
                            id,
                            Action::RecastTemplateChange,
                            ActionKind::Secondary,
                            AgentExposure::Never,
                        )),
                );
            }
            if let Some(prov) = &ui.browser {
                // BX5: where HEXE's browser got the request; the request
                // and the page are a target's text.
                ids.browser = Some(panel_id.child(&slot("from")));
                p = p.child(node(slot("from"), Role::Label, "From the browser").value(
                    target_text(&super::template::browser_text(prov, SUMMARY_CHARS)),
                ));
            }
            p = p.child(target(r, tab, panel_id, &mut b));
            ids.target = Some(panel_id.child(&slot("target")));
            if !tab.history().is_empty() || tab.is_sending() {
                ids.attempts = Some(bar_id.child(&slot("attempts")));
            }
            p = p.child(bar_node);
            let split_id = panel_id.child(&slot("split"));
            let (split, panes) = split(r, cx, tab, ui, split_id, &mut b);
            ids.panes = Some(panes);
            ids.split = Some(split_id);
            if r.not_kept_note(tab).is_some() {
                ids.not_kept = Some(panes[1].child(&slot("not-kept")));
            }
            ids.divider = Some(split_id.child(&slot("divider")));
            p = p.child(split);
            let settings_id = panel_id.child(&slot("settings"));
            ids.settings = Some(settings_id);
            p = p.child(settings(r, cx, settings_id, &mut b));
            place = place.child(p);
        }
        _ => {
            ids.empty = Some(place_id.child(&slot("empty")));
            // No item: the empty state stands where the panes would, and
            // holds the keys the focused (empty) pane has.
            let mut empty = node(slot("empty"), Role::Paragraph, "No Recast item")
                .value(TreeText::hexe("Send a request here, or start a new one"));
            if cx.show_focus && r.modal.is_none() && r.target_edit.is_none() {
                empty = empty.state(NodeState::FOCUSED);
                if let Some(c) = r.focus_chain().first().filter(|c| **c != Context::Recast) {
                    empty = empty.context(ctx(*c));
                }
            }
            place = place.child(bar_node).child(empty);
        }
    }
    if let Some(d) = dialog(r, place_id, &mut b) {
        if r.modal.is_some() {
            let id = place_id.child(&slot("dialog"));
            ids.dialog = Some(id);
            if matches!(r.modal, Some(Modal::Rename { .. } | Modal::Method { .. })) {
                ids.dialog_field = Some(id.child(&slot("name")));
            }
        }
        place = place.child(d);
    }
    let spec = NodeSpec::new(root_key, Role::Window, TreeText::hexe("HEXE")).child(place);
    RecastTree {
        spec,
        resolve: b.resolve,
        hints,
        ids,
    }
}

/// The target: an `EntityRef(host)` that pivots, or a `Button` that sets
/// it; a `TextInput` while it is edited.
fn target(r: &Recast, tab: &RecastTab, panel: NodeId, b: &mut B) -> NodeSpec {
    let id = panel.child(&slot("target"));
    let edit = |b: &mut B| {
        b.act(
            id,
            Action::RecastEditTarget,
            ActionKind::Secondary,
            AgentExposure::Never,
        )
    };
    if let Some(input) = &r.target_edit {
        return node(slot("target"), Role::TextInput, "Target")
            .value(target_text(input.text()))
            .state(NodeState::FOCUSABLE | NodeState::FOCUSED)
            .context(ctx(Context::TextInput))
            .action(edit(b));
    }
    match tab.target() {
        Some(t) => {
            let host = EntityRef::from_node(hexe_core::graph::NodeId::Host(t.host.clone()));
            node(slot("target"), Role::EntityRef(host), "Target")
                .value(target_text(&super::input::target_label(t)))
                .state(NodeState::FOCUSABLE)
                .action(b.act(
                    id,
                    Action::PivotOpen,
                    ActionKind::Navigation,
                    AgentExposure::Read,
                ))
                .action(edit(b))
        }
        None => node(slot("target"), Role::Button, "Set target")
            .value(TreeText::hexe("not set"))
            .state(NodeState::FOCUSABLE)
            .action(edit(b)),
    }
}

/// `List "Attempts"` (a child of the cast bar, between older and newer):
/// every cast of the tab (`#n` with its status), the draft last; `None`
/// before the first cast.
fn attempts(tab: &RecastTab, bar: NodeId, b: &mut B) -> Option<NodeSpec> {
    let id = bar.child(&slot("attempts"));
    let history = tab.history();
    if history.is_empty() && !tab.is_sending() {
        return None;
    }
    let mut list = node(slot("attempts"), Role::List, "Attempts")
        .action(b.act(
            id,
            Action::RecastHistoryPrev,
            ActionKind::Navigation,
            AgentExposure::Never,
        ))
        .action(b.act(
            id,
            Action::RecastHistoryNext,
            ActionKind::Navigation,
            AgentExposure::Never,
        ))
        .count(Count {
            total: history.len() as u64,
            first_shown: 0,
        });
    let view = tab.view();
    for (i, h) in history.iter().enumerate() {
        let key = NodeKey::Ordinal(i as u32);
        let aid = id.child(&key);
        let status = match (
            &h.error,
            h.final_response().and_then(HttpMessage::status_code),
        ) {
            (Some(_), _) | (None, None) => TreeText::hexe("failed"),
            (None, Some(code)) => TreeText::target(code.to_string()),
        };
        let mut state = NodeState::FOCUSABLE;
        if view == HistoryView::Entry(i) {
            state |= NodeState::SELECTED;
        }
        list = list.child(
            NodeSpec::new(key, Role::ListItem, TreeText::hexe(format!("#{}", i + 1)))
                .value(status)
                .state(state)
                .action(b.act(
                    aid,
                    Action::RecastHistorySelect(Some(i)),
                    ActionKind::Primary,
                    AgentExposure::Never,
                )),
        );
    }
    if tab.is_sending() {
        list = list.child(
            node(slot("sending"), Role::ListItem, "Sending")
                .state(NodeState::BUSY)
                .action(b.act(
                    id.child(&slot("sending")),
                    Action::RecastCancelSend,
                    ActionKind::Destructive,
                    AgentExposure::Never,
                )),
        );
    }
    if tab.has_draft() && !history.is_empty() {
        let did = id.child(&slot("draft"));
        let mut state = NodeState::FOCUSABLE;
        if view == HistoryView::Draft {
            state |= NodeState::SELECTED;
        }
        list = list.child(
            node(slot("draft"), Role::ListItem, "Draft")
                .state(state)
                .action(b.act(
                    did,
                    Action::RecastHistorySelect(None),
                    ActionKind::Primary,
                    AgentExposure::Never,
                )),
        );
    }
    Some(list)
}

/// The key of a cast bar button (stable across its states: `[ Cast ]`
/// and `[ Cancel ]` are one spot).
fn bar_key(button: &bar::Button, i: usize) -> NodeKey {
    use bar::Look;
    match (&button.action, button.look) {
        (_, Look::Chip(_)) => slot("group-chip"),
        (_, Look::Note) => slot("scope-note"),
        (Action::CastRequest | Action::RecastCancelSend, _) if button.drop.is_none() => {
            slot("cast")
        }
        (_, _) if button.spot => slot("cast-group"),
        (Action::RecastFollowRedirect, _) => slot("follow"),
        (Action::RecastHistoryPrev, _) => slot("older"),
        (Action::RecastHistoryNext, _) => slot("newer"),
        // K1: the method picker (`POST ▾`).
        (Action::RecastMethodMenu, _) => slot("method"),
        (Action::CastSettings(CastSettingsCmd::FollowRedirects), _) => slot("redirects"),
        (Action::SendToRitual, _) => slot("ritual"),
        (Action::RecastGroup(GroupCmd::Dialog), _) => slot("group"),
        (Action::CastSettings(CastSettingsCmd::Toggle), _) => slot("settings"),
        (Action::RecastNewTab, _) => slot("new"),
        (Action::RecastList(_), _) => slot("tabs"),
        _ => NodeKey::Ordinal(i as u32),
    }
}

/// `Toolbar "Cast bar"`: [`bar::buttons`] as nodes (`Button`, the group
/// chip a `ComboBox`, the scope note a `Label`), their give-way as layout
/// hints, and what a click on each runs.
fn cast_bar(r: &Recast, cx: &TreeCx<'_>, parent: NodeId, b: &mut B) -> (NodeSpec, Hints, NodeId) {
    use bar::Look;
    let id = parent.child(&slot("bar"));
    let mut toolbar = node(slot("bar"), Role::Toolbar, "Cast bar");
    let mut hints = Hints::new();
    for (i, button) in bar::buttons(r, cx.scope_enforced, cx.page)
        .into_iter()
        .enumerate()
    {
        if button.attempts {
            // The attempts strip: the list is the toolbar's child, its
            // cells the list's items.
            if let Some(tab) = r.set.active() {
                if let Some(list) = attempts(tab, id, b) {
                    hints.insert(id.child(&slot("attempts")), attempts_hint(r, tab, id));
                    toolbar = toolbar.child(list);
                }
            }
            continue;
        }
        let key = bar_key(&button, i);
        let bid = id.child(&key);
        let plain = button
            .label
            .strip_prefix("[ ")
            .and_then(|l| l.strip_suffix(" ]"))
            .unwrap_or(&button.label)
            .to_owned();
        let read = matches!(button.action, Action::CastSettings(CastSettingsCmd::Toggle));
        // A stepper says what it steps; `redirects off` is a switch with
        // its state as the value.
        let (plain, switch) = match &button.action {
            Action::RecastHistoryPrev => ("Older attempt".to_owned(), None),
            Action::RecastHistoryNext => ("Newer attempt".to_owned(), None),
            Action::CastSettings(CastSettingsCmd::FollowRedirects) => (
                "Follow redirects".to_owned(),
                Some(plain.trim_start_matches("redirects ").to_owned()),
            ),
            Action::SendToRitual => ("Send to Ritual".to_owned(), None),
            _ => (plain, None),
        };
        let shown = button.text.clone().or_else(|| {
            (button.weight != crate::ui::roles::toolbar::Weight::Button
                && !matches!(button.look, Look::Chip(_) | Look::Note))
            .then(|| button.label.clone())
        });
        let agent = if read {
            AgentExposure::Read
        } else {
            AgentExposure::Never
        };
        let (role, label, value, tone, text) = match button.look {
            Look::Chip(t) => (
                Role::ComboBox,
                TreeText::hexe("Group"),
                Some(target_text(button.label.trim_end_matches(" ▾"))),
                match t {
                    super::group::ChipTone::Normal => Tone::Normal,
                    super::group::ChipTone::Casting => Tone::Busy,
                    super::group::ChipTone::Danger => Tone::Danger,
                    super::group::ChipTone::Warn => Tone::Warn,
                },
                Some(button.label.clone()),
            ),
            Look::Note => (Role::Label, TreeText::hexe(plain), None, Tone::Normal, None),
            _ => (
                Role::Button,
                TreeText::hexe(plain),
                switch.map(TreeText::hexe),
                Tone::Normal,
                shown,
            ),
        };
        let mut state = NodeState::EMPTY;
        match button.look {
            Look::Disabled => state |= NodeState::DISABLED,
            Look::On => state |= NodeState::EXPANDED,
            _ => {}
        }
        // `Look::Default` is the bar's default button: the Primary action.
        let kind = if button.look == Look::Default {
            ActionKind::Primary
        } else {
            ActionKind::Secondary
        };
        let mut n = NodeSpec::new(key, role, label).state(state).action(b.act(
            bid,
            button.action.clone(),
            kind,
            agent,
        ));
        n.value = value;
        toolbar = toolbar.child(n);
        hints.insert(
            bid,
            Hint {
                drop: button.drop,
                shorter: button.shorter.clone(),
                right: button.right,
                text,
                tone,
                spot: button.spot,
                weight: button.weight,
                strips: Vec::new(),
                ..Hint::default()
            },
        );
    }
    (toolbar, hints, id)
}

/// Most attempt cells the strip shows (the newest; the shown one always).
const MAX_ATTEMPT_CELLS: usize = 8;

/// The attempts strip's layout hint: its cells, widest form first. A
/// shorter form drops the oldest cell that is not the shown one, down to
/// the shown attempt alone.
fn attempts_hint(r: &Recast, tab: &RecastTab, bar: NodeId) -> Hint {
    use crate::ui::roles::toolbar::{strip_label, Cell, CellTone, Weight};
    let id = bar.child(&slot("attempts"));
    let view = tab.view();
    let anchor = r.anchor_attempt(tab.id());
    let mut cells: Vec<Cell> = tab
        .history()
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let (text, tone) = match (
                &h.error,
                h.final_response().and_then(HttpMessage::status_code),
            ) {
                (None, Some(code)) => (code.to_string(), CellTone::Http(code)),
                _ => ("✗".to_owned(), CellTone::Danger),
            };
            // Scry: the attempt held as anchor A says so.
            let text = if anchor == Some(i) {
                format!("{text} A")
            } else {
                text
            };
            Cell {
                node: id.child(&NodeKey::Ordinal(i as u32)),
                lead: (i + 1).to_string(),
                text,
                tone,
                selected: view == HistoryView::Entry(i),
            }
        })
        .collect();
    if tab.is_sending() {
        cells.push(Cell {
            node: id.child(&slot("sending")),
            lead: String::new(),
            text: "↻".to_owned(),
            tone: CellTone::Busy,
            selected: false,
        });
    }
    if tab.has_draft() && !tab.history().is_empty() {
        cells.push(Cell {
            node: id.child(&slot("draft")),
            lead: String::new(),
            text: "draft".to_owned(),
            tone: CellTone::Warn,
            selected: view == HistoryView::Draft,
        });
    }
    let mut strips = Vec::new();
    // The newest cells, and the shown one wherever it is.
    while cells.len() > MAX_ATTEMPT_CELLS {
        match cells.iter().position(|c| !c.selected) {
            Some(i) => {
                cells.remove(i);
            }
            None => break,
        }
    }
    loop {
        strips.push(cells.clone());
        match cells.iter().position(|c| !c.selected) {
            Some(i) if cells.len() > 1 => {
                cells.remove(i);
            }
            _ => break,
        }
    }
    let mut labels = strips.iter().map(|c| strip_label(c));
    Hint {
        text: labels.next(),
        shorter: labels.map(|l| (bar::rank::ATTEMPT_CELLS, l)).collect(),
        drop: Some(bar::rank::ATTEMPTS),
        weight: Weight::Flat,
        strips,
        ..Hint::default()
    }
}

/// The node of tab `id`'s row in the tab list.
pub(crate) fn tab_row(id: hexe_core::recast::TabId, rail: bool) -> NodeId {
    let page = if rail {
        super::tabs::rail_list()
    } else {
        let root = NodeId::root(&slot("root"));
        root.child(&slot("recast")).child(&slot(super::tabs::PAGE))
    };
    super::tabs::entry_id(page, super::tabs::TABS).child(&NodeKey::RecastTab(id.0))
}

/// The pane focus as drawn: `pane` has the keys (no dialog, no target
/// edit, Cast Settings not focused) and focus is shown.
fn pane_focused(r: &Recast, cx: &TreeCx<'_>, pane: usize) -> bool {
    cx.show_focus
        && r.modal.is_none()
        && r.target_edit.is_none()
        && r.settings.dialog.is_none()
        && !r.settings.focused
        && !r.list.has_keys()
        && r.panes.focus() == pane
}

/// `Split "Request | Response"`: the request view, the divider, the
/// response view.
fn split(
    r: &Recast,
    cx: &TreeCx<'_>,
    tab: &RecastTab,
    ui: &TabUi,
    id: NodeId,
    b: &mut B,
) -> (NodeSpec, [NodeId; 2]) {
    let req_id = id.child(&slot("request"));
    let resp_id = id.child(&slot("response"));
    let div_id = id.child(&slot("divider"));
    let ratio = r
        .panes
        .ratio()
        .and_then(|v| v.first().copied())
        .map_or_else(|| "50%".to_owned(), |p| format!("{p}%"));
    // E3: the split carries the layout choice and the turn, the divider
    // its moves; each is saved to config.toml, so never an agent's (§12).
    let never = AgentExposure::Never;
    let mut s = node(slot("split"), Role::Split, "Request | Response")
        .value(TreeText::hexe(r.layout.label()))
        .action(b.act(
            id,
            Action::Shell(ShellCmd::RecastLayout(None)),
            ActionKind::Secondary,
            never,
        ));
    for l in RecastLayout::ALL {
        s = s.action(b.act(id, l.action(), ActionKind::Secondary, never));
    }
    s = s.action(b.act(id, Action::SplitToggle, ActionKind::Secondary, never));
    let divider = node(slot("divider"), Role::Splitter, "Divider")
        .value(TreeText::hexe(ratio))
        .action(b.act(
            div_id,
            Action::Shell(ShellCmd::ResizePanes),
            ActionKind::Secondary,
            never,
        ))
        .action(b.act(div_id, Action::PaneGrow, ActionKind::Secondary, never))
        .action(b.act(div_id, Action::PaneShrink, ActionKind::Secondary, never));
    let mut req = request(r, cx, tab, ui, req_id, b);
    let mut resp = response(r, cx, tab, ui, resp_id, b);
    let mut divider = divider;
    if cx.one {
        // P14: the switch between them; the other one and the divider are
        // not drawn.
        let shown = r.message_shown() == RESPONSE;
        s = s.child(pair::node(id, shown, &mut b.resolve));
        let hide = if shown { &mut req } else { &mut resp };
        hide.state |= NodeState::HIDDEN;
        divider = divider.state(NodeState::HIDDEN);
    }
    let s = s.child(req).child(divider).child(resp);
    (s, [req_id, resp_id])
}

/// The view switch `brief  raw  hex` / `raw  render` as a `TabList`.
fn view_tabs(id: NodeId, items: &[(&'static str, Action, bool)], b: &mut B) -> NodeSpec {
    let mut list = node(slot("view"), Role::TabList, "View");
    for (name, action, on) in items {
        let key = NodeKey::Slot(Cow::Borrowed(name));
        let tid = id.child(&key);
        let mut state = NodeState::FOCUSABLE;
        if *on {
            state |= NodeState::SELECTED;
        }
        // An item that names its pane is still the view's own action.
        let named = match action {
            Action::MessageView { view, .. } => Action::View(*view),
            other => other.clone(),
        };
        list = list.child(
            NodeSpec::new(key, Role::Tab, TreeText::hexe(*name))
                .state(state)
                .action(b.named(
                    tid,
                    named.id(),
                    named.title(),
                    action.clone(),
                    ActionKind::Primary,
                    AgentExposure::Read,
                )),
        );
    }
    list
}

/// Requests up to this size have their body's parameter names looked at for
/// secrets when points are listed; a point in a larger body is its length.
const POINT_NAMES_CAP: usize = 64 * 1024;

/// The insertion points on `ed` as `InsertionPoint` marks (committed
/// points and the insertion mode's candidates). A secret's is its length.
fn points(ed: &Editor, parent: NodeId, b: &mut B) -> Vec<NodeSpec> {
    let msg = ed.message();
    // Worked out on every frame with points: a small body's names only.
    let secrets = if ed.overlays().is_empty() {
        Vec::new()
    } else {
        crate::tools::cast_settings::secret_spans(msg, POINT_NAMES_CAP)
    };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for o in ed.overlays() {
        let (label, marked) = match o.kind {
            OverlayKind::Insertion => ("Insertion point", false),
            OverlayKind::Candidate { marked, .. } => ("Candidate point", marked),
            _ => continue,
        };
        let (Ok(start), Ok(end)) = (u32::try_from(o.span.start), u32::try_from(o.span.end)) else {
            continue;
        };
        if !seen.insert((start, end)) {
            continue;
        }
        let key = NodeKey::Insertion { start, end };
        let pid = parent.child(&key);
        let mut state = NodeState::FOCUSABLE;
        if marked {
            state |= NodeState::SELECTED;
        }
        let secret = secrets
            .iter()
            .any(|v| v.start < o.span.end && o.span.start < v.end);
        let value = if secret {
            crate::apprentice::request_view::masked_len(o.span.len())
        } else {
            msg.span_text(o.span).into_owned()
        };
        out.push(
            NodeSpec::new(key, Role::InsertionPoint, TreeText::hexe(label))
                .value(target_text(&value))
                .state(state)
                .action(b.act(
                    pid,
                    Action::SendToRitual,
                    ActionKind::Secondary,
                    AgentExposure::Never,
                )),
        );
    }
    out
}

/// The request rule's cue: what went on the wire other than shown, else
/// the length mismatch.
fn request_cue(tab: &RecastTab, ui: &TabUi) -> Option<TreeText> {
    if let Some(item) = tab.shown_item() {
        if let Some(forms) = super::model::withheld_caveats(&item.withheld, item.withheld_why) {
            return forms.into_iter().next().map(|f| target_text(&f));
        }
        if item.downgraded_h2 {
            return Some(TreeText::hexe("sent as HTTP/1.1 · server did not offer h2"));
        }
        if let Some(h) = item.hooks.first() {
            return Some(target_text(&format!("hook {h} applied on cast")));
        }
        if item.written.is_some() {
            return Some(TreeText::hexe("{{variables}} applied on cast"));
        }
    }
    super::shown_mismatch(ui.request.message()).map(|m| {
        TreeText::hexe(format!(
            "Content-Length does not match the body ({} B)",
            m.body
        ))
    })
}

/// The `{{name}}`s that came with the request and are sent as text, with
/// the one action that makes one a variable.
fn plain_note(ui: &TabUi, id: NodeId, b: &mut B) -> Option<NodeSpec> {
    let forms = super::vars::plain_caveats(&ui.plain)?;
    let nid = id.child(&slot("text-names"));
    Some(
        node(slot("text-names"), Role::Status, "Came with the request")
            .value(target_text(forms.first()?))
            .action(b.act(
                nid,
                Action::RecastMakeVariable,
                ActionKind::Secondary,
                AgentExposure::Never,
            )),
    )
}

#[allow(clippy::too_many_arguments)]
fn request(
    r: &Recast,
    cx: &TreeCx<'_>,
    tab: &RecastTab,
    ui: &TabUi,
    id: NodeId,
    b: &mut B,
) -> NodeSpec {
    let brief = r.brief_shown();
    let mut ctx = r.pane_chain(REQUEST).first().map_or("editor", |c| c.name());
    let mut state = NodeState::FOCUSABLE;
    let focused = pane_focused(r, cx, REQUEST);
    let find = &r.find[REQUEST];
    // While a find field is typed in, the editor's keys are not live
    // (`Ctrl+Z` is the field's undo, never the request's).
    if focused && find.typing() {
        ctx = crate::keymap::Context::TextInput.name();
    }
    // A field of the bottom bar has the keys: the bar's node is the focus.
    if focused && !find.typing() {
        state |= NodeState::FOCUSED;
    }
    if brief {
        state |= NodeState::READ_ONLY;
    }
    let length = if tab.options().update_content_length {
        Action::RecastAutoContentLength
    } else {
        Action::FixContentLength
    };
    let mut n = NodeSpec::new(
        slot("request"),
        Role::RequestView { editable: !brief },
        TreeText::hexe("Request"),
    )
    .value(summary(ui.request.message(), &[]))
    .state(state)
    .context(ContextName::new(ctx))
    .action(b.act(
        id,
        Action::Insertion(InsertionCmd::Toggle),
        ActionKind::Secondary,
        AgentExposure::Never,
    ))
    .action(b.act(
        id,
        Action::SendToRitual,
        ActionKind::Secondary,
        AgentExposure::Never,
    ))
    .action(b.act(id, length, ActionKind::Secondary, AgentExposure::Never))
    .child(view_tabs(
        id.child(&slot("view")),
        &request_items(r.req_view),
        b,
    ));
    if let Some(cue) = request_cue(tab, ui) {
        let nid = id.child(&slot("note"));
        let mut note = node(slot("note"), Role::Status, "Note").value(cue);
        if tab.shown_item().is_some_and(|i| !i.withheld.is_empty()) {
            note = note.action(b.act(
                nid,
                Action::VarsShow,
                ActionKind::Secondary,
                AgentExposure::Never,
            ));
        }
        n = n.child(note);
    }
    if let Some(note) = plain_note(ui, id, b) {
        n = n.child(note);
    }
    for p in points(&ui.request, id, b) {
        n = n.child(p);
    }
    // The bottom bar (the message role's): find and replace, the size.
    let meta = r.bar_meta(tab, ui, REQUEST);
    for c in find::nodes(find, &meta, id, focused, false, true, &mut b.resolve) {
        n = n.child(c);
    }
    let keys = !(focused && find.typing());
    crate::ui::roles::message::vim::mode(n, &ui.request, keys, id, &mut b.resolve)
}

/// The request's view switch. `raw` and `pretty` are views of the response
/// too, so those items name the pane they stand on: a press on them does
/// not act on the pane that happens to have the focus.
fn request_items(view: crate::tools::peek::MsgView) -> [(&'static str, Action, bool); 4] {
    use crate::action::ViewCmd;
    view.items().map(|(label, action, on)| match action {
        Action::View(view @ (ViewCmd::Raw | ViewCmd::Pretty)) => (
            label,
            Action::MessageView {
                response: false,
                view,
            },
            on,
        ),
        other => (label, other, on),
    })
}

fn response(
    r: &Recast,
    cx: &TreeCx<'_>,
    tab: &RecastTab,
    ui: &TabUi,
    id: NodeId,
    b: &mut B,
) -> NodeSpec {
    let mut ctx = r
        .pane_chain(RESPONSE)
        .first()
        .map_or("editor", |c| c.name());
    let mut state = NodeState::FOCUSABLE | NodeState::READ_ONLY;
    let focused = pane_focused(r, cx, RESPONSE);
    let find = &r.find[RESPONSE];
    // Only a response's bytes can be searched: no bar without them.
    let barred = r.response_barred(tab);
    // A field of the bottom bar has the keys: the bar's node is the focus.
    if focused && barred && find.typing() {
        ctx = crate::keymap::Context::TextInput.name();
    } else if focused {
        state |= NodeState::FOCUSED;
    }
    let item = tab.shown_item();
    let failed = item.and_then(|i| i.error.as_ref());
    if tab.is_sending() {
        state |= NodeState::BUSY;
    }
    if failed.is_some() {
        state |= NodeState::INVALID;
    }
    let mut n = NodeSpec::new(
        slot("response"),
        Role::ResponseView,
        TreeText::hexe("Response"),
    )
    .state(state)
    .context(ContextName::new(ctx));
    if tab.is_sending() {
        n = n.value(TreeText::hexe("sending")).action(b.act(
            id,
            Action::RecastCancelSend,
            ActionKind::Destructive,
            AgentExposure::Never,
        ));
        return n;
    }
    if let Some(e) = failed {
        let what = if item.is_some_and(|i| i.timed_out) {
            "timed out"
        } else {
            "failed"
        };
        return n
            .value(TreeText::hexe(what))
            .child(node(slot("error"), Role::Alert, "Error").value(target_text(e)));
    }
    let Some(resp) = tab.response() else {
        return n.value(TreeText::hexe("not sent"));
    };
    let mut extra = Vec::new();
    if let Some(i) = item {
        extra.push(super::time_label(i.elapsed));
    }
    n = n.value(summary(resp, &extra));
    if let Some((_, note)) = r.not_kept_note(tab) {
        // QA-2324: the body recast.json kept only the head of.
        n = n.child(
            node(slot("not-kept"), Role::Status, "Body not kept").value(TreeText::hexe(note)),
        );
    }
    if r.render.enabled() {
        // E6: `decoded` between the bytes as received and the render.
        let decoded = r.resp_decoded && !r.render.rendering();
        let pretty = r.resp_pretty && !r.render.rendering();
        let items = [
            (
                "raw",
                Action::Render(RenderCmd::ShowRaw),
                !r.render.rendering() && !decoded && !pretty,
            ),
            (
                crate::tools::decoded::SWITCH,
                Action::ResponseDecoded(true),
                decoded,
            ),
            (
                crate::tools::peek::PRETTY,
                Action::MessageView {
                    response: true,
                    view: crate::action::ViewCmd::Pretty,
                },
                pretty,
            ),
            (
                "render",
                Action::Render(RenderCmd::ShowRender),
                r.render.rendering(),
            ),
        ];
        n = n.child(view_tabs(id.child(&slot("view")), &items, b));
    }
    if super::settings::follow_offered(tab) {
        n = n.action(b.act(
            id,
            Action::RecastFollowRedirect,
            ActionKind::Secondary,
            AgentExposure::Never,
        ));
    }
    n = n.child(headers(resp)).child(body(&ui.response));
    if barred {
        // The bottom bar (the message role's): find, the size and time.
        let meta = r.bar_meta(tab, ui, RESPONSE);
        for c in find::nodes(find, &meta, id, focused, true, false, &mut b.resolve) {
            n = n.child(c);
        }
    }
    n
}

/// `DescriptionList "Headers"`: name and value of each header line, the
/// first [`MAX_HEADERS`]. A credential or a cookie is its length only
/// (`docs/arch/semantic-tree.md` §12: secrets are never in the tree).
fn headers(msg: &HttpMessage) -> NodeSpec {
    let all = msg.headers();
    let mut list = node(slot("headers"), Role::DescriptionList, "Headers").count(Count {
        total: all.len() as u64,
        first_shown: 0,
    });
    for (i, h) in all.iter().take(MAX_HEADERS).enumerate() {
        let i = i as u32;
        let name = msg.span_text(h.name);
        let value = if crate::tools::cast_settings::secret_name(&name) {
            crate::apprentice::request_view::masked_len(h.value.len())
        } else {
            msg.span_text(h.value).into_owned()
        };
        list = list
            .child(
                NodeSpec::new(
                    NodeKey::Ordinal(2 * i),
                    Role::Term,
                    TreeText::hexe("Header"),
                )
                .value(target_text(&name)),
            )
            .child(
                NodeSpec::new(
                    NodeKey::Ordinal(2 * i + 1),
                    Role::Definition,
                    TreeText::hexe("Value"),
                )
                .value(target_text(&value)),
            );
    }
    list
}

/// `Document "Body"`: the body's first line and its line count.
fn body(ed: &Editor) -> NodeSpec {
    let msg = ed.message();
    let bytes = msg.body();
    let lines = if bytes.is_empty() {
        0
    } else {
        bytes.iter().filter(|b| **b == b'\n').count() as u64 + 1
    };
    let end = bytes
        .iter()
        .position(|b| *b == b'\n')
        .unwrap_or(bytes.len())
        .min(SUMMARY_CHARS * 4);
    let first = String::from_utf8_lossy(bytes.get(..end).unwrap_or_default());
    node(slot("body"), Role::Document, "Body")
        .value(target_text(first.trim_end_matches('\r')))
        .count(Count {
            total: lines,
            first_shown: 0,
        })
}

/// `Region "Cast Settings"` (`HIDDEN` while closed): its view tabs and its
/// rows.
fn settings(r: &Recast, cx: &TreeCx<'_>, id: NodeId, b: &mut B) -> NodeSpec {
    let pane = &r.settings;
    let mut state = NodeState::FOCUSABLE;
    if !pane.open {
        state |= NodeState::HIDDEN;
    } else {
        state |= NodeState::EXPANDED;
    }
    if cx.show_focus && r.modal.is_none() && r.target_edit.is_none() && pane.focused {
        state |= NodeState::FOCUSED;
    }
    let mut n = node(slot("settings"), Role::Region, "Cast Settings")
        .state(state)
        .context(ContextName::new(
            crate::keymap::Context::CastSettings.name(),
        ))
        .action(b.act(
            id,
            Action::CastSettings(CastSettingsCmd::Toggle),
            ActionKind::Secondary,
            AgentExposure::Read,
        ));
    if !pane.open {
        return n;
    }
    let subject = super::settings::subject_of(&r.set, &r.tabs, &r.panes, r.render.rendering());
    let view = pane.view(&subject);
    let tabs_id = id.child(&slot("view"));
    let mut tabs = node(slot("view"), Role::TabList, "View");
    for v in crate::tools::cast_settings::View::ALL {
        let key = NodeKey::Slot(Cow::Borrowed(v.label()));
        let tid = tabs_id.child(&key);
        let mut s = NodeState::FOCUSABLE;
        if v == view {
            s |= NodeState::SELECTED;
        }
        tabs = tabs.child(
            NodeSpec::new(key, Role::Tab, TreeText::hexe(v.label()))
                .state(s)
                .action(b.act(
                    tid,
                    Action::CastSettings(v.cmd()),
                    ActionKind::Primary,
                    AgentExposure::Read,
                )),
        );
    }
    n = n.child(tabs);
    let rows = pane.rows(view, &subject, cx.points_key, None);
    let mut list = node(slot("rows"), Role::List, "Rows").count(Count {
        total: rows.len() as u64,
        first_shown: pane.scroll as u64,
    });
    for (i, row) in rows.iter().enumerate() {
        if row.label.is_empty() && row.cells.is_empty() {
            continue;
        }
        // On screen in full; a secret is its length here.
        let cells: Vec<_> = row.cells.iter().map(|c| c.tree_text()).collect();
        let text = if row.label.is_empty() {
            cells.join(" ")
        } else {
            format!("{}: {}", row.label, cells.join(" "))
        };
        let mut s = NodeState::EMPTY;
        if row.act.is_some() {
            s |= NodeState::FOCUSABLE;
        }
        if row.marked {
            s |= NodeState::SELECTED;
        }
        let mut item = NodeSpec::new(
            NodeKey::Ordinal(i as u32),
            Role::ListItem,
            TreeText::hexe("Row"),
        )
        .value(target_text(&text))
        .state(s);
        // P-DE-13: the value edited in its row (never an agent's, §12).
        if let Some(input) = &row.input {
            item = item.child(crate::tools::cast_settings::form::text_field(
                "value", "Value", input, row.secret,
            ));
        }
        list = list.child(item);
    }
    n.child(list)
}

/// Recast's open dialog, if any, as a `MODAL` `Dialog` (the rename field a
/// `TextInput`; the group and Cast Settings dialogs `Field`s, rows and
/// button rows, QA-2777).
fn dialog(r: &Recast, place: NodeId, b: &mut B) -> Option<NodeSpec> {
    let modal = NodeState::MODAL | NodeState::FOCUSED;
    if let Some(m) = &r.modal {
        let id = place.child(&slot("dialog"));
        let mut d =
            NodeSpec::new(slot("dialog"), Role::Dialog, TreeText::hexe(m.title())).state(modal);
        let button = |b: &mut B, key: &'static str, label: &'static str, action: Action, kind| {
            node(slot(key), Role::Button, label)
                .state(NodeState::FOCUSABLE)
                .action(b.act(id.child(&slot(key)), action, kind, AgentExposure::Never))
        };
        match m {
            Modal::Rename { input, .. } => {
                d = d
                    .child(
                        node(slot("name"), Role::TextInput, "Name")
                            .value(target_text(input.text()))
                            .state(NodeState::FOCUSABLE | NodeState::FOCUSED)
                            .context(ctx(Context::TextInput)),
                    )
                    .child(node(
                        slot("prompt"),
                        Role::Paragraph,
                        "Enter renames · Esc cancels",
                    ))
                    .child(node(
                        slot("hint"),
                        Role::Paragraph,
                        "Leave it empty to use the request line",
                    ))
                    .child(button(
                        b,
                        "rename",
                        "Rename",
                        Action::Confirm,
                        ActionKind::Primary,
                    ))
                    .child(button(
                        b,
                        "cancel",
                        "Cancel",
                        Action::Cancel,
                        ActionKind::Secondary,
                    ));
            }
            Modal::Method { input, .. } => {
                d = d
                    .child(
                        node(slot("name"), Role::TextInput, "Method")
                            .value(target_text(input.text()))
                            .state(NodeState::FOCUSABLE | NodeState::FOCUSED)
                            .context(ctx(Context::TextInput)),
                    )
                    .child(node(
                        slot("prompt"),
                        Role::Paragraph,
                        "Enter sets the method · Esc cancels",
                    ))
                    .child(node(
                        slot("hint"),
                        Role::Paragraph,
                        "Only the method changes · nothing is sent",
                    ))
                    .child(button(
                        b,
                        "set",
                        "Set method",
                        Action::Confirm,
                        ActionKind::Primary,
                    ))
                    .child(button(
                        b,
                        "cancel",
                        "Cancel",
                        Action::Cancel,
                        ActionKind::Secondary,
                    ));
            }
            Modal::PasteAsTab => {
                d = d
                    .child(node(
                        slot("prompt"),
                        Role::Paragraph,
                        "Paste a curl command or raw request now",
                    ))
                    // Ctrl+V does not paste in most terminals.
                    .child(node(
                        slot("hint"),
                        Role::Paragraph,
                        "Use your terminal's paste (Ctrl+Shift+V, Shift+Insert)",
                    ))
                    .child(node(slot("hint-2"), Role::Paragraph, "Esc cancels"))
                    .child(button(
                        b,
                        "cancel",
                        "Cancel",
                        Action::Cancel,
                        ActionKind::Primary,
                    ));
            }
        }
        return Some(d);
    }
    if let Some(g) = &r.group_dialog {
        // A `Dialog` of fields, lists and button rows (QA-2777).
        let problem = super::group::dialog_problem(g, &r.set);
        return Some(super::group::form::tree(
            g,
            problem.as_ref(),
            place,
            &mut b.resolve,
        ));
    }
    if let Some(d) = r.settings.boxed_dialog() {
        return Some(crate::tools::cast_settings::form::tree(
            d,
            place,
            r.settings.selection_is_secret(),
            &mut b.resolve,
        ));
    }
    None
}

/// Recast's tree in `state` in the snapshot format (the capture harness's
/// `tree__recast__<state>.txt`); `None` when Recast is not there.
#[cfg(test)]
pub(crate) fn snapshot_of(state: &crate::app::AppState) -> Option<String> {
    let r = state
        .tools
        .get(crate::tools::ToolId::Recast.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Recast>())?;
    let cx = TreeCx {
        show_focus: true,
        one: false,
        scope_enforced: true,
        points_key: None,
        page: false,
        rail: false,
    };
    let built = build(r, &cx);
    Some(crate::tree::snapshot(
        &crate::tree::TreeBuilder::new().build(built.spec),
    ))
}

/// QA-2777: Recast's tree with a dialog open, in the snapshot format, after
/// checking it: no build problem, HEXE labels only, every node action
/// resolves, and nothing in the dialog is offered to agents (§12).
#[cfg(test)]
pub(crate) fn dialog_snapshot(r: &Recast) -> String {
    let cx = TreeCx {
        show_focus: true,
        one: false,
        scope_enforced: true,
        points_key: None,
        page: false,
        rail: false,
    };
    let built = build(r, &cx);
    let tree = crate::tree::TreeBuilder::new().build(built.spec.clone());
    assert_eq!(tree.problems(), [], "build problems");
    let dialogs = [
        slot(super::group::form::KEY),
        slot(crate::tools::cast_settings::form::KEY),
    ];
    let in_dialog = |n: &crate::tree::Node| {
        let mut at = Some(n);
        while let Some(p) = at {
            if dialogs.contains(&p.key) {
                return true;
            }
            at = tree.parent(p);
        }
        false
    };
    let mut dialog_nodes = 0;
    for n in tree.nodes() {
        assert_eq!(
            n.label.origin,
            hexe_core::tree::Origin::Hexe,
            "label of {:?}",
            n.key
        );
        let inside = in_dialog(n);
        dialog_nodes += usize::from(inside);
        for a in &n.actions {
            assert!(
                built.resolve(n.id, a.name.as_str()).is_some(),
                "{} on {:?} does not resolve",
                a.name,
                n.key
            );
            if inside {
                assert_eq!(a.agent, AgentExposure::Never, "{} on {:?}", a.name, n.key);
            }
        }
    }
    assert!(dialog_nodes > 0, "no dialog open");
    crate::tree::snapshot(&tree)
}
