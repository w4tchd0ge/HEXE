//! App-level tests of the selection verbs (P0.1): the same verb from the
//! action fallback, the editor menu and the Space menu, and Quick Cast end
//! to end against a loopback origin.

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use crate::action::Action;
use crate::app::Overlay;
use crate::testkit::driver::App;
use crate::tools::{AppRequest, ToolId};

/// Recast's request pane.
const REQUEST: usize = 0;

/// An app showing Recast with `GET /?q=hello` for `port` loaded (not sent).
fn recast_app(port: u16) -> App {
    let mut app = App::sized(120, 40);
    load(&mut app, port);
    app
}

fn load(app: &mut App, port: u16) {
    let raw = format!("GET /?q=hello HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(raw.into_bytes()),
        target: Target::new(Scheme::Http, "127.0.0.1", port),
    });
    app.act(Action::SelectTab(ToolId::Recast.tab()));
}

/// Selects `hello` (the `q` value) in the request editor by mouse.
fn select_value(app: &mut App) {
    select_value_named(app, "hello");
}

/// Selects the five-letter `value` in the request editor by mouse.
fn select_value_named(app: &mut App, value: &str) {
    let (x, y) = app.find_text_in(value, REQUEST);
    app.drag((x, y), (x + 5, y));
}

fn menu(app: &App) -> &crate::menu::Menu {
    match &app.state.overlay {
        Some(Overlay::Menu(m)) => m,
        _ => panic!("no menu:\n{}", app.screen()),
    }
}

/// No selection is the caret (QC1): the menu opens for an `insert` Cast
/// there, and lists no checks (a check needs bytes).
#[test]
fn quick_cast_without_a_selection_opens_the_menu_at_the_caret() {
    let mut app = recast_app(80);
    let (x, y) = app.find_text_in("hello", REQUEST);
    app.click(x, y);
    app.act(Action::QuickCast);
    let m = menu(&app);
    assert_eq!(
        m.title.as_deref(),
        Some("Quick Cast · inserts at the caret → 127.0.0.1")
    );
    assert!(!m
        .actions()
        .iter()
        .any(|a| matches!(a, Action::QuickCastScan { .. })));
}

/// Before the engine is up the built-in Casts are listed (a row then says
/// the engine is starting); no checks are loaded yet.
#[test]
fn quick_cast_without_an_engine_lists_the_built_in_casts() {
    let mut app = recast_app(80);
    select_value(&mut app);
    app.act(Action::QuickCast);
    let rows = menu(&app).actions();
    assert!(rows
        .iter()
        .any(|a| matches!(a, Action::QuickCastRun { .. })));
    assert!(!rows
        .iter()
        .any(|a| matches!(a, Action::QuickCastScan { .. })));
}

#[test]
fn the_request_editor_menu_lists_every_verb() {
    let mut app = recast_app(80);
    select_value(&mut app);
    app.act(Action::ContextMenu);
    let m = menu(&app);
    for v in crate::verbs::Verb::ALL {
        let item = m.item(&v.action());
        assert!(
            item.is_some_and(|i| i.disabled.is_none()),
            "{v:?}:\n{}",
            app.screen()
        );
    }
    assert!(app.screen().contains("Quick Cast…"), "{}", app.screen());
}

#[test]
fn send_to_transmuter_still_takes_the_selection_through_the_verb() {
    let mut app = recast_app(80);
    select_value(&mut app);
    app.act(Action::SendToTransmuter);
    assert!(
        app.toast().starts_with("Sent 5 B to Transmuter"),
        "{}",
        app.toast()
    );
}

#[test]
fn the_space_menu_offers_quick_cast_for_a_selection() {
    use crate::shell::quick_menu::QuickKind;
    let mut app = recast_app(80);
    select_value(&mut app);
    let rows = app.state.quick_rows(QuickKind::Space).rows;
    let row = rows
        .iter()
        .find(|r| r.action == Action::QuickCast)
        .expect("a quick cast row");
    assert_eq!(row.disabled, None);
    assert!(row.key.is_some(), "the row has its letter");
}

