//! SCOPE-MAN: the shared question, its copy and buttons at two sizes, the
//! scope reading for quick scans, and the setting's round trip through the
//! J5 writer.

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::scope::{Scope, ScopeRule};
use ratatui::style::Modifier;

use super::*;
use crate::dialog::{Button, Outcome};
use crate::testkit::App;
use crate::tools::AppRequest;

fn rule(host: &str) -> ScopeRule {
    match ScopeRule::host(host) {
        Ok(r) => r,
        Err(e) => panic!("{e}"),
    }
}

fn cast_dialog() -> Dialog {
    ask(Purpose::Tool(ToolId::Recast), "shop.example", Send::Cast)
}

/// The title names the host; `[ Send once ]` · `[ Turn enforcement off ]`
/// · `[ Cancel ]`, Cancel selected (Enter keeps), Esc cancels.
#[test]
fn the_question_has_three_buttons_and_cancel_is_the_default() {
    let d = cast_dialog();
    assert_eq!(d.title, "shop.example is out of scope");
    let labels: Vec<&str> = d.buttons().into_iter().map(|(_, l)| l).collect();
    assert_eq!(labels, ["Send once", "Turn enforcement off", "Cancel"]);
    assert_eq!(d.selected, Button::Cancel);
    assert!(d.message.len() <= 4);
    let mut enter = d.clone();
    assert_eq!(
        enter.handle_at(&Action::Confirm, std::time::Instant::now()),
        Outcome::Cancelled
    );
    let mut esc = d.clone();
    assert_eq!(
        esc.handle_at(&Action::Cancel, std::time::Instant::now()),
        Outcome::Cancelled
    );
    // Every button by keyboard: Tab walks Cancel → Send once → Turn off.
    let mut tab = d.clone();
    let now = std::time::Instant::now();
    let _ = tab.handle_at(&Action::FocusNext, now);
    assert_eq!(tab.selected, Button::Confirm);
    assert!(matches!(
        tab.handle_at(&Action::Confirm, now),
        Outcome::Confirmed(Purpose::Tool(ToolId::Recast))
    ));
    let mut off = d.clone();
    let _ = off.handle_at(&Action::FocusNext, now);
    let _ = off.handle_at(&Action::FocusNext, now);
    assert_eq!(off.selected, Button::Extra(TURN_OFF_BUTTON));
    assert_eq!(
        off.handle_at(&Action::Confirm, now),
        Outcome::Extra(TURN_OFF_BUTTON)
    );
    // And its letter.
    let mut t = d;
    assert_eq!(
        t.handle_at(&crate::dialog::extra_key(TURN_OFF_KEY), now),
        Outcome::Extra(TURN_OFF_BUTTON)
    );
}

/// A scan's question has no trigger chord (only `Y`, the button or a
/// click send once) and routes to `ScopeScan` when the app asks.
#[test]
fn the_scan_question_routes_to_the_app() {
    let d = ask(Purpose::ScopeScan, "10.0.0.1", Send::Scan);
    assert_eq!(d.purpose, Purpose::ScopeScan);
    assert!(d.trigger.is_none());
    assert!(d.message.iter().any(|l| l.contains("this one host")));
    assert_eq!(d.keys, "Y sends once · Esc sends nothing");
}

/// A hostile host is escaped and cut in the title.
#[test]
fn the_host_is_escaped_and_bounded() {
    assert_eq!(shown_host("a\u{1b}[2Jb"), "a\\u{1b}[2Jb");
    let long = "a".repeat(300);
    let shown = shown_host(&long);
    assert_eq!(shown.chars().count(), usize::from(HOST_CELLS));
    assert!(shown.contains('…'));
}

