//! ST6.4: a `Rows` pane (plugin API 1.9) in the plugin tab: keyed rows
//! drawn as a list or a table, the selection kept by key, the row events,
//! the row actions on the node, in the row's menu and in the palette, the
//! entity on the node and HEXE's pivot from it (the plugin hears nothing).

use hexe_core::plugin::view::{
    ActionDecl, ActionId, Column, PaneKind, RowDecl, RowsPane, StyleRole, ViewEvent,
};

use super::super::corpus_tree_pins::{checked, no_agent_reach, parity, plugin_text_is_marked};
use super::*;

/// A view with a `Rows` table and a `Rows` list.
fn rows_spec() -> ViewSpec {
    spec(
        VIEW,
        "Hosts seen",
        &[("Hosts", PaneKind::Rows), ("Notes", PaneKind::Rows)],
        &[60, 40],
    )
}

/// Host rows keyed by name, standing for the host, offering `scan`
/// (disabled unless `scan_on`) and `forget`; `first` rows of `names`.
fn rows_model(rev: u64, names: &[&str], scan_on: bool) -> ViewModel {
    let rows = names
        .iter()
        .map(|h| {
            RowDecl::new(
                *h,
                vec![
                    StyledLine::plain(*h),
                    StyledLine::role("in scope", StyleRole::Ok),
                ],
            )
            .entity_text(format!("host:{h}"))
            .action("scan")
            .action("forget")
        })
        .collect();
    let notes = RowsPane::list(vec![
        RowDecl::new("n1", vec![StyledLine::plain("first note")]),
        // No key: shown, but the plugin is never told about it.
        RowDecl::new("", vec![StyledLine::plain("a row without a key")]),
    ]);
    let mut m = ViewModel::new(
        rev,
        vec![
            PaneModel::Rows(RowsPane::table(
                vec![Column::new("Host"), Column::new("Scope")],
                rows,
            )),
            PaneModel::Rows(notes),
        ],
    );
    m.actions = vec![
        ActionDecl::new("refresh", "Refresh"),
        ActionDecl::new("scan", "Scan").enabled_if(scan_on, "mark a host first"),
        ActionDecl::new("forget", "Forget"),
    ];
    m.clamp();
    m
}

const HOSTS: &[&str] = &["a.example", "b.example", "c.example"];

fn row_select(pane: usize, key: &str) -> ViewEvent {
    ViewEvent::RowSelect {
        pane,
        key: key.to_owned(),
    }
}

#[test]
fn a_rows_pane_draws_as_a_table_and_a_list_and_its_tree_is_keyed() {
    let (app, id) = shown(100, 24, rows_spec(), rows_model(1, HOSTS, true));
    let screen = app.screen();
    for h in HOSTS {
        assert!(screen.contains(h), "{h}: {screen}");
    }
    assert!(screen.contains("first note"), "{screen}");
    // The clamp's fix is HEXE's notice.
    assert!(screen.contains("1 row without a usable key"), "{screen}");
    assert_screen!(app, "plugin_rows_v2_lens");
    parity(&app, id);
    plugin_text_is_marked(&app, id);
    assert!(no_agent_reach(&app) > 0);
    let tree = checked(&app, id);
    assert!(tree.contains("#plugin:host-notes:a.example"), "{tree}");
    assert!(tree.contains("entity=host:a.example"), "{tree}");
    insta::assert_snapshot!("tree__plugin__rows", tree);
}

#[test]
fn the_selection_stays_on_its_key_and_the_plugin_hears_keys() {
    let (mut app, id) = shown(100, 24, rows_spec(), rows_model(1, HOSTS, true));
    sent(&mut app, id);
    app.keys("down down").settle();
    assert_eq!(
        sent(&mut app, id),
        [row_select(0, "b.example"), row_select(0, "c.example")]
    );
    assert_eq!(tab(&app, id).selected(0), 2);
    // A new model puts a row above: the selection follows `c.example`.
    app.notice(model(
        PLUGIN,
        VIEW,
        rows_model(
            2,
            &["0.example", "a.example", "b.example", "c.example"],
            true,
        ),
    ));
    app.settle();
    assert_eq!(tab(&app, id).selected(0), 3);
    assert_eq!(tab(&app, id).row_key(0, 3), Some("c.example"));
    // The row gone: the index is kept, clamped (as a v1 row).
    app.notice(model(PLUGIN, VIEW, rows_model(3, &["a.example"], true)));
    app.settle();
    assert_eq!(tab(&app, id).selected(0), 0);
    // Enter activates by key.
    app.keys("enter").settle();
    assert_eq!(
        sent(&mut app, id),
        [ViewEvent::RowActivate {
            pane: 0,
            key: "a.example".to_owned()
        }]
    );
}

#[test]
fn a_row_without_a_key_is_never_named_to_the_plugin() {
    let (mut app, id) = shown(100, 24, rows_spec(), rows_model(1, HOSTS, true));
    app.act(Action::FocusNext);
    app.settle();
    sent(&mut app, id);
    app.keys("down").settle();
    assert_eq!(tab(&app, id).selected(1), 1);
    app.keys("enter").settle();
    assert_eq!(sent(&mut app, id), []);
    // Back up to the keyed row: told.
    app.keys("up").settle();
    assert_eq!(sent(&mut app, id), [row_select(1, "n1")]);
}

