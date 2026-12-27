//! J3: the walkthrough overlay through the real input path (keyboard and
//! mouse), its snapshots at 80×24 and 200×60, the once-only logic and
//! reopening from the palette and Help.

use std::path::PathBuf;

use crate::action::Action;
use crate::app::{AppState, Overlay};
use crate::engine::notice::EngineNotice;
use crate::onboarding::{Platform, Step, WalkCmd};
use crate::testkit::engine::notices;
use crate::testkit::App;

const CA: &str = "/home/me/.local/state/hexe/ca/hexe-ca-cert.pem";

/// An app with the CA and a running listener reported, walkthrough open
/// as at a first start.
fn first_start(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.notice(EngineNotice::CaReady {
        cert_path: PathBuf::from(CA),
    });
    app.notice(notices::running("127.0.0.1:8080"));
    // Q9's "Your terminal" step (after the statement) has its own tests.
    app.state.terminal_seen = true;
    app.state.start_walkthrough(true);
    app.state.dirty = true;
    app.settle();
    app
}

fn walk(app: &App) -> &crate::onboarding::Walkthrough {
    match &app.state.overlay {
        Some(Overlay::Walkthrough(w)) => w,
        other => panic!("no walkthrough: {other:?}"),
    }
}

fn set_platform(app: &mut App, p: Platform) {
    if let Some(Overlay::Walkthrough(w)) = &mut app.state.overlay {
        w.platform = p;
    }
    app.state.dirty = true;
    app.settle();
}

#[cfg(target_os = "linux")]
#[test]
fn snapshots_at_80x24_and_200x60() {
    for (w, h) in [(80, 24), (200, 60)] {
        let mut app = first_start(w, h);
        insta::assert_snapshot!(format!("walkthrough_1_authorized_{w}x{h}"), app.screen());
        app.keys("enter");
        set_platform(&mut app, Platform::Firefox);
        insta::assert_snapshot!(format!("walkthrough_2_ca_firefox_{w}x{h}"), app.screen());
        set_platform(&mut app, Platform::Debian);
        insta::assert_snapshot!(format!("walkthrough_2_ca_debian_{w}x{h}"), app.screen());
        app.keys("enter");
        insta::assert_snapshot!(format!("walkthrough_3_proxy_{w}x{h}"), app.screen());
        app.keys("enter");
        insta::assert_snapshot!(format!("walkthrough_4_check_{w}x{h}"), app.screen());
    }
}

/// J3 UX review #4: the Check step after a request, then after a
/// rejected certificate, at the design target. The waiting hint goes once
/// a request is seen.
#[cfg(target_os = "linux")]
#[test]
fn check_step_snapshots_seen_and_rejected() {
    let mut app = first_start(80, 24);
    app.keys("enter 4");
    assert!(
        app.screen()
            .contains("Nothing yet? Check the browser's proxy settings (step 3)."),
        "{}",
        app.screen()
    );
    app.state.proxy.seen.request("shop.test", false);
    app.state.dirty = true;
    app.settle();
    let screen = app.screen();
    assert!(!screen.contains("Nothing yet?"), "{screen}");
    insta::assert_snapshot!("walkthrough_4_check_seen_80x24", screen);
    app.notice(EngineNotice::ProxyError {
        kind: hexe_core::proxy::ProxyErrorKind::ClientTls,
        message: "unknown ca".to_owned(),
        host: None,
    });
    insta::assert_snapshot!("walkthrough_4_check_rejected_80x24", app.screen());
}

/// J3 UX review #1, #2, #3, #5: per-tab cautions all say to remove the
/// CA, the footers name their keys, step 3 points back at the file.
#[test]
fn review_copy_is_in_place() {
    let mut app = first_start(80, 24);
    assert!(
        app.screen().contains("Esc: ask again next start"),
        "{}",
        app.screen()
    );
    app.keys("enter");
    assert!(
        app.screen().contains("Tab platform · c copy"),
        "{}",
        app.screen()
    );
    for p in Platform::ALL {
        set_platform(&mut app, p);
        let screen = app.screen();
        let caution = crate::onboarding::caution(p);
        assert!(caution.contains("after testing"), "{p:?}");
        // Drawn (wrapped): its words, in order, on the screen.
        let flat: String = screen.split_whitespace().collect::<Vec<_>>().join(" ");
        let words: String = caution.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            flat.replace(" ┃ ┃ ", " ").contains(&words),
            "{p:?}\n{screen}"
        );
        assert!(
            screen.contains(&format!("[{}]", p.title())),
            "{p:?}\n{screen}"
        );
    }
    set_platform(&mut app, Platform::ChromeLinux);
    assert!(app.screen().contains("shared by every Chrome"));
    set_platform(&mut app, Platform::Debian);
    assert!(app.screen().contains("System-wide"));
    app.keys("enter");
    assert!(
        app.screen().contains("or use the file from step 2"),
        "{}",
        app.screen()
    );
}

