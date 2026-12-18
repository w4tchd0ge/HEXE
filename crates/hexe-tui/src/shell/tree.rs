//! The lens shell's navigation in the semantic tree (ST3 part 2,
//! `docs/arch/semantic-tree.md` §8.1, rule 11; schema in `docs/ux/shell.md`
//! "Tree schema"): whatever the chrome offers is also a node action, so
//! keys, the palette, agents and a shell that draws no such chrome reach
//! it.
//!
//! [`build`] reads the app's state and returns the nodes that sit after
//! the view under the window root, with the [`Action`] each node action
//! runs ([`crate::dispatch::View::with_shell`]):
//!
//! - `StatsBar` (`#stats`): the stats bar's actionable items;
//! - `Region "Rail"` (`#rail`, `HIDDEN` while the rail is not drawn): the
//!   project row, `TabList "Lenses"`, `List "Bench"`, the proxy block and
//!   the Apprentice's state row;
//! - `TabList "Places"` (`#places`): the tools with no lens and the
//!   plugin tabs (`HIDDEN`: the lens and navigation menus list them);
//! - one `Menu` per quick menu (`#go-menu`, `#mode-menu`, `#space-menu`):
//!   the action that opens it and its rows as `MenuItem`s, `EXPANDED`
//!   while it is open;
//! - `Status` (`#status`): the status line's hints.
//!
//! None of it is drawn from the tree yet: the chrome keeps its own hit
//! targets (`HitTarget::Button`), and these nodes are never `FOCUSED`, so
//! the focus path, the keymap chain and the keys are unchanged. Agent
//! exposure (§12): navigation (going to a lens or place, opening a menu or
//! overlay) is `Read`; everything else is `Never`.

use std::collections::HashSet;

use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, NodeAction, NodeId, NodeKey, NodeSpec, NodeState, Role,
    TreeText,
};

use crate::action::{Action, InterceptCmd, SettingsCmd};
use crate::app::{AppState, Overlay};
use crate::dispatch::{root_key, ShellNodes};
use crate::shell::lens::Lens;
use crate::shell::quick_menu::{QuickKind, ShellCmd};
use crate::tools::descriptor::{self, GoList};

/// Whether an agent may run `action` from a shell node (§12): `Read` for
/// navigation (a lens, a place, a menu or an overlay opened), `Never` for
/// the rest; nothing that sends traffic, toggles intercept or changes
/// scope is exposed.
pub fn exposure(action: &Action) -> AgentExposure {
    let read = matches!(
        action,
        Action::GoLens(_)
            | Action::SelectTab(_)
            | Action::SwitchToRecast
            | Action::LensMenu
            | Action::ViewMenu
            | Action::Help
            | Action::CommandPalette
            | Action::Intercept(InterceptCmd::ShowIntercept)
            | Action::Apprentice(
                crate::apprentice::ApprenticeCmd::Toggle
                    | crate::apprentice::ApprenticeCmd::Tier3Show
            )
            | Action::Settings(SettingsCmd::Show)
            | Action::Shell(
                ShellCmd::GoMenu
                    | ShellCmd::ModeMenu
                    | ShellCmd::SpaceMenu
                    | ShellCmd::Extensions
                    | ShellCmd::Bench(_)
                    | ShellCmd::BenchShow
                    | ShellCmd::FindingsMenu
            )
    );
    // A lens's or a place's own `Go to …` (Findings, the Apprentice and
    // the tabs have theirs).
    let go = Lens::ALL.into_iter().any(|l| l.go_action() == *action)
        || descriptor::go_rows(GoList::Place)
            .into_iter()
            .any(|(_, e)| e.action == *action)
        || descriptor::go_rows(GoList::Pages)
            .into_iter()
            .any(|(_, e)| e.action == *action);
    if read || go {
        AgentExposure::Read
    } else {
        AgentExposure::Never
    }
}

/// Collects the shell's nodes and their resolve table.
struct Builder {
    root: NodeId,
    out: ShellNodes,
}