/// The scan reading is the runner's (strict): out of scope asks, an
/// excluded host is refused, in scope runs.
#[test]
fn the_scan_scope_reading() {
    let scope = Scope::new()
        .include(rule("in.example"))
        .exclude(rule("bad.example"));
    let req = HttpMessage::request(b"GET /x HTTP/1.1\r\nHost: h\r\n\r\n".to_vec());
    let t = |h: &str| Target::new(Scheme::Https, h, 443);
    assert_eq!(
        scan_scope(&scope, &t("in.example"), Some(&req)),
        ScanScope::In
    );
    assert_eq!(
        scan_scope(&scope, &t("out.example"), Some(&req)),
        ScanScope::Out
    );
    assert_eq!(
        scan_scope(&scope, &t("bad.example"), None),
        ScanScope::Excluded
    );
    // No rule at all: a scan is out of scope (the runner's strict reading).
    assert_eq!(
        scan_scope(&Scope::new(), &t("in.example"), Some(&req)),
        ScanScope::Out
    );
}

fn shown(d: Dialog, w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.request(AppRequest::Confirm(Box::new(d)));
    app
}

/// The Recast question at 80x24 and 120x40.
#[test]
fn snapshot_the_cast_question() {
    for (w, h) in [(80, 24), (120, 40)] {
        let app = shown(cast_dialog(), w, h);
        let screen = app.screen();
        assert!(screen.contains("shop.example is out of scope"), "{screen}");
        assert!(screen.contains("[ Send once ]"), "{screen}");
        assert!(screen.contains("[ Turn enforcement off ]"), "{screen}");
        assert!(screen.contains("[ Cancel ]"), "{screen}");
        insta::assert_snapshot!(format!("scope_gate_cast_{w}x{h}"), screen);
    }
}

/// The quick scan's question at 80x24 and 120x40.
#[test]
fn snapshot_the_scan_question() {
    for (w, h) in [(80, 24), (120, 40)] {
        let d = ask(Purpose::ScopeScan, "127.0.0.1", Send::Scan);
        let app = shown(d, w, h);
        insta::assert_snapshot!(format!("scope_gate_scan_{w}x{h}"), app.screen());
    }
}

/// The selected button shows focus by more than colour: bold, also with
/// no colour at all (reverse + bold there).
#[test]
fn the_focused_button_is_bold_not_only_coloured() {
    let mut app = shown(cast_dialog(), 80, 24);
    let (x, y) = app.find_text("[ Cancel ]");
    let cell = &app.buffer()[(x, y)];
    assert!(cell.modifier.contains(Modifier::BOLD), "{cell:?}");
    let (sx, sy) = app.find_text("[ Send once ]");
    assert!(!app.buffer()[(sx, sy)].modifier.contains(Modifier::BOLD));
    insta::assert_snapshot!(
        "scope_gate_cast_80x24_none",
        app.styled_at(crate::theme::Depth::None)
    );
}

/// Playtest G1: a button's shortcut letter reads on the selected button
/// (it was `accent` on the `accent` fill: invisible) and on an unselected
/// one, in both variants and at every colour depth. Selected, it keeps
/// the button's own colours; it is always bold and underlined, which is
/// all that marks it with no colour.
#[test]
fn a_buttons_shortcut_letter_reads_selected_and_unselected() {
    use crate::theme::{Depth, Theme, Variant};
    use ratatui::style::Color;
    let mark = Modifier::BOLD | Modifier::UNDERLINED;
    for variant in [Variant::Dark, Variant::Light] {
        for depth in [Depth::TrueColor, Depth::C256, Depth::C16, Depth::None] {
            let what = format!("{variant:?} {depth:?}");
            let mut app = shown(cast_dialog(), 80, 24);
            app.state.theme = Theme::builtin(variant, depth);
            // Unselected (Cancel is the default button).
            app.act(Action::FocusNext).act(Action::FocusPrev);
            let (x, y) = app.find_text("[ Turn enforcement off ]");
            let letter = app.buffer()[(x + 2, y)].clone();
            assert_eq!(letter.symbol(), "T", "{what}");
            assert!(letter.modifier.contains(mark), "{what}: {letter:?}");
            // The terminal's own default colours (`Reset`) always differ.
            assert!(
                letter.fg != letter.bg || letter.fg == Color::Reset,
                "{what}: unselected {letter:?}"
            );
            // Selected: Tab, Tab.
            app.act(Action::FocusNext).act(Action::FocusNext);
            let letter = app.buffer()[(x + 2, y)].clone();
            let label = app.buffer()[(x + 3, y)].clone();
            assert!(letter.modifier.contains(mark), "{what}: {letter:?}");
            assert_eq!(
                (letter.fg, letter.bg),
                (label.fg, label.bg),
                "{what}: the letter keeps the selected button's colours"
            );
            assert!(
                letter.fg != letter.bg || letter.fg == Color::Reset,
                "{what}: selected {letter:?}"
            );
            if depth == Depth::TrueColor {
                // The fill is the accent; the letter is not drawn in it.
                assert_eq!(letter.bg, app.state.theme.accent, "{what}");
                assert_ne!(letter.fg, app.state.theme.accent, "{what}");
            }
            if depth == Depth::None {
                assert_eq!((letter.fg, letter.bg), (Color::Reset, Color::Reset));
                assert!(letter.modifier.contains(Modifier::REVERSED), "{what}");
            }
        }
    }
}

