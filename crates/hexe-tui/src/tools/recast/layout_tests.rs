//! Playtest E3, the Recast half: the Recast layout through the whole app —
//! a tab over a request in each layout at 80×24 and 160×45 (cell snapshots
//! `e3r_<layout>_<size>` and the tree `tree__recast__layout_<layout>`), the
//! narrow `side` form, the layout actions by palette and by turn, the
//! request/response divider by mouse drag and by Resize panes in both
//! arrangements, its minimums and what persists.

use super::layout::RecastLayout;
use super::*;
use crate::shell::quick_menu::ShellCmd;
use crate::testkit::assert_screen;
use crate::tree::{snapshot, TreeBuilder};

const SEARCH: &str =
    "GET /search?q=%3Cscript%3E&sort=price HTTP/1.1\r\nHost: 127.0.0.1:9000\r\nUser-Agent: Mozilla/5.0\r\nAccept: */*\r\nCookie: sid=c0ffee1234\r\n\r\n";

fn tab() -> Recast {
    let mut r = Recast::default();
    let mut c = cx();
    let req = AppRequest::SendToRecast {
        request: HttpMessage::request(SEARCH.as_bytes().to_vec()),
        target: Target::new(Scheme::Http, "127.0.0.1", 9000),
    };
    r.receive(&req, &mut c);
    r
}

/// The lens app over one Recast tab in `layout`.
fn at(layout: RecastLayout, w: u16, h: u16) -> App {
    let mut app = App::with_state(app_with(tab()), w, h);
    app.lens();
    app.act(layout.action());
    app.settle();
    app
}

fn rc(app: &App) -> &Recast {
    match app
        .state
        .tools
        .get(ToolId::Recast.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Recast>())
    {
        Some(r) => r,
        None => panic!("no Recast"),
    }
}

fn line(app: &App, y: usize) -> String {
    app.screen().lines().nth(y).unwrap_or_default().to_owned()
}

/// The column of the request │ response separator on screen row `y` at
/// or after cell `from`.
fn bar_at(app: &App, y: u16, from: u16) -> Option<u16> {
    line(app, usize::from(y))
        .chars()
        .enumerate()
        .skip(usize::from(from))
        .find(|(_, c)| matches!(c, '│' | '┃'))
        .and_then(|(i, _)| u16::try_from(i).ok())
}

/// The row of the response's rule (focused or not; a heavy rule read as
/// light).
fn response_row(app: &App) -> Option<usize> {
    app.screen()
        .lines()
        .map(|l| l.replace('━', "─"))
        .position(|l| l.contains("─ Response") || l.contains("─ ▸ Response"))
}

/// The persisted `[layout.recast]` pair.
fn persisted(app: &App) -> (Option<Orientation>, Option<Vec<u16>>) {
    rc(app).resizable().split_persist()
}

// ---- the layouts ------------------------------------------------------------------

/// 80×24: auto and side put the request beside the response (40 │ 39),
/// stacked puts it above (the response's rule in the middle of the body).
#[test]
fn layouts_at_80x24() {
    for (name, layout) in [("auto", RecastLayout::Auto), ("side", RecastLayout::Side)] {
        let app = at(layout, 80, 24);
        let screen = app.screen();
        assert_eq!(bar_at(&app, 5, 0), Some(40), "{name}\n{screen}");
        assert_eq!(response_row(&app), Some(3), "{name}\n{screen}");
        insta::assert_snapshot!(format!("e3r_{name}_80x24"), screen);
    }
    let mut app = at(RecastLayout::Stacked, 80, 24);
    let screen = app.screen();
    assert_eq!(bar_at(&app, 5, 0), None, "{screen}");
    // 20 rows of panes (3..23): the request 10, the response 10.
    assert!(
        line(&app, app.below_bar(3)).contains("▸ Request"),
        "{screen}"
    );
    assert_eq!(response_row(&app), Some(13), "{screen}");
    insta::assert_snapshot!("e3r_stacked_80x24", screen);
    insta::assert_snapshot!("e3r_stacked_80x24_styled", app.styled());
}