impl Builder {
    /// The node action for `action` (its keymap id and title, built-in),
    /// recorded in the resolve table for the node at `id`.
    fn offer(&mut self, id: NodeId, action: &Action, kind: ActionKind) -> NodeAction {
        let name = ActionName::new(action.id());
        self.out.resolve.push((id, name.clone(), action.clone()));
        NodeAction {
            name,
            label: TreeText::hexe(action.title()),
            kind,
            agent: exposure(action),
        }
    }
}

/// A key per item, unique among its siblings: `preferred` the first time
/// it is free and valid, else the item's ordinal.
fn unique(preferred: NodeKey, ordinal: usize, taken: &mut HashSet<NodeKey>) -> NodeKey {
    let key = if preferred.check().is_ok() && !taken.contains(&preferred) {
        preferred
    } else {
        NodeKey::Ordinal(u32::try_from(ordinal).unwrap_or(u32::MAX))
    };
    taken.insert(key.clone());
    key
}

/// The shell's navigation nodes in `state` (see the module docs), keyed
/// as children of the window root.
pub fn build(state: &AppState) -> ShellNodes {
    let mut b = Builder {
        root: NodeId::root(&root_key()),
        out: ShellNodes::default(),
    };
    let stats = stats(state, &mut b);
    let rail = rail(state, &mut b);
    let places = places(state, &mut b);
    b.out.nodes.extend([stats, rail, places]);
    for kind in [QuickKind::Go, QuickKind::Mode, QuickKind::Space] {
        let menu = menu(state, kind, &mut b);
        b.out.nodes.push(menu);
    }
    let status = status(state, &mut b);
    b.out.nodes.push(status);
    b.out
}

/// `StatsBar "Stats bar"`: intercept, held and findings (the parts a
/// click runs).
fn stats(state: &AppState, b: &mut Builder) -> NodeSpec {
    let key = NodeKey::slot("stats");
    let at = b.root.child(&key);
    let bar = state.stats_bar_model();
    let mut node = NodeSpec::new(key, Role::StatsBar, TreeText::hexe("Stats bar"));
    let s = &bar.shown;
    let findings = if s.unseen > 0 {
        format!("{} · {} new", s.findings, s.unseen)
    } else {
        s.findings.to_string()
    };
    let items = [
        (
            "intercept",
            "Intercept",
            if bar.intercept { "on" } else { "off" }.to_owned(),
            Action::ToggleIntercept,
            ActionKind::Primary,
        ),
        (
            "held",
            "Held",
            bar.held.to_string(),
            Action::Intercept(InterceptCmd::ShowIntercept),
            ActionKind::Navigation,
        ),
        (
            "findings",
            "Findings",
            findings,
            Action::Shell(ShellCmd::FindingsMenu),
            ActionKind::Navigation,
        ),
    ];
    for (slot, label, value, action, kind) in items {
        let key = NodeKey::slot(slot);
        let offered = b.offer(at.child(&key), &action, kind);
        node = node.child(
            NodeSpec::new(key, Role::Button, TreeText::hexe(label))
                .value(TreeText::hexe(value))
                .action(offered),
        );
    }
    node
}

