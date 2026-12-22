//! Pins of what every registered tab answers about its own modals and
//! dialogs (TV6f, `docs/arch/tabs-and-views.md` section 6.8), written
//! against `ToolView` as it stood before the `Modal` capability was split
//! off and kept: the 16 built-ins and a plugin tab must capture the same
//! keys, report the same modal and quit lines, and dialog answers must
//! reach the same tab (or none) whether it answers itself or through the
//! old defaults.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use hexe_core::plugin::view::{config_key, PaneDecl, PaneKind, ViewId, ViewSpec};

use crate::action::Action;
use crate::dialog::{Dialog, DialogId};
use crate::engine::plugin_views::{ViewRow, ViewsUpdate};
use crate::engine::EngineNotice;
use crate::testkit::App;
use crate::tools::{AppRequest, Hint, Modal, ToolCx, ToolId, ToolView};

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

/// Runs a mutating call on `tool` and says what it did: `D` when the
/// state changed, the queued requests; `-` when it did nothing at all.
fn step(tool: &mut dyn ToolView, call: impl FnOnce(&mut dyn ToolView, &mut ToolCx)) -> String {
    let before = state(tool);
    let mut cx = ToolCx::new(None);
    call(tool, &mut cx);
    let mut out = String::new();
    if state(tool) != before {
        out.push('D');
    }
    let reqs = kinds(&cx.take_requests());
    if !reqs.is_empty() {
        out.push_str(&format!("[{reqs}]"));
    }
    if out.is_empty() {
        out.push('-');
    }
    out
}

/// A dialog id no tab asked for.
fn stray() -> DialogId {
    Dialog::confirm(
        ToolId::Logger,
        "stray",
        Vec::new(),
        String::new(),
        "Do",
        false,
    )
    .id
}

/// One tab's answers to the group's reads and to a stray dialog answer
/// and a menu opening, as one line.
fn answers(tool: &mut dyn ToolView) -> String {
    let m = tool.modal();
    let reads = format!(
        "capture={} open={} keys_wide={:?} keys={:?} window={:?} held={}",
        m.is_some_and(|m| m.captures_keys()),
        m.is_some_and(|m| m.modal_open()),
        m.and_then(|m| m.modal_keys(true)),
        m.and_then(|m| m.modal_keys(false)),
        m.and_then(|m| m.modal_window()).map(|(t, h)| (t, h.len())),
        m.map_or(0, |m| m.held().len()),
    );
    let id = stray();
    let parts = [
        (
            "dialog",
            step(tool, |t, cx| {
                if let Some(m) = t.modal_mut() {
                    m.on_dialog(id, true, cx);
                }
            }),
        ),
        (
            "checked",
            step(tool, |t, cx| {
                if let Some(m) = t.modal_mut() {
                    m.on_dialog_checked(id, true, true, cx);
                }
            }),
        ),
        (
            "extra",
            step(tool, |t, cx| {
                if let Some(m) = t.modal_mut() {
                    m.on_dialog_extra(id, 0, cx);
                }
            }),
        ),
        (
            "menu",
            step(tool, |t, cx| {
                if let Some(m) = t.modal_mut() {
                    m.menu_opening(cx);
                }
            }),
        ),
    ];
    let parts: Vec<String> = parts.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!("{} {reads} {}", tool.title(), parts.join(" "))
}

