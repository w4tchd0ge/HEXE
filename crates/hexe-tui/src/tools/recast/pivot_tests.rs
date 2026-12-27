//! EG5 (spec P3, acceptance 10): the pivot popup on a param name selected
//! in a Recast request resolves against the world off the UI thread: the
//! param of that endpoint when the request was sent there, the
//! whole-project name for a URL never sent, and the menu title says which.
//! (A right press opens the same menu through the same `open_menu`.)

use super::*;
use crate::testkit::RealEngine;
use hexe_core::history::NewEntry;

fn recast_mut(app: &mut App) -> &mut Recast {
    match app
        .state
        .tools
        .get_mut(ToolId::Recast.index())
        .and_then(|t| t.as_any_mut())
        .and_then(|a| a.downcast_mut::<Recast>())
    {
        Some(r) => r,
        None => panic!("no Recast"),
    }
}

fn shop(path: &str) -> HttpMessage {
    HttpMessage::request(format!("GET {path} HTTP/1.1\r\nHost: shop.example\r\n\r\n").into_bytes())
}

fn row(path: &str) -> NewEntry {
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, "shop.example", 443),
        shop(path),
        Some(HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec())),
    )
}

/// Opens `path` in a new Recast tab aimed at `shop.example:443` with the
/// first `id` selected in its request editor, the request pane focused.
fn open_with_id_selected(app: &mut App, path: &str) {
    let r = recast_mut(app);
    let mut c = cx();
    r.receive(
        &AppRequest::SendToRecast {
            request: shop(path),
            target: Target::new(Scheme::Https, "shop.example", 443),
        },
        &mut c,
    );
    let Some(id) = r.set.active_id() else {
        panic!("no tab")
    };
    let Some(ui) = r.tabs.get_mut(&id) else {
        panic!("no editor")
    };
    let bytes = ui.request.message().as_bytes().to_vec();
    let at = bytes
        .windows(2)
        .position(|w| w == b"id")
        .unwrap_or_else(|| panic!("no id in {path}"));
    ui.request
        .set_selection(hexe_core::http::Span::new(at, at + 2));
    r.panes.set_focus(REQUEST);
    app.state.dirty = true;
    app.settle();
}

/// Opens the pivot menu until its title names `want` (the world takes the
/// traffic in its own time), then closes it.
async fn title_until(app: &mut App, rig: &mut RealEngine, want: &str) -> String {
    for _ in 0..crate::testkit::engine::polls(50) {
        app.act(Action::PivotOpen);
        app.wait_for_screen(rig, "id · ").await;
        let screen = app.screen();
        app.keys("esc");
        if screen.contains(want) {
            return screen;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the menu never read {want:?}:\n{}", app.screen())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_selected_param_pivots_on_its_endpoint_or_on_any_endpoint() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .history()
        .unwrap()
        .insert(vec![row("/user?id=1"), row("/other?id=2")])
        .await
        .unwrap();
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.act(Action::SelectTab(ToolId::Recast.tab()));

    // A request sent to `/user`: its endpoint's param, the P3 rows last.
    open_with_id_selected(&mut app, "/user?id=1");
    let screen = title_until(&mut app, &mut rig, "id · GET /user").await;
    let carrying = screen.find("→ requests carrying `id`").expect(&screen);
    let here = screen.find("→ same param on this endpoint").expect(&screen);
    let elsewhere = screen.find("→ same name elsewhere").expect(&screen);
    assert!(carrying < here && here < elsewhere, "{screen}");

    // The same name in a request to a URL never sent: the whole-project
    // name, said in the title; only the old row.
    open_with_id_selected(&mut app, "/never-sent?id=1");
    let screen = title_until(&mut app, &mut rig, "id · any endpoint").await;
    assert!(screen.contains("→ requests carrying `id`"), "{screen}");
    assert!(!screen.contains("same param on this endpoint"), "{screen}");

    rig.shutdown(Duration::from_secs(3)).await;
}

/// EG5 review: a pivot row's label carries traffic text (here a param name
/// with a bidi override); the menu draws labels as given, so the rows pass
/// the escape model when they arrive, like the title does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pivot_rows_escape_a_hostile_param_name() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let path = "/user?a\u{202e}b=1";
    handle
        .history()
        .unwrap()
        .insert(vec![row(path)])
        .await
        .unwrap();
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.act(Action::SelectTab(ToolId::Recast.tab()));
    {
        let r = recast_mut(&mut app);
        let mut c = cx();
        r.receive(
            &AppRequest::SendToRecast {
                request: shop(path),
                target: Target::new(Scheme::Https, "shop.example", 443),
            },
            &mut c,
        );
        let Some(id) = r.set.active_id() else {
            panic!("no tab")
        };
        let Some(ui) = r.tabs.get_mut(&id) else {
            panic!("no editor")
        };
        let bytes = ui.request.message().as_bytes().to_vec();
        let name = "a\u{202e}b".as_bytes();
        let at = bytes
            .windows(name.len())
            .position(|w| w == name)
            .unwrap_or_else(|| panic!("no name in {path}"));
        ui.request
            .set_selection(hexe_core::http::Span::new(at, at + name.len()));
        r.panes.set_focus(REQUEST);
    }
    app.state.dirty = true;
    app.settle();
    let mut screen = String::new();
    for _ in 0..crate::testkit::engine::polls(50) {
        app.act(Action::PivotOpen);
        app.wait_for_screen(&mut rig, "→ requests carrying").await;
        screen = app.screen();
        app.keys("esc");
        if screen.contains("a·b · GET /user") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(screen.contains("→ requests carrying `a·b`"), "{screen}");
    assert!(!screen.contains('\u{202e}'), "{screen}");
    rig.shutdown(Duration::from_secs(3)).await;
}