/// `Region "Rail"` (`HIDDEN` while the rail is not drawn): the project
/// row, `TabList "Lenses"` (the shown lens `SELECTED`), `List "Bench"`,
/// the proxy block and the Apprentice's state row.
fn rail(state: &AppState, b: &mut Builder) -> NodeSpec {
    let key = NodeKey::slot("rail");
    let at = b.root.child(&key);
    let model = state.rail_model();
    let mut node = NodeSpec::new(key, Role::Region, TreeText::hexe("Rail"));
    if !state.rail_shown() {
        node = node.state(NodeState::HIDDEN);
    }
    let button = |b: &mut Builder, slot: &'static str, label: &str, action: Action| {
        let key = NodeKey::slot(slot);
        let offered = b.offer(at.child(&key), &action, ActionKind::Primary);
        NodeSpec::new(key, Role::Button, TreeText::hexe(label)).action(offered)
    };
    node = node.child(button(b, "project", "Project", Action::ProjectOpen));

    let key = NodeKey::slot("lenses");
    let lenses_at = at.child(&key);
    let mut lenses = NodeSpec::new(key, Role::TabList, TreeText::hexe("Lenses"));
    let shown = state.lens_shown();
    for lens in Lens::ALL {
        let key = NodeKey::slot(lens.def().id);
        let offered = b.offer(
            lenses_at.child(&key),
            &lens.go_action(),
            ActionKind::Primary,
        );
        let mut tab = NodeSpec::new(key, Role::Tab, TreeText::hexe(lens.title())).action(offered);
        if let Some(n) = state.lens_count(lens) {
            tab = tab.value(TreeText::hexe(n.to_string()));
        }
        if shown == Some(lens) && model.active_bench.is_none() {
            tab = tab.state(NodeState::SELECTED);
        }
        lenses = lenses.child(tab);
    }
    node = node.child(lenses);

    let key = NodeKey::slot("bench");
    let bench_at = at.child(&key);
    let mut bench = NodeSpec::new(key, Role::List, TreeText::hexe("Bench"));
    for (i, (tool, count)) in model.bench.iter().enumerate() {
        let key = NodeKey::slot(tool.config_id());
        let offered = b.offer(
            bench_at.child(&key),
            &Action::Shell(ShellCmd::Bench(i)),
            ActionKind::Primary,
        );
        let mut item = NodeSpec::new(key, Role::ListItem, TreeText::hexe(tool.title()))
            .value(TreeText::hexe(count.to_string()))
            .action(offered);
        if model.active_bench == Some(i) {
            item = item.state(NodeState::SELECTED);
        }
        bench = bench.child(item);
    }
    node = node.child(bench);

    let proxy = button(
        b,
        "proxy",
        "Proxy",
        Action::Intercept(InterceptCmd::ShowIntercept),
    )
    .value(TreeText::hexe(model.listener.clone()));
    node = node.child(proxy);
    if let Some(app) = &model.apprentice {
        // The state row opens what it names: the run panel while a run
        // is active, else the window.
        let open = if app.run.is_some() {
            crate::apprentice::ApprenticeCmd::Tier3Show
        } else {
            crate::apprentice::ApprenticeCmd::Toggle
        };
        node = node.child(button(
            b,
            "apprentice",
            "Apprentice",
            Action::Apprentice(open),
        ));
    }
    node
}

/// `TabList "Places"`: the tools with no lens (`Go to …`), then the plugin
/// tabs (their titles are the plugin's text), the active one `SELECTED`.
fn places(state: &AppState, b: &mut Builder) -> NodeSpec {
    let key = NodeKey::slot("places");
    let at = b.root.child(&key);
    let mut node =
        NodeSpec::new(key, Role::TabList, TreeText::hexe("Places")).state(NodeState::HIDDEN);
    let active = state.active_builtin();
    for (tool, entry) in descriptor::go_rows(GoList::Place) {
        let key = NodeKey::slot(tool.config_id());
        let offered = b.offer(at.child(&key), &entry.action, ActionKind::Primary);
        let mut tab = NodeSpec::new(
            key,
            Role::Tab,
            TreeText::hexe(descriptor::text(&entry.label)),
        )
        .action(offered);
        if active == Some(tool) {
            tab = tab.state(NodeState::SELECTED);
        }
        node = node.child(tab);
    }
    let mut taken = HashSet::new();
    for (i, place) in state.plugin_places().into_iter().enumerate() {
        let key = unique(
            NodeKey::plugin(place.plugin.clone(), place.view.clone()),
            i,
            &mut taken,
        );
        let offered = b.offer(
            at.child(&key),
            &Action::SelectTab(place.id),
            ActionKind::Primary,
        );
        let mut tab = NodeSpec::new(key, Role::Tab, TreeText::plugin(place.plugin, place.title))
            .action(offered);
        if state.active == place.id {
            tab = tab.state(NodeState::SELECTED);
        }
        node = node.child(tab);
    }
    node
}

