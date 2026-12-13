//! TV5: the plugin lifecycle from the Extensions tab and from the palette
//! on a plugin tab (load, disable, enable, reload, unload: no restart),
//! the error pane's reload, the waiting state, and a plugin that never
//! leaves `register`. All through a real engine, by keys and by mouse.

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use hexe_core::plugin::view::{
    ActionDecl, PaneDecl, PaneKind, PaneModel, StyledLine, ViewEvent, ViewId, ViewModel,
    ViewProvider, ViewResponse, ViewSpec,
};
use hexe_core::plugin::{self, Plugin, PluginError, PluginMeta, Registrar};

use crate::action::Action;
use crate::testkit::{App, RealEngine};
use crate::tools::tab::{TabId, TabKey};
use crate::tools::ToolId;

const DEMO: &str = "hexe.demo";

fn demo_key() -> TabKey {
    TabKey::plugin(DEMO, "hosts").unwrap()
}

fn demo_tab(app: &App) -> Option<TabId> {
    app.state.tools.by_key(&demo_key())
}

async fn wait_until(app: &mut App, rig: &mut RealEngine, what: &str, ready: impl Fn(&App) -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        app.pump(rig, Duration::from_millis(30)).await;
        if ready(app) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "never: {what}\n{}",
            app.screen()
        );
    }
}

/// An app on the Extensions tab of a fresh engine with nothing loaded.
async fn started(lens: bool) -> (RealEngine, App) {
    let rig = RealEngine::start().await;
    let mut app = App::sized(160, 40);
    if lens {
        app.lens();
    } else {
        // ST0.b: classic-only, delete with the classic shell (the classic half).
        app.classic();
    }
    app.attach(&rig);
    app.act(Action::SelectTab(ToolId::Extensions.tab()));
    (rig, app)
}

/// Runs the palette row titled `title` by keyboard.
fn palette(app: &mut App, title: &str) {
    app.keys("ctrl+shift+p");
    app.type_text(title);
    app.keys("enter");
}

/// The id of the plugin the Extensions tab has selected.
fn selected_plugin(app: &App) -> Option<String> {
    let ext = app.state.tools.view(ToolId::Extensions.tab())?;
    let ext = ext
        .as_any()?
        .downcast_ref::<crate::tools::extensions::Extensions>()?;
    ext.selected_row().map(|r| r.id.clone())
}

#[tokio::test]
async fn extensions_loads_disables_enables_reloads_and_unloads_by_key_and_mouse() {
    for lens in [false, true] {
        let (mut rig, mut app) = started(lens).await;
        assert_eq!(app.state.tools.plugin_tabs(), 0);

        // Load (`l`): the tab appears, in this session.
        app.keys("l");
        wait_until(&mut app, &mut rig, "the demo tab", |a| {
            demo_tab(a).is_some()
        })
        .await;
        let first = demo_tab(&app).unwrap();
        assert_eq!(app.active(), ToolId::Extensions, "no focus is stolen");
        assert_eq!(selected_plugin(&app).as_deref(), Some(DEMO));

        // Disable (`d`): the tab goes; the user was elsewhere, so no toast
        // about a closed tab.
        let toasts = app.toasts_shown();
        app.keys("d");
        wait_until(&mut app, &mut rig, "the tab gone", |a| {
            demo_tab(a).is_none()
        })
        .await;
        wait_until(&mut app, &mut rig, "the DISABLED row", |a| {
            a.screen().contains("DISABLED")
        })
        .await;
        assert_eq!(app.toasts_shown(), toasts, "{}", app.toast());

        // Enable (`e`): it is back, as a new tab (a slot is never reused).
        app.keys("e");
        wait_until(&mut app, &mut rig, "the tab back", |a| {
            demo_tab(a).is_some()
        })
        .await;
        let second = demo_tab(&app).unwrap();
        assert_ne!(first, second);
        assert!(app.state.tools.get(first).is_none());

        // Reload (`r`): the view registers again, so the tab is made anew
        // under the same key.
        app.keys("r");
        wait_until(&mut app, &mut rig, "a new tab after the reload", |a| {
            demo_tab(a).is_some_and(|id| id != second)
        })
        .await;
        assert!(app.state.tools.get(second).is_none());

        // Unload, by mouse: the row's context menu.
        let (x, y) = app.find_text("Demo");
        app.right_click(x, y);
        let (mx, my) = app.find_text("Unload plugin");
        app.click(mx, my);
        wait_until(&mut app, &mut rig, "the tab gone for good", |a| {
            demo_tab(a).is_none()
        })
        .await;
        wait_until(&mut app, &mut rig, "the row gone", |a| {
            selected_plugin(a).as_deref() != Some(DEMO)
        })
        .await;
        assert_eq!(app.active(), ToolId::Extensions);
        assert!(!app.screen().contains("not available yet"));

        // Load again, by mouse: the row menu's first entry.
        let (x, y) = app.find_text("Demo (Rhai)");
        app.right_click(x, y);
        let (mx, my) = app.find_text("Load plugins");
        app.click(mx, my);
        wait_until(&mut app, &mut rig, "the tab once more", |a| {
            demo_tab(a).is_some()
        })
        .await;
        rig.shutdown(Duration::from_secs(5)).await;
    }
}