#[tokio::test]
async fn every_tab_answers_the_modal_reads_as_before() {
    let mut app = app();
    let got: Vec<String> = app
        .state
        .tools
        .iter_mut()
        .map(|t| answers(t.as_mut()))
        .collect();
    let want: [&str; 17] = [
        "Dashboard capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
        "Proxy capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
        "Recast capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
        "Ritual capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
        "Target capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
        "Scanner capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
        "Transmuter capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
        "Scry capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
        "Logger capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
        "Findings capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
        "Tools capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
        "Oracle capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
        "Canary capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
        "Extensions capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
        "Settings capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
        "Apprentice capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
        "host-notes: Host notes capture=false open=false keys_wide=None keys=None window=None held=0 dialog=- checked=- extra=- menu=-",
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

/// Every call a [`Moder`] saw, as `label:call`, oldest first.
type Log = Arc<std::sync::Mutex<Vec<String>>>;

const MODER_PANES: &[crate::tools::PaneSpec] = &[crate::tools::PaneSpec {
    title: "Moder",
    context: crate::keymap::Context::List,
    empty: &["moder"],
    hints: &[],
}];

const MODER_HINTS: &[Hint] = &[Hint::new(Action::Cancel, "leave")];

/// A tab standing in for a built-in (or a plugin tab) with a modal of its
/// own: it answers the reads as configured and logs every dialog answer
/// and menu opening the app hands it. It overrides only `on_dialog`, so
/// a checked or extra answer reaches it through the old defaults.
#[derive(Debug)]
struct Moder {
    id: ToolId,
    label: String,
    panes: crate::tools::PaneSet,
    log: Log,
    capture: bool,
    open: bool,
    window: bool,
}

impl Moder {
    fn new(id: ToolId, label: &str, log: &Log) -> Self {
        Self {
            id,
            label: label.to_owned(),
            panes: crate::tools::PaneSet::new(MODER_PANES, crate::tools::Split::Rows(&[100])),
            log: Arc::clone(log),
            capture: false,
            open: false,
            window: false,
        }
    }

    fn note(&self, call: String) {
        if let Ok(mut l) = self.log.lock() {
            l.push(format!("{}:{call}", self.label));
        }
    }
}

impl ToolView for Moder {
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
    crate::tools::modal_self!();
}

impl Modal for Moder {
    fn modal_keys(&self, wide: bool) -> Option<&'static str> {
        self.open.then_some(if wide {
            "MODER WIDE KEYS"
        } else {
            "MODER KEYS"
        })
    }
    fn modal_window(&self) -> Option<(&'static str, &'static [Hint])> {
        self.window.then_some(("Moder window", MODER_HINTS))
    }
    fn modal_open(&self) -> bool {
        self.open
    }
    fn captures_keys(&self) -> bool {
        self.capture
    }
    fn held(&self) -> Vec<String> {
        vec![format!("{} will stop", self.label)]
    }
    fn on_dialog(&mut self, id: DialogId, confirmed: bool, _cx: &mut ToolCx) {
        let _ = id;
        self.note(format!("dialog({confirmed})"));
    }
    fn menu_opening(&mut self, _cx: &mut ToolCx) {
        self.note("menu".to_owned());
    }
}

/// The log so far, emptied.
fn take(log: &Log) -> String {
    let mut l = log.lock().unwrap_or_else(|e| e.into_inner());
    std::mem::take(&mut *l).join(" ")
}

/// A confirmation dialog asked by `tool`, with a checkbox and an extra
/// button.
fn ask(tool: ToolId) -> Dialog {
    Dialog::confirm(
        tool,
        "Pinned question",
        vec!["x".into()],
        "Enter does it · Esc keeps".into(),
        "Do it",
        false,
    )
    .with_check("Tick")
    .with_extra("Other…", 'o')
}

/// The status line (the last screen row).
fn status(app: &App) -> String {
    app.screen()
        .lines()
        .last()
        .unwrap_or_default()
        .trim_end()
        .to_owned()
}

/// The app reads the *active* tab's modal: keys go raw only while it
/// captures them, its modal keys or window name the status line, and
/// every tab's `held` lines reach the quit dialog, in tab order.
#[test]
fn the_app_reads_the_active_tabs_modal() {
    let log: Log = Arc::default();
    let mut app = App::sized(120, 30);
    let mut m = Moder::new(ToolId::Logger, "Logger", &log);
    m.capture = true;
    m.open = true;
    app.install(Box::new(m));
    app.install(Box::new(Moder::new(ToolId::Scry, "Scry", &log)));
    let mut got = vec![format!(
        "inactive: capturing={} held={:?} status={}",
        app.state.capturing_keys(),
        app.state.held(),
        status(&app)
    )];
    app.act(Action::SelectTab(ToolId::Logger.tab()));
    got.push(format!(
        "active: capturing={} status={}",
        app.state.capturing_keys(),
        status(&app)
    ));
    app.resize(60, 30);
    got.push(format!("narrow: status={}", status(&app)));
    app.resize(120, 30);
    let mut w = Moder::new(ToolId::Logger, "Logger", &log);
    w.open = true;
    w.window = true;
    app.install(Box::new(w));
    got.push(format!(
        "window: capturing={} status={}",
        app.state.capturing_keys(),
        status(&app)
    ));
    let want: [&str; 4] = [
        "inactive: capturing=false held=[\"Scry will stop\", \"Logger will stop\"] status= HTTP history │ Intercept off         ^T intercept · M-V views · F8 mode · ^Q quit · ^G go to · ^P palette · Space menu",
        "active: capturing=true status= Logger › MODER WIDE KEYS",
        "narrow: status= Logger › MODER KEYS",
        "window: capturing=false status= Moder window │ Intercept off                                                                                 Esc leave",
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
    assert_eq!(take(&log), "");
}

/// A dialog answer goes to the tab the dialog names through
/// `Purpose::Tool` (confirm, cancel, the box ticked, an extra button, one
/// that could not be shown); a tab without dialogs of its own takes it as
/// a no-op; a plugin tab never hears a built-in's answer; a context menu
/// opening tells the active tab.
#[test]
fn dialog_answers_route_to_the_tab_that_asked() {
    let log: Log = Arc::default();
    let mut app = app();
    app.install(Box::new(Moder::new(ToolId::Logger, "Logger", &log)));
    let key = match crate::tools::tab::TabKey::plugin("demo", "moder") {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let desc = ToolId::Extensions.desc().clone();
    let plugin = Box::new(Moder::new(ToolId::Extensions, "plugin", &log));
    if let Err(e) = app.state.tools.register_with(key, desc, plugin) {
        panic!("{e}");
    }
    let mut got = Vec::new();
    app.request(AppRequest::Confirm(Box::new(ask(ToolId::Logger))));
    app.act(Action::Confirm);
    got.push(format!("confirm: {}", take(&log)));
    app.request(AppRequest::Confirm(Box::new(ask(ToolId::Logger))));
    app.act(Action::Cancel);
    got.push(format!("cancel: {}", take(&log)));
    app.request(AppRequest::Confirm(Box::new(ask(ToolId::Logger))));
    app.keys("space enter");
    got.push(format!("checked: {}", take(&log)));
    app.request(AppRequest::Confirm(Box::new(ask(ToolId::Logger))));
    app.keys("o");
    got.push(format!("extra: {}", take(&log)));
    app.act(Action::CommandPalette);
    app.request(AppRequest::Confirm(Box::new(ask(ToolId::Logger))));
    app.act(Action::Cancel);
    got.push(format!("not shown: {}", take(&log)));
    // A built-in without dialogs: nothing changes, nothing else hears it.
    let scry = state(app.state.tools[ToolId::Scry.index()].as_ref());
    app.request(AppRequest::Confirm(Box::new(ask(ToolId::Scry))));
    let shown = app.state.overlay.is_some();
    app.act(Action::Confirm);
    got.push(format!(
        "scry: shown={shown} closed={} same={} log={}",
        app.state.overlay.is_none(),
        state(app.state.tools[ToolId::Scry.index()].as_ref()) == scry,
        take(&log)
    ));
    // Extensions' answer reaches the built-in slot, never the plugin tab.
    app.request(AppRequest::Confirm(Box::new(ask(ToolId::Extensions))));
    app.act(Action::Confirm);
    got.push(format!("extensions: {}", take(&log)));
    app.act(Action::SelectTab(ToolId::Logger.tab()));
    app.act(Action::ContextMenu);
    got.push(format!("menu: {}", take(&log)));
    let want: [&str; 8] = [
        "confirm: Logger:dialog(true)",
        "cancel: Logger:dialog(false)",
        "checked: Logger:dialog(true)",
        "extra: Logger:dialog(false)",
        "not shown: Logger:dialog(false)",
        "scry: shown=true closed=true same=true log=",
        "extensions: ",
        "menu: Logger:menu",
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

/// A tab answers reads and writes with the same object, or with neither
/// (`modal_self` gives both accessors at once); the 12 built-ins of the
/// plan have modals or dialogs of their own.
#[tokio::test]
async fn both_accessors_name_the_same_object() {
    let mut app = app();
    let mut with = Vec::new();
    for t in app.state.tools.iter_mut() {
        let read = t.modal().map(|m| std::ptr::from_ref(m).cast::<()>());
        let write = t
            .modal_mut()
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
            "Scanner",
            "Transmuter",
            "Logger",
            "Findings",
            "Tools",
            "Oracle",
            "Canary",
            // PC2: the stored-data delete confirm.
            "Extensions",
            "Settings",
            "Apprentice",
        ]
    );
}
