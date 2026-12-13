//! SCOPE-MAN in Recast: the single `[ Cast ]` to an out-of-scope target
//! asks `<host> is out of scope` while manual enforcement is on (by key
//! and by mouse; Cancel and Esc send nothing), `Send once` and `Turn
//! enforcement off` pass the accepted target to an engine that refuses
//! without it, enforcement off sends without asking and shows the muted
//! marker, and the group cast still asks `Cast group?` either way.

use super::*;
use crate::action::GroupCmd;
use crate::testkit::App;

/// A scope naming only `10.9.9.9` (loopback is out of it).
fn elsewhere() -> hexe_core::scope::Scope {
    match hexe_core::scope::ScopeRule::host("10.9.9.9") {
        Ok(r) => hexe_core::scope::Scope::new().include(r),
        Err(e) => panic!("{e}"),
    }
}

/// A Recast on one tab to `addr`, whose engine refuses an out-of-scope
/// cast without the accepted target (the scope `elsewhere`), the events
/// on the returned channel; manual enforcement `enforced`.
fn gated(addr: SocketAddr, enforced: bool) -> (Recast, mpsc::UnboundedReceiver<RecastEvent>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client())
        .with_events(tx)
        .with_scope(hexe_core::scope::SharedScope::new(elsewhere()));
    let mut r = Recast {
        engine: Some(engine),
        test_scope: Some(elsewhere()),
        test_enforced: Some(enforced),
        ..Recast::default()
    };
    send_to(&mut r, "/item", addr.port());
    (r, rx)
}

fn lens_app(r: Recast, w: u16, h: u16) -> App {
    let mut state = app_with(r);
    state.manual_enforcement = true;
    let mut app = App::with_state(state, w, h);
    app.lens();
    app
}

fn recast(app: &App) -> &Recast {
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

fn sending(app: &App) -> bool {
    recast(app).set.tabs().iter().any(RecastTab::is_sending)
}

/// Out of scope with enforcement on: the question opens, Enter (Cancel
/// is the default) and Esc send nothing and change no setting.
#[tokio::test]
async fn an_out_of_scope_cast_asks_and_cancel_or_esc_send_nothing() {
    let addr = origin().await;
    let (r, _rx) = gated(addr, true);
    let mut app = lens_app(r, 120, 40);
    app.act(Action::CastRequest);
    let screen = app.screen();
    assert!(screen.contains("127.0.0.1 is out of scope"), "{screen}");
    assert!(!sending(&app), "nothing before an answer");
    app.keys("enter");
    assert!(!app.screen().contains("is out of scope"), "Enter closed it");
    assert!(!sending(&app), "Enter keeps (Cancel default)");
    app.act(Action::CastRequest);
    assert!(app.screen().contains("127.0.0.1 is out of scope"));
    app.keys("esc");
    assert!(!sending(&app), "Esc sends nothing");
    assert!(app.state.manual_enforcement, "the setting is unchanged");
}

/// `screen` with the origin's ephemeral port masked (same width), so the
/// snapshot does not depend on the port the test was given.
fn no_port(screen: &str, addr: SocketAddr) -> String {
    let port = addr.port().to_string();
    let mask = "P".repeat(port.len());
    screen.replace(&format!(":{port}"), &format!(":{mask}"))
}

/// The question over Recast at 80x24 and 120x40 (lens shell).
#[tokio::test]
async fn snapshot_the_cast_question_over_recast() {
    let addr = origin().await;
    for (w, h) in [(80, 24), (120, 40)] {
        let (r, _rx) = gated(addr, true);
        let mut app = lens_app(r, w, h);
        app.act(Action::CastRequest);
        insta::assert_snapshot!(
            format!("recast_scope_question_{w}x{h}"),
            no_port(&app.screen(), addr)
        );
    }
}

/// `[ Send once ]` by key (Tab to it, Enter): the engine gets the accepted
/// target and sends; the next cast asks again.
#[tokio::test]
async fn send_once_by_key_casts_and_the_next_cast_asks_again() {
    let addr = origin().await;
    let (r, mut rx) = gated(addr, true);
    let mut app = lens_app(r, 120, 40);
    app.act(Action::CastRequest);
    app.keys("tab enter");
    assert!(sending(&app), "sent once: {}", app.toast());
    // Let the engine finish so the tab is free again.
    let deadline = tokio::time::Instant::now() + WAIT;
    while sending(&app) {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(ev)) => {
                app.notice(EngineNotice::Recast(Box::new(ev)));
            }
            _ => panic!("the cast did not finish"),
        }
    }
    app.act(Action::CastRequest);
    assert!(app.screen().contains("is out of scope"), "asks again");
}

