//! PL: contained pane-layout fixes on today's split mechanism — the
//! `layout.split_toggle` gate (no gutter, no write), restores that reach the
//! view a saved ratio belongs to (Target › Services, Oracle › Interactions,
//! Ritual), and the new gutters (Ritual › Positions and Results, Tools/Jobs,
//! Scanner's Scan tasks │ Issues, Findings' Detail │ Viewer): drag, keyboard
//! resize, persistence round trips and every screen size.

use std::time::Duration;

use crate::action::Action;
use crate::app::AppState;
use crate::hit::HitTarget;
use crate::testkit::{App, RealEngine};
use crate::tools::ritual::actions::{RitualCmd, RitualView};
use crate::tools::target::actions::TargetCmd;
use crate::tools::{Orientation, ToolId};

/// The sizes every gutter test runs at (60×16 is the smallest supported).
const SIZES: [(u16, u16); 5] = [(60, 16), (80, 24), (120, 40), (160, 45), (200, 60)];

/// A cell of `tool`'s gutter `boundary`, if the frame recorded one.
fn gutter(app: &App, tool: ToolId, boundary: usize) -> Option<(u16, u16)> {
    let (w, h) = app.size();
    let want = tool.tab();
    for y in 0..h {
        for x in 0..w {
            if let Some(HitTarget::PaneGutter {
                tool: t,
                boundary: b,
            }) = app.hits().hit(x, y)
            {
                if *t == want && *b == boundary {
                    return Some((x, y));
                }
            }
        }
    }
    None
}

/// Every gutter boundary `tool` recorded, sorted.
fn boundaries(app: &App, tool: ToolId) -> Vec<usize> {
    let want = tool.tab();
    let mut v: Vec<usize> = app
        .hits()
        .regions()
        .iter()
        .filter_map(|(_, t)| match t {
            HitTarget::PaneGutter { tool: t, boundary } if *t == want => Some(*boundary),
            _ => None,
        })
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

fn ratio(app: &App, tool: ToolId) -> Vec<u16> {
    app.state.tools[tool.index()].resizable().split_ratio()
}

fn persisted(app: &App, tool: ToolId) -> (Option<Orientation>, Option<Vec<u16>>) {
    app.state.tools[tool.index()].resizable().split_persist()
}

/// `app` on `tool`, drawn.
fn on(mut app: App, tool: ToolId) -> App {
    app.act(Action::SelectTab(tool.tab())).settle();
    app
}

fn sized(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.lens();
    app
}

/// Drags gutter `boundary` by `by` cells along its axis (`rows`: up/down).
fn drag_by(app: &mut App, tool: ToolId, boundary: usize, by: i32, rows: bool) {
    let Some((x, y)) = gutter(app, tool, boundary) else {
        panic!("no gutter {boundary}\n{}", app.screen());
    };
    let (w, h) = app.size();
    let shift = |v: u16, max: u16| {
        let n = i32::from(v) + by;
        u16::try_from(n.clamp(0, i32::from(max) - 1)).unwrap_or(v)
    };
    let to = if rows {
        (x, shift(y, h))
    } else {
        (shift(x, w), y)
    };
    app.drag((x, y), to).settle();
}

// ---- 1: the toggle gate ----------------------------------------------------------

fn config_from(text: &str) -> crate::config::Config {
    match crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-pl-test"),
        &crate::config::Sources {
            config: Some(text.to_owned()),
            keymap: Some(String::new()),
            theme: None,
        },
    ) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    }
}

/// Views that draw no split: `layout.split_toggle` (and grow/shrink) is a
/// no-op that says why, and nothing is set to save.
#[test]
fn split_toggle_is_a_noop_where_no_split_is_drawn() {
    for tool in [ToolId::Settings, ToolId::Transmuter, ToolId::Oast] {
        let mut app = on(sized(120, 40), tool);
        assert!(boundaries(&app, tool).is_empty(), "{tool:?} drew a gutter");
        let before = persisted(&app, tool);
        for a in [Action::SplitToggle, Action::PaneGrow, Action::PaneShrink] {
            app.act(a.clone()).settle();
            assert_eq!(persisted(&app, tool), before, "{tool:?} {a:?} changed");
        }
        let toast = app.toast();
        assert!(toast.contains("one pane here"), "{tool:?}: {toast}");
    }
    // Ritual's setup, one pane at a time below 100 cells, and Target's Site
    // map, Scope.
    let mut app = sized(80, 24);
    app.install(Box::new(
        crate::tools::ritual::tests::results_with_response(),
    ));
    let mut app = on(app, ToolId::Ritual);
    for v in [RitualView::Payloads, RitualView::Options] {
        app.act(Action::Ritual(RitualCmd::Show(v))).settle();
        let before = persisted(&app, ToolId::Ritual);
        app.act(Action::SplitToggle).settle();
        assert_eq!(persisted(&app, ToolId::Ritual), before, "{v:?}");
    }
    let mut app = on(sized(120, 40), ToolId::Target);
    for cmd in [TargetCmd::ShowSiteMap, TargetCmd::ShowScope] {
        app.act(Action::Target(cmd)).settle();
        app.act(Action::SplitToggle).settle();
        assert_eq!(persisted(&app, ToolId::Target), (None, None), "{cmd:?}");
    }
}

