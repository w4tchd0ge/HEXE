//! ST6.1: the semantic trees of the frozen plugin corpus's views
//! (`docs/arch/plugin-view-kit-v2.md` §6, items 1–5).
//!
//! The same views as the cell pins of [`super::corpus_pins`] (loaded for
//! real, fed the frozen fixture traffic, shown in their tab), pinned as
//! trees in the snapshot form of `semantic-tree.md` §15. Add-only, like the
//! cell pins: a tree pin of a corpus view changes only with a reason the
//! commit names. With each pin the shared checks of every plugin tab's
//! tree: it builds clean, its chain is the pane chain, every node action
//! resolves, the action set is what the view offered before (its actions
//! and the actions menu), every string the plugin sent is
//! `Origin::Plugin`, and nothing a plugin causes is offered to agents.
//!
//! ST6.5 adds the API 1.9 entries (`rows-v2.rhai`, `limits-v2.rhai`): keyed
//! rows, entities and row actions. Their trees are taken as the dispatcher
//! sees them (after the pivot finishing pass), so an entity row shows
//! HEXE's `graph.pivot_open`, the one action on a plugin view an agent may
//! run (O3).

use std::collections::BTreeSet;

use hexe_core::plugin::view::PaneModel;
use hexe_core::tree::{AgentExposure, Origin};

use super::corpus_pins::{header_tally, limits, limits_v2, native_demo, rows_v2};
use super::PluginTab;
use crate::a11y::allow::{self, Refusal};
use crate::action::Action;
use crate::testkit::App;
use crate::tools::tab::TabId;
use crate::tools::ToolView;
use crate::tree::{snapshot, TreeBuilder};

/// The plugin tab `id` of `app`.
fn tab(app: &App, id: TabId) -> &PluginTab {
    match app.state.plugin_tab(id) {
        Some(t) => t,
        None => panic!("no plugin tab {id:?}"),
    }
}

/// True for an action a plugin causes (runs its code or its menu).
pub(super) fn plugin_caused(action: &Action) -> bool {
    matches!(
        action,
        Action::PluginView { .. }
            | Action::PluginRow { .. }
            | Action::Confirm
            | Action::PluginViewActions
            | Action::PluginViewReload
    )
}

/// The tab's tree as the dispatcher reads it, checked like every ported
/// view; its snapshot.
pub(super) fn checked(app: &App, id: TabId) -> String {
    let t = tab(app, id);
    // As the dispatcher has it: the pivot finishing pass included (ST6.4;
    // a view with no entity is the lens tree as built).
    let view = crate::dispatch::View::ported(t.tree());
    let tree = view.tree();
    assert_eq!(tree.problems(), [], "build problems");
    for n in tree.nodes() {
        for a in &n.actions {
            let Some(action) = view.actions().get(n.id, a.name.as_str()) else {
                panic!("{} on {:?} does not resolve", a.name, n.key)
            };
            if plugin_caused(action) {
                assert_eq!(a.agent, AgentExposure::Never, "{} is agent-exposed", a.name);
            }
        }
    }
    assert_eq!(view.chain(), t.focus_chain(), "chain from the focus path");
    // Key parity: every binding on the chain runs what the keymap says.
    let km = &app.state.keymap;
    let chain = view.chain();
    for c in chain
        .iter()
        .copied()
        .chain([crate::keymap::Context::Global])
    {
        for (_, chords) in km.entries_in(c) {
            for chord in chords {
                let Some(want) = km.lookup(&chain, chord) else {
                    continue;
                };
                assert_eq!(&view.key(want.clone()), want, "{chord:?} in {c:?}");
            }
        }
    }
    snapshot(tree)
}

/// Parity (§6 item 2): the place offers every action the view can run
/// now, the actions menu while it has any, and nothing else of the
/// plugin's.
pub(super) fn parity(app: &App, id: TabId) {
    let t = tab(app, id);
    let lens = t.tree();
    let offered: BTreeSet<String> = lens
        .spec
        .actions
        .iter()
        .map(|a| a.name.as_str().to_owned())
        .collect();
    let mut want: BTreeSet<String> = t
        .actions()
        .into_iter()
        .filter(|a| a.blocked.is_none())
        .map(|a| a.id)
        .collect();
    if !t.actions().is_empty() {
        want.insert(Action::PluginViewActions.id().to_owned());
    }
    if t.fault().is_some() {
        want.insert(Action::PluginViewReload.id().to_owned());
    }
    assert_eq!(offered, want, "the place's actions");
}