#[tokio::test]
async fn the_palette_on_a_plugin_tab_acts_on_the_plugin_that_owns_it() {
    for lens in [false, true] {
        let (mut rig, mut app) = started(lens).await;
        // Load from the palette (QA-2541: every row answered `not
        // available yet` outside Extensions).
        app.act(Action::SelectTab(ToolId::Proxy.tab()));
        palette(&mut app, "Load plugins");
        assert_eq!(app.active(), ToolId::Proxy, "loading moves nobody");
        wait_until(&mut app, &mut rig, "the demo tab", |a| {
            demo_tab(a).is_some()
        })
        .await;
        // Extensions has another plugin selected: the commands below must
        // not land on it.
        app.act(Action::SelectTab(ToolId::Extensions.tab()));
        app.keys("down");
        assert_eq!(selected_plugin(&app).as_deref(), Some("hexe.demo.rhai"));

        // Disable, from the demo's own tab.
        let tab = demo_tab(&app).unwrap();
        app.act(Action::SelectTab(tab));
        assert_eq!(app.active_tab(), tab);
        palette(&mut app, "Disable plugin");
        wait_until(&mut app, &mut rig, "the tab closed", |a| {
            demo_tab(a).is_none()
        })
        .await;
        // The active tab went: Extensions has the focus, on that plugin's
        // row, and a toast says what happened.
        assert_eq!(app.active(), ToolId::Extensions);
        assert_eq!(selected_plugin(&app).as_deref(), Some(DEMO));
        assert_eq!(app.toast(), "◇ hexe.demo: disabled · its tab closed");
        wait_until(&mut app, &mut rig, "the rows", |a| {
            a.screen().contains("DISABLED")
        })
        .await;
        // The other plugin was not touched.
        let screen = app.screen();
        assert!(screen.contains("○ DISABLED Demo  "), "{screen}");
        assert!(screen.contains("● ENABLED  Demo (Rhai)"), "{screen}");

        // Enable it again from the palette: Extensions is where the row
        // is, and it is selected.
        palette(&mut app, "Enable plugin");
        wait_until(&mut app, &mut rig, "the tab back", |a| {
            demo_tab(a).is_some()
        })
        .await;

        // Reload, from the tab: a new tab under the same key keeps the
        // focus, and nothing says `closed`.
        let tab = demo_tab(&app).unwrap();
        app.act(Action::SelectTab(tab));
        let toasts = app.toasts_shown();
        palette(&mut app, "Reload plugin");
        wait_until(&mut app, &mut rig, "the reloaded tab", |a| {
            demo_tab(a).is_some_and(|id| id != tab)
        })
        .await;
        let again = demo_tab(&app).unwrap();
        assert_eq!(app.active_tab(), again, "focus follows the tab");
        assert_eq!(app.toasts_shown(), toasts, "{}", app.toast());
        // `Reload this plugin` (the error pane's action) does the same.
        palette(&mut app, "Reload this plugin");
        assert_eq!(app.toast(), "◇ hexe.demo: reloading…");
        wait_until(&mut app, &mut rig, "the tab reloaded again", |a| {
            demo_tab(a).is_some_and(|id| id != again)
        })
        .await;
        assert_eq!(Some(app.active_tab()), demo_tab(&app));

        // Unload, from the tab.
        palette(&mut app, "Unload plugin");
        wait_until(&mut app, &mut rig, "the tab unloaded", |a| {
            demo_tab(a).is_none()
        })
        .await;
        assert_eq!(app.active(), ToolId::Extensions);
        assert_eq!(app.toast(), "◇ hexe.demo: unloaded · its tab closed");
        wait_until(&mut app, &mut rig, "the row gone", |a| {
            !a.screen().contains("hexe.demo ") && selected_plugin(a).as_deref() != Some(DEMO)
        })
        .await;
        assert!(!app.screen().contains("not available yet"));
        rig.shutdown(Duration::from_secs(5)).await;
    }
}

