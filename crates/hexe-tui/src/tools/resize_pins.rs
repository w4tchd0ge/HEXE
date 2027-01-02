//! Pins of what every registered tab answers to the resize and layout
//! questions (TV6a, `docs/arch/tabs-and-views.md` section 6.8), written
//! against `ToolView` as it stood before the `Resizable` capability was
//! split off and kept: the 16 built-ins and a plugin tab must give exactly
//! these values, whether they answer themselves or through their `PaneSet`.

use hexe_core::plugin::view::{config_key, PaneDecl, PaneKind, SplitDecl, ViewId, ViewSpec};
use ratatui::layout::Rect;

use crate::engine::plugin_views::{ViewRow, ViewsUpdate};
use crate::engine::EngineNotice;
use crate::testkit::App;
use crate::tools::ToolId;

/// The layout area the pins resize in.
const AREA: Rect = Rect::new(0, 1, 120, 28);

/// A fresh app at 120x30 with one plugin tab after the 16 built-ins.
fn app() -> App {
    let mut app = App::sized(120, 30);
    let mut spec = ViewSpec::new(
        ViewId::new("hosts").unwrap(),
        "Host notes",
        vec![
            PaneDecl::new("Hosts", PaneKind::List),
            PaneDecl::new("Notes", PaneKind::KeyValue),
        ],
    );
    spec.split = SplitDecl::cols(&[40, 60]);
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
    app
}

/// One tab's answers, as one line.
fn answers(t: &dyn crate::tools::ToolView) -> String {
    format!(
        "{} views={:?} persist={:?} pair0={:?} pair1={:?} tree0={} tree1={} ratio={:?} horiz0={} why={:?}",
        t.title(),
        t.resizable().layout_views(),
        t.resizable().split_persist(),
        t.resizable().view_pair(0),
        t.resizable().view_pair(1),
        t.resizable().view_tree(0).is_some(),
        t.resizable().view_tree(1).is_some(),
        t.resizable().split_ratio(),
        t.resizable().split_boundary_horizontal(0, AREA),
        t.resizable().no_split_reason(),
    )
}

