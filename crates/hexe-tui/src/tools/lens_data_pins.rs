//! Pins of what every registered tab answers to the lens shell's data
//! questions (TV6d, `docs/arch/tabs-and-views.md` section 6.8), written
//! against `ToolView` as it stood before the `LensData` capability was
//! split off and kept: the 16 built-ins and a plugin tab must give exactly
//! these values, whether they answer themselves or through the old
//! defaults.

use hexe_core::plugin::view::{config_key, PaneDecl, PaneKind, ViewId, ViewSpec};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::engine::plugin_views::{ViewRow, ViewsUpdate};
use crate::engine::EngineNotice;
use crate::hit::HitMap;
use crate::testkit::App;
use crate::tools::{context_line_of, ToolId, ToolView};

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
    } else {
        // ST0.b: classic-only, delete with the classic shell (the classic half).
        app.classic();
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

/// `tool`'s context line drawn by the shell's own renderer into one
/// 100-cell row, as text (trailing blanks trimmed).
fn context_text(app: &App, tool: &dyn ToolView) -> String {
    let cx = app.state.render_cx(false);
    let line = context_line_of(tool, &cx);
    let area = Rect::new(0, 0, 100, 1);
    let mut buf = Buffer::empty(area);
    let mut hits = HitMap::new();
    crate::shell::context_line::render(&line, area, &mut buf, &mut hits, &app.state.theme);
    let text: String = (0..area.width)
        .map(|x| buf.cell((x, 0)).map_or(" ", |c| c.symbol()))
        .collect();
    format!("lens={:?} [{}]", line.lens, text.trim_end())
}

/// One tab's answers, as one line.
fn answers(app: &App, tool: &dyn ToolView) -> String {
    format!(
        "{} count={:?} goes_to_id={} strip_row={} exchange={} act_rows={:?} line={}",
        tool.title(),
        tool.lens_data().and_then(|l| l.menu_count()),
        tool.lens_data().is_some_and(|l| l.goes_to_id()),
        tool.lens_data().is_some_and(|l| l.strip_row()),
        tool.lens_data()
            .and_then(|l| l.exchange_line(crate::tools::wall_now()))
            .is_some(),
        tool.lens_data()
            .and_then(|l| l.space_act_rows())
            .map(|r| r.len()),
        context_text(app, tool),
    )
}

fn all_answers(app: &App) -> Vec<String> {
    app.state
        .tools
        .iter()
        .map(|t| answers(app, t.as_ref()))
        .collect()
}

#[tokio::test]
async fn every_tab_answers_the_lens_questions_as_before() {
    let got = all_answers(&app(false));
    let want: [&str; 17] = [
        r#"Dashboard count=None goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=None [ Dashboard ▾]"#,
        r#"Proxy count=None goes_to_id=true strip_row=true exchange=false act_rows=None line=lens=Some(Traffic) [ Traffic ▾ all  proxy  sockets   / filter…                 2xx 3xx 4xx 5xx  static scope   20 flows]"#,
        r#"Recast count=None goes_to_id=false strip_row=true exchange=false act_rows=None line=lens=None [ Recast ▾ 1 POST /api/login  to https://shop.test:443                                attempts 1 200]"#,
        r#"Ritual count=None goes_to_id=false strip_row=true exchange=false act_rows=None line=lens=None [ Ritual ▾ + New tab]"#,
        r#"Target count=Some(0) goes_to_id=false strip_row=true exchange=false act_rows=None line=lens=Some(Map) [ Map ▾ surface  scope  creds   / filter…                    in scope hide:404 hide:static   0 hosts]"#,
        r#"Scanner count=Some(0) goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=None [ Scanner ▾                                                                                 0 issues]"#,
        r#"Transmuter count=None goes_to_id=false strip_row=true exchange=false act_rows=None line=lens=None [ Transmuter ▾ │ panels  recipe]"#,
        r#"Scry count=None goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=None [ Scry ▾]"#,
        r#"Logger count=None goes_to_id=true strip_row=false exchange=false act_rows=None line=lens=Some(Traffic) [ Traffic ▾ all ▾   / filter…            from proxy recast ritual ffuf  2xx 3xx 4xx 5xx pause clear…]"#,
        r#"Findings count=None goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=Some(Findings) [ Findings ▾]"#,
        r#"Tools count=Some(0) goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=Some(Jobs) [ Jobs ▾ tools  scans                                                                         0 jobs]"#,
        r#"Oracle count=None goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=Some(Signals) [ Signals ▾ oracle  canary]"#,
        r#"Canary count=Some(0) goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=Some(Signals) [ Signals ▾ oracle  canary                                                                0 canaries]"#,
        r#"Extensions count=None goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=None [ Extensions ▾]"#,
        r#"Settings count=None goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=None [ Settings ▾ / filter…]"#,
        r#"Apprentice count=Some(0) goes_to_id=false strip_row=true exchange=false act_rows=None line=lens=Some(Apprentice) [ Apprentice ▾ inbox  thread  activity  cage  memory]"#,
        r#"host-notes: Host notes count=None goes_to_id=false strip_row=true exchange=false act_rows=None line=lens=None [ Plugin ▾]"#,
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

#[tokio::test]
async fn every_tab_answers_the_lens_questions_as_before_under_the_lens() {
    let got = all_answers(&app(true));
    let want: [&str; 17] = [
        r#"Dashboard count=None goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=None [ Dashboard ▾]"#,
        r#"Proxy count=None goes_to_id=true strip_row=true exchange=true act_rows=None line=lens=Some(Traffic) [ Traffic ▾ all  proxy  sockets   / filter…                 2xx 3xx 4xx 5xx  static scope   20 flows]"#,
        r#"Recast count=None goes_to_id=false strip_row=true exchange=false act_rows=None line=lens=None [ Recast ▾ 1 POST /api/login  to https://shop.test:443                                attempts 1 200]"#,
        r#"Ritual count=None goes_to_id=false strip_row=true exchange=false act_rows=None line=lens=None [ Ritual ▾ + New tab]"#,
        r#"Target count=Some(0) goes_to_id=false strip_row=true exchange=false act_rows=None line=lens=Some(Map) [ Map ▾ surface  scope  creds   / filter…                             hide:404 hide:static   0 hosts]"#,
        r#"Scanner count=Some(0) goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=Some(Jobs) [ Jobs ▾ tools  scans · 0 tasks]"#,
        r#"Transmuter count=None goes_to_id=false strip_row=true exchange=false act_rows=None line=lens=None [ Transmuter ▾ │ panels  recipe]"#,
        r#"Scry count=None goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=None [ Scry ▾]"#,
        r#"Logger count=None goes_to_id=true strip_row=false exchange=false act_rows=None line=lens=Some(Traffic) [ Traffic ▾ all ▾   / filter…            from proxy recast ritual ffuf  2xx 3xx 4xx 5xx pause clear…]"#,
        r#"Findings count=None goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=Some(Findings) [ Findings ▾]"#,
        r#"Tools count=Some(0) goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=Some(Jobs) [ Jobs ▾ tools  scans                                                                         0 jobs]"#,
        r#"Oracle count=None goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=Some(Signals) [ Signals ▾ oracle  canary]"#,
        r#"Canary count=Some(0) goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=Some(Signals) [ Signals ▾ oracle  canary                                                                0 canaries]"#,
        r#"Extensions count=None goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=None [ Extensions ▾]"#,
        r#"Settings count=None goes_to_id=false strip_row=false exchange=false act_rows=None line=lens=None [ Settings ▾ / filter…]"#,
        r#"Apprentice count=Some(0) goes_to_id=false strip_row=true exchange=false act_rows=None line=lens=Some(Apprentice) [ Apprentice ▾ inbox  thread  activity  cage  memory]"#,
        r#"host-notes: Host notes count=None goes_to_id=false strip_row=true exchange=false act_rows=None line=lens=None [ Plugin ▾]"#,
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

/// A tab answers reads and writes with the same object, or with neither
/// (`lens_data_self!` gives both accessors at once).
#[tokio::test]
async fn both_accessors_name_the_same_object() {
    let mut app = app(true);
    let mut with = Vec::new();
    for t in app.state.tools.iter_mut() {
        let read = t.lens_data().map(|m| std::ptr::from_ref(m).cast::<()>());
        let write = t
            .lens_data_mut()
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
            "Settings",
            "Apprentice",
            "host-notes: Host notes",
        ]
    );
}