/// QA-2585: from a built-in tab other than Extensions a lifecycle row
/// has no plugin the user can see, so it runs on nothing: the user is
/// taken to Extensions and told to pick there. Run again there, it acts
/// on the row that is selected, and on that one only.
#[tokio::test]
async fn elsewhere_the_lifecycle_rows_go_to_extensions_and_wait_for_a_pick() {
    let (mut rig, mut app) = started(false).await;
    app.keys("l");
    wait_until(&mut app, &mut rig, "the demo tab", |a| {
        demo_tab(a).is_some()
    })
    .await;
    assert_eq!(selected_plugin(&app).as_deref(), Some(DEMO));
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    palette(&mut app, "Disable plugin");
    assert_eq!(app.active(), ToolId::Extensions);
    assert_eq!(app.toast(), "Disable plugin: select a plugin here first");
    assert_eq!(selected_plugin(&app).as_deref(), Some(DEMO), "untouched");
    // Nothing was asked of the engine: a fresh list (answered after
    // anything asked before it) still has every plugin enabled.
    let listed = rig.engine.handle().plugins().list();
    let rows = match rig
        .wait_for("the list", |n| {
            matches!(n, crate::engine::EngineNotice::Plugins { request, .. } if *request == listed)
        })
        .await
    {
        crate::engine::EngineNotice::Plugins {
            result: Ok(crate::engine::plugins::PluginsReply::List(rows)),
            ..
        } => rows,
        other => panic!("{other:?}"),
    };
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|r| r.state == "ENABLED"), "{rows:?}");
    assert!(demo_tab(&app).is_some());

    // Now the row is on screen: the same command acts on it.
    palette(&mut app, "Disable plugin");
    wait_until(&mut app, &mut rig, "the tab gone", |a| {
        demo_tab(a).is_none()
    })
    .await;
    wait_until(&mut app, &mut rig, "the DISABLED row", |a| {
        a.screen().contains("○ DISABLED Demo  ")
    })
    .await;
    assert!(app.screen().contains("● ENABLED  Demo (Rhai)"));
    assert!(!app.screen().contains("not available yet"));
    rig.shutdown(Duration::from_secs(5)).await;
}

/// A gate a test opens: `0` is "the plugin is in the call", `1` is "go on".
type Gate = Arc<(Mutex<(bool, bool)>, Condvar)>;

fn new_gate() -> Gate {
    Arc::new((Mutex::new((false, false)), Condvar::new()))
}

/// Says the plugin is in its call and waits until the test opens the gate
/// (bounded, so a failing test still ends).
fn hold_at(gate: &Gate) {
    let (lock, cv) = &**gate;
    let mut g = lock.lock().unwrap();
    g.0 = true;
    cv.notify_all();
    let _g = cv
        .wait_timeout_while(g, Duration::from_secs(120), |g| !g.1)
        .unwrap();
}

/// Waits (bounded) until the plugin is in its call.
fn entered(gate: &Gate) {
    let (lock, cv) = &**gate;
    let g = lock.lock().unwrap();
    let (g, timeout) = cv
        .wait_timeout_while(g, Duration::from_secs(60), |g| !g.0)
        .unwrap();
    assert!(!timeout.timed_out() && g.0, "the plugin was never called");
}

