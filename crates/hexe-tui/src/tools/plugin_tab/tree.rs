//! A plugin tab as a semantic tree (ST6.1, `docs/arch/plugin-view-kit-v2.md`
//! §3.4 and §4, schema in `docs/ux/plugin-views.md` "Tree schema"): a pure
//! function of the tab's cached, already clamped model. It never calls
//! plugin code (rule 5).
//!
//! Under the window root sits `Place(plugin)`, keyed
//! `plugin:<plugin>:<view>`, carrying the view's keymap context and every
//! action the view offers now. Under it HEXE's identity cue, the lens chip,
//! the crumb of a hinted view, the status, the action buttons and the
//! body: the error pane, the loading or empty notice, or one `Region` per
//! declared pane (`list` context) holding its v1 widget as nodes:
//!
//! | Pane | Nodes |
//! |---|---|
//! | `List` | `List` › `ListItem` (row text) |
//! | `Table` | `Table` › header `Row` of `ColumnHeader`s + `Row` › `Cell` |
//! | `Text` | `Document` (value: first line + length) |
//! | `KeyValue` | `DescriptionList` › `Term` + `Definition` |
//! | `Unsupported` | `Status "Unsupported widget"` |
//!
//! v1 rows have no id: they are keyed `Ordinal(index)`, and only the rows
//! a pane shows (plus its selected row) are nodes, with `Count`.
//!
//! A `Rows` pane (API 1.9, ST6.4) is a `List` or a `Table` the same way,
//! but each row is keyed `plugin:<plugin>:<key>` (a row the clamp left
//! without a usable key: `Ordinal(index)`, and it offers nothing), carries
//! its `entity` (the dispatcher's finishing pass gives it HEXE's pivot)
//! and offers its row actions, each resolving to [`Action::PluginRow`].
//! A row action the view cannot run now (disabled, the plugin not
//! answering) is left off the node; the row's menu lists it with why.
//!
//! The same builder makes the dispatcher's tree ([`lens_tree`], the panes'
//! windows of the last frame) and the frame's ([`build`] with the windows
//! the frame draws, the panes it does not draw `HIDDEN`); the drawing
//! places every press as its node.
//!
//! **Chain.** The focus path's contexts are the pane chain exactly
//! (pinned in the tests): `list` on the focused pane's region (the error
//! and state notices stand in pane 0's), then the view's own context on
//! the place.
//!
//! **Origins (§12).** Every string the plugin sent (its title, pane
//! titles, rows, cells, labels, reasons, status, fault) is
//! `Origin::Plugin(<id>)`; HEXE's chrome is never joined with it in one
//! text. **No agent reach** (O3, decided 2026-12-20): every action a
//! plugin causes (its actions, a row's activate, the actions menu,
//! reload) is `AgentExposure::Never` and none is in `a11y/allow.rs`;
//! only HEXE's own navigation (the lens chip, the crumb, Open
//! Extensions) keeps the exposure the shell gives it.

use std::borrow::Cow;

use hexe_core::plugin::view::{PaneModel, Truncation};
use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, Count, NodeAction, NodeId, NodeKey,
    NodeSpec, NodeState, Role, TreeText,
};

use super::PluginTab;
use crate::action::Action;
use crate::keymap::Context;

/// The identity cue's label (HEXE's chrome, never plugin-styled).
pub(crate) const OWNER_LABEL: &str = "◇ plugin";
/// The `⋯` button's label in the tree (size- and glyph-independent).
pub(crate) const MORE_LABEL: &str = "⋯";

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn ordinal(i: usize) -> NodeKey {
    NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX))
}

fn owned(s: String) -> NodeKey {
    NodeKey::Slot(Cow::Owned(s))
}

fn ctx(c: Context) -> ContextName {
    ContextName::new(c.name())
}

/// The node ids the drawing places presses by.
pub(crate) struct Ids {
    place: NodeId,
    plugin: String,
}