/// Every step fits 80×24 without scrolling on any platform tab: the
/// whole content is visible at the design target.
#[test]
fn every_step_fits_80x24() {
    let mut app = first_start(80, 24);
    app.keys("enter");
    for p in Platform::ALL {
        set_platform(&mut app, p);
        let screen = app.screen();
        assert!(!screen.contains("more "), "{p:?}\n{screen}");
        assert!(screen.contains("[ Next ▸ ]"), "{p:?}\n{screen}");
    }
    for _ in 0..2 {
        app.keys("enter");
        let screen = app.screen();
        assert!(!screen.contains("more "), "{screen}");
    }
    assert_eq!(walk(&app).step, Step::Check);
}

/// QA-270: below 60x16 the button row must not overdraw Back with the
/// right-hand buttons. Back and the primary stay legible; Copy is dropped
/// when there is no room for all three.
#[test]
fn narrow_button_row_never_overlaps_back() {
    for (w, h) in [(60, 16), (50, 12), (40, 10)] {
        let mut app = first_start(w, h);
        app.keys("enter"); // acknowledge, step 2 (Trust the CA) has Copy
        let screen = app.screen();
        // No interleaving like `[ ◂ Bac[ Copy commands ]`.
        assert!(
            !screen.contains("Bac[") && !screen.contains("Back[") && !screen.contains("]["),
            "{w}x{h}: buttons overlap:\n{screen}"
        );
        // Back and the primary stay whole.
        assert!(screen.contains("[ ◂ Back ]"), "{w}x{h}: no Back:\n{screen}");
        assert!(screen.contains("[ Next ▸ ]"), "{w}x{h}: no Next:\n{screen}");
    }
}

/// The Check step follows a real request through a real proxy (the test
/// is the browser; hexe itself sends nothing), then a refused handshake.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_check_step_reports_what_the_proxy_saw() {
    use crate::testkit::engine::{echo_origin, RealEngine};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(80, 24);
    app.attach(&rig);
    app.state.terminal_seen = true;
    app.state.start_walkthrough(true);
    app.keys("enter 4");
    app.wait_for_screen(&mut rig, "Waiting for your browser…")
        .await;
    let origin = echo_origin().await;
    let proxy = rig.proxy_addr().await;
    let mut conn = match tokio::net::TcpStream::connect(proxy).await {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    };
    let req =
        format!("GET http://{origin}/ HTTP/1.1\r\nHost: {origin}\r\nConnection: close\r\n\r\n");
    if let Err(e) = conn.write_all(req.as_bytes()).await {
        panic!("{e}");
    }
    let mut buf = Vec::new();
    let _ = conn.read_to_end(&mut buf).await;
    app.wait_for_screen(&mut rig, "first request seen · 127.0.0.1")
        .await;
    assert!(app.screen().contains("Waiting for an https:// page"));
    app.notice(EngineNotice::ProxyError {
        kind: hexe_core::proxy::ProxyErrorKind::ClientTls,
        message: "unknown ca".to_owned(),
        host: None,
    });
    let screen = app.screen();
    assert!(screen.contains("refused hexe's certificate"), "{screen}");
    rig.shutdown(std::time::Duration::from_secs(5)).await;
}

#[test]
fn shown_once_until_acknowledged_and_not_for_temp_runs() {
    // --temp (or no config dir): not shown.
    let mut s = App::sized(80, 24);
    s.state.start_walkthrough(false);
    assert!(s.state.overlay.is_none());
    // Seen in the config: not shown.
    let mut s = App::sized(80, 24);
    s.state.walkthrough_seen = true;
    s.state.start_walkthrough(true);
    assert!(s.state.overlay.is_none());

    // Closed without acknowledging: says it comes back, nothing is
    // remembered.
    let mut app = first_start(80, 24);
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    assert!(!app.state.walkthrough_seen);
    assert!(
        app.toast().contains("shows again next start"),
        "{}",
        app.toast()
    );

    // Acknowledged: remembered (the write waits for the engine here).
    let mut app = first_start(80, 24);
    app.keys("enter");
    assert!(app.state.walkthrough_seen);
    assert_eq!(walk(&app).step, Step::TrustCa);
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    app.state.start_walkthrough(true);
    assert!(app.state.overlay.is_none(), "once only");
}