fn open(gate: &Gate) {
    let (lock, cv) = &**gate;
    lock.lock().unwrap().1 = true;
    cv.notify_all();
}

const HELD: &str = "test.held";

/// A plugin whose one action does not answer until the test lets it
/// (QA-2584: the waiting state is looked at for as long as the test
/// needs, not for a window of some hundred milliseconds).
struct Held {
    gate: Gate,
}

impl Plugin for Held {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: HELD.to_owned(),
            name: "Held".to_owned(),
            version: "1".to_owned(),
            api_version: plugin::API_VERSION,
            description: String::new(),
        }
    }

    fn register(&self, r: &Registrar<'_>) -> Result<(), PluginError> {
        r.view(Arc::new(HeldView {
            gate: self.gate.clone(),
        }))?;
        Ok(())
    }
}

struct HeldView {
    gate: Gate,
}

fn held_model(rev: u64, last: &str) -> ViewModel {
    let mut m = ViewModel::new(
        rev,
        vec![PaneModel::text(vec![StyledLine::plain(format!(
            "last: {last}"
        ))])],
    );
    m.actions = vec![ActionDecl::new("hold", "Hold")];
    m
}

impl ViewProvider for HeldView {
    fn view_specs(&self) -> Vec<ViewSpec> {
        vec![ViewSpec::new(
            ViewId::new("v").unwrap(),
            "Held view",
            vec![PaneDecl::new("Pane", PaneKind::Text)],
        )]
    }

    fn view_model(&self, _view: &ViewId) -> ViewModel {
        held_model(1, "nothing yet")
    }

    fn on_view_event(&self, _view: &ViewId, event: ViewEvent) -> ViewResponse {
        if !matches!(event, ViewEvent::Invoke { .. }) {
            return ViewResponse::default();
        }
        hold_at(&self.gate);
        ViewResponse::model(held_model(2, "answered late"))
    }
}

/// The waiting state shows for as long as the plugin is silent and ends
/// when it answers. The plugin answers when the test says so, so nothing
/// here depends on how fast the machine is (QA-2584).
#[tokio::test]
async fn the_waiting_state_shows_while_a_plugin_is_silent_and_ends_when_it_answers() {
    for lens in [false, true] {
        let (mut rig, mut app) = started(lens).await;
        let gate = new_gate();
        rig.engine
            .handle()
            .plugins()
            .load_plugin(Arc::new(Held { gate: gate.clone() }));
        let key = TabKey::plugin(HELD, "v").unwrap();
        wait_until(&mut app, &mut rig, "the held plugin's tab", |a| {
            a.state.tools.by_key(&key).is_some()
        })
        .await;
        let tab = app.state.tools.by_key(&key).unwrap();
        app.act(Action::SelectTab(tab));
        app.wait_for_screen(&mut rig, "[ Hold ]").await;
        app.wait_for_screen(&mut rig, "last: nothing yet").await;

        // The plugin is in the call and stays there.
        let (x, y) = app.find_text("[ Hold ]");
        app.click(x + 2, y);
        entered(&gate);
        // Waiting: the last model stays, the strip says who is silent.
        // (Shown once the plugin has been silent for 2 s; it stays
        // silent until the gate opens, however long this takes.)
        app.wait_for_screen(&mut rig, "waiting for test.held").await;
        let screen = app.screen();
        assert!(screen.contains("stale"), "{screen}");
        assert!(screen.contains("last: nothing yet"), "{screen}");
        // It ends when the plugin answers.
        open(&gate);
        app.wait_for_screen(&mut rig, "last: answered late").await;
        wait_until(&mut app, &mut rig, "the notice gone", |a| {
            !a.screen().contains("waiting for")
        })
        .await;
        assert!(!app.screen().contains("stale"), "{}", app.screen());
        rig.shutdown(Duration::from_secs(5)).await;
    }
}

