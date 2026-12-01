//! Pins of what every registered tab answers as a source (TV6c,
//! `docs/arch/tabs-and-views.md` section 6.8), written against `ToolView`
//! as it stood before the `Sources` capability was split off and kept: the
//! 16 built-ins and a plugin tab must give the same insertion host and
//! target, the same Comparer, Render, finding, Quick Cast and Scry sources,
//! the same graph node and selection and the same toasts, whether a tab
//! answers itself or through the old defaults.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use hexe_core::graph::view::EntityRef;
use hexe_core::graph::{Count, HistoryFilter, NodeId, Pivot, PivotAction, PivotGroup};
use hexe_core::plugin::view::{config_key, PaneDecl, PaneKind, ViewId, ViewSpec};

use crate::engine::plugin_views::{ViewRow, ViewsUpdate};
use crate::engine::EngineNotice;
use crate::testkit::App;
use crate::tools::{ComparePart, ToolId, ToolView};

/// The receiver of a tab's source reads.
fn src(tool: &dyn ToolView) -> &dyn crate::tools::Sources {
    crate::tools::sources_of(tool)
}

/// True when the tab hosts insertion mode from its focused pane.
fn hosts(tool: &mut dyn ToolView) -> bool {
    tool.sources_mut()
        .and_then(|s| s.insertion_host())
        .is_some()
}

/// Tells the tab Scry's anchor A is `key`.
fn anchor(tool: &mut dyn ToolView, key: Option<&str>) {
    if let Some(s) = tool.sources_mut() {
        s.scry_anchor_changed(key);
    }
}

