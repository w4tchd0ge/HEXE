//! Pins of what every registered tab does on the lifecycle hooks (TV6e,
//! `docs/arch/tabs-and-views.md` section 6.8), written against `ToolView`
//! as it stood before the `Lifecycle` capability was split off and kept:
//! the 16 built-ins and a plugin tab must arm the same timers, queue the
//! same requests and react to the same config and project notices,
//! whether they answer themselves or through the old no-op defaults.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hexe_core::plugin::view::{config_key, PaneDecl, PaneKind, ViewId, ViewSpec};

use crate::config::watch::ConfigEvent;
use crate::config::{Config, ConfigError};
use crate::engine::plugin_views::{ViewRow, ViewsUpdate};
use crate::engine::{EngineHandle, EngineNotice};
use crate::testkit::App;
use crate::testkit::RealEngine;
use crate::tools::{AppRequest, Lifecycle, ToolCx, ToolId, ToolView};

/// A fresh app at 120x30 with one plugin tab after the 16 built-ins.
fn app() -> App {
    let mut app = App::sized(120, 30);
    let spec = ViewSpec::new(
        ViewId::new("hosts").unwrap(),
        "Host notes",
        vec![
            PaneDecl::new("Hosts", PaneKind::List),
            PaneDecl::new("Notes", PaneKind::KeyValue),
        ],
    );
    app.notice(EngineNotice::PluginViews(Box::new(ViewsUpdate {
        views: vec![ViewRow {
            plugin: "host-notes".to_owned(),
            view: "hosts".to_owned(),
            key: config_key("host-notes", "hosts").unwrap(),
            spec,
            fault: None,
            generation: 0,
        }],
        refused: Vec::new(),
    })));
    app.settle();
    app
}

/// A config loaded from `text` (no files read).
fn config(text: &str) -> Arc<Config> {
    match crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-test"),
        &crate::config::Sources {
            config: Some(text.to_owned()),
            keymap: None,
            theme: None,
        },
    ) {
        Ok(c) => Arc::new(c),
        Err(e) => panic!("{e}"),
    }
}

/// A reload failure.
fn failure() -> ConfigError {
    ConfigError::Parse {
        path: "/nonexistent/hexe-test/config.toml".into(),
        location: None,
        message: "pinned".to_owned(),
    }
}

/// A fingerprint of a tab's whole state (every tool is `Debug`).
fn state(tool: &dyn ToolView) -> u64 {
    let mut h = DefaultHasher::new();
    format!("{tool:?}").hash(&mut h);
    h.finish()
}