#[tokio::test]
async fn the_error_pane_reloads_the_plugin_that_failed() {
    use plugin::faulty::{faulty_demo_plugin_with, FAULTY_ID, FAULTY_VIEW_ID};
    for lens in [false, true] {
        let (mut rig, mut app) = started(lens).await;
        // The misbehaving demo; its stalls are not run here.
        rig.engine
            .handle()
            .plugins()
            .load_plugin(faulty_demo_plugin_with(
                Duration::from_millis(1),
                Duration::from_millis(1),
            ));
        let key = TabKey::plugin(FAULTY_ID, FAULTY_VIEW_ID).unwrap();
        wait_until(&mut app, &mut rig, "the faulty demo's tab", |a| {
            a.state.tools.by_key(&key).is_some()
        })
        .await;
        let tab = app.state.tools.by_key(&key).unwrap();
        app.act(Action::SelectTab(tab));
        app.wait_for_screen(&mut rig, "[ Fail now ]").await;
        // It says what it is (UX review TV5 #4).
        let screen = app.screen();
        assert!(screen.contains("Fault states · test aid"), "{screen}");
        assert!(
            screen.contains("Test aid · panics and stalls on purpose"),
            "{screen}"
        );

        // The error pane: the plugin panics on request.
        let (x, y) = app.find_text("[ Fail now ]");
        app.click(x + 2, y);
        app.wait_for_screen(&mut rig, "hexe.demo.faulty failed")
            .await;
        let screen = app.screen();
        assert!(screen.contains("demo fault: Fail now was run"), "{screen}");
        assert!(screen.contains("[ Reload plugin ]"), "{screen}");
        assert_eq!(app.active_tab(), tab, "the tab stays to show why");

        // Its button reloads the owning plugin; the tab comes back with
        // its view, and keeps the focus.
        let (x, y) = app.find_text("[ Reload plugin ]");
        app.click(x + 2, y);
        wait_until(&mut app, &mut rig, "the reloaded tab", |a| {
            a.state.tools.by_key(&key).is_some_and(|id| id != tab)
        })
        .await;
        app.wait_for_screen(&mut rig, "[ Fail now ]").await;
        assert_eq!(Some(app.active_tab()), app.state.tools.by_key(&key));
        assert!(!app.screen().contains("failed"), "{}", app.screen());
        rig.shutdown(Duration::from_secs(5)).await;
    }
}

/// A plugin whose `register` waits until the test lets it go.
struct Stuck {
    gate: Gate,
}

impl Plugin for Stuck {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "test.stuck".to_owned(),
            name: "Stuck".to_owned(),
            version: "1".to_owned(),
            api_version: plugin::API_VERSION,
            description: String::new(),
        }
    }

    fn register(&self, _r: &Registrar<'_>) -> Result<(), PluginError> {
        hold_at(&self.gate);
        Ok(())
    }
}

