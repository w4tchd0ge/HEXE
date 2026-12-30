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
//! - `Bar(top) "Stats bar"` (`#stats`) and `Bar(left) "Rail"` (`#rail`,
//!   `HIDDEN` while the rail is not drawn), each with three `BarSlot`s
//!   holding their entries where `[ui.bars]` puts them (F13, §8.2; the
//!   slots are transparent for ids: `#stats/findings` in any slot). The
//!   top bar: intercept, held, the M&R and extension chips, traffic,
//!   memory, findings, project, clock; the rail: the project row,
//!   `TabList "Lenses"`, `List "Bench"` and the Apprentice's state row
//!   (F3: no proxy block), or on a view's page (F9) that view's entries;
//! - `Button "<view>"` (`#view-title`): the shown view's name, which opens
//!   the navigation menu;
//! - `Button "Collapse the left panel"` (`#panel-button`) and `Splitter
//!   "Left panel's edge"` (`#panel-edge`): the panel's width and whether it
//!   shows;
//! - `TabList "Places"` (`#places`): the tools with no lens and the
//!   plugin tabs (`HIDDEN`: the lens and navigation menus list them);
//! - one `Menu` per quick menu (`#go-menu`, `#mode-menu`, `#space-menu`):
//!   the action that opens it and its rows as `MenuItem`s, `EXPANDED`
//!   while it is open;
//! - `Region "Waiting"` (`#waiting`) while the waiting line shows, and
//!   `Region "Messages"` (`#messages-panel`) while the panel is open;
//! - `Status` (`#status`): the status line's hints;
//! - `Status "Jump"` (`#jump`) while jump mode is on: its labels and where
//!   each goes;
//! - while the one-line prompt above the status line is open, `Dialog
//!   "<title>"` (`#prompt`) with its field: the save path is a
//!   `Field(Path)` carrying the role's completion (rule 12), the others a
//!   `TextInput`.
//!
//! None of it is drawn from the tree yet: the chrome keeps its own hit
//! targets (`HitTarget::Button`), and these nodes are never `FOCUSED`, so
//! the focus path, the keymap chain and the keys are unchanged; the one
//! exception is a view's page on the rail ([`side_nodes`]), whose entries
//! may be focused like the view's own nodes. Agent
//! exposure (§12): navigation (going to a lens or place, opening a menu or
//! overlay) and, for the lenses drawn from the tree, changing how a view
//! shows what it holds (a table's sort, a message's raw / hex / brief /
//! decoded switch, the peek; ST5) are `Read`; everything else is `Never`.

use std::collections::HashSet;

use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, BarEdge, ContextName, NodeAction, NodeId, NodeKey,
    NodeSpec, NodeState, Role, SlotPos, TreeText,
};

