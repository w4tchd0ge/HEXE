//! Insertion mode over Recast's tabs (M6, QA-INS-3). It belongs to one
//! request: it ends when another one is shown, when the keys go elsewhere and
//! when the bytes change, and its marks go with it. Wherever it starts from,
//! it has the keys.

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use super::*;
use crate::action::{CastSettingsCmd, FindCmd, InsertionCmd, ListCmd};
use crate::shell::quick_menu::ShellCmd;
use crate::testkit::App;

const RAW: &[u8] = b"GET /account?id=7 HTTP/1.1\r\nHost: shop.test\r\nCookie: sid=abc\r\n\r\n";

fn insertion(cmd: InsertionCmd) -> Action {
    Action::Insertion(cmd)
}

/// Two tabs with the same bytes for two hosts, the second one shown.
fn two_tabs() -> App {
    let mut app = App::sized(160, 45);
    app.lens();
    for host in ["one.test", "two.test"] {
        app.request(AppRequest::SendToRecast {
            request: HttpMessage::request(RAW.to_vec()),
            target: Target::new(Scheme::Https, host, 443),
        });
    }
    app.act(Action::SwitchToRecast).settle();
    app
}

fn recast(app: &mut App) -> &mut Recast {
    app.state
        .tools
        .get_mut(ToolId::Recast.index())
        .and_then(|t| t.as_any_mut())
        .and_then(|a| a.downcast_mut::<Recast>())
        .expect("Recast is there")
}

/// Cast Settings opens beside the request, which keeps the keys until they
/// are taken there.
fn keys_in_cast_settings() -> Vec<Action> {
    let toggle = Action::CastSettings(CastSettingsCmd::Toggle);
    vec![toggle, Action::FocusPrev]
}

/// The marks on every tab's request, and the points drawn on screen.
fn marks(app: &mut App) -> (usize, usize) {
    let regions = app.hits().regions().iter();
    let drawn = regions.filter(|(_, t)| t.point_index().is_some()).count();
    let tabs = recast(app).tabs.values();
    (tabs.map(|ui| ui.request.overlays().len()).sum(), drawn)
}

#[test]
fn the_mode_ends_when_its_request_is_left() {
    let edit = Action::Paste("x".into());
    let ways = [
        ("another tab", vec![Action::RecastTabPrev]),
        ("the response", vec![Action::FocusNext]),
        ("the tab list", vec![Action::RecastList(ListCmd::Focus)]),
        ("its search", vec![Action::RecastList(ListCmd::Search)]),
        (
            "the places",
            vec![
                Action::RecastList(ListCmd::Places),
                Action::Shell(ShellCmd::RailFocus),
            ],
        ),
        ("Cast Settings", keys_in_cast_settings()),
        ("the find field", vec![Action::Find(FindCmd::Open)]),
        ("a dialog", vec![Action::RecastRenameTab]),
        ("an edit", vec![edit]),
        ("a closed tab", vec![Action::RecastCloseTab]),
    ];
    for (name, way) in ways {
        let mut app = two_tabs();
        app.act(insertion(InsertionCmd::Toggle)).settle();
        assert!(app.state.insertion.is_some(), "{name}: {}", app.toast());
        let (marked, drawn) = marks(&mut app);
        assert!(marked > 0 && drawn > 0, "{name}:\n{}", app.screen());
        for action in way {
            app.act(action);
        }
        app.settle();
        assert!(app.state.insertion.is_none(), "{name}:\n{}", app.screen());
        assert_eq!(marks(&mut app), (0, 0), "{name}:\n{}", app.screen());
    }
}

#[test]
fn the_mode_takes_the_keys_wherever_it_starts() {
    for (name, first) in [
        ("the tab list", vec![Action::RecastList(ListCmd::Focus)]),
        ("its search", vec![Action::RecastList(ListCmd::Search)]),
        ("Cast Settings", keys_in_cast_settings()),
        ("the find field", vec![Action::Find(FindCmd::Open)]),
    ] {
        let mut app = two_tabs();
        for action in first {
            app.act(action);
        }
        app.settle();
        app.act(insertion(InsertionCmd::Toggle)).settle();
        assert!(app.state.insertion.is_some(), "{name}: {}", app.toast());
        assert!(marks(&mut app).1 > 0, "{name}:\n{}", app.screen());
        app.keys("enter").settle();
        let list = matches!(app.state.overlay, Some(crate::app::Overlay::Menu(_)));
        assert!(list, "{name}:\n{}", app.screen());
    }
}

/// The request can be replaced under an open list (an engine notice, an
/// agent): the list goes with the mode and says why.
#[test]
fn a_list_open_at_a_point_closes_with_its_request() {
    let mut app = two_tabs();
    app.act(insertion(InsertionCmd::Toggle));
    app.act(insertion(InsertionCmd::Open)).settle();
    assert!(app.state.overlay.is_some(), "{}", app.screen());
    // Nothing changed: it stays.
    app.notice(EngineNotice::VarsChanged).settle();
    assert!(app.state.overlay.is_some() && app.state.insertion.is_some());

    let r = recast(&mut app);
    let first = r.set.tabs()[0].id();
    assert!(r.set.activate(first));
    app.notice(EngineNotice::VarsChanged).settle();
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    assert!(app.state.insertion.is_none());
    let toast = app.toast();
    assert!(toast.contains("pick the point again"), "{toast}");
}