impl Ids {
    /// The ids of `tab`'s tree.
    pub fn of(tab: &PluginTab) -> Self {
        Self {
            place: NodeId::root(&crate::dispatch::root_key())
                .child(&NodeKey::plugin(tab.plugin.clone(), tab.view.clone())),
            plugin: tab.plugin.clone(),
        }
    }

    /// `Place(plugin)`.
    pub fn place(&self) -> NodeId {
        self.place
    }

    /// The lens chip.
    pub fn chip(&self) -> NodeId {
        self.place.child(&slot("chip"))
    }

    /// The crumb of a hinted view (`in <Lens>`).
    pub fn crumb(&self) -> NodeId {
        self.place.child(&slot("crumb"))
    }

    /// The action bar.
    pub fn bar(&self) -> NodeId {
        self.place.child(&slot("actions"))
    }

    /// The button of the plugin's action `id`.
    pub fn button(&self, id: &str) -> NodeId {
        self.bar()
            .child(&NodeKey::plugin(self.plugin.clone(), id.to_owned()))
    }

    /// The `⋯` button.
    pub fn more(&self) -> NodeId {
        self.bar().child(&slot("more"))
    }

    /// Pane `i`'s region (the error and state notices are pane 0's).
    pub fn pane(&self, i: usize) -> NodeId {
        self.place.child(&slot("panes")).child(&ordinal(i))
    }

    /// The rows of pane `i` (its `List` or `Table`).
    pub fn rows(&self, i: usize) -> NodeId {
        self.pane(i).child(&slot("rows"))
    }

    /// Row `n` of pane `i` keyed by its index (a v1 row).
    pub fn row(&self, i: usize, n: usize) -> NodeId {
        self.rows(i).child(&ordinal(n))
    }

    /// Row `n` of pane `i` of `tab`: by its key in a `Rows` pane, else by
    /// its index.
    pub fn row_for(&self, tab: &PluginTab, i: usize, n: usize) -> NodeId {
        self.rows(i).child(&row_key(tab, i, n))
    }

    /// The error pane's Reload button.
    pub fn reload(&self) -> NodeId {
        self.pane(0).child(&slot("reload"))
    }

    /// The error pane's Open Extensions button.
    pub fn extensions(&self) -> NodeId {
        self.pane(0).child(&slot("extensions"))
    }
}

/// What a pane shows in a frame: its first row (line, pair) and how many,
/// and whether it is drawn at all (a stack too short shows one pane).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Window {
    /// The first row shown.
    pub first: usize,
    /// Rows shown.
    pub count: usize,
    /// The frame does not draw the pane.
    pub hidden: bool,
}

/// The tree and its resolve table.
pub(crate) struct Built {
    /// `Place(plugin)`, keyed as the window root's child.
    pub spec: NodeSpec,
    /// Every node action and the [`Action`] it runs.
    pub resolve: Vec<(NodeId, ActionName, Action)>,
}

/// A plugin action as a node action: its own id, its label the plugin's,
/// never offered to agents.
fn plugin_action(plugin: &str, id: &str, label: &str, kind: ActionKind) -> NodeAction {
    NodeAction {
        name: ActionName(Cow::Owned(id.to_owned())),
        label: TreeText::plugin(plugin, label),
        kind,
        agent: AgentExposure::Never,
    }
}

/// HEXE's action `a` as a node action, with the exposure the shell gives
/// it (navigation is `Read`, the rest `Never`).
fn hexe_action(a: &Action, kind: ActionKind) -> NodeAction {
    NodeAction::new(a.id(), a.title(), kind).agent(crate::shell::tree::exposure(a))
}

/// A plugin-caused HEXE action (the actions menu, reload, a row's
/// activate): never offered to agents, whatever the shell says.
fn caused_action(a: &Action, kind: ActionKind) -> NodeAction {
    NodeAction::new(a.id(), a.title(), kind)
}

/// The fixed notice of a clamped pane, as HEXE says it.
fn truncation_words(t: Truncation) -> String {
    super::render::truncation_text(t)
}

