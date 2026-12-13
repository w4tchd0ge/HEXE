//! Recast tests: state (tabs, sending, history, paste, modals), the real
//! engine end to end (W1 wiring, a local origin, the history database),
//! and insta snapshots of the rendered surface.

use crate::tools::Sources as _;
use std::net::SocketAddr;
use std::time::{Duration, SystemTime};

use hexe_core::history::{HistoryQuery, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::recast::{HistoryItem, HistoryView, RecastEngine, RecastEvent, SendId, SendSummary};
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use super::*;
use crate::app::AppState;
use crate::hit::HitMap;
use crate::keymap::chord::Key;
use crate::keymap::{KeyChord, Keymap, Mods};
use crate::testkit::{assert_styled, App};
use crate::tools::Lifecycle;
use crate::tools::Modal as _;

const WAIT: Duration = Duration::from_secs(10);

fn cx() -> ToolCx {
    ToolCx::new(None)
}

fn key(c: char) -> Action {
    Action::Key(KeyChord::new(Mods::NONE, Key::Char(c)))
}

fn named(k: Key) -> Action {
    Action::Key(KeyChord::new(Mods::NONE, k))
}

fn request(path: &str) -> HttpMessage {
    HttpMessage::request(format!("GET {path} HTTP/1.1\r\nHost: a.test\r\n\r\n").into_bytes())
}

fn target(port: u16) -> Target {
    Target::new(Scheme::Http, "127.0.0.1", port)
}

fn send_to(r: &mut Recast, path: &str, port: u16) -> Vec<AppRequest> {
    let mut cx = cx();
    let req = AppRequest::SendToRecast {
        request: request(path),
        target: target(port),
    };
    assert!(r.receive(&req, &mut cx));
    cx.take_requests()
}

fn toasts(requests: &[AppRequest]) -> Vec<String> {
    requests
        .iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) | AppRequest::ToastWithKeys(t, _) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn client() -> Client {
    match Client::new(ClientConfig::default()) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    }
}

/// A Recast that sends through a real engine whose events land on the
/// returned channel.
fn wired() -> (Recast, mpsc::UnboundedReceiver<RecastEvent>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let r = Recast {
        engine: Some(RecastEngine::new(client()).with_events(tx)),
        ..Recast::default()
    };
    (r, rx)
}

/// Applies engine events to `r` until the active tab's send ends.
async fn settle(r: &mut Recast, rx: &mut mpsc::UnboundedReceiver<RecastEvent>) -> Vec<String> {
    let mut said = Vec::new();
    let deadline = tokio::time::Instant::now() + WAIT;
    while r.set.active().is_some_and(RecastTab::is_sending) {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(ev)) => {
                let mut cx = cx();
                r.on_engine(&EngineNotice::Recast(Box::new(ev)), &mut cx);
                said.extend(toasts(&cx.take_requests()));
            }
            Ok(None) => panic!("engine channel closed"),
            Err(_) => panic!("send did not finish"),
        }
    }
    said
}

/// A local origin answering every request with `200 OK` and `echo:<path>`.
async fn origin() -> SocketAddr {
    let listener = match TcpListener::bind("127.0.0.1:0").await {
        Ok(l) => l,
        Err(e) => panic!("{e}"),
    };
    let addr = match listener.local_addr() {
        Ok(a) => a,
        Err(e) => panic!("{e}"),
    };
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let mut got = Vec::new();
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => got.extend_from_slice(buf.get(..n).unwrap_or_default()),
                    }
                }
                let line = String::from_utf8_lossy(&got);
                let path = line.split(' ').nth(1).unwrap_or("?").to_owned();
                let body = format!("echo:{path}");
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            });
        }
    });
    addr
}

/// A listener that accepts and never answers.
async fn black_hole() -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = match TcpListener::bind("127.0.0.1:0").await {
        Ok(l) => l,
        Err(e) => panic!("{e}"),
    };
    let addr = match listener.local_addr() {
        Ok(a) => a,
        Err(e) => panic!("{e}"),
    };
    let task = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = listener.accept().await {
            held.push(s);
        }
    });
    (addr, task)
}

fn active(r: &Recast) -> &RecastTab {
    match r.set.active() {
        Some(t) => t,
        None => panic!("no active tab"),
    }
}

fn active_ui(r: &Recast) -> &TabUi {
    match r.active_ui() {
        Some((_, ui)) => ui,
        None => panic!("no active tab"),
    }
}

// ---- state ----------------------------------------------------------------

#[test]
fn send_to_recast_opens_a_preloaded_tab_and_never_sends() {
    let mut r = Recast::default();
    let said = toasts(&send_to(&mut r, "/a", 80));
    assert_eq!(r.set.len(), 1);
    let tab = active(&r);
    assert!(!tab.is_sending(), "rule 9: never auto-sends");
    assert!(tab.history().is_empty());
    assert_eq!(tab.target(), Some(&target(80)));
    assert_eq!(
        active_ui(&r).request.message().as_bytes(),
        request("/a").as_bytes()
    );
    assert_eq!(said, ["Sent to Recast #1 · {recast.switch_to} shows it"]);
    let said = toasts(&send_to(&mut r, "/b", 80));
    assert_eq!(said, ["Sent to Recast #2 · {recast.switch_to} shows it"]);
    assert_eq!(
        r.set.active_index(),
        Some(1),
        "the new tab is Recast's active tab"
    );
    // Other requests are not Recast's.
    let other = AppRequest::Toast("x".into(), ToastLevel::Info);
    assert!(!r.receive(&other, &mut cx()));
}

#[test]
fn tab_steps_fall_through_to_the_next_tool_past_either_end() {
    let mut r = Recast::default();
    let mut c = cx();
    // No tab: both directions carry on to the tool switch (R6).
    assert_eq!(
        r.handle(&Action::RecastTabNext, &mut c),
        Handled::Instead(Action::TabNext)
    );
    assert_eq!(
        r.handle(&Action::RecastTabPrev, &mut c),
        Handled::Instead(Action::TabPrev)
    );
    send_to(&mut r, "/1", 80);
    send_to(&mut r, "/2", 80);
    send_to(&mut r, "/3", 80);
    assert_eq!(r.set.active_index(), Some(2));
    assert_eq!(
        r.handle(&Action::RecastTabNext, &mut c),
        Handled::Instead(Action::TabNext)
    );
    assert_eq!(r.handle(&Action::RecastTabPrev, &mut c), Handled::Yes);
    assert_eq!(r.handle(&Action::RecastTabPrev, &mut c), Handled::Yes);
    assert_eq!(r.set.active_index(), Some(0));
    assert_eq!(
        r.handle(&Action::RecastTabPrev, &mut c),
        Handled::Instead(Action::TabPrev)
    );
    assert_eq!(r.handle(&Action::RecastTabNext, &mut c), Handled::Yes);
    assert_eq!(r.set.active_index(), Some(1));
    // A click on a strip label.
    r.handle(&Action::RecastSelectTab(2), &mut c);
    assert_eq!(r.set.active_index(), Some(2));
    r.handle(&Action::RecastSelectTab(99), &mut c);
    assert_eq!(r.set.active_index(), Some(2), "out of range is ignored");
}

// Migrated to the A8 testkit driver: real key chords instead of `apply`.
#[test]
fn the_app_falls_through_to_the_next_tool_after_the_last_recast_tab() {
    let mut r = Recast::default();
    send_to(&mut r, "/1", 80);
    send_to(&mut r, "/2", 80);
    let mut app = App::new();
    app.install(Box::new(r)).keys("ctrl+shift+r");
    assert_eq!(app.active(), ToolId::Recast);
    app.keys("alt+,");
    assert_eq!(app.active(), ToolId::Recast, "moved to tab 1");
    app.keys("alt+.");
    assert_eq!(app.active(), ToolId::Recast, "moved to tab 2");
    app.keys("alt+.");
    assert_eq!(app.active(), ToolId::Ritual, "past the last tab: next tool");
    assert_eq!(
        app.actions(),
        [
            Action::SwitchToRecast,
            Action::RecastTabPrev,
            Action::RecastTabNext,
            Action::RecastTabNext
        ]
    );
}

#[test]
fn new_close_rename_duplicate() {
    let mut r = Recast::default();
    let mut c = cx();
    r.handle(&Action::RecastNewTab, &mut c);
    assert_eq!(r.set.len(), 1);
    assert!(active(&r).target().is_none());
    // Rename through the dialog.
    r.handle(&Action::RecastRenameTab, &mut c);
    assert_eq!(r.focus_chain(), [Context::TextInput, Context::Recast]);
    assert_eq!(r.focused_title(), "Rename tab");
    assert!(r.hints().is_empty(), "the dialog prints its own keys");
    r.handle(&Action::SelectAll, &mut c); // swallowed by the dialog
    for _ in 0..40 {
        r.handle(&named(Key::Backspace), &mut c);
    }
    for ch in "login".chars() {
        r.handle(&key(ch), &mut c);
    }
    r.handle(&named(Key::Enter), &mut c);
    assert!(r.modal.is_none());
    assert_eq!(active(&r).title(), "login");
    // Esc cancels a rename.
    r.handle(&Action::RecastRenameTab, &mut c);
    r.handle(&key('x'), &mut c);
    r.handle(&Action::Cancel, &mut c);
    assert_eq!(active(&r).title(), "login");
    // Duplicate.
    r.handle(&Action::RecastDuplicateTab, &mut c);
    assert_eq!(r.set.len(), 2);
    assert_eq!(r.set.active_index(), Some(1));
    assert_eq!(r.tabs.len(), 2);
    // Close without edits: no question.
    r.handle(&Action::RecastCloseTab, &mut c);
    assert_eq!(r.set.len(), 1);
    assert_eq!(r.tabs.len(), 1);
    r.handle(&Action::RecastCloseTab, &mut c);
    assert!(r.set.is_empty());
    let mut c = cx();
    r.handle(&Action::RecastCloseTab, &mut c);
    assert_eq!(toasts(&c.take_requests()), ["No Recast tab to close"]);
}

/// The id of the one dialog `c` holds (and nothing else).
fn confirm_id(c: &mut ToolCx) -> crate::dialog::DialogId {
    match c.take_requests().as_slice() {
        [AppRequest::Confirm(d)] => d.id,
        other => panic!("{other:?}"),
    }
}

#[test]
fn closing_a_tab_with_unsent_edits_asks_first() {
    let mut r = Recast::default();
    let mut c = cx();
    send_to(&mut r, "/a", 80);
    r.handle(&named(Key::End), &mut c);
    r.handle(&key('x'), &mut c);
    assert!(active_ui(&r).edited);
    let mut c = cx();
    r.handle(&Action::RecastCloseTab, &mut c);
    // The app's confirmation dialog asks; the answer comes back.
    let id = match c.take_requests().as_slice() {
        [AppRequest::Confirm(d)] => {
            assert_eq!(d.title, "Close tab?");
            assert_eq!(d.confirm, "Close tab");
            assert!(d.destructive);
            assert_eq!(d.message[0], "Recast #1 has unsent edits");
            d.id
        }
        other => panic!("{other:?}"),
    };
    r.on_dialog(id, false, &mut c);
    assert_eq!(r.set.len(), 1, "Cancel keeps the tab");
    r.on_dialog(id, true, &mut c);
    assert_eq!(r.set.len(), 1, "a stray answer closes nothing");
    r.handle(&Action::RecastCloseTab, &mut c);
    let id = confirm_id(&mut c);
    r.on_dialog(id, true, &mut c);
    assert!(r.set.is_empty());
    assert!(r.tabs.is_empty());
}

/// End to end through the app: the dialog is the shell's own. Migrated to
/// the A8 testkit driver (keys answer the dialog).
#[test]
fn the_close_dialog_runs_through_the_app() {
    let mut r = Recast::default();
    send_to(&mut r, "/a", 80);
    r.handle(&key('x'), &mut cx());
    let mut app = App::with_state(app_with(r), 120, 40);
    app.act(Action::RecastCloseTab);
    assert!(matches!(
        app.state.overlay,
        Some(crate::app::Overlay::Dialog(_))
    ));
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    assert!(!app.screen().contains("Recast is empty"), "kept");
    // Destructive: Cancel is selected, so Enter keeps the tab (UX request
    // 9, shell spec section 8).
    app.act(Action::RecastCloseTab);
    match &app.state.overlay {
        Some(crate::app::Overlay::Dialog(d)) => {
            assert_eq!(d.selected, crate::dialog::Button::Cancel);
            assert_eq!(d.keys, "Ctrl+W or Y closes it · Esc keeps it");
        }
        other => panic!("{other:?}"),
    }
    app.keys("enter");
    assert!(app.state.overlay.is_none());
    assert!(!app.screen().contains("Recast is empty"), "Enter kept it");
    // The close chord again closes (it arrives as a plain key: the
    // dialog's own key context is empty).
    app.act(Action::RecastCloseTab).keys("ctrl+w");
    assert!(app.state.overlay.is_none());
    assert!(
        app.screen().contains("Recast is empty"),
        "Ctrl+W Ctrl+W closed"
    );
    assert_eq!(app.toast(), "Closed Recast #1 · Alt+Shift+T reopens");
}

#[test]
fn target_bar_edits_parse_and_report_errors() {
    let mut r = Recast::default();
    let mut c = cx();
    // The target belongs to a request: open one, then edit its target.
    r.handle(&Action::RecastNewTab, &mut c);
    r.handle(&Action::RecastEditTarget, &mut c);
    assert_eq!(r.set.len(), 1);
    assert_eq!(r.focus_chain(), [Context::TextInput, Context::Recast]);
    assert_eq!(r.focused_title(), "Target");
    for ch in "a.test:8443".chars() {
        r.handle(&key(ch), &mut c);
    }
    r.handle(&named(Key::Enter), &mut c);
    assert!(r.target_edit.is_none());
    assert_eq!(
        active(&r).target(),
        Some(&Target::new(Scheme::Https, "a.test", 8443))
    );
    // A bad target keeps the input open and says why.
    r.handle(&Action::RecastEditTarget, &mut c);
    for _ in 0..40 {
        r.handle(&named(Key::Backspace), &mut c);
    }
    r.handle(&Action::Paste("ftp://x".into()), &mut c);
    let mut c = cx();
    r.handle(&named(Key::Enter), &mut c);
    assert!(r.target_edit.is_some());
    assert_eq!(
        toasts(&c.take_requests()),
        ["Targets are http:// or https://"]
    );
    // Leaving with Tab drops the bad edit and focuses the next pane.
    r.handle(&Action::FocusNext, &mut c);
    assert!(r.target_edit.is_none());
    assert_eq!(r.panes.focus(), RESPONSE);
    assert_eq!(
        active(&r).target(),
        Some(&Target::new(Scheme::Https, "a.test", 8443))
    );
    // Esc cancels.
    r.handle(&Action::RecastEditTarget, &mut c);
    r.handle(&key('x'), &mut c);
    r.handle(&Action::Cancel, &mut c);
    assert!(r.target_edit.is_none());
}

#[test]
fn smart_paste_of_curl_into_an_empty_editor_sets_the_target() {
    let mut r = Recast::default();
    let mut c = cx();
    let curl = "curl 'http://a.test:8000/x?q=1' -H 'X-Test: yes'";
    assert_eq!(r.handle(&Action::Paste(curl.into()), &mut c), Handled::Yes);
    assert_eq!(r.set.len(), 1);
    let tab = active(&r);
    assert_eq!(
        tab.target(),
        Some(&Target::new(Scheme::Http, "a.test", 8000))
    );
    let text = tab.request().to_text_lossy().into_owned();
    assert!(text.starts_with("GET /x?q=1 HTTP/1.1\r\n"), "{text}");
    assert!(text.contains("X-Test: yes"), "{text}");
    assert_eq!(
        active_ui(&r).request.message().as_bytes(),
        tab.request().as_bytes()
    );
    assert_eq!(
        toasts(&c.take_requests()),
        ["Pasted curl command · {recast.cast} casts it"]
    );

    // Into a blank tab, the blank tab is reused.
    let mut r = Recast::default();
    r.handle(&Action::RecastNewTab, &mut c);
    let id = r.set.active_id();
    r.handle(
        &Action::Paste("GET /raw HTTP/1.1\r\nHost: b.test\r\n\r\n".into()),
        &mut c,
    );
    assert_eq!(r.set.len(), 1);
    assert_eq!(r.set.active_id(), id);
    assert_eq!(active(&r).target().map(|t| t.host.as_str()), Some("b.test"));
    // A target set by hand survives a raw paste (the Host guess loses), but
    // not a curl paste (its URL is explicit).
    r.handle(&Action::RecastNewTab, &mut c);
    r.handle(&Action::RecastEditTarget, &mut c);
    for _ in 0..10 {
        r.handle(&named(Key::Backspace), &mut c);
    }
    r.handle(&Action::Paste("http://127.0.0.1:9000".into()), &mut c);
    r.handle(&named(Key::Enter), &mut c);
    r.handle(
        &Action::Paste("GET /raw HTTP/1.1\r\nHost: c.test\r\n\r\n".into()),
        &mut c,
    );
    assert_eq!(active(&r).target(), Some(&target(9000)));
    assert!(active(&r).request().as_bytes().starts_with(b"GET /raw "));
    r.handle(&Action::RecastNewTab, &mut c);
    r.handle(&Action::RecastEditTarget, &mut c);
    r.handle(&named(Key::Enter), &mut c); // https:// alone is not a target
    r.handle(&Action::Cancel, &mut c);
    r.handle(&Action::Paste("curl http://d.test/".into()), &mut c);
    assert_eq!(active(&r).target().map(|t| t.host.as_str()), Some("d.test"));

    // Anything else pasted into the empty tool creates nothing and says
    // the create key.
    let mut r = Recast::default();
    let mut c = cx();
    assert_eq!(
        r.handle(&Action::Paste("hello".into()), &mut c),
        Handled::Yes
    );
    assert!(r.set.is_empty());
    assert_eq!(toasts(&c.take_requests()), [EMPTY]);
    // In a blank tab it is a plain paste.
    r.handle(&Action::RecastNewTab, &mut c);
    r.handle(&Action::Paste("hello".into()), &mut c);
    assert_eq!(r.set.len(), 1);
    assert_eq!(active(&r).request().as_bytes(), b"hello");
    assert!(active(&r).target().is_none());
    // A non-blank request takes pastes as text.
    r.handle(&Action::Paste(curl.into()), &mut c);
    assert!(active(&r).request().as_bytes().starts_with(b"hellocurl"));
    // Typing or Edit target with no tab creates nothing either, whichever
    // pane had the focus.
    for pane in [REQUEST, RESPONSE] {
        let mut r = Recast::default();
        r.panes.set_focus(pane);
        let mut c = cx();
        assert_eq!(r.handle(&key('G'), &mut c), Handled::Yes);
        assert_eq!(r.handle(&Action::RecastEditTarget, &mut c), Handled::Yes);
        assert!(r.set.is_empty());
        assert!(r.target_edit.is_none());
        assert_eq!(toasts(&c.take_requests()), [EMPTY, EMPTY]);
    }
}

/// A project with saved Recast items opens with them: they replace the
/// empty state and the Bench row counts them.
#[test]
fn saved_tabs_load_and_replace_the_empty_state() {
    let mut saved = Recast::default();
    send_to(&mut saved, "/saved/one", 80);
    send_to(&mut saved, "/saved/two", 80);
    let json = match serde_json::to_string(saved.set()) {
        Ok(j) => j,
        Err(e) => panic!("{e}"),
    };
    let set: RecastSet = match serde_json::from_str(&json) {
        Ok(s) => s,
        Err(e) => panic!("{e}"),
    };
    // Before the restore: empty.
    let mut app = App::with_state(app_with(Recast::default()), 160, 40);
    app.lens();
    assert!(app.screen().contains("Recast is empty"), "{}", app.screen());
    // The engine hands the saved set over at attach.
    let mut r = Recast::default();
    r.on_restored(Some(set), &mut cx());
    assert_eq!(crate::tools::Marks::bench_count(&r), 2);
    let mut app = App::with_state(app_with(r), 160, 40);
    app.lens();
    let screen = app.screen();
    assert!(!screen.contains("Recast is empty"), "{screen}");
    assert!(screen.contains("/saved/two"), "{screen}");
    assert!(
        screen.lines().any(|l| l.starts_with("▸ Recast       2 ")),
        "{screen}"
    );
}

