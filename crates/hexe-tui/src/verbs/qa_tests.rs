//! Regression tests for the Phase BK real-app findings on Pipe to shell
//! (P0.4: QA-2438, QA-2440) and the Variables view (P0.2: QA-2441).

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use crate::action::Action;
use crate::app::verbs_app::strip_final_newline;
use crate::app::Overlay;
use crate::testkit::driver::App;
use crate::tools::{AppRequest, ToolId};

/// Recast's request pane.
const REQUEST: usize = 0;

fn load(app: &mut App) {
    let raw = b"GET /?q=hello HTTP/1.1\r\nHost: 127.0.0.1:80\r\n\r\n".to_vec();
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(raw),
        target: Target::new(Scheme::Http, "127.0.0.1", 80),
    });
    app.act(Action::SelectTab(ToolId::Recast.tab()));
}

fn select_hello(app: &mut App) {
    let (x, y) = app.find_text_in("hello", REQUEST);
    app.drag((x, y), (x + 5, y));
}

fn draft(app: &App) -> Vec<u8> {
    app.state
        .tools
        .get(ToolId::Recast.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<crate::tools::recast::Recast>())
        .and_then(|r| r.set().active())
        .map(|t| t.draft().as_bytes().to_vec())
        .unwrap_or_default()
}

#[cfg(unix)]
async fn pipe(app: &mut App, rig: &mut crate::testkit::engine::RealEngine, command: &str) {
    app.act(Action::PipeToShell);
    app.type_text(command);
    app.keys("enter");
    for _ in 0..crate::testkit::engine::polls(50) {
        if matches!(app.state.overlay, Some(Overlay::Dialog(_))) {
            return;
        }
        app.pump(rig, std::time::Duration::from_millis(50)).await;
    }
    panic!("no result dialog:\n{}", app.screen());
}

/// QA-2438: the rule for the command's final line ending, pinned.
#[test]
fn exactly_one_final_line_ending_is_dropped() {
    assert_eq!(
        strip_final_newline(b"\xff\xfe\x00A\x80\r\n"),
        b"\xff\xfe\x00A\x80"
    );
    assert_eq!(strip_final_newline(b"HELLO\n"), b"HELLO");
    assert_eq!(strip_final_newline(b"A\n\n"), b"A\n", "only one");
    assert_eq!(strip_final_newline(b"A\r\n\r\n"), b"A\r\n", "only one");
    assert_eq!(strip_final_newline(b"A\r"), b"A\r", "a lone CR is data");
    assert_eq!(strip_final_newline(b"A\n\r"), b"A\n\r");
    assert_eq!(strip_final_newline(b"\n"), b"");
    assert_eq!(strip_final_newline(b"A"), b"A");
    assert_eq!(strip_final_newline(b""), b"");
}

/// QA-2438: `[ Replace ]` puts the bytes as printed over the selection —
/// invalid UTF-8 and NULs kept, no U+FFFD — less the one final CRLF, as
/// one undoable edit.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replace_is_byte_exact_and_one_undo_step() {
    use std::time::Duration;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    load(&mut app);
    app.pump(&mut rig, Duration::from_millis(100)).await;
    select_hello(&mut app);
    pipe(&mut app, &mut rig, r"printf '\377\376\000A\200\r\n'").await;
    app.keys("r");
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    assert_eq!(
        draft(&app),
        b"GET /?q=\xff\xfe\x00A\x80 HTTP/1.1\r\nHost: 127.0.0.1:80\r\n\r\n".to_vec(),
        "{}",
        app.toast()
    );
    app.act(Action::Undo);
    assert_eq!(
        draft(&app),
        b"GET /?q=hello HTTP/1.1\r\nHost: 127.0.0.1:80\r\n\r\n".to_vec()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2440: with `[ Replace ]` the result dialog stays compact and every
/// button shows and answers a click, at 80x24 and at 60x16.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_pipe_result_button_is_reachable_on_small_screens() {
    use std::time::Duration;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    for (w, h) in [(80, 24), (60, 16)] {
        let mut app = App::sized(w, h);
        app.attach(&rig);
        load(&mut app);
        app.pump(&mut rig, Duration::from_millis(100)).await;
        select_hello(&mut app);
        pipe(&mut app, &mut rig, "echo hello").await;
        app.state.dirty = true;
        app.settle();
        let screen = app.screen();
        for b in ["[ To Transmuter ]", "[ Copy ]", "[ Replace ]", "[ Close ]"] {
            assert!(screen.contains(b), "{w}x{h}: {b} missing\n{screen}");
        }
        // Compact: shown in full, not the full-height scrolling layout.
        let Some(Overlay::Dialog(d)) = &app.state.overlay else {
            panic!("no dialog");
        };
        let area = ratatui::layout::Rect::new(0, 0, w, h);
        assert_eq!(
            crate::ui::overlay::review_view(d, area, &app.state.theme),
            crate::dialog::ReviewView::Full,
            "{w}x{h}:\n{screen}"
        );
        // `[ Close ]` answers a click.
        let (x, y) = app.find_text("[ Close ]");
        app.click(x + 2, y);
        assert!(app.state.overlay.is_none(), "{w}x{h}:\n{}", app.screen());
        assert!(app.state.pipe.is_none());
    }
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2441: a reload of a project variables.toml that does not parse names
/// the scope and the reason in the toast (in its 48 cells), and the view it
/// re-opens says that file did not load instead of "No variables yet".
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reload_of_a_broken_variables_file_says_which_and_why() {
    use std::time::Duration;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    load(&mut app);
    app.pump(&mut rig, Duration::from_millis(100)).await;
    let path = rig
        .engine
        .handle()
        .var_project_path()
        .expect("a project file");
    std::fs::write(&path, "[vars]\nkeep = \"me\"\noops = 1\n").expect("write");
    app.act(Action::VarsShow);
    app.keys("r");
    for _ in 0..crate::testkit::engine::polls(25) {
        if matches!(app.state.overlay, Some(Overlay::Dialog(_))) && app.state.vars_reopen.is_none()
        {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    let toast = app.toast();
    assert!(
        toast.starts_with("project variables.toml failed · line 3"),
        "{toast}"
    );
    assert!(crate::ui::width(&toast) <= 48, "{toast}");
    let Some(Overlay::Dialog(d)) = &app.state.overlay else {
        panic!("no view:\n{}", app.screen());
    };
    let first = d.message.first().map(String::as_str).unwrap_or_default();
    assert!(
        first.starts_with("! project variables.toml did not load · TOML parse error at line 3"),
        "{first}"
    );
    assert!(!first.contains('|'), "no source excerpt: {first}");
    assert_eq!(d.warn, Some(0));
    assert!(
        !d.message.iter().any(|l| l.starts_with("No variables yet")),
        "{:?}",
        d.message
    );
    // Fixed and reloaded: the plain toast again, no warning row.
    std::fs::write(&path, "[vars]\nkeep = \"me\"\n").expect("fix");
    app.keys("r");
    for _ in 0..crate::testkit::engine::polls(25) {
        if matches!(app.state.overlay, Some(Overlay::Dialog(_))) && app.state.vars_reopen.is_none()
        {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    assert_eq!(app.toast(), "Variables reloaded");
    let Some(Overlay::Dialog(d)) = &app.state.overlay else {
        panic!("no view:\n{}", app.screen());
    };
    assert_eq!(d.warn, None);
    assert!(!d.message.iter().any(|l| l.starts_with('!')));
    rig.shutdown(Duration::from_secs(3)).await;
}