/// Pane `i`'s label: the plugin's title, or HEXE's `Pane N` when it gave
/// none.
fn pane_label(tab: &PluginTab, i: usize) -> TreeText {
    let declared = tab.spec.panes.get(i).map(|p| p.title.as_str());
    let raw = tab
        .pane(i)
        .and_then(PaneModel::title)
        .or(declared)
        .unwrap_or_default();
    if super::clean_title(raw, hexe_core::plugin::view::MAX_PANE_TITLE_CHARS).is_empty() {
        TreeText::hexe(format!("Pane {}", i + 1))
    } else {
        TreeText::plugin(tab.plugin.clone(), tab.pane_title(i))
    }
}

/// The node key of row `n` of pane `i`: the plugin's key in a `Rows` pane
/// when it has a usable one, else its index.
fn row_key(tab: &PluginTab, i: usize, n: usize) -> NodeKey {
    match tab.row_key(i, n) {
        Some(key) => NodeKey::plugin(tab.plugin.clone(), key.to_owned()),
        None => ordinal(n),
    }
}

/// The rows of a pane a tree holds: the window, and the selected row when
/// it is outside it, in order.
fn shown_rows(len: usize, w: Window, sel: Option<usize>) -> Vec<usize> {
    let end = w.first.saturating_add(w.count).min(len);
    let mut rows: Vec<usize> = (w.first.min(end)..end).collect();
    if let Some(s) = sel.filter(|s| *s < len && !rows.contains(s)) {
        let at = rows.partition_point(|r| *r < s);
        rows.insert(at, s);
    }
    rows
}