#[tokio::test]
async fn a_plugin_stuck_in_register_reads_loading_and_hangs_nothing() {
    let (mut rig, mut app) = started(false).await;
    app.keys("l");
    wait_until(&mut app, &mut rig, "the demo tab", |a| {
        demo_tab(a).is_some()
    })
    .await;
    let gate = new_gate();
    let stuck: Arc<dyn Plugin> = Arc::new(Stuck { gate: gate.clone() });
    // Gone once the load thread has finished with it (`finish` ran and
    // dropped what the plugin registered) and the host does not keep it.
    let alive = Arc::downgrade(&stuck);
    rig.engine.handle().plugins().load_plugin(stuck);
    // Not asked for: its row, saying what it is doing.
    app.wait_for_screen(&mut rig, "LOADING").await;
    assert!(app.screen().contains("Stuck"), "{}", app.screen());

    // The other plugin is disabled and enabled meanwhile, at once.
    assert_eq!(selected_plugin(&app).as_deref(), Some(DEMO));
    let started_at = std::time::Instant::now();
    app.keys("d");
    wait_until(&mut app, &mut rig, "the demo tab gone", |a| {
        demo_tab(a).is_none()
    })
    .await;
    app.keys("e");
    wait_until(&mut app, &mut rig, "the demo tab back", |a| {
        demo_tab(a).is_some()
    })
    .await;
    assert!(started_at.elapsed() < Duration::from_secs(20));

    // The stuck one: asked to stop, it says it is busy.
    app.keys("end");
    assert_eq!(selected_plugin(&app).as_deref(), Some("test.stuck"));
    app.keys("d");
    wait_until(&mut app, &mut rig, "the busy toast", |a| {
        a.toast().contains("busy")
    })
    .await;
    // Attributed like every toast about a plugin (UX review TV5 #1).
    assert_eq!(app.toast(), "◇ test.stuck: busy · still starting");
    // Its menu says the same before anything is asked.
    let (x, y) = app.find_text("Stuck");
    app.right_click(x, y);
    assert!(app.screen().contains("still starting"), "{}", app.screen());
    app.keys("esc");
    // Unload takes it off the list, though `register` has not returned.
    app.keys("x");
    wait_until(&mut app, &mut rig, "the row gone", |a| {
        !a.screen().contains("LOADING")
    })
    .await;
    // `register` returns now. Wait for the late `finish` itself, not
    // for some time to pass (QA-2584): the load thread drops the plugin
    // when it is done with it, and the host, which forgot it, holds none.
    assert!(alive.upgrade().is_some(), "still held by its `register`");
    open(&gate);
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while alive.strong_count() > 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "the late register never finished"
        );
        app.pump(&mut rig, Duration::from_millis(10)).await;
    }
    // A list asked for now is answered after that `finish`: the plugin
    // stays unloaded, in the engine and on screen.
    let listed = rig.engine.handle().plugins().list();
    let rows = match rig
        .wait_for("the list after the late finish", |n| {
            matches!(n, crate::engine::EngineNotice::Plugins { request, .. } if *request == listed)
        })
        .await
    {
        crate::engine::EngineNotice::Plugins {
            result: Ok(crate::engine::plugins::PluginsReply::List(rows)),
            ..
        } => rows,
        other => panic!("{other:?}"),
    };
    assert!(rows.iter().all(|r| r.id != "test.stuck"), "{rows:?}");
    app.notice(crate::engine::EngineNotice::PluginsChanged(rows))
        .settle();
    assert!(!app.screen().contains("Stuck"), "{}", app.screen());
    assert_eq!(app.state.tools.plugin_tabs(), 1, "only the demo's tab");
    rig.shutdown(Duration::from_secs(5)).await;
}

/// The Extensions list as it stands: each plugin's id and state, in order.
fn listed(app: &App) -> Vec<(String, &'static str)> {
    app.state
        .tools
        .view(ToolId::Extensions.tab())
        .and_then(|t| t.as_any())
        .and_then(|t| t.downcast_ref::<crate::tools::extensions::Extensions>())
        .map(|ext| {
            ext.plugins()
                .iter()
                .map(|r| (r.id.clone(), r.state))
                .collect()
        })
        .unwrap_or_default()
}

fn ids(app: &App) -> Vec<String> {
    listed(app).into_iter().map(|(id, _)| id).collect()
}

fn state_of(app: &App, id: &str) -> Option<&'static str> {
    listed(app)
        .into_iter()
        .find(|(i, _)| i == id)
        .map(|(_, s)| s)
}