#[test]
fn copy_as_curl_url_and_paste_as_new_tab() {
    let mut r = Recast::default();
    let mut c = cx();
    r.handle(&Action::CopyAsCurl, &mut c);
    assert_eq!(toasts(&c.take_requests()), ["No Recast tab to copy"]);
    send_to(&mut r, "/c?q=1", 8000);
    r.handle(&Action::CopyAsCurl, &mut c);
    let curl = match c.take_requests().as_slice() {
        [AppRequest::Copy { text, what }] => {
            assert_eq!(*what, "curl command");
            text.clone()
        }
        other => panic!("{other:?}"),
    };
    assert!(curl.starts_with("curl"), "{curl}");
    assert!(curl.contains("http://127.0.0.1:8000/c?q=1"), "{curl}");
    r.handle(&Action::CopyUrl, &mut c);
    match c.take_requests().as_slice() {
        [AppRequest::Copy { text, what }] => {
            assert_eq!(
                (text.as_str(), *what),
                ("http://127.0.0.1:8000/c?q=1", "URL")
            );
        }
        other => panic!("{other:?}"),
    }

    // Paste as new tab: the next paste opens a tab.
    r.handle(&Action::RecastPasteAsTab, &mut c);
    assert_eq!(r.focused_title(), "Paste as new tab");
    assert_eq!(
        r.handle(&Action::CastRequest, &mut c),
        Handled::Yes,
        "trapped"
    );
    r.handle(&Action::Paste(curl), &mut c);
    assert!(r.modal.is_none());
    assert_eq!(r.set.len(), 2);
    assert_eq!(active(&r).target(), Some(&target(8000)));
    let text = active(&r).request().to_text_lossy().into_owned();
    assert!(text.starts_with("GET /c?q=1 HTTP/1.1"), "{text}");
    // Junk opens nothing; Esc cancels.
    r.handle(&Action::RecastPasteAsTab, &mut c);
    let mut c = cx();
    r.handle(&Action::Paste("not a request".into()), &mut c);
    assert_eq!(r.set.len(), 2);
    assert!(r.modal.is_none());
    assert_eq!(toasts(&c.take_requests()), [NOT_PASTED]);
    r.handle(&Action::RecastPasteAsTab, &mut c);
    r.handle(&Action::Cancel, &mut c);
    assert!(r.modal.is_none());
}

#[test]
fn ctrl_r_inside_recast_copies_the_request_to_a_new_tab() {
    let mut r = Recast::default();
    let mut c = cx();
    send_to(&mut r, "/x", 80);
    r.handle(&Action::SendToRecast, &mut c);
    assert_eq!(r.set.len(), 2);
    assert!(!active(&r).is_sending());
    assert_eq!(active(&r).request().as_bytes(), request("/x").as_bytes());
}

#[test]
fn sending_without_target_or_engine_says_why() {
    let mut r = Recast::default();
    let mut c = cx();
    r.handle(&Action::CastRequest, &mut c);
    assert_eq!(
        toasts(&c.take_requests()),
        ["No request yet · {recast.send_to} sends one here"]
    );
    r.handle(&Action::RecastNewTab, &mut c);
    r.handle(&key('G'), &mut c);
    r.handle(&Action::CastRequest, &mut c);
    assert!(r.target_edit.is_some(), "the target bar opens");
    assert_eq!(
        toasts(&c.take_requests()),
        ["Set the target first · Enter sets it"]
    );
    r.handle(&Action::Cancel, &mut c);
    send_to(&mut r, "/", 80);
    r.handle(&Action::CastRequest, &mut c);
    assert_eq!(
        toasts(&c.take_requests()),
        ["The engine is still starting · try again"]
    );
    assert!(!active(&r).is_sending());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_goes_in_flight_then_completes() {
    let addr = origin().await;
    let (mut r, mut rx) = wired();
    send_to(&mut r, "/hello", addr.port());
    let mut c = cx();
    assert_eq!(r.handle(&Action::CastRequest, &mut c), Handled::Yes);
    assert!(active(&r).is_sending());
    assert_eq!(r.hints(), SENDING_HINTS);
    // A second send while in flight is refused.
    r.handle(&Action::CastRequest, &mut c);
    assert_eq!(
        toasts(&c.take_requests()),
        ["Already sending · {nav.cancel} cancels"]
    );
    let said = settle(&mut r, &mut rx).await;
    assert!(said.is_empty(), "{said:?}");
    let tab = active(&r);
    assert_eq!(tab.history().len(), 1);
    assert_eq!(tab.view(), HistoryView::Entry(0));
    let resp = active_ui(&r)
        .response
        .message()
        .to_text_lossy()
        .into_owned();
    assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
    assert!(resp.ends_with("echo:/hello"), "{resp}");
    assert_eq!(r.hints(), REQUEST_HINTS);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_send_is_a_status_and_a_toast() {
    // A port that refuses connections.
    let port = {
        let l = match std::net::TcpListener::bind("127.0.0.1:0") {
            Ok(l) => l,
            Err(e) => panic!("{e}"),
        };
        match l.local_addr() {
            Ok(a) => a.port(),
            Err(e) => panic!("{e}"),
        }
    };
    let (mut r, mut rx) = wired();
    send_to(&mut r, "/", port);
    r.handle(&Action::CastRequest, &mut cx());
    // The tab on screen: the Response pane says why, persistently, and no
    // toast repeats it (UX request 8, QA-19).
    let said = settle(&mut r, &mut rx).await;
    assert!(said.is_empty(), "{said:?}");
    let item = active(&r).shown_item().cloned();
    let error = item.and_then(|i| i.error).unwrap_or_default();
    assert!(!error.is_empty());
    let screen = draw(&app_with(r), 120, 40);
    assert!(screen.contains("Request failed"), "{screen}");
    let first = error.lines().next().unwrap_or_default();
    let shown = first.get(..first.len().min(30)).unwrap_or(first);
    assert!(screen.contains(shown), "{shown:?} not in\n{screen}");

    // A tab that is not shown: the failure is toasted, within 44 cells.
    let (mut r, mut rx) = wired();
    send_to(&mut r, "/", port);
    r.handle(&Action::CastRequest, &mut cx());
    send_to(&mut r, "/other", port);
    let said = drain_one_send(&mut r, &mut rx).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("Send failed · "), "{said:?}");
    assert!(crate::ui::width(&said[0]) <= TOAST_CELLS, "{said:?}");
}

/// Applies engine events to `r` until one send (in any tab) ends.
async fn drain_one_send(
    r: &mut Recast,
    rx: &mut mpsc::UnboundedReceiver<RecastEvent>,
) -> Vec<String> {
    let mut said = Vec::new();
    loop {
        let ev = match tokio::time::timeout(WAIT, rx.recv()).await {
            Ok(Some(ev)) => ev,
            other => panic!("{other:?}"),
        };
        let done = !matches!(ev, RecastEvent::Started { .. });
        let mut c = cx();
        r.on_engine(&EngineNotice::Recast(Box::new(ev)), &mut c);
        said.extend(toasts(&c.take_requests()));
        if done {
            return said;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn esc_cancels_a_send_in_flight() {
    let (addr, _hole) = black_hole().await;
    let (mut r, mut rx) = wired();
    send_to(&mut r, "/slow", addr.port());
    let mut c = cx();
    r.handle(&Action::CastRequest, &mut c);
    assert!(active(&r).is_sending());
    // Esc (nav.cancel) cancels while sending, and only then.
    assert_eq!(r.handle(&Action::Cancel, &mut c), Handled::Yes);
    // Until the engine confirms, the tab says it is cancelling.
    assert!(active_ui(&r).cancelling);
    let screen = draw_tool(&r, 120, 30);
    assert!(screen.contains("Cancelling…"), "{screen}");
    let said = settle(&mut r, &mut rx).await;
    assert!(!active_ui(&r).cancelling, "cleared by Cancelled");
    assert_eq!(said, ["Cancelled · GET /slow"]);
    assert!(
        active(&r).history().is_empty(),
        "a cancelled send adds no history"
    );
    assert_eq!(r.handle(&Action::Cancel, &mut c), Handled::No);
    r.handle(&Action::RecastCancelSend, &mut c);
    assert_eq!(toasts(&c.take_requests()), ["Nothing is sending"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn history_navigation_and_the_fork_note() {
    let addr = origin().await;
    let (mut r, mut rx) = wired();
    send_to(&mut r, "/0", addr.port());
    let mut c = cx();
    // Nothing sent yet.
    r.handle(&Action::RecastHistoryPrev, &mut c);
    assert_eq!(toasts(&c.take_requests()), [NO_HISTORY]);
    for n in 1..=7 {
        // Each send edits the path first: `/0` → `/1` … so entries differ.
        let ui = match r.tabs.get_mut(&active(&r).id()) {
            Some(u) => u,
            None => panic!("ui"),
        };
        ui.request.set_cursor(6);
        r.handle(&named(Key::Backspace), &mut c);
        r.handle(&key(char::from(b'0' + n)), &mut c);
        r.handle(&Action::CastRequest, &mut c);
        settle(&mut r, &mut rx).await;
    }
    let tab = active(&r);
    assert_eq!(tab.history().len(), 7);
    assert_eq!(history_label(tab, active_ui(&r)).as_deref(), Some("7/7"));
    for _ in 0..4 {
        r.handle(&Action::RecastHistoryPrev, &mut c);
    }
    let tab = active(&r);
    assert_eq!(history_label(tab, active_ui(&r)).as_deref(), Some("3/7"));
    let shown = active_ui(&r).request.message().to_text_lossy().into_owned();
    assert!(shown.starts_with("GET /3 "), "{shown}");
    let resp = active_ui(&r)
        .response
        .message()
        .to_text_lossy()
        .into_owned();
    assert!(resp.ends_with("echo:/3"), "{resp}");
    // Stepping past either end says so.
    for _ in 0..2 {
        r.handle(&Action::RecastHistoryPrev, &mut c);
    }
    let mut c = cx();
    r.handle(&Action::RecastHistoryPrev, &mut c);
    assert_eq!(
        toasts(&c.take_requests()),
        ["This is the first request sent"]
    );
    for _ in 0..2 {
        r.handle(&Action::RecastHistoryNext, &mut c);
    }
    assert_eq!(
        history_label(active(&r), active_ui(&r)).as_deref(),
        Some("3/7")
    );
    // Editing entry 3 forks a draft from it; the entry is unchanged.
    r.handle(&named(Key::End), &mut c);
    r.handle(&key('!'), &mut c);
    let tab = active(&r);
    assert_eq!(tab.view(), HistoryView::Draft);
    assert_eq!(
        history_label(tab, active_ui(&r)).as_deref(),
        Some("draft (from 3/7)")
    );
    assert!(tab.history()[2].request.as_bytes().starts_with(b"GET /3 "));
    assert!(!tab.history()[2].request.as_bytes().ends_with(b"!"));
    assert!(active_ui(&r).edited);
    // Sending the fork clears the note and appends entry 8.
    r.handle(&Action::CastRequest, &mut c);
    settle(&mut r, &mut rx).await;
    assert_eq!(
        history_label(active(&r), active_ui(&r)).as_deref(),
        Some("8/8")
    );
    assert!(!active_ui(&r).edited);
}

/// Deferred re-highlighting after typing in a large body is driven by the
/// app timer: a deadline only while pending, and `tick` catches up.
#[test]
fn deferred_highlighting_is_ticked_by_the_app_timer() {
    let mut r = Recast::default();
    let body = format!("{{\"a\":\"{}\"}}", "x".repeat(300 * 1024));
    let raw =
        format!("POST / HTTP/1.1\r\nHost: a.test\r\nContent-Type: application/json\r\n\r\n{body}");
    let req = AppRequest::SendToRecast {
        request: HttpMessage::request(raw.into_bytes()),
        target: target(80),
    };
    r.receive(&req, &mut cx());
    let now = std::time::Instant::now();
    assert_eq!(r.deadline(), None, "idle: no timer");
    let len = active(&r).request().len();
    if let Some(ui) = r.tabs.get_mut(&active(&r).id()) {
        ui.request.set_cursor(len - 2);
    }
    r.handle(&key('x'), &mut cx());
    assert!(active_ui(&r).request.highlight_pending());
    assert!(r.deadline().is_some_and(|d| d >= now + TICK_EVERY));
    std::thread::sleep(Duration::from_millis(350));
    r.on_tick(std::time::Instant::now(), &mut cx());
    // (Typing paused long enough: the timer re-highlights and disarms.)
    assert!(!active_ui(&r).request.highlight_pending(), "re-highlighted");
    assert_eq!(r.deadline(), None);

    // The app's loop deadline includes it.
    let mut s = match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    };
    assert_eq!(s.next_deadline(), None);
    r.handle(&key('y'), &mut cx());
    s.tools[ToolId::Recast.index()] = Box::new(r);
    assert!(s.next_deadline().is_some());
    std::thread::sleep(Duration::from_millis(350));
    s.dirty = false;
    s.tick(std::time::Instant::now());
    assert!(s.dirty);
    assert_eq!(s.next_deadline(), None);
}

/// Holds the runtime's only blocking thread (build it with
/// `max_blocking_threads(1)`) until the returned sender drops, so editor
/// highlight jobs stay queued. Bounded, so a failing test cannot hang the
/// runtime's drop.
fn hold_blocking_pool(rt: &tokio::runtime::Runtime) -> std::sync::mpsc::Sender<()> {
    let (gate_tx, gate_rx) = std::sync::mpsc::channel::<()>();
    let (held_tx, held_rx) = std::sync::mpsc::channel::<()>();
    rt.spawn_blocking(move || {
        let _ = held_tx.send(());
        let _ = gate_rx.recv_timeout(Duration::from_secs(30));
    });
    if held_rx.recv().is_err() {
        panic!("gate task did not start");
    }
    gate_tx
}

fn settle_highlight(r: &mut Recast) {
    let limit = std::time::Instant::now() + Duration::from_secs(60);
    while let Some(due) = r.deadline() {
        assert!(std::time::Instant::now() < limit, "highlight never landed");
        std::thread::sleep(Duration::from_millis(5));
        r.on_tick(due.max(std::time::Instant::now()), &mut cx());
    }
}

/// QA C3 re-review: a large request opened by Send to Recast and a large
/// response arriving from the engine are highlighted in the background;
/// the timer used to be armed only by keystrokes, so both stayed
/// region-only until the user pressed a key.
#[test]
fn large_messages_arm_the_highlight_timer_without_a_keystroke() {
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .max_blocking_threads(1)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => panic!("{e}"),
    };
    let _g = rt.enter();
    let gate = hold_blocking_pool(&rt);
    let mut r = Recast::default();
    let body = format!("{{\"a\":\"{}\"}}", "x".repeat(300 * 1024));
    let raw =
        format!("POST / HTTP/1.1\r\nHost: a.test\r\nContent-Type: application/json\r\n\r\n{body}");
    let req = AppRequest::SendToRecast {
        request: HttpMessage::request(raw.into_bytes()),
        target: target(80),
    };
    r.receive(&req, &mut cx());
    assert!(active_ui(&r).request.highlight_pending());
    assert!(r.deadline().is_some(), "Send to Recast arms the timer");
    drop(gate);
    settle_highlight(&mut r);
    assert!(!active_ui(&r).request.highlight_pending());

    let gate = hold_blocking_pool(&rt);
    begin(&mut r);
    let response = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{body}");
    complete(&mut r, &response, 5);
    assert!(active_ui(&r).response.highlight_pending());
    assert!(
        r.deadline().is_some(),
        "a response from the engine arms the timer"
    );
    drop(gate);
    settle_highlight(&mut r);
    assert!(!active_ui(&r).response.highlight_pending());
}

#[test]
fn the_set_round_trips_through_serde_and_restores() {
    let mut r = Recast::default();
    send_to(&mut r, "/a", 80);
    r.handle(&Action::RecastNewTab, &mut cx());
    let json = match serde_json::to_string(r.set()) {
        Ok(j) => j,
        Err(e) => panic!("{e}"),
    };
    let set: RecastSet = match serde_json::from_str(&json) {
        Ok(s) => s,
        Err(e) => panic!("{e}"),
    };
    let mut back = Recast::default();
    back.restore(set);
    assert_eq!(back.set.len(), 2);
    assert_eq!(back.tabs.len(), 2);
    assert_eq!(back.set.active_index(), Some(1));
    back.handle(&Action::RecastTabPrev, &mut cx());
    assert_eq!(
        active_ui(&back).request.message().as_bytes(),
        request("/a").as_bytes()
    );
}

// ---- engine-backed (W1) ---------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sends_through_the_real_engine_and_records_a_recast_row() {
    use crate::engine::{notice, DataPaths, Engine, EngineOptions};
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    };
    let (tx, mut rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    let opts = EngineOptions {
        paths: Some(DataPaths::under(dir.path())),
        listen: SocketAddr::from(([127, 0, 0, 1], 0)),
        intercept_on_start: false,
        upstream_tls_verify: true,
        oracle: None,
        jobs: Default::default(),
        keychain: Default::default(),
        plugins_dir: None,
        data_dir: None,
        checks_dir: None,
        casts_dir: None,
        recipes_dir: None,
        vars_file: None,
        hooks_file: None,
        intrusive_checks: false,
        apprentice: Default::default(),
        example: None,
    };
    let engine = match Engine::start(opts, tx).await {
        Ok(e) => e,
        Err(e) => panic!("{e}"),
    };
    let mut state = match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    };
    state.attach_engine(engine.handle());
    let addr = origin().await;

    // Send to Recast from "another tool", go there, send.
    let mut r = Recast::default();
    send_to(&mut r, "/via-engine", addr.port());
    state.tools[ToolId::Recast.index()] = Box::new(r);
    state.apply(Action::SwitchToRecast);
    state.apply(Action::CastRequest);
    let sending = |s: &AppState| draw(s, 120, 40).contains(super::render::SENDING_GLYPH);
    assert!(sending(&state), "in flight");

    let deadline = tokio::time::Instant::now() + WAIT;
    while sending(&state) {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(n)) => state.handle_notice(n),
            Ok(None) => panic!("notice channel closed"),
            Err(_) => panic!("no Recast result"),
        }
    }
    let screen = draw(&state, 120, 40);
    assert!(screen.contains("echo:/via-engine"), "{screen}");
    assert!(screen.contains("200 OK"), "{screen}");
    // The context line's attempts: the one cast, answered.
    assert!(screen.contains("attempts 1 200"), "{screen}");

    let Some(store) = engine.handle().history().cloned() else {
        panic!("no history store");
    };
    let rows = match store
        .query(HistoryQuery {
            sources: vec![ToolSource::Recast],
            limit: 10,
            ..HistoryQuery::default()
        })
        .await
    {
        Ok(r) => r,
        Err(e) => panic!("{e}"),
    };
    assert_eq!(rows.len(), 1, "{rows:?}");
    engine.shutdown(Duration::from_secs(3)).await;
}

// ---- snapshots ------------------------------------------------------------

fn draw(state: &AppState, w: u16, h: u16) -> String {
    let mut term = match Terminal::new(TestBackend::new(w, h)) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    let mut hits = HitMap::new();
    if let Err(e) = term.draw(|f| hits = crate::ui::render(state, f)) {
        panic!("{e}");
    }
    screen_text(term.backend().buffer())
}

/// Draws just the Recast tool (no app around it) at `w`×`h`, with the
/// default keymap's legacy labels.
fn draw_tool(r: &Recast, w: u16, h: u16) -> String {
    draw_tool_in(r, w, h, crate::theme::Theme::dark())
}

/// [`draw_tool`] under the classic shell (framed panes). ST0.b:
/// classic-only, delete with the classic shell.
fn draw_tool_classic(r: &Recast, w: u16, h: u16) -> String {
    draw_tool_in(r, w, h, crate::testkit::classic_theme())
}

fn draw_tool_in(r: &Recast, w: u16, h: u16, theme: crate::theme::Theme) -> String {
    let km = match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let cx = super::super::RenderCx {
        theme: &theme,
        labels: crate::keymap::label::Labeler::new(&km, false, crate::config::KeyLabels::Physical),
        show_focus: true,
        values: no_values(),
        images: Default::default(),
        level: Default::default(),
        now: crate::tools::wall_now(),
        scope_enforced: true,
    };
    let mut term = match Terminal::new(TestBackend::new(w, h)) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    if let Err(e) = term.draw(|f| {
        let mut hits = HitMap::new();
        r.render(ToolId::Recast.tab(), f.area(), f, &mut hits, &cx);
    }) {
        panic!("{e}");
    }
    screen_text(term.backend().buffer())
}

fn no_values() -> super::super::Values<'static> {
    super::super::Values {
        listener: "",
        config_dir: "",
        proxy_status: "",
        cert_url: "",
        ca_path: "",
        proxy_down: None,
    }
}

