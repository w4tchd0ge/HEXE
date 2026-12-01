//! Pins of what every registered tab answers to the Mark rows and bench
//! questions (TV6b, `docs/arch/tabs-and-views.md` section 6.8), written
//! against `ToolView` as it stood before the `Marks` capability was split
//! off and kept: the 16 built-ins and a plugin tab must give exactly these
//! values, whether they answer themselves or through the old defaults.

use hexe_core::plugin::view::{config_key, PaneDecl, PaneKind, ViewId, ViewSpec};

use crate::engine::plugin_views::{ViewRow, ViewsUpdate};
use crate::engine::EngineNotice;
use crate::testkit::App;
use crate::tools::{marks_of, MarkCmd, ToolId, ToolView};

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

/// One tab's answers, as one line.
fn answers(tool: &dyn ToolView) -> String {
    let t = marks_of(tool);
    let bench: Vec<String> = t
        .bench_items()
        .iter()
        .map(|i| format!("{}|{:?}|{:?}", i.title, i.state, i.open))
        .collect();
    format!(
        "{} supported={} count={} advances={} row0={} menu={:?} bench={bench:?} active={:?}",
        tool.title(),
        t.marks_supported(),
        t.marked_count(),
        t.mark_advances(),
        t.is_marked_row(0, 0),
        t.marked_menu().and_then(|m| m.title),
        t.bench_active(),
    )
}

fn all_answers(app: &App) -> Vec<String> {
    app.state
        .tools
        .iter()
        .map(|t| answers(t.as_ref()))
        .collect()
}

#[tokio::test]
async fn every_tab_answers_the_marks_questions_as_before() {
    let got = all_answers(&app(false));
    let want: [&str; 17] = [
        r#"Dashboard supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Proxy supported=true count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Recast supported=false count=0 advances=true row0=false menu=None bench=["POST /api/login|None|RecastSelectTab(0)"] active=Some(0)"#,
        r#"Ritual supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Target supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Scanner supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Transmuter supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Comparer supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Logger supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Findings supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Tools supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Oracle supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Canary supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Extensions supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Settings supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Apprentice supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"host-notes: Host notes supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

#[tokio::test]
async fn every_tab_answers_the_marks_questions_as_before_under_the_lens() {
    let got = all_answers(&app(true));
    let want: [&str; 17] = [
        r#"Dashboard supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Proxy supported=true count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Recast supported=true count=0 advances=true row0=false menu=None bench=["POST /api/login|None|RecastSelectTab(0)"] active=Some(0)"#,
        r#"Ritual supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Target supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Scanner supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Transmuter supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Comparer supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Logger supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Findings supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Tools supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Oracle supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Canary supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Extensions supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Settings supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"Apprentice supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
        r#"host-notes: Host notes supported=false count=0 advances=false row0=false menu=None bench=[] active=None"#,
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

/// Mark, mark all, unmark and clear on `tool`, one line per step.
fn round_trip(app: &mut App, tool: ToolId) -> Vec<String> {
    let t = app.state.tools.builtin_mut(tool).unwrap();
    let mut out = Vec::new();
    let line = |tool: &dyn ToolView, step: &str, toast: Option<String>| {
        let t = marks_of(tool);
        let rows: Vec<u64> = (0..25).filter(|r| t.is_marked_row(0, *r)).collect();
        format!(
            "{step} toast={toast:?} supported={} count={} rows={rows:?} menu={:?} bench={:?}",
            t.marks_supported(),
            t.marked_count(),
            t.marked_menu().and_then(|m| m.title),
            t.bench_items().iter().map(|i| i.marked).collect::<Vec<_>>(),
        )
    };
    out.push(line(t, "start", None));
    let toast = t.marks_mut().and_then(|m| m.mark(MarkCmd::Toggle));
    out.push(line(t, "toggle", toast));
    let toast = t.marks_mut().and_then(|m| m.mark(MarkCmd::Toggle));
    out.push(line(t, "untoggle", toast));
    let toast = t.marks_mut().and_then(|m| m.mark(MarkCmd::All));
    out.push(line(t, "all", toast));
    let toast = t.marks_mut().and_then(|m| m.mark(MarkCmd::Clear));
    out.push(line(t, "clear", toast));
    out
}

#[tokio::test]
async fn proxy_marks_and_unmarks_as_before() {
    let mut app = app(true);
    let got = round_trip(&mut app, ToolId::Proxy);
    let want: [&str; 5] = [
        r#"start toast=None supported=true count=0 rows=[] menu=None bench=[]"#,
        r#"toggle toast=None supported=true count=1 rows=[1] menu=Some("Act on 1 marked") bench=[]"#,
        r#"untoggle toast=None supported=true count=0 rows=[] menu=None bench=[]"#,
        r#"all toast=None supported=true count=20 rows=[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19] menu=Some("Act on 20 marked") bench=[]"#,
        r#"clear toast=None supported=true count=0 rows=[] menu=None bench=[]"#,
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

#[tokio::test]
async fn recast_marks_and_unmarks_as_before() {
    let mut app = app(true);
    let got = round_trip(&mut app, ToolId::Recast);
    let want: [&str; 5] = [
        r#"start toast=None supported=true count=0 rows=[] menu=None bench=[false]"#,
        r#"toggle toast=None supported=true count=1 rows=[] menu=Some("Act on 1 marked") bench=[true]"#,
        r#"untoggle toast=None supported=true count=0 rows=[] menu=None bench=[false]"#,
        r#"all toast=None supported=true count=1 rows=[] menu=Some("Act on 1 marked") bench=[true]"#,
        r#"clear toast=None supported=true count=0 rows=[] menu=None bench=[false]"#,
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

/// A tab answers reads and writes with the same object, or with neither
/// (`marks_self!` gives both accessors at once).
#[tokio::test]
async fn both_accessors_name_the_same_object() {
    let mut app = app(true);
    let mut with = Vec::new();
    for t in app.state.tools.iter_mut() {
        let read = t.marks().map(|m| std::ptr::from_ref(m).cast::<()>());
        let write = t
            .marks_mut()
            .map(|m| std::ptr::from_mut(m).cast::<()>().cast_const());
        assert_eq!(read, write, "{}", t.title());
        if read.is_some() {
            with.push(t.title());
        }
    }
    assert_eq!(with, ["Proxy", "Recast", "Ritual", "Scanner"]);
}