/// End to end: a selected value, Quick Cast, a `Checks for param.value`
/// row, and the ordinary scope-checked scan runs against the loopback
/// origin; the next Quick Cast leads its checks with the one that ran.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn quick_cast_scans_the_selected_value() {
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf).await;
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let rule = hexe_core::scope::ScopeRule::host("127.0.0.1").expect("rule");
    rig.engine
        .handle()
        .scope()
        .set(hexe_core::scope::Scope::new().include(rule));
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    // The checks load on a background task at engine start.
    for _ in 0..crate::testkit::engine::polls(50) {
        if !rig.engine.handle().scanner_registry().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    load(&mut app, port);
    app.pump(&mut rig, Duration::from_millis(200)).await;
    select_value(&mut app);
    app.act(Action::QuickCast);
    let m = menu(&app);
    // The checks fold under one `Checks for param.value · N ▸` row (QC2
    // review U4).
    let sub = m
        .entries()
        .iter()
        .position(|e| {
            matches!(e, crate::menu::Entry::Submenu(s)
                if s.label.starts_with("Checks for param.value · "))
        })
        .unwrap_or_else(|| panic!("{}", app.screen()));
    let checks: Vec<String> = m
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            Action::QuickCastScan { check } => Some(check),
            _ => None,
        })
        .collect();
    assert!(checks.len() >= 2, "{checks:?}");
    // The second check, so the reorder below shows.
    let ran = checks[1].clone();
    let row = match m.entries().get(sub) {
        Some(crate::menu::Entry::Submenu(s)) => s
            .entries
            .iter()
            .position(|e| {
                matches!(e, crate::menu::Entry::Item(i)
                    if i.action == Action::QuickCastScan { check: ran.clone() })
            })
            .expect("the row"),
        _ => unreachable!(),
    };
    app.act(Action::ActivateMenuRow { level: 0, row: sub });
    app.act(Action::ActivateMenuRow { level: 1, row });
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    assert!(app.toast().starts_with("Scanning…"), "{}", app.toast());
    for _ in 0..crate::testkit::engine::polls(50) {
        if !rig.engine.handle().scan_tasks().is_empty() {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(50)).await;
    }
    let tasks = rig.engine.handle().scan_tasks();
    assert_eq!(tasks.len(), 1);
    // The check that ran leads the next menu's checks (the selection
    // survives the scan, as before the merge: no re-select).
    app.act(Action::QuickCast);
    let first = menu(&app).actions().into_iter().find_map(|a| match a {
        Action::QuickCastScan { check } => Some(check),
        _ => None,
    });
    assert_eq!(first, Some(ran));
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---- pipe to shell (P0.4) ---------------------------------------------------

fn pipe_prompt(app: &App) -> &crate::shell::quick_menu::GoToPrompt {
    match &app.state.overlay {
        Some(Overlay::GoToId(p)) if p.kind == crate::shell::quick_menu::PromptKind::Pipe => p,
        _ => panic!("no pipe prompt:\n{}", app.screen()),
    }
}

fn dialog(app: &App) -> &crate::dialog::Dialog {
    match &app.state.overlay {
        Some(Overlay::Dialog(d)) => d,
        _ => panic!("no dialog:\n{}", app.screen()),
    }
}

/// Pumps the engine until the pipe result dialog is up.
#[cfg(unix)]
async fn wait_for_result(app: &mut App, rig: &mut crate::testkit::engine::RealEngine) {
    for _ in 0..crate::testkit::engine::polls(50) {
        if matches!(app.state.overlay, Some(Overlay::Dialog(_))) {
            return;
        }
        app.pump(rig, std::time::Duration::from_millis(50)).await;
    }
    panic!("no result dialog:\n{}", app.screen());
}

#[test]
fn pipe_without_an_engine_says_it_is_starting() {
    let mut app = recast_app(80);
    select_value(&mut app);
    app.act(Action::PipeToShell);
    assert_eq!(app.toast(), "The engine is still starting");
    assert!(app.state.overlay.is_none());
}