/// 160×45 (the tab list beside the panes): side by side 62 │ 60, stacked
/// 21 / 21.
#[test]
fn layouts_at_160x45() {
    for (name, layout) in [
        ("auto", RecastLayout::Auto),
        ("side", RecastLayout::Side),
        ("stacked", RecastLayout::Stacked),
    ] {
        let app = at(layout, 160, 45);
        insta::assert_snapshot!(format!("e3r_{name}_160x45"), app.screen());
    }
    let app = at(RecastLayout::Side, 160, 45);
    let screen = app.screen();
    assert_eq!(bar_at(&app, 6, 38), Some(37 + 62), "{screen}");
    let app = at(RecastLayout::Stacked, 160, 45);
    let screen = app.screen();
    assert_eq!(response_row(&app), Some(25), "{screen}");
}

/// Under 80 cells `auto` stacks where both fit (P14) and `side` keeps the
/// request beside the response.
#[test]
fn side_holds_under_80_cells() {
    let app = at(RecastLayout::Auto, 70, 32);
    assert_eq!(bar_at(&app, 5, 0), None, "{}", app.screen());
    assert!(response_row(&app).is_some(), "{}", app.screen());
    insta::assert_snapshot!("e3r_auto_70x32", app.screen());
    let app = at(RecastLayout::Side, 70, 24);
    let screen = app.screen();
    assert_eq!(bar_at(&app, 5, 0), Some(35), "{screen}");
    insta::assert_snapshot!("e3r_side_70x24", screen);
}

// ---- choosing it --------------------------------------------------------------------

/// The palette's `next` walks auto → side → stacked → single → auto, says so, and
/// with no config folder holds for the session.
#[test]
fn the_layout_actions_walk_and_say_so() {
    let mut app = at(RecastLayout::Auto, 80, 24);
    assert_eq!(rc(&app).layout, RecastLayout::Auto);
    for want in [
        RecastLayout::Side,
        RecastLayout::Stacked,
        RecastLayout::Single,
        RecastLayout::Auto,
    ] {
        app.act(Action::Shell(ShellCmd::RecastLayout(None)))
            .settle();
        assert_eq!(rc(&app).layout, want);
        assert_eq!(app.state.recast_layout_now(), want);
        let toast = app.toast();
        assert!(
            toast.contains(&format!("Recast: {} · this session", want.label())),
            "{toast}"
        );
        assert!(crate::ui::width(&toast) <= 48, "{toast}");
    }
    for l in RecastLayout::ALL {
        let a = l.action();
        assert!(a.id().starts_with("recast.layout_"), "{}", a.id());
        assert!(a.title().starts_with("Recast layout: "), "{}", a.title());
        assert!(Action::all().contains(&a), "{}", a.id());
    }
    let next = Action::Shell(ShellCmd::RecastLayout(None));
    assert_eq!(next.id(), "recast.layout_next");
    assert!(Action::all().contains(&next));
}

/// A turn picks the other fixed layout (as drawn), and `[layout.recast]`
/// never gets an orientation; the panes keep focus and the share.
#[test]
fn a_turn_picks_the_other_layout() {
    let mut app = at(RecastLayout::Auto, 80, 24);
    app.act(Action::FocusNext).settle();
    let focus = rc(&app).panes().focus();
    app.act(Action::SplitToggle).settle();
    assert_eq!(rc(&app).layout, RecastLayout::Stacked, "{}", app.screen());
    assert_eq!(response_row(&app), Some(13), "{}", app.screen());
    app.act(Action::SplitToggle).settle();
    assert_eq!(rc(&app).layout, RecastLayout::Side);
    assert_eq!(rc(&app).panes().focus(), focus, "focus kept");
    // Auto drawn stacked (under 80 cells) turns to side.
    let mut app = at(RecastLayout::Auto, 70, 24);
    app.act(Action::SplitToggle).settle();
    assert_eq!(rc(&app).layout, RecastLayout::Side);
    // Resize panes' turn is the same choice.
    app.act(Action::Shell(ShellCmd::ResizePanes)).settle();
    app.act(Action::Shell(ShellCmd::ResizeTurn)).settle();
    assert_eq!(rc(&app).layout, RecastLayout::Stacked);
    assert_eq!(persisted(&app).0, None, "no orientation is saved");
}

/// An old `[layout.recast] orientation` is not read: the layout decides.
#[test]
fn a_saved_orientation_is_ignored() {
    let mut app = at(RecastLayout::Auto, 80, 24);
    if let Some(t) = app.state.tools.view_mut(ToolId::Recast.tab()) {
        t.resizable_mut()
            .apply_split(Some(Orientation::Rows), Some(&[60, 40]));
    }
    app.state.dirty = true;
    app.settle();
    // Side by side still, at the restored 60 %.
    assert_eq!(bar_at(&app, 5, 0), Some(48), "{}", app.screen());
    assert_eq!(rc(&app).layout, RecastLayout::Auto);
    assert_eq!(persisted(&app), (None, Some(vec![60, 40])));
}

