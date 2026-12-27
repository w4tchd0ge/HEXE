//! The canonical Quick Cast + Scry task at 80×24, by actions, against the
//! loopback "shop" of `qc3_tests` with the real engine (QC2/QC3 review): select
//! a URL parameter value → Quick Cast → "Byte range %00–%ff" → spot the odd
//! responses → diff one against the baseline → send it to Recast. Each step
//! is snapshotted: the menu (title shown, Casts first), the finished results
//! (the first outlier selected, the hints naming the outlier step and the
//! baseline compare), Scry opened by `ritual.compare_baseline` (A = the
//! baseline, B = the outlier) and the Recast tab the pivot preloaded (that
//! row's request and the target it went to, nothing sent).

use std::sync::atomic::Ordering;
use std::time::Duration;

use hexe_core::net::{Scheme, Target};

use super::actions::RitualCmd;
use super::qc3_tests::{results, retime, ritual, shop_origin};
use super::*;
use crate::app::Overlay;
use crate::menu::Entry;
use crate::testkit::{App, RealEngine};
use crate::theme::Depth;

const TEMPLATE: &[u8] = b"GET /?q=x HTTP/1.1\r\nHost: shop.test\r\n\r\n";

/// `text` with the loopback ports masked (`127.0.0.1:#####`) and the real
/// cast time on a response's bottom bar masked (`# ms`).
fn masked(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("127.0.0.1:") {
        let (head, tail) = rest.split_at(at + "127.0.0.1:".len());
        out.push_str(head);
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        out.push_str(&"#".repeat(digits));
        rest = tail.get(digits..).unwrap_or("");
    }
    out.push_str(rest);
    super::qc3_tests::mask_times(&out)
}

/// The screen snapshotted as `<name>_<w>x<h>`, ports masked.
fn snapshot(app: &App, name: &str) {
    let (w, h) = app.size();
    insta::assert_snapshot!(format!("{name}_{w}x{h}"), masked(&app.screen()));
}

/// A Recast tab holding [`TEMPLATE`] for `target`, its request focused and
/// the `q` value (`x`) selected.
fn recast_with_value_selected(app: &mut App, target: Target) {
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(TEMPLATE.to_vec()),
        target,
    });
    app.act(Action::SelectTab(ToolId::Recast.tab()))
        .keys("ctrl+home right right right right right right right right");
    app.keys("shift+right");
}

