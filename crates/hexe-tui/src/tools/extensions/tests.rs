//! Extensions tab tests (I2): the listing, faulted/disabled rows, selection,
//! the context menu, activity log, and the engine plugin host behind the
//! load/enable/disable/unload actions (driven through a real engine).

use hexe_core::plugin::PluginFinding;

use super::actions::ExtensionsCmd;
use super::*;
use crate::action::Action;
use crate::engine::plugins::{PluginActivity, PluginRow, PluginsFailure, PluginsReply};
use crate::engine::EngineNotice;
use crate::testkit::{assert_screen, App};
use crate::tools::{ToolCx, ToolId, ToolView};

fn row(
    id: &str,
    name: &str,
    source: &'static str,
    state: &'static str,
    surfaces: Vec<&'static str>,
    fault: Option<&str>,
) -> PluginRow {
    PluginRow {
        id: id.to_owned(),
        name: name.to_owned(),
        version: "1.0".to_owned(),
        source,
        api_version: "1.0".to_owned(),
        state,
        description: format!("{name} sample"),
        surfaces,
        fault: fault.map(ToString::to_string),
        operations: Vec::new(),
        refused_operations: Vec::new(),
        pkg: None,
    }
}

pub(super) fn sample_rows() -> Vec<PluginRow> {
    vec![
        row(
            "hexe.demo",
            "Demo",
            "native",
            "ENABLED",
            vec!["HTTP handler", "passive check", "context menu"],
            None,
        ),
        row(
            "hexe.demo.rhai",
            "Demo (Rhai)",
            "Rhai",
            "DISABLED",
            vec!["passive check"],
            None,
        ),
        row(
            "script.broken",
            "broken",
            "Rhai",
            "FAULTED",
            vec!["passive check"],
            Some("demo panic check"),
        ),
    ]
}

fn list_notice(rows: Vec<PluginRow>) -> EngineNotice {
    EngineNotice::Plugins {
        request: 1,
        result: Ok(PluginsReply::List(rows)),
    }
}

#[test]
fn on_engine_applies_the_list_and_keeps_selection() {
    let mut ext = Extensions::default();
    let mut cx = ToolCx::default();
    ext.on_engine(&list_notice(sample_rows()), &mut cx);
    assert_eq!(ext.plugins().len(), 3);
    assert_eq!(ext.selected_row().unwrap().id, "hexe.demo");

    // Select the faulted row; a fresh list keeps it selected by id.
    ext.select(2);
    assert_eq!(ext.selected_row().unwrap().id, "script.broken");
    ext.on_engine(&list_notice(sample_rows()), &mut cx);
    assert_eq!(ext.selected_row().unwrap().id, "script.broken");
}

/// QA-2591: the selection is a plugin, not a row number. Whatever order
/// a new list comes in (either notice), the selected plugin stays
/// selected, and the row menu is that plugin's.
#[test]
fn the_selection_follows_the_plugin_when_the_list_is_reordered() {
    let mut ext = Extensions::default();
    let mut cx = ToolCx::default();
    ext.on_engine(&list_notice(sample_rows()), &mut cx);
    ext.select(1);
    assert_eq!(ext.selected_row().unwrap().id, "hexe.demo.rhai");
    let moved = |order: [usize; 3]| -> Vec<PluginRow> {
        let rows = sample_rows();
        order.iter().map(|i| rows[*i].clone()).collect()
    };
    for (n, order) in [[1, 0, 2], [0, 2, 1], [2, 1, 0], [0, 1, 2]]
        .into_iter()
        .enumerate()
    {
        let notice = if n % 2 == 0 {
            list_notice(moved(order))
        } else {
            EngineNotice::PluginsChanged(moved(order))
        };
        ext.on_engine(&notice, &mut cx);
        let at = order.iter().position(|i| *i == 1).unwrap();
        assert_eq!(ext.selected_index(), at, "{order:?}");
        assert_eq!(ext.selected_row().unwrap().id, "hexe.demo.rhai");
        // The menu is the disabled plugin's: Enable, not Disable.
        let menu = ext.context_menu(&MenuTarget::Keyboard).unwrap();
        let on = |action: Action| menu.item(&action).map(|i| i.disabled.is_none());
        assert_eq!(on(Action::Extensions(ExtensionsCmd::Enable)), Some(true));
        assert_eq!(on(Action::Extensions(ExtensionsCmd::Disable)), Some(false));
    }
}

/// QA-2591: when the selected plugin is gone the selection lands on the
/// row that took its place (the same row number, clamped), never on some
/// plugin elsewhere in the list.
#[test]
fn the_selection_lands_on_a_neighbour_when_its_plugin_is_gone() {
    let mut ext = Extensions::default();
    let mut cx = ToolCx::default();
    let rows = sample_rows();
    ext.on_engine(&list_notice(rows.clone()), &mut cx);
    ext.select(1);
    // The middle one goes: the row below moves up under the selection.
    ext.on_engine(
        &EngineNotice::PluginsChanged(vec![rows[0].clone(), rows[2].clone()]),
        &mut cx,
    );
    assert_eq!(ext.selected_index(), 1);
    assert_eq!(ext.selected_row().unwrap().id, "script.broken");
    // It comes back in its place: the selection stays on the neighbour.
    ext.on_engine(&list_notice(rows.clone()), &mut cx);
    assert_eq!(ext.selected_row().unwrap().id, "script.broken");
    assert_eq!(ext.selected_index(), 2);
    // The last one goes: the row above.
    ext.on_engine(&list_notice(rows[..2].to_vec()), &mut cx);
    assert_eq!(ext.selected_row().unwrap().id, "hexe.demo.rhai");
    // Everything goes: nothing is selected, and nothing can be acted on.
    ext.on_engine(&list_notice(Vec::new()), &mut cx);
    assert!(ext.selected_row().is_none());
    assert_eq!(ext.selected_index(), 0);
}