// ---- the divider ----------------------------------------------------------------------

/// Side by side the `│` drags; the share is the first ratio number and
/// carries to the stacked form; each pane keeps 6 cells of its share (the
/// `│` takes one of the response's).
#[test]
fn the_bar_drags_and_persists() {
    let mut app = at(RecastLayout::Side, 70, 24);
    assert_eq!(bar_at(&app, 8, 0), Some(35), "{}", app.screen());
    app.drag((35, 8), (45, 8)).settle();
    assert_eq!(bar_at(&app, 8, 0), Some(45), "{}", app.screen());
    let ratio = persisted(&app).1.unwrap_or_default();
    assert!(ratio.first().is_some_and(|p| *p > 50), "{ratio:?}");
    // Past either edge: each pane keeps its minimum.
    app.drag((45, 8), (69, 8)).settle();
    assert_eq!(bar_at(&app, 8, 0), Some(64), "{}", app.screen());
    app.drag((64, 8), (0, 8)).settle();
    assert_eq!(bar_at(&app, 8, 0), Some(6), "{}", app.screen());
    // The same share, stacked: the request keeps it in rows.
    app.drag((6, 8), (45, 8)).settle();
    // A share is whole percent: 70 cells round the bar by a cell.
    let x1 = bar_at(&app, 8, 0);
    assert!(x1.is_some_and(|x| x.abs_diff(45) <= 1), "{}", app.screen());
    app.act(RecastLayout::Stacked.action()).settle();
    let rule = response_row(&app).unwrap_or(0);
    assert!(rule > 13, "the request is taller: {}", app.screen());
    // The persisted share comes back in a fresh app.
    let saved = persisted(&app).1.unwrap_or_default();
    let mut fresh = at(RecastLayout::Side, 70, 24);
    if let Some(t) = fresh.state.tools.view_mut(ToolId::Recast.tab()) {
        t.resizable_mut().apply_split(None, Some(&saved));
    }
    fresh.state.dirty = true;
    fresh.settle();
    assert_eq!(bar_at(&fresh, 8, 0), x1, "{}", fresh.screen());
}

/// Stacked, the response's rule is the divider: a drag on its fill moves
/// it, clamped to 3 rows a pane.
#[test]
fn the_response_rule_drags() {
    let mut app = at(RecastLayout::Stacked, 80, 24);
    let rule = response_row(&app).unwrap_or_else(|| panic!("{}", app.screen()));
    assert_eq!(rule, 13, "{}", app.screen());
    let y = 13;
    let x = 40;
    assert_eq!(app.buffer()[(x, y)].symbol(), "─", "{}", app.screen());
    app.drag((x, y), (x, y + 4)).settle();
    assert_eq!(response_row(&app), Some(17), "{}", app.screen());
    app.drag((x, 17), (x, 23)).settle();
    // 20 rows: the response keeps 3 (its rule and 2).
    assert_eq!(response_row(&app), Some(20), "{}", app.screen());
    // Up past the top: the request keeps 3.
    app.drag((x, 20), (x, 0)).settle();
    assert_eq!(response_row(&app), Some(6), "{}", app.screen());
    let parts: Vec<_> = app
        .hits()
        .layout()
        .iter()
        .filter(|(_, _, p)| *p == crate::ui::roles::Part::Divider)
        .map(|(r, _, _)| *r)
        .collect();
    assert!(parts.iter().any(|r| r.y == 6 && r.height == 1), "{parts:?}");
}