/// `[ Turn enforcement off ]` by mouse: the setting goes off, the cast is
/// sent, and the muted `scope not enforced` shows on the bar and the
/// status line.
#[tokio::test]
async fn turn_enforcement_off_by_mouse_casts_and_shows_the_marker() {
    let addr = origin().await;
    let (r, _rx) = gated(addr, true);
    let mut app = lens_app(r, 120, 40);
    app.act(Action::CastRequest);
    let (x, y) = app.find_text("[ Turn enforcement off ]");
    app.click(x + 2, y);
    assert!(!app.state.manual_enforcement, "turned off");
    assert!(sending(&app), "sent with the target accepted");
    let screen = app.screen();
    let bar = screen.lines().nth(2).unwrap_or_default();
    assert!(bar.contains(crate::scope_gate::NOT_ENFORCED), "{screen}");
    // The status line says so once the toast has gone.
    app.tick(15_000);
    let screen = app.screen();
    let status = screen.lines().last().unwrap_or_default();
    assert!(status.contains(crate::scope_gate::NOT_ENFORCED), "{screen}");
}

/// Enforcement off: nothing asks, the cast goes out with the target
/// accepted (the engine would refuse it otherwise).
#[tokio::test]
async fn with_enforcement_off_nothing_asks() {
    let addr = origin().await;
    let (r, _rx) = gated(addr, false);
    let mut app = lens_app(r, 120, 40);
    app.state.manual_enforcement = false;
    app.act(Action::CastRequest);
    assert!(!app.screen().contains("is out of scope"));
    assert!(sending(&app), "{}", app.toast());
}

/// In scope (or no scope rule at all): no question.
#[tokio::test]
async fn in_scope_casts_without_a_question() {
    let addr = origin().await;
    let (mut r, _rx) = gated(addr, true);
    r.test_scope = Some(hexe_core::scope::Scope::new());
    r.engine = Some(RecastEngine::new(client()));
    let mut app = lens_app(r, 120, 40);
    app.act(Action::CastRequest);
    assert!(!app.screen().contains("is out of scope"));
    assert!(sending(&app));
}

/// The marker on the bar and the status line, lens and classic, at 80
/// and 120 columns; a click on it opens Settings › Scope.
#[tokio::test]
async fn snapshot_the_not_enforced_marker() {
    let addr = origin().await;
    for (w, h) in [(80, 24), (120, 40)] {
        let (r, _rx) = gated(addr, false);
        let mut app = lens_app(r, w, h);
        app.state.manual_enforcement = false;
        app.state.dirty = true;
        app.settle();
        insta::assert_snapshot!(
            format!("recast_not_enforced_lens_{w}x{h}"),
            no_port(&app.screen(), addr)
        );
        app.classic();
        let screen = app.screen();
        let status = screen.lines().last().unwrap_or_default().to_owned();
        if w >= 120 {
            assert!(status.contains(crate::scope_gate::NOT_ENFORCED), "{screen}");
        }
        insta::assert_snapshot!(
            format!("recast_not_enforced_classic_{w}x{h}"),
            no_port(&screen, addr)
        );
    }
    let (r, _rx) = gated(addr, false);
    let mut app = lens_app(r, 120, 40);
    app.state.manual_enforcement = false;
    app.state.dirty = true;
    app.settle();
    let (x, y) = app.find_text(crate::scope_gate::NOT_ENFORCED);
    app.click(x + 1, y);
    assert_eq!(app.active(), ToolId::Settings, "{}", app.screen());
}

/// Unchanged: the group cast asks `Cast group?` whatever the setting says.
#[tokio::test]
async fn the_group_cast_still_asks_with_enforcement_off() {
    let addr = origin().await;
    let (mut r, _rx) = gated(addr, false);
    send_to(&mut r, "/other", addr.port());
    let ids: Vec<TabId> = r.set.tabs().iter().map(RecastTab::id).collect();
    let g = match r.set.new_group(
        Some("pair"),
        hexe_core::recast::GroupMode::SequenceOneConnection,
    ) {
        Ok(g) => g,
        Err(e) => panic!("{e}"),
    };
    for id in ids {
        assert!(r.set.add_to_group(g, id).is_ok());
    }
    let mut app = lens_app(r, 120, 40);
    app.state.manual_enforcement = false;
    app.act(Action::RecastGroup(GroupCmd::Cast));
    let screen = app.screen();
    assert!(screen.contains("Cast group?"), "{screen}");
    assert!(!screen.contains("is out of scope"), "{screen}");
    app.keys("esc");
    assert!(!sending(&app));
}