#[test]
fn plugins_changed_replaces_the_list() {
    let mut ext = Extensions::default();
    let mut cx = ToolCx::default();
    ext.on_engine(&EngineNotice::PluginsChanged(sample_rows()), &mut cx);
    assert_eq!(ext.plugins().len(), 3);
    assert_eq!(ext.plugins()[2].state, "FAULTED");
}

#[test]
fn activity_log_records_hook_output() {
    let mut ext = Extensions::default();
    let mut cx = ToolCx::default();
    ext.on_engine(
        &EngineNotice::PluginActivity(Box::new(PluginActivity {
            source: "Proxy",
            notes: vec!["no CSP".to_owned()],
            annotations: 1,
            findings: vec![PluginFinding {
                title: "x".to_owned(),
                severity: hexe_core::findings::Severity::Info,
                detail: String::new(),
                side: hexe_core::plugin::FindingSide::Response,
                span: None,
            }],
            hook: None,
            row: None,
        })),
        &mut cx,
    );
    assert_eq!(ext.activity().len(), 1);
    let entry = ext.activity().back().unwrap();
    assert_eq!(entry.source, "Proxy");
    assert!(entry.summary.contains("1 note"));
    assert!(entry.summary.contains("1 annotation"));
    assert!(entry.summary.contains("1 finding"));
}

#[test]
fn context_menu_offers_the_right_rows_for_the_selected_state() {
    let mut ext = Extensions::default();
    let mut cx = ToolCx::default();
    ext.on_engine(&list_notice(sample_rows()), &mut cx);

    // An enabled plugin: Disable is enabled, Enable is not. Reload is
    // (TV5): it registers the plugin again and reads a script again from
    // its file, whatever state the plugin is in.
    ext.select(0);
    let menu = ext.context_menu(&MenuTarget::Keyboard).unwrap();
    let item = |action: Action| menu.item(&action).map(|i| i.disabled.is_none());
    assert_eq!(item(Action::Extensions(ExtensionsCmd::Disable)), Some(true));
    assert_eq!(item(Action::Extensions(ExtensionsCmd::Enable)), Some(false));
    assert_eq!(item(Action::Extensions(ExtensionsCmd::Reload)), Some(true));
    // The row says what a reload does.
    assert_eq!(
        menu.item(&Action::Extensions(ExtensionsCmd::Reload))
            .unwrap()
            .note
            .as_deref(),
        Some("re-read scripts")
    );

    // A disabled plugin is enabled, not reloaded: the row says so.
    ext.select(1);
    let menu = ext.context_menu(&MenuTarget::Keyboard).unwrap();
    let reload = menu
        .item(&Action::Extensions(ExtensionsCmd::Reload))
        .unwrap();
    assert_eq!(reload.disabled, Some("enable first"));
    assert!(menu
        .item(&Action::Extensions(ExtensionsCmd::Enable))
        .unwrap()
        .disabled
        .is_none());

    // A faulted plugin: Enable and Reload are enabled.
    ext.select(2);
    let menu = ext.context_menu(&MenuTarget::Keyboard).unwrap();
    let item = |action: Action| menu.item(&action).map(|i| i.disabled.is_none());
    assert_eq!(item(Action::Extensions(ExtensionsCmd::Enable)), Some(true));
    assert_eq!(item(Action::Extensions(ExtensionsCmd::Reload)), Some(true));
    assert_eq!(item(Action::Extensions(ExtensionsCmd::Unload)), Some(true));

    // A plugin whose `register` has not returned: only Unload is taken,
    // and the other rows say why.
    let mut rows = sample_rows();
    rows[0].state = "LOADING";
    ext.on_engine(&list_notice(rows), &mut cx);
    ext.select(0);
    let menu = ext.context_menu(&MenuTarget::Keyboard).unwrap();
    for cmd in [
        ExtensionsCmd::Enable,
        ExtensionsCmd::Disable,
        ExtensionsCmd::Reload,
    ] {
        let item = menu.item(&Action::Extensions(cmd)).unwrap();
        assert_eq!(item.disabled, Some("still starting"), "{cmd:?}");
    }
    let unload = menu
        .item(&Action::Extensions(ExtensionsCmd::Unload))
        .unwrap();
    assert!(unload.disabled.is_none());
}

#[test]
fn without_an_engine_commands_toast_rather_than_panic() {
    let mut ext = Extensions::default();
    let mut cx = ToolCx::default();
    let h = ext.handle(&Action::Extensions(ExtensionsCmd::Load), &mut cx);
    assert_eq!(h, Handled::Yes);
    let toasts: Vec<_> = cx
        .take_requests()
        .into_iter()
        .filter_map(|r| match r {
            crate::tools::AppRequest::Toast(t, _) => Some(t),
            _ => None,
        })
        .collect();
    assert!(toasts.iter().any(|t| t.contains("still starting")));
}

#[test]
fn snapshot_lists_enabled_disabled_and_faulted() {
    let mut ext = Extensions::default();
    {
        let mut cx = ToolCx::default();
        ext.on_engine(&list_notice(sample_rows()), &mut cx);
        // Select the faulted row so the detail pane shows the fault.
        ext.select(2);
    }
    let mut app = App::sized(90, 24);
    app.install(Box::new(ext));
    app.act(Action::SelectTab(ToolId::Extensions.tab()));
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("ENABLED"), "{screen}");
    assert!(screen.contains("DISABLED"), "{screen}");
    assert!(screen.contains("FAULTED"), "{screen}");
    assert!(screen.contains("demo panic check"), "fault shown: {screen}");
    assert_screen!(app, "extensions_list");
}