/// End to end: the selected value through `tr`, the result dialog, and
/// `[ Replace selection ]` puts the output where the selection was.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pipe_runs_a_command_on_the_selection_and_can_replace_it() {
    use std::time::Duration;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    load(&mut app, 80);
    app.pump(&mut rig, Duration::from_millis(100)).await;
    select_value(&mut app);
    app.act(Action::PipeToShell);
    assert!(!pipe_prompt(&app).busy);
    assert!(app.screen().contains("Pipe to shell"), "{}", app.screen());
    // An empty command stays, with the reason.
    app.keys("enter");
    assert_eq!(pipe_prompt(&app).error.as_deref(), Some("type a command"));
    app.type_text("tr a-z A-Z");
    app.keys("enter");
    assert!(pipe_prompt(&app).busy);
    wait_for_result(&mut app, &mut rig).await;
    let d = dialog(&app);
    assert!(d.title.starts_with("Pipe · exit 0"), "{}", d.title);
    assert_eq!(d.message.first().map(String::as_str), Some("$ tr a-z A-Z"));
    assert!(d.message.iter().any(|l| l == "HELLO"), "{:?}", d.message);
    assert!(app.screen().contains("[ Replace ]"), "{}", app.screen());
    app.keys("r");
    assert!(app.state.overlay.is_none());
    assert!(app.screen().contains("/?q=HELLO"), "{}", app.screen());
    assert!(app.state.pipe.is_none());
    // The command is offered again next time.
    select_value_named(&mut app, "HELLO");
    app.act(Action::PipeToShell);
    assert_eq!(pipe_prompt(&app).input.text(), "tr a-z A-Z");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// `Enter` on the result sends the whole output to Transmuter; stderr and a
