//! The "port in use" dialog in the app (playtest C1): its screens at 80×24
//! and 160×45, keys and clicks routed through `Action`, the queue behind
//! other overlays, and against a real engine: a taken port opens it with a
//! free port, `Enter` starts the proxy there and the address is saved.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::action::Action;
use crate::app::Overlay;
use crate::engine::{EngineNotice, ListenerState};
use crate::hit::HitTarget;
use crate::port_prompt::{PortCmd, PortPrompt, Stop, NOT_A_PORT};
use crate::testkit::{assert_screen, App, RealEngine};

fn addr(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

fn in_use(port: u16, free: Option<u16>) -> EngineNotice {
    EngineNotice::ProxyPortInUse {
        addr: addr(port),
        free,
    }
}

fn stopped(port: u16, reason: &str) -> EngineNotice {
    EngineNotice::Listener(ListenerState::Stopped {
        addr: addr(port),
        reason: reason.to_owned(),
    })
}

/// A lens app the engine told that 8080 is taken and 8081 is free.
fn blocked(w: u16, h: u16) -> App {
    let mut a = App::sized(w, h);
    a.lens();
    a.notice(in_use(8080, Some(8081)));
    a.notice(stopped(8080, "port in use"));
    a.settle();
    a
}

fn prompt(a: &App) -> &PortPrompt {
    match &a.state.overlay {
        Some(Overlay::PortInUse(p)) => p,
        other => panic!("no port dialog: {other:?}"),
    }
}

fn click_on(a: &mut App, cmd: PortCmd) {
    let (x, y) = a.find(|t| match t {
        HitTarget::Button(b) | HitTarget::ReleaseButton(b) => **b == Action::PortPrompt(cmd),
        _ => false,
    });
    a.click(x, y);
}

#[test]
fn a_taken_port_opens_the_dialog_at_80x24_and_160x45() {
    for (w, h) in [(80, 24), (160, 45)] {
        let mut a = blocked(w, h);
        let s = a.screen();
        for want in [
            "Port 8080 is in use by other software",
            "The proxy is stopped. Pick another port:",
            "Port 8081",
            "on 127.0.0.1",
            "[ Use this port ]",
            "[ Keep stopped ]",
        ] {
            assert!(s.contains(want), "{want}:\n{s}");
        }
        // No config file in this app: nothing to save to, and it says so.
        assert!(s.contains("no config file"), "{s}");
        // UX review: both answers are in the status line at every width,
        // 80x24 included (it had only `Esc keep stopped` there).
        let status = s.lines().last().unwrap_or_default();
        assert!(
            status.contains("Enter use · ") && status.trim_end().ends_with("Esc keep stopped"),
            "{w}x{h}: {status}"
        );
        assert!(!status.contains("use this port"), "{status}");
        assert_eq!(prompt(&a).focus, Stop::Port);
        assert!(a.cursor().is_some(), "the caret is in the field");
        assert_screen!(a, "port_prompt");
        // Esc keeps the proxy stopped and the dialog does not come back
        // on its own.
        a.keys("esc").settle();
        assert!(a.state.overlay.is_none());
        a.settle();
        assert!(a.state.overlay.is_none());
        // The palette's action brings it back.
        a.act(Action::PortPrompt(PortCmd::Open)).settle();
        assert_eq!(prompt(&a).input.text(), "8081");
    }
}

#[test]
fn keys_and_clicks_reach_every_control() {
    let mut a = blocked(100, 30);
    // Typing replaces the port; letters are not typed.
    a.keys("backspace backspace backspace backspace");
    a.type_text("9x0");
    assert_eq!(prompt(&a).input.text(), "90");
    // Nothing that is a port: refused inline (no engine is asked).
    a.keys("backspace backspace enter").settle();
    assert_eq!(prompt(&a).error.as_deref(), Some(NOT_A_PORT));
    assert!(a.screen().contains(NOT_A_PORT), "{}", a.screen());
    a.type_text("0");
    click_on(&mut a, PortCmd::Use);
    assert_eq!(prompt(&a).error.as_deref(), Some(NOT_A_PORT));
    // Tab walks the controls; a click focuses the field again.
    a.keys("tab");
    assert_eq!(prompt(&a).focus, Stop::Use, "no checkbox without a config");
    a.keys("tab");
    assert_eq!(prompt(&a).focus, Stop::Keep);
    click_on(&mut a, PortCmd::Focus(Stop::Port));
    assert_eq!(prompt(&a).focus, Stop::Port);
    // [ Keep stopped ] by mouse.
    click_on(&mut a, PortCmd::Keep);
    assert!(a.state.overlay.is_none());
    // Enter on [ Keep stopped ] by keyboard.
    a.act(Action::PortPrompt(PortCmd::Open)).settle();
    a.keys("tab tab enter").settle();
    assert!(a.state.overlay.is_none());
    // With no port known to be taken the action says so.
    let mut a = App::sized(80, 24);
    a.lens();
    a.act(Action::PortPrompt(PortCmd::Open)).settle();
    assert!(a.state.overlay.is_none());
    assert_eq!(a.toast(), NOT_BLOCKED);
}

#[test]
fn the_dialog_waits_behind_another_overlay_and_a_running_proxy_ends_it() {
    // The palette is up when the news arrives: the dialog waits.
    let mut a = App::sized(100, 30);
    a.lens();
    a.act(Action::CommandPalette).settle();
    a.notice(in_use(8080, Some(8081)));
    a.settle();
    assert!(matches!(a.state.overlay, Some(Overlay::Palette(_))));
    a.keys("esc").settle();
    a.settle();
    assert_eq!(prompt(&a).input.text(), "8081");
    // The first-start steps: it waits behind them too.
    let mut a = App::sized(100, 30);
    a.lens();
    a.state.tutorial.first_start = true;
    a.notice(in_use(8080, Some(8081)));
    a.settle();
    assert!(a.state.overlay.is_none());
    a.state.tutorial.first_start = false;
    a.state.dirty = true;
    a.settle();
    a.settle();
    assert!(matches!(a.state.overlay, Some(Overlay::PortInUse(_))));
    // The proxy runs after all (a retry, a port changed in Settings): the
    // dialog closes and nothing is due any more.
    a.notice(EngineNotice::Listener(ListenerState::Running(addr(8080))));
    a.settle();
    assert!(a.state.overlay.is_none());
    assert_eq!(a.state.port_blocked, None);
    // A port that is taken too is said inline, with the next free one.
    let mut a = blocked(100, 30);
    if let Some(Overlay::PortInUse(p)) = &mut a.state.overlay {
        p.trying = Some(8081);
    }
    a.notice(in_use(8081, Some(8083)));
    a.notice(stopped(8081, "port in use"));
    a.settle();
    assert_eq!(prompt(&a).error.as_deref(), Some("Port 8081 is in use too"));
    assert_eq!(prompt(&a).input.text(), "8083");
    assert!(
        a.screen().contains("Port 8081 is in use too"),
        "{}",
        a.screen()
    );
    // Another reason for a failed try.
    if let Some(Overlay::PortInUse(p)) = &mut a.state.overlay {
        p.trying = Some(80);
    }
    a.notice(stopped(80, "permission denied"));
    a.settle();
    assert_eq!(
        prompt(&a).error.as_deref(),
        Some("Port 80: permission denied")
    );
}

#[test]
fn the_example_project_is_never_asked() {
    let mut a = App::sized(100, 30);
    a.lens();
    a.state.start_example(None, false);
    a.settle();
    a.notice(in_use(8080, Some(8081)));
    a.settle();
    assert!(!matches!(a.state.overlay, Some(Overlay::PortInUse(_))));
    assert_eq!(a.state.port_blocked, None);
}

/// Against a real engine: the configured port is held by another socket,
/// the dialog opens on a free port, `Enter` starts the proxy there, and
/// the address is written to `[proxy] listen` (the checkbox's default).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_real_taken_port_is_replaced_and_saved() {
    let blocker = match std::net::TcpListener::bind(addr(0)) {
        Ok(l) => l,
        Err(e) => panic!("{e}"),
    };
    let busy = match blocker.local_addr() {
        Ok(a) => a,
        Err(e) => panic!("{e}"),
    };
    let mut rig = RealEngine::start_with(64, |o| o.listen = busy).await;
    let file = rig.dir.path().join(crate::config::CONFIG_FILE);
    let original = format!("# mine\n[proxy]\nlisten = \"{busy}\" # the usual\n");
    if let Err(e) = std::fs::write(&file, &original) {
        panic!("{e}");
    }
    let config = match crate::config::from_sources(
        rig.dir.path(),
        &crate::config::Sources {
            config: Some(original.clone()),
            keymap: Some(String::new()),
            theme: None,
        },
    ) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    };
    let mut app = App::sized(100, 30);
    app.lens();
    app.state.config = Some(Arc::new(config));
    app.attach(&rig);
    for _ in 0..crate::testkit::engine::polls(25) {
        if matches!(app.state.overlay, Some(Overlay::PortInUse(_))) {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    app.settle();
    let free = match prompt(&app).port() {
        Some(p) => p,
        None => panic!("no free port offered: {:?}", prompt(&app)),
    };
    assert!(free > busy.port(), "{free} after {}", busy.port());
    assert_eq!(
        prompt(&app).title(),
        format!("Port {} is in use by other software", busy.port())
    );
    assert!(prompt(&app).save, "saving is ticked by default");
    assert!(
        app.screen()
            .contains("[x] Remember this port for next time"),
        "{}",
        app.screen()
    );
    app.keys("enter");
    for _ in 0..crate::testkit::engine::polls(200) {
        app.pump(&mut rig, Duration::from_millis(200)).await;
        let saved = std::fs::read_to_string(&file).unwrap_or_default();
        if app.state.overlay.is_none() && saved != original {
            break;
        }
    }
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    assert_eq!(
        (app.state.proxy.listener.as_str(), &app.state.proxy.run),
        (
            format!("127.0.0.1:{free}").as_str(),
            &crate::app::ProxyRun::Running
        ),
        "the proxy runs on the chosen port"
    );
    let saved = std::fs::read_to_string(&file).unwrap_or_default();
    assert_eq!(
        saved,
        format!("# mine\n[proxy]\nlisten = \"127.0.0.1:{free}\" # the usual\n"),
        "only the address changed"
    );
    drop(blocker);
    rig.shutdown(Duration::from_secs(3)).await;
}