/// The setting round-trips through the J5 writer: written `false` by key
/// path, read back by the loader, and the default is `true`.
#[test]
fn the_setting_round_trips_through_the_writer() {
    use crate::config::edit::{self, EditValue, KeyEdit, SettingsEdit};
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    };
    let defaults = match crate::config::from_sources(dir.path(), &crate::config::Sources::default())
    {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    };
    assert!(defaults.settings.scope.manual_enforcement, "default on");
    let key = KeyEdit::set(&["scope"], "manual_enforcement", EditValue::Bool(false));
    let mut e = SettingsEdit::new(key, None);
    e.force = true;
    if let Err(err) = edit::write(dir.path(), &e) {
        panic!("{err:?}");
    }
    let text = match std::fs::read_to_string(dir.path().join(crate::config::CONFIG_FILE)) {
        Ok(t) => t,
        Err(err) => panic!("{err}"),
    };
    assert!(text.contains("[scope]"), "{text}");
    assert!(text.contains("manual_enforcement = false"), "{text}");
    let sources = crate::config::Sources {
        config: Some(text),
        ..crate::config::Sources::default()
    };
    let loaded = match crate::config::from_sources(dir.path(), &sources) {
        Ok(c) => c,
        Err(err) => panic!("{err}"),
    };
    assert!(!loaded.settings.scope.manual_enforcement);
    // Settings lists it under Scope with the decided label.
    let s = crate::config::schema::SETTINGS
        .iter()
        .find(|s| s.key == "manual_enforcement");
    let Some(s) = s else {
        panic!("not in the schema");
    };
    assert_eq!(s.section, crate::config::schema::SectionId::Scope);
    assert_eq!(s.label, "Manual request scope enforcement");
}

/// A quick scan of `?q=` on loopback `port` (the insertion dropdown's).
fn scan(port: u16) -> crate::engine::ScanRequest {
    let msg = HttpMessage::request(b"GET /x?q=abc HTTP/1.1\r\nHost: t.test\r\n\r\n".to_vec());
    let span = hexe_core::http::Span::new(9, 12);
    let point = match hexe_core::insertion::InsertionPoint::from_selection(&msg, span) {
        Ok(p) => p,
        Err(e) => panic!("{e}"),
    };
    let checks = match hexe_core::scanner::CheckRegistry::builtin() {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    };
    let Some(check) = checks.get("reflected-input").cloned() else {
        panic!("check");
    };
    let target = Target::new(Scheme::Http, "127.0.0.1", port);
    crate::engine::ScanRequest::new(target, msg, point, check)
}

/// Waits until the engine has `n` scan tasks (it books them off the UI
/// thread).
async fn booked(app: &mut App, rig: &mut crate::testkit::engine::RealEngine, n: usize) {
    for _ in 0..crate::testkit::engine::polls(25) {
        if rig.engine.handle().scan_tasks().len() >= n {
            return;
        }
        app.pump(rig, std::time::Duration::from_millis(25)).await;
    }
}