/// Keyboard: Resize panes moves the divider in both arrangements and `0`
/// resets it; `layout.pane_grow` grows the focused pane.
#[test]
fn resize_panes_moves_the_divider() {
    let mut app = at(RecastLayout::Stacked, 80, 24);
    app.act(Action::Shell(ShellCmd::ResizePanes)).settle();
    app.act(Action::Shell(ShellCmd::ResizeMove {
        dx: 0,
        dy: 1,
        far: false,
    }))
    .settle();
    assert_eq!(response_row(&app), Some(15), "{}", app.screen());
    assert!(line(&app, 23).contains("↑↓ move"), "{}", line(&app, 23));
    app.act(Action::Shell(ShellCmd::ResizeReset)).settle();
    assert_eq!(response_row(&app), Some(13), "{}", app.screen());
    app.act(Action::Cancel).settle();
    app.act(Action::PaneGrow).settle();
    let grown = response_row(&app).unwrap_or(0);
    assert!(grown > 13, "{}", app.screen());
    // Side by side, under 80 cells.
    let mut app = at(RecastLayout::Side, 70, 24);
    app.act(Action::Shell(ShellCmd::ResizePanes)).settle();
    app.act(Action::Shell(ShellCmd::ResizeMove {
        dx: 1,
        dy: 0,
        far: false,
    }))
    .settle();
    assert_eq!(bar_at(&app, 8, 0), Some(36), "{}", app.screen());
    assert!(line(&app, 23).contains("←→ move"), "{}", line(&app, 23));
}

// ---- the tree ----------------------------------------------------------------------

/// The split per layout: its value names the layout, the layout actions
/// and the turn sit on it, the divider carries its moves; every one
/// resolves and none is an agent's.
#[test]
fn tree_per_layout() {
    use hexe_core::tree::AgentExposure;
    for l in RecastLayout::ALL {
        let mut r = tab();
        r.set_layout(l);
        let cx = tree::TreeCx {
            show_focus: true,
            one: false,
            scope_enforced: true,
            points_key: None,
            page: false,
            rail: false,
        };
        let b = tree::build(&r, &cx);
        let t = TreeBuilder::new().build(b.spec.clone());
        assert_eq!(t.problems(), [], "{l:?}");
        let split = t
            .nodes()
            .iter()
            .find(|n| n.label.text == "Request | Response")
            .unwrap_or_else(|| panic!("no split"));
        assert_eq!(
            split.value.as_ref().map(|v| v.text.as_str()),
            Some(l.label())
        );
        let names: Vec<&str> = split.actions.iter().map(|a| a.name.as_str()).collect();
        for want in [
            "recast.layout_next",
            "recast.layout_auto",
            "recast.layout_side",
            "recast.layout_stacked",
            "layout.split_toggle",
        ] {
            assert!(names.contains(&want), "{want}: {names:?}");
        }
        for n in t.nodes().iter() {
            let layoutish = n.label.text == "Request | Response" || n.label.text == "Divider";
            for a in n.actions.iter().filter(|_| layoutish) {
                assert!(b.resolve(n.id, a.name.as_str()).is_some(), "{}", a.name);
                assert_eq!(a.agent, AgentExposure::Never, "{}", a.name);
            }
        }
        let name = l.as_str();
        insta::assert_snapshot!(format!("tree__recast__layout_{name}"), snapshot(&t));
    }
}

/// Help lists the turn under the split's node group, the palette every
/// layout action under it.
#[test]
fn help_and_palette_show_the_split_group() {
    let app = at(RecastLayout::Auto, 120, 40);
    let groups = app
        .state
        .window_view()
        .map(|v| v.node_groups())
        .unwrap_or_default();
    let split = groups
        .iter()
        .find(|g| g.title.ends_with("Request | Response"))
        .unwrap_or_else(|| panic!("{:?}", groups.iter().map(|g| &g.title).collect::<Vec<_>>()));
    let ids: Vec<&str> = split.actions.iter().map(|a| a.as_str()).collect();
    assert!(ids.contains(&"recast.layout_next"), "{ids:?}");
    assert!(ids.contains(&"layout.split_toggle"), "{ids:?}");
}

// ---- config ------------------------------------------------------------------------

#[test]
fn the_config_key_is_read_and_checked() {
    let load = |text: &str| match crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-test"),
        &crate::config::Sources {
            config: Some(text.to_owned()),
            keymap: None,
            theme: None,
        },
    ) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    };
    let c = load("[ui]\nrecast_layout = \"stacked\"\n");
    assert_eq!(c.settings.ui.recast_layout(), RecastLayout::Stacked);
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    let c = load("[ui]\nrecast_layout = \"bottom\"\n");
    assert_eq!(c.settings.ui.recast_layout(), RecastLayout::Auto);
    assert!(
        c.warnings
            .iter()
            .any(|w| w.message.starts_with("[ui] recast_layout `bottom` is not")),
        "{:?}",
        c.warnings
    );
    let c = load("");
    assert_eq!(c.settings.ui.recast_layout(), RecastLayout::Auto);
    // A reload applies it.
    let c = std::sync::Arc::new(load("[ui]\nrecast_layout = \"side\"\n"));
    let mut r = tab();
    r.config_applied(&c, &mut cx());
    assert_eq!(r.layout, RecastLayout::Side);
    assert!(!r.panes().stacked_at(Rect::new(0, 2, 40, 20)));
}