#[test]
fn reopens_from_the_palette_and_from_help() {
    let mut app = App::sized(80, 24);
    app.state.walkthrough_seen = true;
    app.act(Action::CommandPalette);
    app.type_text("first-run walk");
    app.keys("enter");
    // A reopen starts at step 1, already acknowledged.
    assert_eq!(walk(&app).step, Step::Authorized);
    assert!(walk(&app).acknowledged);
    assert!(app.screen().contains("You acknowledged this statement"));
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    assert!(app.toast().is_empty() || !app.toast().contains("next start"));

    // Help: the Getting started row is a button.
    app.act(Action::Help);
    app.type_text("walkthrough");
    let (x, y) = app.find_text("First-run walkthrough");
    app.click(x + 2, y);
    assert_eq!(walk(&app).step, Step::Authorized);
}

#[test]
fn the_mouse_drives_every_control() {
    let mut app = first_start(80, 24);
    // Steps past 1 are not clickable before the acknowledgement.
    let (x, y) = app.find_text("4 Check");
    app.click(x, y);
    assert_eq!(walk(&app).step, Step::Authorized);
    // The acknowledgement fires on release.
    let (x, y) = app.find_text("[ I understand ]");
    app.press(x + 2, y);
    assert!(!app.state.walkthrough_seen);
    app.release(x + 2, y);
    assert!(app.state.walkthrough_seen);
    assert_eq!(walk(&app).step, Step::TrustCa);
    // A platform chip.
    let (x, y) = app.find_text("Windows");
    app.click(x, y);
    assert_eq!(walk(&app).platform, Platform::Windows);
    assert!(
        app.screen().contains("Import-Certificate"),
        "{}",
        app.screen()
    );
    // Copy.
    let (x, y) = app.find_text("[ Copy commands ]");
    app.click(x + 2, y);
    assert!(
        app.state
            .clipboard
            .internal()
            .is_some_and(|c| c.starts_with("Import-Certificate -FilePath hexe-ca.pem")),
        "{:?}",
        app.state.clipboard.internal()
    );
    // The step strip, Back, and a click outside (nothing).
    let (x, y) = app.find_text("3 Proxy settings");
    app.click(x, y);
    assert_eq!(walk(&app).step, Step::Proxy);
    let (x, y) = app.find_text("[ ◂ Back ]");
    app.click(x + 2, y);
    assert_eq!(walk(&app).step, Step::TrustCa);
    app.click(0, 23);
    assert!(matches!(app.state.overlay, Some(Overlay::Walkthrough(_))));
    // Done closes.
    app.act(Action::Walkthrough(WalkCmd::Go(Step::Check)));
    let (x, y) = app.find_text("[ Done ]");
    app.press(x + 2, y);
    app.release(x + 2, y);
    assert!(app.state.overlay.is_none());
}

#[test]
fn a_small_terminal_scrolls_the_body() {
    let mut app = first_start(60, 16);
    app.keys("enter");
    set_platform(&mut app, Platform::Fedora);
    let screen = app.screen();
    assert!(screen.contains("more"), "{screen}");
    app.keys("end");
    assert!(walk(&app).scroll > 0);
    let screen = app.screen();
    assert!(screen.contains("above"), "{screen}");
}

/// The acknowledgement goes through the J5 writer into `config.toml`
/// (comments kept), and a config loaded from it does not show the
/// walkthrough again. Real engine, temp config dir.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_acknowledgement_is_written_to_config_toml() {
    use crate::testkit::engine::RealEngine;
    let cfg = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    };
    let file = cfg.path().join(crate::config::CONFIG_FILE);
    if let Err(e) = std::fs::write(&file, "# mine\n[startup]\nmode = \"last\" # keep\n") {
        panic!("{e}");
    }
    let config = match crate::config::load(cfg.path()) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    };
    let state = AppState::from_config(&config);
    assert!(!state.walkthrough_seen);
    let mut app = App::with_state(state, 80, 24);
    app.state.terminal_seen = true;
    // The statement's own write (J3): with "Your setup" next, the flag is
    // saved with that card's answer (`setup_app_tests`).
    app.state.chain_before_setup = true;
    app.state.start_walkthrough(true);
    app.settle();
    // Acknowledged before the engine is up: the write waits for it.
    app.keys("enter");
    let mut rig = RealEngine::start().await;
    app.attach(&rig);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        app.pump(&mut rig, std::time::Duration::from_millis(200))
            .await;
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        if text.contains("walkthrough_seen = true") {
            assert!(text.contains("# mine") && text.contains("# keep"), "{text}");
            break;
        }
        assert!(std::time::Instant::now() < deadline, "not written:\n{text}");
    }
    let again = match crate::config::load(cfg.path()) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    };
    assert!(again.settings.startup.walkthrough_seen);
    let mut next = AppState::from_config(&again);
    next.start_walkthrough(true);
    assert!(next.overlay.is_none());
    rig.shutdown(std::time::Duration::from_secs(5)).await;
}