#[test]
fn empty_state_names_the_load_key() {
    let mut app = App::sized(90, 24);
    app.install(Box::new(Extensions::default()));
    app.act(Action::SelectTab(ToolId::Extensions.tab()));
    app.settle();
    assert!(
        app.screen().contains("No plugins loaded"),
        "{}",
        app.screen()
    );
}

fn toasts(cx: &mut ToolCx) -> Vec<String> {
    cx.take_requests()
        .into_iter()
        .filter_map(|r| match r {
            crate::tools::AppRequest::Toast(t, _) => Some(t),
            _ => None,
        })
        .collect()
}

/// UX review TV5 #5: Reload of a DISABLED plugin is refused with the
/// reason, by key and palette too (not only in the menu), and from a
/// request that names the plugin; other states get as far as the engine.
#[test]
fn reload_of_a_disabled_plugin_says_enable_first() {
    let mut ext = Extensions::default();
    let mut cx = ToolCx::default();
    ext.on_engine(&list_notice(sample_rows()), &mut cx);
    ext.select(1);
    ext.handle(&Action::Extensions(ExtensionsCmd::Reload), &mut cx);
    assert_eq!(toasts(&mut cx), ["Reload plugin: enable first"]);
    ext.receive(
        &crate::tools::AppRequest::ExtensionsPlugin {
            cmd: ExtensionsCmd::Reload,
            plugin: "hexe.demo.rhai".to_owned(),
        },
        &mut cx,
    );
    assert_eq!(toasts(&mut cx), ["Reload plugin: enable first"]);
    // Enabled and faulted rows are not refused here (no engine in this
    // test, so they say that instead).
    for row in [0, 2] {
        ext.select(row);
        ext.handle(&Action::Extensions(ExtensionsCmd::Reload), &mut cx);
        assert_eq!(
            toasts(&mut cx),
            ["Plugins unavailable · hexe is still starting"],
            "row {row}"
        );
    }
    // Enable of the disabled row is not refused.
    ext.select(1);
    ext.handle(&Action::Extensions(ExtensionsCmd::Enable), &mut cx);
    assert_eq!(
        toasts(&mut cx),
        ["Plugins unavailable · hexe is still starting"]
    );
}

/// UX review TV5 #1: the tab itself says nothing about a busy plugin
/// (the app does, attributed); any other failure it says as before.
#[test]
fn a_busy_answer_is_left_to_the_app_to_say() {
    let mut ext = Extensions::default();
    let mut cx = ToolCx::default();
    ext.on_engine(
        &EngineNotice::Plugins {
            request: 1,
            result: Err(PluginsFailure::Busy("test.stuck".to_owned())),
        },
        &mut cx,
    );
    assert!(toasts(&mut cx).is_empty());
    ext.on_engine(
        &EngineNotice::Plugins {
            request: 2,
            result: Err(PluginsFailure::Other("it broke".to_owned())),
        },
        &mut cx,
    );
    assert_eq!(toasts(&mut cx), ["Plugins · it broke"]);
}

fn loading_rows() -> Vec<PluginRow> {
    let mut rows = sample_rows();
    rows.push(row(
        "hexe.demo.slow_start",
        "Demo slow start (HEXE_DEMO_PLUGINS)",
        "native",
        "LOADING",
        Vec::new(),
        None,
    ));
    rows
}

/// An app on the Extensions tab with `rows`, row `selected` selected.
pub(super) fn listed(w: u16, h: u16, rows: Vec<PluginRow>, selected: usize) -> App {
    let mut ext = Extensions::default();
    {
        let mut cx = ToolCx::default();
        ext.on_engine(&list_notice(rows), &mut cx);
        ext.select(selected);
    }
    let mut app = App::sized(w, h);
    app.lens();
    app.install(Box::new(ext));
    app.act(Action::SelectTab(ToolId::Extensions.tab()));
    app.settle();
    app
}

