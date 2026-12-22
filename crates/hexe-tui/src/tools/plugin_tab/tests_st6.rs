//! ST6.1: the plugin tab on the semantic tree (`tree.rs`, schema in
//! `docs/ux/plugin-views.md` "Tree schema: a plugin tab"): a tree
//! snapshot per state, the chain from the focus path in every state and
//! pane, parity of the place's actions, plugin text marked, no agent
//! reach, and every press the tab draws placed as its node.

use hexe_core::plugin::view::{PaneDecl, PaneKind};

use super::super::corpus_tree_pins::{checked, no_agent_reach, parity, plugin_text_is_marked};
use super::*;

/// Every check, then the pin `tree__plugin__<state>`.
fn pin(app: &App, id: TabId, state: &str) {
    parity(app, id);
    plugin_text_is_marked(app, id);
    no_agent_reach(app);
    insta::assert_snapshot!(format!("tree__plugin__{state}"), checked(app, id));
}

/// The chain is the pane chain with every pane focused in turn.
fn every_pane(app: &mut App, id: TabId) {
    let n = tab(app, id).pane_count();
    for pane in 0..n {
        let Some(t) = app
            .state
            .tools
            .view_mut(id)
            .and_then(|v| v.plugin_tab_mut())
        else {
            panic!("a plugin tab")
        };
        t.panes.set_focus(pane);
        let _ = checked(app, id);
    }
}

#[test]
fn loading_and_waiting() {
    let (mut app, id) = opened(80, 24, notes_spec());
    pin(&app, id, "loading");
    app.notice(update(PLUGIN, VIEW, ViewUpdate::Waiting));
    app.settle();
    assert!(tab(&app, id).is_waiting());
    pin(&app, id, "waiting");
}

#[test]
fn populated_list_and_details_with_actions() {
    let (mut app, id) = shown(80, 24, keyed_spec(), actions_model(1));
    pin(&app, id, "populated");
    every_pane(&mut app, id);
    // Waiting with a model: the buttons are disabled with HEXE's words.
    app.notice(update(PLUGIN, VIEW, ViewUpdate::Waiting));
    app.settle();
    plugin_text_is_marked(&app, id);
    parity(&app, id);
    let snap = checked(&app, id);
    assert!(snap.contains("the plugin is not answering"), "{snap}");
}

#[test]
fn fault() {
    let (mut app, id) = shown(80, 24, keyed_spec(), actions_model(1));
    app.notice(update(PLUGIN, VIEW, ViewUpdate::Failed("boom at 7".into())));
    app.settle();
    pin(&app, id, "fault");
    // Reload is the plugin's to run: never an agent's.
    assert!(no_agent_reach(&app) >= 2, "reload is a node action");
}

#[test]
fn empty_view_and_empty_and_unsupported_panes() {
    let (app, id) = shown(80, 24, notes_spec(), ViewModel::new(1, Vec::new()));
    pin(&app, id, "empty");
    let spec = spec(
        VIEW,
        "Host notes",
        &[("Hosts", PaneKind::List), ("Future", PaneKind::Text)],
        &[50, 50],
    );
    let m = ViewModel::new(
        1,
        vec![
            PaneModel::list(Vec::new()),
            PaneModel::Unsupported {
                title: None,
                kind: "chart".to_owned(),
            },
        ],
    );
    let (mut app, id) = shown(120, 30, spec, m);
    pin(&app, id, "unsupported");
    every_pane(&mut app, id);
}

#[test]
fn table_text_and_key_value() {
    let (mut app, id) = shown(80, 24, table_spec(), table_model());
    pin(&app, id, "table");
    every_pane(&mut app, id);
    let (mut app, id) = shown(120, 30, details_spec(), details_model());
    pin(&app, id, "details");
    every_pane(&mut app, id);
}