use crate::action::{Action, InterceptCmd, SettingsCmd};
use crate::app::{AppState, Overlay};
use crate::dispatch::{root_key, ShellNodes};
use crate::shell::bars::{self, EntryDef};
use crate::shell::lens::Lens;
use crate::shell::quick_menu::{PromptKind, QuickKind, ShellCmd};
use crate::shell::waiting::{self, WaitingCmd};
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
            | Action::Intercept(InterceptCmd::WsSortBy(_))
            | Action::Apprentice(
                crate::apprentice::ApprenticeCmd::Toggle
                    | crate::apprentice::ApprenticeCmd::Tier3Show
            )
            | Action::Settings(SettingsCmd::Show)
            // Opening the panel or a place (never closing, copying, or the
            // log).
            | Action::Messages(crate::messages::MessagesCmd::Show)
            | Action::Waiting(
                WaitingCmd::Show
                    | WaitingCmd::Back
                    | WaitingCmd::Findings
                    | WaitingCmd::Signals
                    | WaitingCmd::Jobs
            )
            // ST5: how a view shows what it holds, nothing else changes.
            | Action::History(crate::tools::proxy::actions::HistoryAction::SortBy(_))
            // §19 (Traffic's page): which rows the list shows, as a search
            // does; nothing is sent, stored or put in scope.
            | Action::History(
                crate::tools::proxy::actions::HistoryAction::Filter(_)
                    | crate::tools::proxy::actions::HistoryAction::Host(_)
                    | crate::tools::proxy::actions::HistoryAction::AllHosts
                    | crate::tools::proxy::actions::HistoryAction::HostMenu
                    | crate::tools::proxy::actions::HistoryAction::Page
                    | crate::tools::proxy::actions::HistoryAction::Places
                    | crate::tools::proxy::actions::HistoryAction::PageScroll(_)
                    | crate::tools::proxy::actions::HistoryAction::Derived
            )
            | Action::Logger(crate::tools::logger::actions::LoggerCmd::Source(_))
            // roles-tables: a sort only reorders what the view shows; the
            // header nodes carry the same exposure.
            | Action::Jobs(crate::action::JobsCmd::SortBy(_))
            | Action::Oast(crate::action::OastCmd::SortBy(_))
            | Action::Canary(crate::action::CanaryCmd::SortBy(_))
            | Action::Target(crate::action::TargetCmd::UrlsSortBy(_))
            | Action::Intercept(InterceptCmd::PaneView { .. })
            | Action::View(
                crate::action::ViewCmd::Raw
                    | crate::action::ViewCmd::Hex
                    | crate::action::ViewCmd::Brief
                    | crate::action::ViewCmd::Pretty
                    | crate::action::ViewCmd::Peek
            )
            | Action::ResponseDecoded(_)
            // ST5 lane C: a Transmuter panel shown as text, hex or JWT.
            | Action::Transmuter(crate::tools::transmuter::actions::TransmuterCmd::On {
                cmd: crate::tools::transmuter::actions::PanelCmd::View(_),
                ..
            })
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
    b.out.nodes.push(stats);
    if let Some(line) = state.waiting_line() {
        let at = b.root.child(&NodeKey::slot("waiting"));
        let region = waiting::region(&line, |key, action| {
            let kind = match action {
                Action::Waiting(cmd) => waiting::action_kind(*cmd),
                _ => ActionKind::Secondary,
            };
            b.offer(at.child(&NodeKey::slot(key)), action, kind)
        });
        b.out.nodes.push(region);
    }
    let title = view_title(state, &mut b);
    b.out.nodes.push(title);
    let rail = rail(state, &mut b, false);
    let places = places(state, &mut b);
    let edge = panel_edge(state, &mut b);
    b.out.nodes.push(rail);
    b.out.nodes.extend(edge);
    b.out.nodes.push(places);
    for kind in [QuickKind::Go, QuickKind::Mode, QuickKind::Space] {
        let menu = menu(state, kind, &mut b);
        b.out.nodes.push(menu);
    }
    let status = status(state, &mut b);
    b.out.nodes.push(status);
    b.out
        .nodes
        .extend(state.jump.as_ref().and_then(crate::jump::node));
    if let Some(Overlay::GoToId(p)) = &state.overlay {
        let prompt = prompt(p, &mut b);
        b.out.nodes.push(prompt);
    }
    if let Some(Overlay::Messages(p)) = &state.overlay {
        let at = b.root.child(&NodeKey::slot("messages-panel"));
        let region = crate::messages::region(&state.messages, p, |key, action, kind| {
            b.offer(at.child(&NodeKey::slot(key)), action, kind)
        });
        b.out.nodes.push(region);
    }
    b.out
}

/// `Dialog "<title>"` for the open one-line prompt, holding its field by
/// the prompt's role ([`crate::shell::quick_menu::PromptKind::role`]):
/// the save path a `Field(Path)` with the role's completion.
fn prompt(p: &crate::shell::quick_menu::GoToPrompt, b: &mut Builder) -> NodeSpec {
    let key = NodeKey::slot("prompt");
    let at = b.root.child(&key);
    let field_key = NodeKey::slot("field");
    let role = p.kind.role();
    let path = crate::ui::roles::field::is_path(&role);
    let mut field = NodeSpec::new(
        field_key.clone(),
        role,
        TreeText::hexe(match p.kind {
            PromptKind::GoToId => "Request id",
            PromptKind::Pipe => "Command",
            PromptKind::VarName => "Name",
            PromptKind::SaveFile => "Path",
        }),
    );
    if !p.input.text().is_empty() {
        // The user's text (a path may name target-controlled parts).
        field = field.value(TreeText::target(p.input.text().to_owned()));
    }
    if let Some(e) = &p.error {
        field = field.description(TreeText::target(e.clone()));
    }
    if path {
        field =
            crate::ui::roles::field::with_complete(field, at.child(&field_key), &mut b.out.resolve);
    }
    NodeSpec::new(key, Role::Dialog, TreeText::hexe(p.kind.title())).child(field)
}