/// UX review TV5 #14: the `LOADING` row and the row menu at 60×16, at
/// 90×24 and without colour. The state word carries the meaning: in
/// plain glyphs the `◌` is `~`, with no colour the word still reads.
#[test]
fn the_loading_row_and_the_row_menu_at_60x16_and_without_colour() {
    use crate::theme::Depth;
    let shell = "lens";
    for (w, h) in [(60, 16), (90, 24)] {
        let mut app = listed(w, h, loading_rows(), 3);
        let screen = app.screen();
        assert!(screen.contains("◌ LOADING"), "{w}x{h}: {screen}");
        assert_screen!(app, format!("extensions_loading_row_{shell}"));
        // Its row menu: only Unload is taken, the others say why.
        app.act(Action::ContextMenu).settle();
        let screen = app.screen();
        for label in [
            "Load plugins",
            "Enable plugin",
            "Disable plugin",
            "Reload plugin",
            "Unload plugin",
        ] {
            assert!(screen.contains(label), "{w}x{h}: no {label}: {screen}");
        }
        assert!(screen.contains("still starting"), "{w}x{h}: {screen}");
        assert_screen!(app, format!("extensions_row_menu_loading_{shell}"));
        app.keys("esc").settle();
    }
    // An enabled row's menu says what Reload does, where it fits.
    let mut app = listed(90, 24, loading_rows(), 0);
    app.act(Action::ContextMenu).settle();
    let screen = app.screen();
    let reload = screen
        .lines()
        .find(|l| l.contains("Reload plugin"))
        .unwrap_or_else(|| panic!("{screen}"));
    assert!(reload.contains("re-read scripts"), "{screen}");
    assert_screen!(app, format!("extensions_row_menu_enabled_{shell}"));
    app.keys("esc").settle();
    // A disabled row's Reload says `enable first`.
    let mut app = listed(90, 24, loading_rows(), 1);
    app.act(Action::ContextMenu).settle();
    let screen = app.screen();
    let reload = screen
        .lines()
        .find(|l| l.contains("Reload plugin"))
        .unwrap_or_else(|| panic!("{screen}"));
    assert!(reload.contains("enable first"), "{screen}");
    // Chosen anyway: the reason, and the menu stays.
    let (x, y) = app.find_text("Reload plugin");
    app.click(x + 1, y).settle();
    assert_eq!(app.toast(), "Reload plugin: enable first");
    assert!(app.screen().contains("Unload plugin"), "{}", app.screen());
    app.keys("esc").settle();
    // No colour: the list and the menu, cell styles included.
    let mut app = listed(60, 16, loading_rows(), 3);
    insta::assert_snapshot!(
        "extensions_loading_row_60x16_styled_none",
        app.styled_at(Depth::None)
    );
    app.act(Action::ContextMenu).settle();
    insta::assert_snapshot!(
        "extensions_row_menu_loading_60x16_styled_none",
        app.styled_at(Depth::None)
    );
    // Plain glyphs: `~`, never the dotted circle.
    let mut app = listed(60, 16, loading_rows(), 3);
    app.plain_glyphs();
    let screen = app.screen();
    assert!(screen.contains("~ LOADING"), "{screen}");
    assert!(!screen.contains('◌'), "{screen}");
    assert_screen!(app, "extensions_loading_row_plain");
}

/// TX-T10: the detail pane's `ops` block lists the plugin's operations by
/// id and the ones refused, with why; the surfaces line names `operation`.
#[test]
fn the_detail_pane_lists_a_plugins_operations_and_refusals() {
    let mut demo = row(
        "hexe.demo",
        "Demo",
        "native",
        "ENABLED",
        vec!["context menu", "operation"],
        None,
    );
    demo.operations = vec!["plugin.hexe.demo.rot-n".to_owned()];
    demo.refused_operations = vec![(
        "Bad_Name".to_owned(),
        "the name must be lower-case words joined by - (no dots)".to_owned(),
    )];
    let app = listed(100, 24, vec![demo.clone()], 0);
    let screen = app.screen();
    assert!(screen.contains("operation"), "{screen}");
    assert!(screen.contains("◇ plugin.hexe.demo.rot-n"), "{screen}");
    assert!(screen.contains("✗ Bad_Name refused · the name"), "{screen}");
    assert_screen!(app, "extensions_plugin_operations");
    // UX U5: a wrapped reason hangs under the mark, never at column 0.
    let app = listed(80, 24, vec![demo], 0);
    let screen = app.screen();
    let below = screen
        .lines()
        .skip_while(|l| !l.contains("✗ Bad_Name"))
        .nth(1)
        .unwrap_or_default();
    // The detail column: right of the lens's one `│` separator.
    let detail = below.rsplit('│').next().unwrap_or_default();
    assert!(detail.starts_with("           "), "{screen}");
    assert!(
        detail.trim_start().starts_with(char::is_alphabetic),
        "{screen}"
    );
    assert_screen!(app, "extensions_plugin_operations");
}