/// The variant names of the queued requests.
fn kinds(reqs: &[AppRequest]) -> String {
    let names: Vec<String> = reqs
        .iter()
        .map(|r| {
            let d = format!("{r:?}");
            d.split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    names.join(",")
}

/// Runs `hook` on `tool` with a context on `engine` at `now` and says
/// what it did: `D` when the state changed, the queued requests, and
/// `t` when a timer is armed afterwards; `-` when it did nothing at all.
fn step(
    tool: &mut dyn ToolView,
    engine: Option<&EngineHandle>,
    now: Instant,
    hook: impl FnOnce(&mut dyn Lifecycle, &mut ToolCx),
) -> String {
    let before = state(tool);
    let mut cx = ToolCx::at(engine.cloned(), now);
    if let Some(l) = tool.lifecycle_mut() {
        hook(l, &mut cx);
    }
    let mut out = String::new();
    if state(tool) != before {
        out.push('D');
    }
    let reqs = kinds(&cx.take_requests());
    if !reqs.is_empty() {
        out.push_str(&format!("[{reqs}]"));
    }
    if tool.lifecycle().and_then(|l| l.deadline()).is_some() {
        out.push('t');
    }
    if out.is_empty() {
        out.push('-');
    }
    out
}

/// One tab's answers to every hook, called in a fixed order, as one line.
fn answers(tool: &mut dyn ToolView, e: Option<&EngineHandle>) -> String {
    let now = Instant::now();
    let fresh = tool.lifecycle().and_then(|l| l.deadline()).is_some();
    let cfg = config("");
    let parts = [
        ("attach", step(tool, e, now, |t, cx| t.on_attach(cx))),
        ("show", step(tool, e, now, |t, cx| t.on_show(cx))),
        ("hide", step(tool, e, now, |t, cx| t.on_hide(cx))),
        (
            "tick",
            step(tool, e, now + Duration::from_secs(3600), |t, cx| {
                t.on_tick(cx.now(), cx)
            }),
        ),
        (
            "render",
            step(tool, e, now, |t, cx| {
                t.render_config(
                    false,
                    Duration::from_secs(7),
                    hexe_core::render::Choices::default(),
                    cx,
                )
            }),
        ),
        ("actions", step(tool, e, now, |t, cx| t.actions_config(cx))),
        (
            "findings",
            step(tool, e, now, |t, _| {
                t.findings_config(&crate::config::settings::FindingsSettings::default())
            }),
        ),
        (
            "applied",
            step(tool, e, now, |t, cx| t.config_applied(&cfg, cx)),
        ),
        (
            "failed",
            step(tool, e, now, |t, cx| t.config_failed(&failure(), cx)),
        ),
        (
            "project",
            step(tool, e, now, |t, _| {
                t.project_shown("pinned", Some(std::path::Path::new("/nonexistent/p")))
            }),
        ),
        ("example", step(tool, e, now, |t, _| t.example_project())),
        ("quit", step(tool, e, now, |t, cx| t.on_quit(cx))),
    ];
    let parts: Vec<String> = parts.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!("{} fresh_t={fresh} {}", tool.title(), parts.join(" "))
}

#[tokio::test]
async fn every_tab_answers_the_lifecycle_hooks_as_before() {
    let mut app = app();
    let got: Vec<String> = app
        .state
        .tools
        .iter_mut()
        .map(|t| answers(t.as_mut(), None))
        .collect();
    let want: [&str; 17] = [
        "Dashboard fresh_t=false attach=- show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        // Proxy `applied`: the hide list of `[proxy] history_hide` (B8).
        "Proxy fresh_t=false attach=D show=- hide=- tick=- render=D actions=- findings=- applied=D failed=- project=- example=- quit=-",
        "Recast fresh_t=false attach=- show=- hide=- tick=- render=D actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Ritual fresh_t=false attach=- show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        // ST0.c: `tick=-` again, the Graph view (whose live tick recorded
        // its clock on every tick) is gone.
        "Target fresh_t=false attach=- show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Scanner fresh_t=false attach=- show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Transmuter fresh_t=false attach=- show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Scry fresh_t=false attach=- show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Logger fresh_t=false attach=D show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Findings fresh_t=false attach=- show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Tools fresh_t=false attach=- show=- hide=- tick=D render=- actions=- findings=- applied=- failed=- project=- example=D quit=-",
        "Oracle fresh_t=false attach=- show=- hide=- tick=- render=D actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Canary fresh_t=false attach=- show=t hide=- tick=t render=t actions=t findings=t applied=t failed=t project=t example=t quit=t",
        "Extensions fresh_t=false attach=- show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Settings fresh_t=false attach=- show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Apprentice fresh_t=false attach=- show=Dt hide=D tick=D render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "host-notes: Host notes fresh_t=false attach=- show=D hide=D tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_tab_answers_the_lifecycle_hooks_as_before_with_an_engine() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut app = app();
    let got: Vec<String> = app
        .state
        .tools
        .iter_mut()
        .map(|t| answers(t.as_mut(), Some(&handle)))
        .collect();
    rig.shutdown(Duration::from_secs(10)).await;
    let want: [&str; 17] = [
        "Dashboard fresh_t=false attach=- show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Proxy fresh_t=false attach=D show=- hide=- tick=- render=D actions=- findings=- applied=D failed=- project=- example=- quit=-",
        "Recast fresh_t=false attach=- show=- hide=- tick=- render=D actions=- findings=- applied=- failed=- project=- example=- quit=D",
        "Ritual fresh_t=false attach=- show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Target fresh_t=false attach=D show=- hide=- tick=D render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Scanner fresh_t=false attach=- show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        // TX-T10: attaching hands the recipe view the engine's live registry.
        "Transmuter fresh_t=false attach=D show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Scry fresh_t=false attach=- show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Logger fresh_t=false attach=D show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Findings fresh_t=false attach=D show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Tools fresh_t=false attach=D show=- hide=- tick=D render=- actions=- findings=- applied=- failed=- project=- example=D quit=-",
        "Oracle fresh_t=false attach=- show=- hide=- tick=- render=D actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Canary fresh_t=false attach=- show=t hide=- tick=t render=t actions=t findings=t applied=t failed=t project=t example=t quit=t",
        "Extensions fresh_t=false attach=D show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Settings fresh_t=false attach=- show=- hide=- tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "Apprentice fresh_t=false attach=- show=Dt hide=D tick=D render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
        "host-notes: Host notes fresh_t=false attach=D show=D hide=D tick=- render=- actions=- findings=- applied=- failed=- project=- example=- quit=-",
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

/// Every hook a [`Recorder`] saw, as `label:hook`, oldest first.
type Log = Arc<std::sync::Mutex<Vec<String>>>;

const RECORDER_PANES: &[crate::tools::PaneSpec] = &[crate::tools::PaneSpec {
    title: "Recorder",
    context: crate::keymap::Context::List,
    empty: &["recorder"],
    hints: &[],
}];

/// A tab standing in for a built-in (or a plugin tab) that logs every
/// lifecycle hook the app calls on it and arms a timer `due`, so the
/// fan-out paths can be pinned for order and receivers.
#[derive(Debug)]
struct Recorder {
    id: ToolId,
    label: String,
    panes: crate::tools::PaneSet,
    log: Log,
    due: Option<Instant>,
}

impl Recorder {
    fn new(id: ToolId, label: &str, log: &Log, due: Option<Instant>) -> Self {
        Self {
            id,
            label: label.to_owned(),
            panes: crate::tools::PaneSet::new(RECORDER_PANES, crate::tools::Split::Rows(&[100])),
            log: Arc::clone(log),
            due,
        }
    }

    fn note(&self, hook: &str) {
        if let Ok(mut l) = self.log.lock() {
            l.push(format!("{}:{hook}", self.label));
        }
    }
}

impl ToolView for Recorder {
    fn tree(&self) -> crate::dispatch::LensTree {
        // ST6.2: a test probe's tree stands for its pane chain.
        crate::dispatch::chain_tree("probe", "Probe", &self.focus_chain())
    }

    fn id(&self) -> ToolId {
        self.id
    }
    fn panes(&self) -> &crate::tools::PaneSet {
        &self.panes
    }
    fn panes_mut(&mut self) -> &mut crate::tools::PaneSet {
        &mut self.panes
    }
    crate::tools::lifecycle_self!();
}

impl Lifecycle for Recorder {
    fn on_attach(&mut self, _cx: &mut ToolCx) {
        self.note("attach");
    }
    fn on_show(&mut self, _cx: &mut ToolCx) {
        self.note("show");
    }
    fn on_hide(&mut self, _cx: &mut ToolCx) {
        self.note("hide");
    }
    fn deadline(&self) -> Option<Instant> {
        self.due
    }
    fn on_tick(&mut self, _now: Instant, _cx: &mut ToolCx) {
        self.due = None;
        self.note("tick");
    }
    fn on_quit(&mut self, _cx: &mut ToolCx) {
        self.note("quit");
    }
    fn render_config(
        &mut self,
        _enabled: bool,
        _timeout: Duration,
        _renderers: hexe_core::render::Choices,
        _cx: &mut ToolCx,
    ) {
        self.note("render");
    }
    fn actions_config(&mut self, _cx: &mut ToolCx) {
        self.note("actions");
    }
    fn findings_config(&mut self, _settings: &crate::config::settings::FindingsSettings) {
        self.note("findings");
    }
    fn config_applied(&mut self, _config: &Arc<Config>, _cx: &mut ToolCx) {
        self.note("applied");
    }
    fn config_failed(&mut self, _error: &ConfigError, _cx: &mut ToolCx) {
        self.note("failed");
    }
    fn project_shown(&mut self, _name: &str, _dir: Option<&std::path::Path>) {
        self.note("project");
    }
    fn example_project(&mut self) {
        self.note("example");
    }
}

/// The log so far, emptied.
fn take(log: &Log) -> String {
    let mut l = log.lock().unwrap_or_else(|e| e.into_inner());
    std::mem::take(&mut *l).join(" ")
}

/// Every app path that fans a lifecycle hook out calls it on every tab (a
/// plugin tab included) in tab order, the tick only on tabs that are due,
/// and the loop wakes for the earliest tab timer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_app_calls_the_hooks_on_every_tab_in_tab_order() {
    let log: Log = Arc::default();
    let mut app = App::sized(120, 30);
    let base = app.now();
    // Proxy is due 1 ms late, Settings on time: Settings is the earliest.
    for id in ToolId::ALL {
        let due = match id {
            ToolId::Proxy => Some(base + Duration::from_millis(1)),
            ToolId::Settings => Some(base),
            _ => None,
        };
        app.install(Box::new(Recorder::new(id, id.title(), &log, due)));
    }
    let key = match crate::tools::tab::TabKey::plugin("demo", "rec") {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let desc = ToolId::Extensions.desc().clone();
    let plugin = Box::new(Recorder::new(ToolId::Extensions, "plugin", &log, None));
    if let Err(e) = app.state.tools.register_with(key, desc, plugin) {
        panic!("{e}");
    }
    let _ = take(&log);
    let next = app.state.next_deadline();
    assert!(next.is_some_and(|d| d <= base), "{next:?} {base:?}");
    let mut got = Vec::new();
    let rig = RealEngine::start().await;
    app.state.attach_engine(rig.engine.handle());
    got.push(format!("attach: {}", take(&log)));
    app.act(crate::action::Action::SelectTab(ToolId::Recast.tab()));
    got.push(format!("select: {}", take(&log)));
    app.state.tick(base + Duration::from_secs(3600));
    got.push(format!("tick: {}", take(&log)));
    app.state.tick(base + Duration::from_secs(7200));
    got.push(format!("tick again: {}", take(&log)));
    let _ = app
        .state
        .handle_config_event(ConfigEvent::Reloaded(config("[render]\nenabled = false\n")));
    got.push(format!("reloaded: {}", take(&log)));
    let _ = app.state.handle_config_event(ConfigEvent::Error(failure()));
    got.push(format!("failed: {}", take(&log)));
    app.state.start_project(
        crate::project::ProjectInfo {
            name: "pinned".to_owned(),
            ..Default::default()
        },
        false,
    );
    got.push(format!("project: {}", take(&log)));
    app.state.start_example(None, false);
    got.push(format!("example: {}", take(&log)));
    app.state.before_exit();
    got.push(format!("quit: {}", take(&log)));
    rig.shutdown(Duration::from_secs(10)).await;
    // Every tab in tab order, the plugin tab last.
    let every = |hook: &str| -> String {
        ToolId::ALL
            .iter()
            .map(|id| id.title())
            .chain(["plugin"])
            .map(|t| format!("{t}:{hook}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let want = [
        format!("attach: {}", every("attach")),
        "select: Proxy:hide Recast:show".to_owned(),
        "tick: Proxy:tick Settings:tick".to_owned(),
        "tick again: ".to_owned(),
        format!(
            "reloaded: {} {} {} {}",
            every("actions"),
            every("findings"),
            every("render"),
            every("applied")
        ),
        format!("failed: {}", every("failed")),
        format!("project: {}", every("project")),
        format!("example: {}", every("example")),
        format!("quit: {}", every("quit")),
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

/// A tab answers reads and writes with the same object, or with neither
/// (`lifecycle_self` gives both accessors at once); every tab but
/// Dashboard and Scanner has hooks of its own.
#[tokio::test]
async fn both_accessors_name_the_same_object() {
    let mut app = app();
    let mut with = Vec::new();
    for t in app.state.tools.iter_mut() {
        let read = t.lifecycle().map(|m| std::ptr::from_ref(m).cast::<()>());
        let write = t
            .lifecycle_mut()
            .map(|m| std::ptr::from_mut(m).cast::<()>().cast_const());
        assert_eq!(read, write, "{}", t.title());
        if read.is_some() {
            with.push(t.title().to_owned());
        }
    }
    assert_eq!(
        with,
        [
            "Proxy",
            "Recast",
            "Ritual",
            "Target",
            "Transmuter",
            "Scry",
            "Logger",
            "Findings",
            "Tools",
            "Oracle",
            "Canary",
            "Extensions",
            "Settings",
            "Apprentice",
            "host-notes: Host notes",
        ]
    );
}