/// The insertion dropdown's quick scan (the app's gate), by key and by
/// mouse: out of scope it asks; Esc sends nothing; `[ Send once ]` runs it
/// with the project scope unchanged; `T` turns enforcement off and runs
/// it; off, nothing asks; an excluded host is refused without a question.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_quick_scan_gate_by_key_and_mouse() {
    use std::time::Duration;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let elsewhere = Scope::new().include(rule("in-scope.test"));
    let handle = rig.engine.handle();
    handle.scope().set(elsewhere.clone());
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    let tasks = |h: &crate::engine::EngineHandle| h.scan_tasks().len();

    app.state.gate_scan(&handle, scan(9));
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("127.0.0.1:9 is out of scope"), "{screen}");
    app.keys("esc");
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(tasks(&handle), 0, "Esc sends nothing");
    assert!(app.state.manual_enforcement);

    app.state.gate_scan(&handle, scan(9));
    app.settle();
    let (x, y) = app.find_text("[ Send once ]");
    app.click(x + 2, y);
    booked(&mut app, &mut rig, 1).await;
    app.pump(&mut rig, Duration::from_millis(300)).await;
    assert_eq!(tasks(&handle), 1, "sent once");
    assert_eq!(*handle.scope().get(), elsewhere, "the scope is unchanged");
    assert!(app.state.manual_enforcement, "still on");

    app.state.gate_scan(&handle, scan(9));
    app.settle();
    app.keys("t");
    booked(&mut app, &mut rig, 2).await;
    app.pump(&mut rig, Duration::from_millis(300)).await;
    assert_eq!(tasks(&handle), 2);
    assert!(!app.state.manual_enforcement, "turned off");
    assert!(!handle.manual_enforcement(), "the engine's copy too");

    app.state.gate_scan(&handle, scan(9));
    app.settle();
    assert!(!app.screen().contains("is out of scope"));
    booked(&mut app, &mut rig, 3).await;
    app.pump(&mut rig, Duration::from_millis(300)).await;
    assert_eq!(tasks(&handle), 3, "off: no question");

    // Excluded: refused, nothing asks, whatever the setting.
    let excluded = elsewhere.clone().exclude(rule("127.0.0.1"));
    handle.scope().set(excluded);
    app.state.sync_manual_enforcement(true);
    app.state.gate_scan(&handle, scan(9));
    app.settle();
    assert!(!app.screen().contains("is out of scope"));
    assert!(app.toast().contains("excluded"), "{}", app.toast());
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(tasks(&handle), 3);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Two quick scans to one target fired while the question is open (an
/// armed recipe's reads landing in a row) wait for the same answer and
/// both run on `Y`; a scan to another target meanwhile is refused, never
/// silently dropped or swapped in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scans_in_a_row_share_one_question() {
    use std::time::Duration;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .scope()
        .set(Scope::new().include(rule("in-scope.test")));
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.state.gate_scan(&handle, scan(9));
    app.state.gate_scan(&handle, scan(9));
    app.state.gate_scan(&handle, scan(10));
    app.settle();
    assert!(
        app.toast().contains("answer the open scope question"),
        "{}",
        app.toast()
    );
    assert!(app.screen().contains("127.0.0.1:9 is out of scope"));
    app.keys("y");
    booked(&mut app, &mut rig, 2).await;
    app.pump(&mut rig, Duration::from_millis(300)).await;
    assert_eq!(handle.scan_tasks().len(), 2, "both waiting scans ran");
    assert!(app.state.scope_scan.is_none());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA review: an armed recipe's scan fires when its read lands, maybe over
/// another overlay (the palette here). The question never replaces it: it
/// waits, opens when the overlay closes, and nothing is sent before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scan_fired_over_an_overlay_waits_for_it() {
    use std::time::Duration;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .scope()
        .set(Scope::new().include(rule("in-scope.test")));
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.keys("ctrl+shift+p");
    let palette = |app: &App| matches!(app.state.overlay, Some(crate::app::Overlay::Palette(_)));
    assert!(palette(&app), "{}", app.screen());
    app.state.gate_scan(&handle, scan(9));
    app.settle();
    assert!(palette(&app), "the palette stays");
    assert!(!app.screen().contains("is out of scope"));
    app.keys("esc");
    assert!(
        app.screen().contains("127.0.0.1:9 is out of scope"),
        "{}",
        app.screen()
    );
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(handle.scan_tasks().len(), 0, "nothing before the answer");
    app.keys("y");
    booked(&mut app, &mut rig, 1).await;
    app.pump(&mut rig, Duration::from_millis(300)).await;
    assert_eq!(handle.scan_tasks().len(), 1);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA review: a question whose dialog went away without an answer (another
/// dialog replaced it) never locks the gate: the scans that waited on it
/// are dropped unsent, and the next out-of-scope scan asks again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_question_does_not_lock_the_gate() {
    use std::time::Duration;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .scope()
        .set(Scope::new().include(rule("in-scope.test")));
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.state.gate_scan(&handle, scan(9));
    app.settle();
    assert!(app.screen().contains("is out of scope"));
    // Gone without an answer.
    app.state.overlay = None;
    app.state.gate_scan(&handle, scan(10));
    app.settle();
    assert!(
        !app.toast().contains("answer the open scope question"),
        "{}",
        app.toast()
    );
    assert!(
        app.screen().contains("127.0.0.1:10 is out of scope"),
        "{}",
        app.screen()
    );
    app.keys("y");
    booked(&mut app, &mut rig, 1).await;
    app.pump(&mut rig, Duration::from_millis(300)).await;
    assert_eq!(
        handle.scan_tasks().len(),
        1,
        "only the scan asked about ran"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}
/// UX review: the body says `[ Turn enforcement off ]` sends too, and its
/// `T` is drawn as a key letter (bold and underlined, in every colour
/// depth), so the key shows on screen.
#[test]
fn the_turn_off_letter_shows_and_the_copy_says_it_sends() {
    let d = cast_dialog();
    assert!(d
        .message
        .iter()
        .any(|l| l == "Turn enforcement off sends this too and stops asking (Settings › Scope)."));
    for depth in [
        crate::theme::Depth::TrueColor,
        crate::theme::Depth::C16,
        crate::theme::Depth::None,
    ] {
        let mut app = shown(cast_dialog(), 80, 24);
        app.state.theme = crate::testkit::style::trace_theme_at(depth);
        let (x, y) = app.find_text("[ Turn enforcement off ]");
        let t = &app.buffer()[(x + 2, y)];
        assert_eq!(t.symbol(), "T");
        assert!(
            t.modifier.contains(Modifier::BOLD | Modifier::UNDERLINED),
            "{depth:?}: {t:?}"
        );
        let u = &app.buffer()[(x + 3, y)];
        assert!(!u.modifier.contains(Modifier::UNDERLINED), "only the T");
    }
}

/// CRASHSCREEN-1: the host's owner is its last labels, so a long host must
/// not lose them: the question would name only `accounts.trusted.example.…`
/// for a send that goes to `evil.test`.
#[test]
fn a_long_host_keeps_its_owner_in_the_question() {
    let host = "accounts.trusted.example.session-7f3a9c2e41b8d605.login.evil.test";
    let screen = shown(
        ask(Purpose::Tool(ToolId::Recast), host, Send::Cast),
        120,
        40,
    )
    .screen();
    assert!(screen.contains("evil.test"), "{screen}");
}

/// CRASHSCREEN-1: a host cut in the title is whole under it, port
/// included, and the toast keeps the end within the cells a toast has.
#[test]
fn a_long_host_is_whole_in_the_body_and_ends_the_toast() {
    let host = "accounts.trusted.example.session-7f3a9c2e41b8d605.login.evil.test:8443";
    let d = ask(Purpose::ScopeScan, host, Send::Scan);
    assert_eq!(d.message[0], format!("Target: {host}"));
    assert!(d.title.contains("login.evil.test:8443"), "{}", d.title);
    let toast = excluded_toast(host);
    let shown: String = toast.chars().take(44).collect();
    assert!(shown.contains("evil.test:8443"), "{toast}");
}