fn screen_text(buf: &ratatui::buffer::Buffer) -> String {
    let mut out = String::new();
    for y in 0..buf.area.height {
        let mut skip = 0;
        for x in 0..buf.area.width {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let sym = buf[(x, y)].symbol();
            skip = unicode_width::UnicodeWidthStr::width(sym).saturating_sub(1);
            out.push_str(sym);
        }
        out.push('\n');
    }
    out
}

fn app_with(r: Recast) -> AppState {
    let mut s = match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    };
    s.tools[ToolId::Recast.index()] = Box::new(r);
    s.apply(Action::SwitchToRecast);
    s
}

/// Marks the active tab in flight through a real engine whose events are
/// never applied (the snapshot decides how the send ends).
fn begin(r: &mut Recast) {
    if r.engine.is_none() {
        r.engine = Some(RecastEngine::new(client()));
    }
    r.handle(&Action::CastRequest, &mut cx());
    assert!(active(r).is_sending());
}

/// Ends the active tab's send with `response` after `ms` milliseconds.
fn complete(r: &mut Recast, response: &str, ms: u64) {
    let tab = active(r);
    let (id, send) = match tab.sending() {
        Some(s) => (tab.id(), s),
        None => panic!("not sending"),
    };
    let mut item = HistoryItem::new(
        SystemTime::UNIX_EPOCH,
        tab.target().cloned().unwrap_or_else(|| target(80)),
        tab.request().clone(),
    );
    item.response = Some(HttpMessage::response(response.as_bytes().to_vec()));
    item.elapsed = Duration::from_millis(ms);
    let ev = RecastEvent::Completed {
        tab: id,
        send,
        summary: SendSummary {
            status: Some(200),
            response_len: response.len(),
            elapsed: item.elapsed,
            redirects: 0,
        },
        item: Box::new(item),
        history_ids: Vec::new(),
    };
    r.on_engine(&EngineNotice::Recast(Box::new(ev)), &mut cx());
}

fn fail(r: &mut Recast, error: &str, ms: u64) {
    let tab = active(r);
    let (id, send) = match tab.sending() {
        Some(s) => (tab.id(), s),
        None => panic!("not sending"),
    };
    let mut item = HistoryItem::new(SystemTime::UNIX_EPOCH, target(80), tab.request().clone());
    item.error = Some(error.to_owned());
    item.elapsed = Duration::from_millis(ms);
    let ev = RecastEvent::Failed {
        tab: id,
        send,
        error: error.to_owned(),
        timed_out: false,
        item: Box::new(item),
        history_ids: Vec::new(),
    };
    r.on_engine(&EngineNotice::Recast(Box::new(ev)), &mut cx());
}