/// The plugin whose text a menu row's name is (a plugin tab, command or
/// view action), if any.
fn plugin_of(state: &AppState, action: &Action) -> Option<String> {
    match action {
        Action::PluginCommand { plugin, .. } => Some(plugin.clone()),
        Action::SelectTab(id) | Action::PluginView { tab: id, .. } => {
            state.plugin_tab(*id).map(|t| t.plugin().to_owned())
        }
        _ => None,
    }
}

/// The key of a menu row running `action`: the plugin's own key for a
/// plugin's row, else the action id.
fn row_key(state: &AppState, action: &Action) -> NodeKey {
    match action {
        Action::PluginCommand { plugin, command } => {
            NodeKey::plugin(plugin.clone(), command.clone())
        }
        Action::PluginView { action: id, .. } => match plugin_of(state, action) {
            Some(plugin) => NodeKey::plugin(plugin, id.clone()),
            None => NodeKey::Slot(action.id().into()),
        },
        _ => NodeKey::Slot(action.id().into()),
    }
}

/// `Menu "<title>"` for a quick menu: the action that opens it, and its
/// rows as `MenuItem`s (a disabled row `DISABLED`), `EXPANDED` while it is
/// open, else `COLLAPSED`.
fn menu(state: &AppState, kind: QuickKind, b: &mut Builder) -> NodeSpec {
    let (slot, open) = match kind {
        QuickKind::Go => ("go-menu", ShellCmd::GoMenu),
        QuickKind::Mode => ("mode-menu", ShellCmd::ModeMenu),
        QuickKind::Space => ("space-menu", ShellCmd::SpaceMenu),
    };
    let key = NodeKey::slot(slot);
    let at = b.root.child(&key);
    let offered = b.offer(at, &Action::Shell(open), ActionKind::Navigation);
    let shown = matches!(&state.overlay, Some(Overlay::Quick(q)) if q.kind == kind);
    let mut node = NodeSpec::new(key, Role::Menu, TreeText::hexe(kind.title()))
        .state(if shown {
            NodeState::EXPANDED
        } else {
            NodeState::COLLAPSED
        })
        .action(offered);
    let mut taken = HashSet::new();
    for (i, row) in state.quick_rows(kind).rows.into_iter().enumerate() {
        let key = unique(row_key(state, &row.action), i, &mut taken);
        let offered = b.offer(at.child(&key), &row.action, ActionKind::Primary);
        let enabled = row.enabled();
        let label = match plugin_of(state, &row.action) {
            Some(plugin) => TreeText::plugin(plugin, row.name),
            None => TreeText::hexe(row.name),
        };
        let mut item = NodeSpec::new(key, Role::MenuItem, label).action(offered);
        if !enabled {
            item = item.state(NodeState::DISABLED);
        }
        node = node.child(item);
    }
    node
}

/// `Status "Status line"`: each hint the status line can show now, as a
/// button running its action (the line drops some for room).
fn status(state: &AppState, b: &mut Builder) -> NodeSpec {
    let key = NodeKey::slot("status");
    let at = b.root.child(&key);
    let mut node = NodeSpec::new(key, Role::Status, TreeText::hexe("Status line"));
    let mut taken = HashSet::new();
    for (i, hint) in crate::ui::status_bar::hints(state).into_iter().enumerate() {
        let key = unique(NodeKey::Slot(hint.action.id().into()), i, &mut taken);
        let kind = if hint.primary {
            ActionKind::Primary
        } else {
            ActionKind::Secondary
        };
        let offered = b.offer(at.child(&key), &hint.action, kind);
        let label = if hint.verb.is_empty() {
            hint.action.title()
        } else {
            hint.verb
        };
        node = node.child(NodeSpec::new(key, Role::Button, TreeText::hexe(label)).action(offered));
    }
    node
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