/// TX-T10: the demo plugins through the engine's Extensions lifecycle: the
/// ROT-n operation is in the engine's live registry while the plugin is
/// loaded and enabled, and gone while it is disabled or unloaded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_demo_operation_follows_the_extensions_lifecycle() {
    use hexe_core::plugin::demo::DEMO_ROT_N_ID;
    let mut rig = crate::testkit::RealEngine::start().await;
    let engine = rig.engine.handle();
    let ops = engine.ops();
    assert!(ops.lookup(DEMO_ROT_N_ID).is_none());
    let wait_for = |want: bool| {
        let ops = ops.clone();
        async move {
            for _ in 0..crate::testkit::engine::polls(20) {
                if ops.lookup(DEMO_ROT_N_ID).is_some() == want {
                    return true;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            false
        }
    };
    engine.plugins().load();
    assert!(wait_for(true).await, "loaded: listed");
    engine.plugins().disable("hexe.demo".to_owned());
    assert!(wait_for(false).await, "disabled: gone");
    engine.plugins().enable("hexe.demo".to_owned());
    assert!(wait_for(true).await, "enabled: back");
    engine.plugins().reload("hexe.demo".to_owned());
    assert!(wait_for(true).await, "reloaded: listed");
    engine.plugins().unload("hexe.demo".to_owned());
    assert!(wait_for(false).await, "unloaded: gone");

    // The faulty demo's operation: a panic fails the step and faults the
    // plugin (its operation leaves the registry); a reload brings it back.
    use hexe_core::plugin::faulty::{faulty_demo_plugin_with, FAULTY_ID, FAULTY_OP_ID};
    use hexe_core::recipe::{Profile, Recipe, RecipeOp, RunLimits, RunStatus};
    let short = std::time::Duration::from_millis(1);
    engine
        .plugins()
        .load_plugin(faulty_demo_plugin_with(short, short));
    let listed = |want: bool| {
        let ops = ops.clone();
        async move {
            for _ in 0..crate::testkit::engine::polls(20) {
                if ops.lookup(FAULTY_OP_ID).is_some() == want {
                    return true;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            false
        }
    };
    assert!(listed(true).await, "faulty loaded");
    let mut recipe = Recipe::new("f");
    recipe.operations.push(RecipeOp::new(FAULTY_OP_ID));
    let built = recipe.build(&ops, Profile::Workbench).expect("builds");
    let out = tokio::task::spawn_blocking(move || built.run(b"x", &RunLimits::default()))
        .await
        .expect("no panic escapes");
    assert!(
        matches!(out.status, RunStatus::Failed { .. }),
        "{:?}",
        out.status
    );
    assert!(listed(false).await, "faulted: gone");
    // QA-TX10-T1: the Extensions rows say FAULTED, with the panic.
    rig.wait_for("a FAULTED row", |n| {
        matches!(n, EngineNotice::PluginsChanged(rows) if rows.iter().any(|r| {
            r.id == FAULTY_ID
                && r.state == "FAULTED"
                && r.fault.as_deref().is_some_and(|f| f.contains("misbehave operation"))
        }))
    })
    .await;
    engine.plugins().reload(FAULTY_ID.to_owned());
    assert!(listed(true).await, "reloaded: back");
}

/// PC2 (`docs/ux/settings.md` section 18.11): the `settings` and `stored`
/// lines, the route to the plugin's section, and the delete confirm
/// (Cancel the default; a disabled button says why).
#[test]
fn the_detail_shows_settings_and_stored_data_and_asks_before_deleting() {
    use crate::engine::plugin_settings::{SettingsRow, SettingsUpdate, StoreRow};
    use hexe_core::plugin::StoreScope;
    let demo = row(
        "hexe.demo",
        "Demo",
        "native",
        "ENABLED",
        vec!["settings"],
        None,
    );
    let mut app = listed(100, 24, vec![demo], 0);
    let before = app.screen();
    assert!(!before.contains("stored"), "{before}");
    let field: hexe_core::field::FieldSpec = serde_json::from_value(serde_json::json!({
        "key": "verbose", "label": "Verbose", "kind": {"kind": "bool", "default": false}
    }))
    .unwrap();
    let update = SettingsUpdate {
        sections: vec![SettingsRow {
            plugin: "hexe.demo".to_owned(),
            name: "Demo".to_owned(),
            key: "hexe-demo".to_owned(),
            title: "Demo".to_owned(),
            fields: vec![field],
            project: Vec::new(),
            generation: 1,
            pending: None,
        }],
        stores: vec![StoreRow {
            plugin: "hexe.demo".to_owned(),
            key: "hexe-demo".to_owned(),
            scope: StoreScope::Project,
            keys: 12,
            bytes: 3482,
        }],
        project_open: true,
        ..SettingsUpdate::default()
    };
    app.notice(EngineNotice::PluginSettings(Box::new(update)));
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("settings 1 field · open"), "{screen}");
    assert!(
        screen.contains("stored   project 12 keys · 3.4 KiB · user 0 keys"),
        "{screen}"
    );
    assert!(
        screen.contains("[ Delete project… ]  [ Delete user… ]"),
        "{screen}"
    );
    assert_screen!(app, "extensions_plugin_stored");
    // Nothing stored for the user: the button says so, no dialog.
    let (x, y) = app.find_text("[ Delete user… ]");
    app.click(x + 2, y);
    assert_eq!(app.toast(), "◇ hexe.demo: nothing stored");
    // The project's: one confirm, Cancel the default.
    let (x, y) = app.find_text("[ Delete project… ]");
    app.click(x + 2, y);
    let screen = app.screen();
    assert!(
        screen.contains("Delete project data of hexe.demo?"),
        "{screen}"
    );
    assert!(
        screen.contains("Removes the 12 keys (3.4 KiB) hexe.demo stored for"),
        "{screen}"
    );
    app.keys("enter");
    assert!(
        !app.screen().contains("Delete project data"),
        "{}",
        app.screen()
    );
    // By its action too.
    app.act(Action::Extensions(ExtensionsCmd::DeleteProjectStore));
    assert!(app.screen().contains("Delete project data of hexe.demo?"));
    app.keys("esc");
    // The settings line goes to the plugin's section in Settings.
    let (x, y) = app.find_text("open");
    app.click(x + 1, y);
    app.no_panel();
    let screen = app.screen();
    assert!(screen.contains("◇ Demo · [plugins.hexe-demo]"), "{screen}");
    assert!(screen.contains("▸ Verbose"), "{screen}");
}

/// PC2 review (U3, U4, U5, Q8): an empty registered store still has its
/// line (`0 keys`, buttons disabled) and says `no project open`; the
/// stores are matched by plugin id, so `a.b` never offers `a-b`'s data; a
/// plugin that is not running gets `It starts with an empty store.`; the
/// confirm is pinned.
#[test]
fn stored_data_is_matched_by_id_and_the_confirm_is_pinned() {
    use crate::engine::plugin_settings::{SettingsUpdate, StoreRow};
    use hexe_core::plugin::StoreScope;
    let store = |plugin: &str, keys: usize| StoreRow {
        plugin: plugin.to_owned(),
        key: "a-b".to_owned(),
        scope: StoreScope::User,
        keys,
        bytes: keys * 10,
    };
    let rows = vec![
        row("a.b", "Dotted", "native", "ENABLED", vec![], None),
        row("a-b", "Dashed", "native", "DISABLED", vec![], None),
    ];
    let mut app = listed(100, 24, rows, 0);
    let update = SettingsUpdate {
        stores: vec![store("a.b", 0), store("a-b", 3)],
        project_open: false,
        ..SettingsUpdate::default()
    };
    app.notice(EngineNotice::PluginSettings(Box::new(update)));
    app.settle();
    // a.b: its own empty store, not a-b's three keys.
    let screen = app.screen();
    assert!(
        screen.contains("stored   project · no project open · user 0 keys"),
        "{screen}"
    );
    assert!(!screen.contains("3 keys"), "{screen}");
    assert_screen!(app, "extensions_stored_empty_no_project");
    app.act(Action::Extensions(ExtensionsCmd::DeleteUserStore));
    assert_eq!(app.toast(), "◇ a.b: nothing stored");
    // a-b, not running: its own data, and the wording for a stopped plugin.
    app.keys("j");
    app.settle();
    app.act(Action::Extensions(ExtensionsCmd::DeleteUserStore));
    let screen = app.screen();
    assert!(screen.contains("Delete user data of a-b?"), "{screen}");
    assert!(
        screen.contains("It starts with an empty store."),
        "{screen}"
    );
    assert_screen!(app, "extensions_delete_confirm_stopped");
    app.keys("esc");
}

/// PC2 review (G1): the delete actions with no plugin to act on say so in
/// one short toast.
#[test]
fn a_delete_with_no_plugin_selected_says_pick_one() {
    let mut app = listed(100, 24, Vec::new(), 0);
    app.act(Action::Extensions(ExtensionsCmd::DeleteProjectStore));
    assert_eq!(app.toast(), "Delete project data · pick a plugin first");
    app.act(Action::Extensions(ExtensionsCmd::DeleteUserStore));
    assert_eq!(app.toast(), "Delete user data · pick a plugin first");
}

/// The plugin of QA-2700: a long id, a settings section, data in the
/// project scope and, per `unreadable`, an unreadable user store (else
/// data there too), on the Extensions tab at `w`×`h`.
pub(super) fn long_plugin(w: u16, h: u16, unreadable: Option<&str>) -> App {
    use crate::engine::plugin_settings::{SettingsRow, SettingsUpdate, StoreProblemRow, StoreRow};
    use hexe_core::plugin::StoreScope;
    const ID: &str = "script.pstorelongnamethatgoesonandonandonforever";
    let key = ID.replace('.', "-");
    let mut app = listed(
        w,
        h,
        vec![row(ID, "Long", "Rhai", "ENABLED", vec!["settings"], None)],
        0,
    );
    let field: hexe_core::field::FieldSpec = serde_json::from_value(serde_json::json!({
        "key": "verbose", "label": "Verbose", "kind": {"kind": "bool", "default": false}
    }))
    .unwrap();
    let store = |scope| StoreRow {
        plugin: ID.to_owned(),
        key: key.clone(),
        scope,
        keys: 12,
        bytes: 3482,
    };
    let mut stores = vec![store(StoreScope::Project)];
    let mut store_problems = Vec::new();
    match unreadable {
        Some(reason) => store_problems.push(StoreProblemRow {
            plugin: ID.to_owned(),
            key: key.clone(),
            scope: StoreScope::User,
            reason: reason.to_owned(),
        }),
        None => stores.push(store(StoreScope::User)),
    }
    let update = SettingsUpdate {
        sections: vec![SettingsRow {
            plugin: ID.to_owned(),
            name: "Long".to_owned(),
            key: key.clone(),
            title: "Long".to_owned(),
            fields: vec![field],
            project: Vec::new(),
            generation: 1,
            pending: None,
        }],
        stores,
        store_problems,
        project_open: true,
        ..SettingsUpdate::default()
    };
    app.notice(EngineNotice::PluginSettings(Box::new(update)));
    app.settle();
    app
}

/// Clicks every PC2 target of the detail pane: both delete buttons open
/// their confirm (no letter accelerator, the body wrapped, nothing cut),
/// then `open` shows the section in Settings.
fn click_every_stored_target(app: &mut App) {
    for (button, title) in [
        ("[ Delete project… ]", "Delete project data of"),
        ("[ Delete user… ]", "data of"),
    ] {
        let (x, y) = app.find_text(button);
        app.click(x + 3, y);
        let screen = app.screen();
        assert!(screen.contains(title), "{button}\n{screen}");
        // QA-2703: the spec's key line, and `y` is no accelerator.
        assert!(
            screen.contains("Tab, Enter delete · Esc cancels"),
            "{screen}"
        );
        app.keys("y");
        assert!(
            app.screen().contains(title),
            "y confirmed\n{}",
            app.screen()
        );
        // QA-2704: the body is wrapped to its end, not cut.
        assert!(
            screen.contains("undone.") || screen.contains("empty store."),
            "{screen}"
        );
        app.keys("esc");
        assert!(!app.screen().contains(title), "{}", app.screen());
    }
    let (x, y) = app.find_text("open");
    app.click(x + 1, y);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("[plugins.script-pstore"), "{screen}");
}

/// QA-2700, QA-2710: at 80×24 the long id wraps above the targets and
/// every target still answers its click; the stored line and the
/// buttons are laid out with the 9-cell hanging indent, buttons whole.
#[test]
fn stored_targets_answer_clicks_under_a_wrapped_id_at_80x24() {
    let mut app = long_plugin(80, 24, None);
    let screen = app.screen();
    assert!(screen.contains("[ Delete project… ]"), "{screen}");
    assert!(screen.contains("[ Delete user… ]"), "{screen}");
    assert_screen!(app, "extensions_stored_wrapped_80x24");
    click_every_stored_target(&mut app);
}

/// QA-2700, QA-2704: at 120×40 an unreadable user store makes the stored
/// line long; it wraps at ` · ` and the targets under it still answer.
#[test]
fn stored_targets_answer_clicks_under_an_unreadable_store_at_120x40() {
    let reason = "unknown format \"zzz-format-v9\" in the file";
    let mut app = long_plugin(120, 40, Some(reason));
    assert_screen!(app, "extensions_stored_unreadable_120x40");
    click_every_stored_target(&mut app);
}

/// QA-2709: another plugin's store file is never offered for deletion.
#[test]
fn another_plugins_store_file_is_not_offered_for_deletion() {
    let mut app = long_plugin(120, 40, Some("the file belongs to plugin \"script.kinds\""));
    app.act(Action::Extensions(ExtensionsCmd::DeleteUserStore));
    let screen = app.screen();
    assert!(!screen.contains("Delete unreadable"), "{screen}");
    assert!(
        app.toast().ends_with("another plugin's file · kept"),
        "{}",
        app.toast()
    );
}

/// PC3 review: the detail pane's command cursor gives the arrows and the
/// wheel back to the pane's scroll when it cannot move (up with no cursor,
/// or at either end), so the blocks under `commands` stay reachable.
#[test]
fn the_command_cursor_lets_the_detail_scroll_at_its_ends() {
    use crate::engine::plugin_commands::{CommandRow, CommandsUpdate};
    let mut ext = Extensions {
        plugins: vec![row(
            "acme",
            "Acme",
            "native",
            "ENABLED",
            vec!["command"],
            None,
        )],
        ..Extensions::default()
    };
    let cmd = |id: &str| CommandRow {
        plugin: "acme".to_owned(),
        id: id.to_owned(),
        title: id.to_owned(),
        hint: String::new(),
        key: None,
        generation: 1,
        fault: None,
        loading: false,
    };
    ext.commands = CommandsUpdate {
        commands: vec![cmd("a"), cmd("b")],
        refused: Vec::new(),
    };
    assert!(!ext.move_cmd_cursor(-1), "up with no cursor scrolls");
    assert_eq!(ext.cmd_cursor, None);
    assert!(ext.move_cmd_cursor(1));
    assert_eq!(ext.cmd_cursor, Some(0));
    assert!(!ext.move_cmd_cursor(-1), "up at the first command scrolls");
    assert!(ext.move_cmd_cursor(1));
    assert_eq!(ext.cmd_cursor, Some(1));
    assert!(!ext.move_cmd_cursor(1), "down at the last command scrolls");
    assert_eq!(ext.cmd_cursor, Some(1));
}

/// A plugin with 16 commands, four refused (three rows and `+1 more
/// refused`) and a refused view, so the `views` block sits far below the
/// command rows: the PC3 review U1 case.
pub(super) fn crowded(w: u16, h: u16) -> App {
    use crate::engine::plugin_commands::{CommandRow, CommandsUpdate, RefusedCommandRow};
    let mut ext = Extensions {
        plugins: vec![row(
            "acme",
            "Acme",
            "native",
            "ENABLED",
            vec!["command", "view"],
            None,
        )],
        ..Extensions::default()
    };
    ext.commands = CommandsUpdate {
        commands: (0..16)
            .map(|n| CommandRow {
                plugin: "acme".to_owned(),
                id: format!("c{n}"),
                title: format!("Command {n}"),
                hint: String::new(),
                key: None,
                generation: 1,
                fault: None,
                loading: false,
            })
            .collect(),
        refused: (16..20)
            .map(|n| RefusedCommandRow {
                plugin: "acme".to_owned(),
                id: format!("c{n}"),
                reason: "too many commands (16 per plugin)".to_owned(),
            })
            .collect(),
    };
    ext.refused = vec![crate::engine::plugin_views::RefusedRow {
        plugin: "acme".to_owned(),
        view: "notes".to_owned(),
        reason: "no panes".to_owned(),
    }];
    let mut app = App::sized(w, h);
    app.install(Box::new(ext));
    app.act(Action::SelectTab(ToolId::Extensions.tab()));
    app.settle();
    app
}

/// The detail pane's text, line by line (right of the separator).
fn detail_lines(app: &App) -> Vec<String> {
    app.screen()
        .lines()
        // The lens draws one separator between the list and the detail;
        // its one-column form (below 80 cells) draws the detail alone. The
        // detail's scroll bar (A3) is the last column; it is not text.
        .map(|l| l.trim_end_matches(['│', '█', ' ']))
        .map(|l| l.split_once('│').map_or(l, |(_, detail)| detail).to_owned())
        .collect()
}

/// True when the screen shows command row `id` (`◇ c3 `).
fn shows_row(app: &App, id: &str) -> bool {
    let row = format!("◇ {id} ");
    detail_lines(app).iter().any(|l| l.contains(&row))
}

/// PC3 review U1: with 16 commands and refused rows the blocks under
/// `commands` are reachable by keyboard (the arrows walk the rows, then
/// scroll) and the pane scrolls to keep the cursor row on screen.
#[test]
fn views_stay_reachable_by_keyboard_past_sixteen_commands() {
    for (w, h) in [(80, 24), (120, 40), (60, 16)] {
        let mut app = crowded(w, h);
        if h < 40 {
            assert!(!app.screen().contains("views"), "{}", app.screen());
        }
        app.act(Action::FocusNext);
        for n in 0..16 {
            app.keys("down");
            assert!(
                shows_row(&app, &format!("c{n}")),
                "cursor row c{n} on screen at {w}x{h}:\n{}",
                app.screen()
            );
        }
        // Past the last command the arrows scroll the pane.
        for _ in 0..60 {
            if app.screen().contains("views") {
                break;
            }
            app.keys("down");
        }
        let screen = app.screen();
        assert!(screen.contains("views"), "{w}x{h}:\n{screen}");
        // Up walks back over the rows; the pane follows the cursor.
        for n in (0..15).rev() {
            app.keys("up");
            assert!(
                shows_row(&app, &format!("c{n}")),
                "cursor row c{n} after up at {w}x{h}:\n{}",
                app.screen()
            );
        }
    }
}

/// PC3 review U1: the wheel always scrolls the detail pane, never the
/// command cursor, and stops with the last line at the bottom.
#[test]
fn the_wheel_scrolls_the_detail_past_the_commands_and_never_moves_the_cursor() {
    let mut app = crowded(80, 24);
    app.act(Action::FocusNext);
    app.keys("down down");
    let (x, y) = app.pane(DETAIL);
    app.wheel(x, y, 30);
    let screen = app.screen();
    assert!(screen.contains("views"), "{screen}");
    assert!(screen.contains("+1 more refused"), "{screen}");
    // The scroll stops at the end.
    let bottom = detail_lines(&app);
    app.wheel(x, y, 30);
    assert_eq!(detail_lines(&app), bottom, "no scrolling into the void");
    // The cursor stayed on `c1`: a key moves it to `c0` and brings its
    // row back on screen.
    assert!(!shows_row(&app, "c0"), "{}", app.screen());
    app.keys("up");
    assert!(shows_row(&app, "c0"), "{}", app.screen());
    // The wheel back up reaches the top.
    app.wheel(x, y, 30);
    app.wheel(x, y, -60);
    assert!(app.screen().contains("id       acme"), "{}", app.screen());
}

/// PC3 review U2: the cursor row is drawn in the `selection` style, one
/// row only, across the pane.
#[test]
fn the_cursor_row_is_drawn_selected() {
    use ratatui::style::Modifier;
    let mut app = crowded(120, 40);
    app.act(Action::FocusNext);
    app.keys("down down");
    let sel = app.state.theme.selected();
    let buf = app.buffer().clone();
    let is_sel = |c: &ratatui::buffer::Cell| match sel.bg {
        Some(bg) => c.bg == bg,
        None => c.modifier.contains(Modifier::REVERSED),
    };
    let text = |y: u16| -> String {
        (0..buf.area.width)
            .filter_map(|x| buf.cell((x, y)).map(|c| c.symbol().to_owned()))
            .collect()
    };
    let rows: Vec<u16> = (0..buf.area.height)
        .filter(|y| {
            text(*y).contains("◇ c")
                && (0..buf.area.width).any(|x| {
                    buf.cell((x, *y))
                        .is_some_and(|c| c.symbol() == "◇" && is_sel(c))
                })
        })
        .collect();
    assert_eq!(rows.len(), 1, "{}", app.screen());
    assert!(text(rows[0]).contains("◇ c1 "), "{}", text(rows[0]));
    insta::assert_snapshot!("pc3_extensions_cursor_styled", app.styled());
}

/// Playtest A3: the scroll bar of pane `pane`.
fn a3_bar(app: &App, pane: usize) -> Option<(Rect, crate::hit::ScrollBar)> {
    app.hits()
        .regions()
        .iter()
        .rev()
        .find_map(|(r, t)| match t {
            HitTarget::ScrollBar(b)
                if matches!(b.owner, crate::hit::ScrollOwner::Pane { pane: p, .. } if p == pane) =>
            {
                Some((*r, **b))
            }
            _ => None,
        })
}

fn a3_thumb(track: Rect, b: &crate::hit::ScrollBar) -> (u16, u16) {
    let t = crate::ui::kit::scrollbar::thumb(track.height, b.total, b.view, b.offset)
        .unwrap_or_else(|| panic!("no thumb for {b:?}"));
    (track.x, track.y + t.pos)
}

/// Playtest A3 "everywhere": a long plugin list has a bar; as its view
/// follows the selection, a drag moves the selection with it.
#[test]
fn a_long_plugin_list_has_a_bar_that_moves_the_selection() {
    let rows: Vec<PluginRow> = (0..40)
        .map(|n| {
            row(
                &format!("plugin-{n}"),
                &format!("Plugin number {n} with a long name"),
                "native",
                "ENABLED",
                vec!["command"],
                None,
            )
        })
        .collect();
    let mut app = listed(80, 24, rows.clone(), 0);
    let (track, b) = a3_bar(&app, LIST).unwrap_or_else(|| panic!("no bar:\n{}", app.screen()));
    assert_eq!((b.total, b.offset), (40, 0));
    assert_screen!(app, "a3_extensions_list_bar");
    app.drag(a3_thumb(track, &b), (track.x, track.bottom() + 3));
    let (_, end) = a3_bar(&app, LIST).unwrap_or_else(|| panic!("no bar"));
    assert_eq!(end.offset + end.view, end.total, "the last page");
    assert!(app.screen().contains("plugin-39"), "{}", app.screen());
    let wide = listed(140, 40, rows, 0);
    assert!(a3_bar(&wide, LIST).is_some());
}

/// Playtest A3 "everywhere": a detail taller than its pane gives the bar
/// its last column; a drag to the end shows the last lines.
#[test]
fn a_long_detail_has_a_bar_and_drags_to_its_end() {
    let mut app = crowded(80, 24);
    let (track, b) = a3_bar(&app, DETAIL).unwrap_or_else(|| panic!("no bar:\n{}", app.screen()));
    assert_eq!(b.offset, 0);
    assert_screen!(app, "a3_extensions_detail_bar");
    app.drag(a3_thumb(track, &b), (track.x, track.bottom() + 3));
    let (_, end) = a3_bar(&app, DETAIL).unwrap_or_else(|| panic!("no bar"));
    assert_eq!(end.offset + end.view, end.total, "the last screenful");
    let wide = crowded(140, 40);
    if let Some((_, w)) = a3_bar(&wide, DETAIL) {
        assert!(w.total > w.view);
    }
    assert_screen!(wide, "a3_extensions_detail_bar");
}