/// QA-2591: the selection is the plugin, through every lifecycle step. A
/// reloaded, disabled, enabled or re-loaded plugin keeps its place in the
/// list; the selected plugin stays selected, and the next key (and the
/// row menu) acts on it; when it is unloaded the selection lands on the
/// row that took its place and the detail pane shows that row.
#[tokio::test]
async fn the_selection_stays_on_its_plugin_through_reload_unload_and_load() {
    const RHAI: &str = "hexe.demo.rhai";
    for lens in [false, true] {
        let (mut rig, mut app) = started(lens).await;
        // One plugin first, so the demo (whose tab shows each step has
        // happened) is the middle row: [held, demo, rhai, rhai http].
        rig.engine
            .handle()
            .plugins()
            .load_plugin(Arc::new(Held { gate: new_gate() }));
        wait_until(&mut app, &mut rig, "the first plugin's row", |a| {
            state_of(a, HELD) == Some("ENABLED")
        })
        .await;
        app.keys("l");
        wait_until(&mut app, &mut rig, "the demo tab", |a| {
            demo_tab(a).is_some()
        })
        .await;
        wait_until(&mut app, &mut rig, "four enabled rows", |a| {
            let rows = listed(a);
            rows.len() == 4 && rows.iter().all(|(_, s)| *s == "ENABLED")
        })
        .await;
        let order = ids(&app);
        assert_eq!(order[..3], [HELD, DEMO, RHAI]);
        assert_eq!(selected_plugin(&app).as_deref(), Some(HELD));
        app.keys("down");
        assert_eq!(selected_plugin(&app).as_deref(), Some(DEMO));

        // Reload: the same row, still selected.
        let first = demo_tab(&app).unwrap();
        app.keys("r");
        wait_until(&mut app, &mut rig, "a new tab after the reload", |a| {
            demo_tab(a).is_some_and(|id| id != first) && state_of(a, DEMO) == Some("ENABLED")
        })
        .await;
        assert_eq!(ids(&app), order, "a reloaded plugin keeps its place");
        assert_eq!(selected_plugin(&app).as_deref(), Some(DEMO));
        // The next key acts on it, and on nothing else.
        app.keys("d");
        wait_until(&mut app, &mut rig, "the demo disabled", |a| {
            demo_tab(a).is_none() && state_of(a, DEMO) == Some("DISABLED")
        })
        .await;
        let off: Vec<String> = listed(&app)
            .into_iter()
            .filter(|(_, s)| *s != "ENABLED")
            .map(|(id, _)| id)
            .collect();
        assert_eq!(off, [DEMO]);
        assert_eq!(ids(&app), order);
        app.keys("e");
        wait_until(&mut app, &mut rig, "the demo enabled again", |a| {
            demo_tab(a).is_some() && state_of(a, DEMO) == Some("ENABLED")
        })
        .await;
        assert_eq!(ids(&app), order, "an enabled plugin keeps its place");
        assert_eq!(selected_plugin(&app).as_deref(), Some(DEMO));

        // Unload: the row below takes its place and the selection.
        app.act(Action::Extensions(
            crate::tools::extensions::actions::ExtensionsCmd::Unload,
        ));
        wait_until(&mut app, &mut rig, "the demo's row gone", |a| {
            !ids(a).iter().any(|id| id == DEMO)
        })
        .await;
        assert_eq!(selected_plugin(&app).as_deref(), Some(RHAI));
        // The detail pane is that row's.
        let screen = app.screen();
        assert!(
            screen
                .lines()
                .any(|l| l.contains("id") && l.contains(RHAI) && !l.contains("rhai_http")),
            "{screen}"
        );
        // The row menu (by keyboard) and the keys agree on the target.
        app.act(Action::ContextMenu);
        let (mx, my) = app.find_text("Disable plugin");
        app.click(mx, my);
        wait_until(&mut app, &mut rig, "the neighbour disabled", |a| {
            state_of(a, RHAI) == Some("DISABLED")
        })
        .await;
        let off: Vec<String> = listed(&app)
            .into_iter()
            .filter(|(_, s)| *s != "ENABLED")
            .map(|(id, _)| id)
            .collect();
        assert_eq!(off, [RHAI]);

        // Load again: the demo is back in its place, and the selection
        // has not moved off the plugin it was on.
        app.keys("l");
        wait_until(&mut app, &mut rig, "the demo back", |a| {
            demo_tab(a).is_some() && state_of(a, DEMO) == Some("ENABLED")
        })
        .await;
        assert_eq!(ids(&app), order, "a re-loaded plugin takes its old place");
        assert_eq!(selected_plugin(&app).as_deref(), Some(RHAI));
        app.keys("e");
        wait_until(&mut app, &mut rig, "the neighbour enabled", |a| {
            state_of(a, RHAI) == Some("ENABLED")
        })
        .await;
        assert_eq!(state_of(&app, DEMO), Some("ENABLED"));
        rig.shutdown(Duration::from_secs(5)).await;
    }
}