/// J3 QA: an acknowledgement made before the engine is up is written
/// against the file as it is at write time: an edit made meanwhile (in
/// another editor) is kept, and a file broken meanwhile is left alone
/// byte for byte, with a toast. Real engine, temp config dir.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_acknowledgement_never_clobbers_a_concurrent_edit() {
    use crate::testkit::engine::RealEngine;
    for broken in [false, true] {
        let cfg = match tempfile::tempdir() {
            Ok(d) => d,
            Err(e) => panic!("{e}"),
        };
        let file = cfg.path().join(crate::config::CONFIG_FILE);
        if let Err(e) = std::fs::write(&file, "# mine\n[startup]\nmode = \"last\"\n") {
            panic!("{e}");
        }
        let config = match crate::config::load(cfg.path()) {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        let mut app = App::with_state(AppState::from_config(&config), 80, 24);
        app.state.terminal_seen = true;
        app.state.chain_before_setup = true;
        app.state.start_walkthrough(true);
        app.settle();
        app.keys("enter");
        // Edited outside hexe while the engine starts.
        let edited = if broken {
            "# mine\n[startup\nmode = \"last\"\n"
        } else {
            "# mine\n[startup]\nmode = \"last\"\n# added meanwhile\n[ui]\nkey_labels = \"produced\"\n"
        };
        if let Err(e) = std::fs::write(&file, edited) {
            panic!("{e}");
        }
        let mut rig = RealEngine::start().await;
        app.attach(&rig);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            app.pump(&mut rig, std::time::Duration::from_millis(200))
                .await;
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            if broken {
                if app.toast().contains("not remembered") {
                    assert_eq!(text, edited, "a broken file is left alone");
                    break;
                }
            } else if text.contains("walkthrough_seen = true") {
                assert!(
                    text.contains("# added meanwhile")
                        && text.contains("key_labels = \"produced\""),
                    "{text}"
                );
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "broken={broken}: {}\n{text}",
                app.toast()
            );
        }
        rig.shutdown(std::time::Duration::from_secs(5)).await;
    }
}

/// Playtest A3 "everywhere": the walkthrough's scrolling body has a bar on
/// its frame; a drag scrolls it to the end and back.
#[test]
fn a3_a_small_terminal_body_has_a_bar_that_drags() {
    let mut app = first_start(60, 16);
    app.keys("enter");
    set_platform(&mut app, Platform::Fedora);
    let bar = |app: &App| {
        app.hits()
            .regions()
            .iter()
            .rev()
            .find_map(|(r, t)| match t {
                crate::hit::HitTarget::ScrollBar(b) => Some((*r, **b)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no bar:\n{}", app.screen()))
    };
    let (track, b) = bar(&app);
    assert_eq!(b.offset, 0);
    insta::assert_snapshot!("a3_walkthrough_bar_60x16", app.screen());
    let thumb = |track: ratatui::layout::Rect, b: &crate::hit::ScrollBar| {
        let t = crate::ui::kit::scrollbar::thumb(track.height, b.total, b.view, b.offset)
            .unwrap_or_else(|| panic!("no thumb"));
        (track.x, track.y + t.pos)
    };
    app.drag(thumb(track, &b), (track.x, 15));
    let (track, end) = bar(&app);
    assert_eq!(end.offset + end.view, end.total, "the last screenful");
    assert!(!app.screen().contains("more  Tab"), "{}", app.screen());
    app.drag(thumb(track, &end), (track.x, 0));
    assert_eq!(walk(&app).scroll, 0);
    assert!(matches!(app.state.overlay, Some(Overlay::Walkthrough(_))));
}