#[test]
fn row_actions_run_from_the_node_the_menu_and_the_palette() {
    let (mut app, id) = shown(100, 24, rows_spec(), rows_model(1, HOSTS, false));
    sent(&mut app, id);
    let t = tab(&app, id);
    // On the node: `forget` (runnable); `scan` is disabled, so not offered.
    let view = crate::dispatch::View::ported(t.tree());
    let row = view
        .focus()
        .last()
        .map(|n| n.id)
        .unwrap_or_else(|| panic!("a focus"));
    let forget = view.resolve(row, "forget").cloned();
    assert!(view.resolve(row, "scan").is_none());
    let Some(forget) = forget else {
        panic!("the row offers forget")
    };
    assert!(matches!(&forget, Action::PluginRow { key, .. } if key == "a.example"));
    app.act(forget);
    app.settle();
    assert_eq!(
        sent(&mut app, id),
        [ViewEvent::RowInvoke {
            pane: 0,
            key: "a.example".to_owned(),
            action: ActionId("forget".to_owned()),
        }]
    );
    // The disabled one says why, and sends nothing.
    let scan = tab(&app, id).row_action(0, "a.example", "scan");
    app.act(scan.unwrap_or_else(|| panic!("a row action")));
    app.settle();
    assert_eq!(sent(&mut app, id), []);
    assert!(app.toast().contains("mark a host first"), "{}", app.toast());
    // A row that is gone: nothing sent.
    let gone = tab(&app, id).row_action(0, "zz.example", "forget");
    app.act(gone.unwrap_or_else(|| panic!("a row action")));
    app.settle();
    assert_eq!(sent(&mut app, id), []);
    // The row's menu leads with its actions, under HEXE's heading.
    let menu = tab(&app, id)
        .context_menu(&crate::menu::MenuTarget::Keyboard)
        .unwrap_or_else(|| panic!("a menu"));
    let headers: Vec<&str> = menu
        .entries()
        .iter()
        .filter_map(|e| match e {
            crate::menu::Entry::Header(h) => Some(h.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(headers.first().copied(), Some("◇ host-notes · row"));
    // The palette lists them for the selected row.
    let rows = app.state.plugin_palette_rows();
    assert!(
        rows.iter().any(|(a, l)| matches!(a, Action::PluginRow { .. })
            && l.ends_with("Forget on the row")),
        "{rows:?}"
    );
}

#[test]
fn an_entity_row_pivots_through_hexe_and_the_plugin_hears_nothing() {
    let (mut app, id) = shown(100, 24, rows_spec(), rows_model(1, HOSTS, true));
    sent(&mut app, id);
    let entity = app
        .state
        .active_tool()
        .and_then(crate::tools::graph_node_of)
        .map(|e| e.to_string());
    assert_eq!(entity.as_deref(), Some("host:a.example"));
    // The row node offers HEXE's pivot, readable by agents.
    let view = crate::dispatch::View::ported(tab(&app, id).tree());
    let row = view.focus().last().map(|n| n.id);
    let row = row.unwrap_or_else(|| panic!("a focus"));
    assert_eq!(
        view.resolve(row, "graph.pivot_open"),
        Some(&Action::PivotOpen)
    );
    assert_eq!(
        crate::a11y::allow::resolve(&view, row, "graph.pivot_open"),
        Ok(Action::PivotOpen)
    );
    app.act(Action::PivotOpen);
    app.settle();
    assert!(
        matches!(app.state.overlay, Some(crate::app::Overlay::Menu(_))),
        "the pivot opens HEXE's menu"
    );
    assert_eq!(sent(&mut app, id), [], "a pivot tells the plugin nothing");
    // A notes row has no entity: the fallback finds none.
    app.keys("escape").settle();
    app.act(Action::FocusNext);
    app.settle();
    let none = app
        .state
        .active_tool()
        .and_then(crate::tools::graph_node_of);
    assert_eq!(none, None);
}

/// What an agent's `ui_snapshot` sees of a `Rows` view (§4.4, O3): the
/// plugin's text marked untrusted, the entity as ref text, and of the
/// plugin view's actions only HEXE's pivot; `ui_act` refuses every plugin
/// action (no agent reach, checked on the whole window).
#[test]
fn an_agent_reads_a_rows_view_and_may_only_pivot() {
    let (app, _) = shown(100, 24, rows_spec(), rows_model(1, HOSTS, true));
    let Some(view) = app.state.window_view() else {
        panic!("no window view")
    };
    let export = crate::a11y::map::ExportTree::of(view.tree());
    let snap = crate::a11y::snapshot::ui_snapshot(&export, 4096);
    let json = serde_json::to_value(&snap).unwrap_or_default();
    let text = json.to_string();
    // A host row: untrusted, its entity, the pivot and nothing of the
    // plugin's (forget, scan, the row's activate).
    fn rows<'v>(n: &'v serde_json::Value, out: &mut Vec<&'v serde_json::Value>) {
        if n.get("entity").is_some() {
            out.push(n);
        }
        for c in n["children"].as_array().into_iter().flatten() {
            rows(c, out);
        }
    }
    let mut found = Vec::new();
    rows(&json["root"], &mut found);
    assert!(found.len() >= 3, "{text}");
    for r in found {
        assert_eq!(r["untrusted"], true, "{r}");
        let names: Vec<&str> = r["actions"]
            .as_array()
            .map(|a| a.iter().filter_map(|a| a["name"].as_str()).collect())
            .unwrap_or_default();
        assert_eq!(names, ["graph.pivot_open"], "{r}");
    }
    assert!(text.contains("\"entity\":\"host:a.example\""), "{text}");
    for never in [
        "\"forget\"",
        "\"scan\"",
        "\"refresh\"",
        "\"plugin_view.actions\"",
    ] {
        assert!(
            !text.contains(&format!("\"name\":{never}")),
            "{never} offered: {text}"
        );
    }
    assert!(no_agent_reach(&app) > 0);
}
