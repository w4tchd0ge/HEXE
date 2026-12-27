//! PT042-A (playtest P2): inside Recast and Ritual the keys of the view's
//! own tabs win over the global Next / Previous tool, wherever the focus
//! is. One test asks the tree about every focusable node, so a node added
//! later is covered; one puts the focus on each spot and presses the keys.

use hexe_core::tree::NodeState;

use crate::action::{Action, CastSettingsCmd, FindCmd, ListCmd, RitualCmd};
use crate::keymap::{Context, KeyChord};
use crate::testkit::App;
use crate::tools::ritual::actions::RitualView;
use crate::tools::ToolId;

fn chord(s: &str) -> KeyChord {
    match s.parse::<KeyChord>() {
        Ok(c) => c,
        Err(e) => panic!("{s}: {e}"),
    }
}

/// A click into pane `pane`.
fn click_pane(app: &mut App, pane: usize) -> &mut App {
    let (x, y) = app.pane(pane);
    app.click(x, y)
}

const NEXT: [&str; 2] = ["alt+.", "ctrl+."];
const PREV: [&str; 2] = ["alt+,", "ctrl+,"];

fn chords() -> impl Iterator<Item = (KeyChord, bool)> {
    NEXT.into_iter()
        .map(|k| (chord(k), true))
        .chain(PREV.into_iter().map(|k| (chord(k), false)))
}

fn wanted(tool: ToolId, next: bool) -> Action {
    match (tool, next) {
        (ToolId::Ritual, true) => Action::Ritual(RitualCmd::TabNext),
        (ToolId::Ritual, false) => Action::Ritual(RitualCmd::TabPrev),
        (_, true) => Action::RecastTabNext,
        (_, false) => Action::RecastTabPrev,
    }
}

fn recast(w: u16) -> App {
    let mut app = App::sized(w, 40);
    app.install(Box::new(crate::tools::recast::tests::tabs_for_scry()));
    app.act(Action::SwitchToRecast).settle();
    app
}

fn ritual(w: u16, view: RitualView) -> App {
    let mut app = App::sized(w, 40);
    app.install(Box::new(
        crate::tools::ritual::tests::results_with_response(),
    ));
    app.act(Action::SelectTab(ToolId::Ritual.tab()))
        .act(Action::Ritual(RitualCmd::TabNew))
        .act(Action::Ritual(RitualCmd::SelectTab(0)))
        .act(Action::Ritual(RitualCmd::Show(view)))
        .settle();
    app
}

/// Every focusable node on screen: the contexts from it up to the window
/// give the view's own action for each tab chord.
fn every_node(app: &App, tool: ToolId) -> usize {
    let view = app.state.ui_view().unwrap_or_else(|| panic!("a view"));
    let tree = view.tree();
    let mut seen = 0;
    for n in tree
        .preorder()
        .filter(|n| n.state.contains(NodeState::FOCUSABLE))
    {
        let mut chain = Vec::new();
        let mut at = Some(n);
        let mut hidden = false;
        while let Some(a) = at {
            hidden |= a.state.contains(NodeState::HIDDEN);
            chain.extend(
                a.context
                    .as_ref()
                    .and_then(|c| Context::from_name(c.as_str())),
            );
            at = tree.parent(a);
        }
        if hidden {
            continue;
        }
        for (c, next) in chords() {
            assert_eq!(
                app.state.keymap.lookup(&chain, &c),
                Some(&wanted(tool, next)),
                "{c:?} on {:?} ({})",
                n.key,
                n.label.text
            );
        }
        seen += 1;
    }
    seen
}

/// Presses every tab chord from the spot `at` brings the focus to: the
/// view stays, and (`moves`) the chord ran the view's own action.
fn press(
    mut make: impl FnMut() -> App,
    tool: ToolId,
    name: &str,
    moves: bool,
    at: impl Fn(&mut App),
) {
    for (c, next) in chords() {
        let mut app = make();
        at(&mut app);
        app.settle();
        app.key(c).settle();
        assert_eq!(app.active(), tool, "{c:?} from {name}");
        if moves {
            assert_eq!(
                app.actions().last(),
                Some(&wanted(tool, next)),
                "{c:?} from {name}"
            );
        }
    }
}

#[tokio::test]
async fn every_focusable_node_of_recast_has_recasts_tab_keys() {
    for w in [80, 120, 200] {
        let mut app = recast(w);
        assert!(every_node(&app, ToolId::Recast) > 5, "{w}");
        for more in [
            Action::Find(FindCmd::ReplaceField),
            Action::CastSettings(CastSettingsCmd::Toggle),
            Action::RecastEditTarget,
            Action::RecastList(ListCmd::Focus),
            Action::RecastList(ListCmd::Search),
        ] {
            app.act(more).settle();
            every_node(&app, ToolId::Recast);
        }
    }
}