// ---- one message at a time (PT042-A P14) ------------------------------------------

fn shown(app: &App) -> (bool, bool) {
    let on = |pane: usize| {
        app.hits().regions().iter().any(
            |(_, t)| matches!(app.hits().lower(t), HitTarget::Pane { pane: p, .. } if *p == pane),
        )
    };
    (on(REQUEST), on(RESPONSE))
}

/// Under 80 columns and 24 rows `auto` shows one message; the switch in
/// its rule, `Tab` and the actions change it. The explicit layouts keep
/// both.
#[test]
fn a_small_area_shows_one_message_with_a_switch() {
    let mut app = at(RecastLayout::Auto, 70, 24);
    assert_eq!(shown(&app), (true, false), "{}", app.screen());
    assert_screen!(app, "e3r_one_request");
    let (x, y) = app.find_text("Response");
    app.click(x, y).settle();
    assert_eq!(shown(&app), (false, true), "{}", app.screen());
    assert_eq!(rc(&app).panes().focus(), RESPONSE);
    assert_screen!(app, "e3r_one_response");
    app.keys("shift+tab").settle();
    assert_eq!(shown(&app), (true, false));
    app.act(Action::Message(crate::action::MessageCmd::Switch))
        .settle();
    assert_eq!(shown(&app), (false, true));
    app.act(Action::Message(crate::action::MessageCmd::Request))
        .settle();
    assert_eq!(shown(&app), (true, false));
    // Room for both, or a layout chosen by hand: both.
    app.resize(70, 40).settle();
    assert_eq!(shown(&app), (true, true), "{}", app.screen());
    let app = at(RecastLayout::Stacked, 70, 24);
    assert_eq!(shown(&app), (true, true), "{}", app.screen());
    let app = at(RecastLayout::Single, 160, 45);
    assert_eq!(shown(&app), (true, false), "{}", app.screen());
}

/// The other message, its divider and the switch in the tree.
#[test]
fn the_switch_is_a_node_and_the_other_message_is_hidden() {
    let app = at(RecastLayout::Auto, 70, 24);
    let view = app.state.ui_view().unwrap_or_else(|| panic!("a view"));
    let text = snapshot(view.tree());
    assert!(text.contains("TabList \"Message shown\""), "{text}");
    let hidden: Vec<&str> = view
        .tree()
        .preorder()
        .filter(|n| n.state.contains(hexe_core::tree::NodeState::HIDDEN))
        .map(|n| n.label.text.as_str())
        .collect();
    assert!(
        hidden.contains(&"Response") && hidden.contains(&"Divider"),
        "{hidden:?}"
    );
}

/// A cast shows the response; two panes keep the focus where it was.
#[tokio::test]
async fn a_cast_shows_the_response_where_one_fits() {
    let rig = crate::testkit::RealEngine::start().await;
    for (h, pane) in [(24, RESPONSE), (45, REQUEST)] {
        let mut app = at(RecastLayout::Auto, 70, h);
        app.attach(&rig);
        // The rig's scope is empty: the cast needs no question.
        app.act(Action::CastRequest).settle();
        assert!(rc(&app).set().active().is_some_and(RecastTab::is_sending));
        assert_eq!(rc(&app).panes().focus(), pane, "{h}\n{}", app.screen());
    }
}

/// Cast Settings stands under the one message shown, whichever it is.
#[test]
fn cast_settings_stands_under_the_message_shown() {
    let mut app = at(RecastLayout::Auto, 70, 24);
    app.act(Action::CastSettings(crate::action::CastSettingsCmd::Toggle))
        .settle();
    for (cmd, want) in [
        (crate::action::MessageCmd::Request, (true, false)),
        (crate::action::MessageCmd::Response, (false, true)),
    ] {
        app.act(Action::Message(cmd)).settle();
        assert_eq!(shown(&app), want, "{}", app.screen());
        assert!(
            app.screen().contains("Cast Settings ━") || app.screen().contains("─ Cast Settings"),
            "{}",
            app.screen()
        );
    }
}