const RESPONSE_BYTES: &str = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 27\r\n\r\n{\"ok\":true,\"user\":\"alice\"}";

fn one_tab() -> Recast {
    let mut r = Recast::default();
    let mut c = cx();
    let req = AppRequest::SendToRecast {
        request: HttpMessage::request(
            b"POST /api/login HTTP/1.1\r\nHost: shop.test\r\nContent-Type: application/json\r\nContent-Length: 27\r\nCookie: sid=abc123\r\n\r\n{\"user\":\"alice\",\"pass\":\"x\"}".to_vec(),
        ),
        target: Target::new(Scheme::Https, "shop.test", 443),
    };
    r.receive(&req, &mut c);
    r
}

/// E6: [`one_tab`] after a send answered with [`RESPONSE_BYTES`] (needs a
/// tokio runtime: the send goes through a real client).
pub(crate) fn tab_with_response() -> Recast {
    let mut r = one_tab();
    begin(&mut r);
    complete(&mut r, RESPONSE_BYTES, 87);
    r
}

/// Scry: two tabs, the first (`POST /api/login`) cast twice (`200` then
/// `404`), the second (`GET /other`) cast once (`500`) and active (needs a
/// tokio runtime).
pub(crate) fn tabs_for_scry() -> Recast {
    let mut r = one_tab();
    begin(&mut r);
    complete(&mut r, "HTTP/1.1 200 OK\r\nX: 1\r\n\r\nhello alice", 10);
    begin(&mut r);
    complete(
        &mut r,
        "HTTP/1.1 404 Not Found\r\nX: 1\r\n\r\nno alice here",
        10,
    );
    let req = AppRequest::SendToRecast {
        request: HttpMessage::request(b"GET /other HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec()),
        target: Target::new(Scheme::Https, "shop.test", 443),
    };
    r.receive(&req, &mut cx());
    begin(&mut r);
    complete(&mut r, "HTTP/1.1 500 Oops\r\nX: 2\r\n\r\nboom", 10);
    r
}

/// E6: [`tab_with_response`] with its response in the Render view,
/// showing `r` (needs a tokio runtime).
pub(crate) fn tab_rendering(r: std::sync::Arc<hexe_core::render::Rendered>) -> Recast {
    let mut rep = tab_with_response();
    let Some(msg) = rep.set.active().and_then(RecastTab::response).cloned() else {
        panic!("a response");
    };
    rep.render
        .show_for_test(&msg, crate::render_view::State::Ready(r));
    rep
}

#[test]
fn snapshot_empty_state() {
    let s = app_with(Recast::default());
    for (w, h) in [(80, 24), (120, 40)] {
        insta::assert_snapshot!(format!("recast_empty_{w}x{h}"), draw(&s, w, h));
    }
}

/// UX 1 (P0.3): an attempt both hooks and variables changed says both on
/// the request border, widest form that fits first.
#[tokio::test]
async fn snapshot_hooks_and_variables_both_applied() {
    // ST0.b: classic-only, delete with the classic shell (the framed borders' titles and caveats)
    let attempt = |hooks: &[&str]| {
        let mut r = one_tab();
        begin(&mut r);
        let written = active(&r).request().clone();
        let mut item = HistoryItem::new(SystemTime::UNIX_EPOCH, target(443), written.clone());
        item.response = Some(HttpMessage::response(RESPONSE_BYTES.as_bytes().to_vec()));
        item.hooks = hooks.iter().map(|h| (*h).to_owned()).collect();
        item.written = Some(written.clone());
        // The request between the variables and the hooks: kept only
        // when the variables changed it.
        item.unhooked = Some(written);
        complete_with(&mut r, item);
        r
    };
    let r = attempt(&["pentest"]);
    let widest = draw_tool_classic(&r, 200, 40);
    assert!(
        widest.contains("hook pentest + {{variables}} applied on cast · sent bytes in Logger"),
        "{widest}"
    );
    let wide = draw_tool_classic(&r, 120, 40);
    assert!(
        wide.contains("hook pentest + vars applied on cast"),
        "{wide}"
    );
    insta::assert_snapshot!("recast_hooks_and_vars_120x40", wide);
    insta::assert_snapshot!("recast_hooks_and_vars_80x24", draw_tool_classic(&r, 80, 24));
    let several = draw_tool_classic(&attempt(&["pentest", "a", "b"]), 200, 40);
    assert!(
        several.contains("pentest and 2 hooks + {{variables}} applied on cast"),
        "{several}"
    );
}

/// QA-2452 (lens shell): "hook X applied on cast" is on the request's own
/// rule, not only in the status line; it keeps the hook's id at 120
/// columns and narrows (never vanishes) at 80 and 60.
#[tokio::test]
async fn snapshot_hook_note_on_the_request_rule_at_three_widths() {
    let mut r = one_tab();
    begin(&mut r);
    let written = active(&r).request().clone();
    let mut item = HistoryItem::new(SystemTime::UNIX_EPOCH, target(443), written.clone());
    item.response = Some(HttpMessage::response(RESPONSE_BYTES.as_bytes().to_vec()));
    item.hooks = vec!["add-h".to_owned()];
    complete_with(&mut r, item);
    let mut s = app_with(r);
    let shell = crate::shell::Shell::Lens;
    s.theme_inputs.shell = shell;
    s.theme = std::mem::take(&mut s.theme).with_shell(shell);
    for (w, h, want) in [
        (120, 40, "hook add-h applied"),
        (80, 24, "hook applied"),
        (60, 16, "hook add-h applied"),
    ] {
        let screen = draw(&s, w, h);
        let rule = screen
            .lines()
            // The request's own rule: the one with its view switch.
            .find(|l| l.contains("brief  raw  hex"))
            .unwrap_or_default();
        assert!(rule.contains(want), "{w}x{h}: {rule}\n{screen}");
        insta::assert_snapshot!(format!("recast_hook_note_lens_{w}x{h}"), screen);
    }
}

/// A Recast tool whose shown attempt left `withheld` as typed for `why`
/// (`change` adjusts the attempt before it lands).
fn withheld_attempt(
    withheld: &[&str],
    why: Option<hexe_core::vars::WithheldWhy>,
    change: impl FnOnce(&mut HistoryItem),
) -> Recast {
    let mut r = one_tab();
    begin(&mut r);
    let written = active(&r).request().clone();
    let mut item = HistoryItem::new(SystemTime::UNIX_EPOCH, target(443), written);
    item.response = Some(HttpMessage::response(RESPONSE_BYTES.as_bytes().to_vec()));
    item.withheld = withheld.iter().map(|h| (*h).to_owned()).collect();
    item.withheld_why = why;
    change(&mut item);
    complete_with(&mut r, item);
    r
}

fn lens(r: Recast) -> AppState {
    let mut s = app_with(r);
    let shell = crate::shell::Shell::Lens;
    s.theme_inputs.shell = shell;
    s.theme = std::mem::take(&mut s.theme).with_shell(shell);
    s
}

/// QA-2431: a cast that left `{{name}}`s as typed says so on the request
/// border (classic) and the request rule (lens), widest form that fits
/// first, `and N more` for several, with the reason the attempt recorded
/// (never today's scope). Lens: the rule is half the width, so at 60
/// columns it shows at least `! vars not filled · scope`, and what to do is
/// in the status line while the request pane has the focus.
#[tokio::test]
async fn snapshot_withheld_variables_note_at_three_widths() {
    use hexe_core::vars::WithheldWhy as W;
    let attempt = |withheld: &[&str], why| withheld_attempt(withheld, why, |_| {});
    let r = attempt(&["token"], Some(W::HostOutOfScope));
    // ST0.b: classic-only, delete with the classic shell (the framed halves).
    let classic = draw_tool_classic(&r, 120, 40);
    assert!(
        classic.contains("! {{token}} not filled · host not in scope"),
        "{classic}"
    );
    insta::assert_snapshot!("recast_withheld_vars_120x40", classic);
    for (why, says) in [
        (
            Some(W::NoScopeRule),
            "! {{token}} not filled · no scope rule",
        ),
        (
            Some(W::RequestOutOfScope),
            "! {{token}} not filled · request not in scope",
        ),
        (
            Some(W::OtherOrigin),
            "! {{token}} not filled · not this origin",
        ),
        // An attempt recorded before the reason was kept.
        (None, "! {{token}} not filled "),
    ] {
        let screen = draw_tool_classic(&attempt(&["token"], why), 120, 40);
        assert!(screen.contains(says), "{why:?}: {screen}");
    }
    let three = attempt(&["token", "base", "ua"], Some(W::NoScopeRule));
    let several = draw_tool_classic(&three, 160, 40);
    assert!(
        several.contains("! {{token}} and 2 more not filled · no scope rule"),
        "{several}"
    );
    // Narrower, the reason goes first, the names stay.
    let several = draw_tool_classic(&three, 120, 40);
    assert!(
        several.contains("! {{token}} and 2 more not filled "),
        "{several}"
    );
    let s = lens(r);
    let mut statuses = Vec::new();
    for (w, h, rule_says) in [
        (120, 40, "! {{token}} not filled"),
        (80, 24, "vars not filled"),
        (60, 16, "! {{token}} not filled"),
    ] {
        let screen = draw(&s, w, h);
        let rule = screen
            .lines()
            .find(|l| l.contains("brief  raw  hex"))
            .unwrap_or_default();
        assert!(rule.contains(rule_says), "{w}x{h}: {rule}\n{screen}");
        let status = screen.lines().last().unwrap_or_default().to_owned();
        // Never cut mid-word: a form is whole or it is not there.
        assert!(!status.contains("not fil…"), "{w}x{h}: {status}");
        statuses.push(format!("{w}: {status}"));
        insta::assert_snapshot!(format!("recast_withheld_vars_lens_{w}x{h}"), screen);
    }
    // Wide enough, the status line says the whole sentence; at 120 columns
    // a shorter whole form.
    let wide = draw(&s, 200, 50);
    statuses.push(format!("200: {}", wide.lines().last().unwrap_or_default()));
    let all = statuses.join("\n");
    assert!(
        wide.contains(
            "{{token}} not filled: add a scope include rule, or move it to a [target] table"
        ),
        "{all}"
    );
    // UX-02-03: beside the fixed anchor cluster 120 columns keep the
    // shortest whole form.
    assert!(statuses[0].contains("{{token}} not filled"), "{all}");
}

/// The withheld note comes first and the attempt's other note is kept: a
/// cast that was both downgraded and withheld shows both when they fit,
/// `· +1 note` when they do not.
#[tokio::test]
async fn snapshot_a_downgraded_and_withheld_cast_keeps_both_notes() {
    // ST0.b: classic-only, delete with the classic shell (the framed borders' titles and caveats)
    use hexe_core::vars::WithheldWhy as W;
    let r = withheld_attempt(&["token"], Some(W::HostOutOfScope), |i| {
        i.downgraded_h2 = true;
    });
    let wide = draw_tool_classic(&r, 160, 40);
    assert!(
        wide.contains("! {{token}} not filled · host not in scope · sent as HTTP/1.1"),
        "{wide}"
    );
    insta::assert_snapshot!("recast_withheld_and_downgraded_160x40", wide);
    let narrow = draw_tool_classic(&r, 100, 40);
    assert!(narrow.contains("not filled"), "{narrow}");
    assert!(
        narrow.contains("· +1 note") || narrow.contains("· sent as HTTP/1.1"),
        "{narrow}"
    );
    // A hook, and filled variables, are kept the same way.
    let hooked = withheld_attempt(&["token"], Some(W::NoScopeRule), |i| {
        i.hooks = vec!["auth".to_owned()];
        i.written = Some(i.request.clone());
    });
    let screen = draw_tool_classic(&hooked, 160, 40);
    assert!(
        screen.contains("! {{token}} not filled · no scope rule · hook auth applied"),
        "{screen}"
    );
    let filled = withheld_attempt(&["token"], Some(W::NoScopeRule), |i| {
        i.written = Some(i.request.clone());
    });
    let screen = draw_tool_classic(&filled, 160, 40);
    assert!(
        screen.contains("! {{token}} not filled · no scope rule · vars applied"),
        "{screen}"
    );
}

/// Mouse parity: the withheld note is a click target that runs
/// `vars.show`, in the classic border and on the lens rule (the note, or
/// the title that says it when no note fits).
#[tokio::test]
async fn the_withheld_note_is_a_click_target_for_variables() {
    use hexe_core::vars::WithheldWhy as W;
    let hit_at = |s: &AppState, w: u16, h: u16, needle: &str| {
        let mut term = match Terminal::new(TestBackend::new(w, h)) {
            Ok(t) => t,
            Err(e) => panic!("{e}"),
        };
        let mut hits = HitMap::new();
        if let Err(e) = term.draw(|f| hits = crate::ui::render(s, f)) {
            panic!("{e}");
        }
        let screen = screen_text(term.backend().buffer());
        let (y, line) = screen
            .lines()
            .enumerate()
            .find(|(_, l)| l.contains(needle))
            .unwrap_or_else(|| panic!("{w}x{h}: no `{needle}`:\n{screen}"));
        let at = line.find(needle).unwrap_or_default();
        let x = crate::ui::width(&line[..at]) + 2;
        hits.hit(x, u16::try_from(y).unwrap_or(0)).cloned()
    };
    let want = Some(HitTarget::Button(Box::new(Action::VarsShow)));
    let classic = app_with(withheld_attempt(
        &["token"],
        Some(W::HostOutOfScope),
        |_| {},
    ));
    assert_eq!(
        hit_at(&classic, 120, 40, "! {{token}} not filled"),
        want,
        "classic border"
    );
    let s = lens(withheld_attempt(
        &["token"],
        Some(W::HostOutOfScope),
        |_| {},
    ));
    assert_eq!(
        hit_at(&s, 120, 40, "! {{token}} not filled"),
        want,
        "lens rule note"
    );
    assert_eq!(hit_at(&s, 80, 24, "vars not filled"), want, "lens title");
    assert_eq!(
        hit_at(&s, 60, 16, "! {{token}} not filled"),
        want,
        "lens 60 columns"
    );
    // No withheld name: no such target.
    let plain = lens(withheld_attempt(&[], None, |_| {}));
    let mut term = match Terminal::new(TestBackend::new(120, 40)) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    let mut hits = HitMap::new();
    if let Err(e) = term.draw(|f| hits = crate::ui::render(&plain, f)) {
        panic!("{e}");
    }
    let any = (0..120).any(|x| {
        (0..40).any(|y| hits.hit(x, y) == Some(&HitTarget::Button(Box::new(Action::VarsShow))))
    });
    assert!(!any);
}

#[test]
fn withheld_notes_fit_and_escape_the_name() {
    use hexe_core::vars::WithheldWhy as W;
    let caveats = super::render::withheld_caveats;
    let forms = caveats(&["a\u{202e}b".to_owned()], Some(W::NoScopeRule)).unwrap();
    assert!(!forms.iter().any(|f| f.contains('\u{202e}')), "{forms:?}");
    let long = "n".repeat(64);
    let forms = caveats(&[long.clone(), "x".to_owned()], Some(W::RequestOutOfScope)).unwrap();
    assert!(forms[0].contains("and 1 more"), "{forms:?}");
    // The name is cut (20 cells), so every form stays short.
    assert!(forms.iter().all(|f| crate::ui::width(f) <= 72), "{forms:?}");
    assert_eq!(
        forms.last().map(String::as_str),
        Some("! vars not filled · scope")
    );
    // The lens rule at 60 columns has room for the shortest form.
    assert!(crate::ui::width("! vars not filled · scope") <= 26);
    let other = caveats(&["t".to_owned()], Some(W::OtherOrigin)).unwrap();
    assert_eq!(
        other.last().map(String::as_str),
        Some("! vars not filled · [target]")
    );
    assert!(caveats(&[], None).is_none());
    // The status line's forms: the short one fits 80 columns, none is cut.
    let detail = super::render::withheld_detail(&["token".to_owned()], Some(W::HostOutOfScope));
    assert_eq!(
        detail[0],
        "{{token}} not filled: add a scope include rule, or move it to a [target] table"
    );
    assert_eq!(
        detail[1],
        "{{token}} not filled · add a scope rule or a [target] table"
    );
    assert!(crate::ui::width(&detail[1]) <= 80);
    let detail = super::render::withheld_detail(&[long, "x".to_owned()], Some(W::NoScopeRule));
    assert!(detail[0].contains("move them to"), "{detail:?}");
    assert!(super::render::withheld_detail(&[], None).is_empty());
}

#[tokio::test]
async fn snapshot_one_tab_with_a_response() {
    let mut r = one_tab();
    begin(&mut r);
    complete(&mut r, RESPONSE_BYTES, 87);
    let s = app_with(r);
    insta::assert_snapshot!("recast_response_120x40", draw(&s, 120, 40));
    insta::assert_snapshot!("recast_response_80x24", draw(&s, 80, 24));
    let stacked = draw(&s, 79, 24);
    insta::assert_snapshot!("recast_response_stacked_79x24", stacked);
}

/// Resizable split panes: the request/response split at a non-default ratio
/// (request pane wider) and after a split-orientation toggle (stacked).
#[tokio::test]
async fn snapshot_resized_split_and_toggle() {
    let mut r = one_tab();
    begin(&mut r);
    complete(&mut r, RESPONSE_BYTES, 87);
    assert!(r.panes.set_ratio(&[70, 30]), "two panes");
    insta::assert_snapshot!("recast_resized_70_30_120x40", draw_tool(&r, 120, 40));
    r.panes.toggle_orientation();
    insta::assert_snapshot!("recast_toggled_rows_120x40", draw_tool(&r, 120, 40));
}

/// UX R2 request 5: before any response, Alt+R in Recast says how to
/// get one.
#[test]
fn render_before_a_response_names_the_cast_key() {
    let mut s = app_with(one_tab());
    s.apply(Action::Render(crate::render_view::RenderCmd::Toggle));
    let screen = draw(&s, 120, 40);
    assert!(
        screen.contains("No response here to render ·") && screen.contains("casts"),
        "{screen}"
    );
}

/// UX R2 requests 2 and 4: Render in Recast with two notices at 80×24
/// (each its own row; the status keeps whole parts), and a stacked 60×16
/// Failed state.
#[tokio::test]
async fn snapshot_render_notices_and_failed() {
    use crate::render_view::{two_notices, State};
    let mut r = one_tab();
    begin(&mut r);
    complete(&mut r, RESPONSE_BYTES, 87);
    let Some(msg) = r.set.active().and_then(RecastTab::response).cloned() else {
        panic!("a response");
    };
    r.render
        .show_for_test(&msg, State::Ready(std::sync::Arc::new(two_notices())));
    let s = app_with(r);
    let screen = draw(&s, 80, 24);
    assert!(screen.contains("⚠ Content-Type says"), "{screen}");
    assert!(!screen.contains("B…"), "status cut mid-part: {screen}");
    insta::assert_snapshot!("recast_render_notices_80x24", screen);

    let mut r = one_tab();
    begin(&mut r);
    complete(&mut r, RESPONSE_BYTES, 87);
    let Some(msg) = r.set.active().and_then(RecastTab::response).cloned() else {
        panic!("a response");
    };
    r.render.show_for_test(
        &msg,
        State::Failed(hexe_core::render::RenderFailure {
            category: Some(hexe_core::render::Category::Html),
            message: "render timed out after 10 s".into(),
            alternatives: vec![(hexe_core::render::TEXT_ID, "Decoded body")],
            renderer: None,
        }),
    );
    let s = app_with(r);
    let screen = draw(&s, 60, 16);
    assert!(screen.contains("timed out"), "{screen}");
    insta::assert_snapshot!("recast_render_failed_stacked_60x16", screen);
}

/// A Recast tab whose response shows `picture` in the Render view.
fn picture_tab(picture: crate::render_view::State) -> Recast {
    let mut r = one_tab();
    begin(&mut r);
    complete(&mut r, RESPONSE_BYTES, 87);
    let Some(msg) = r.set.active().and_then(RecastTab::response).cloned() else {
        panic!("a response");
    };
    r.render.show_for_test(&msg, picture);
    r
}

fn png_640() -> crate::render_view::State {
    crate::render_view::State::Ready(std::sync::Arc::new(crate::render_view::picture_render(
        640, 480,
    )))
}

/// The app at `w × h` with its pictures encoded (what the encode jobs do)
/// and drawn again.
fn picture_app(state: AppState, w: u16, h: u16) -> App {
    let mut app = App::with_state(state, w, h);
    app.settle();
    let hits = app.hits().clone();
    crate::render_view::image::encode_all(&mut app.state.images, &hits);
    app.state.dirty = true;
    app.settle();
    assert!(
        app.hits().images().iter().all(|p| p.ready),
        "{:?}",
        app.hits().images()
    );
    app
}

/// UX R3 request 7: a 640×480 PNG in half blocks inside the real
/// Recast frame: side by side at 80×24, stacked at 60×16, and a 16×16
/// favicon at 200×60.
#[tokio::test]
async fn snapshot_render_pictures_in_the_recast() {
    let app = picture_app(app_with(picture_tab(png_640())), 80, 24);
    let screen = app.screen();
    assert!(screen.contains("PNG · 640 × 480 px"), "{screen}");
    assert!(screen.contains('▀'), "{screen}");
    insta::assert_snapshot!("recast_render_picture_80x24", screen);

    let app = picture_app(app_with(picture_tab(png_640())), 60, 16);
    insta::assert_snapshot!("recast_render_picture_stacked_60x16", app.screen());

    let favicon = crate::render_view::State::Ready(std::sync::Arc::new(
        crate::render_view::picture_render(16, 16),
    ));
    let app = picture_app(app_with(picture_tab(favicon)), 200, 60);
    let screen = app.screen();
    assert!(
        screen.contains("PNG · 16 × 16 px · builtin · halfblocks ▸"),
        "{screen}"
    );
    insta::assert_snapshot!("recast_render_favicon_200x60", screen);
}

/// Audit D5: with the command palette open, the picture's half blocks
/// outside the palette's box are dimmed in both halves (the two halves of
/// a cell stay as close as they were: no alternate dark rows), and the
/// picture loses its pixels only when the box touches it.
#[tokio::test]
async fn the_palette_dims_a_picture_evenly() {
    use crate::hit::HitTarget;
    use ratatui::layout::Position;
    for (w, h) in [(80, 24), (200, 60)] {
        let mut app = picture_app(app_with(picture_tab(png_640())), w, h);
        let rect = app.hits().images()[0].rect;
        let mut before = Vec::new();
        for y in rect.top()..rect.bottom() {
            for x in rect.left()..rect.right() {
                let c = &app.buffer()[(x, y)];
                assert_eq!(c.symbol(), "▀");
                before.push((Position::new(x, y), c.fg, c.bg));
            }
        }
        app.act(Action::CommandPalette);
        app.settle();
        let mut hits = app.hits().clone();
        let palette = hits
            .regions()
            .iter()
            .find(|(_, t)| *t == HitTarget::Overlay)
            .map(|(r, _)| *r)
            .expect("the palette's box");
        // How far apart two colours are (the largest channel difference).
        let apart = |a: ratatui::style::Color, b: ratatui::style::Color| {
            let a = crate::render_view::image::rgb_of(a, false);
            let b = crate::render_view::image::rgb_of(b, false);
            (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap_or(0)
        };
        let (mut seen, mut dimmed) = (0, 0);
        for (at, fg, bg) in before {
            if palette.contains(at) {
                continue;
            }
            let c = &app.buffer()[(at.x, at.y)];
            assert_eq!(c.symbol(), "▀", "{at:?}");
            seen += 1;
            // Striped is: the top half grey, the bottom half still bright.
            assert!(
                apart(c.fg, c.bg) <= apart(fg, bg).saturating_add(2),
                "{w}×{h} {at:?}: {:?}/{:?} was {fg:?}/{bg:?}",
                c.fg,
                c.bg
            );
            if apart(c.fg, fg) > 20 && apart(c.bg, bg) > 20 {
                dimmed += 1;
            }
        }
        assert!(seen > 0, "{w}×{h}: the palette hides the whole picture");
        assert!(dimmed * 2 > seen, "{w}×{h}: {dimmed} of {seen} dimmed");
        // The frame's pictures settle against the palette's box.
        crate::app::settle_pictures(&mut hits, app.buffer(), &app.state.images);
        let p = &hits.images()[0];
        assert_eq!(p.occluded, palette.intersects(p.rect), "{w}×{h}");
    }
}

/// UX R3 request 7: the picture at 100×30 in 16 colours and without
/// colour, styled, so the shading can be reviewed in place.
#[tokio::test]
async fn snapshot_render_picture_low_colour() {
    use crate::testkit::style::{styled_text, trace_theme_at};
    use crate::theme::Depth;
    for (depth, name) in [
        (Depth::C16, "recast_render_picture_c16_100x30_styled"),
        (Depth::None, "recast_render_picture_no_colour_100x30_styled"),
    ] {
        let mut s = app_with(picture_tab(png_640()));
        s.theme = trace_theme_at(depth);
        let app = picture_app(s, 100, 30);
        insta::assert_snapshot!(name, styled_text(app.buffer()));
    }
}

/// H3 UX #4: Send response to Scry takes the tab's response from any
/// pane; before a send it says to send first.
#[tokio::test]
async fn send_response_to_scry_takes_the_tabs_response() {
    use crate::tools::ComparePart;
    let mut r = one_tab();
    assert_eq!(r.compare_source(ComparePart::Response), None);
    assert_eq!(
        r.no_response_toast(),
        "No response yet · send the request first"
    );
    begin(&mut r);
    complete(&mut r, RESPONSE_BYTES, 87);
    r.panes.set_focus(REQUEST);
    let src = r.compare_source(ComparePart::Response);
    let id = active(&r).id().0;
    assert_eq!(
        src.as_ref().map(|s| s.label.clone()),
        Some(format!("Recast #{id} › Response"))
    );
    assert_eq!(
        src.map(|s| s.bytes.as_bytes().to_vec()),
        Some(RESPONSE_BYTES.as_bytes().to_vec())
    );
    // The request side is the focused editor's (the app's fallback).
    assert_eq!(r.compare_source(ComparePart::Request), None);
}

/// Style-aware (A8, QA A4 #7): the Recast with a response, by theme
/// token (focused request editor, status colour, tab strip).
#[tokio::test]
async fn styled_recast_with_a_response() {
    let mut r = one_tab();
    begin(&mut r);
    complete(&mut r, RESPONSE_BYTES, 87);
    let mut app = App::with_state(app_with(r), 100, 30);
    app.settle();
    assert_styled!(app, "recast_response");
}

/// A6: the Recast in 16 colours (traced tokens, reverse states) and with
/// no colour at all (modifiers only); the editor's syntax keeps its
/// bold/underline, the active tab is bold and underlined.
#[tokio::test]
async fn styled_recast_low_colour() {
    use crate::theme::{Depth, Theme, Variant};
    let mut r = one_tab();
    begin(&mut r);
    complete(&mut r, RESPONSE_BYTES, 87);
    let mut app = App::with_state(app_with(r), 100, 30);
    app.settle();
    insta::assert_snapshot!("recast_response_100x30_c16", app.styled_at(Depth::C16));
    insta::assert_snapshot!(
        "recast_response_100x30_no_color",
        app.styled_with(Theme::builtin(Variant::Light, Depth::None))
    );
}

#[tokio::test]
async fn snapshot_in_flight() {
    let mut r = one_tab();
    begin(&mut r);
    let s = app_with(r);
    let screen = draw(&s, 120, 40);
    assert!(screen.contains("Sending · Esc cancels"), "{screen}");
    insta::assert_snapshot!("recast_in_flight_120x40", screen);
}

#[tokio::test]
async fn snapshot_error() {
    let mut r = one_tab();
    begin(&mut r);
    fail(
        &mut r,
        "could not connect to shop.test:443: Connection refused",
        12,
    );
    let s = app_with(r);
    insta::assert_snapshot!("recast_error_120x40", draw(&s, 120, 40));
}

#[tokio::test]
async fn snapshot_history_title() {
    // ST0.b: classic-only, delete with the classic shell (the request title's `3/7`; the lens shows the attempts on the context line)
    let mut r = one_tab();
    for n in 0..7 {
        begin(&mut r);
        complete(&mut r, RESPONSE_BYTES, 80 + n);
    }
    for _ in 0..4 {
        r.handle(&Action::RecastHistoryPrev, &mut cx());
    }
    let s = app_with(r);
    let screen = draw(&crate::testkit::classic_state(s), 120, 40);
    assert!(screen.contains("Request · 3/7"), "{screen}");
    insta::assert_snapshot!("recast_history_3_of_7_120x40", screen);
}

#[test]
fn snapshot_tab_strip_overflow() {
    // ST0.b: classic-only, delete with the classic shell (the tab strip)
    let mut r = Recast::default();
    for n in 0..15 {
        send_to(&mut r, &format!("/page/{n}"), 80);
    }
    r.handle(&Action::RecastSelectTab(7), &mut cx());
    let s = crate::testkit::classic_state(app_with(r));
    let screen = draw(&s, 120, 40);
    let strip = screen.lines().nth(1).unwrap_or_default().to_owned();
    assert!(strip.starts_with("‹ "), "{strip}");
    assert!(strip.contains(" 8 GET /page/7 "), "{strip}");
    assert!(strip.contains(" › + "), "{strip}");
    insta::assert_snapshot!("recast_tab_overflow_120x40", screen);
    insta::assert_snapshot!("recast_tab_overflow_80x24", draw(&s, 80, 24));
}

#[test]
fn snapshot_dialogs() {
    let mut r = one_tab();
    let mut c = cx();
    r.handle(&named(Key::End), &mut c);
    r.handle(&key('!'), &mut c);
    let mut s = app_with(r);
    s.apply(Action::RecastCloseTab);
    let screen = draw(&s, 80, 24);
    assert!(screen.contains("[ Close tab ]"), "{screen}");
    insta::assert_snapshot!("recast_confirm_close_80x24", screen);
    s.apply(Action::Cancel);
    s.apply(Action::RecastRenameTab);
    insta::assert_snapshot!("recast_rename_80x24", draw(&s, 80, 24));
}

/// Clicks reach the strip, the `+`, the target bar and the panes through
/// the hit map (the same Action path as the keyboard).
#[test]
fn mouse_hits_resolve_to_recast_actions() {
    let mut r = Recast::default();
    send_to(&mut r, "/a", 80);
    send_to(&mut r, "/b", 80);
    let s = app_with(r);
    let mut term = match Terminal::new(TestBackend::new(120, 40)) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    let mut hits = HitMap::new();
    if let Err(e) = term.draw(|f| hits = crate::ui::render(&s, f)) {
        panic!("{e}");
    }
    let shown = |want: HitTarget| hits.regions().iter().any(|(_, t)| *t == want);
    let button = |a: Action| HitTarget::Button(Box::new(a));
    // Labels: press selects, double click renames, middle click closes.
    assert!(shown(HitTarget::Label {
        press: Box::new(Action::RecastSelectTab(0)),
        double: Box::new(Action::RecastRenameTab),
        middle: Box::new(Action::RecastCloseTabAt(0)),
    }));
    // The action bar's `[ + New ]`, the target and the request pane.
    assert!(shown(button(Action::RecastNewTab)));
    assert!(shown(button(Action::RecastEditTarget)));
    assert!(shown(HitTarget::Pane {
        tool: ToolId::Recast.tab(),
        pane: REQUEST
    }));
}

// ---- QA (D-UI review) -----------------------------------------------------

/// Characters that must never reach the terminal raw: ESC, a C1 control,
/// bidi override and a zero-width space.
const HOSTILE: [char; 4] = ['\u{1b}', '\u{9b}', '\u{202e}', '\u{200b}'];

fn assert_clean(screen: &str) {
    for c in HOSTILE {
        assert!(!screen.contains(c), "{c:?} drawn raw:\n{screen}");
    }
}

/// The action the real keymap gives an unmodified `k` in `s`'s focus.
fn keymap_action(s: &AppState, mods: Mods, k: Key) -> Action {
    let chord = KeyChord::new(mods, k);
    s.keymap
        .lookup(&s.chain(), &chord)
        .cloned()
        .unwrap_or(Action::Key(chord))
}

/// Renamed titles (and titles from a project file, which skip the rename
/// input) and hostile request paths are drawn escaped in the strip and the
/// close dialog.
#[test]
fn hostile_tab_titles_render_escaped() {
    let mut r = Recast::default();
    let req = AppRequest::SendToRecast {
        request: HttpMessage::request(
            b"GET /\xe2\x80\xaeevil\xe2\x80\x8b HTTP/1.1\r\nHost: a.test\r\n\r\n".to_vec(),
        ),
        target: target(80),
    };
    r.receive(&req, &mut cx());
    send_to(&mut r, "/b", 80);
    // A project file can carry anything as a title.
    r.set.rename(
        TabId(2),
        Some("x\u{1b}[31mred\u{9b}2J\u{202e}gnp\u{200b}".into()),
    );
    let screen = draw(&app_with(r), 120, 40);
    assert_clean(&screen);
    let strip = screen.lines().nth(1).unwrap_or_default();
    assert!(strip.contains("GET /·evil·"), "{strip}");
    assert!(strip.contains("x·[31mred·2J·gnp·"), "{strip}");

    // The close confirmation.
    let mut r = Recast::default();
    send_to(&mut r, "/a", 80);
    r.set.rename(TabId(1), Some("t\u{202e}\u{200b}".into()));
    r.handle(&key('x'), &mut cx());
    let mut c = cx();
    r.handle(&Action::RecastCloseTab, &mut c);
    match c.take_requests().as_slice() {
        [AppRequest::Confirm(d)] => assert_eq!(d.message[1], "t··"),
        other => panic!("{other:?}"),
    }
}

/// Engine errors (server-influenced: redirect targets, protocol errors) are
/// drawn escaped in the response pane and the failure toast.
#[tokio::test]
async fn hostile_engine_errors_render_escaped() {
    let mut r = one_tab();
    begin(&mut r);
    let tab = active(&r);
    let (id, send) = (tab.id(), tab.sending().unwrap_or(SendId(0)));
    let error = "following redirect to https://\u{202e}moc.evil\u{1b}[2J: refused";
    let mut item = HistoryItem::new(SystemTime::UNIX_EPOCH, target(80), tab.request().clone());
    item.error = Some(error.into());
    let ev = RecastEvent::Failed {
        tab: id,
        send,
        error: error.into(),
        timed_out: false,
        item: Box::new(item),
        history_ids: Vec::new(),
    };
    // Another tab is shown, so the failure is toasted too.
    send_to(&mut r, "/other", 80);
    let mut c = cx();
    r.on_engine(&EngineNotice::Recast(Box::new(ev)), &mut c);
    let said = toasts(&c.take_requests());
    assert_eq!(said.len(), 1, "{said:?}");
    for ch in HOSTILE {
        assert!(!said[0].contains(ch), "{said:?}");
    }
    r.handle(&Action::RecastSelectTab(0), &mut cx());
    let screen = draw(&app_with(r), 120, 40);
    assert_clean(&screen);
    assert!(screen.contains("·moc.evil·[2J"), "{screen}");
}

/// The target bar draws a hostile (pasted) host escaped.
#[test]
fn hostile_target_host_renders_escaped() {
    let mut r = Recast::default();
    let req = AppRequest::SendToRecast {
        request: request("/"),
        target: Target::new(Scheme::Https, "a\u{202e}b\u{9b}c", 443),
    };
    r.receive(&req, &mut cx());
    let screen = draw(&app_with(r), 120, 40);
    assert_clean(&screen);
    assert!(screen.contains("https://a·b·c:443"), "{screen}");
}

/// `display_text` stays linear on megabytes of zero-width characters (a
/// plain `ellipsize` of them is quadratic) and never exceeds its width.
#[test]
fn display_text_is_bounded_on_huge_input() {
    let huge = format!("a{}{}", "\u{200b}".repeat(5_000_000), "b".repeat(100));
    let start = crate::testkit::cpu::Work::start();
    let out = display_text(&huge, TOAST_CELLS);
    assert!(start.cpu() < Duration::from_secs(1), "{:?}", start.cpu());
    assert!(crate::ui::width(&out) <= TOAST_CELLS, "{out}");
    assert!(out.starts_with("a··"), "{out}");
    assert_eq!(display_text("short", 48), "short");
    assert_eq!(display_text("", 0), "");
}

/// A hostile 5 MB curl paste: bounded time, nothing sent, a short, clean
/// toast that keeps the warning count.
#[test]
fn hostile_five_megabyte_curl_paste() {
    let junk = format!(
        "curl http://a.test/ --{} --x-{} --zz",
        "\u{200b}".repeat(2_500_000),
        "y".repeat(2_500_000)
    );
    let mut r = Recast::default();
    let mut c = cx();
    let start = crate::testkit::cpu::Work::start();
    assert_eq!(r.handle(&Action::Paste(junk), &mut c), Handled::Yes);
    assert!(start.cpu() < Duration::from_secs(20), "{:?}", start.cpu());
    assert_eq!(r.set.len(), 1);
    assert!(!active(&r).is_sending(), "rule 9");
    let said = toasts(&c.take_requests());
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("(+2 more) "), "{said:?}");
    assert!(crate::ui::width(&said[0]) <= TOAST_CELLS, "{said:?}");
    for ch in HOSTILE {
        assert!(!said[0].contains(ch), "{said:?}");
    }
    // The strip and target bar still draw.
    let screen = draw(&app_with(r), 80, 24);
    assert!(screen.contains("http://a.test:80"), "{screen}");
}

/// A paste without a target always opens the target bar (a warning used
/// to take its place); a raw paste into a tab that keeps its own target
/// does not ask for one.
#[test]
fn smart_paste_asks_for_a_missing_target_even_with_warnings() {
    let mut r = Recast::default();
    let mut c = cx();
    r.handle(&Action::Paste("GET /x HTTP/1.1\r\n\r\n".into()), &mut c);
    assert!(active(&r).target().is_none());
    assert!(r.target_edit.is_some(), "the target bar opens");
    assert!(!active(&r).is_sending());

    // Target set by hand, raw paste without Host: kept, no prompt.
    let mut r = Recast::default();
    r.handle(&Action::RecastNewTab, &mut c);
    r.handle(&Action::RecastEditTarget, &mut c);
    for _ in 0..10 {
        r.handle(&named(Key::Backspace), &mut c);
    }
    r.handle(&Action::Paste("http://127.0.0.1:9000".into()), &mut c);
    r.handle(&named(Key::Enter), &mut c);
    let mut c = cx();
    r.handle(&Action::Paste("GET /y HTTP/1.1\r\n\r\n".into()), &mut c);
    assert_eq!(active(&r).target(), Some(&target(9000)));
    assert!(r.target_edit.is_none(), "{:?}", toasts(&c.take_requests()));
}

/// Target bar: IPv6 literals, the port range and junk.
#[test]
fn target_bar_ipv6_ports_and_junk() {
    let t = |s: &str| parse_target(s).map(|t| super::input::target_label(&t));
    assert_eq!(t("[::1]").as_deref(), Ok("https://[::1]:443"));
    assert_eq!(t("http://[::1]").as_deref(), Ok("http://[::1]:80"));
    assert_eq!(
        t("[2001:db8::1]:65535").as_deref(),
        Ok("http://[2001:db8::1]:65535")
    );
    assert_eq!(t("a.test:1").as_deref(), Ok("http://a.test:1"));
    assert_eq!(
        t("https://u:p@a.test/x").as_deref(),
        Ok("https://a.test:443")
    );
    for bad in [
        "::1",
        "[::1",
        "[::1]x",
        "[]",
        "a.test:65536",
        "a.test:-1",
        "a.test:",
        "a.test:8x",
        "http://",
        "https://a\tb",
        "javascript:alert(1)",
    ] {
        assert!(parse_target(bad).is_err(), "{bad}");
    }
    // Pasted into the bar: a control character never gets in.
    let mut r = Recast::default();
    let mut c = cx();
    r.handle(&Action::RecastNewTab, &mut c);
    r.handle(&Action::RecastEditTarget, &mut c);
    r.handle(&Action::Paste("\u{1b}[2Jhttps://".into()), &mut c);
    assert!(r
        .target_edit
        .as_ref()
        .is_some_and(|i| !i.text().contains('\u{1b}')));
}

/// Closing a tab mid-send cancels it; the late result is dropped silently
/// and a tab opened since never picks it up. Duplicating an in-flight tab
/// gives an idle copy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_a_tab_mid_send_drops_its_result() {
    let (addr, _hole) = black_hole().await;
    let (mut r, mut rx) = wired();
    send_to(&mut r, "/slow", addr.port());
    let mut c = cx();
    r.handle(&Action::CastRequest, &mut c);
    assert!(active(&r).is_sending());
    r.handle(&Action::RecastDuplicateTab, &mut c);
    assert!(!active(&r).is_sending(), "the copy is not in flight");
    r.handle(&Action::RecastTabPrev, &mut c);
    assert!(active(&r).is_sending());
    c.take_requests();
    r.handle(&Action::RecastCloseTab, &mut c);
    assert!(
        !c.take_requests()
            .iter()
            .any(|r| matches!(r, AppRequest::Confirm(_))),
        "no edits: no question"
    );
    send_to(&mut r, "/new", addr.port());
    let mut c = cx();
    loop {
        let ev = match tokio::time::timeout(WAIT, rx.recv()).await {
            Ok(Some(ev)) => ev,
            other => panic!("{other:?}"),
        };
        let done = matches!(ev, RecastEvent::Cancelled { .. });
        assert!(!matches!(ev, RecastEvent::Completed { .. }), "{ev:?}");
        r.on_engine(&EngineNotice::Recast(Box::new(ev)), &mut c);
        if done {
            break;
        }
    }
    assert!(c.take_requests().is_empty(), "no toast for a closed tab");
    assert_eq!(r.set.len(), 2);
    assert!(r.set.tabs().iter().all(|t| !t.is_sending()));
    assert!(r.set.tabs().iter().all(|t| t.history().is_empty()));
}

/// The response goes to the tab that sent, whichever tab is active.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_result_lands_in_its_own_tab() {
    let addr = origin().await;
    let (mut r, mut rx) = wired();
    send_to(&mut r, "/first", addr.port());
    send_to(&mut r, "/second", addr.port());
    r.handle(&Action::RecastTabPrev, &mut cx());
    r.handle(&Action::CastRequest, &mut cx());
    let sender = r.set.active_id();
    r.handle(&Action::RecastTabNext, &mut cx());
    loop {
        let ev = match tokio::time::timeout(WAIT, rx.recv()).await {
            Ok(Some(ev)) => ev,
            other => panic!("{other:?}"),
        };
        let done = !matches!(ev, RecastEvent::Started { .. });
        r.on_engine(&EngineNotice::Recast(Box::new(ev)), &mut cx());
        if done {
            break;
        }
    }
    assert!(
        active(&r).history().is_empty(),
        "the active tab got nothing"
    );
    let Some(first) = sender.and_then(|id| r.set.tab(id)) else {
        panic!("sender gone");
    };
    assert_eq!(first.history().len(), 1);
    let shown = r
        .tabs
        .get(&first.id())
        .map(|u| u.response.message().to_text_lossy().into_owned());
    assert!(
        shown.as_deref().is_some_and(|t| t.ends_with("echo:/first")),
        "{shown:?}"
    );
}

