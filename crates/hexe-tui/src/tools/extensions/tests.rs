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
    }
}

fn sample_rows() -> Vec<PluginRow> {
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
fn listed(w: u16, h: u16, lens: bool, rows: Vec<PluginRow>, selected: usize) -> App {
    let mut ext = Extensions::default();
    {
        let mut cx = ToolCx::default();
        ext.on_engine(&list_notice(rows), &mut cx);
        ext.select(selected);
    }
    let mut app = App::sized(w, h);
    if lens {
        app.lens();
    }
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
    for lens in [false, true] {
        let shell = if lens { "lens" } else { "classic" };
        for (w, h) in [(60, 16), (90, 24)] {
            let mut app = listed(w, h, lens, loading_rows(), 3);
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
        let mut app = listed(90, 24, lens, loading_rows(), 0);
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
        let mut app = listed(90, 24, lens, loading_rows(), 1);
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
    }
    // No colour: the list and the menu, cell styles included.
    let mut app = listed(60, 16, false, loading_rows(), 3);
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
    let mut app = listed(60, 16, false, loading_rows(), 3);
    app.plain_glyphs();
    let screen = app.screen();
    assert!(screen.contains("~ LOADING"), "{screen}");
    assert!(!screen.contains('◌'), "{screen}");
    assert_screen!(app, "extensions_loading_row_plain");
}