/// HEXE's own fixed words in a plugin tab's tree (`tree.rs`): a plugin
/// string found in one of these is HEXE's word, not a copy of the
/// plugin's text.
const HEXE_WORDS: &[&str] = &[
    super::tree::OWNER_LABEL,
    super::tree::MORE_LABEL,
    "Lens menu",
    "Open lens menu",
    "Status",
    "Waiting for the plugin",
    "open Extensions to disable it",
    "Actions",
    "Plugin actions",
    "the plugin is not answering",
    "unavailable",
    "Panes",
    "Plugin failed",
    "Reload plugin",
    "Reload this plugin",
    "Open Extensions",
    "Go to Extensions",
    "Loading",
    "Nothing to show",
    "the plugin sent an empty view",
    "the plugin sent nothing for this pane",
    "Unsupported widget",
    "needs a newer hexe",
    "Rows",
    "Header row",
    "Confirm",
    "Text",
    "Key/value pairs",
    "Truncated",
    // ST6.4: a `Rows` pane's fixes and HEXE's pivot.
    "Rows fixed",
    "no usable key",
    "Pivot (next actions)",
];

/// Untrusted marking (§6 item 4): no HEXE text of the tab's tree holds a
/// string the plugin sent (3 bytes or more), and every node text that is
/// such a string whole is the plugin's.
pub(super) fn plugin_text_is_marked(app: &App, id: TabId) {
    let t = tab(app, id);
    let mut sent: BTreeSet<String> = BTreeSet::new();
    let mut add = |s: String| {
        let s = s.trim().to_owned();
        if s.len() >= 3 {
            sent.insert(s);
        }
    };
    add(t.plugin().to_owned());
    add(t.tab_title.clone());
    for p in &t.spec.panes {
        add(p.title.clone());
    }
    for a in t.actions() {
        add(a.label);
        add(a.blocked.unwrap_or_default());
    }
    if let Some(m) = t.model() {
        if let Some(s) = &m.status {
            add(s.text());
        }
        for p in &m.panes {
            add(p.title().unwrap_or_default().to_owned());
            match p {
                PaneModel::List { rows, .. } => rows.iter().for_each(|r| add(r.text())),
                PaneModel::Table { columns, rows, .. } => {
                    columns.iter().for_each(|c| add(c.header.clone()));
                    rows.iter().flatten().for_each(|c| add(c.text()));
                }
                PaneModel::Text { lines, .. } => lines.iter().for_each(|l| add(l.text())),
                PaneModel::KeyValue { pairs, .. } => pairs.iter().for_each(|(k, v)| {
                    add(k.clone());
                    add(v.text());
                }),
                PaneModel::Rows(r) => {
                    r.columns.iter().for_each(|c| add(c.header.clone()));
                    for row in &r.rows {
                        row.cells.iter().for_each(|c| add(c.text()));
                        add(row.key.clone());
                    }
                    add(r.empty.as_ref().map(|l| l.text()).unwrap_or_default());
                }
                _ => {}
            }
        }
    }
    let lens = t.tree();
    let tree = TreeBuilder::new().build(lens.spec);
    for n in tree.nodes() {
        let texts = [Some(&n.label), n.value.as_ref(), n.description.as_ref()];
        for text in texts.into_iter().flatten() {
            match &text.origin {
                Origin::Hexe => {
                    // A plugin string that is part of HEXE's own words
                    // (`Header` in `Header row`) is no copy of it.
                    for s in sent
                        .iter()
                        .filter(|s| !HEXE_WORDS.iter().any(|w| w.contains(s.as_str())))
                    {
                        assert!(
                            !text.text.contains(s.as_str()),
                            "HEXE text {:?} of {:?} holds the plugin's {s:?}",
                            text.text,
                            n.key
                        );
                    }
                }
                Origin::Plugin(p) => assert_eq!(p, t.plugin(), "{:?}", n.key),
                other => panic!("{other:?} text in a plugin tab: {:?}", n.key),
            }
        }
    }
}