/// `Button "<view>"` (`#view-title`): the shown view's whole name, however
/// it is cut on screen, and the navigation menu it opens. It is one node
/// whether it stands on the left panel or, without one, on the view's line.
fn view_title(state: &AppState, b: &mut Builder) -> NodeSpec {
    let (name, plugin) = state.view_title();
    let label = match plugin {
        Some(p) => TreeText::plugin(p, name),
        None => TreeText::hexe(name),
    };
    let open = Action::Shell(ShellCmd::GoMenu);
    let offered = b.offer(super::rail::title_id(), &open, ActionKind::Primary);
    NodeSpec::new(NodeKey::slot("view-title"), Role::Button, label)
        .description(TreeText::hexe("The shown view"))
        .action(offered)
}

/// The left panel's edge: `Button` (`#panel-button`), named by what it does
/// next, and `Splitter` (`#panel-edge`) with the panel's width. `HIDDEN`
/// where no panel can stand; the splitter also while it is collapsed.
fn panel_edge(state: &AppState, b: &mut Builder) -> [NodeSpec; 2] {
    let screen = state.screen.map_or(0, |r| r.width);
    let mut button = NodeSpec::new(
        NodeKey::slot("panel-button"),
        Role::Button,
        TreeText::hexe(if state.rail.hidden {
            "Restore the left panel"
        } else {
            "Collapse the left panel"
        }),
    )
    .action(b.offer(
        super::panel_edge::button_id(),
        &super::panel_edge::tap(),
        ActionKind::Primary,
    ));
    let key = NodeKey::slot("panel-edge");
    let at = b.root.child(&key);
    let mut edge = NodeSpec::new(key, Role::Splitter, TreeText::hexe("Left panel's edge"));
    for cmd in [
        ShellCmd::RailWider,
        ShellCmd::RailNarrower,
        ShellCmd::RailWidthReset,
    ] {
        edge = edge.action(b.offer(at, &Action::Shell(cmd), ActionKind::Secondary));
    }
    if state.panel_cols(screen) == 0 {
        button = button.state(NodeState::HIDDEN);
    }
    if state.rail_shown_at(screen) {
        let cells = state.rail_cols(screen).saturating_sub(1);
        edge = edge.value(TreeText::hexe(format!("{cells} columns")));
    } else {
        edge = edge.state(NodeState::HIDDEN);
    }
    [button, edge]
}

/// The label of slot `pos` of `edge`'s bar: `Left`, `Middle`, `Bottom`.
fn slot_label(edge: BarEdge, pos: SlotPos) -> &'static str {
    match pos.name(edge) {
        "left" => "Left",
        "right" => "Right",
        "top" => "Top",
        "bottom" => "Bottom",
        _ => "Middle",
    }
}

/// `Bar(edge)` keyed `bars::bar_key(edge)`: its three `BarSlot`s, each
/// holding the entries `[ui.bars]` puts there in packed order (a hidden
/// entry `HIDDEN` in its slot). The slots are transparent for ids, so an
/// entry's id is the bar's and its own key wherever it sits (§8.2).
fn bar_node(
    state: &AppState,
    edge: BarEdge,
    label: &str,
    entries: Vec<(EntryDef, NodeSpec)>,
) -> NodeSpec {
    let layout = &state.bars;
    let (slots, hidden) = layout.arrange(entries);
    let mut node = NodeSpec::new(
        NodeKey::slot(bars::bar_key(edge)),
        Role::Bar(edge),
        TreeText::hexe(label),
    );
    let mut hidden: Vec<(EntryDef, NodeSpec)> = hidden;
    for (pos, items) in SlotPos::ALL.into_iter().zip(slots) {
        let mut slot = NodeSpec::new(
            NodeKey::slot(pos.name(edge)),
            Role::BarSlot(pos),
            TreeText::hexe(slot_label(edge, pos)),
        );
        for (_, spec) in items {
            slot = slot.child(spec);
        }
        let (here, rest): (Vec<_>, Vec<_>) = hidden
            .into_iter()
            .partition(|(d, _)| layout.place(d).slot == pos);
        hidden = rest;
        for (_, spec) in here {
            slot = slot.child(spec.state(NodeState::HIDDEN));
        }
        node = node.child(slot);
    }
    node
}