#[test]
fn a_clamped_list_holds_its_window_and_says_it_was_cut() {
    let rows = (0..MAX_ROWS + 10)
        .map(|i| StyledLine::plain(format!("host-{i}.test")))
        .collect();
    let mut m = ViewModel::new(1, vec![PaneModel::list(rows)]);
    m.clamp();
    let one = spec(VIEW, "Hosts", &[("Hosts", PaneKind::List)], &[100]);
    let (mut app, id) = shown(80, 24, one, m);
    // Only the rows on screen (and the selection) are nodes.
    let snap = checked(&app, id);
    let items = snap.lines().filter(|l| l.contains("ListItem")).count();
    assert!((1..=24).contains(&items), "{items} rows: {snap}");
    assert!(snap.contains("first 5000 rows shown"), "{snap}");
    // The selection far down stays a node, after the window.
    app.keys("end").settle();
    let snap = checked(&app, id);
    assert!(snap.contains("host-4999.test"), "{snap}");
}

/// The press of every control the tab draws is its node's: the lens chip,
/// an action button, the `⋯` button, a pane and a row.
#[test]
fn every_press_the_tab_draws_is_a_node() {
    let (app, id) = shown(120, 30, keyed_spec(), actions_model(1));
    let hits = app.hits();
    let at = |what: &str, pred: &dyn Fn(&HitTarget) -> bool| {
        let (x, y) = app.find(|t| pred(t));
        assert!(hits.node_at(x, y).is_some(), "{what} is not a node");
    };
    at(
        "the Refresh button",
        &|t| matches!(t, HitTarget::Button(a) if **a == run(id, "refresh")),
    );
    at(
        "the more button",
        &|t| matches!(t, HitTarget::Button(a) if **a == Action::PluginViewActions),
    );
    at(
        "the chip",
        &|t| matches!(t, HitTarget::Button(a) if **a == Action::LensMenu),
    );
    at(
        "a row",
        &|t| matches!(t, HitTarget::Row { tool, .. } if *tool == id),
    );
    at(
        "a pane",
        &|t| matches!(t, HitTarget::Pane { tool, .. } if *tool == id),
    );
}

/// The error pane's buttons and its pane are nodes too.
#[test]
fn the_error_panes_presses_are_nodes() {
    let (mut app, id) = shown(80, 24, notes_spec(), notes_model(1));
    app.notice(update(PLUGIN, VIEW, ViewUpdate::Failed("boom".into())));
    app.settle();
    let hits = app.hits();
    let (x, y) = app.find(|t| matches!(t, HitTarget::Button(a) if **a == Action::PluginViewReload));
    assert!(hits.node_at(x, y).is_some(), "Reload is a node");
    let (x, y) = app.find(|t| matches!(t, HitTarget::Pane { tool, .. } if *tool == id));
    assert!(hits.node_at(x, y).is_some(), "the error pane is a node");
}

/// Help over a plugin tab: its nodes' groups are titled after the
/// plugin, so a plugin's title never stands alone as a HEXE group.
#[test]
fn help_groups_over_a_plugin_tab_name_the_plugin() {
    let (app, _) = shown(100, 40, keyed_spec(), actions_model(1));
    let groups = app.state.help_source().nodes;
    assert!(!groups.is_empty(), "the tab's nodes give help groups");
    for g in &groups {
        assert!(
            g.title.starts_with("◇ host-notes · Host notes"),
            "{}",
            g.title
        );
    }
}

/// A pane without a title is HEXE's `Pane N`, never empty.
#[test]
fn a_pane_without_a_title_is_named_by_hexe() {
    let mut s = notes_spec();
    s.panes = vec![PaneDecl::new("", PaneKind::List)];
    s.split = hexe_core::plugin::view::SplitDecl::cols(&[100]);
    let (app, id) = shown(
        80,
        24,
        s,
        ViewModel::new(1, vec![PaneModel::list(host_rows())]),
    );
    let snap = checked(&app, id);
    assert!(snap.contains("Region \"Pane 1\""), "{snap}");
}
