//! TV5: a `register` that runs outside the host, the misbehaving demo
//! plugins, and views declared by a Rhai script (shapes, faults, the
//! store, the shipped example).

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use crate::http::HttpMessage;

use super::faulty::{
    faulty_demo_plugin_with, slow_start_demo_plugin_with, ACTION_PANIC, ACTION_STALL, FAULTY_ID,
    FAULTY_VIEW_ID, SLOW_START_ID,
};
use super::rhai_bridge::{load_rhai, Budget, MAX_STATE_KEYS};
use super::view::{
    ActionId, PaneKind, PaneModel, StyleRole, Truncation, ViewEffect, ViewError, ViewEvent, ViewId,
    ViewModel, MAX_ROWS,
};
use super::{
    Plugin, PluginContext, PluginError, PluginHost, PluginMeta, PluginRegistry, PluginState,
    Registrar, Source, Surface, ViewCallError, API_VERSION,
};

const EXAMPLE: &str = include_str!("../../../../docs/examples/plugins/header-tally.rhai");

fn meta(id: &str) -> PluginMeta {
    PluginMeta {
        id: id.to_owned(),
        name: id.to_owned(),
        version: "1".to_owned(),
        api_version: API_VERSION,
        description: String::new(),
    }
}

/// A script under the usual limits but with time to spare: a busy machine
/// must not stop a call that is about something else.
fn script(id: &str, src: &str) -> Arc<dyn Plugin> {
    let budget = Budget {
        max_time: Duration::from_secs(20),
        ..Budget::default()
    };
    load_rhai(meta(id), src, budget).expect("the script compiles")
}

fn vid(s: &str) -> ViewId {
    ViewId::new(s).unwrap()
}

fn invoke(id: &str) -> ViewEvent {
    ViewEvent::Invoke {
        action: ActionId(id.to_owned()),
    }
}

/// A host over a fresh registry with `src` loaded as `script.t`.
fn loaded(src: &str) -> (PluginRegistry, PluginHost) {
    hosting(script("script.t", src))
}

fn hosting(plugin: Arc<dyn Plugin>) -> (PluginRegistry, PluginHost) {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(plugin).expect("the script loads");
    (registry, host)
}