/// Builds the tab's tree. `windows`: per pane what is shown (the frame's,
/// or the last frame's for the dispatcher); `show_focus`: mark the
/// focused pane `FOCUSED` (the dispatcher always does).
pub(crate) fn build(tab: &PluginTab, windows: &[Window], show_focus: bool) -> Built {
    let ids = Ids::of(tab);
    let plugin = tab.plugin.as_str();
    let ptext = |s: &str| TreeText::plugin(plugin, s);
    let mut resolve: Vec<(NodeId, ActionName, Action)> = Vec::new();
    let actions = tab.actions();

    let mut place = NodeSpec::new(
        NodeKey::plugin(tab.plugin.clone(), tab.view.clone()),
        Role::Place(Cow::Borrowed("plugin")),
        ptext(&tab.tab_title),
    )
    .state(NodeState::FOCUSABLE);
    if let Some(c) = tab.ctx {
        place = place.context(ctx(c));
    }
    // Every action the view can run now is on the place (keys find it on
    // the focus path); a blocked one only on its (disabled) button.
    for a in actions.iter().filter(|a| a.blocked.is_none()) {
        if let Some(run) = tab.run_action(&a.id) {
            place = place.action(plugin_action(
                plugin,
                &a.id,
                &a.label,
                ActionKind::Secondary,
            ));
            resolve.push((ids.place(), ActionName(Cow::Owned(a.id.clone())), run));
        }
    }
    if !actions.is_empty() {
        let open = Action::PluginViewActions;
        place = place.action(caused_action(&open, ActionKind::Secondary));
        resolve.push((ids.place(), ActionName::new(open.id()), open));
    }
    if tab.fault.is_some() {
        let reload = Action::PluginViewReload;
        place = place.action(caused_action(&reload, ActionKind::Secondary));
        resolve.push((ids.place(), ActionName::new(reload.id()), reload));
    }

    // HEXE's chrome: whose view this is, the chip, the crumb.
    place = place.child(
        NodeSpec::new(slot("owner"), Role::Label, TreeText::hexe(OWNER_LABEL))
            .value(ptext(&tab.plugin)),
    );
    let lens_menu = Action::LensMenu;
    resolve.push((
        ids.chip(),
        ActionName::new(lens_menu.id()),
        lens_menu.clone(),
    ));
    place = place.child(
        NodeSpec::new(slot("chip"), Role::Button, TreeText::hexe("Lens menu"))
            .value(ptext(&tab.tab_title))
            .action(hexe_action(&lens_menu, ActionKind::Primary)),
    );
    if let Some(lens) = tab.lens() {
        let go = lens.go_action();
        resolve.push((ids.crumb(), ActionName::new(go.id()), go.clone()));
        place = place.child(
            NodeSpec::new(
                slot("crumb"),
                Role::Button,
                TreeText::hexe(format!("in {}", lens.title())),
            )
            .action(hexe_action(&go, ActionKind::Primary)),
        );
    }

    // The status: the plugin's, or HEXE's waiting notice.
    if tab.fault.is_none() {
        if tab.waiting {
            let mut s = NodeSpec::new(
                slot("status"),
                Role::Status,
                TreeText::hexe("Waiting for the plugin"),
            )
            .value(ptext(&tab.plugin))
            .state(NodeState::BUSY);
            if tab.waiting_long() {
                s = s.description(TreeText::hexe("open Extensions to disable it"));
            }
            place = place.child(s);
        } else if let Some(status) = tab.model().and_then(|m| m.status.as_ref()) {
            place = place.child(
                NodeSpec::new(slot("status"), Role::Status, TreeText::hexe("Status"))
                    .value(ptext(&status.text())),
            );
        }
    }

    // The action bar.
    if !actions.is_empty() {
        let mut bar = NodeSpec::new(slot("actions"), Role::Toolbar, TreeText::hexe("Actions"));
        for a in &actions {
            let mut b = NodeSpec::new(
                NodeKey::plugin(tab.plugin.clone(), a.id.clone()),
                Role::Button,
                ptext(&a.label),
            )
            .action(plugin_action(plugin, &a.id, &a.label, ActionKind::Primary));
            if let Some(reason) = &a.blocked {
                b = b.state(NodeState::DISABLED);
                // The model's reason is the plugin's; HEXE's own are its (and
                // never name the plugin: its id is plugin text).
                b = b.description(if tab.waiting {
                    TreeText::hexe("the plugin is not answering")
                } else if reason == super::NO_REASON {
                    TreeText::hexe(reason.clone())
                } else {
                    ptext(reason)
                });
            }
            if let Some(run) = tab.run_action(&a.id) {
                resolve.push((ids.button(&a.id), ActionName(Cow::Owned(a.id.clone())), run));
            }
            bar = bar.child(b);
        }
        let open = Action::PluginViewActions;
        resolve.push((ids.more(), ActionName::new(open.id()), open.clone()));
        bar = bar.child(
            NodeSpec::new(slot("more"), Role::Button, TreeText::hexe(MORE_LABEL))
                .action(caused_action(&open, ActionKind::Primary)),
        );
        if tab.actions_truncated() {
            bar = bar.description(TreeText::hexe(format!(
                "first {} actions shown",
                hexe_core::plugin::view::MAX_ACTIONS
            )));
        }
        place = place.child(bar);
    }

    place = place.child(body(tab, &ids, windows, show_focus, &mut resolve));
    Built {
        spec: place,
        resolve,
    }
}

