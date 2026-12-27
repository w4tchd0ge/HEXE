//! PT042-A P4: one find per side for all of Recast's tabs (`recast.md`
//! §3.1a): it stays open across tabs with its text, mode and replace text,
//! its hits are the shown tab's, and closing it closes it everywhere.

use super::*;
use crate::action::FindCmd;
use crate::testkit::RealEngine;
use crate::ui::roles::message::Find;

fn app_of(r: Recast) -> App {
    let mut app = App::with_state(app_with(r), 120, 40);
    app.lens();
    app
}

fn recast(app: &App) -> &Recast {
    crate::shell::goto_tests::recast(app)
}

fn find(app: &App, pane: usize) -> &Find {
    &recast(app).find[pane]
}

fn hits(app: &App, tab: usize, pane: usize) -> usize {
    let r = recast(app);
    let id = r.set.tabs()[tab].id();
    let ui = &r.tabs[&id];
    let ed = if pane == RESPONSE {
        &ui.response
    } else {
        &ui.request
    };
    ed.hits().0.len()
}

#[test]
fn a_find_is_kept_across_tabs_and_searches_the_one_shown() {
    let mut r = Recast::default();
    send_to(&mut r, "/shop?shop=1", 80);
    send_to(&mut r, "/other?sho=1", 80);
    let mut app = app_of(r);
    app.keys("ctrl+f")
        .type_text("sho")
        .keys("tab")
        .type_text("new");
    let here = find(&app, REQUEST).count().0;
    assert_eq!(hits(&app, 1, REQUEST), 1, "{here}");
    app.act(Action::Find(FindCmd::Case));
    app.keys("alt+.");
    assert_eq!(recast(&app).set.active_index(), Some(0));
    let f = find(&app, REQUEST);
    assert!(f.open() && f.typing(), "the field keeps the keys");
    assert_eq!((f.query(), f.replace_text()), ("sho", "new"));
    assert_eq!(hits(&app, 0, REQUEST), 2, "the shown tab's hits");
    assert_eq!(hits(&app, 1, REQUEST), 0, "the tab left has no marks");
    assert!(app.screen().contains("/2"), "{}", app.screen());
    // Replacing acts on the shown tab alone.
    app.act(Action::Find(FindCmd::ReplaceAll));
    app.keys("alt+,");
    assert_eq!(hits(&app, 1, REQUEST), 1);
    // Closed for one, closed for all.
    app.keys("esc");
    assert!(!find(&app, REQUEST).open());
    app.keys("alt+.");
    assert!(!find(&app, REQUEST).open());
    assert_eq!(hits(&app, 0, REQUEST), 0);
}

#[tokio::test]
async fn request_and_response_keep_their_own_find() {
    let mut app = app_of(tabs_for_scry());
    let (x, y) = app.pane(RESPONSE);
    app.click(x, y).keys("ctrl+f").type_text("X: ");
    assert_eq!(hits(&app, 1, RESPONSE), 1);
    app.keys("alt+,");
    assert_eq!(find(&app, RESPONSE).query(), "X: ");
    assert_eq!(hits(&app, 0, RESPONSE), 1);
    assert!(!find(&app, REQUEST).open(), "the request's bar is its own");
    // A tab with no response has no bar to type in: the keys go to its
    // pane, and the bar is back on a tab that has one.
    app.act(Action::RecastNewTab);
    let (x, y) = app.pane(RESPONSE);
    app.click(x, y);
    assert_eq!(app.chain(), [Context::Editor, Context::Recast]);
    app.keys("alt+,");
    assert!(find(&app, RESPONSE).open());
    assert_eq!(hits(&app, 1, RESPONSE), 1);
}

/// A large message is searched on the engine's pool: the switch draws at
/// once with `…`, and the hits land later; an answer about the tab left
/// is dropped.
#[tokio::test(flavor = "multi_thread")]
async fn a_large_message_is_searched_off_the_ui_thread() {
    let mut r = Recast::default();
    for n in 1..=2 {
        let mut raw = format!("POST /{n} HTTP/1.1\r\nHost: shop.test\r\n\r\n").into_bytes();
        raw.extend(b"needle ".repeat(n));
        raw.extend(vec![b'.'; 512 * 1024]);
        r.receive(
            &AppRequest::SendToRecast {
                request: HttpMessage::request(raw),
                target: target(80),
            },
            &mut cx(),
        );
    }
    let mut rig = RealEngine::start().await;
    let mut app = app_of(r);
    app.attach(&rig);
    app.keys("ctrl+f").type_text("needle");
    app.keys("alt+,");
    assert_eq!(find(&app, REQUEST).count().0, "…");
    app.wait_for_screen(&mut rig, "1/1").await;
    assert_eq!(find(&app, REQUEST).count().0, "1/1");
    assert_eq!(hits(&app, 1, REQUEST), 0);
}