/// The view position of the selected row and whether it is an outlier.
fn selected_outlier(app: &mut App) -> (usize, bool) {
    let r = results(app);
    let pos = r.selected().unwrap_or_else(|| panic!("nothing selected"));
    (pos, !r.outlier_at(pos).is_empty())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_canonical_task_at_80x24() {
    let mut rig = RealEngine::start().await;
    let shop = shop_origin("cnry_AAAAbbbb11".to_owned()).await;
    let port = shop.addr.port();
    let target = Target::new(Scheme::Http, "127.0.0.1", port);
    let mut app = App::sized(80, 24);
    app.attach(&rig);

    // 1. Select the parameter value and open Quick Cast.
    recast_with_value_selected(&mut app, target);
    app.act(Action::QuickCast);
    let Some(Overlay::Menu(menu)) = &app.state.overlay else {
        panic!("no menu: {}", app.screen());
    };
    let title = format!("Quick Cast · 1 byte: x → 127.0.0.1:{port}");
    assert_eq!(menu.title.as_deref(), Some(title.as_str()));
    assert_eq!(menu.entries()[0], Entry::Header("Saved Casts".to_owned()));
    let screen = app.screen();
    for want in [
        title.as_str(),
        "Saved Casts",
        "Byte range %00–%ff · 256 requests",
        "Enter starts at once · scope checked",
    ] {
        assert!(screen.contains(want), "{want}: {screen}");
    }
    // The title is drawn whole and the Casts lead.
    let casts_row = screen.lines().position(|l| l.contains("Saved Casts"));
    let title_row = screen.lines().position(|l| l.contains(&title));
    assert!(title_row < casts_row, "{screen}");
    snapshot(&app, "task_menu");

    // 2. "Byte range %00–%ff" is the first row: Enter fires it.
    app.keys("enter");
    app.wait_for_screen(&mut rig, "Fire a Quick Cast out of scope?")
        .await;
    app.tick(1_100);
    app.keys("tab enter");
    app.wait_for_screen(&mut rig, "✓ 256 of 256").await;
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(shop.served.load(Ordering::SeqCst), 257);

    // 3. The odd responses: the first outlier is selected and in view, and
    // the toast says how to step and compare.
    let (pos, odd) = selected_outlier(&mut app);
    assert!(odd, "the first outlier is selected: {}", app.screen());
    let first = {
        let r = results(&mut app);
        (0..r.shown())
            .find(|&p| !r.outlier_at(p).is_empty())
            .unwrap()
    };
    assert_eq!(pos, first, "the first one in view order");
    let toast = app.toast();
    assert!(
        toast.ends_with("outliers · o next · b vs baseline"),
        "{toast}"
    );
    // Stable times (a loaded machine adds time outliers), then the first
    // outlier again by keys, so the snapshots do not depend on timing.
    retime(&mut app);
    app.act(Action::ScrollTop);
    app.act(Action::Ritual(RitualCmd::OutlierNext));
    let payload = results(&mut app)
        .selected_row()
        .map(|r| String::from_utf8_lossy(&r.payloads[0]).into_owned())
        .unwrap();
    assert_eq!(payload, "%2D", "the first outlier at stable times");
    // One message fits: the request, then the response again.
    app.act(Action::Message(crate::action::MessageCmd::Request));
    app.wait_for_screen(&mut rig, &format!("GET /?q={payload} HTTP/1.1"))
        .await;
    app.act(Action::Message(crate::action::MessageCmd::Response));
    ritual(&mut app).focus_pane(0);
    app.tick(30_000);
    let screen = app.screen();
    assert!(screen.contains(&format!("{payload} ")), "in view: {screen}");
    let bar = screen.lines().last().unwrap_or_default().to_owned();
    // QA-2757 (ST0 ruling): below 100 columns `^G go to` gives way first,
    // so `b vs baseline` fits beside `o outlier` at 80.
    for want in ["o outlier", "b vs baseline"] {
        assert!(bar.contains(want), "{want}: {bar}");
    }
    assert!(
        screen.contains("differs"),
        "the difference's word: {screen}"
    );
    snapshot(&app, "task_results");
    // The selected outlier keeps `▌` and bold without colour.
    let plain = masked(&app.styled_at(Depth::None));
    insta::assert_snapshot!("task_results_80x24_none", plain);

    // 4. Diff it against the baseline.
    app.act(Action::Ritual(RitualCmd::CompareBaseline));
    let (a, b) = {
        let s = app
            .state
            .scry
            .as_deref()
            .unwrap_or_else(|| panic!("no Scry ({}): {}", app.toast(), app.screen()));
        (s.a.label.clone(), s.b.label.clone())
    };
    assert!(a.starts_with("Ritual #1 · 0 baseline"), "{a}");
    assert!(b.contains(&payload), "{b}");
    app.wait_for_screen(&mut rig, "Welcome to the shop").await;
    app.pump(&mut rig, Duration::from_millis(150)).await;
    app.tick(30_000);
    snapshot(&app, "task_scry");
    app.keys("esc");
    assert!(app.state.scry.is_none());

    // 5. Send it to Recast — after the tab's target was edited (QA-2416):
    // the preloaded tab has the row's request and the target it went to.
    if let Some(t) = ritual(&mut app).tab_mut() {
        t.target = Some(Target::new(Scheme::Https, "elsewhere.test", 8443));
    }
    let served = shop.served.load(Ordering::SeqCst);
    app.act(Action::SendToRecast);
    app.wait_for_screen(&mut rig, "Sent to Recast #2").await;
    app.act(Action::SelectTab(ToolId::Recast.tab()));
    let screen = app.screen();
    assert!(
        screen.contains(&format!("GET /?q={payload} HTTP/1.1")),
        "{screen}"
    );
    assert!(
        screen.contains(&format!("  http 127.0.0.1:{port}")), // the lens context line
        "the row's own target: {screen}"
    );
    assert!(!screen.contains("elsewhere.test"), "{screen}");
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(shop.served.load(Ordering::SeqCst), served, "never cast");
    app.tick(30_000);
    snapshot(&app, "task_recast");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2416, the lazy path: a row whose record was never loaded, pivoted
/// after the tab's target was edited, opens with the row's own target.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_to_recast_keeps_the_rows_target_after_the_tab_target_changed() {
    let mut rig = RealEngine::start().await;
    let shop = shop_origin("cnry_AAAAbbbb11".to_owned()).await;
    let port = shop.addr.port();
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    recast_with_value_selected(&mut app, Target::new(Scheme::Http, "127.0.0.1", port));
    app.act(Action::QuickCast);
    app.keys("enter");
    app.wait_for_screen(&mut rig, "Fire a Quick Cast out of scope?")
        .await;
    app.tick(1_100);
    app.keys("tab enter");
    app.wait_for_screen(&mut rig, "✓ 256 of 256").await;
    app.pump(&mut rig, Duration::from_millis(200)).await;
    // A plain row, selected without loading it; then the target bar edited.
    let pos = {
        let r = results(&mut app);
        (0..r.shown())
            .find(|&p| {
                r.row(p)
                    .is_some_and(|x| x.payloads.first().is_some_and(|y| y == b"%61"))
            })
            .unwrap()
    };
    results(&mut app).select(pos, 10);
    if let Some(t) = ritual(&mut app).tab_mut() {
        t.target = Some(Target::new(Scheme::Https, "elsewhere.test", 8443));
        let hid = t.results.selected_row().and_then(|r| r.history_id);
        assert_ne!(t.shown, hid, "not loaded yet");
    }
    app.act(Action::SendToRecast);
    app.wait_for_screen(&mut rig, "Sent to Recast #2").await;
    app.act(Action::SelectTab(ToolId::Recast.tab()));
    let screen = app.screen();
    assert!(screen.contains("GET /?q=%61 HTTP/1.1"), "{screen}");
    assert!(
        // The lens context line names the target (compact, F2).
        screen.contains(&format!("Recast ▾ http 127.0.0.1:{port}")),
        "{screen}"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}