/// The body: the error pane, a state notice, or the panes.
fn body(
    tab: &PluginTab,
    ids: &Ids,
    windows: &[Window],
    show_focus: bool,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    let plugin = tab.plugin.as_str();
    let ptext = |s: &str| TreeText::plugin(plugin, s);
    let focus = tab.panes.focus();
    let mut panes = NodeSpec::new(slot("panes"), Role::Split, TreeText::hexe("Panes"));
    // A notice stands in pane 0: one region, the list keys as in a pane.
    let notice_region = |children: Vec<NodeSpec>| {
        let mut r = NodeSpec::new(ordinal(0), Role::Region, ptext(&tab.tab_title))
            .context(ctx(Context::List))
            .state(NodeState::FOCUSABLE);
        if show_focus {
            r = r.state(NodeState::FOCUSED);
        }
        r.children = children;
        r
    };
    if let Some(fault) = &tab.fault {
        let reload = Action::PluginViewReload;
        let show = Action::Shell(crate::shell::quick_menu::ShellCmd::Extensions);
        resolve.push((ids.reload(), ActionName::new(reload.id()), reload.clone()));
        resolve.push((ids.extensions(), ActionName::new(show.id()), show.clone()));
        return panes.child(notice_region(vec![
            NodeSpec::new(slot("fault"), Role::Alert, TreeText::hexe("Plugin failed"))
                .value(ptext(&tab.plugin))
                .description(ptext(fault)),
            NodeSpec::new(
                slot("reload"),
                Role::Button,
                TreeText::hexe("Reload plugin"),
            )
            .action(caused_action(&reload, ActionKind::Primary)),
            NodeSpec::new(
                slot("extensions"),
                Role::Button,
                TreeText::hexe("Open Extensions"),
            )
            .action(hexe_action(&show, ActionKind::Primary)),
        ]));
    }
    let Some(model) = tab.model() else {
        let mut s = NodeSpec::new(slot("loading"), Role::Status, TreeText::hexe("Loading"))
            .value(ptext(&tab.tab_title));
        if tab.waiting {
            s = s.state(NodeState::BUSY);
        }
        return panes.child(notice_region(vec![s]));
    };
    if model.panes.is_empty() {
        return panes.child(notice_region(vec![NodeSpec::new(
            slot("empty"),
            Role::Status,
            TreeText::hexe("Nothing to show"),
        )
        .description(TreeText::hexe("the plugin sent an empty view"))]));
    }
    for i in 0..tab.pane_count() {
        let w = windows.get(i).copied().unwrap_or_default();
        let on = show_focus && focus == i;
        let mut region = NodeSpec::new(ordinal(i), Role::Region, pane_label(tab, i))
            .context(ctx(Context::List))
            .state(NodeState::FOCUSABLE);
        if w.hidden {
            region = region.state(NodeState::HIDDEN);
        }
        let (content, row_focused) = pane_content(tab, ids, i, w, on, resolve);
        if on && !row_focused {
            region = region.state(NodeState::FOCUSED);
        }
        region.children = content;
        if let Some(t) = tab.pane(i).and_then(PaneModel::truncated) {
            region = region.child(
                NodeSpec::new(slot("cut"), Role::Status, TreeText::hexe("Truncated"))
                    .value(TreeText::hexe(truncation_words(t))),
            );
        }
        if let Some(PaneModel::Rows(r)) = tab.pane(i) {
            // What the clamp fixed in a `Rows` pane, as HEXE says it.
            if let Some(fixed) = super::render::rejects_text(&r.rejected) {
                region = region.child(
                    NodeSpec::new(slot("fixed"), Role::Status, TreeText::hexe("Rows fixed"))
                        .value(TreeText::hexe(fixed)),
                );
            }
        }
        panes = panes.child(region);
    }
    panes
}