/// A response the client or the UI cap cut short says so in its title.
#[tokio::test]
async fn a_truncated_response_says_so() {
    let mut r = one_tab();
    begin(&mut r);
    let tab = active(&r);
    let (id, send) = (tab.id(), tab.sending().unwrap_or(SendId(0)));
    let mut item = HistoryItem::new(SystemTime::UNIX_EPOCH, target(80), tab.request().clone());
    item.response = Some(HttpMessage::response(RESPONSE_BYTES.as_bytes().to_vec()));
    item.response_truncated = true;
    item.elapsed = Duration::from_millis(5);
    let ev = RecastEvent::Completed {
        tab: id,
        send,
        summary: SendSummary {
            status: Some(200),
            response_len: RESPONSE_BYTES.len(),
            elapsed: item.elapsed,
            redirects: 0,
        },
        item: Box::new(item),
        history_ids: Vec::new(),
    };
    r.on_engine(&EngineNotice::Recast(Box::new(ev)), &mut cx());
    let screen = draw(&app_with(r), 120, 40);
    assert!(screen.contains(" B · truncated · 5 ms"), "{screen}");
}

/// Recast's own modals never trap Ctrl+Q, and Esc from the real keymap
/// closes them.
#[test]
fn recast_modals_let_quit_and_esc_through() {
    let mut r = Recast::default();
    send_to(&mut r, "/a", 80);
    let mut s = app_with(r);
    for open in [Action::RecastPasteAsTab, Action::RecastRenameTab] {
        s.apply(open.clone());
        assert!(draw(&s, 80, 24).contains("[ Cancel ]"), "{open:?}");
        let ctrl = Mods {
            ctrl: true,
            ..Mods::NONE
        };
        let quit = keymap_action(&s, ctrl, Key::Char('q'));
        assert_eq!(quit, Action::Quit);
        s.apply(quit);
        assert!(
            matches!(s.overlay, Some(crate::app::Overlay::Dialog(_))),
            "Ctrl+Q asks to quit"
        );
        s.apply(Action::Cancel);
        assert!(s.overlay.is_none());
        assert!(draw(&s, 80, 24).contains("[ Cancel ]"), "still open");
        let esc = keymap_action(&s, Mods::NONE, Key::Esc);
        s.apply(esc);
        assert!(!draw(&s, 80, 24).contains("[ Cancel ]"), "{open:?} closed");
    }
}

// ---- UX review and QA-17..22 fix round -------------------------------------

/// The real keymap gives `chord` under Recast's request-pane chain.
fn recast_key(mods: Mods, k: Key) -> Option<Action> {
    let km = match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let chord = KeyChord::new(mods, k);
    for chain in [
        &[Context::Editor, Context::Recast][..],
        &[Context::Recast][..],
    ] {
        assert!(!chord.needs_enhanced_keyboard(), "{chord} needs kitty");
        let a = km.lookup(chain, &chord).cloned();
        assert_eq!(
            a,
            km.lookup(&[Context::Editor, Context::Recast], &chord)
                .cloned()
        );
    }
    km.lookup(&[Context::Editor, Context::Recast], &chord)
        .cloned()
}

const CTRL: Mods = Mods {
    ctrl: true,
    ..Mods::NONE
};
const ALT: Mods = Mods {
    alt: true,
    ..Mods::NONE
};

/// UX request 1 / QA-17: the tab chords are bound, deliverable on legacy
/// terminals, and reach Recast from the request editor.
#[test]
fn tab_chords_are_bound_in_recast() {
    let alt_shift = Mods {
        alt: true,
        shift: true,
        ..Mods::NONE
    };
    for (mods, k, want) in [
        (CTRL, Key::Char('n'), Action::RecastNewTab),
        (CTRL, Key::Char('w'), Action::RecastCloseTab),
        (ALT, Key::Char('w'), Action::RecastCloseTab),
        (alt_shift, Key::Char('t'), Action::RecastReopenTab),
        (Mods::NONE, Key::F(2), Action::RecastRenameTab),
        (CTRL, Key::Char('l'), Action::RecastEditTarget),
    ] {
        assert_eq!(recast_key(mods, k), Some(want.clone()), "{want:?}");
    }
    // Not outside Recast (Ctrl+W, Ctrl+N stay free elsewhere).
    let km = match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    for chain in [&[][..], &[Context::List, Context::Proxy][..]] {
        assert_eq!(km.lookup(chain, &KeyChord::new(CTRL, Key::Char('w'))), None);
    }
}

/// Closing keeps the last ten tabs; Alt+Shift+T reopens the newest where
/// it was, with its name, target and history.
#[tokio::test]
async fn closed_tabs_reopen_with_their_history() {
    let mut r = one_tab();
    begin(&mut r);
    complete(&mut r, RESPONSE_BYTES, 9);
    let mut c = cx();
    r.handle(&Action::RecastRenameTab, &mut c);
    r.handle(&Action::Paste("login".into()), &mut c);
    r.handle(&named(Key::Enter), &mut c);
    send_to(&mut r, "/second", 80);
    r.handle(&Action::RecastSelectTab(0), &mut c);
    let mut c = cx();
    r.handle(&Action::RecastCloseTab, &mut c);
    assert_eq!(r.set.len(), 1);
    assert_eq!(
        toasts(&c.take_requests()),
        ["Closed Recast #1 · {recast.tab_reopen} reopens"]
    );
    r.handle(&Action::RecastReopenTab, &mut c);
    assert_eq!(r.set.len(), 2);
    assert_eq!(r.set.active_index(), Some(0), "back where it was");
    let tab = active(&r);
    assert_eq!(tab.title(), "login");
    assert_eq!(tab.history().len(), 1);
    assert_eq!(
        tab.target(),
        Some(&Target::new(Scheme::Https, "shop.test", 443))
    );
    assert!(r.tabs.contains_key(&tab.id()));
    assert_eq!(
        toasts(&c.take_requests()),
        [format!("Reopened Recast #1 as #{}", tab.id().0)]
    );
    // Nothing left to reopen.
    r.handle(&Action::RecastReopenTab, &mut c);
    assert_eq!(
        toasts(&c.take_requests()),
        ["No closed Recast tab to reopen"]
    );
    // Only the last ten are kept.
    for n in 0..12 {
        send_to(&mut r, &format!("/{n}"), 80);
        r.handle(&Action::RecastCloseTab, &mut c);
    }
    let mut reopened = 0;
    loop {
        let before = r.set.len();
        r.handle(&Action::RecastReopenTab, &mut c);
        if r.set.len() == before {
            break;
        }
        reopened += 1;
    }
    assert_eq!(reopened, CLOSED_KEPT);
    // The oldest two (`/0`, `/1`) are gone, the newest came back first.
    let titles: Vec<String> = r.set.tabs().iter().map(RecastTab::title).collect();
    assert!(
        !titles.iter().any(|t| t == "GET /0" || t == "GET /1"),
        "{titles:?}"
    );
    assert!(titles.iter().any(|t| t == "GET /11"), "{titles:?}");
}

/// A tab closed mid-send comes back idle (its send was cancelled), and a
/// confirmed close with edits is reopenable with the edits.
#[tokio::test]
async fn reopen_after_close_mid_send_or_with_edits() {
    let mut r = one_tab();
    begin(&mut r);
    let mut c = cx();
    r.handle(&Action::RecastCloseTab, &mut c);
    r.handle(&Action::RecastReopenTab, &mut c);
    assert!(!active(&r).is_sending(), "not stuck sending");
    r.handle(&named(Key::End), &mut c);
    r.handle(&key('!'), &mut c);
    c.take_requests();
    r.handle(&Action::RecastCloseTab, &mut c);
    let id = confirm_id(&mut c);
    r.on_dialog(id, true, &mut c);
    assert!(r.set.is_empty());
    r.handle(&Action::RecastReopenTab, &mut c);
    assert!(active_ui(&r).edited, "still has unsent edits");
    assert!(active(&r).request().as_bytes().contains(&b'!'));
}

/// QA-17: a middle click on a label closes that tab (asking first if it
/// has edits), whichever tab is active.
#[test]
fn middle_click_closes_that_tab() {
    let mut r = Recast::default();
    send_to(&mut r, "/a", 80);
    send_to(&mut r, "/b", 80);
    send_to(&mut r, "/c", 80);
    let mut c = cx();
    r.handle(&Action::RecastCloseTabAt(0), &mut c);
    assert_eq!(r.set.len(), 2);
    assert_eq!(active(&r).title(), "GET /c", "the active tab stays");
    r.handle(&Action::RecastCloseTabAt(9), &mut c);
    assert_eq!(r.set.len(), 2, "out of range is ignored");
    // With edits: the dialog, for that tab.
    r.handle(&Action::RecastSelectTab(0), &mut c);
    r.handle(&key('x'), &mut c);
    r.handle(&Action::RecastSelectTab(1), &mut c);
    let mut c = cx();
    r.handle(&Action::RecastCloseTabAt(0), &mut c);
    let id = confirm_id(&mut c);
    r.on_dialog(id, true, &mut c);
    assert_eq!(r.set.len(), 1);
    assert_eq!(active(&r).title(), "GET /c");
}

/// QA-17, through the app: double click on a label renames, middle click
/// closes (real hit map and click tracker).
#[test]
fn double_and_middle_click_on_the_strip() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let mut r = Recast::default();
    send_to(&mut r, "/a", 80);
    send_to(&mut r, "/b", 80);
    let mut s = app_with(r);
    let mut term = match Terminal::new(TestBackend::new(120, 40)) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    let mut hits = HitMap::new();
    if let Err(e) = term.draw(|f| hits = crate::ui::render(&s, f)) {
        panic!("{e}");
    }
    let mut clicks = crate::hit::ClickTracker::new(
        crate::hit::tests::FakeClock::new(),
        crate::hit::ClickConfig::default(),
    );
    // The first tab's label on the context line.
    let Some(label) = hits.regions().iter().find_map(|(r, t)| match t {
        HitTarget::Label { press, .. } if **press == Action::RecastSelectTab(0) => Some(*r),
        _ => None,
    }) else {
        panic!("no label for the first tab")
    };
    let ev = |kind| MouseEvent {
        kind,
        column: label.x + 1,
        row: label.y,
        modifiers: KeyModifiers::NONE,
    };
    let left = MouseEventKind::Down(MouseButton::Left);
    for _ in 0..2 {
        if let Some(a) = clicks.translate(&ev(left), &hits) {
            s.apply(a);
        }
    }
    assert!(
        draw(&s, 80, 24).contains("Rename tab"),
        "double click renames"
    );
    s.apply(Action::Cancel);
    if let Some(a) = clicks.translate(&ev(MouseEventKind::Down(MouseButton::Middle)), &hits) {
        s.apply(a);
    }
    let screen = draw(&s, 120, 40);
    let strip = screen.lines().nth(1).unwrap_or_default().to_owned();
    assert!(!strip.contains("GET /a"), "{strip}");
    assert!(strip.contains("GET /b"), "{strip}");
}

/// QA-20: in the rename dialog Ctrl+U clears, Ctrl+A selects all, typing
/// replaces the (initially selected) name, and Ctrl+W deletes a word
/// instead of closing the tab.
#[test]
fn rename_and_target_inputs_take_readline_keys() {
    let mut r = Recast::default();
    send_to(&mut r, "/echo", 80);
    let mut c = cx();
    r.handle(&Action::RecastRenameTab, &mut c);
    for ch in "My tab".chars() {
        r.handle(&key(ch), &mut c);
    }
    r.handle(&named(Key::Enter), &mut c);
    assert_eq!(active(&r).title(), "My tab", "typing replaced the old name");
    r.handle(&Action::RecastRenameTab, &mut c);
    r.handle(&Action::Key(KeyChord::new(CTRL, Key::Char('u'))), &mut c);
    r.handle(&named(Key::Enter), &mut c);
    assert_eq!(active(&r).title(), "GET /echo", "empty: the request line");
    assert!(!active(&r).has_custom_title());
    // Committing the request line unchanged keeps it automatic.
    r.handle(&Action::RecastRenameTab, &mut c);
    r.handle(&named(Key::Enter), &mut c);
    assert!(!active(&r).has_custom_title());
    // Ctrl+W arrives as Close tab; in the dialog it deletes a word.
    r.handle(&Action::RecastRenameTab, &mut c);
    r.handle(&named(Key::End), &mut c);
    r.handle(&Action::RecastCloseTab, &mut c);
    assert_eq!(r.set.len(), 1, "not closed");
    r.handle(&named(Key::Enter), &mut c);
    assert_eq!(active(&r).title(), "GET /");
    // Target bar: selected on open, Ctrl+A / Ctrl+U / Ctrl+W work too.
    r.handle(&Action::RecastEditTarget, &mut c);
    for ch in "b.test:8443".chars() {
        r.handle(&key(ch), &mut c);
    }
    r.handle(&named(Key::Enter), &mut c);
    assert_eq!(
        active(&r).target(),
        Some(&Target::new(Scheme::Https, "b.test", 8443))
    );
    r.handle(&Action::RecastEditTarget, &mut c);
    r.handle(&named(Key::End), &mut c);
    r.handle(&Action::RecastCloseTab, &mut c);
    assert_eq!(r.set.len(), 1, "Ctrl+W in the target bar keeps the tab");
    r.handle(&Action::Key(KeyChord::new(CTRL, Key::Char('u'))), &mut c);
    r.handle(&Action::Paste("c.test".into()), &mut c);
    r.handle(&Action::Key(KeyChord::new(CTRL, Key::Char('a'))), &mut c);
    r.handle(&key('d'), &mut c);
    r.handle(&named(Key::Enter), &mut c);
    assert_eq!(
        active(&r).target(),
        Some(&Target::new(Scheme::Https, "d", 443))
    );
}

/// QA-22: tabs whose titles would read the same carry a query hint;
/// unique and renamed titles do not.
#[test]
fn identical_tab_titles_get_a_query_hint() {
    let mut r = Recast::default();
    for i in 0..3 {
        send_to(&mut r, &format!("/echo?i={i}"), 80);
    }
    send_to(&mut r, "/other?x=1", 80);
    send_to(&mut r, "/echo", 80);
    let titles = strip_titles(r.set.tabs(), 24, 10);
    assert_eq!(
        titles,
        [
            "GET /echo?i=0",
            "GET /echo?i=1",
            "GET /echo?i=2",
            "GET /other",
            "GET /echo"
        ]
    );
    // A long query is cut to the hint width, the path keeps the rest.
    let mut r = Recast::default();
    send_to(&mut r, "/a?token=0123456789abcdef", 80);
    send_to(&mut r, "/a?other=1", 80);
    let titles = strip_titles(r.set.tabs(), 24, 10);
    assert_eq!(titles[0], "GET /a?token=01…");
    assert!(
        titles.iter().all(|t| crate::ui::width(t) <= 24),
        "{titles:?}"
    );
    // Hostile queries are drawn escaped.
    let mut r = Recast::default();
    send_to(&mut r, "/a?\u{1b}[2J", 80);
    send_to(&mut r, "/a?b", 80);
    let titles = strip_titles(r.set.tabs(), 24, 10);
    assert!(!titles[0].contains('\u{1b}'), "{titles:?}");
    // On screen.
    let mut r = Recast::default();
    for i in 0..2 {
        send_to(&mut r, &format!("/echo?i={i}"), 80);
    }
    // ST0.b: classic-only, delete with the classic shell (the tab strip).
    let strip = draw_tool_classic(&r, 120, 30)
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned();
    assert!(strip.contains(" 1 GET /echo?i=0 "), "{strip}");
    assert!(strip.contains(" 2 GET /echo?i=1 "), "{strip}");
}