/// A view `v` whose `view(id)` body is `body`.
fn with_model(body: &str) -> String {
    format!(
        r#"
fn views() {{ [#{{ id: "v", title: "V", panes: [#{{ title: "P", kind: "list" }}] }}] }}
fn view(id) {{ {body} }}
"#
    )
}

/// The fault text `view(id)` of `src` ends in.
fn model_fault(src: &str) -> String {
    model_fault_of(loaded(src))
}

fn model_fault_of((registry, mut host): (PluginRegistry, PluginHost)) -> String {
    let err = registry.view_model("script.t", &vid("v")).unwrap_err();
    let ViewCallError::Panicked(text) = err else {
        panic!("expected a contained fault, got {err:?}");
    };
    // The plugin is faulted, not gone, and nothing crashed.
    host.poll_faults();
    assert_eq!(host.state("script.t"), Some(PluginState::Faulted));
    assert_eq!(registry.faulted_views().len(), 1);
    text
}

// ---- register outside the host (QA-2534) ----------------------------------

/// A plugin whose `register` waits for the test.
struct Gated {
    gate: Arc<(Mutex<(bool, bool)>, Condvar)>,
}

impl Plugin for Gated {
    fn meta(&self) -> PluginMeta {
        meta("test.gated")
    }

    fn register(&self, _registrar: &Registrar<'_>) -> Result<(), PluginError> {
        let (lock, cv) = &*self.gate;
        let mut g = lock.lock().unwrap();
        g.0 = true;
        cv.notify_all();
        let (_g, timeout) = cv
            .wait_timeout_while(g, Duration::from_secs(20), |g| !g.1)
            .unwrap();
        assert!(!timeout.timed_out(), "the test never released register");
        Ok(())
    }
}

#[test]
fn a_plugin_in_register_is_loading_and_the_host_stays_free() {
    let host = Arc::new(Mutex::new(PluginHost::new(PluginRegistry::new())));
    let gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
    let pending = host
        .lock()
        .unwrap()
        .begin_load(Arc::new(Gated { gate: gate.clone() }))
        .unwrap();
    let runner = {
        let host = host.clone();
        std::thread::spawn(move || {
            // No lock is held while the plugin's code runs.
            let registered = pending.run();
            host.lock().unwrap().finish(pending, registered)
        })
    };
    {
        let (lock, cv) = &*gate;
        let (g, timeout) = cv
            .wait_timeout_while(lock.lock().unwrap(), Duration::from_secs(20), |g| !g.0)
            .unwrap();
        assert!(!timeout.timed_out() && g.0, "register never ran");
    }
    // The host answers while `register` has not returned.
    {
        let mut h = host.try_lock().expect("the host is not held");
        assert_eq!(h.state("test.gated"), Some(PluginState::Loading));
        assert_eq!(h.views().len(), 1);
        assert_eq!(h.views()[0].state, PluginState::Loading);
        assert!(h.is_busy("test.gated"));
        // Nothing but an unload is taken meanwhile.
        assert!(matches!(
            h.begin_enable("test.gated"),
            Err(PluginError::Busy(_))
        ));
        assert!(!h.disable("test.gated"));
        assert!(matches!(
            h.begin_load(Arc::new(Gated { gate: gate.clone() })),
            Err(PluginError::Busy(_))
        ));
        // Another plugin loads meanwhile.
        h.load(super::demo::demo_plugin()).unwrap();
        assert_eq!(h.state("hexe.demo"), Some(PluginState::Enabled));
    }
    {
        let (lock, cv) = &*gate;
        lock.lock().unwrap().1 = true;
        cv.notify_all();
    }
    runner.join().unwrap().unwrap();
    let h = host.lock().unwrap();
    assert_eq!(h.state("test.gated"), Some(PluginState::Enabled));
    assert!(!h.is_busy("test.gated"));
}

#[test]
fn unloading_a_plugin_that_is_still_registering_forgets_it() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    let pending = host
        .begin_load(faulty_demo_plugin_with(Duration::ZERO, Duration::ZERO))
        .unwrap();
    assert!(host.unload(FAULTY_ID));
    assert_eq!(host.state(FAULTY_ID), None);
    // `register` returns later: what it registered is dropped.
    let registered = pending.run();
    assert_eq!(registry.view_provider_count(), 1);
    host.finish(pending, registered).unwrap();
    assert_eq!(registry.view_provider_count(), 0);
    assert!(host.views().is_empty());
    // And the id is free again.
    host.load(faulty_demo_plugin_with(Duration::ZERO, Duration::ZERO))
        .unwrap();
    assert_eq!(host.state(FAULTY_ID), Some(PluginState::Enabled));
}

/// PC10: a second `run` handle of an unloaded plugin's ticket shares its
/// late payload but does not keep it alive past `finish`.
#[test]
fn a_held_duplicate_result_does_not_keep_an_unloaded_late_payload() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    let pending = host
        .begin_load(faulty_demo_plugin_with(Duration::ZERO, Duration::ZERO))
        .unwrap();
    assert!(host.unload(FAULTY_ID));
    let registered = pending.run();
    let duplicate = pending.run();
    assert_eq!(registry.view_provider_count(), 1);
    host.finish(pending, registered).unwrap();
    assert_eq!(registry.view_provider_count(), 0);
    drop(duplicate);
    assert_eq!(registry.view_provider_count(), 0);
    assert_eq!(host.state(FAULTY_ID), None);
}

#[test]
fn a_reload_registers_again_under_a_new_generation() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(super::demo::demo_plugin()).unwrap();
    let before = registry.views()[0].generation;
    let pending = host.begin_reload("hexe.demo", None).unwrap().unwrap();
    // Between the two halves its views are gone and it reads LOADING.
    assert!(registry.views().is_empty());
    assert_eq!(host.state("hexe.demo"), Some(PluginState::Loading));
    let registered = pending.run();
    host.finish(pending, registered).unwrap();
    assert_eq!(host.state("hexe.demo"), Some(PluginState::Enabled));
    let after = registry.views()[0].generation;
    assert_ne!(before, after);
    // A plugin that is not loaded has nothing to reload.
    assert!(host.begin_reload("nobody", None).unwrap().is_none());
    // A replacement may not change the id.
    let other = script("script.other", "fn inspect(msg) { [] }");
    assert!(matches!(
        host.begin_reload("hexe.demo", Some(other)),
        Err(PluginError::Registration(_))
    ));
    assert_eq!(host.state("hexe.demo"), Some(PluginState::Enabled));
}

/// QA-2591: the list keeps its order. A reload, a disable and an enable
/// leave a plugin where it is, and a plugin that is unloaded and loaded
/// again takes its old place, not the end.
#[test]
fn a_plugin_keeps_its_place_in_the_list_across_the_lifecycle() {
    let mut host = PluginHost::new(PluginRegistry::new());
    let plugin = |id: &str| script(id, "fn inspect(msg) { [] }");
    let order = |host: &PluginHost| -> Vec<String> {
        host.views().into_iter().map(|v| v.meta.id).collect()
    };
    for id in ["script.a", "script.b", "script.c"] {
        host.load(plugin(id)).unwrap();
    }
    let abc = ["script.a", "script.b", "script.c"];
    assert_eq!(order(&host), abc);

    let pending = host.begin_reload("script.b", None).unwrap().unwrap();
    assert_eq!(order(&host), abc, "while it registers");
    let registered = pending.run();
    host.finish(pending, registered).unwrap();
    assert_eq!(order(&host), abc, "after a reload");
    assert!(host.disable("script.a"));
    assert_eq!(order(&host), abc, "disabled");
    assert!(host.enable("script.a").unwrap());
    assert_eq!(order(&host), abc, "enabled again");

    // Unloaded and loaded again: back in its place, first, middle or last.
    for id in abc {
        assert!(host.unload(id));
        assert!(!order(&host).iter().any(|o| o == id));
        host.load(plugin(id)).unwrap();
        assert_eq!(order(&host), abc, "{id} loaded again");
    }
    // Two gone, loaded again in the other order.
    assert!(host.unload("script.a"));
    assert!(host.unload("script.b"));
    host.load(plugin("script.b")).unwrap();
    assert_eq!(order(&host), ["script.b", "script.c"]);
    // A plugin the host never had goes last, and stays behind the old ones.
    host.load(plugin("script.d")).unwrap();
    host.load(plugin("script.a")).unwrap();
    assert_eq!(
        order(&host),
        ["script.a", "script.b", "script.c", "script.d"]
    );
}