/// failing exit code are shown.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pipe_shows_stderr_and_the_exit_code_and_sends_output_on() {
    use std::time::Duration;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    load(&mut app, 80);
    app.pump(&mut rig, Duration::from_millis(100)).await;
    select_value(&mut app);
    app.act(Action::PipeToShell);
    app.type_text("cat; echo oops >&2; exit 3");
    app.keys("enter");
    wait_for_result(&mut app, &mut rig).await;
    let d = dialog(&app);
    assert!(d.title.starts_with("Pipe · exit 3"), "{}", d.title);
    assert!(d.message.iter().any(|l| l == "oops"), "{:?}", d.message);
    assert!(d.message.iter().any(|l| l.starts_with("stderr · ")));
    app.keys("enter");
    assert!(
        app.toast().starts_with("Sent 5 B to Transmuter"),
        "{}",
        app.toast()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// `Esc` while the command runs cancels it; its late answer opens nothing.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn esc_cancels_a_running_pipe() {
    use std::time::Duration;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    load(&mut app, 80);
    app.pump(&mut rig, Duration::from_millis(100)).await;
    select_value(&mut app);
    app.act(Action::PipeToShell);
    app.type_text("sleep 30");
    app.keys("enter");
    assert!(pipe_prompt(&app).busy);
    // Typing is off while it runs.
    app.type_text("x");
    assert_eq!(pipe_prompt(&app).input.text(), "sleep 30");
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    assert!(app.state.pipe.is_none());
    app.pump(&mut rig, Duration::from_millis(800)).await;
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2430: a dialog that takes the running prompt's place (one a notice
/// opens) is not replaced by the pipe's late result.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_late_pipe_result_does_not_replace_another_dialog() {
    use std::time::Duration;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    load(&mut app, 80);
    app.pump(&mut rig, Duration::from_millis(100)).await;
    select_value(&mut app);
    app.act(Action::PipeToShell);
    app.type_text("sleep 0.3; echo hi");
    app.keys("enter");
    assert!(pipe_prompt(&app).busy);
    app.state.overlay = Some(Overlay::Dialog(crate::dialog::Dialog::confirm(
        ToolId::Recast,
        "Another question",
        Vec::new(),
        "Esc closes".to_owned(),
        "OK",
        false,
    )));
    for _ in 0..crate::testkit::engine::polls(50) {
        if app.state.pipe.is_none() {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(50)).await;
    }
    assert!(app.state.pipe.is_none(), "the answer arrived");
    assert_eq!(dialog(&app).title, "Another question");
    assert!(
        app.toast().starts_with("Pipe ended while"),
        "{}",
        app.toast()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2430: `[ Replace selection ]` edits only the selection the bytes were
/// taken from; once the selection changed it replaces nothing.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replace_selection_refuses_a_changed_selection() {
    use std::time::Duration;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    load(&mut app, 80);
    app.pump(&mut rig, Duration::from_millis(100)).await;
    select_value(&mut app);
    app.act(Action::PipeToShell);
    app.type_text("tr a-z A-Z");
    app.keys("enter");
    wait_for_result(&mut app, &mut rig).await;
    // The result dialog is set aside and the selection moves (a click
    // in the editor drops it).
    app.state.overlay = None;
    app.state.dirty = true;
    app.settle();
    let (x, y) = app.find_text_in("hello", REQUEST);
    app.click(x, y);
    app.state
        .pipe_answer(crate::app::verbs_app::PipeAnswer::Extra(1));
    assert_eq!(
        app.toast(),
        "Pipe · the selection changed, nothing replaced"
    );
    assert!(app.screen().contains("/?q=hello"), "{}", app.screen());
    assert!(!app.screen().contains("HELLO"), "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---- variables (P0.2) -------------------------------------------------------

/// A loopback origin that keeps the first line of every request it gets.
#[cfg(unix)]
async fn recording_origin() -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let keep = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let keep = keep.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let text = String::from_utf8_lossy(&buf[..n]).into_owned();
                if let Some(line) = text.lines().next() {
                    keep.lock().expect("lock").push(line.to_owned());
                }
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (port, seen)
}

/// End to end (P0.2 "done when"): the selected value becomes a project
/// variable by name, the Variables view lists it, and a request using
/// `{{name}}` resolves when it is cast from Recast.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_variable_set_from_a_selection_resolves_on_cast() {
    use std::time::Duration;
    let (port, seen) = recording_origin().await;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let mut app = App::sized(160, 45);
    app.attach(&rig);
    load(&mut app, port);
    app.pump(&mut rig, Duration::from_millis(100)).await;

    // Select `hello`, name it.
    select_value(&mut app);
    app.act(Action::SetVarFromSelection);
    assert!(app.screen().contains("Set variable"), "{}", app.screen());
    // A name that is not one stays, with the reason.
    app.type_text("a b");
    app.keys("enter");
    assert!(matches!(&app.state.overlay, Some(Overlay::GoToId(p)) if p.error.is_some()));
    app.keys("backspace backspace backspace");
    app.type_text("greeting");
    app.keys("enter");
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    assert_eq!(app.toast(), "Set {{greeting}} · project");
    assert!(rig
        .engine
        .handle()
        .var_persists(crate::engine::vars::VarHome::Project));
    let vars = rig.engine.handle().vars();
    assert_eq!(
        vars.project.vars.get("greeting").map(String::as_str),
        Some("hello")
    );

    // The Variables view lists it with its scope.
    app.act(Action::VarsShow);
    let d = dialog(&app);
    assert!(
        d.title.starts_with("Variables · http://127.0.0.1"),
        "{}",
        d.title
    );
    assert!(
        d.message
            .iter()
            .any(|l| l == "greeting = hello   (project · scope only)"),
        "{:?}",
        d.message
    );
    app.keys("esc");

    // A second tab uses it; the cast to an in-scope origin puts the value
    // on the wire (QA-2431: an untargeted variable fills in scope only).
    in_scope(&rig, port);
    let raw = format!(
        "GET /?say={{{{greeting}}}}-{{{{7*7}}}} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
    );
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(raw.into_bytes()).typed(),
        target: Target::new(Scheme::Http, "127.0.0.1", port),
    });
    app.pump(&mut rig, Duration::from_millis(100)).await;
    app.act(Action::CastRequest);
    for _ in 0..crate::testkit::engine::polls(25) {
        if !seen.lock().expect("lock").is_empty() {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    let lines = seen.lock().expect("lock").clone();
    assert_eq!(lines, ["GET /?say=hello-{{7*7}} HTTP/1.1"]);
    // QA-2437: wait on state (the cast ended and was recorded), not on a
    // fixed pump.
    fn tab(app: &App) -> Option<&hexe_core::recast::RecastTab> {
        app.state
            .tools
            .get(ToolId::Recast.index())
            .and_then(|t| t.as_any())
            .and_then(|a| a.downcast_ref::<crate::tools::recast::Recast>())
            .and_then(|r| r.set().active())
    }
    let recorded = |app: &App| tab(app).is_some_and(|t| !t.is_sending() && t.history().len() == 1);
    for _ in 0..crate::testkit::engine::polls(25) {
        if recorded(&app) {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    assert!(recorded(&app), "the cast ended:\n{}", app.screen());
    let t = tab(&app).expect("the tab");
    // The tab keeps its placeholder; the attempt records the bytes sent.
    let draft = t.draft().to_text_lossy().into_owned();
    assert!(
        draft.starts_with("GET /?say={{greeting}}-{{7*7}} "),
        "{draft}"
    );
    let sent = t.history()[0].request.to_text_lossy().into_owned();
    assert!(sent.starts_with("GET /?say=hello-{{7*7}} "), "{sent}");
    // QA-2439: once the attempt is shown the pane still shows the
    // placeholder (and says it was applied), never the sent bytes.
    app.state.dirty = true;
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("/?say={{greeting}}-{{7*7}}"), "{screen}");
    assert!(!screen.contains("/?say=hello-"), "{screen}");
    // The lens says so on the Request rule.
    assert!(screen.contains("vars applied"), "{screen}");
    // An edit there forks a draft that keeps the placeholder.
    let (x, y) = app.find_text_in("HTTP/1.1", REQUEST);
    app.click(x, y);
    app.type_text("Z");
    let t = tab(&app).expect("the tab");
    let draft = t.draft().to_text_lossy().into_owned();
    assert!(
        draft.starts_with("GET /?say={{greeting}}-{{7*7}} ZHTTP/1.1"),
        "{draft}"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Puts `127.0.0.1:port` in the project scope.
fn in_scope(rig: &crate::testkit::engine::RealEngine, port: u16) {
    use hexe_core::scope::{Scope, ScopeRule};
    let rule = ScopeRule::host("127.0.0.1")
        .expect("rule")
        .with_ports(&port.to_string())
        .expect("port");
    rig.engine.handle().scope().set(Scope::new().include(rule));
}

/// QA-2431 end to end: a project variable is not filled into a cast to an
/// origin outside the scope (the wire gets `{{token}}` as typed and the
/// request border says so), while a target-table token reaches its own
/// origin, out of scope as well.
#[tokio::test]
async fn an_out_of_scope_cast_leaves_untargeted_variables_as_typed_and_says_so() {
    use std::time::Duration;
    let (port, seen) = recording_origin().await;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let handle = rig.engine.handle();
    let origin = Target::new(Scheme::Http, "127.0.0.1", port);
    let home = crate::engine::vars::VarHome::Project;
    handle.var_set(home, None, "token", "SECRET").expect("set");
    handle
        .var_set(home, Some(&origin), "own", "MINE")
        .expect("set");
    let other = Target::new(Scheme::Http, "127.0.0.1", 9);
    handle
        .var_set(home, Some(&other), "theirs", "NOT-HERE")
        .expect("set");
    let mut app = App::sized(160, 45);
    app.attach(&rig);
    let raw = format!(
        "GET /?t={{{{token}}}}&o={{{{own}}}}&x={{{{theirs}}}} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
    );
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(raw.into_bytes()).typed(),
        target: origin,
    });
    app.act(Action::SelectTab(ToolId::Recast.tab()));
    for _ in 0..crate::testkit::engine::polls(25) {
        if handle.vars().project.target.len() == 2 {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    app.act(Action::CastRequest);
    for _ in 0..crate::testkit::engine::polls(25) {
        let ended = app
            .state
            .tools
            .get(ToolId::Recast.index())
            .and_then(|t| t.as_any())
            .and_then(|a| a.downcast_ref::<crate::tools::recast::Recast>())
            .and_then(|r| r.set().active())
            .is_some_and(|t| !t.is_sending() && t.history().len() == 1);
        if ended {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    let lines = seen.lock().expect("lock").clone();
    assert_eq!(
        lines,
        ["GET /?t={{token}}&o=MINE&x={{theirs}} HTTP/1.1"],
        "untargeted as typed, own table filled, another origin's never"
    );
    app.state.dirty = true;
    app.settle();
    let screen = app.screen();
    // The reason is the one the attempt recorded: no include rule at all.
    // `theirs` (only another origin's table has it) is counted too
    // (QA-2492); the lens rule's short form names the first (QA-2746).
    assert!(screen.contains("! {{token}} +1 not filled"), "{screen}");
    // The first withheld cast of the session says so once, in 48 cells.
    assert_eq!(app.toast(), "{{token}} not filled: no scope rule");
    assert!(crate::ui::width(&app.toast()) <= 48);
    assert!(app.state.vars_withheld_said);
    // Mouse: the note on the request opens Variables….
    let (x, y) = app.find_text("! {{token}} +1 not filled");
    app.click(x + 2, y);
    let d = dialog(&app);
    assert_eq!(d.purpose, crate::dialog::Purpose::Vars, "the note's click");
    app.keys("esc");
    // The Variables view says where each kind fills.
    app.act(Action::VarsShow);
    let d = dialog(&app);
    assert!(
        d.message
            .iter()
            .any(|l| l == "token = SECRET   (project · scope only)"),
        "{:?}",
        d.message
    );
    assert!(
        d.message
            .iter()
            .any(|l| l == "own = MINE   (project · target · this origin)"),
        "{:?}",
        d.message
    );
    // With no include rule, that is said first.
    assert_eq!(
        d.message.first().map(String::as_str),
        Some(
            "No include rule in scope yet, so [vars] fill nowhere. \
             Add one in Scope, or use a [target] table."
        ),
        "{:?}",
        d.message
    );
    assert!(
        d.message.iter().any(|l| l
            == "[vars] fill in-scope hosts only; [target] tables fill their own origin."),
        "{:?}",
        d.message
    );
    insta::assert_snapshot!("vars_view_scope_marker", d.message.join("\n"));
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The one-time notice: 48 cells whatever the name, the reason as the
/// attempt recorded it, the name through the escape model.
#[test]
fn the_withheld_toast_fits_48_cells_and_names_the_reason() {
    use crate::app::verbs_app::withheld_toast;
    use hexe_core::vars::WithheldWhy as W;
    assert_eq!(
        withheld_toast("token", Some(W::HostOutOfScope)),
        "{{token}} not filled: host not in scope"
    );
    assert_eq!(
        withheld_toast("token", Some(W::NoScopeRule)),
        "{{token}} not filled: no scope rule"
    );
    assert_eq!(
        withheld_toast("token", None),
        "{{token}} not filled: host not in scope"
    );
    let long = "n".repeat(200);
    for why in [
        W::NoScopeRule,
        W::HostOutOfScope,
        W::RequestOutOfScope,
        W::OtherOrigin,
    ] {
        let t = withheld_toast(&long, Some(why));
        assert!(crate::ui::width(&t) <= 48, "{t}");
        assert!(t.contains("not filled: "), "{t}");
    }
    let hostile = withheld_toast("a\u{202e}b", Some(W::NoScopeRule));
    assert!(!hostile.contains('\u{202e}'), "{hostile}");
}

/// The notice is said once a session; an attempt that filled everything,
/// and other Recast events, say nothing.
#[test]
fn the_withheld_notice_is_said_once_a_session() {
    use hexe_core::recast::{HistoryItem, RecastEvent, SendSummary};
    let event = |withheld: &[&str]| {
        let mut item = HistoryItem::new(
            std::time::SystemTime::UNIX_EPOCH,
            Target::new(Scheme::Http, "127.0.0.1", 9),
            HttpMessage::request(b"GET / HTTP/1.1\r\n\r\n".to_vec()),
        );
        item.withheld = withheld.iter().map(|w| (*w).to_owned()).collect();
        item.withheld_why = Some(hexe_core::vars::WithheldWhy::HostOutOfScope);
        let mut set = hexe_core::recast::RecastSet::new();
        let tab = set.open_message(item.request.clone(), item.target.clone());
        RecastEvent::Completed {
            tab,
            send: hexe_core::recast::SendId(1),
            summary: SendSummary {
                status: None,
                response_len: 0,
                elapsed: std::time::Duration::ZERO,
                redirects: 0,
            },
            item: Box::new(item),
            history_ids: Vec::new(),
        }
    };
    let mut app = App::sized(120, 40);
    app.state.vars_withheld_notice(&event(&[]));
    assert!(!app.state.vars_withheld_said);
    app.state.vars_withheld_notice(&event(&["token", "base"]));
    assert_eq!(app.toast(), "{{token}} not filled: host not in scope");
    app.state.toast = None;
    app.state.vars_withheld_notice(&event(&["token"]));
    assert_eq!(app.toast(), "", "once a session");
}

#[test]
fn set_variable_needs_a_selection() {
    let mut app = recast_app(80);
    let (x, y) = app.find_text_in("hello", REQUEST);
    app.click(x, y);
    app.act(Action::SetVarFromSelection);
    assert_eq!(app.toast(), "Set variable · nothing selected");
    assert!(app.state.overlay.is_none());
}

#[test]
fn the_selection_submenu_holds_set_variable() {
    let mut app = recast_app(80);
    select_value(&mut app);
    app.act(Action::ContextMenu);
    let m = menu(&app);
    let sub = m.entries().iter().find_map(|e| match e {
        crate::menu::Entry::Submenu(s) if s.label == crate::verbs::SUBMENU => Some(s),
        _ => None,
    });
    let sub = sub.unwrap_or_else(|| panic!("{}", app.screen()));
    // UX: the submenu holds Pipe to shell…, Transmute with recipe… (TX-T9)
    // and Set variable…; Send to
    // Transmuter and Quick Cast stay top-level rows.
    assert_eq!(
        sub.entries
            .iter()
            .filter_map(|e| match e {
                crate::menu::Entry::Item(i) => Some(i.action.clone()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [
            Action::PipeToShell,
            crate::verbs::Verb::Recipe.action(),
            Action::SetVarFromSelection
        ]
    );
    for top in [Action::SendToTransmuter, Action::QuickCast] {
        assert!(
            m.entries()
                .iter()
                .any(|e| matches!(e, crate::menu::Entry::Item(i) if i.action == top)),
            "{top:?} is top-level"
        );
    }
    assert!(!m
        .entries()
        .iter()
        .any(|e| matches!(e, crate::menu::Entry::Item(i) if i.action == Action::PipeToShell)));
    assert!(m
        .item(&Action::SetVarFromSelection)
        .is_some_and(|i| i.disabled.is_none()));
}

// ---- fix round (P0.1/P0.4/P0.2 review) -------------------------------------

#[test]
fn the_pipe_prompt_says_what_stdin_is() {
    assert_eq!(
        crate::shell::quick_menu::PromptKind::Pipe.placeholder(),
        "command · stdin is the selection, else the message"
    );
}

#[test]
fn a_long_pipe_failure_reason_fits_the_toast() {
    let mut app = recast_app(80);
    app.state.pipe = Some(crate::app::verbs_app::PipeJob {
        bytes: b"x".to_vec(),
        replaceable: false,
        origin: None,
        run: Some(7),
        output: None,
    });
    let why = "the shell could not be started: no such file or directory (os error 2)";
    app.state.on_piped(7, Err(why.to_owned()));
    let t = app.toast();
    assert!(t.starts_with("Pipe did not run · the shell"), "{t}");
    assert!(t.ends_with('…'), "{t}");
    assert!(crate::ui::width(&t) <= 48, "{t}");
}

#[test]
fn a_set_variable_toast_fits_with_a_long_name() {
    for home in ["project", "this session only"] {
        let t = crate::app::verbs_app::set_var_toast(&"n".repeat(80), home);
        assert!(crate::ui::width(&t) <= 48, "{t}");
        assert!(t.ends_with(&format!("}}}} · {home}")), "{t}");
    }
    assert_eq!(
        crate::app::verbs_app::set_var_toast("token", "this session only"),
        "Set {{token}} · this session only"
    );
}

/// While a piped command runs, the prompt says so in the muted token and
/// the status line offers only the way to stop it; a failing run leads its
/// result with a `! ` row in the warn token, a clean one does not.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_pipe_is_muted_and_a_failed_one_is_flagged() {
    use std::time::Duration;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    load(&mut app, 80);
    app.pump(&mut rig, Duration::from_millis(100)).await;
    select_value(&mut app);
    app.act(Action::PipeToShell);
    app.type_text("sleep 0.4; exit 2");
    app.keys("enter");
    assert!(pipe_prompt(&app).busy);
    app.state.dirty = true;
    app.settle();
    let styled = app.styled();
    let lines: Vec<&str> = styled.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.contains("running… · Esc cancels"))
        .unwrap_or_else(|| panic!("{styled}"));
    // The row's style runs follow it.
    let runs: Vec<&str> = lines[at + 1..]
        .iter()
        .take_while(|l| l.trim_start().starts_with('·'))
        .copied()
        .collect();
    assert!(runs.iter().any(|r| r.contains("text_muted")), "{runs:?}");
    assert!(!runs.iter().any(|r| r.contains("warn")), "{runs:?}");
    let verbs = crate::ui::status_hint_verbs(&app.state);
    assert_eq!(verbs, ["cancel"], "only the way to stop it");
    wait_for_result(&mut app, &mut rig).await;
    let d = dialog(&app);
    assert!(d.title.starts_with("Pipe · exit 2"), "{}", d.title);
    assert_eq!(
        d.message.first().map(String::as_str),
        Some("! the command failed · exit 2")
    );
    assert_eq!(d.warn, Some(0));
    assert_eq!(
        d.message.get(1).map(String::as_str),
        Some("$ sleep 0.4; exit 2")
    );
    assert!(!d.exact.contains(&0), "the warn row is not an exact row");
    // A clean run has no warn row.
    app.keys("esc");
    select_value(&mut app);
    app.act(Action::PipeToShell);
    for _ in 0..30 {
        app.keys("backspace");
    }
    app.type_text("cat");
    app.keys("enter");
    wait_for_result(&mut app, &mut rig).await;
    let d = dialog(&app);
    assert_eq!(d.warn, None);
    assert_eq!(d.message.first().map(String::as_str), Some("$ cat"));
    rig.shutdown(Duration::from_secs(3)).await;
}

/// `[ Reload ]` re-reads the files and the Variables view opens again with
/// what they hold; `[ Close ]` is the default.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reload_reopens_the_variables_view_with_fresh_data() {
    use std::time::Duration;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    load(&mut app, 80);
    app.pump(&mut rig, Duration::from_millis(100)).await;
    app.act(Action::VarsShow);
    let d = dialog(&app);
    assert_eq!(
        d.selected,
        crate::dialog::Button::Cancel,
        "Close is the default"
    );
    assert!(
        d.message.iter().any(|l| l
            == "Select text, then Selection ▸ Set variable…, or write variables.toml \
                in the project or config directory:"),
        "{:?}",
        d.message
    );
    // An edit outside HEXE, then Reload.
    let handle = rig.engine.handle();
    let path = handle.var_project_path().expect("a project file");
    std::fs::write(&path, "[vars]\nfresh = \"yes\"\n").expect("write");
    app.keys("r");
    for _ in 0..crate::testkit::engine::polls(25) {
        let open = matches!(&app.state.overlay, Some(Overlay::Dialog(d))
            if d.purpose == crate::dialog::Purpose::Vars);
        if open {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    let d = dialog(&app);
    assert_eq!(d.purpose, crate::dialog::Purpose::Vars);
    assert!(
        d.message
            .iter()
            .any(|l| l == "fresh = yes   (project · scope only)"),
        "{:?}",
        d.message
    );
    assert_eq!(d.selected, crate::dialog::Button::Cancel);
    // Enter closes it; a later notice opens nothing.
    app.keys("enter");
    assert!(app.state.overlay.is_none());
    handle
        .var_set(crate::engine::vars::VarHome::Project, None, "x", "1")
        .expect("set");
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2434: with no project open, Set variable says the value lasts this
/// session only (the project scope has no file).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_variable_without_a_project_says_this_session_only() {
    use std::time::Duration;
    let mut rig = crate::testkit::engine::RealEngine::start_with(
        crate::engine::notice::UI_CHANNEL_CAPACITY,
        |o| o.paths = None,
    )
    .await;
    assert!(!rig
        .engine
        .handle()
        .var_persists(crate::engine::vars::VarHome::Project));
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    load(&mut app, 80);
    app.pump(&mut rig, Duration::from_millis(100)).await;
    select_value(&mut app);
    app.act(Action::SetVarFromSelection);
    app.type_text("greeting");
    app.keys("enter");
    assert_eq!(app.toast(), "Set {{greeting}} · this session only");
    // A reload keeps a memory-only scope's values.
    let handle = rig.engine.handle();
    handle.vars_reload();
    for _ in 0..crate::testkit::engine::polls(25) {
        if handle.vars_reloads() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(handle.vars_reloads(), 1);
    assert_eq!(
        rig.engine
            .handle()
            .vars()
            .project
            .vars
            .get("greeting")
            .map(String::as_str),
        Some("hello")
    );
    rig.shutdown(Duration::from_secs(3)).await;
}