/// A fresh app at 120x30 with one plugin tab after the 16 built-ins, the
/// Proxy holding twenty rows (one selected) and Recast one cast tab with a
/// response; every other tab is as it starts.
fn app() -> App {
    let mut app = App::sized(120, 30);
    app.state.proxy.history = Some(20);
    app.state.tools[ToolId::Proxy.index()] =
        Box::new(crate::tools::proxy::tests::twenty_rows_one_selected());
    app.state.tools[ToolId::Recast.index()] =
        Box::new(crate::tools::recast::tests::tab_with_response());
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

/// One tab's answers to every source read, as one line. Messages are
/// given by length, so the line stays readable.
fn reads(tool: &mut dyn ToolView) -> String {
    let host = hosts(tool);
    let s = src(tool);
    let compare = |part| {
        s.compare_source(part)
            .map(|c| (c.label, c.bytes.len(), c.origin, c.pasted))
    };
    let finding = s
        .finding_source()
        .map(|f| (f.title, f.url, f.highlight.is_some(), f.as_sent));
    let quick = s.quick_cast_source().map(|q| {
        (
            q.message.len(),
            q.span,
            q.target,
            q.point.is_some(),
            q.base_row,
        )
    });
    let scry = s.scry_source().map(|i| {
        (
            i.label,
            i.request.map(|m| m.len()),
            i.response.map(|m| m.len()),
            i.key,
        )
    });
    let marks = s
        .scry_marks()
        .map(|m| (m.marked.len(), m.selected.is_some()));
    let selection = s
        .graph_selection()
        .map(|g| (g.message.len(), g.span, g.target));
    format!(
        "host={host} target={:?} base_row={:?} compare_req={:?} compare_resp={:?} \
         render={:?} finding={finding:?} no_response={:?} node={:?} selection={selection:?} \
         note={:?} quick={quick:?} scry={scry:?} scry_marks={marks:?}",
        s.insertion_target(),
        s.insertion_base_row(),
        compare(ComparePart::Request),
        compare(ComparePart::Response),
        s.render_source().map(|r| (r.bytes.len(), r.selection)),
        s.no_response_toast(),
        s.graph_node(),
        s.payload_note(),
    )
}

/// Every tab's reads with each of its panes focused in turn.
fn all_reads(app: &mut App) -> Vec<String> {
    let mut out = Vec::new();
    for t in app.state.tools.iter_mut() {
        let panes = t.panes().specs().len().max(1);
        for pane in 0..panes {
            let _ = t.focus_pane(pane);
            let line = reads(t.as_mut());
            out.push(format!("{}[{pane}] {line}", t.title()));
        }
    }
    out
}

#[tokio::test]
async fn every_tab_answers_the_source_reads_as_before() {
    let got = all_reads(&mut app());
    let want: [&str; 42] = [
        r#"Dashboard[0] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Dashboard[1] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Proxy[0] host=false target=Some(Target { scheme: Https, host: "www.example.com", port: 443, sni_override: None }) base_row=Some(HistoryId(2)) compare_req=Some(("Proxy #2 · request", 103, Some(CompareOrigin { id: HistoryId(2), source: Some(Proxy) }), false)) compare_resp=Some(("Proxy #2 · response", 101, Some(CompareOrigin { id: HistoryId(2), source: Some(Proxy) }), false)) render=None finding=Ok(("GET /api/v1/users/42", Some("https://www.example.com/api/v1/users/42"), false, false)) no_response="No response here · select a row with one" node=Some(Node(Request(HistoryId(2)))) selection=None note=None quick=Err("focus a request first") scry=Some(("Traffic #2 · 404", Some(103), Some(101), Some("history:2"))) scry_marks=None"#,
        r#"Proxy[1] host=true target=Some(Target { scheme: Https, host: "www.example.com", port: 443, sni_override: None }) base_row=Some(HistoryId(2)) compare_req=Some(("Proxy #2 › Request", 103, Some(CompareOrigin { id: HistoryId(2), source: Some(Proxy) }), false)) compare_resp=None render=None finding=Ok(("GET /api/v1/users/42", Some("https://www.example.com/api/v1/users/42"), false, false)) no_response="No response here · select a row with one" node=Some(Node(Request(HistoryId(2)))) selection=None note=None quick=Ok((103, Span { start: 0, end: 0 }, Target { scheme: Https, host: "www.example.com", port: 443, sni_override: None }, false, None)) scry=Some(("Traffic #2 · 404", Some(103), Some(101), Some("history:2"))) scry_marks=None"#,
        r#"Proxy[2] host=false target=Some(Target { scheme: Https, host: "www.example.com", port: 443, sni_override: None }) base_row=Some(HistoryId(2)) compare_req=Some(("Proxy #2 › Response", 101, Some(CompareOrigin { id: HistoryId(2), source: Some(Proxy) }), false)) compare_resp=None render=None finding=Ok(("GET /api/v1/users/42", Some("https://www.example.com/api/v1/users/42"), false, false)) no_response="No response here · select a row with one" node=Some(Node(Request(HistoryId(2)))) selection=None note=None quick=Err("focus a request first") scry=Some(("Traffic #2 · 404", Some(103), Some(101), Some("history:2"))) scry_marks=None"#,
        r#"Recast[0] host=true target=Some(Target { scheme: Https, host: "shop.test", port: 443, sni_override: None }) base_row=None compare_req=None compare_resp=Some(("Recast #1 › Response", 97, None, false)) render=None finding=Ok(("POST /api/login", Some("https://shop.test/api/login"), false, false)) no_response="No response yet · send the request first" node=None selection=None note=Some("Recast #1") quick=Ok((144, Span { start: 0, end: 0 }, Target { scheme: Https, host: "shop.test", port: 443, sni_override: None }, false, None)) scry=Some(("Recast POST /api/login · #1 · 200", Some(144), Some(97), Some("recast:1:0"))) scry_marks=None"#,
        r#"Recast[1] host=false target=Some(Target { scheme: Https, host: "shop.test", port: 443, sni_override: None }) base_row=None compare_req=None compare_resp=Some(("Recast #1 › Response", 97, None, false)) render=None finding=Ok(("POST /api/login", Some("https://shop.test/api/login"), false, false)) no_response="No response yet · send the request first" node=None selection=None note=Some("Recast #1") quick=Err("focus a request first") scry=Some(("Recast POST /api/login · #1 · 200", Some(144), Some(97), Some("recast:1:0"))) scry_marks=None"#,
        r#"Ritual[0] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Ritual[1] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Target[0] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Target[1] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Target[2] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Target[3] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Scanner[0] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no issue selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=Some((0, false))"#,
        r#"Scanner[1] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no issue selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=Some((0, false))"#,
        r#"Scanner[2] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no issue selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=Some((0, false))"#,
        r#"Transmuter[0] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Comparer[0] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Comparer[1] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Comparer[2] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Comparer[3] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Logger[0] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Logger[1] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Logger[2] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Findings[0] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("already evidence here") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Findings[1] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("already evidence here") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Findings[2] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("already evidence here") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Tools[0] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Tools[1] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Oracle[0] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no interaction selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Canary[0] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Canary[1] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Canary[2] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Canary[3] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Extensions[0] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Extensions[1] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Settings[0] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Settings[1] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Apprentice[0] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"Apprentice[1] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"host-notes: Host notes[0] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
        r#"host-notes: Host notes[1] host=false target=None base_row=None compare_req=None compare_resp=None render=None finding=Err("no request selected") no_response="No response here · select a row with one" node=None selection=None note=None quick=Err("focus a request first") scry=None scry_marks=None"#,
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

/// The pivots handed to every tab's `adjust_pivots`.
fn pivots() -> Vec<Pivot> {
    vec![Pivot::counted(
        PivotGroup::Related,
        "→ requests under /account",
        PivotAction::FilterHistory(HistoryFilter::requests_under(
            &["192.0.2.10".to_owned()],
            Some(443),
            Some("/account"),
        )),
        Count::Exact(3),
    )]
}

/// A fresh tab keeps the pivots the world answered, for its own node (if
/// it has one) and for a node that is not its own.
#[tokio::test]
async fn a_fresh_tab_keeps_the_pivots_as_answered() {
    let app = app();
    for t in app.state.tools.iter() {
        let s = src(t.as_ref());
        let other = EntityRef::from_node(NodeId::Host("x".into()));
        for entity in s.graph_node().into_iter().chain([other]) {
            let mut got = pivots();
            s.adjust_pivots(&entity, &mut got);
            assert_eq!(got, pivots(), "{} {entity:?}", t.title());
        }
    }
}

/// Which tabs change state when Scry's anchor A is set and cleared.
#[tokio::test]
async fn only_recast_badges_the_scry_anchor() {
    let mut app = app();
    let got: Vec<String> = app
        .state
        .tools
        .iter_mut()
        .map(|t| {
            let before = state(t.as_ref());
            anchor(t.as_mut(), Some("recast:1:0"));
            let set = state(t.as_ref());
            anchor(t.as_mut(), None);
            let cleared = state(t.as_ref());
            format!(
                "{} set={} cleared={}",
                t.title(),
                if set == before { '-' } else { 'D' },
                if cleared == before { '-' } else { 'D' },
            )
        })
        .collect();
    let want: [&str; 17] = [
        r#"Dashboard set=- cleared=-"#,
        r#"Proxy set=- cleared=-"#,
        r#"Recast set=D cleared=-"#,
        r#"Ritual set=- cleared=-"#,
        r#"Target set=- cleared=-"#,
        r#"Scanner set=- cleared=-"#,
        r#"Transmuter set=- cleared=-"#,
        r#"Comparer set=- cleared=-"#,
        r#"Logger set=- cleared=-"#,
        r#"Findings set=- cleared=-"#,
        r#"Tools set=- cleared=-"#,
        r#"Oracle set=- cleared=-"#,
        r#"Canary set=- cleared=-"#,
        r#"Extensions set=- cleared=-"#,
        r#"Settings set=- cleared=-"#,
        r#"Apprentice set=- cleared=-"#,
        r#"host-notes: Host notes set=- cleared=-"#,
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

/// A tab answers reads and writes with the same object, or with neither
/// (`sources_self!` gives both accessors at once).
#[tokio::test]
async fn both_accessors_name_the_same_object() {
    let mut app = app();
    let mut with = Vec::new();
    for t in app.state.tools.iter_mut() {
        let read = t.sources().map(|m| std::ptr::from_ref(m).cast::<()>());
        let write = t
            .sources_mut()
            .map(|m| std::ptr::from_mut(m).cast::<()>().cast_const());
        assert_eq!(read, write, "{}", t.title());
        if read.is_some() {
            with.push(t.title().to_owned());
        }
    }
    assert_eq!(
        with,
        [
            "Proxy", "Recast", "Ritual", "Target", "Scanner", "Comparer", "Logger", "Findings",
            "Oracle", "Canary"
        ]
    );
}