#[test]
fn every_focusable_node_of_ritual_has_rituals_tab_keys() {
    for w in [80, 120, 200] {
        for view in RitualView::ALL {
            let mut app = ritual(w, view);
            assert!(every_node(&app, ToolId::Ritual) > 0, "{w} {view:?}");
            app.act(Action::Ritual(RitualCmd::EditTarget)).settle();
            every_node(&app, ToolId::Ritual);
        }
    }
}

#[tokio::test]
async fn no_spot_in_recast_lets_the_tab_keys_leave_it() {
    type Spot = (&'static str, bool, fn(&mut App));
    let spots: [Spot; 12] = [
        ("request", true, |a| {
            click_pane(a, 0);
        }),
        ("response", true, |a| {
            click_pane(a, 1);
        }),
        ("request find", true, |a| {
            click_pane(a, 0).keys("ctrl+f").type_text("a");
        }),
        ("request replace", true, |a| {
            click_pane(a, 0).act(Action::Find(FindCmd::ReplaceField));
        }),
        ("response find", true, |a| {
            click_pane(a, 1).keys("ctrl+f").type_text("a");
        }),
        ("target", true, |a| {
            a.keys("ctrl+l");
        }),
        ("tab list", true, |a| {
            a.act(Action::RecastList(ListCmd::Focus));
        }),
        ("tab search", true, |a| {
            a.act(Action::RecastList(ListCmd::Search)).type_text("a");
        }),
        ("cast settings", true, |a| {
            a.act(Action::CastSettings(CastSettingsCmd::Toggle));
        }),
        ("rename", false, |a| {
            a.keys("f2");
        }),
        ("menu", false, |a| {
            a.keys("alt+m");
        }),
        ("group dialog", false, |a| {
            a.keys("ctrl+f5");
        }),
    ];
    for w in [80, 120, 200] {
        for (name, moves, at) in &spots {
            press(|| recast(w), ToolId::Recast, name, *moves, at);
        }
    }
}

#[test]
fn no_spot_in_ritual_lets_the_tab_keys_leave_it() {
    type Spot = (&'static str, bool, fn(&mut App));
    let spots: [Spot; 7] = [
        ("first pane", true, |_| {}),
        ("second pane", true, |a| {
            a.keys("tab");
        }),
        ("last pane", true, |a| {
            a.keys("shift+tab");
        }),
        ("find", true, |a| {
            a.act(Action::Find(FindCmd::Open));
        }),
        ("target", true, |a| {
            a.act(Action::Ritual(RitualCmd::EditTarget));
        }),
        ("rename", true, |a| {
            a.keys("f2");
        }),
        ("menu", false, |a| {
            a.keys("alt+m");
        }),
    ];
    for w in [80, 200] {
        for view in RitualView::ALL {
            for (name, moves, at) in &spots {
                // Walking the places on the left bar is not in the view.
                let on_rail = {
                    let mut app = ritual(w, view);
                    at(&mut app);
                    app.settle();
                    app.state.rail_focused()
                };
                if !on_rail {
                    press(|| ritual(w, view), ToolId::Ritual, name, *moves, at);
                }
            }
        }
    }
}

/// With one tab, or none, the keys stay too and say why nothing moved;
/// past the last tab they go on at the first.
#[tokio::test]
async fn the_tab_keys_go_around_and_stay_in_the_view() {
    let mut app = recast(120);
    let id = |a: &App| crate::shell::goto_tests::recast(a).set().active_index();
    assert_eq!(id(&app), Some(1));
    app.keys("alt+.");
    assert_eq!((app.active(), id(&app)), (ToolId::Recast, Some(0)));
    app.keys("alt+,");
    assert_eq!((app.active(), id(&app)), (ToolId::Recast, Some(1)));
    let mut app = App::sized(120, 40);
    app.act(Action::SwitchToRecast).settle();
    app.keys("alt+.");
    assert_eq!(app.active(), ToolId::Recast);
    assert_eq!(app.toast(), "No other Recast tab");
    // The other default chord still goes to the next tool.
    app.keys("ctrl+pagedown");
    assert_eq!(app.active(), ToolId::Ritual);
    app.keys("alt+.");
    assert_eq!(app.active(), ToolId::Ritual);
    assert_eq!(app.toast(), "No other Ritual tab");
}