#[test]
fn every_tab_answers_the_resize_questions_as_before() {
    let app = app();
    let got: Vec<String> = app
        .state
        .tools
        .iter()
        .map(|t| answers(t.as_ref()))
        .collect();
    let want: [&str; 16] = [
        // ST0: Proxy and Logger answer as the lens list (no first-frame
        // flag left them on the classic split before a frame).
        r#"Proxy views=["main"] persist=(None, None) pair0=(None, None) pair1=(None, None) tree0=false tree1=false ratio=[55, 50, 0, 0] horiz0=true why="one pane here · open the exchange""#,
        r#"Recast views=["main"] persist=(None, None) pair0=(None, None) pair1=(None, None) tree0=false tree1=false ratio=[50, 50, 55] horiz0=false why="one pane here""#,
        r#"Ritual views=["positions", "results"] persist=(None, None) pair0=(None, None) pair1=(None, None) tree0=true tree1=false ratio=[60, 40, 50, 50] horiz0=false why="one pane here""#,
        // ST0.c: Target answers as the lens Map (its tree alone before a
        // frame sets the level), not the classic Site map's four panes.
        r#"Target views=["services", "map"] persist=(None, None) pair0=(None, None) pair1=(None, None) tree0=true tree1=false ratio=[0] horiz0=false why="the tree alone under 100 columns · the peek keeps its size""#,
        r#"Scanner views=["main"] persist=(None, None) pair0=(None, None) pair1=(None, None) tree0=true tree1=false ratio=[0, 0, 0, 0] horiz0=true why="one pane here""#,
        r#"Transmuter views=["main", "recipe_shelf", "recipe_two"] persist=(None, None) pair0=(None, None) pair1=(None, None) tree0=true tree1=true ratio=[0, 0] horiz0=true why="one pane here""#,
        r#"Scry views=["main"] persist=(None, None) pair0=(None, None) pair1=(None, None) tree0=false tree1=false ratio=[35] horiz0=true why="one pane here""#,
        r#"Logger views=["main"] persist=(None, None) pair0=(None, None) pair1=(None, None) tree0=false tree1=false ratio=[55, 50, 0, 0] horiz0=true why="one pane here · peek or exchange""#,
        r#"Findings views=["main"] persist=(None, None) pair0=(None, None) pair1=(None, None) tree0=false tree1=false ratio=[50, 55] horiz0=true why="one pane here""#,
        // JB: the output stands beside the sections, not under a table
        // (`docs/ux/jobs.md` §12.3).
        r#"Tools views=["main"] persist=(None, None) pair0=(None, None) pair1=(None, None) tree0=true tree1=false ratio=[0, 0] horiz0=false why="one pane here""#,
        r#"Signals views=["main"] persist=(None, None) pair0=(None, None) pair1=(None, None) tree0=true tree1=false ratio=[0, 0] horiz0=false why="one pane here""#,
        r#"Extensions views=["main"] persist=(None, None) pair0=(None, None) pair1=(None, None) tree0=true tree1=false ratio=[0, 0] horiz0=false why="one pane here""#,
        r#"Settings views=["main"] persist=(None, None) pair0=(None, None) pair1=(None, None) tree0=true tree1=false ratio=[0, 0] horiz0=false why="one pane here""#,
        r#"Apprentice views=["main"] persist=(None, None) pair0=(None, None) pair1=(None, None) tree0=true tree1=false ratio=[0, 0] horiz0=false why="one pane here""#,
        r#"Replay as views=["main"] persist=(None, None) pair0=(None, None) pair1=(None, None) tree0=false tree1=false ratio=[0, 0] horiz0=false why="drag a column's edge here""#,
        r#"host-notes: Host notes views=["main", "stacked"] persist=(None, None) pair0=(None, None) pair1=(None, None) tree0=true tree1=true ratio=[0, 0] horiz0=false why="one pane here""#,
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

/// Resize, snapshot, restore, toggle, reset and apply on `tool`, one line
/// per step.
fn round_trip(app: &mut App, tool: ToolId) -> Vec<String> {
    let t = app.state.tools.builtin_mut(tool).unwrap();
    let mut out = Vec::new();
    let before = t.resizable().split_ratio();
    out.push(format!(
        "start {before:?} {:?}",
        t.resizable().split_persist()
    ));
    t.resizable_mut().resize_split(0, 10, AREA);
    let resized = t.resizable().split_ratio();
    out.push(format!(
        "resized {resized:?} {:?}",
        t.resizable().split_persist()
    ));
    t.resizable_mut().resize_split(0, 7, AREA);
    t.resizable_mut().restore_split_ratio(&resized);
    assert_eq!(t.resizable().split_ratio(), resized, "a snapshot restores");
    t.resizable_mut().restore_split_ratio(&before);
    assert_eq!(
        t.resizable().split_ratio(),
        before,
        "the first snapshot restores"
    );
    t.resizable_mut().resize_focused_split(-6, AREA);
    out.push(format!(
        "focused {:?} {:?}",
        t.resizable().split_ratio(),
        t.resizable().split_persist()
    ));
    t.resizable_mut().toggle_split();
    out.push(format!(
        "toggled {:?} {:?}",
        t.resizable().split_ratio(),
        t.resizable().view_pair(0)
    ));
    t.resizable_mut().toggle_split_at(0);
    out.push(format!(
        "toggled at {:?} {:?}",
        t.resizable().split_ratio(),
        t.resizable().view_pair(0)
    ));
    t.resizable_mut().reset_split(0);
    out.push(format!(
        "reset {:?} {:?}",
        t.resizable().split_ratio(),
        t.resizable().split_persist()
    ));
    t.resizable_mut().apply_split(None, Some(&[30, 70]));
    out.push(format!(
        "applied {:?} {:?}",
        t.resizable().split_ratio(),
        t.resizable().split_persist()
    ));
    t.resizable_mut().apply_view_pair(1, None, Some(&[10, 90]));
    t.resizable_mut().apply_view_pair(0, None, Some(&[45, 55]));
    out.push(format!(
        "pair {:?} {:?}",
        t.resizable().split_ratio(),
        t.resizable().view_pair(0)
    ));
    out
}

#[test]
fn a_flat_tool_resizes_and_restores_as_before() {
    let mut app = app();
    let got = round_trip(&mut app, ToolId::Extensions);
    let want: [&str; 8] = [
        "start [0, 0] (None, None)",
        "resized [0, 2, 53, 47] (None, Some([53, 47]))",
        "focused [0, 2, 40, 60] (None, Some([40, 60]))",
        "toggled [2, 2, 40, 60] (Some(Rows), Some([40, 60]))",
        "toggled at [1, 2, 40, 60] (Some(Cols), Some([40, 60]))",
        "reset [1, 0] (Some(Cols), None)",
        "applied [1, 2, 30, 70] (Some(Cols), Some([30, 70]))",
        "pair [1, 2, 45, 55] (Some(Cols), Some([45, 55]))",
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

#[test]
fn a_hand_rolled_tool_resizes_and_restores_as_before() {
    let mut app = app();
    // The list's `│` beside the exchange column; with Traffic's page the
    // pair is under the list (`layout_tests`).
    app.act(crate::action::Action::History(
        crate::action::HistoryAction::Places,
    ))
    .settle();
    let got = round_trip(&mut app, ToolId::Proxy);
    // ST0: the lens list's `│` (the third value) moves, never the removed
    // classic detail split; E3 adds the stacked share (the fourth).
    let want: [&str; 8] = [
        "start [55, 50, 0, 0] (None, None)",
        "resized [55, 50, 56, 0] (None, Some([55, 50, 56]))",
        "focused [55, 50, 43, 0] (None, Some([55, 50, 43]))",
        "toggled [55, 50, 43, 0] (Some(Rows), Some([55, 50, 43]))",
        "toggled at [55, 50, 43, 0] (Some(Cols), Some([55, 50, 43]))",
        "reset [55, 50, 0, 0] (Some(Cols), Some([55, 50]))",
        "applied [30, 70, 0, 0] (Some(Cols), Some([30, 70]))",
        "pair [45, 55, 0, 0] (Some(Cols), Some([45, 55]))",
    ];
    assert_eq!(got, want, "\n{}\n", got.join("\n"));
}

/// A tab answers reads and writes with the same object: itself, or its
/// `PaneSet` (`resizable_self!` gives both accessors at once).
#[test]
fn both_accessors_name_the_same_object() {
    let mut app = app();
    let mut seen = 0;
    for t in app.state.tools.iter_mut() {
        let read = std::ptr::from_ref(t.resizable()).cast::<()>();
        let write = std::ptr::from_mut(t.resizable_mut()).cast::<()>();
        assert_eq!(read, write.cast_const(), "{}", t.title());
        seen += 1;
    }
    assert_eq!(seen, 16);
}