/// QA review (TOCTOU): the acceptance names the target asked about. A
/// target changed while the question is open is not covered by it: `Send
/// once` asks again for the new target and sends nothing.
#[tokio::test]
async fn send_once_does_not_cover_a_target_changed_meanwhile() {
    let addr = origin().await;
    let (r, _rx) = gated(addr, true);
    let mut app = lens_app(r, 120, 40);
    app.act(Action::CastRequest);
    assert!(app.screen().contains("127.0.0.1 is out of scope"));
    let moved = hexe_core::net::Target::new(hexe_core::net::Scheme::Http, "localhost", addr.port());
    let r = app
        .state
        .tools
        .get_mut(ToolId::Recast.index())
        .and_then(|t| t.as_any_mut())
        .and_then(|a| a.downcast_mut::<Recast>());
    let Some(r) = r else {
        panic!("no Recast");
    };
    match r.set.active_mut() {
        Some(t) => t.set_target(Some(moved)),
        None => panic!("no tab"),
    }
    app.keys("tab enter");
    assert!(!sending(&app), "nothing sent to the new target");
    assert!(
        app.screen().contains("localhost is out of scope"),
        "asks again for the new one: {}",
        app.screen()
    );
}
/// UX review: the cast key pressed again while the question is open does
/// nothing (Cancel is the default; a repeated cast never sends once), the
/// question stays; `Y` then sends once.
#[tokio::test]
async fn the_cast_key_never_answers_the_question() {
    let addr = origin().await;
    let (r, _rx) = gated(addr, true);
    let mut app = lens_app(r, 120, 40);
    app.act(Action::CastRequest);
    app.act(Action::CastRequest);
    app.keys("ctrl+space");
    assert!(!sending(&app), "the cast key sent once");
    let screen = app.screen();
    assert!(screen.contains("127.0.0.1 is out of scope"), "{screen}");
    assert!(
        screen.contains("Y sends once · Esc sends nothing"),
        "{screen}"
    );
    app.keys("y");
    assert!(sending(&app), "Y sends once: {}", app.toast());
}

/// Orchestrator decision 2026-12-07: enforcement on, a cast to a host an
/// exclude rule names is refused without a question, the toast naming the
/// rule, by key and by mouse; enforcement off it is not checked.
#[tokio::test]
async fn an_excluded_cast_is_refused_while_enforced() {
    let addr = origin().await;
    let rule = match hexe_core::scope::ScopeRule::host("127.0.0.1") {
        Ok(r) => r,
        Err(e) => panic!("{e}"),
    };
    let excluded = elsewhere().exclude(rule);
    let make = |enforced| {
        let (tx, _rx) = mpsc::unbounded_channel();
        let engine = RecastEngine::new(client())
            .with_events(tx)
            .with_scope(hexe_core::scope::SharedScope::new(excluded.clone()));
        let mut r = Recast {
            engine: Some(engine),
            test_scope: Some(excluded.clone()),
            test_enforced: Some(enforced),
            ..Recast::default()
        };
        send_to(&mut r, "/item", addr.port());
        r
    };
    let mut app = lens_app(make(true), 120, 40);
    app.act(Action::CastRequest);
    assert!(!app.screen().contains("is out of scope"), "no question");
    assert!(!sending(&app));
    let toast = app.toast();
    assert!(toast == "Not sent · excluded by 127.0.0.1", "{toast}");
    // By mouse: the bar's [ Cast ].
    let (x, y) = app.find_text("[ Cast ]");
    app.click(x + 2, y);
    assert!(!app.screen().contains("is out of scope"));
    assert!(!sending(&app));

    let mut app = lens_app(make(false), 120, 40);
    app.state.manual_enforcement = false;
    app.act(Action::CastRequest);
    assert!(sending(&app), "off: not checked: {}", app.toast());
}

/// No config folder: `[ Turn enforcement off ]` says it holds for this
/// session only (the broken-write toast), and still sends.
#[tokio::test]
async fn turning_off_without_a_config_folder_is_this_session_only() {
    let addr = origin().await;
    let (r, _rx) = gated(addr, true);
    let mut app = lens_app(r, 120, 40);
    app.state.config = None;
    app.act(Action::CastRequest);
    app.keys("t");
    assert!(!app.state.manual_enforcement);
    assert!(sending(&app));
    assert_eq!(app.toast(), crate::scope_gate::SESSION_ONLY);
}