/// A split whose axis follows the width (Scanner) does not turn: the toggle
/// says so and leaves nothing to save.
#[test]
fn a_toggle_on_a_width_driven_split_saves_nothing() {
    let mut app = sized(120, 40);
    app.install(Box::new(crate::tools::scanner::tests::populated()));
    let mut app = on(app, ToolId::Scanner);
    assert!(!boundaries(&app, ToolId::Scanner).is_empty());
    app.act(Action::SplitToggle).settle();
    assert_eq!(persisted(&app, ToolId::Scanner), (None, None));
    assert!(app.toast().contains("follows the width"), "{}", app.toast());
}

/// The toggle where no split is drawn leaves `config.toml` byte for byte as
/// it was (the real engine's write queue is live: the control toggle on
/// Recast is written).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gated_toggle_never_writes_the_config() {
    use sha2::Digest;
    let mut rig = RealEngine::start().await;
    let file = rig.dir.path().join(crate::config::CONFIG_FILE);
    let original = "# user config\n[proxy]\nlisten = \"127.0.0.1:8080\"\n";
    if let Err(e) = std::fs::write(&file, original) {
        panic!("{e}");
    }
    let sum = |f: &std::path::Path| {
        let bytes = std::fs::read(f).unwrap_or_default();
        sha2::Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let before = sum(&file);
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.state.config_file = Some(file.clone());
    for tool in [ToolId::Settings, ToolId::Transmuter, ToolId::Oast] {
        app.act(Action::SelectTab(tool.tab())).settle();
        app.act(Action::SplitToggle).settle();
        // With the keys on the left panel the key is the panel's, which is
        // a layout choice and written.
        if !app.state.panel_has_keys() {
            app.act(Action::PaneGrow).settle();
        }
    }
    app.act(Action::SelectTab(ToolId::Target.tab())).settle();
    app.act(Action::Target(TargetCmd::ShowSiteMap)).settle();
    app.act(Action::SplitToggle).settle();
    for _ in 0..5 {
        app.pump(&mut rig, Duration::from_millis(100)).await;
    }
    assert_eq!(sum(&file), before, "config.toml changed");
    // Control: a split that is drawn is written (Recast's turn is a layout
    // choice, `[ui] recast_layout`, since playtest E3: its divider moves).
    app.act(Action::SelectTab(ToolId::Recast.tab())).settle();
    app.act(Action::RecastNewTab).settle();
    app.act(Action::PaneGrow).settle();
    let mut written = false;
    for _ in 0..crate::testkit::engine::polls(100) {
        app.pump(&mut rig, Duration::from_millis(100)).await;
        if sum(&file) != before {
            written = true;
            break;
        }
    }
    assert!(written, "the control toggle was never written");
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    assert!(text.starts_with(original), "{text}");
    assert!(text.contains("[layout.recast]"), "{text}");
    assert!(!text.contains("[layout.settings]"), "{text}");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Playtest E3: Recast's turn inside Resize panes writes `[ui]
/// recast_layout`, and the reload that follows keeps the share moved in
/// the mode (it is written first, on the same queue), not the file's
/// older one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recast_turn_in_resize_panes_keeps_the_moved_share() {
    use crate::shell::quick_menu::ShellCmd;
    use crate::tools::recast::layout::RecastLayout;
    let mut rig = RealEngine::start().await;
    let dir = rig.dir.path().to_path_buf();
    let file = dir.join(crate::config::CONFIG_FILE);
    let original = "[layout.recast]\nratio = [70, 30]\n";
    if let Err(e) = std::fs::write(&file, original) {
        panic!("{e}");
    }
    let config = crate::config::load(&dir).unwrap_or_else(|e| panic!("{e}"));
    let mut app = App::sized(80, 24);
    app.attach(&rig);
    app.state.config_file = Some(file.clone());
    let _ = app.state.config_loaded(&std::sync::Arc::new(config), true);
    app.lens();
    app.act(Action::SelectTab(ToolId::Recast.tab())).settle();
    app.act(Action::RecastNewTab).settle();
    let share = |app: &App| {
        app.state
            .tools
            .view(ToolId::Recast.tab())
            .map(|t| t.resizable().split_ratio())
            .and_then(|r| r.first().copied())
    };
    assert_eq!(share(&app), Some(70));
    app.act(Action::Shell(ShellCmd::ResizePanes)).settle();
    for _ in 0..4 {
        app.act(Action::Shell(ShellCmd::ResizeMove {
            dx: -1,
            dy: 0,
            far: false,
        }))
        .settle();
    }
    let moved = share(&app);
    assert!(moved.is_some_and(|p| p < 70), "{moved:?}");
    app.act(Action::Shell(ShellCmd::ResizeTurn)).settle();
    let mut saved = false;
    for _ in 0..crate::testkit::engine::polls(100) {
        app.pump(&mut rig, Duration::from_millis(100)).await;
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        if text.contains("recast_layout = \"stacked\"") && app.state.recast_layout_write.is_none() {
            saved = true;
            break;
        }
    }
    assert!(
        saved,
        "{}",
        std::fs::read_to_string(&file).unwrap_or_default()
    );
    // The reload has been applied: the layout and the moved share hold.
    for _ in 0..5 {
        app.pump(&mut rig, Duration::from_millis(100)).await;
    }
    let r = app
        .state
        .tools
        .view(ToolId::Recast.tab())
        .and_then(|t| t.lens_data())
        .and_then(|l| l.recast_layout());
    assert_eq!(r, Some(RecastLayout::Stacked));
    assert_eq!(share(&app), moved, "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---- 2–4: restores reach their view --------------------------------------------------

fn started(config: &str, w: u16, h: u16) -> App {
    let state = AppState::from_config(&config_from(config));
    App::with_state(state, w, h)
}

/// Bug 3: `[layout.oast]` is kept while Signals has nothing to show and
/// applied when its messages show.
#[test]
fn oracle_layout_is_kept_while_it_starts_off() {
    let mut app = started(
        "[layout.oast]\norientation = \"cols\"\nratio = [30, 70]\n",
        120,
        40,
    );
    assert_eq!(
        persisted(&app, ToolId::Oast),
        (Some(Orientation::Cols), Some(vec![30, 70]))
    );
    app = on(app, ToolId::Oast);
    assert!(
        boundaries(&app, ToolId::Oast).is_empty(),
        "nothing planted: no split"
    );
    if let Some(t) = app.state.tools.get_mut(ToolId::Oast.index()) {
        crate::tools::signals::tests::fill(t.as_mut());
    }
    app.state.dirty = true;
    app.settle();
    let Some((x, _)) = gutter(&app, ToolId::Oast, 0) else {
        panic!("{}", app.screen());
    };
    // 30 % of what the list on the left bar leaves.
    let left = crate::shell::levels::rail_width(app.size().0, None);
    let share = f32::from(x - left) / f32::from(120 - left);
    assert!((share - 0.3).abs() < 0.03, "{x}: {share}\n{}", app.screen());
}

/// A layout saved for the Canary tab, which is in Signals now, loads without
/// an error or a warning and leaves the one of `[layout.oast]` as it is.
#[test]
fn a_saved_canary_layout_still_loads() {
    let text = "[layout.canary]\norientation = \"rows\"\nratio = [40, 30, 30]\n\
                [layout.canary.hits]\nratio = [50, 50]\n\
                [layout.oast]\norientation = \"cols\"\nratio = [30, 70]\n";
    let config = config_from(text);
    assert!(config.warnings.is_empty(), "{:?}", config.warnings);
    let app = started(text, 120, 40);
    assert_eq!(
        persisted(&app, ToolId::Oast),
        (Some(Orientation::Cols), Some(vec![30, 70]))
    );
}

/// Bug 4: `[layout.ritual]` (an old two-number ratio) lands on the
/// Positions split every tab draws, opened before or after the restore.
#[test]
fn ritual_layout_reaches_every_tab() {
    let mut app = started("[layout.ritual]\nratio = [30, 70]\n", 120, 40);
    app = on(app, ToolId::Ritual);
    // No tab: the shared empty state, which has no split.
    assert!(
        gutter(&app, ToolId::Ritual, 0).is_none(),
        "{}",
        app.screen()
    );
    assert!(app.screen().contains("Ritual is empty"), "{}", app.screen());
    // Tabs opened after the restore draw it too (the first and a second).
    for _ in 0..2 {
        app.request(crate::tools::AppRequest::SendToRitual {
            request: hexe_core::http::HttpMessage::request(
                b"GET /?q=1 HTTP/1.1\r\nHost: a.test\r\n\r\n".to_vec(),
            ),
            target: hexe_core::net::Target::new(hexe_core::net::Scheme::Https, "a.test", 443),
            positions: Vec::new(),
        });
        app.act(Action::SelectTab(ToolId::Ritual.tab())).settle();
    }
    let Some((x1, _)) = gutter(&app, ToolId::Ritual, 0) else {
        panic!("{}", app.screen());
    };
    // 30 % of what the left bar leaves.
    assert!(x1 < 70, "{x1}\n{}", app.screen());
    // The new four-number form restores Results too; a stale arity is
    // ignored.
    let mut r = crate::tools::ritual::tests::results_with_response();
    use crate::tools::ToolView;
    r.resizable_mut().apply_split(None, Some(&[30, 70, 35, 60]));
    assert_eq!(r.resizable().split_ratio(), vec![30, 70, 35, 60]);
    r.resizable_mut().apply_split(None, Some(&[1, 2, 3]));
    assert_eq!(r.resizable().split_ratio(), vec![30, 70, 35, 60]);
}

// ---- 6/7: new gutters ------------------------------------------------------------------

/// A drag and the resize keys move gutter `boundary`; the result persists
/// and a fresh tool restored from it lays out the same.
fn drags_keys_and_round_trip(
    mut app: App,
    tool: ToolId,
    boundary: usize,
    rows: bool,
    fresh: impl Fn() -> Box<dyn crate::tools::ToolView>,
) {
    let before = ratio(&app, tool);
    let at = gutter(&app, tool, boundary);
    drag_by(&mut app, tool, boundary, -4, rows);
    let dragged = ratio(&app, tool);
    assert_ne!(
        dragged,
        before,
        "{tool:?} {boundary} drag\n{}",
        app.screen()
    );
    assert_ne!(gutter(&app, tool, boundary), at, "the gutter moved along");
    app.keys("shift+f11").settle();
    app.keys("shift+f11").settle();
    assert_ne!(ratio(&app, tool), dragged, "{tool:?} grow key");
    let (o, r) = persisted(&app, tool);
    assert!(r.is_some(), "{tool:?}: nothing to save");
    let mut f = fresh();
    f.resizable_mut().apply_split(o, r.as_deref());
    assert_eq!(f.resizable().split_persist(), (o, r), "{tool:?} round trip");
}

#[test]
fn ritual_positions_and_results_resize_by_mouse_and_keys() {
    let mut app = sized(120, 40);
    app.install(Box::new(
        crate::tools::ritual::tests::results_with_response(),
    ));
    let mut app = on(app, ToolId::Ritual);
    app.act(Action::Ritual(RitualCmd::Show(RitualView::Positions)))
        .settle();
    assert_eq!(boundaries(&app, ToolId::Ritual), [0], "{}", app.screen());
    drags_keys_and_round_trip(app, ToolId::Ritual, 0, false, || {
        Box::new(crate::tools::ritual::tests::results_with_response())
    });
    for boundary in [0, 1] {
        let mut app = sized(200, 60);
        app.install(Box::new(
            crate::tools::ritual::tests::results_with_response(),
        ));
        let app = on(app, ToolId::Ritual);
        assert_eq!(boundaries(&app, ToolId::Ritual), [0, 1], "{}", app.screen());
        drags_keys_and_round_trip(app, ToolId::Ritual, boundary, boundary == 0, || {
            Box::new(crate::tools::ritual::tests::results_with_response())
        });
    }
    // The turn on Positions is drawn and saved.
    let mut app = sized(120, 40);
    app.install(Box::new(
        crate::tools::ritual::tests::results_with_response(),
    ));
    let mut app = on(app, ToolId::Ritual);
    app.act(Action::Ritual(RitualCmd::Show(RitualView::Positions)))
        .settle();
    app.act(Action::SplitToggle).settle();
    assert_eq!(persisted(&app, ToolId::Ritual).0, Some(Orientation::Rows));
    let Some((_, y)) = gutter(&app, ToolId::Ritual, 0) else {
        panic!("{}", app.screen());
    };
    assert!(y > 5, "a horizontal gutter now: {y}");
}

#[test]
fn jobs_table_output_resizes_by_mouse_and_keys() {
    // JB: the output stands beside the sections where there is room.
    let app = on(sized(160, 45), ToolId::Tools);
    assert_eq!(boundaries(&app, ToolId::Tools), [0], "{}", app.screen());
    drags_keys_and_round_trip(app, ToolId::Tools, 0, false, || {
        Box::new(crate::tools::jobs::Jobs::default())
    });
    let mut app = on(sized(160, 45), ToolId::Tools);
    let Some((x, _)) = gutter(&app, ToolId::Tools, 0) else {
        panic!("{}", app.screen());
    };
    assert!((60..140).contains(&x), "{x}\n{}", app.screen());
    assert_eq!(app.buffer()[(x, 10)].symbol(), "│", "{}", app.screen());
    // Turned to rows, the gutter is horizontal.
    app.act(Action::SplitToggle).settle();
    let Some((_, y)) = gutter(&app, ToolId::Tools, 0) else {
        panic!("{}", app.screen());
    };
    assert!(y > 5, "a horizontal gutter now: {y}");
    // With less room one pane has the view: nothing to resize.
    let app = on(sized(120, 40), ToolId::Tools);
    assert!(boundaries(&app, ToolId::Tools).is_empty());
}

#[test]
fn scanner_tasks_issues_resizes_by_mouse_and_keys() {
    let mut app = sized(120, 40);
    app.install(Box::new(crate::tools::scanner::tests::populated()));
    let mut app = on(app, ToolId::Scanner);
    assert_eq!(
        boundaries(&app, ToolId::Scanner),
        [0, 1],
        "{}",
        app.screen()
    );
    // Focus Issues so the keys move boundary 1.
    app.act(Action::FocusNext).settle();
    drags_keys_and_round_trip(app, ToolId::Scanner, 1, false, || {
        Box::new(crate::tools::scanner::tests::populated())
    });
    // Stacked below 80 columns the boundary is horizontal.
    let mut app = sized(70, 30);
    app.install(Box::new(crate::tools::scanner::tests::populated()));
    let mut app = on(app, ToolId::Scanner);
    let before = ratio(&app, ToolId::Scanner);
    drag_by(&mut app, ToolId::Scanner, 1, 2, true);
    assert_ne!(ratio(&app, ToolId::Scanner), before, "{}", app.screen());
    // An old one-number `[layout.scanner]` still loads.
    use crate::tools::ToolView;
    let mut s = crate::tools::scanner::tests::populated();
    s.resizable_mut().apply_split(None, Some(&[70]));
    assert_eq!(s.resizable().split_persist(), (None, Some(vec![70])));
}

#[test]
fn findings_detail_viewer_resizes_by_mouse_and_keys() {
    let mut s = crate::tools::findings::tests::evidence_state(false);
    s.theme_inputs.shell = crate::shell::Shell::Lens;
    s.theme = s.theme.with_shell(crate::shell::Shell::Lens);
    let mut app = App::with_state(s, 120, 40);
    app.settle();
    assert_eq!(boundaries(&app, ToolId::Findings), [1], "{}", app.screen());
    drags_keys_and_round_trip(app, ToolId::Findings, 1, true, || {
        Box::new(crate::tools::findings::Findings::default())
    });
    // An old one-number `[layout.findings]` still loads.
    use crate::tools::ToolView;
    let mut f = crate::tools::findings::Findings::default();
    f.resizable_mut().apply_split(None, Some(&[40]));
    assert_eq!(f.resizable().split_persist(), (None, Some(vec![40])));
}

/// Every new gutter at every size, both shells: recorded where both its
/// panes are drawn, dragged to either extreme without a panic, and the panes
/// keep their minimum sizes (the tool still draws).
#[test]
fn gutters_at_every_size_hold_their_minimums() {
    type Make = fn() -> Box<dyn crate::tools::ToolView>;
    let tools: [(ToolId, Make); 4] = [
        (ToolId::Ritual, || {
            Box::new(crate::tools::ritual::tests::results_with_response())
        }),
        (ToolId::Tools, || {
            Box::new(crate::tools::jobs::Jobs::default())
        }),
        (ToolId::Scanner, || {
            Box::new(crate::tools::scanner::tests::populated())
        }),
        // An empty Findings has one pane, and so has an open one's page.
        (ToolId::Findings, || {
            Box::new(crate::tools::findings::tests::evidence_open(false))
        }),
    ];
    for (w, h) in SIZES {
        for (tool, make) in tools {
            let mut app = sized(w, h);
            app.install(make());
            let mut app = on(app, tool);
            let found = boundaries(&app, tool);
            // JB: Jobs shows one pane under 110 cells beside its hosts.
            let one_pane = tool == ToolId::Tools && w < 160;
            if (w, h) != (60, 16) && !one_pane {
                assert!(!found.is_empty(), "{tool:?} {w}×{h}");
            }
            for b in found {
                let horizontal = {
                    let area = app.state.screen_resize_area().unwrap_or_default();
                    app.state.tools[tool.index()]
                        .resizable()
                        .split_boundary_horizontal(b, area)
                };
                for by in [-200, 200] {
                    if gutter(&app, tool, b).is_none() {
                        continue;
                    }
                    drag_by(&mut app, tool, b, by, horizontal);
                    let r = ratio(&app, tool);
                    assert!(r.iter().all(|p| *p <= 100), "{tool:?} {r:?}");
                }
                for _ in 0..20 {
                    app.keys("shift+f11").settle();
                }
                for _ in 0..40 {
                    app.keys("ctrl+f11").settle();
                }
            }
            // Still drawn after the extremes.
            assert!(!app.screen().trim().is_empty());
        }
    }
}

// ---- PL1: the shared layout tree -------------------------------------------------

/// Scanner and Canary are tree-backed (PL1): Resize panes turns the split of
/// the boundary it stands on, including a nested one, and the turned split's
/// gutter is recorded along the new axis; leaving the mode keeps the turn.
#[test]
fn resize_panes_turns_any_tree_split() {
    use crate::shell::quick_menu::ShellCmd;
    let mut app = sized(160, 45);
    app.install(Box::new(crate::tools::scanner::tests::populated()));
    let mut app = on(app, ToolId::Scanner);
    let area = app.state.screen_resize_area().unwrap_or_default();
    fn tool(app: &App) -> &dyn crate::tools::ToolView {
        app.state.tools[ToolId::Scanner.index()].as_ref()
    }
    assert!(!tool(&app).resizable().split_boundary_horizontal(1, area));
    app.act(Action::Shell(ShellCmd::ResizePanes)).settle();
    // From Scan tasks the first boundary is the top row's own (0);
    // step to Scan tasks │ Issues (1) and turn it.
    app.act(Action::Shell(ShellCmd::ResizeNext)).settle();
    app.act(Action::Shell(ShellCmd::ResizeTurn)).settle();
    assert!(
        tool(&app).resizable().split_boundary_horizontal(1, area),
        "{}",
        app.screen()
    );
    // The root stays a horizontal divider; the inner gutter now spans
    // the row (one cell high).
    assert!(tool(&app).resizable().split_boundary_horizontal(0, area));
    let (_, y) = gutter(&app, ToolId::Scanner, 1).expect("inner gutter");
    assert!(gutter(&app, ToolId::Scanner, 0).is_some_and(|(_, y0)| y0 != y));
    app.act(Action::Cancel).settle();
    assert!(tool(&app).resizable().split_boundary_horizontal(1, area));
}

/// The keyboard turn acts on the focused pane's nearest split (panels.md
/// 3.2): Detail turns the root (tasks/issues beside the detail).
#[test]
fn split_toggle_turns_the_focused_panes_split() {
    let mut app = sized(160, 45);
    app.install(Box::new(crate::tools::scanner::tests::populated()));
    let mut app = on(app, ToolId::Scanner);
    let area = app.state.screen_resize_area().unwrap_or_default();
    // Focus Detail (third pane) and turn.
    app.act(Action::FocusNext).settle();
    app.act(Action::FocusNext).settle();
    app.act(Action::SplitToggle).settle();
    let t = &app.state.tools[ToolId::Scanner.index()];
    assert!(
        !t.resizable().split_boundary_horizontal(0, area),
        "{}",
        app.screen()
    );
    assert_eq!(persisted(&app, ToolId::Scanner).0, Some(Orientation::Cols));
}

// ---- PL2: layouts saved per view -------------------------------------------------

/// Writes `edits` over `text` in a temporary `config.toml` and returns the
/// result.
fn written(text: &str, edits: &[crate::config::edit::LayoutEdit]) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    std::fs::write(&path, text).expect("write");
    if let Err(e) = crate::config::edit::write_layout_edits(&path, edits) {
        panic!("{e}");
    }
    std::fs::read_to_string(&path).unwrap_or_default()
}

/// Resize panes starts on a divider the focused pane touches: Scanner's
/// tasks as ever, and its Detail, under a nested split, on the one above it
/// (before TX-SHELF: one inside that split); in Signals both messages stand
/// on their one divider.
#[test]
fn resize_panes_starts_beside_the_focused_pane() {
    use crate::shell::quick_menu::ShellCmd;
    for (tool, panes) in [(ToolId::Scanner, 3), (ToolId::Oast, 2)] {
        for pane in [0, panes - 1] {
            let mut app = sized(160, 45);
            if tool == ToolId::Scanner {
                app.install(Box::new(crate::tools::scanner::tests::populated()));
            }
            // Signals has nothing to divide before something came back.
            if let Some(t) = app.state.tools.get_mut(ToolId::Oast.index()) {
                crate::tools::signals::tests::fill(t.as_mut());
            }
            let mut app = on(app, tool);
            if let Some(t) = app.state.tools.get_mut(tool.index()) {
                assert!(t.panes_mut().set_focus(pane), "{tool:?} {pane}");
            }
            app.settle();
            app.act(Action::Shell(ShellCmd::ResizePanes)).settle();
            assert!(
                matches!(
                    app.state.mode,
                    Some(crate::shell::quick_menu::ShellMode::Resize { boundary: 0, .. })
                ),
                "{tool:?} pane {pane}: {:?}",
                app.state.mode
            );
        }
    }
}

/// A tree-backed view (Scanner) saves its whole tree, nested turn included,
/// under `[layout.scanner.main]`, and comes back from it after a restart;
/// back at the default its table is removed (nothing stale).
#[test]
fn a_tree_view_round_trips_through_config_and_reset_clears_it() {
    use crate::shell::quick_menu::ShellCmd;
    let mut app = sized(160, 45);
    app.install(Box::new(crate::tools::scanner::tests::populated()));
    let mut app = on(app, ToolId::Scanner);
    app.act(Action::Shell(ShellCmd::ResizePanes)).settle();
    app.act(Action::Shell(ShellCmd::ResizeMove {
        dx: 0,
        dy: 2,
        far: true,
    }))
    .settle();
    app.act(Action::Shell(ShellCmd::ResizeNext)).settle();
    app.act(Action::Shell(ShellCmd::ResizeTurn)).settle();
    app.act(Action::Cancel).settle();
    let saved = ratio(&app, ToolId::Scanner);
    let edits = app.state.tool_layout_edits(ToolId::Scanner.tab());
    let text = written("# mine\n[layout.scanner]\nratio = [70]\n", &edits);
    assert!(text.starts_with("# mine\n"), "{text}");
    assert!(text.contains("[layout.scanner.main]"), "{text}");
    assert!(text.contains("tree = \"rows("), "{text}");
    assert!(
        text.contains("rows(tasks, issues)"),
        "the inner turn: {text}"
    );
    assert!(
        !text.contains("ratio = [70]"),
        "the old pair is superseded: {text}"
    );
    // A restart restores the tree (over the default `populated` layout).
    let back = started(&text, 160, 45);
    assert_eq!(ratio(&back, ToolId::Scanner), saved);
    // Reset: a default tree removes its table.
    let mut fresh = sized(160, 45);
    fresh.install(Box::new(crate::tools::scanner::tests::populated()));
    let edits = fresh.state.tool_layout_edits(ToolId::Scanner.tab());
    let cleared = written(&text, &edits);
    assert!(!cleared.contains("layout.scanner"), "{cleared}");
    assert!(cleared.starts_with("# mine\n"), "{cleared}");
}

/// Target keeps one split, the Map's (ST0.c). An old config with the
/// retired Services split (its tree, a `[layout.target]` pair) still loads
/// without an error, changes nothing, and the next save clears it; the Map's
/// own table restores, and its old 0-marked `[layout.target]` form too.
#[test]
fn an_old_services_split_loads_and_is_cleared_target_keeps_the_maps() {
    let old = "# mine\n[layout.target]\nratio = [70, 30]\norientation = \"rows\"\n\n\
               [layout.target.services]\nversion = 1\ntree = \"cols(30:svc_tree, 70:svc_detail)\"\n\n\
               [layout.target.map]\nratio = [40, 60]\n";
    let app = started(old, 120, 40);
    assert_eq!(app.toast(), "", "no error toast");
    let t = &app.state.tools[ToolId::Target.index()];
    assert!(t.resizable().view_tree(0).is_some_and(|t| t.is_default()));
    assert_eq!(t.resizable().view_pair(1), (None, Some(vec![40, 60])));
    let text = written(old, &app.state.tool_layout_edits(ToolId::Target.tab()));
    assert!(text.starts_with("# mine\n"), "{text}");
    assert!(!text.contains("layout.target.services"), "{text}");
    assert!(!text.contains("[70, 30]"), "{text}");
    assert!(!text.contains("rows"), "{text}");
    assert!(
        text.contains("[layout.target.map]\nratio = [40, 60]"),
        "{text}"
    );
    // An earlier Map save in `[layout.target]` (the 0 marker) still reads.
    let app = started("[layout.target]\nratio = [35, 65, 0]\n", 120, 40);
    let t = &app.state.tools[ToolId::Target.index()];
    assert_eq!(t.resizable().view_pair(1), (None, Some(vec![35, 65])));
    // A bad tree is ignored whole, never a panic.
    let app = started(
        "[layout.target.services]\ntree = \"cols(nope, x)\"\n",
        120,
        40,
    );
    let t = &app.state.tools[ToolId::Target.index()];
    assert!(t.resizable().view_tree(0).is_some_and(|t| t.is_default()));
    // A table from a newer hexe is ignored whole.
    let app = started(
        "[layout.target.map]\nversion = 9\nratio = [40, 60]\n",
        120,
        40,
    );
    assert_eq!(
        app.state.tools[ToolId::Target.index()]
            .resizable()
            .view_pair(1),
        (None, None)
    );
}

/// An old four-number `[layout.ritual]` loads into both views; saving moves
/// each into its own table and drops the old pair.
#[test]
fn an_old_combined_ritual_ratio_splits_into_its_views() {
    let old = "[layout.ritual]\nratio = [30, 70, 65, 40]\n";
    let app = started(old, 120, 40);
    let t = &app.state.tools[ToolId::Ritual.index()];
    assert_eq!(t.resizable().view_pair(1), (None, Some(vec![65, 40])));
    assert_eq!(
        t.resizable().view_tree(0).map(|t| t.root_shares()),
        Some(vec![30, 70])
    );
    let text = written(old, &app.state.tool_layout_edits(ToolId::Ritual.tab()));
    assert!(text.contains("[layout.ritual.results]"), "{text}");
    assert!(text.contains("ratio = [65, 40]"), "{text}");
    assert!(text.contains("[layout.ritual.positions]"), "{text}");
    assert!(!text.contains("[30, 70, 65, 40]"), "{text}");
    let back = started(&text, 120, 40);
    let t = &back.state.tools[ToolId::Ritual.index()];
    assert_eq!(t.resizable().view_pair(1), (None, Some(vec![65, 40])));
    assert_eq!(
        t.resizable().view_tree(0).map(|t| t.root_shares()),
        Some(vec![30, 70])
    );
}

/// A hand-rolled default view keeps its pair in `[layout.<tool>]` (an older
/// hexe still reads it), and a reset there removes the keys.
#[test]
fn a_hand_rolled_view_keeps_the_old_table() {
    let app = started("[layout.proxy]\nratio = [40, 65]\n", 120, 40);
    let text = written(
        "[layout.proxy]\nratio = [1, 2]\n",
        &app.state.tool_layout_edits(ToolId::Proxy.tab()),
    );
    assert!(text.contains("[layout.proxy]\nratio = [40, 65]"), "{text}");
    let fresh = sized(120, 40);
    let cleared = written(&text, &fresh.state.tool_layout_edits(ToolId::Proxy.tab()));
    assert!(!cleared.contains("layout.proxy"), "{cleared}");
}

/// The rail's hidden flag is saved (`[layout.shell]`) and restored at
/// startup; showing it again removes the key.
#[test]
fn the_rail_hidden_flag_is_saved_and_restored() {
    let app = started("[layout.shell]\nrail_hidden = true\n", 160, 45);
    assert!(app.state.rail.hidden);
    let mut app = sized(160, 45);
    assert!(!app.state.rail.hidden);
    app.state.rail.hidden = true;
    let text = written("", &[app.state.rail_layout_edit()]);
    assert!(
        text.contains("[layout.shell]\nrail_hidden = true"),
        "{text}"
    );
    app.state.rail.hidden = false;
    let cleared = written(&text, &[app.state.rail_layout_edit()]);
    assert!(!cleared.contains("layout.shell"), "{cleared}");
    // A reload after the start does not flip a toggled rail back.
    let mut app = started("[layout.shell]\nrail_hidden = true\n", 160, 45);
    app.state.rail.hidden = false;
    let reloaded = std::sync::Arc::new(config_from(
        "[layout.shell]\nrail_hidden = true\n[layout.recast]\nratio = [60, 40]\n",
    ));
    assert!(app.state.config_loaded(&reloaded, true));
    assert!(!app.state.rail.hidden);
}

/// `[layout.*]` is read leniently: wrong types and unknown keys are
/// warnings, never a load error.
#[test]
fn hostile_layout_tables_warn_and_load() {
    let c = config_from(
        "[layout]\nx = 1\n[layout.recast]\nratio = \"x\"\nfoo = 2\n[layout.recast.main]\ntree = 5\n[layout.proxy]\nrail_hidden = true\n",
    );
    let all: Vec<&str> = c.warnings.iter().map(|w| w.message.as_str()).collect();
    for want in [
        "`layout.x` ignored",
        "`layout.recast.ratio` ignored",
        "unknown key `layout.recast.foo`",
        "`layout.recast.main.tree` ignored",
        "unknown key `layout.proxy.rail_hidden`",
    ] {
        assert!(all.iter().any(|w| w.contains(want)), "{want}: {all:?}");
    }
}

/// TX-T9 (QA #7): the recipe view's wide forms save their trees in
/// `[layout.transmuter.<view>]` (a resize reaches the config writer's
/// edits), come back after a restart, and a bad tree is ignored whole.
#[test]
fn the_recipe_view_layouts_round_trip_and_a_bad_tree_is_ignored() {
    use crate::shell::quick_menu::ShellCmd;
    let mut app = on(sized(160, 45), ToolId::Transmuter);
    app.act(Action::Transmuter(crate::action::TransmuterCmd::ShowRecipe))
        .settle();
    let before = ratio(&app, ToolId::Transmuter);
    app.act(Action::Shell(ShellCmd::ResizePanes)).settle();
    app.act(Action::Shell(ShellCmd::ResizeMove {
        dx: 4,
        dy: 0,
        far: true,
    }))
    .settle();
    app.act(Action::Cancel).settle();
    let saved = ratio(&app, ToolId::Transmuter);
    assert_ne!(saved, before, "the resize moved a divider");
    let edits = app.state.tool_layout_edits(ToolId::Transmuter.tab());
    let text = written("", &edits);
    assert!(text.contains("[layout.transmuter.recipe_shelf]"), "{text}");
    assert!(text.contains("tree = "), "{text}");
    assert!(
        !text.contains("recipe_two]"),
        "untouched forms stay default: {text}"
    );
    let mut back = started(&text, 160, 45);
    back.act(Action::SelectTab(ToolId::Transmuter.tab()))
        .settle();
    back.act(Action::Transmuter(crate::action::TransmuterCmd::ShowRecipe))
        .settle();
    assert_eq!(ratio(&back, ToolId::Transmuter), saved);
    // A bad tree is ignored whole: the default stays.
    let bad = started(
        "[layout.transmuter.recipe_shelf]\ntree = \"cols(nope, x)\"\n",
        160,
        45,
    );
    assert!(bad.state.tools[ToolId::Transmuter.index()]
        .resizable()
        .view_tree(1)
        .is_some_and(|t| t.is_default()));
}