/// UX request 7: status-bar hints per recast.md section 8.
#[test]
fn hints_follow_the_spec() {
    let mut r = Recast::default();
    assert_eq!(r.hints(), NO_TAB_HINTS, "no tab: only new tab");
    send_to(&mut r, "/a", 80);
    assert_eq!(r.hints(), REQUEST_HINTS);
    let mut c = cx();
    r.handle(&Action::FocusNext, &mut c);
    assert_eq!(r.hints(), RESPONSE_HINTS);
    r.handle(&Action::FocusPrev, &mut c);
    r.handle(
        &Action::Key(KeyChord::new(
            Mods {
                shift: true,
                ..Mods::NONE
            },
            Key::Right,
        )),
        &mut c,
    );
    assert_eq!(
        r.hints(),
        REQUEST_SELECTION_HINTS,
        "a selection: expand first"
    );
    assert_eq!(r.hints().first().map(|h| h.verb), Some("expand"));
    r.handle(&Action::RecastEditTarget, &mut c);
    assert_eq!(r.hints(), TARGET_HINTS);
    r.handle(&Action::Cancel, &mut c);
    r.handle(&Action::RecastRenameTab, &mut c);
    assert!(r.hints().is_empty());
    assert!(r.modal_open());

    // Through the status bar: legacy labels, and nothing while a modal is
    // open (not even quit and palette).
    let mut r = Recast::default();
    send_to(&mut r, "/a", 80);
    let mut s = app_with(r);
    let status = |s: &AppState| {
        draw(s, 160, 24)
            .lines()
            .last()
            .unwrap_or_default()
            .to_owned()
    };
    let bar = status(&s);
    for want in [
        "^Space cast",
        // No-ALT remap: the compact history hint names its Ctrl+Shift+.
        // primary; without kitty it falls to the Alt+Shift+. fallback.
        "M-Sh-. history",
        "M-. next tab",
        "^N new tab",
    ] {
        assert!(bar.contains(want), "{want:?} in {bar}");
    }
    s.apply(Action::RecastRenameTab);
    let bar = status(&s);
    assert!(bar.contains("Recast › Rename tab"), "{bar}");
    assert!(!bar.contains("palette") && !bar.contains("quit"), "{bar}");
    s.apply(Action::Cancel);
    s.apply(Action::RecastCloseTab);
    s.toast = None; // the close toast replaces the hints while it shows
    let bar = status(&s);
    assert!(bar.contains("^N new tab"), "{bar}");
    assert!(
        !bar.contains("send"),
        "no dead send hint without a tab: {bar}"
    );
}

/// UX request 8: every Recast toast stays within 44 cells with the
/// longest labels its keys can have (kitty negotiated or not, two-digit
/// tab numbers).
#[test]
fn toasts_fit_44_cells_with_any_labels() {
    use crate::config::KeyLabels;
    use crate::keymap::label::Labeler;
    let km = match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let id = TabId(99);
    let keyed = [
        sent_toast(id),
        closed_toast(id),
        pasted_toast("curl command"),
        NO_HISTORY.to_owned(),
        NO_REQUEST.to_owned(),
        ALREADY_SENDING.to_owned(),
        NOTHING_TO_SEND.to_owned(),
    ];
    let plain = [
        NOT_PASTED.to_owned(),
        format!("Reopened Recast #{} as #{}", id.0, id.0),
        "No closed Recast tab to reopen".to_owned(),
        "Set the target first · Enter sets it".to_owned(),
        "The engine is still starting · try again".to_owned(),
        "Pasted curl command · set the target".to_owned(),
        "Set the target first · it names the URL".to_owned(),
        "This is the first request sent".to_owned(),
    ];
    let chain = [Context::Editor, Context::Recast];
    for kitty in [false, true] {
        for labels in [KeyLabels::Physical, KeyLabels::Produced] {
            let l = Labeler::new(&km, kitty, labels);
            for t in &keyed {
                let text = super::super::fill_placeholders(t, &chain, &l, &no_values());
                assert!(!text.contains('{'), "{text}");
                assert!(!text.contains("(unbound)"), "{text}");
                assert!(
                    crate::ui::width(&text) <= TOAST_CELLS,
                    "{text:?} is {} cells (kitty {kitty})",
                    crate::ui::width(&text)
                );
            }
        }
    }
    for t in &plain {
        assert!(crate::ui::width(t) <= TOAST_CELLS, "{t:?}");
    }
    // QA-18: on a legacy terminal the Send-to-Recast toast names the
    // deliverable Alt+Shift+R, never Ctrl+Shift+R (which arrives as Ctrl+R).
    let legacy = Labeler::new(&km, false, KeyLabels::Physical);
    assert_eq!(
        super::super::fill_placeholders(&sent_toast(TabId(3)), &chain, &legacy, &no_values()),
        "Sent to Recast #3 · Alt+Shift+R shows it"
    );
    assert_eq!(
        super::super::fill_placeholders(&closed_toast(TabId(3)), &chain, &legacy, &no_values()),
        "Closed Recast #3 · Alt+Shift+T reopens"
    );
}

/// UX requests 3 and 4: the target bar teaches Ctrl+L, the request title
/// says `draft`, sizes read `1,234 B`.
#[tokio::test]
async fn target_bar_titles_and_sizes() {
    // ST0.b: classic-only, delete with the classic shell (the framed borders' titles and caveats)
    let mut r = Recast::default();
    r.handle(&Action::RecastNewTab, &mut cx());
    let screen = draw_tool_classic(&r, 100, 30);
    let bar = screen.lines().nth(1).unwrap_or_default();
    assert!(bar.contains("not set · Ctrl+L or click to set it"), "{bar}");
    assert!(bar.trim_end().ends_with("^L edit"), "{bar}");
    let r = one_tab();
    let screen = draw_tool_classic(&r, 100, 30);
    let bar = screen.lines().nth(1).unwrap_or_default();
    assert!(bar.contains("https://shop.test:443"), "{bar}");
    assert!(bar.trim_end().ends_with("^L edit"), "{bar}");

    assert_eq!(bytes_label(0), "0 B");
    assert_eq!(bytes_label(97), "97 B");
    assert_eq!(bytes_label(1234), "1,234 B");
    assert_eq!(bytes_label(5_242_880), "5,242,880 B");

    let mut r = one_tab();
    begin(&mut r);
    complete(&mut r, RESPONSE_BYTES, 9);
    // After a send the tab shows the entry; an edit makes a draft based
    // on it.
    let label = history_label(active(&r), active_ui(&r));
    assert_eq!(label.as_deref(), Some("1/1"));
    let mut c = cx();
    r.handle(&named(Key::End), &mut c);
    r.handle(&key('!'), &mut c);
    let label = history_label(active(&r), active_ui(&r));
    assert_eq!(label.as_deref(), Some("draft (from 1/1)"));
    let screen = draw_tool_classic(&r, 120, 30);
    assert!(screen.contains("Request · draft (from 1/1)"), "{screen}");
    assert!(!screen.contains("forked"), "{screen}");
}

/// UX request 2: both editors wrap and draw their status in the bottom
/// border, so no content row is lost.
#[tokio::test]
async fn editors_wrap_and_draw_status_in_the_border() {
    // ST0.b: classic-only, delete with the classic shell (status in the bottom border)
    let mut r = one_tab();
    begin(&mut r);
    complete(&mut r, RESPONSE_BYTES, 9);
    let ui = active_ui(&r);
    for ed in [&ui.request, &ui.response] {
        let o = ed.options();
        assert!(o.wrap && !o.show_status, "{o:?}");
    }
    assert!(ui.response.options().read_only);
    let screen = draw_tool_classic(&r, 80, 24);
    let bottom = screen.lines().last().unwrap_or_default();
    assert!(
        bottom.contains("Ln 1, Col 1") || bottom.contains("1:1"),
        "{bottom}"
    );
    assert!(bottom.contains("read-only"), "{bottom}");
    // Wrapped: the long JSON body line is not clipped with `›`.
    assert!(!screen.contains('›'), "{screen}");
}

/// QA-19, end to end: a raw paste naming an odd port guesses plain HTTP,
/// so the first send to a local dev server works.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn raw_paste_on_an_odd_port_sends_over_http() {
    // Ports ending in 443 are guessed as TLS (paste.rs), so an ephemeral
    // port like 35443 would make this test flaky: draw until it is "odd".
    let mut addr = origin().await;
    while addr.port() % 1000 == 443 {
        addr = origin().await;
    }
    let (mut r, mut rx) = wired();
    let raw = format!(
        "GET /dev HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
        addr.port()
    );
    let mut c = cx();
    r.handle(&Action::Paste(raw), &mut c);
    assert_eq!(
        active(&r).target(),
        Some(&Target::new(Scheme::Http, "127.0.0.1", addr.port()))
    );
    r.handle(&Action::CastRequest, &mut c);
    let said = settle(&mut r, &mut rx).await;
    assert!(said.is_empty(), "{said:?}");
    let resp = active_ui(&r)
        .response
        .message()
        .to_text_lossy()
        .into_owned();
    assert!(resp.ends_with("echo:/dev"), "{resp}");
}

/// QA-19: a failure after a response (a redirect that could not be
/// followed) keeps its reason above that response.
#[tokio::test]
async fn failure_with_a_response_shows_the_reason() {
    let mut r = one_tab();
    begin(&mut r);
    let tab = active(&r);
    let (id, send) = (tab.id(), tab.sending().unwrap_or(SendId(0)));
    let mut item = HistoryItem::new(SystemTime::UNIX_EPOCH, target(80), tab.request().clone());
    item.response = Some(HttpMessage::response(RESPONSE_BYTES.as_bytes().to_vec()));
    item.error = Some("following redirect to http://x: refused".into());
    let ev = RecastEvent::Failed {
        tab: id,
        send,
        error: "following redirect to http://x: refused".into(),
        timed_out: false,
        item: Box::new(item),
        history_ids: Vec::new(),
    };
    let mut c = cx();
    r.on_engine(&EngineNotice::Recast(Box::new(ev)), &mut c);
    assert!(toasts(&c.take_requests()).is_empty(), "shown tab: no toast");
    let screen = draw_tool(&r, 120, 30);
    assert!(
        screen.contains("✗ following redirect to http://x: refused"),
        "{screen}"
    );
    assert!(screen.contains("HTTP/1.1 200 OK"), "{screen}");
}

// ---- Create finding from this: evidence as sent (V3, findings.md §7) -------

/// Ends the active tab's send with `item` (its request replaced by the
/// tab's, as the engine would).
fn complete_with(r: &mut Recast, mut item: HistoryItem) {
    let tab = active(r);
    let (id, send) = match tab.sending() {
        Some(s) => (tab.id(), s),
        None => panic!("not sending"),
    };
    item.request = tab.request().clone();
    let ev = RecastEvent::Completed {
        tab: id,
        send,
        summary: SendSummary {
            status: item.final_response().and_then(HttpMessage::status_code),
            response_len: item.final_response().map_or(0, HttpMessage::len),
            elapsed: item.elapsed,
            redirects: item.redirects.len(),
        },
        item: Box::new(item),
        history_ids: Vec::new(),
    };
    r.on_engine(&EngineNotice::Recast(Box::new(ev)), &mut cx());
}

/// The pinned `(target, request, response)` and `as_sent` of the active tab.
fn pinned(r: &Recast) -> (Target, HttpMessage, Option<HttpMessage>, bool) {
    use crate::tools::findings::source::SourceExchange;
    let src = match r.finding_source() {
        Ok(s) => s,
        Err(e) => panic!("{e}"),
    };
    let SourceExchange::Bytes { request, response } = src.exchange else {
        panic!("not bytes");
    };
    (src.target, request, response, src.as_sent)
}

/// Selects `start..end` in the active tab's request editor.
fn select_request(r: &mut Recast, start: usize, end: usize) {
    let id = active(r).id();
    match r.tabs.get_mut(&id) {
        Some(ui) => ui
            .request
            .set_selection(hexe_core::http::Span::new(start, end)),
        None => panic!("no ui"),
    }
}

/// findings.md §14 request 1 (a, d, e): send, edit, create pins the
/// request as sent with its response; the edited editor gives no
/// highlight; with no edit there is no `as sent` note.
#[tokio::test]
async fn evidence_is_the_request_as_sent_not_as_edited() {
    let mut r = one_tab();
    begin(&mut r);
    complete(&mut r, RESPONSE_BYTES, 87);
    let sent = match active(&r).last_item() {
        Some(i) => i.clone(),
        None => panic!("no history"),
    };
    // (e) No edit: the bytes shown, no note, and a selection in the
    // request editor is a highlight.
    r.panes.set_focus(REQUEST);
    let (t, req, resp, as_sent) = pinned(&r);
    assert_eq!((&t, &req), (&sent.target, &sent.request));
    assert_eq!(resp.as_ref(), sent.response.as_ref());
    assert!(!as_sent);
    select_request(&mut r, 0, 4);
    assert!(r.finding_source().is_ok_and(|s| s.highlight.is_some()));

    // (a) Edit, then create: still the sent request and its response.
    r.handle(&key('x'), &mut cx());
    assert_ne!(active(&r).request(), &sent.request, "the draft was edited");
    let (t, req, resp, as_sent) = pinned(&r);
    assert_eq!(req.as_bytes(), sent.request.as_bytes());
    assert_eq!(t, sent.target);
    assert_eq!(
        resp.map(|m| m.as_bytes().to_vec()),
        Some(RESPONSE_BYTES.as_bytes().to_vec())
    );
    assert!(as_sent, "the toast says as sent, not as edited");

    // (d) A selection in the edited editor is not a highlight.
    select_request(&mut r, 0, 4);
    assert!(r.finding_source().is_ok_and(|s| s.highlight.is_none()));
    // The response pane still shows the pinned response: it highlights.
    r.panes.set_focus(RESPONSE);
    let id = active(&r).id();
    if let Some(ui) = r.tabs.get_mut(&id) {
        ui.response.set_selection(hexe_core::http::Span::new(0, 8));
    }
    assert!(r.finding_source().is_ok_and(|s| s.highlight.is_some()));
}

/// findings.md §14 request 1 (b): with redirects followed, the final
/// hop's request, target and response are pinned (what the response pane
/// shows).
#[tokio::test]
async fn evidence_after_redirects_is_the_final_hop() {
    let mut r = one_tab();
    begin(&mut r);
    let first = active(&r).request().clone();
    let mut item = HistoryItem::new(SystemTime::UNIX_EPOCH, target(80), first);
    item.response = Some(HttpMessage::response(
        &b"HTTP/1.1 302 Found\r\nLocation: http://b.test/end\r\n\r\n"[..],
    ));
    let hop_target = Target::new(Scheme::Http, "b.test", 80);
    let hop_request = HttpMessage::request(&b"GET /end HTTP/1.1\r\nHost: b.test\r\n\r\n"[..]);
    let hop_response = HttpMessage::response(&b"HTTP/1.1 200 OK\r\n\r\nfinal"[..]);
    item.redirects.push(hexe_core::recast::Hop {
        target: hop_target.clone(),
        request: hop_request.clone(),
        response: hop_response.clone(),
        timings: Default::default(),
        protocol: None,
        response_truncated: false,
        response_not_kept: None,
        unhooked: None,
        written: None,
    });
    complete_with(&mut r, item);
    assert_eq!(active(&r).response(), Some(&hop_response));
    let (t, req, resp, as_sent) = pinned(&r);
    assert_eq!(t, hop_target);
    assert_eq!(req, hop_request);
    assert_eq!(resp.as_ref(), Some(&hop_response));
    assert!(!as_sent, "following redirects is not an edit");
    // An edit keeps the final hop's pair and notes it.
    r.panes.set_focus(REQUEST);
    r.handle(&key('x'), &mut cx());
    let (t, req, resp, as_sent) = pinned(&r);
    assert_eq!(
        (t, req, resp),
        (hop_target, hop_request, Some(hop_response))
    );
    assert!(as_sent);
}

/// findings.md §14 request 1 (c): a draft never sent pins the request
/// alone.
#[test]
fn evidence_of_a_never_sent_draft_is_the_request_alone() {
    let mut r = one_tab();
    r.panes.set_focus(REQUEST);
    r.handle(&key('x'), &mut cx());
    let draft = active(&r).request().clone();
    let (t, req, resp, as_sent) = pinned(&r);
    assert_eq!(req, draft);
    assert_eq!(t, Target::new(Scheme::Https, "shop.test", 443));
    assert_eq!(resp, None);
    assert!(!as_sent);
    // Its own bytes: a selection is a highlight.
    select_request(&mut r, 0, 4);
    assert!(r.finding_source().is_ok_and(|s| s.highlight.is_some()));
}

// ---- Content-Length (C5) ---------------------------------------------------

const STALE: &[u8] =
    b"POST /api/login HTTP/1.1\r\nHost: shop.test\r\nContent-Length: 3\r\n\r\nuser=alice&pass=x";

/// Switches the active tab's fix on cast off (B7: it is on by default), so
/// a stale length is warned about instead of promised a fix.
fn length_as_written(r: &mut Recast) {
    assert!(
        active(r).options().update_content_length,
        "B7: a new tab fixes Content-Length on cast"
    );
    let mut c = cx();
    r.handle(&Action::RecastAutoContentLength, &mut c);
    assert_eq!(
        toasts(&c.take_requests()),
        ["Content-Length is cast as written · this tab"]
    );
}

/// One tab whose request declares 3 bytes over a 17-byte body, its fix on
/// cast switched off.
pub(crate) fn stale_tab() -> Recast {
    let mut r = Recast::default();
    let req = AppRequest::SendToRecast {
        request: HttpMessage::request(STALE.to_vec()),
        target: Target::new(Scheme::Https, "shop.test", 443),
    };
    r.receive(&req, &mut cx());
    length_as_written(&mut r);
    r
}

/// [`stale_tab`] with the fix on cast left on (the default, B7).
pub(crate) fn stale_tab_fixing() -> Recast {
    tab_with(STALE)
}

/// QA-2908: the form the status line holds names the switch, by its key
/// or by the menu row, and is shorter than every other form that does.
#[test]
fn the_held_length_form_names_the_switch() {
    use crate::tools::border;
    use hexe_core::http::{DeclaredLength, LengthMismatch};
    let m = LengthMismatch {
        declared: DeclaredLength::Value(3),
        body: 17,
    };
    // Without a key: the menu's row by its one name, then without the
    // leading word (QA-2908: what fits at 120 columns). The cue and the
    // menu row share the name (B7 UX review).
    assert_eq!(
        border::length_hold(&m, None),
        [
            "Length 3→17 · menu: Auto length",
            "3→17 · menu: Auto length",
        ]
    );
    assert_eq!(border::KEEP_LENGTH_ROW, "Auto length");
    for h in border::length_hold(&m, None) {
        assert!(h.ends_with(&format!("menu: {}", border::KEEP_LENGTH_ROW)));
    }
    assert_eq!(
        border::length_hold(&m, Some("M-L")),
        ["Length 3→17 · M-L keeps it"]
    );
    for key in [None, Some("M-L")] {
        let held = border::length_hold(&m, key);
        let forms = border::length_caveats(&m, true, key);
        // Longest first, each shorter than the forms it follows, every
        // one naming the switch.
        for pair in held.windows(2) {
            assert!(pair[0].chars().count() > pair[1].chars().count());
        }
        let first = held.first().cloned().unwrap_or_default();
        for f in forms.iter().take(border::LENGTH_HOLD_LEAD) {
            assert!(f.chars().count() > first.chars().count(), "{f} / {first}");
        }
        for h in &held {
            assert!(h.contains("menu: Auto") || h.contains("M-L"), "{h}");
        }
    }
    // The other declared lengths keep their numbers in the last form.
    for (declared, last) in [
        (DeclaredLength::Missing, "+17 · menu: Auto length"),
        (DeclaredLength::Repeated, "→17 · menu: Auto length"),
        (DeclaredLength::Invalid, "→17 · menu: Auto length"),
    ] {
        let m = LengthMismatch { declared, body: 17 };
        assert_eq!(
            border::length_hold(&m, None).last().map(String::as_str),
            Some(last)
        );
    }
}

