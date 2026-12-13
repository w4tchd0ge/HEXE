//! Pins of what every registered tab answers to the tutorial (TV6g,
//! `docs/arch/tabs-and-views.md` section 6.8), written against `ToolView`
//! as it stood before the `TutorialFacts` capability was split off and
//! kept: the 16 built-ins and a plugin tab must report the same facts and
//! the same intrusive row, and the Settings chapter's preview and tip rows
//! must reach the same tabs (or none), whether a tab answers itself or
//! through the old defaults.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use hexe_core::plugin::view::{config_key, PaneDecl, PaneKind, ViewId, ViewSpec};

use crate::action::{Action, SettingsCmd};
use crate::engine::plugin_views::{ViewRow, ViewsUpdate};
use crate::engine::EngineNotice;
use crate::testkit::App;
use crate::tools::tab::TabId;
use crate::tools::{ToolId, ToolView};
use crate::tutorial::{SettingsRows, TipRow};

/// A fresh app at 120x30 with one plugin tab after the 16 built-ins, the
/// Proxy holding twenty rows and Recast one cast tab, under `lens` (with
/// Recast shown) or not.
fn app(lens: bool) -> App {
    let mut app = App::sized(120, 30);
    app.state.proxy.history = Some(20);
    app.state.tools[ToolId::Proxy.index()] =
        Box::new(crate::tools::proxy::tests::twenty_rows_one_selected());
    app.state.tools[ToolId::Recast.index()] =
        Box::new(crate::tools::recast::tests::tab_with_response());
    if lens {
        // Recast learns the shell from its own drawn frame.
        app.lens().act(crate::action::Action::SwitchToRecast);
    }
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

/// The tab in `slot` shown, as its state and the drawn screen.
fn shown(app: &mut App, slot: usize) -> (u64, String) {
    let Some(tab) = TabId::from_slot(slot) else {
        panic!("no tab in slot {slot}");
    };
    app.act(Action::SelectTab(tab));
    app.state.dirty = true;
    app.settle();
    let st = app.state.tools.view(tab).map_or(0, state);
    (st, app.screen())
}

/// Runs a mutating call on the tab in `slot`, shown, and says what it
/// changed: `D` its state, `S` the screen, `-` nothing at all.
fn step(app: &mut App, slot: usize, call: impl FnOnce(&mut dyn ToolView)) -> String {
    let before = shown(app, slot);
    if let Some(t) = TabId::from_slot(slot).and_then(|tab| app.state.tools.view_mut(tab)) {
        call(t);
    }
    let after = shown(app, slot);
    let mut out = String::new();
    if after.0 != before.0 {
        out.push('D');
    }
    if after.1 != before.1 {
        out.push('S');
    }
    if out.is_empty() {
        out.push('-');
    }
    out
}

/// A tab's facts as one line: `default` for the old default, else the
/// debug form with the request, the response and the list's rows by
/// length and first path (the bytes themselves would drown the line).
fn facts(tool: &dyn ToolView) -> String {
    let mut f = crate::tools::tutorial_facts_of(tool);
    if f == crate::tutorial::check::ToolFacts::default() {
        return "default".to_owned();
    }
    let req = f.request.take().map(|r| r.len());
    let resp = f.response.take().map(|r| r.len());
    let rows = f
        .list
        .as_mut()
        .and_then(|l| l.rows.take())
        .map(|r| (r.len(), r.first().map(|r| r.path.clone())));
    format!("{f:?} req={req:?} resp={resp:?} rows={rows:?}")
}

/// One tab's answers to the reads, as one line.
fn reads(tool: &dyn ToolView) -> String {
    format!(
        "{} intrusive={} facts={}",
        tool.title(),
        tool.tutorial().is_some_and(|t| t.intrusive_on_screen()),
        facts(tool)
    )
}

fn all_reads(app: &App) -> Vec<String> {
    app.state.tools.iter().map(|t| reads(t.as_ref())).collect()
}

#[tokio::test]
async fn every_tab_answers_the_tutorial_reads_as_before() {
    let got = all_reads(&app(false));
    let want: [&str; 17] = [
        // EG5b: `ToolFacts` gained `entity_tagged` (the tutorial's `entity has
        // tag` check), `false` wherever no tagged card is on screen; the debug
        // form of each non-default line below names it.
        r#"Dashboard intrusive=false facts=default"#,
        r#"Proxy intrusive=false facts=ToolFacts { view: "", selection: Some(Selected { id: Some(19), label: "/search?q=hexe" }), list: Some(ListFacts { shown: Some(20), total: Some(20), rows: None, editing: false, query: "", list_only: false }), request: None, response: None, attempts: None, attempt_shown: None, findings: None, settings_changed: [], task_state: None, edits_applied: [], msg_view: Some("raw"), group_attempts: None, tasks: None, recipe_tasks: None, task_check: None, withheld: None, withheld_then_filled: false, entity_tagged: false, recipe_output: None, panel_steps: None } req=Some(101) resp=Some(101) rows=Some((20, Some("/")))"#,
        r#"Recast intrusive=false facts=ToolFacts { view: "", selection: None, list: None, request: None, response: None, attempts: Some(1), attempt_shown: Some(1), findings: None, settings_changed: [], task_state: None, edits_applied: [], msg_view: None, group_attempts: None, tasks: None, recipe_tasks: None, task_check: None, withheld: Some(0), withheld_then_filled: false, entity_tagged: false, recipe_output: None, panel_steps: None } req=Some(144) resp=Some(97) rows=None"#,
        r#"Ritual intrusive=false facts=default"#,
        r#"Target intrusive=false facts=default"#,
        r#"Scanner intrusive=false facts=ToolFacts { view: "scans", selection: None, list: None, request: None, response: None, attempts: None, attempt_shown: None, findings: None, settings_changed: [], task_state: None, edits_applied: [], msg_view: None, group_attempts: None, tasks: Some(0), recipe_tasks: Some(0), task_check: None, withheld: None, withheld_then_filled: false, entity_tagged: false, recipe_output: None, panel_steps: None } req=None resp=None rows=None"#,
        r#"Transmuter intrusive=false facts=default"#,
        r#"Scry intrusive=false facts=default"#,
        r#"Logger intrusive=false facts=default"#,
        r#"Findings intrusive=false facts=default"#,
        r#"Tools intrusive=false facts=default"#,
        r#"Oracle intrusive=false facts=default"#,
        r#"Canary intrusive=false facts=default"#,
        r#"Extensions intrusive=false facts=default"#,
        r#"Settings intrusive=false facts=ToolFacts { view: "", selection: Some(Selected { id: None, label: "proxy.listen" }), list: Some(ListFacts { shown: None, total: None, rows: None, editing: false, query: "", list_only: false }), request: None, response: None, attempts: None, attempt_shown: None, findings: None, settings_changed: [], task_state: None, edits_applied: [], msg_view: None, group_attempts: None, tasks: None, recipe_tasks: None, task_check: None, withheld: None, withheld_then_filled: false, entity_tagged: false, recipe_output: None, panel_steps: None } req=None resp=None rows=None"#,
        r#"Apprentice intrusive=false facts=default"#,
        r#"host-notes: Host notes intrusive=false facts=default"#,
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

#[tokio::test]
async fn every_tab_answers_the_tutorial_reads_as_before_under_the_lens() {
    let got = all_reads(&app(true));
    let want: [&str; 17] = [
        // EG5b: `ToolFacts` gained `entity_tagged` (the tutorial's `entity has
        // tag` check), `false` wherever no tagged card is on screen; the debug
        // form of each non-default line below names it.
        r#"Dashboard intrusive=false facts=default"#,
        r#"Proxy intrusive=false facts=ToolFacts { view: "", selection: Some(Selected { id: Some(19), label: "/search?q=hexe" }), list: Some(ListFacts { shown: Some(20), total: Some(20), rows: None, editing: false, query: "", list_only: false }), request: None, response: None, attempts: None, attempt_shown: None, findings: None, settings_changed: [], task_state: None, edits_applied: [], msg_view: Some("raw"), group_attempts: None, tasks: None, recipe_tasks: None, task_check: None, withheld: None, withheld_then_filled: false, entity_tagged: false, recipe_output: None, panel_steps: None } req=Some(101) resp=Some(101) rows=Some((20, Some("/")))"#,
        r#"Recast intrusive=false facts=ToolFacts { view: "", selection: None, list: None, request: None, response: None, attempts: Some(1), attempt_shown: Some(1), findings: None, settings_changed: [], task_state: None, edits_applied: [], msg_view: None, group_attempts: None, tasks: None, recipe_tasks: None, task_check: None, withheld: Some(0), withheld_then_filled: false, entity_tagged: false, recipe_output: None, panel_steps: None } req=Some(144) resp=Some(97) rows=None"#,
        r#"Ritual intrusive=false facts=default"#,
        r#"Target intrusive=false facts=default"#,
        r#"Scanner intrusive=false facts=ToolFacts { view: "scans", selection: None, list: None, request: None, response: None, attempts: None, attempt_shown: None, findings: None, settings_changed: [], task_state: None, edits_applied: [], msg_view: None, group_attempts: None, tasks: Some(0), recipe_tasks: Some(0), task_check: None, withheld: None, withheld_then_filled: false, entity_tagged: false, recipe_output: None, panel_steps: None } req=None resp=None rows=None"#,
        r#"Transmuter intrusive=false facts=default"#,
        r#"Scry intrusive=false facts=default"#,
        r#"Logger intrusive=false facts=default"#,
        r#"Findings intrusive=false facts=default"#,
        r#"Tools intrusive=false facts=default"#,
        r#"Oracle intrusive=false facts=default"#,
        r#"Canary intrusive=false facts=default"#,
        r#"Extensions intrusive=false facts=default"#,
        r#"Settings intrusive=false facts=ToolFacts { view: "", selection: Some(Selected { id: None, label: "proxy.listen" }), list: Some(ListFacts { shown: None, total: None, rows: None, editing: false, query: "", list_only: false }), request: None, response: None, attempts: None, attempt_shown: None, findings: None, settings_changed: [], task_state: None, edits_applied: [], msg_view: None, group_attempts: None, tasks: None, recipe_tasks: None, task_check: None, withheld: None, withheld_then_filled: false, entity_tagged: false, recipe_output: None, panel_steps: None } req=None resp=None rows=None"#,
        r#"Apprentice intrusive=false facts=default"#,
        r#"host-notes: Host notes intrusive=false facts=default"#,
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

/// The rows Settings › Tutorial is handed in the pins.
fn rows() -> SettingsRows {
    SettingsRows {
        tips: vec![TipRow {
            text: "a pinned tip".to_owned(),
            shown: 1,
            max: 3,
            on: true,
        }],
        example: true,
    }
}

/// A fresh app with Settings open on its Tutorial section, where the tip
/// rows are drawn.
fn on_tutorial_section() -> App {
    let mut app = app(false);
    app.act(Action::SelectTab(ToolId::Settings.tab()));
    app.act(Action::Settings(SettingsCmd::OpenSection(
        crate::config::schema::SectionId::Tutorial,
    )));
    app.settle();
    app
}

/// Which tabs act on the Settings chapter's preview (on, then off) and on
/// the tip rows, each tab shown while it is handed them.
#[tokio::test]
async fn only_settings_acts_on_the_preview_and_the_tip_rows() {
    let mut app = on_tutorial_section();
    let got: Vec<String> = (0..app.state.tools.len())
        .map(|slot| {
            let on = step(&mut app, slot, |t| {
                if let Some(t) = t.tutorial_mut() {
                    t.tutorial_preview(true);
                }
            });
            let off = step(&mut app, slot, |t| {
                if let Some(t) = t.tutorial_mut() {
                    t.tutorial_preview(false);
                }
            });
            let rows = step(&mut app, slot, |t| {
                if let Some(t) = t.tutorial_mut() {
                    t.tutorial_rows(rows());
                }
            });
            let title = TabId::from_slot(slot)
                .and_then(|tab| app.state.tools.view(tab))
                .map_or_else(String::new, |t| t.title().to_owned());
            format!("{title} preview_on={on} preview_off={off} rows={rows}")
        })
        .collect();
    let want: [&str; 17] = [
        r#"Dashboard preview_on=- preview_off=- rows=-"#,
        r#"Proxy preview_on=- preview_off=- rows=-"#,
        r#"Recast preview_on=- preview_off=- rows=-"#,
        r#"Ritual preview_on=- preview_off=- rows=-"#,
        r#"Target preview_on=- preview_off=- rows=-"#,
        r#"Scanner preview_on=- preview_off=- rows=-"#,
        r#"Transmuter preview_on=- preview_off=- rows=-"#,
        r#"Scry preview_on=- preview_off=- rows=-"#,
        r#"Logger preview_on=- preview_off=- rows=-"#,
        r#"Findings preview_on=- preview_off=- rows=-"#,
        r#"Tools preview_on=- preview_off=- rows=-"#,
        r#"Oracle preview_on=- preview_off=- rows=-"#,
        r#"Canary preview_on=- preview_off=- rows=-"#,
        r#"Extensions preview_on=- preview_off=- rows=-"#,
        r#"Settings preview_on=- preview_off=- rows=S"#,
        r#"Apprentice preview_on=- preview_off=- rows=-"#,
        r#"host-notes: Host notes preview_on=- preview_off=- rows=-"#,
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

/// The pinned tip row reaches Settings › Tutorial's screen.
#[tokio::test]
async fn settings_draws_the_rows_it_is_handed() {
    let mut app = on_tutorial_section();
    let before = app.screen();
    assert!(!before.contains("a pinned tip"), "{before}");
    if let Some(t) = app
        .state
        .tools
        .get_mut(ToolId::Settings.index())
        .and_then(|t| t.tutorial_mut())
    {
        t.tutorial_rows(rows());
    }
    app.state.dirty = true;
    app.settle();
    let after = app.screen();
    assert!(after.contains("a pinned tip"), "{after}");
}

/// A tab answers reads and writes with the same object, or with neither
/// (`tutorial_self!` gives both accessors at once).
#[tokio::test]
async fn both_accessors_name_the_same_object() {
    let mut app = app(true);
    let mut with = Vec::new();
    for t in app.state.tools.iter_mut() {
        let read = t.tutorial().map(|m| std::ptr::from_ref(m).cast::<()>());
        let write = t
            .tutorial_mut()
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
            "Target",
            "Scanner",
            "Transmuter",
            "Findings",
            "Settings"
        ]
    );
}