/// `Bar(top) "Stats bar"` (`#stats`): every entry of the top bar, the
/// ones a click runs as `Button`s (intercept, held, findings, the M&R and
/// extension chips while shown), the readings as `Label`s with their value.
fn stats(state: &AppState, b: &mut Builder) -> NodeSpec {
    let edge = BarEdge::Top;
    let bar = state.stats_bar_model();
    let s = &bar.shown;
    let findings = if s.unseen > 0 {
        format!("{} · {} new", s.findings, s.unseen)
    } else {
        s.findings.to_string()
    };
    // (entry id, label, value, what a press runs)
    type Item<'s> = (&'static str, &'s str, String, Option<(Action, ActionKind)>);
    let mut items: Vec<Item<'_>> = vec![
        (
            "intercept",
            "Intercept",
            if bar.intercept { "on" } else { "off" }.to_owned(),
            Some((Action::ToggleIntercept, ActionKind::Primary)),
        ),
        (
            "held",
            "Held",
            bar.held.to_string(),
            Some((
                Action::Intercept(InterceptCmd::ShowIntercept),
                ActionKind::Navigation,
            )),
        ),
    ];
    if s.rules > 0 {
        items.push((
            "rules",
            "Match and replace",
            s.rules.to_string(),
            Some((
                Action::Rules(crate::action::RulesCmd::Open),
                ActionKind::Navigation,
            )),
        ));
    }
    if let Some(failed) = s.upstream {
        items.push((
            "upstream",
            "Upstream proxy",
            if failed { "failed" } else { "on" }.to_owned(),
            Some((
                crate::shell::stats_bar::open_upstream(),
                ActionKind::Navigation,
            )),
        ));
    }
    // BX-E: the `ext n` chip (user extensions loaded in HEXE's browser).
    if s.ext > 0 {
        items.push((
            "ext",
            "Browser extensions",
            s.ext.to_string(),
            Some((
                Action::BrowserExt(crate::action::BrowserExtCmd::Open),
                ActionKind::Navigation,
            )),
        ));
    }
    items.push((
        "traffic",
        "Traffic",
        format!("{}.{} Mb/s", s.tenths / 10, s.tenths % 10),
        None,
    ));
    if let Some(mb) = s.ram_mb {
        items.push(("ram", "Memory", format!("{mb} MB"), None));
    }
    items.push((
        "findings",
        "Findings",
        findings,
        Some((
            Action::Shell(ShellCmd::FindingsMenu),
            ActionKind::Navigation,
        )),
    ));
    if let Some(name) = &bar.project {
        items.push(("project", "Project", name.clone(), None));
    }
    if let Some(c) = &s.clock {
        items.push(("clock", "Clock", c.clone(), None));
    }
    let entries = items
        .into_iter()
        .filter_map(|(id, label, value, action)| {
            let def = bars::entry(edge, id)?;
            let key = bars::entry_key(id);
            let mut spec = match action {
                Some((action, kind)) => {
                    let offered = b.offer(bars::entry_id(edge, id), &action, kind);
                    NodeSpec::new(key, Role::Button, TreeText::hexe(label)).action(offered)
                }
                None => NodeSpec::new(key, Role::Label, TreeText::hexe(label)),
            };
            spec = spec.value(TreeText::hexe(value));
            Some((def, spec))
        })
        .collect();
    bar_node(state, edge, "Stats bar", entries)
}

/// `Bar(left) "Rail"` (`#rail`, `HIDDEN` while the rail is not drawn):
/// on the places page the project row, `TabList "Lenses"` (the shown lens
/// `SELECTED`), `List "Bench"` and the Apprentice's state row; on a view's
/// page (F9) that view's entries and the places entries placed at the
/// bottom. With `page_only`, only a view's page entries (the dispatcher's
/// tree for keys: they may be focused).
fn rail(state: &AppState, b: &mut Builder, page_only: bool) -> NodeSpec {
    let edge = BarEdge::Left;
    let page = state.side_page();
    let mut entries: Vec<(EntryDef, NodeSpec)> = Vec::new();
    if !page_only {
        for (def, spec) in places_entries(state, b) {
            // A view's page keeps the places entries placed at the bottom.
            if page.is_none() || state.bars.place(&def).slot == SlotPos::End {
                entries.push((def, spec));
            }
        }
    }
    if let (Some(page), Some(tool)) = (&page, state.active_tool()) {
        let mut seen = HashSet::new();
        for def in &page.entries {
            // A page entry never takes a slot's key or a sibling's.
            if def.edge != edge
                || SlotPos::parse(edge, def.id).is_some()
                || bars::entry(edge, def.id).is_some()
                || !seen.insert(def.id)
            {
                continue;
            }
            let at = bars::entry_id(edge, def.id);
            if let Some(spec) = tool.side_entry(def.id, at, &mut b.out.resolve) {
                let spec = NodeSpec {
                    key: bars::entry_key(def.id),
                    ..spec
                };
                entries.push((*def, spec));
            }
        }
    }
    let mut node = bar_node(state, edge, "Rail", entries);
    // The page is a part of its view: the view's own keys work in it, in
    // front of the global ones (PT042-A: `Alt+.` on Recast's tab list ran
    // the global Next tool, because only the list's context was there).
    if let Some(c) = page.and(state.active_tool()).and_then(|t| t.tool_context()) {
        node = node.context(ContextName::new(c.name()));
    }
    if !state.rail_shown() {
        node = node.state(NodeState::HIDDEN);
    }
    node
}