fn fixed() -> Vec<u8> {
    String::from_utf8_lossy(STALE)
        .replace("Content-Length: 3\r\n", "Content-Length: 17\r\n")
        .into_bytes()
}

#[test]
fn a_stale_content_length_shows_and_is_fixed_only_on_request() {
    // ST0.b: classic-only, delete with the classic shell (the framed borders' titles and caveats)
    let mut r = stale_tab();
    let screen = draw_tool_classic(&r, 140, 24);
    assert!(
        screen.contains("! Content-Length 3 ≠ body 17 · M-K fixes"),
        "{screen}"
    );
    assert_eq!(r.hints(), REQUEST_LENGTH_HINTS);
    insta::assert_snapshot!("recast_length_mismatch_140x24", screen);
    // Narrower, a shorter form keeps the key (C5 UX review #3). QA-196: the
    // position drops its byte counts first, so an even fuller caveat with
    // the `M-K fixes` key survives at 80 columns.
    let narrow = draw_tool_classic(&r, 80, 24);
    assert!(narrow.contains("! Length 3 ≠ 17 · M-K fixes"), "{narrow}");
    // Never fixed behind the user's back: the bytes are as sent to Recast.
    assert_eq!(active(&r).request().as_bytes(), STALE);

    // Alt+K from the response pane fixes the request, one undo step.
    r.panes.set_focus(RESPONSE);
    assert_eq!(r.handle(&Action::FixContentLength, &mut cx()), Handled::Yes);
    assert_eq!(active(&r).request().as_bytes(), &fixed()[..]);
    assert_eq!(active_ui(&r).request.message().as_bytes(), &fixed()[..]);
    assert!(!draw_tool_classic(&r, 120, 30).contains("Content-Length 3"));
    assert_eq!(r.hints(), RESPONSE_HINTS);
    // Again: nothing to fix, and it says so.
    let mut c = cx();
    r.handle(&Action::FixContentLength, &mut c);
    assert_eq!(
        toasts(&c.take_requests()),
        ["Content-Length already matches the body"]
    );
    r.panes.set_focus(REQUEST);
    r.handle(&Action::Undo, &mut cx());
    assert_eq!(active(&r).request().as_bytes(), STALE);
}

/// QA-197: a request written as `HTTP/2` that went on the wire as HTTP/1.1
/// is shown as its downgraded bytes once the send is the entry on screen;
/// the request border says so instead of letting the version change look
/// like a silent edit.
#[tokio::test]
async fn a_wire_downgrade_from_h2_is_annotated_in_the_border() {
    let mut r = Recast::default();
    let req = AppRequest::SendToRecast {
        request: HttpMessage::request(
            b"POST /h2 HTTP/2\r\nHost: shop.test\r\n\r\nhello=world".to_vec(),
        ),
        target: Target::new(Scheme::Https, "shop.test", 443),
    };
    r.receive(&req, &mut cx());
    begin(&mut r);
    let tab = active(&r);
    let (id, send) = (tab.id(), tab.sending().unwrap_or(SendId(0)));
    // The engine records the request as it went on the wire (HTTP/1.1) and
    // flags the downgrade.
    let mut item = HistoryItem::new(
        SystemTime::UNIX_EPOCH,
        target(443),
        HttpMessage::request(
            b"POST /h2 HTTP/1.1\r\nHost: shop.test\r\nContent-Length: 11\r\n\r\nhello=world"
                .to_vec(),
        ),
    );
    item.response = Some(HttpMessage::response(RESPONSE_BYTES.as_bytes().to_vec()));
    item.downgraded_h2 = true;
    let ev = RecastEvent::Completed {
        tab: id,
        send,
        summary: SendSummary {
            status: Some(200),
            response_len: RESPONSE_BYTES.len(),
            elapsed: Duration::ZERO,
            redirects: 0,
        },
        item: Box::new(item),
        history_ids: Vec::new(),
    };
    r.on_engine(&EngineNotice::Recast(Box::new(ev)), &mut cx());
    let screen = draw_tool(&r, 120, 24);
    assert!(screen.contains("sent as HTTP/1.1"), "{screen}");
}