/// Pane `i`'s widget as nodes, and whether a row of it is `FOCUSED`.
fn pane_content(
    tab: &PluginTab,
    ids: &Ids,
    i: usize,
    w: Window,
    on: bool,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> (Vec<NodeSpec>, bool) {
    let plugin = tab.plugin.as_str();
    let ptext = |s: &str| TreeText::plugin(plugin, s);
    let Some(pane) = tab.pane(i) else {
        return (Vec::new(), false);
    };
    if let PaneModel::Unsupported { .. } = pane {
        return (
            vec![NodeSpec::new(
                slot("unsupported"),
                Role::Status,
                TreeText::hexe("Unsupported widget"),
            )
            .description(TreeText::hexe("needs a newer hexe"))],
            false,
        );
    }
    if pane.is_empty() {
        // A `Rows` pane's own empty line is the plugin's text.
        let said = match pane {
            PaneModel::Rows(r) => r.empty.as_ref().filter(|l| !l.is_empty()),
            _ => None,
        };
        return (
            vec![NodeSpec::new(
                slot("empty"),
                Role::Status,
                TreeText::hexe("Nothing to show"),
            )
            .description(match said {
                Some(line) => ptext(&line.text()),
                None => TreeText::hexe("the plugin sent nothing for this pane"),
            })],
            false,
        );
    }
    let sel = tab.selected(i);
    let mut focused = false;
    // A row: selected, focused while its pane has the keys.
    let mut mark = |n: usize, spec: NodeSpec| -> NodeSpec {
        let mut state = NodeState::FOCUSABLE;
        if n == sel {
            state |= NodeState::SELECTED;
            if on {
                state |= NodeState::FOCUSED;
                focused = true;
            }
        }
        spec.state(state)
    };
    let count = |len: usize| Count {
        total: len as u64,
        first_shown: w.first.min(len) as u64,
    };
    let content = match pane {
        PaneModel::List { rows, .. } => {
            let mut list = NodeSpec::new(slot("rows"), Role::List, TreeText::hexe("Rows"))
                .count(count(rows.len()));
            for n in shown_rows(rows.len(), w, Some(sel)) {
                let Some(line) = rows.get(n) else {
                    continue;
                };
                list = list.child(activated(
                    ids.row(i, n),
                    resolve,
                    mark(
                        n,
                        NodeSpec::new(ordinal(n), Role::ListItem, ptext(&line.text())),
                    ),
                ));
            }
            list
        }
        PaneModel::Table { columns, rows, .. } => {
            let mut table = NodeSpec::new(slot("rows"), Role::Table, TreeText::hexe("Rows"))
                .count(count(rows.len()));
            let mut header = NodeSpec::new(
                crate::ui::roles::table::header_key(),
                Role::Row,
                TreeText::hexe("Header row"),
            );
            for (c, col) in columns.iter().enumerate() {
                header = header.child(NodeSpec::new(
                    ordinal(c),
                    Role::ColumnHeader,
                    ptext(&col.header),
                ));
            }
            table = table.child(header);
            for n in shown_rows(rows.len(), w, Some(sel)) {
                let Some(cells) = rows.get(n) else {
                    continue;
                };
                let first = cells.first().map(|c| c.text()).unwrap_or_default();
                let mut row = NodeSpec::new(ordinal(n), Role::Row, ptext(&first));
                for (c, cell) in cells.iter().enumerate() {
                    let head = columns.get(c).map_or("", |col| col.header.as_str());
                    row = row.child(
                        NodeSpec::new(ordinal(c), Role::Cell, ptext(head))
                            .value(ptext(&cell.text())),
                    );
                }
                table = table.child(activated(ids.row(i, n), resolve, mark(n, row)));
            }
            table
        }
        PaneModel::Text { lines, .. } => {
            let first = lines.first().map(|l| l.text()).unwrap_or_default();
            NodeSpec::new(slot("text"), Role::Document, TreeText::hexe("Text"))
                .value(ptext(&first))
                .description(TreeText::hexe(format!(
                    "{} line{}",
                    lines.len(),
                    if lines.len() == 1 { "" } else { "s" }
                )))
                .state(NodeState::READ_ONLY)
                .count(count(lines.len()))
        }
        PaneModel::Rows(r) => {
            let mut rows = if r.is_table() {
                let mut header = NodeSpec::new(
                    crate::ui::roles::table::header_key(),
                    Role::Row,
                    TreeText::hexe("Header row"),
                );
                for (c, col) in r.columns.iter().enumerate() {
                    header = header.child(NodeSpec::new(
                        ordinal(c),
                        Role::ColumnHeader,
                        ptext(&col.header),
                    ));
                }
                NodeSpec::new(slot("rows"), Role::Table, TreeText::hexe("Rows")).child(header)
            } else {
                NodeSpec::new(slot("rows"), Role::List, TreeText::hexe("Rows"))
            }
            .count(count(r.rows.len()));
            for n in shown_rows(r.rows.len(), w, Some(sel)) {
                let Some(row) = r.rows.get(n) else {
                    continue;
                };
                let first = row.cells.first().map(|c| c.text()).unwrap_or_default();
                let role = if r.is_table() {
                    Role::Row
                } else {
                    Role::ListItem
                };
                let mut spec = NodeSpec::new(row_key(tab, i, n), role, ptext(&first));
                if r.is_table() {
                    for (c, cell) in row.cells.iter().enumerate() {
                        let head = r.columns.get(c).map_or("", |col| col.header.as_str());
                        spec = spec.child(
                            NodeSpec::new(ordinal(c), Role::Cell, ptext(head))
                                .value(ptext(&cell.text())),
                        );
                    }
                }
                if let Some(entity) = row.entity_ref() {
                    spec = spec.entity(entity);
                }
                if !row.is_keyed() {
                    // Shown, but the plugin cannot be told about it.
                    rows = rows.child(mark(n, spec).description(TreeText::hexe("no usable key")));
                    continue;
                }
                let id = ids.row_for(tab, i, n);
                for a in tab.row_actions(i, n) {
                    if a.blocked.is_some() {
                        continue;
                    }
                    if let Some(run) = tab.row_action(i, &row.key, &a.id) {
                        spec = spec.action(plugin_action(
                            plugin,
                            &a.id,
                            &a.label,
                            ActionKind::Secondary,
                        ));
                        resolve.push((id, ActionName(Cow::Owned(a.id.clone())), run));
                    }
                }
                rows = rows.child(activated(id, resolve, mark(n, spec)));
            }
            rows
        }
        PaneModel::KeyValue { pairs, .. } => {
            let mut list = NodeSpec::new(
                slot("pairs"),
                Role::DescriptionList,
                TreeText::hexe("Key/value pairs"),
            )
            .count(count(pairs.len()));
            for n in shown_rows(pairs.len(), w, None) {
                let Some((k, v)) = pairs.get(n) else {
                    continue;
                };
                list = list
                    .child(NodeSpec::new(
                        owned(format!("term-{n}")),
                        Role::Term,
                        ptext(k),
                    ))
                    .child(
                        NodeSpec::new(owned(format!("def-{n}")), Role::Definition, ptext(k))
                            .value(ptext(&v.text())),
                    );
            }
            list
        }
        // A kind a newer core adds draws as unsupported.
        _ => NodeSpec::new(
            slot("unsupported"),
            Role::Status,
            TreeText::hexe("Unsupported widget"),
        )
        .description(TreeText::hexe("needs a newer hexe")),
    };
    (vec![content], focused)
}

/// `spec` (row `id`) activated by Enter or a double click: `nav.confirm`
/// leads its actions, resolved to [`Action::Confirm`].
fn activated(
    id: NodeId,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
    mut spec: NodeSpec,
) -> NodeSpec {
    let confirm = Action::Confirm;
    resolve.push((id, ActionName::new(confirm.id()), confirm.clone()));
    spec.actions
        .insert(0, caused_action(&confirm, ActionKind::Primary));
    spec
}

/// The windows the dispatcher's tree shows: each pane's from the last
/// frame (its first row and its body's height).
pub(crate) fn last_windows(tab: &PluginTab) -> Vec<Window> {
    (0..tab.pane_count())
        .map(|i| {
            let st = tab.state.get(i);
            let rows = st.map_or(0, |s| usize::from(s.rows));
            let first = if tab.selectable(i) {
                st.map_or(0, |s| s.top)
            } else {
                st.map_or(0, |s| s.pos.line)
            };
            Window {
                first,
                count: rows,
                hidden: false,
            }
        })
        .collect()
}

/// The place subtree for the dispatcher ([`crate::tools::ToolView::tree`]).
pub(crate) fn lens_tree(tab: &PluginTab) -> crate::dispatch::LensTree {
    let built = build(tab, &last_windows(tab), true);
    crate::dispatch::LensTree {
        spec: built.spec,
        resolve: built.resolve,
    }
}

/// The active plugin tab's tree in the snapshot format (captures, pins).
#[cfg(test)]
pub(crate) fn snapshot_of(state: &crate::app::AppState) -> Option<String> {
    let tab = state.active_plugin_tab()?;
    // As the dispatcher has it: entity rows with HEXE's pivot (ST6.4).
    let view = crate::dispatch::View::ported(lens_tree(tab));
    Some(crate::tree::snapshot(view.tree()))
}