/// The places page's entries: project, lenses, bench, apprentice.
fn places_entries(state: &AppState, b: &mut Builder) -> Vec<(EntryDef, NodeSpec)> {
    let edge = BarEdge::Left;
    let model = state.rail_model();
    let mut out = Vec::new();
    let mut push = |id: &'static str, spec: NodeSpec| {
        if let Some(def) = bars::entry(edge, id) {
            out.push((def, spec));
        }
    };
    let button = |b: &mut Builder, id: &'static str, label: &str, action: Action| {
        let offered = b.offer(bars::entry_id(edge, id), &action, ActionKind::Primary);
        NodeSpec::new(bars::entry_key(id), Role::Button, TreeText::hexe(label)).action(offered)
    };
    push(
        "project",
        button(b, "project", "Project", Action::ProjectOpen),
    );

    let lenses_at = bars::entry_id(edge, "lenses");
    let mut lenses = NodeSpec::new(
        bars::entry_key("lenses"),
        Role::TabList,
        TreeText::hexe("Lenses"),
    );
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
    push("lenses", lenses);

    let bench_at = bars::entry_id(edge, "bench");
    let mut bench = NodeSpec::new(
        bars::entry_key("bench"),
        Role::List,
        TreeText::hexe("Bench"),
    );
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
    push("bench", bench);

    // F3: no proxy block; Held is the top bar's (`#stats/held`).
    if let Some(app) = &model.apprentice {
        // The state row opens what it names: the run panel while a run
        // is active, else the window.
        let open = if app.run.is_some() {
            crate::apprentice::ApprenticeCmd::Tier3Show
        } else {
            crate::apprentice::ApprenticeCmd::Toggle
        };
        push(
            "apprentice",
            button(b, "apprentice", "Apprentice", Action::Apprentice(open)),
        );
    }
    out
}

/// The dispatcher's extra nodes for keys (§8.2): the rail holding only
/// the shown view's page entries, which may be focused, or nothing when
/// the view has no page.
pub fn side_nodes(state: &AppState) -> Option<ShellNodes> {
    state.side_page()?;
    let mut b = Builder {
        root: NodeId::root(&root_key()),
        out: ShellNodes::default(),
    };
    let rail = rail(state, &mut b, true);
    b.out.nodes.push(rail);
    Some(b.out)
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
        Action::SelectTab(id)
        | Action::PluginView { tab: id, .. }
        | Action::PluginRow { tab: id, .. } => state.plugin_tab(*id).map(|t| t.plugin().to_owned()),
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
        // A row's action: one row's menu lists each once (`.` is never in
        // a view action id, so it cannot meet a view action's key).
        Action::PluginRow { action: id, .. } => match plugin_of(state, action) {
            Some(plugin) => NodeKey::plugin(plugin, format!("row.{id}")),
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
    // The session's errors and warnings, until they are read.
    if let Some((n, _)) = state.messages.unread() {
        let show = Action::Messages(crate::messages::MessagesCmd::Show);
        let key = unique(NodeKey::slot("messages"), 0, &mut taken);
        let offered = b.offer(at.child(&key), &show, ActionKind::Navigation);
        node = node.child(
            NodeSpec::new(key, Role::Button, TreeText::hexe("Messages"))
                .value(TreeText::hexe(n.to_string()))
                .action(offered),
        );
    }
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