#[test]
fn the_fix_on_send_switch_is_per_tab_shown_and_saved() {
    let mut r = stale_tab();
    assert!(!active(&r).options().update_content_length);
    let mut c = cx();
    r.handle(&Action::RecastAutoContentLength, &mut c);
    assert_eq!(
        toasts(&c.take_requests()),
        ["Content-Length is fixed on cast · this tab"]
    );
    assert!(active(&r).options().update_content_length);
    // B7: off is the marked state now (the lens names it on the rule).
    assert!(
        draw_tool(&stale_tab(), 120, 30).contains("Request · 81 B · length as written"),
        "off is named in the title"
    );
    // ST0.a: lens differs — the status line picks the shortest length cue (`Length 3→17` at 120 cells, never the switch), QA-2759
    let screen = draw_tool_classic(&r, 120, 30);
    assert!(!screen.contains("length as written"), "{screen}");
    assert!(
        screen.contains("Length 3 → 17 on cast · menu: Auto length"),
        "{screen}"
    );
    // The switch shows the fix; it does not apply it before the send.
    assert_eq!(active(&r).request().as_bytes(), STALE);
    assert_eq!(r.hints(), REQUEST_HINTS);
    insta::assert_snapshot!("recast_length_auto_120x30", screen);
    // A second tab has its own switch: on, the default (B7), whatever
    // the first tab's is.
    r.handle(&Action::RecastNewTab, &mut cx());
    assert!(active(&r).options().update_content_length);
    // On a plain new tab the menu stays short: no length rows.
    let Some(menu) = r.context_menu(&MenuTarget::Keyboard) else {
        panic!("a menu");
    };
    assert!(!menu.actions().contains(&Action::RecastAutoContentLength));
    // The menu shows both, the switch checked on the tab that has it.
    r.handle(&Action::RecastTabPrev, &mut cx());
    let Some(menu) = r.context_menu(&MenuTarget::Keyboard) else {
        panic!("a menu");
    };
    let actions = menu.actions();
    assert!(actions.contains(&Action::FixContentLength), "{actions:?}");
    assert_eq!(
        menu.item(&Action::RecastAutoContentLength)
            .and_then(|i| i.checked),
        Some(true)
    );
    let mut c = cx();
    r.handle(&Action::RecastAutoContentLength, &mut c);
    assert_eq!(
        toasts(&c.take_requests()),
        ["Content-Length is cast as written · this tab"]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sends_as_written_unless_the_tab_fixes_on_send() {
    let addr = origin().await;
    let (mut r, mut rx) = wired();
    let mut c = cx();
    let req = AppRequest::SendToRecast {
        request: HttpMessage::request(STALE.to_vec()),
        target: target(addr.port()),
    };
    r.receive(&req, &mut c);
    // Off (switched off for this tab): sent byte for byte, stale length
    // and all.
    length_as_written(&mut r);
    r.handle(&Action::CastRequest, &mut c);
    settle(&mut r, &mut rx).await;
    assert_eq!(active(&r).history()[0].request.as_bytes(), STALE);
    assert_eq!(active_ui(&r).request.message().as_bytes(), STALE);

    // On (the default): the editor shows the fixed request (undoable) and
    // that is sent.
    r.handle(&Action::RecastAutoContentLength, &mut c);
    r.handle(&Action::CastRequest, &mut c);
    assert_eq!(active_ui(&r).request.message().as_bytes(), &fixed()[..]);
    settle(&mut r, &mut rx).await;
    let tab = active(&r);
    assert_eq!(tab.history().len(), 2);
    assert_eq!(tab.history()[1].request.as_bytes(), &fixed()[..]);
}

/// One tab holding `raw`.
fn tab_with(raw: &[u8]) -> Recast {
    let mut r = Recast::default();
    let req = AppRequest::SendToRecast {
        request: HttpMessage::request(raw.to_vec()),
        target: Target::new(Scheme::Https, "shop.test", 443),
    };
    r.receive(&req, &mut cx());
    r
}

/// The request pane's bottom border row (side by side: the left half).
fn request_border(screen: &str) -> String {
    screen
        .lines()
        .find(|l| l.starts_with('┗'))
        .map(|l| l.chars().take_while(|c| *c != '┛').collect())
        .unwrap_or_default()
}

#[test]
fn narrow_borders_keep_the_fix_key_longest() {
    // ST0.b: classic-only, delete with the classic shell (the framed borders' titles and caveats)
    // C5 UX review #3: shorter forms before any cut, the key last to go.
    let mut r = tab_with(
        b"POST /api/login HTTP/1.1\r\nHost: shop.test\r\n\r\n{\"user\":\"alice\",\"pass\":\"xx\"}",
    );
    // B7: by default the border promises the fix instead of warning.
    let border = request_border(&draw_tool_classic(&r, 140, 24));
    assert!(
        border.contains("Length 28 added on cast · menu: Auto length") && !border.contains('!'),
        "{border}"
    );
    length_as_written(&mut r);
    let screen = draw_tool_classic(&r, 80, 24);
    let border = request_border(&screen);
    assert!(border.contains("! No length · M-K"), "{border}");
    insta::assert_snapshot!("recast_length_missing_80x24", screen);
    // A little wider, the key keeps its verb.
    let border = request_border(&draw_tool_classic(&r, 100, 24));
    assert!(border.contains("! No length · M-K fixes"), "{border}");
    // Wide enough: the full copy.
    let wide = request_border(&draw_tool_classic(&r, 140, 24));
    assert!(
        wide.contains("! No Content-Length · body 28 B · M-K fixes"),
        "{wide}"
    );
    // Stale value at 80 columns. QA-196: the position drops its byte counts
    // before the caveat is cut, so the short form with its `M-K fixes` key
    // fits even here.
    r = stale_tab();
    let border = request_border(&draw_tool_classic(&r, 80, 24));
    assert!(border.contains("! Length 3 ≠ 17 · M-K fixes"), "{border}");
    let border = request_border(&draw_tool_classic(&r, 100, 24));
    assert!(border.contains("! Length 3 ≠ 17 · M-K fixes"), "{border}");
}

#[test]
fn length_caveats_narrow_longest_first() {
    use hexe_core::http::{DeclaredLength, LengthMismatch};
    let m = |declared| LengthMismatch { declared, body: 17 };
    let k = Some("M-K");
    assert_eq!(
        crate::tools::border::length_caveats(&m(DeclaredLength::Value(3)), false, k),
        [
            "! Content-Length 3 ≠ body 17 · M-K fixes",
            "! Length 3 ≠ 17 · M-K fixes",
            "! Length 3≠17 · M-K",
        ]
    );
    assert_eq!(
        crate::tools::border::length_caveats(&m(DeclaredLength::Missing), false, k),
        [
            "! No Content-Length · body 17 B · M-K fixes",
            "! No length · M-K fixes",
            "! No length · M-K",
        ]
    );
    assert_eq!(
        crate::tools::border::length_caveats(&m(DeclaredLength::Invalid), false, k).last(),
        Some(&"! Bad length · M-K".to_owned())
    );
    assert_eq!(
        crate::tools::border::length_caveats(&m(DeclaredLength::Repeated), false, k).last(),
        Some(&"! 2× length · M-K".to_owned())
    );
    // B7: with the fix on cast on (the default) every form that has the
    // room names the switch that keeps the length as written: its key
    // when it has one, else the request menu's row.
    let k = Some("M-L");
    assert_eq!(
        crate::tools::border::length_caveats(&m(DeclaredLength::Missing), true, k),
        [
            "Content-Length: 17 added on cast · M-L keeps it as written",
            "Length 17 added on cast · M-L keeps it",
            "Content-Length: 17 added on cast",
            "Length 17 added on cast",
            "Length +17",
        ]
    );
    assert_eq!(
        crate::tools::border::length_caveats(&m(DeclaredLength::Value(3)), true, None),
        [
            "Content-Length 3 → 17 on cast · menu: Auto length keeps it as written",
            "Length 3 → 17 on cast · menu: Auto length",
            "Content-Length 3 → 17 on cast",
            "Length 3 → 17 on cast",
            "Length 3→17",
        ]
    );
    // Repeated lengths: the cast leaves one.
    assert_eq!(
        crate::tools::border::length_caveats(&m(DeclaredLength::Repeated), true, k)[1],
        "Length → one, 17 on cast · M-L keeps it"
    );
}

/// B7 review: the pre-cast cue names the switch. The action ships without
/// a key, so the cue names the request menu's row (the same words as the
/// row); a key the user binds shows instead. A hand-set length and a
/// repeated one both get the cue, and the fix does what it says.
#[test]
fn the_cast_cue_says_how_to_keep_the_length_as_written() {
    // ST0.a: lens differs — the status line picks the shortest length cue (`Length 3→17` at 120 cells, never the switch), QA-2759
    let raw = b"POST /a HTTP/1.1\r\nHost: shop.test\r\nContent-Length: 3\r\n\r\nuser=alice";
    let mut r = tab_with(raw);
    let screen = draw_tool_classic(&r, 200, 24);
    assert!(
        screen.contains("Content-Length 3 → 10 on cast · menu: Auto length keeps it as written"),
        "{screen}"
    );
    // The row it names is in the request's menu, ticked.
    assert_eq!(crate::tools::border::KEEP_LENGTH_ROW, "Auto length");
    // Narrower: the switch is still named before the bare forms.
    let border = request_border(&draw_tool_classic(&r, 140, 24));
    assert!(
        border.contains("Length 3 → 10 on cast · menu: Auto length"),
        "{border}"
    );
    // Turned off: the length is cast as written and the cue is the warning.
    length_as_written(&mut r);
    let id = active(&r).id();
    r.fix_length_before_send(id);
    assert_eq!(active_ui(&r).request.message().as_bytes(), raw);

    // Repeated lengths: the cue says one is left, and one is.
    let dup = b"POST /a HTTP/1.1\r\nHost: shop.test\r\nContent-Length: 3\r\nContent-Length: 99\r\n\r\nuser=alice";
    let mut r = tab_with(dup);
    let screen = draw_tool_classic(&r, 200, 24);
    assert!(
        screen.contains("Content-Length → one, 10 on cast · menu: Auto length"),
        "{screen}"
    );
    let id = active(&r).id();
    r.fix_length_before_send(id);
    assert_eq!(
        active_ui(&r).request.message().as_bytes(),
        b"POST /a HTTP/1.1\r\nHost: shop.test\r\nContent-Length: 10\r\n\r\nuser=alice"
    );

    // An unusual `Transfer-Encoding` spelling: no cue, nothing rewritten.
    let te = b"POST /a HTTP/1.1\r\nHost: shop.test\r\nContent-Length: 3\r\nTransfer-Encoding : chunked\r\n\r\n4\r\nuser\r\n0\r\n\r\n";
    let mut r = tab_with(te);
    assert!(!draw_tool_classic(&r, 200, 24).contains("on cast"));
    let id = active(&r).id();
    r.fix_length_before_send(id);
    assert_eq!(active_ui(&r).request.message().as_bytes(), te);
}

/// B7: on by default, the fix touches nothing the opt-in fix left alone:
/// no body and no length, a `Transfer-Encoding`, an HTTP/2 request with no
/// length. The border promises nothing either.
#[test]
fn the_default_fix_leaves_bodiless_chunked_and_http2_requests_alone() {
    let cases: [&[u8]; 3] = [
        b"GET /a HTTP/1.1\r\nHost: shop.test\r\n\r\n",
        b"POST /a HTTP/1.1\r\nHost: shop.test\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nuser\r\n0\r\n\r\n",
        b"POST /a HTTP/2\r\nHost: shop.test\r\n\r\nuser=alice",
    ];
    for raw in cases {
        let mut r = tab_with(raw);
        assert!(active(&r).options().update_content_length);
        let id = active(&r).id();
        r.fix_length_before_send(id);
        assert_eq!(active_ui(&r).request.message().as_bytes(), raw);
        // ST0.a: lens differs — the status line's short cue drops `on cast`, QA-2759
        let screen = draw_tool_classic(&r, 140, 24);
        assert!(!screen.contains("on cast"), "{screen}");
        assert_eq!(r.hints(), REQUEST_HINTS);
    }
}

#[test]
fn http2_requests_need_no_content_length() {
    // ST0.a: lens differs — the status line picks the shortest length cue (`Length 3→17` at 120 cells, never the switch), QA-2759
    // QA C5 low finding: HTTP/2 frames the body, so a missing length is
    // normal there; a wrong one still warns.
    let r = tab_with(b"POST /a HTTP/2\r\nHost: shop.test\r\n\r\nuser=alice");
    assert!(!draw_tool_classic(&r, 140, 24).contains("Content-Length"));
    assert_eq!(r.hints(), REQUEST_HINTS);
    let mut r =
        tab_with(b"POST /a HTTP/2\r\nHost: shop.test\r\nContent-Length: 3\r\n\r\nuser=alice");
    assert!(draw_tool_classic(&r, 140, 24).contains("Length 3 → 10 on cast"));
    length_as_written(&mut r);
    assert!(draw_tool_classic(&r, 140, 24).contains("! Content-Length 3 ≠ body 10"));
    assert_eq!(r.hints(), REQUEST_LENGTH_HINTS);
}

// ---- L7: session templates ---------------------------------------------------

mod l7 {
    use hexe_core::assets::HostId;
    use hexe_core::history::HistoryId;
    use hexe_core::recast::template::{
        PlainWhy, TemplateCandidate, TemplateMode, TemplateSource, Templated,
    };

    use super::*;
    use crate::engine::template::TemplateReply;
    use crate::tools::recast::template::{notice_text, Asked, TabTemplate};

    const URL: &str = "https://app.example/account?tab=1";
    const SESSION_REQ: &str = "GET /account?tab=1 HTTP/1.1\r\nHost: app.example\r\nUser-Agent: Mozilla/5.0\r\nCookie: sid=abc123\r\nAuthorization: Bearer t0k\r\n\r\n";
    const PLAIN_REQ: &str = "GET /account?tab=1 HTTP/1.1\r\nHost: app.example\r\nAccept: */*\r\nConnection: close\r\n\r\n";

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn candidate(id: i64, path: &str, session: bool) -> TemplateCandidate {
        TemplateCandidate {
            id: HistoryId(id),
            tool: ToolSource::Proxy,
            method: "GET".into(),
            path: path.into(),
            status: Some(200),
            started: at(43_380),
            session,
            cookie: session,
            authorization: session,
        }
    }

    fn history_source() -> TemplateSource {
        TemplateSource::History {
            id: HistoryId(1234),
            tool: ToolSource::Proxy,
            method: "GET".into(),
            path: "/account".into(),
            started: at(43_380),
            status: Some(200),
            carried: vec!["Cookie".into(), "Authorization".into()],
            picked: false,
        }
    }

    fn reply(
        source: TemplateSource,
        request: &str,
        candidates: Vec<TemplateCandidate>,
    ) -> TemplateReply {
        let mut target = Target::new(Scheme::Https, "192.0.2.10", 443);
        target.sni_override = Some("app.example".into());
        TemplateReply {
            url: URL.into(),
            host_id: HostId(1),
            built: Templated {
                request: HttpMessage::request(request.as_bytes().to_vec()),
                target,
                source,
                candidates,
            },
        }
    }

    fn answer(r: &mut Recast, asked: Asked, result: Result<TemplateReply, String>) -> Vec<String> {
        r.expect_template(77, asked);
        let mut c = cx();
        r.on_engine(
            &EngineNotice::RecastTemplate {
                request: 77,
                result: result.map(Box::new),
            },
            &mut c,
        );
        toasts(&c.take_requests())
    }

    fn opened() -> Recast {
        let mut r = Recast::default();
        let said = answer(
            &mut r,
            Asked::Open,
            Ok(reply(
                history_source(),
                SESSION_REQ,
                vec![
                    candidate(1234, "/account", true),
                    candidate(1201, "/static/app.js", false),
                ],
            )),
        );
        assert_eq!(said, ["Sent to Recast #1 · {recast.switch_to} shows it"]);
        r
    }

    fn menu_of(reqs: &[AppRequest]) -> crate::menu::Menu {
        let [AppRequest::OpenOverlay(o)] = reqs else {
            panic!("{reqs:?}");
        };
        let crate::app::Overlay::Menu(m) = o.as_ref() else {
            panic!("not a menu");
        };
        m.clone()
    }

    fn plain_tab(why: PlainWhy) -> TabTemplate {
        TabTemplate {
            url: URL.into(),
            host_id: HostId(1),
            source: TemplateSource::Plain(why),
            candidates: Vec::new(),
            built: Vec::new(),
        }
    }

    #[test]
    fn send_url_needs_the_engine_and_never_sends() {
        let mut r = Recast::default();
        let mut c = cx();
        let a = Action::SendUrlToRecast {
            url: URL.into(),
            host_id: HostId(1),
        };
        assert_eq!(r.handle(&a, &mut c), Handled::Yes);
        assert_eq!(
            toasts(&c.take_requests()),
            ["The engine is still starting · try again"]
        );
        assert!(r.set.is_empty());
        // Not bindable: rows dispatch it.
        assert!(!a.is_bindable());
        assert!(Action::RecastTemplateChange.is_bindable());
        assert_eq!(
            Action::from_id("recast.template_change"),
            Some(Action::RecastTemplateChange)
        );
    }

    #[test]
    fn a_reply_opens_a_tab_with_the_template_and_sends_nothing() {
        let mut r = opened();
        let tab = active(&r);
        assert_eq!(
            String::from_utf8_lossy(tab.request().as_bytes()),
            SESSION_REQ
        );
        let t = tab.target().cloned();
        assert_eq!(t.as_ref().map(|t| t.host.as_str()), Some("192.0.2.10"));
        assert!(!tab.is_sending());
        assert!(tab.history().is_empty());
        let ui = &r.tabs[&tab.id()];
        assert!(!ui.edited);
        let Some(tt) = ui.template.as_ref() else {
            panic!("no template")
        };
        assert_eq!(
            notice_text(tt),
            (
                "Template: #1234 GET /account · proxy 12:03 · Cookie, Authorization carried"
                    .to_owned(),
                true
            )
        );
        // A stale or unknown answer is ignored.
        let mut c = cx();
        r.on_engine(
            &EngineNotice::RecastTemplate {
                request: 999,
                result: Err("x".into()),
            },
            &mut c,
        );
        assert!(toasts(&c.take_requests()).is_empty());
        assert_eq!(r.set.tabs().len(), 1);
    }

    #[test]
    fn errors_and_empty_states_say_what_happened() {
        let mut r = Recast::default();
        assert_eq!(
            answer(&mut r, Asked::Open, Err("Not a usable URL: bad".into())),
            ["Not opened · Not a usable URL: bad"]
        );
        assert!(r.set.is_empty());
        let plain = reply(
            TemplateSource::Plain(PlainWhy::NoHistory),
            PLAIN_REQ,
            Vec::new(),
        );
        answer(&mut r, Asked::Open, Ok(plain));
        let id = active(&r).id();
        let Some(tt) = r.tabs[&id].template.as_ref() else {
            panic!("no template")
        };
        assert_eq!(
            notice_text(tt),
            (
                "No history for this origin · plain request · browse it to carry your session"
                    .to_owned(),
                false
            )
        );
        // Alt+T has nothing to offer.
        let mut c = cx();
        r.handle(&Action::RecastTemplateChange, &mut c);
        assert_eq!(
            toasts(&c.take_requests()),
            ["No history for this origin · browse it to carry your session"]
        );
        for (why, text) in [
            (
                PlainWhy::OutOfScope,
                "History for this origin is out of scope · plain request",
            ),
            (PlainWhy::Chosen, "Template: plain GET (no session)"),
            (
                PlainWhy::Setting,
                "Template: plain GET · url_template = \"plain\"",
            ),
            (PlainWhy::Unavailable, "History unavailable · plain request"),
        ] {
            assert_eq!(notice_text(&plain_tab(why)).0, text);
        }
        let ffuf = TabTemplate {
            source: TemplateSource::Ffuf {
                job: hexe_core::jobs::JobId(7),
                carried: Vec::new(),
            },
            ..plain_tab(PlainWhy::Chosen)
        };
        assert_eq!(
            notice_text(&ffuf),
            (
                "Template: ffuf job #7 · no session headers".to_owned(),
                true
            )
        );
        // A tab not opened from a URL has no template to change.
        let mut r = one_tab();
        let mut c = cx();
        r.handle(&Action::RecastTemplateChange, &mut c);
        assert_eq!(
            toasts(&c.take_requests()),
            ["Only for tabs opened from a URL · Target sends them"]
        );
    }

    #[test]
    fn the_picker_lists_candidates_then_plain_and_a_pick_rebuilds() {
        let mut r = opened();
        let mut c = cx();
        r.handle(&Action::RecastTemplateChange, &mut c);
        let m = menu_of(&c.take_requests());
        assert_eq!(
            m.actions(),
            [
                Action::RecastTemplatePick(Some(HistoryId(1234))),
                Action::RecastTemplatePick(Some(HistoryId(1201))),
                Action::RecastTemplatePick(None),
            ]
        );
        assert_eq!(
            m.entries().first().map(|e| e.label().to_owned()),
            Some("#1234 GET /account · Cookie, Auth · 200 · proxy 12:03".to_owned())
        );
        // Without the engine a pick cannot be built.
        let mut c = cx();
        r.handle(&Action::RecastTemplatePick(None), &mut c);
        assert_eq!(
            toasts(&c.take_requests()),
            ["The engine is still starting · try again"]
        );
        // The answer rebuilds the request as one undoable edit.
        let id = active(&r).id();
        let said = answer(
            &mut r,
            Asked::Rebuild(id),
            Ok(reply(
                TemplateSource::Plain(PlainWhy::Chosen),
                PLAIN_REQ,
                vec![candidate(1234, "/account", true)],
            )),
        );
        assert_eq!(said, ["Template changed · {editor.undo} undoes it"]);
        assert_eq!(
            String::from_utf8_lossy(active(&r).request().as_bytes()),
            PLAIN_REQ
        );
        assert!(r.tabs[&id].edited);
        assert!(matches!(
            r.tabs[&id].template.as_ref().map(|t| &t.source),
            Some(TemplateSource::Plain(PlainWhy::Chosen))
        ));
        let mut c = cx();
        r.handle(&Action::Undo, &mut c);
        assert_eq!(
            String::from_utf8_lossy(active(&r).request().as_bytes()),
            SESSION_REQ
        );
        // An answer for a closed tab only says so.
        let said = answer(
            &mut r,
            Asked::Rebuild(TabId(99)),
            Ok(reply(
                TemplateSource::Plain(PlainWhy::Chosen),
                PLAIN_REQ,
                Vec::new(),
            )),
        );
        assert_eq!(said, ["That Recast tab was closed"]);
        // A fresh candidate list opens the picker with it and leaves the
        // request alone.
        r.expect_template(78, Asked::Picker(id));
        let mut c = cx();
        r.on_engine(
            &EngineNotice::RecastTemplate {
                request: 78,
                result: Ok(Box::new(reply(
                    TemplateSource::Plain(PlainWhy::Chosen),
                    PLAIN_REQ,
                    vec![candidate(1300, "/new", true)],
                ))),
            },
            &mut c,
        );
        assert_eq!(menu_of(&c.take_requests()).actions().len(), 2);
        assert_eq!(
            String::from_utf8_lossy(active(&r).request().as_bytes()),
            SESSION_REQ
        );
    }

    /// QA-218: undoing a template application reverts the request bytes AND
    /// the notice row stops claiming the template, and the stale "Template
    /// changed" toast is replaced by one saying the request was reverted.
    #[test]
    fn undo_of_a_template_pick_restores_the_notice_and_toast() {
        let mut r = opened();
        let id = active(&r).id();
        // Pick a different (plain) template: the request is rebuilt and the
        // row names it.
        let said = answer(
            &mut r,
            Asked::Rebuild(id),
            Ok(reply(
                TemplateSource::Plain(PlainWhy::Chosen),
                PLAIN_REQ,
                vec![candidate(1234, "/account", true)],
            )),
        );
        assert_eq!(said, ["Template changed · {editor.undo} undoes it"]);
        let tt = r.tabs[&id].template.clone().expect("template");
        assert!(tt.matches(PLAIN_REQ.as_bytes()));
        assert_eq!(notice_text(&tt).0, "Template: plain GET (no session)");
        // Ctrl+Z: the bytes revert, the row stops claiming the template, and
        // the stale toast is corrected.
        let mut c = cx();
        r.handle(&Action::Undo, &mut c);
        assert_eq!(
            String::from_utf8_lossy(active(&r).request().as_bytes()),
            SESSION_REQ
        );
        assert_eq!(
            toasts(&c.take_requests()),
            ["Request reverted · no longer the template shown"]
        );
        let bytes = active(&r).request().as_bytes().to_vec();
        assert!(!r.tabs[&id]
            .template
            .as_ref()
            .expect("template")
            .matches(&bytes));
        let screen = draw(&app_with(r), 100, 24);
        assert!(
            screen.lines().any(|l| l.contains("no longer the template")),
            "{screen}"
        );
        assert!(
            !screen.lines().any(|l| l.contains("Template: plain GET")),
            "{screen}"
        );
    }

    /// L7 UX review 4: the picker names the headers a row carries.
    #[test]
    fn picker_rows_name_cookie_and_auth() {
        let mut only_cookie = candidate(5, "/a", true);
        only_cookie.authorization = false;
        let mut only_auth = candidate(6, "/b", true);
        only_auth.cookie = false;
        let source = history_source();
        let cands = [only_cookie, only_auth, candidate(7, "/c", false)];
        let m = crate::tools::recast::template::picker(
            &crate::tools::recast::template::TemplateTabView {
                source: &source,
                candidates: &cands,
            },
        );
        let labels: Vec<String> = m.entries().iter().map(|e| e.label().to_owned()).collect();
        assert_eq!(labels[0], "#5 GET /a · Cookie · 200 · proxy 12:03");
        assert_eq!(labels[1], "#6 GET /b · Auth · 200 · proxy 12:03");
        assert_eq!(labels[2], "#7 GET /c · 200 · proxy 12:03");
    }

    /// L7 UX review 1: at 80×24 `carried` and the key survive; the time
    /// goes first, then the header list shortens, then the path is cut.
    #[test]
    fn the_notice_row_keeps_carried_when_narrow() {
        use crate::tools::recast::template::notice_fit;
        let r = opened();
        let Some(t) = r.tabs[&active(&r).id()].template.clone() else {
            panic!("no template")
        };
        let full = "Template: #1234 GET /account · proxy 12:03 · Cookie, Authorization carried";
        assert_eq!(notice_fit(&t, 200), full);
        assert_eq!(
            notice_fit(&t, 70),
            "Template: #1234 GET /account · Cookie, Authorization carried"
        );
        assert_eq!(
            notice_fit(&t, 50),
            "Template: #1234 GET /account · Cookie +1 carried"
        );
        let cut = notice_fit(&t, 44);
        assert!(cut.ends_with("· Cookie +1 carried"), "{cut}");
        assert!(crate::ui::width(&cut) <= 44, "{cut}");
        let screen = draw(&app_with(r), 80, 24);
        let row = screen
            .lines()
            .find(|l| l.contains("Template: #1234"))
            .unwrap_or_default();
        assert!(
            row.contains("carried") && row.contains("M-T change"),
            "{row}"
        );
    }

    /// L7 UX review 5: Alt+T on a tab whose origin has no history says
    /// how to get some, and opens nothing.
    #[test]
    fn alt_t_with_no_history_toasts_how_to_get_some() {
        let mut r = Recast::default();
        answer(
            &mut r,
            Asked::Open,
            Ok(reply(
                TemplateSource::Plain(PlainWhy::NoHistory),
                PLAIN_REQ,
                Vec::new(),
            )),
        );
        let mut c = cx();
        assert_eq!(
            r.handle(&Action::RecastTemplateChange, &mut c),
            Handled::Yes
        );
        let reqs = c.take_requests();
        assert_eq!(
            toasts(&reqs),
            ["No history for this origin · browse it to carry your session"]
        );
        assert!(!reqs.iter().any(|q| matches!(q, AppRequest::OpenOverlay(_))));
    }

    #[test]
    fn config_sets_the_automatic_mode() {
        let mut r = Recast::default();
        let cfg = match crate::config::from_sources(
            std::path::Path::new("/nonexistent/hexe-test"),
            &crate::config::Sources {
                config: Some("[target]\nurl_template = \"plain\"\n".to_owned()),
                keymap: None,
                theme: None,
            },
        ) {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        r.config_applied(&std::sync::Arc::new(cfg), &mut cx());
        assert_eq!(r.url_template, TemplateMode::Plain);
    }

    #[test]
    fn snapshot_template_notice_and_picker() {
        for (w, h) in [(80, 24), (200, 60)] {
            let mut s = app_with(opened());
            insta::assert_snapshot!(format!("recast_template_notice_{w}x{h}"), draw(&s, w, h));
            s.apply(Action::RecastTemplateChange);
            assert!(matches!(s.overlay, Some(crate::app::Overlay::Menu(_))));
            insta::assert_snapshot!(format!("recast_template_picker_{w}x{h}"), draw(&s, w, h));
        }
        let mut r = Recast::default();
        answer(
            &mut r,
            Asked::Open,
            Ok(reply(
                TemplateSource::Plain(PlainWhy::NoHistory),
                PLAIN_REQ,
                Vec::new(),
            )),
        );
        insta::assert_snapshot!(
            "recast_template_no_history_80x24",
            draw(&app_with(r), 80, 24)
        );
    }

    #[test]
    fn a_click_on_the_notice_row_opens_the_picker() {
        let s = app_with(opened());
        let mut term = match Terminal::new(TestBackend::new(80, 24)) {
            Ok(t) => t,
            Err(e) => panic!("{e}"),
        };
        let mut hits = HitMap::new();
        if let Err(e) = term.draw(|f| hits = crate::ui::render(&s, f)) {
            panic!("{e}");
        }
        let screen = screen_text(term.backend().buffer());
        let Some(row) = screen.lines().position(|l| l.contains("Template: #1234")) else {
            panic!("{screen}");
        };
        let row = u16::try_from(row).unwrap_or(0);
        let change = HitTarget::Button(Box::new(Action::RecastTemplateChange));
        assert_eq!(hits.hit(10, row), Some(&change));
        assert_eq!(hits.hit(78, row), Some(&change));
    }
}

#[path = "brief_tests.rs"]
mod brief_u4;

#[path = "bar_tests.rs"]
mod bar_q2;

#[path = "settings_tests.rs"]
mod settings_q4;

#[path = "group_tests.rs"]
mod group_q3;

#[path = "scope_man_tests.rs"]
mod scope_man;

#[path = "scry_tests.rs"]
mod scry_lens;

#[path = "pivot_tests.rs"]
mod pivot_eg5;

/// AP6 §17: an Apprentice title is marked in the strip, restored by the
/// action, and the operator's rename locks the tab; nothing is scheduled
/// for the namer without an engine (the namer off) or for an operator's tab.
#[test]
fn an_apprentice_title_is_marked_and_restorable() {
    let mut r = Recast::default();
    send_to(&mut r, "/cart", 80);
    send_to(&mut r, "/login", 80);
    let ids: Vec<TabId> = r.set.tabs().iter().map(RecastTab::id).collect();
    r.set.rename_by_apprentice(ids[0], "cart view", 1).unwrap();
    let titles = strip_titles(r.set.tabs(), 24, 10);
    assert_eq!(titles[0], format!("{APPRENTICE_TITLE_MARK}cart view"));
    assert_eq!(titles[1], "GET /login", "no marker on an automatic title");
    r.set.activate(ids[0]);
    let mut c = cx();
    r.handle(&Action::RecastTitleRestore, &mut c);
    assert_eq!(r.set.tab(ids[0]).unwrap().title(), "GET /cart");
    assert!(toasts(&c.take_requests())[0].starts_with("Automatic title restored"));
    assert!(r.set.rename_by_apprentice(ids[0], "again", 2).is_err());
    // Restoring a title nobody but the operator set says so.
    let mut c = cx();
    r.handle(&Action::RecastTitleRestore, &mut c);
    assert!(toasts(&c.take_requests())[0].contains("not the Apprentice's"));
    // Without an engine the namer is off: a finished cast schedules nothing.
    let c = cx();
    r.schedule_name(ids[1], &c);
    assert!(r.name_due.is_empty());
}

/// QA-2162: wherever a tab's title is shown it carries its origin marker:
/// the close-tab dialog, the group dialog, the bench menu; the rename field
/// edits the bare title.
#[test]
fn an_apprentice_title_keeps_its_marker_everywhere_it_is_shown() {
    let mut r = Recast::default();
    send_to(&mut r, "/reset/1", 80);
    r.set
        .rename_by_apprentice(TabId(1), "reset by id", 1)
        .unwrap();
    let marked = format!("{APPRENTICE_TITLE_MARK}reset by id");
    // The close-tab dialog.
    r.handle(&key('x'), &mut cx());
    let mut c = cx();
    r.handle(&Action::RecastCloseTab, &mut c);
    match c.take_requests().as_slice() {
        [AppRequest::Confirm(d)] => assert_eq!(d.message[1], marked),
        other => panic!("{other:?}"),
    }
    // The group dialog (state one names the item) and the bench menu.
    let mut app = crate::testkit::App::with_state(app_with(r), 160, 45);
    app.lens();
    app.act(Action::RecastGroup(crate::action::GroupCmd::Dialog));
    assert!(app.screen().contains(&marked), "{}", app.screen());
    app.keys("esc");
    // The rename field holds the bare title.
    app.act(Action::RecastRenameTab);
    assert!(app.screen().contains("reset by id"), "{}", app.screen());
    let recast = app
        .state
        .tools
        .get(ToolId::Recast.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Recast>());
    match recast.and_then(|r| r.modal.as_ref()) {
        Some(Modal::Rename { input, .. }) => assert_eq!(input.text(), "reset by id"),
        other => panic!("{other:?}"),
    }
}

/// Playtest #10 (QA-2324): a response `recast.json` kept only the head of
/// is read back from its history row when its attempt is shown: the
/// title says where it is meanwhile, then the whole body is on screen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_response_kept_by_reference_is_read_back_from_its_history_row() {
    use hexe_core::history::{HistoryId, NewEntry};
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let mut body = b"WHOLE-BODY-MARK ".to_vec();
    body.resize(200 * 1024, b'q');
    let mut raw = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
    raw.extend_from_slice(&body);
    let full = HttpMessage::response(raw);
    let mut r = one_tab();
    let request = active(&r).request().clone();
    let target = Target::new(Scheme::Https, "shop.test", 443);
    let ids = rig
        .engine
        .handle()
        .history()
        .unwrap()
        .insert(vec![NewEntry::new(
            ToolSource::Recast,
            target.clone(),
            request.clone(),
            Some(full.clone()),
        )])
        .await
        .unwrap();
    let row: HistoryId = ids[0].id;
    // The attempt as the engine reports it (rows recorded), then saved and
    // loaded again: the file keeps the head and the row only.
    begin(&mut r);
    let (id, send) = (active(&r).id(), active(&r).sending().unwrap());
    let mut item = HistoryItem::new(SystemTime::UNIX_EPOCH, target, request);
    item.response = Some(full);
    item.history_rows = vec![row.0];
    let ev = RecastEvent::Completed {
        tab: id,
        send,
        summary: SendSummary {
            status: Some(200),
            response_len: 0,
            elapsed: Duration::ZERO,
            redirects: 0,
        },
        item: Box::new(item),
        history_ids: vec![row],
    };
    r.on_engine(&EngineNotice::Recast(Box::new(ev)), &mut cx());
    let bytes = hexe_core::project::recast_file::encode(r.set()).unwrap();
    assert!(bytes.len() < 16 * 1024, "{} bytes", bytes.len());
    let saved = hexe_core::project::recast_file::decode(&bytes).unwrap();
    assert!(saved.tabs()[0].shown_not_kept().is_some());
    let mut again = Recast::default();
    again.restore(saved);
    let mut app = App::with_state(app_with(again), 120, 40);
    app.classic();
    assert!(
        app.screen().contains("body in Traffic #"),
        "{}",
        app.screen()
    );
    app.attach(&rig);
    app.wait_for_screen(&mut rig, "WHOLE-BODY-MARK").await;
    assert!(!app.screen().contains("not kept"), "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// UX-03-06 #4 (F-KC-12): an edited draft over earlier attempts says why
/// the response pane is empty instead of `No response yet`.
#[tokio::test]
async fn a_draft_over_attempts_says_why_the_response_is_empty() {
    let mut r = tab_with_response();
    let mut c = cx();
    r.handle(&named(Key::End), &mut c);
    r.handle(&key('x'), &mut c);
    let screen = draw_tool(&r, 120, 40);
    if active(&r).has_draft() && active(&r).response().is_none() {
        assert!(screen.contains("Edited since the last cast"), "{screen}");
        assert!(!screen.contains("No response yet"), "{screen}");
    }
}
