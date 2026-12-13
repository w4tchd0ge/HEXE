//! QC1 flow tests through the A8 testkit: select bytes in a request editor,
//! `cast.quick` by key (both chords) and from the editor menu, the menu
//! snapshot, a pick opening a started `Cast: …` Ritual tab, the refusals on
//! non-request panes, and the whole 256-request byte cast against a
//! loopback echo origin with the real engine (scope question included).

use std::time::Duration;

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use crate::action::Action;
use crate::app::Overlay;
use crate::testkit::{assert_screen, echo_origin, App, RealEngine};
use crate::tools::{AppRequest, ToolId};

const RAW: &[u8] = b"GET /?q=abc HTTP/1.1\r\nHost: a.test\r\n\r\n";

/// An app with a Recast tab holding [`RAW`] for `target`, the request
/// pane focused and `abc` selected.
fn recast_with_selection(app: &mut App, target: Target) {
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(RAW.to_vec()),
        target,
    });
    app.act(Action::SelectTab(crate::tools::tab::TabId(2)))
        .keys("ctrl+home right right right right right right right right");
    app.keys("shift+right shift+right shift+right");
}

fn a_test() -> Target {
    Target::new(Scheme::Https, "a.test", 443)
}

fn menu_title(app: &App) -> Option<String> {
    match &app.state.overlay {
        Some(Overlay::Menu(m)) => m.title.clone(),
        _ => None,
    }
}

#[test]
fn quick_cast_opens_the_menu_of_casts_for_the_selection() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = App::sized(w, h);
        recast_with_selection(&mut app, a_test());
        app.act(Action::QuickCast);
        assert_eq!(
            menu_title(&app).as_deref(),
            Some("Quick Cast · 3 bytes: abc → a.test"),
            "{}",
            app.screen()
        );
        let screen = app.screen();
        assert!(
            screen.contains("Byte range %00–%ff · 256 requests"),
            "{screen}"
        );
        // It says Enter fires at once (UX).
        assert!(
            screen.contains("Enter starts at once · scope checked"),
            "{screen}"
        );
        assert_screen!(app, "quick_cast_menu");
    }
    // The palette runs the same verb (no default chord: Space menu,
    // editor menu, palette).
    let mut app = App::sized(120, 40);
    recast_with_selection(&mut app, a_test());
    app.act(Action::QuickCast);
    assert_eq!(
        menu_title(&app).as_deref(),
        Some("Quick Cast · 3 bytes: abc → a.test")
    );
    // Esc closes it, nothing runs.
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    assert_eq!(app.active(), ToolId::Recast);
}

#[test]
fn picking_a_cast_opens_a_started_ritual_tab_preloaded_from_it() {
    let mut app = App::sized(120, 40);
    recast_with_selection(&mut app, a_test());
    app.act(Action::QuickCast);
    // The capture is what fires, whatever has focus by then.
    app.keys("enter");
    assert_eq!(app.active(), ToolId::Ritual, "{}", app.screen());
    // No engine in this test: Ritual's ordinary Start says so.
    assert_eq!(app.toast(), "The engine is still starting · try again");
    let screen = app.screen();
    // The tab strip cuts the name; the full one is the tab's.
    assert!(screen.contains("Quick Cast: Byte range"), "{screen}");
    app.act(Action::Ritual(
        crate::tools::ritual::actions::RitualCmd::Show(
            crate::tools::ritual::actions::RitualView::Payloads,
        ),
    ));
    let screen = app.screen();
    for want in [
        "Byte range",
        "Raw bytes 0x00 – 0xff, step 1",
        "URL-encode payload (rule)",
        "256 requests",
    ] {
        assert!(screen.contains(want), "{want}: {screen}");
    }
}

#[test]
fn quick_cast_refuses_panes_that_are_not_a_request() {
    let mut app = App::sized(120, 40);
    recast_with_selection(&mut app, a_test());
    // The response pane.
    app.keys("tab");
    app.act(Action::QuickCast);
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    assert_eq!(app.toast(), "Quick Cast · focus a request first");
    // A tool without a request editor (Transmuter).
    let mut app = App::sized(120, 40);
    app.act(Action::SelectTab(crate::tools::tab::TabId(5)));
    app.act(Action::QuickCast);
    assert_eq!(app.toast(), "Quick Cast · focus a request first");
}

#[test]
fn the_status_bar_offers_quick_cast_on_a_request_selection() {
    // ST0.a: lens differs — the status line never offers the bound quick-cast key, QA-2757
    // No default chord (the verb is in the Space menu): no hint to show.
    let mut app = App::sized(120, 40);
    app.classic();
    recast_with_selection(&mut app, a_test());
    app.tick(10_000);
    let bar = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(!bar.contains("quick cast"), "{bar}");
    // A key the user binds is offered on a request selection.
    let mut app = App::sized(120, 40);
    app.classic();
    let file = crate::keymap::KeymapFile::parse("[global]\n\"scan.quick_cast\" = \"ctrl+f9\"")
        .expect("parses");
    app.state.keymap.merge(&file).expect("merges");
    recast_with_selection(&mut app, a_test());
    // Past the `Sent to Recast` toast, which stands in for the hints.
    app.tick(10_000);
    let bar = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(bar.contains("quick cast"), "{bar}");
    // Not on the response pane, nor with no selection.
    app.keys("tab");
    let bar = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(!bar.contains("quick cast"), "{bar}");
}