/// No agent reach (§6 item 5, O3): every action a plugin causes is
/// `never`, not in the reviewed table, and `ui_act` refuses it. Returns
/// how many were checked.
pub(super) fn no_agent_reach(app: &App) -> usize {
    let Some(view) = app.state.window_view() else {
        panic!("no window view")
    };
    let mut checked = 0;
    for n in view.tree().nodes() {
        for a in &n.actions {
            let Some(action) = view.resolve(n.id, a.name.as_str()) else {
                continue;
            };
            if !plugin_caused(action) || n.depth == 0 {
                continue;
            }
            checked += 1;
            assert_eq!(
                a.agent,
                AgentExposure::Never,
                "{} offered to agents",
                a.name
            );
            assert!(
                !allow::agent_may_run(action),
                "{action:?} is agent-runnable"
            );
            assert!(
                matches!(
                    allow::resolve(&view, n.id, a.name.as_str()),
                    Err(Refusal::NotAllowed(_))
                ),
                "ui_act would run {action:?}"
            );
        }
    }
    checked
}

/// HEXE's own pivot on entity rows (O2, O3): every node with an entity
/// offers `graph.pivot_open`, exposed `read`, which `ui_act` may run (it
/// opens HEXE's menu; the plugin hears nothing). Returns how many.
pub(super) fn pivots_reach_agents(app: &App) -> usize {
    let Some(view) = app.state.window_view() else {
        panic!("no window view")
    };
    let pivot = Action::PivotOpen;
    let mut found = 0;
    for n in view.tree().nodes().iter().filter(|n| n.entity.is_some()) {
        let Some(a) = n.actions.iter().find(|a| a.name.as_str() == pivot.id()) else {
            panic!("{:?} has an entity but no pivot", n.key)
        };
        assert_eq!(a.agent, AgentExposure::Read);
        // Shown: an agent may open it. A pane the frame does not draw
        // offers nothing to anyone.
        match allow::resolve(&view, n.id, pivot.id()) {
            Ok(Action::PivotOpen) => found += 1,
            Err(Refusal::NotShown) => {}
            other => panic!("the pivot of {:?}: {other:?}", n.key),
        }
    }
    found
}

/// Every check, then the pin `tree__plugin__<name>`.
macro_rules! assert_tree {
    ($shown:expr, $name:expr) => {{
        let (app, id) = $shown;
        parity(&app, id);
        plugin_text_is_marked(&app, id);
        no_agent_reach(&app);
        insta::assert_snapshot!(format!("tree__plugin__{}", $name), checked(&app, id));
    }};
}

#[test]
fn header_tally_tree() {
    assert_tree!(header_tally(80, 24), "header-tally");
}

#[test]
fn native_demo_tree() {
    let (app, id) = native_demo(80, 24);
    // The demo's view has actions: they are reachable and none by agents.
    assert!(no_agent_reach(&app) > 0, "the demo's actions are nodes");
    assert_tree!((app, id), "native-demo");
}

#[test]
fn limits_tree() {
    // A model cut to the caps builds within the tree's caps, no problem.
    assert_tree!(limits(80, 24), "limits");
}

/// The tree does not depend on the size beyond the rows each pane shows:
/// at 120x40 the corpus views build clean too.
#[test]
fn corpus_trees_build_clean_at_every_pinned_size() {
    for (app, id) in [header_tally(120, 40), native_demo(120, 40), limits(120, 40)] {
        let _ = checked(&app, id);
        parity(&app, id);
    }
}

// ---- ST6.5: the API 1.9 entries ---------------------------------------------------

#[test]
fn rows_v2_tree() {
    let (app, id) = rows_v2(80, 24);
    // Three host rows with entities, each with HEXE's pivot; the row
    // actions are the plugin's and never reach agents.
    assert!(pivots_reach_agents(&app) >= 3, "the host rows pivot");
    assert!(no_agent_reach(&app) > 0);
    assert_tree!((app, id), "rows-v2");
}

#[test]
fn limits_v2_trees() {
    for view in ["keys", "over"] {
        let (app, id) = limits_v2(80, 24, view);
        let _ = pivots_reach_agents(&app);
        assert_tree!((app, id), format!("limits-v2-{view}"));
    }
}

#[test]
fn v2_trees_build_clean_at_120x40() {
    for (app, id) in [
        rows_v2(120, 40),
        limits_v2(120, 40, "keys"),
        limits_v2(120, 40, "over"),
    ] {
        let _ = checked(&app, id);
        parity(&app, id);
        plugin_text_is_marked(&app, id);
    }
}