#[test]
fn a_reload_can_swap_a_scripts_code() {
    let (registry, mut host) = loaded(&with_model(
        r#"#{ panes: [#{ kind: "list", rows: ["old"] }] }"#,
    ));
    let new = script(
        "script.t",
        &with_model(r#"#{ panes: [#{ kind: "list", rows: ["new"] }] }"#),
    );
    let pending = host.begin_reload("script.t", Some(new)).unwrap().unwrap();
    let registered = pending.run();
    host.finish(pending, registered).unwrap();
    let model = registry.view_model("script.t", &vid("v")).unwrap();
    let PaneModel::List { rows, .. } = &model.panes[0] else {
        panic!("a list");
    };
    assert_eq!(rows[0].text(), "new");
}

/// QA-2581: a reload (or an enable) whose `register` fails leaves the
/// plugin FAULTED with the reason and nothing registered, never ENABLED
/// with no surfaces; a later good reload recovers it.
#[test]
fn a_reload_whose_register_fails_faults_the_plugin_and_a_good_one_recovers_it() {
    let good = with_model(r#"#{ panes: [#{ kind: "list", rows: ["ok"] }] }"#);
    let (registry, mut host) = loaded(&good);
    assert_eq!(registry.views().len(), 1);

    let bad = script(
        "script.t",
        "fn views() { throw \"no views today\"; }\nfn view(id) { #{} }",
    );
    let pending = host.begin_reload("script.t", Some(bad)).unwrap().unwrap();
    let registered = pending.run();
    let err = host.finish(pending, registered).unwrap_err();
    assert!(matches!(err, PluginError::Registration(_)), "{err:?}");

    assert_eq!(host.state("script.t"), Some(PluginState::Faulted));
    assert!(!host.is_busy("script.t"));
    assert!(registry.views().is_empty(), "no view survives");
    assert_eq!(registry.handler_count(), 0, "no surface survives");
    host.poll_faults();
    let row = host
        .views()
        .into_iter()
        .find(|v| v.meta.id == "script.t")
        .expect("still listed");
    assert_eq!(row.state, PluginState::Faulted);
    assert!(row.surfaces.is_empty());
    let fault = row.fault.expect("the reason is kept");
    assert_eq!(fault.surface, Surface::Register);
    assert!(!fault.message.is_empty() && fault.message.chars().count() <= 80);
    assert!(
        err.to_string().starts_with(&fault.message),
        "the row says what the call answered: {fault:?} / {err}"
    );

    // An enable retries the same (bad) code: still faulted, with a reason.
    assert!(host.enable("script.t").is_err());
    assert_eq!(host.state("script.t"), Some(PluginState::Faulted));
    assert!(host.views().iter().any(|v| v.fault.is_some()));

    // A good reload recovers it.
    let pending = host
        .begin_reload("script.t", Some(script("script.t", &good)))
        .unwrap()
        .unwrap();
    let registered = pending.run();
    host.finish(pending, registered).unwrap();
    assert_eq!(host.state("script.t"), Some(PluginState::Enabled));
    assert_eq!(registry.views().len(), 1);
    let row = host
        .views()
        .into_iter()
        .find(|v| v.meta.id == "script.t")
        .unwrap();
    assert!(row.fault.is_none() && !row.surfaces.is_empty());
}

/// A first load that fails leaves nothing (no row to fault).
#[test]
fn a_first_load_that_fails_leaves_no_row() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    let bad = script(
        "script.t",
        "fn views() { throw \"no\"; }\nfn view(id) { #{} }",
    );
    assert!(host.load(bad).is_err());
    assert_eq!(host.state("script.t"), None);
    assert!(host.views().is_empty());
    assert!(!registry.is_disabled("script.t"));
}

/// QA-2585: a reload empties the script's store also when the same code
/// registers again (its file is gone, so there is no replacement); a
/// disable and enable keeps it.
#[test]
fn a_reload_empties_a_scripts_store_and_an_enable_keeps_it() {
    let src = r#"
fn views() { [#{ id: "v", panes: [#{ kind: "list" }] }] }
fn view(id) {
    let n = state_get("n");
    #{ panes: [#{ kind: "list", rows: [if n == () { "empty" } else { "kept" }] }] }
}
fn on_view_event(id, ev) { state_set("n", 1); #{} }
"#;
    let (registry, mut host) = loaded(src);
    let shown = |registry: &PluginRegistry| -> String {
        let model = registry.view_model("script.t", &vid("v")).unwrap();
        let PaneModel::List { rows, .. } = &model.panes[0] else {
            panic!("a list");
        };
        rows[0].text()
    };
    assert_eq!(shown(&registry), "empty");
    registry
        .view_event("script.t", &vid("v"), invoke("a"))
        .unwrap();
    assert_eq!(shown(&registry), "kept");

    assert!(host.disable("script.t"));
    assert!(host.enable("script.t").unwrap());
    assert_eq!(shown(&registry), "kept", "an enable keeps the store");

    let pending = host.begin_reload("script.t", None).unwrap().unwrap();
    let registered = pending.run();
    host.finish(pending, registered).unwrap();
    assert_eq!(shown(&registry), "empty", "a reload starts from scratch");
}

// ---- the misbehaving demos -------------------------------------------------

#[test]
fn the_faulty_demo_fails_and_stalls_only_when_asked() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(faulty_demo_plugin_with(
        Duration::from_millis(30),
        Duration::from_millis(30),
    ))
    .unwrap();
    let view = vid(FAULTY_VIEW_ID);
    let model = registry.view_model(FAULTY_ID, &view).unwrap();
    assert_eq!(model.actions.len(), 3);
    assert!(model.within_limits());
    // Stalling answers late, with a model.
    let answer = registry
        .view_event(FAULTY_ID, &view, invoke(ACTION_STALL))
        .unwrap();
    assert!(answer.model.is_some());
    // Failing is a contained fault with the demo's own words.
    let err = registry
        .view_event(FAULTY_ID, &view, invoke(ACTION_PANIC))
        .unwrap_err();
    assert!(
        matches!(&err, ViewCallError::Panicked(t) if t.contains("demo fault")),
        "{err:?}"
    );
    host.poll_faults();
    assert_eq!(host.state(FAULTY_ID), Some(PluginState::Faulted));
    // A reload brings it back.
    host.enable(FAULTY_ID).unwrap();
    assert!(registry.view_model(FAULTY_ID, &view).is_ok());
}

#[test]
fn the_slow_start_demo_registers_after_its_wait() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(slow_start_demo_plugin_with(Duration::from_millis(10)))
        .unwrap();
    assert_eq!(host.state(SLOW_START_ID), Some(PluginState::Enabled));
    assert_eq!(registry.views().len(), 1);
}

// ---- Rhai views ------------------------------------------------------------

const TWO_PANES: &str = r#"
fn views() {
    [#{
        id: "notes",
        title: "Notes",
        panes: [#{ title: "Rows", kind: "table" }, #{ title: "About", kind: "key_value" }],
        split: #{ axis: "rows", shares: [70, 30] },
        lens: "Findings",
        keys: [#{ key: "m", action: "mark" }],
    }]
}
fn view(id) {
    let n = state_get("n");
    if type_of(n) != "i64" { n = 0; }
    #{
        status: ["rows ", #{ text: n.to_string(), role: "accent" }],
        panes: [
            #{ kind: "table", title: "T",
               columns: ["Name", #{ header: "N", align: "right" }],
               rows: [["a", 1], [#{ text: "b", role: "warn" }, 2]] },
            #{ kind: "key_value", pairs: [["k", "v"], #{ label: "l", value: [#{ text: "w", role: "code" }] }] },
        ],
        actions: [
            #{ id: "mark", label: "Mark" },
            #{ id: "off", label: "Off", enabled: false, reason: "not now" },
        ],
    }
}
fn on_view_event(id, ev) {
    if ev.kind == "select" { state_set("n", ev.row); return (); }
    if ev.kind == "invoke" && ev.action == "mark" {
        state_set("n", 99);
        return #{ model: view(id), effects: [
            #{ effect: "notify", text: "marked" },
            #{ effect: "recast", request: "GET / HTTP/1.1\r\nHost: h.test\r\n\r\n", host: "h.test", port: 443, tls: true },
            #{ effect: "open_exchange", id: 7 },
            #{ effect: "finding", title: "A draft", severity: "low", detail: "d" },
            #{ effect: "from_the_future", x: 1 },
        ] };
    }
    ()
}
"#;

#[test]
fn a_script_declares_views_with_the_same_model_as_native_plugins() {
    let (registry, host) = loaded(TWO_PANES);
    assert_eq!(
        host.views()[0].surfaces,
        vec![super::Surface::View],
        "a script with only views() loads"
    );
    let views = registry.views();
    assert_eq!(views.len(), 1);
    let spec = &views[0].spec;
    assert_eq!(spec.id.as_str(), "notes");
    assert_eq!(spec.title, "Notes");
    assert_eq!(spec.panes.len(), 2);
    assert_eq!(spec.panes[0].kind, PaneKind::Table);
    assert_eq!(spec.panes[1].kind, PaneKind::KeyValue);
    assert_eq!(spec.split.axis, super::view::SplitAxis::Rows);
    assert_eq!(spec.split.shares, vec![70, 30]);
    assert_eq!(spec.lens_hint.as_ref().unwrap().as_str(), "Findings");
    assert_eq!(spec.keys.len(), 1);
    assert_eq!(spec.keys[0].key, "m");

    let model = registry.view_model("script.t", &vid("notes")).unwrap();
    assert!(model.within_limits());
    assert_eq!(model.status.as_ref().unwrap().text(), "rows 0");
    assert_eq!(
        model.status.as_ref().unwrap().spans[1].role,
        StyleRole::Accent
    );
    let PaneModel::Table {
        title,
        columns,
        rows,
        ..
    } = &model.panes[0]
    else {
        panic!("a table");
    };
    assert_eq!(title.as_deref(), Some("T"));
    assert_eq!(columns.len(), 2);
    assert_eq!(columns[1].align, Some(super::view::Align::Right));
    assert_eq!(rows[0][1].text(), "1");
    assert_eq!(rows[1][0].spans[0].role, StyleRole::Warn);
    let PaneModel::KeyValue { pairs, .. } = &model.panes[1] else {
        panic!("pairs");
    };
    assert_eq!(
        pairs[0],
        ("k".to_owned(), super::view::StyledLine::plain("v"))
    );
    assert_eq!(pairs[1].1.spans[0].role, StyleRole::Code);
    assert!(model.actions[0].enabled);
    assert!(!model.actions[1].enabled);
    assert_eq!(model.actions[1].reason.as_deref(), Some("not now"));
}

#[test]
fn a_script_view_answers_select_activate_and_invoke() {
    let (registry, _host) = loaded(TWO_PANES);
    let view = vid("notes");
    let first = registry.view_model("script.t", &view).unwrap();
    // A selection is remembered in the store; the write marks the view
    // dirty, which is how the script says its view changed.
    assert!(registry.take_dirty_views().is_empty());
    let answer = registry
        .view_event("script.t", &view, ViewEvent::Select { pane: 0, row: 1 })
        .unwrap();
    assert!(answer.model.is_none() && answer.effects.is_empty());
    assert_eq!(
        registry.take_dirty_views(),
        vec![("script.t".to_owned(), view.clone())]
    );
    let second = registry.view_model("script.t", &view).unwrap();
    assert_eq!(second.status.as_ref().unwrap().text(), "rows 1");
    assert!(second.rev > first.rev, "the bridge counts the revisions");
    // Reading the model wrote nothing: no loop.
    assert!(registry.take_dirty_views().is_empty());

    // An action answers with a model and effects; the one this build
    // does not know is skipped.
    let answer = registry
        .view_event("script.t", &view, invoke("mark"))
        .unwrap();
    let model = answer.model.expect("a model");
    assert_eq!(model.status.as_ref().unwrap().text(), "rows 99");
    assert!(model.rev > second.rev);
    assert_eq!(answer.effects.len(), 4, "{:?}", answer.effects);
    assert!(matches!(&answer.effects[0], ViewEffect::Notify(t) if t == "marked"));
    assert!(matches!(
        &answer.effects[1],
        ViewEffect::SendToRecast(r) if r.host == "h.test" && r.port == 443 && r.tls
    ));
    assert!(matches!(&answer.effects[2], ViewEffect::OpenExchange(id) if id.0 == 7));
    assert!(matches!(&answer.effects[3], ViewEffect::EmitFinding(f) if f.title == "A draft"));
    // An event the script has no branch for answers nothing.
    let answer = registry
        .view_event("script.t", &view, ViewEvent::Activate { pane: 0, row: 0 })
        .unwrap();
    assert!(answer.model.is_none() && answer.effects.is_empty());
}

#[test]
fn a_script_without_an_event_handler_is_a_read_only_view() {
    let (registry, _host) = loaded(&with_model(
        r#"#{ panes: [#{ kind: "list", rows: ["x"] }] }"#,
    ));
    let answer = registry
        .view_event("script.t", &vid("v"), invoke("anything"))
        .unwrap();
    assert!(answer.model.is_none() && answer.effects.is_empty());
}

#[test]
fn views_without_view_is_refused_at_load() {
    let err = load_rhai(meta("script.t"), "fn views() { [] }", Budget::default())
        .err()
        .expect("refused");
    assert!(matches!(err, PluginError::Script { .. }), "{err:?}");
    assert!(err.to_string().contains("view(id)"), "{err}");
}

#[test]
fn views_that_is_no_array_or_fails_fails_the_load_only() {
    for src in [
        "fn views() { 42 }\nfn view(id) { #{} }",
        "fn views() { throw \"no\"; }\nfn view(id) { #{} }",
        "fn views() { loop {} }\nfn view(id) { #{} }",
    ] {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let err = host.load(script("script.t", src)).unwrap_err();
        assert!(matches!(err, PluginError::Registration(_)), "{err:?}");
        assert!(host.views().is_empty());
        assert_eq!(registry.view_provider_count(), 0);
    }
}

#[test]
fn a_malformed_declaration_refuses_that_view_and_the_others_stand() {
    let src = r#"
fn views() {
    [
        #{ id: "good", panes: [#{ kind: "text" }] },
        42,
        #{ title: "no id", panes: [#{ kind: "text" }] },
        #{ id: "Bad Id", panes: [#{ kind: "text" }] },
        #{ id: "no_panes" },
        #{ id: "panes_wrong", panes: "list" },
        #{ id: "pane_wrong", panes: [1] },
        #{ id: "no_kind", panes: [#{ title: "x" }] },
        #{ id: "five", panes: [#{kind:"text"},#{kind:"text"},#{kind:"text"},#{kind:"text"},#{kind:"text"}] },
        #{ id: "none", panes: [] },
        #{ id: "lens", lens: "not a lens!", panes: [#{ kind: "text" }] },
        #{ id: "split", split: 3, panes: [#{ kind: "text" }] },
        #{ id: "keys", keys: [#{ key: "x" }], panes: [#{ kind: "text" }] },
        #{ id: "newer", panes: [#{ kind: "sparkline", title: "S" }] },
    ]
}
fn view(id) { #{ panes: [#{ kind: "sparkline" }] } }
"#;
    let (registry, _host) = loaded(src);
    let ids: Vec<String> = registry
        .views()
        .iter()
        .map(|v| v.spec.id.as_str().to_owned())
        .collect();
    // A pane kind a newer hexe draws is no refusal.
    assert_eq!(ids, vec!["good", "newer"]);
    let refused = registry.view_refusals();
    let why = |view: &str| {
        refused
            .iter()
            .find(|r| r.view == view)
            .unwrap_or_else(|| panic!("{view} is not listed: {refused:?}"))
            .reason
            .clone()
    };
    assert!(matches!(why("entry 2"), ViewError::Malformed(_)));
    assert_eq!(why("entry 3"), ViewError::Malformed("no `id`".to_owned()));
    assert_eq!(why("Bad Id"), ViewError::BadViewId);
    assert_eq!(
        why("no_panes"),
        ViewError::Malformed("no `panes`".to_owned())
    );
    assert!(matches!(why("panes_wrong"), ViewError::Malformed(_)));
    assert!(matches!(why("pane_wrong"), ViewError::Malformed(_)));
    assert!(matches!(why("no_kind"), ViewError::Malformed(_)));
    assert_eq!(why("five"), ViewError::TooManyPanes);
    assert_eq!(why("none"), ViewError::NoPanes);
    assert_eq!(why("lens"), ViewError::BadLensName);
    assert!(matches!(why("split"), ViewError::Malformed(_)));
    assert!(matches!(why("keys"), ViewError::Malformed(_)));
    assert_eq!(refused.len(), 12);
    // The unknown widget shows as the placeholder.
    let model = registry.view_model("script.t", &vid("newer")).unwrap();
    assert!(matches!(
        &model.panes[0],
        PaneModel::Unsupported { kind, .. } if kind == "sparkline"
    ));
}

#[test]
fn each_malformed_model_is_a_contained_fault_with_its_reason() {
    let cases: &[(&str, &str)] = &[
        ("42", "the model must be a map"),
        ("#{}", "no `panes`"),
        (r#"#{ panes: "x" }"#, "`panes` must be an array"),
        ("#{ panes: [1] }", "a pane is a map"),
        ("#{ panes: [#{ rows: [] }] }", "no `kind`"),
        (
            r#"#{ panes: [#{ kind: "list", rows: 7 }] }"#,
            "`rows` must be an array",
        ),
        (
            r#"#{ panes: [#{ kind: "list", rows: [#{ role: "ok" }] }] }"#,
            "a span map has a `text`",
        ),
        (
            r#"#{ panes: [#{ kind: "list", rows: [[["nested"]]] }] }"#,
            "a line is text",
        ),
        (
            r#"#{ panes: [#{ kind: "table", columns: [1], rows: [] }] }"#,
            "a column is",
        ),
        (
            r#"#{ panes: [#{ kind: "table", columns: ["a"], rows: ["flat"] }] }"#,
            "a table row is an array",
        ),
        (
            r#"#{ panes: [#{ kind: "key_value", pairs: ["k"] }] }"#,
            "a pair is",
        ),
        (r#"#{ panes: [], actions: [1] }"#, "an action is a map"),
        (
            r#"#{ panes: [], actions: [#{ label: "x" }] }"#,
            "an action has no `id`",
        ),
        (r#"throw "boom""#, "boom"),
        (
            r#"state_set("k", 1); #{ panes: [] }"#,
            "state_set is not available",
        ),
    ];
    for (body, want) in cases {
        let text = model_fault(&with_model(body));
        assert!(text.contains(want), "{body}: {text:?} lacks {want:?}");
    }
}

#[test]
fn a_malformed_answer_is_a_contained_fault_too() {
    let cases: &[(&str, &str)] = &[
        ("42", "the answer must be a map or ()"),
        ("#{ model: 1 }", "the model must be a map"),
        ("#{ effects: 1 }", "`effects` must be an array"),
        ("#{ effects: [1] }", "an effect is a map"),
        (
            "#{ effects: [#{ text: \"x\" }] }",
            "an effect has no `effect`",
        ),
        (
            "#{ effects: [#{ effect: \"recast\", host: \"h\" }] }",
            "a recast effect has a `request`",
        ),
    ];
    for (body, want) in cases {
        let src = format!(
            "{}\nfn on_view_event(id, ev) {{ {body} }}",
            with_model(r#"#{ panes: [#{ kind: "list", rows: ["x"] }] }"#)
        );
        let (registry, _host) = loaded(&src);
        let err = registry
            .view_event("script.t", &vid("v"), invoke("a"))
            .unwrap_err();
        assert!(
            matches!(&err, ViewCallError::Panicked(t) if t.contains(want)),
            "{body}: {err:?} lacks {want:?}"
        );
    }
}

#[test]
fn a_view_over_its_budget_is_a_fault_not_a_hang() {
    // `script.t` under the default budget, its 250 ms included.
    let usual = |src: &str| {
        let plugin = load_rhai(meta("script.t"), src, Budget::default());
        hosting(plugin.expect("the script compiles"))
    };
    let started = std::time::Instant::now();
    let text = model_fault_of(usual(&with_model("loop {}")));
    assert!(text.starts_with("rhai view:"), "{text}");
    // The default budget is 250 ms and 500k operations.
    assert!(started.elapsed() < Duration::from_secs(10));
    let src = format!(
        "{}\nfn on_view_event(id, ev) {{ loop {{}} }}",
        with_model(r#"#{ panes: [] }"#)
    );
    let (registry, _host) = usual(&src);
    let err = registry
        .view_event("script.t", &vid("v"), invoke("a"))
        .unwrap_err();
    assert!(matches!(err, ViewCallError::Panicked(_)));
}

#[test]
fn huge_arrays_are_cut_and_flagged_by_the_ordinary_clamp() {
    // 6000 rows is within what a script may build and past the view cap.
    let body = r#"
        let rows = [];
        rows.pad(6000, "r");
        #{ panes: [#{ kind: "list", rows: rows }, #{ kind: "text" }, #{ kind: "text" }, #{ kind: "text" }, #{ kind: "text" }],
           effects: [] }
    "#;
    let (registry, _host) = loaded(&with_model(body));
    let model = registry.view_model("script.t", &vid("v")).unwrap();
    assert!(model.within_limits());
    assert!(model.panes_truncated, "a fifth pane is dropped and said");
    assert_eq!(model.panes[0].len(), MAX_ROWS);
    assert_eq!(model.panes[0].truncated(), Some(Truncation::Rows));
}

#[test]
fn the_store_is_bounded_and_shared_by_a_scripts_functions() {
    let src = r#"
fn views() { [#{ id: "v", panes: [#{ kind: "list" }] }] }
fn view(id) {
    let seen = state_get("seen");
    #{ panes: [#{ kind: "list", rows: [if type_of(seen) == "i64" { seen } else { 0 }] }] }
}
fn on_response(req, resp) {
    let seen = state_get("seen");
    state_set("seen", if type_of(seen) == "i64" { seen + 1 } else { 1 });
    #{}
}
fn on_view_event(id, ev) {
    if ev.action == "keys" { for i in 0..100 { state_set("k" + i, i); } }
    if ev.action == "big" { let s = "x"; s.pad(200000, "x"); state_set("a", s); state_set("b", s); }
    if ev.action == "key" { state_set("", 1); }
    if ev.action == "drop" { state_set("seen", ()); }
    ()
}
"#;
    let (registry, mut host) = loaded(src);
    let view = vid("v");
    let rows = |registry: &PluginRegistry| -> String {
        let model: ViewModel = registry.view_model("script.t", &view).unwrap();
        let PaneModel::List { rows, .. } = &model.panes[0] else {
            panic!("a list");
        };
        rows[0].text()
    };
    assert_eq!(rows(&registry), "0");
    // A traffic hook writes; the view reads; the write marked it dirty.
    let req = HttpMessage::request(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n".to_vec());
    let resp = HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec());
    let cx = PluginContext::new(Source::Proxy);
    registry.on_response(&req, &resp, &cx);
    registry.on_response(&req, &resp, &cx);
    assert_eq!(registry.take_dirty_views().len(), 1);
    assert_eq!(rows(&registry), "2");
    // `()` removes a key.
    registry
        .view_event("script.t", &view, invoke("drop"))
        .unwrap();
    assert_eq!(rows(&registry), "0");
    // Each bound is a fault with its reason, never a crash.
    for (action, want) in [
        ("big", "the store holds at most".to_owned()),
        ("key", "a key is 1 to".to_owned()),
        ("keys", format!("at most {MAX_STATE_KEYS} keys")),
    ] {
        let err = registry
            .view_event("script.t", &view, invoke(action))
            .unwrap_err();
        assert!(
            matches!(&err, ViewCallError::Panicked(t) if t.contains(&want)),
            "{action}: {err:?}"
        );
        host.poll_faults();
        host.enable("script.t").unwrap();
    }
}

#[test]
fn the_shipped_example_script_loads_and_works_end_to_end() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(script("script.header-tally", EXAMPLE)).unwrap();
    let surfaces = host.views()[0].surfaces.clone();
    assert!(surfaces.contains(&super::Surface::View));
    assert!(surfaces.contains(&super::Surface::Http));
    let views = registry.views();
    assert_eq!(views.len(), 1);
    assert!(registry.view_refusals().is_empty());
    let spec = &views[0].spec;
    assert_eq!(spec.title, "Header tally");
    assert_eq!(spec.panes[0].kind, PaneKind::Table);
    assert_eq!(spec.panes[1].kind, PaneKind::KeyValue);
    let keys: Vec<(&str, &str)> = spec
        .keys
        .iter()
        .map(|k| (k.key.as_str(), k.action.as_str()))
        .collect();
    assert_eq!(keys, vec![("m", "mark"), ("c", "clear")]);

    let view = vid("tally");
    let table = |model: &ViewModel| -> Vec<Vec<String>> {
        let PaneModel::Table { rows, .. } = &model.panes[0] else {
            panic!("a table");
        };
        rows.iter()
            .map(|r| r.iter().map(super::view::StyledLine::text).collect())
            .collect()
    };
    // Nothing seen: an empty table and actions that say why they cannot run.
    let empty = registry.view_model("script.header-tally", &view).unwrap();
    assert!(empty.within_limits());
    assert!(table(&empty).is_empty());
    assert!(empty
        .actions
        .iter()
        .all(|a| !a.enabled && a.reason.is_some()));
    assert_eq!(empty.status.as_ref().unwrap().text(), "0 header names");

    // Traffic: the HTTP handler counts, and the view is marked dirty.
    let req = HttpMessage::request(b"GET / HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec());
    let cx = PluginContext::new(Source::Proxy);
    for raw in [
        &b"HTTP/1.1 200 OK\r\nServer: a\r\nContent-Type: text/html\r\n\r\n"[..],
        &b"HTTP/1.1 200 OK\r\nServer: b\r\n\r\n"[..],
    ] {
        registry.on_response(&req, &HttpMessage::response(raw.to_vec()), &cx);
    }
    assert_eq!(
        registry.take_dirty_views(),
        vec![("script.header-tally".to_owned(), view.clone())]
    );
    let model = registry.view_model("script.header-tally", &view).unwrap();
    assert_eq!(
        table(&model),
        vec![
            vec!["content-type".to_owned(), "1".to_owned(), String::new()],
            vec!["server".to_owned(), "2".to_owned(), String::new()],
        ]
    );
    assert!(model.actions.iter().all(|a| a.enabled));

    // Select the second row, then mark it: a notice and a mark.
    registry
        .view_event(
            "script.header-tally",
            &view,
            ViewEvent::Select { pane: 0, row: 1 },
        )
        .unwrap();
    let answer = registry
        .view_event("script.header-tally", &view, invoke("mark"))
        .unwrap();
    assert!(
        matches!(answer.effects.as_slice(), [ViewEffect::Notify(t)] if t == "marked server"),
        "{:?}",
        answer.effects
    );
    let model = registry.view_model("script.header-tally", &view).unwrap();
    assert_eq!(table(&model)[1][2], "marked");
    let PaneModel::KeyValue { pairs, .. } = &model.panes[1] else {
        panic!("pairs");
    };
    assert_eq!(pairs[0].1.text(), "server");
    assert_eq!(pairs[2].1.text(), "yes");
    // Enter on a row does the same as the action.
    let answer = registry
        .view_event(
            "script.header-tally",
            &view,
            ViewEvent::Activate { pane: 0, row: 0 },
        )
        .unwrap();
    assert!(
        matches!(answer.effects.as_slice(), [ViewEffect::Notify(t)] if t == "marked content-type")
    );
    // Clear empties it and says so.
    let answer = registry
        .view_event("script.header-tally", &view, invoke("clear"))
        .unwrap();
    assert!(matches!(answer.effects.as_slice(), [ViewEffect::Notify(t)] if t == "tally cleared"));
    let model = registry.view_model("script.header-tally", &view).unwrap();
    assert!(table(&model).is_empty());
    // Nothing faulted on the way.
    assert_eq!(host.poll_faults(), 0);
    assert_eq!(
        host.state("script.header-tally"),
        Some(PluginState::Enabled)
    );
}

/// QA-2580: a function pointer carries curried arguments past Rhai's size
/// limits (and past the store's byte count, which could not see them), so
/// 64 keys of curried 200 KB strings held gigabytes. The store refuses any
/// value whose size it cannot count.
#[test]
fn the_store_refuses_values_it_cannot_measure() {
    let src = r#"
fn views() { [#{ id: "v", panes: [#{ kind: "list" }] }] }
fn view(id) { #{ panes: [#{ kind: "list", rows: [] }] } }
fn on_view_event(id, ev) {
    if ev.action == "fnptr" { state_set("f", Fn("views").curry("x")); }
    if ev.action == "nested" { state_set("n", [1, #{ f: Fn("views") }]); }
    if ev.action == "closure" { let x = 1; state_set("c", || x); }
    if ev.action == "plain" {
        state_set("p", [(), true, 1, 1.5, 'c', "t", blob(3), #{ a: [1] }]);
    }
    ()
}
"#;
    let (registry, mut host) = loaded(src);
    let view = vid("v");
    for action in ["fnptr", "nested", "closure"] {
        let err = registry
            .view_event("script.t", &view, invoke(action))
            .unwrap_err();
        assert!(
            matches!(&err, ViewCallError::Panicked(t) if t.contains("state_set: the value")),
            "{action}: {err:?}"
        );
        host.poll_faults();
        host.enable("script.t").unwrap();
    }
    // What can be counted is still kept.
    registry
        .view_event("script.t", &view, invoke("plain"))
        .unwrap();
}