#[test]
fn the_editor_menu_offers_quick_cast_on_requests_only() {
    let mut app = App::sized(120, 40);
    recast_with_selection(&mut app, a_test());
    app.act(Action::ContextMenu);
    let item = |app: &App| match &app.state.overlay {
        Some(Overlay::Menu(m)) => m.item(&Action::QuickCast).map(|i| i.disabled),
        _ => None,
    };
    assert_eq!(item(&app), Some(None), "{}", app.screen());
    // Activating it opens the Quick Cast menu for the same selection.
    app.act(Action::Cancel);
    app.act(Action::ContextMenu);
    assert!(app.screen().contains("Quick Cast…"));
    let (x, y) = app.find_text("Quick Cast…");
    app.click(x, y);
    assert_eq!(
        menu_title(&app).as_deref(),
        Some("Quick Cast · 3 bytes: abc → a.test"),
        "{}",
        app.screen()
    );
    app.keys("esc");
    // The response pane's menu leaves the verb out (P0.1: a verb that can
    // never apply there is not listed).
    app.keys("tab");
    app.act(Action::ContextMenu);
    assert!(
        matches!(app.state.overlay, Some(Overlay::Menu(_))) && item(&app).is_none(),
        "{:?}: {}",
        item(&app),
        app.screen()
    );
}

#[test]
fn a_caret_casts_insert_at_the_caret() {
    let mut app = App::sized(120, 40);
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(RAW.to_vec()),
        target: a_test(),
    });
    app.act(Action::SelectTab(crate::tools::tab::TabId(2)))
        .keys("ctrl+home right right right right right right right right");
    app.act(Action::QuickCast);
    assert_eq!(
        menu_title(&app).as_deref(),
        Some("Quick Cast · inserts at the caret → a.test")
    );
}

/// The whole flow with the real engine: select → `cast.quick` → Enter fires
/// the 256-request byte cast at a loopback echo origin. The origin is out of
/// scope, so Ritual's ordinary scope question comes first (unchanged).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_byte_cast_runs_256_requests_through_ritual() {
    let mut rig = RealEngine::start().await;
    let origin = echo_origin().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    recast_with_selection(
        &mut app,
        Target::new(Scheme::Http, "127.0.0.1", origin.port()),
    );
    app.act(Action::QuickCast);
    app.keys("enter");
    assert_eq!(app.active(), ToolId::Ritual);
    app.wait_for_screen(&mut rig, "Fire a Quick Cast out of scope?")
        .await;
    // The question names the saved Cast and how much goes where.
    assert!(
        app.screen()
            .contains("Quick Cast \"Byte range %00–%ff\" · 256 requests to"),
        "{}",
        app.screen()
    );
    app.tick(1_100);
    app.keys("tab enter");
    app.wait_for_screen(&mut rig, "256/256 finished").await;
    let screen = app.screen();
    assert!(screen.contains("Quick Cast: Byte range"), "{screen}");
    // The baseline row (QC3) leads and is selected; the first payload row
    // is next.
    assert!(screen.contains("baseline"), "{screen}");
    app.keys("down");
    app.wait_for_screen(&mut rig, "GET /?q=%00 HTTP/1.1").await;
    let screen = app.screen();
    // Each byte percent-encoded, upper-case hex, as sent.
    for want in ["%00", "%0C", "GET /?q=%00 HTTP/1.1"] {
        assert!(screen.contains(want), "{want}: {screen}");
    }
    app.pump(&mut rig, Duration::from_millis(100)).await;
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA (QC1, rule 9 exception): the auto-start goes through Ritual's
/// ordinary scope gate. An out-of-scope target gets the question and **no
/// connection is made** while it is open; Enter (Cancel) sends nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn qa_an_out_of_scope_cast_sends_nothing_without_the_confirm() {
    let mut rig = RealEngine::start().await;
    let (origin, connections) = crate::testkit::counting_origin().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    recast_with_selection(
        &mut app,
        Target::new(Scheme::Http, "127.0.0.1", origin.port()),
    );
    app.act(Action::QuickCast);
    app.keys("enter");
    assert_eq!(app.active(), ToolId::Ritual);
    app.wait_for_screen(&mut rig, "Fire a Quick Cast out of scope?")
        .await;
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 0);
    // Past the dialog's input grace, as the 256-request test does.
    app.tick(1_100);
    app.keys("enter");
    assert!(app.state.overlay.is_none(), "Enter is Cancel");
    assert_eq!(app.toast(), "Attack not started · nothing sent");
    app.pump(&mut rig, Duration::from_millis(300)).await;
    assert_eq!(rig.engine.handle().ritual_attacks(), 0);
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 0);
    rig.shutdown(Duration::from_secs(3)).await;
}
