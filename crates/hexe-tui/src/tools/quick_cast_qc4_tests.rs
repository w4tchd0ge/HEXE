//! QC4 flow tests: Quick Cast's **Ask Apprentice…** row (enabled and with
//! its reason), the ask against a scripted loopback model (the
//! `propose_cast` card opens the configurator prefilled; editing and Run go
//! through the ordinary scope confirm, nothing sent before it), prose only,
//! an unreachable model, cancel, the operator having moved on (toast, the
//! card waits and opens on the request the ask was about), and the Cast
//! card in the Apprentice window. Snapshots at 80×24 and 120×40.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hexe_core::apprentice::handoff::{Asked, Handoff, HandoffState, Payload, ThreadRef};
use hexe_core::apprentice::{NoteSource, Tier};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::action::Action;
use crate::app::Overlay;
use crate::apprentice::{ApprenticeCmd as Cmd, CardButton};
use crate::engine::apprentice::{ApprenticeSnapshot, DriverConfig, DriverState, DriverView};
use crate::testkit::{assert_screen, App, RealEngine};
use crate::tools::quick_cast_form::{CastForm, Field, Kind};
use crate::tools::{AppRequest, ToolId};

const RAW: &[u8] = b"GET /?q=abc HTTP/1.1\r\nHost: a.test\r\n\r\n";
const T: Duration = Duration::from_secs(10);

fn a_test() -> Target {
    Target::new(Scheme::Https, "a.test", 443)
}

/// A Recast tab holding [`RAW`] going to `target`, `abc` selected.
fn recast_with_selection(app: &mut App, target: Target) {
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(RAW.to_vec()),
        target,
    });
    app.act(Action::SelectTab(crate::tools::tab::TabId(2)))
        .keys("ctrl+home right right right right right right right right");
    app.keys("shift+right shift+right shift+right");
    app.tick(10_000);
}

fn form(app: &App) -> Option<&CastForm> {
    match &app.state.overlay {
        Some(Overlay::CastForm(f)) => Some(f),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// A scripted model endpoint
// ---------------------------------------------------------------------------

/// One scripted answer: a full SSE body, or a connection held open.
#[derive(Clone)]
enum Reply {
    Sse(String),
    /// The same, held until the test releases it (the operator acts
    /// first; deterministic, no timing).
    Gated(String, Arc<tokio::sync::Notify>),
    Hang,
}

/// A loopback model: each connection gets the next reply; request bodies
/// are kept.
async fn model(replies: Vec<Reply>) -> (u16, Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let bodies = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = bodies.clone();
    let n = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let i = n.fetch_add(1, Ordering::SeqCst);
            let reply = replies.get(i).or(replies.last()).cloned();
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let head_end = loop {
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                    match s.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                };
                let head = String::from_utf8_lossy(&buf[..head_end]).to_ascii_lowercase();
                let len: usize = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(0);
                while buf.len() < head_end + len {
                    match s.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                seen.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[head_end..]).into_owned());
                if let Some(Reply::Gated(_, gate)) = &reply {
                    gate.notified().await;
                }
                match reply {
                    Some(Reply::Sse(body) | Reply::Gated(body, _)) => {
                        let r = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = s.write_all(r.as_bytes()).await;
                    }
                    Some(Reply::Hang) => {
                        let _ = s.read(&mut chunk).await;
                    }
                    None => {}
                }
            });
        }
    });
    (port, bodies)
}

fn sse(events: &[Value]) -> Reply {
    let mut body = String::new();
    for e in events {
        body.push_str(&format!("data: {e}\n\n"));
    }
    body.push_str("data: [DONE]\n\n");
    Reply::Sse(body)
}

fn call(name: &str, args: &Value) -> Value {
    json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [
        { "index": 0, "id": "c1", "function": { "name": name, "arguments": args.to_string() } }
    ] }, "finish_reason": "tool_calls" }] })
}

fn text(s: &str) -> Value {
    json!({ "choices": [{ "index": 0, "delta": { "content": s } }] })
}

fn done() -> Value {
    json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": "stop" }] })
}

fn proposal() -> Value {
    json!({
        "name": "Quote breakers",
        "rationale": "the value sits in a query parameter",
        "payloads": { "kind": "list", "items": ["'", "\"", "a,b"] },
        "insert": "append",
        "encoding": "context",
        "encode": ["url-encode"],
    })
}

/// An engine with the Apprentice running at Tier 1 and the built-in model
/// at `port`, and an app attached to it.
async fn rig(port: u16, w: u16, h: u16) -> (RealEngine, App) {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .apprentice()
        .start_tier(Some("127.0.0.1:0".parse().unwrap()), Tier::ReadOnly)
        .unwrap();
    let config = DriverConfig {
        endpoint: Some(
            hexe_core::apprentice::driver::endpoint::Endpoint::parse(&format!(
                "http://127.0.0.1:{port}/v1"
            ))
            .unwrap(),
        ),
        model: Some("qwen-test".into()),
        max_tasks: 2,
        ..DriverConfig::default()
    };
    let mut app = App::sized(w, h);
    app.state.driver_setup = config.clone();
    app.attach(&rig);
    handle.apprentice().set_driver_config(config);
    (rig, app)
}

async fn until(app: &mut App, rig: &mut RealEngine, mut f: impl FnMut(&App) -> bool) {
    let deadline = tokio::time::Instant::now() + T;
    while !f(app) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "never held; screen:\n{}",
            app.screen()
        );
        app.pump(rig, Duration::from_millis(20)).await;
        app.settle();
    }
}

fn toasts(app: &App) -> String {
    app.toast()
}

/// The screen with the engine's random listener ports masked (the status
/// line names the proxy listener), for a deterministic snapshot.
fn masked(app: &App) -> String {
    let screen = app.screen();
    let mut out = String::with_capacity(screen.len());
    let mut rest = screen.as_str();
    while let Some(i) = rest.find("127.0.0.1:") {
        let (head, tail) = rest.split_at(i + "127.0.0.1:".len());
        out.push_str(head);
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        // Always five cells whatever the port's length, so a port from a
        // narrower ephemeral range cannot shift the rest of the line.
        out.push_str(if digits == 0 { "" } else { "NNNNN" });
        rest = &tail[digits..];
    }
    out.push_str(rest);
    out
}

/// Snapshots [`masked`] as `<name>_<w>x<h>`.
fn assert_masked(app: &App, name: &str) {
    let (w, h) = app.size();
    insta::assert_snapshot!(format!("{name}_{w}x{h}"), masked(app));
}

/// Clicks the Quick Cast menu's Ask row.
fn click_ask(app: &mut App) {
    app.act(Action::QuickCast);
    let (x, y) = app.find_text("Ask Apprentice…");
    app.click(x, y);
}

// ---------------------------------------------------------------------------
// The row
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_row_says_why_when_the_apprentice_is_off() {
    let mut rig = RealEngine::start().await;
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = App::sized(w, h);
        app.attach(&rig);
        recast_with_selection(&mut app, a_test());
        app.act(Action::QuickCast);
        let Some(Overlay::Menu(m)) = &app.state.overlay else {
            panic!("no menu");
        };
        let row = m.item(&Action::QuickCastAsk).expect("the row");
        assert_eq!(row.disabled, Some("the Apprentice is off"));
        assert!(row.explains, "reachable: Enter says why in full");
        assert_screen!(app, "quick_cast_ask_off");
        // Enter on it says so with the key that starts it; nothing starts.
        let (x, y) = app.find_text("Ask Apprentice…");
        app.click(x, y);
        let t = toasts(&app);
        assert!(t.contains("Ask Apprentice · Apprentice off"), "{t}");
        assert!(t.contains("opens it"), "{t}");
        // QA-2421: the fix is not cut off. Under the lens a toast over 48
        // cells is cut beside the anchors at 80 (UX-03-01, QA-2737); from
        // 100 columns it reads whole.
        app.resize(100, 30);
        app.settle();
        assert!(app.screen().contains("opens it"), "{}", app.screen());
        assert!(form(&app).is_none());
        app.pump(&mut rig, Duration::from_millis(20)).await;
    }
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_row_is_enabled_with_a_configured_model() {
    let (port, _) = model(vec![Reply::Hang]).await;
    for (w, h) in [(80, 24), (120, 40)] {
        let (mut rig, mut app) = rig(port, w, h).await;
        app.pump(&mut rig, Duration::from_millis(50)).await;
        recast_with_selection(&mut app, a_test());
        app.act(Action::QuickCast);
        let Some(Overlay::Menu(m)) = &app.state.overlay else {
            panic!("no menu");
        };
        assert_eq!(m.item(&Action::QuickCastAsk).unwrap().disabled, None);
        assert_masked(&app, "quick_cast_ask_ready");
        app.keys("esc");
        rig.engine.handle().apprentice().stop();
        rig.shutdown(Duration::from_secs(3)).await;
    }
}

// ---------------------------------------------------------------------------
// The ask, end to end
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_proposed_cast_opens_prefilled_and_runs_only_through_the_scope_confirm() {
    let (origin, hits) = crate::testkit::engine::counting_origin().await;
    // The answer is held until the waiting state was checked: on a loaded
    // machine the loopback model could otherwise answer (and the form
    // open) before the first assertion (QA-2414).
    let Reply::Sse(first) = sse(&[call("propose_cast", &proposal())]) else {
        unreachable!()
    };
    let gate = Arc::new(tokio::sync::Notify::new());
    let (port, bodies) = model(vec![
        Reply::Gated(first, gate.clone()),
        sse(&[text("Proposed a Cast."), done()]),
    ])
    .await;
    let (mut rig, mut app) = rig(port, 120, 40).await;
    app.pump(&mut rig, Duration::from_millis(50)).await;
    let target = Target::new(Scheme::Http, origin.ip().to_string(), origin.port());
    recast_with_selection(&mut app, target);
    click_ask(&mut app);
    assert!(app.state.cast_asking(), "{}", toasts(&app));
    assert!(
        toasts(&app).contains("Stop: ^P › Cancel Cast ask"),
        "{}",
        toasts(&app)
    );
    gate.notify_one();
    until(&mut app, &mut rig, |a| form(a).is_some()).await;

    // The card opened the configurator and nothing reached the target.
    app.pump(&mut rig, Duration::from_millis(100)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0, "a proposal sends nothing");
    let f = form(&app).unwrap();
    assert!(f.proposed);
    assert!(
        f.title().starts_with("Proposed Cast → 127.0.0.1:"),
        "{}",
        f.title()
    );
    assert_eq!(f.kind, Kind::List);
    assert_eq!(f.input(Field::Name).unwrap().text(), "Quote breakers");
    assert_eq!(f.input(Field::Items).unwrap().text(), "',\",a\\,b");
    assert_eq!(f.insert, hexe_core::cast::InsertMode::Append);
    assert_eq!(f.encode, vec!["url-encode"]);
    assert_eq!(f.source.span, hexe_core::http::Span::new(8, 11));
    assert!(!app.state.cast_asking());

    // What the model got: the prompt names the context and the host, the
    // selection travels in its capped field, propose_cast is offered.
    let first = bodies.lock().unwrap()[0].clone();
    assert!(first.contains("param.value"), "{first}");
    assert!(first.contains("Call propose_cast exactly once"), "{first}");
    assert!(first.contains("\\\"abc\\\""), "the selection: {first}");
    assert!(first.contains("\"propose_cast\""), "{first}");

    // The operator edits, then runs: the ordinary path asks about scope
    // first, and nothing reached the target before that key.
    app.keys("ctrl+a");
    app.type_text("Edited");
    app.act(Action::CastForm(
        crate::tools::quick_cast_form::CastFormClick::Run,
    ));
    app.wait_for_screen(&mut rig, "out of scope").await;
    assert_eq!(app.active(), ToolId::Ritual);
    assert!(
        app.screen().contains("Quick Cast: Edited"),
        "{}",
        app.screen()
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "nothing sent before the confirm"
    );
    // The card reads `opened`.
    let opened = rig
        .engine
        .handle()
        .apprentice()
        .snapshot()
        .handoffs
        .iter()
        .any(|h| matches!(h.payload, Payload::Cast(_)) && h.state == HandoffState::Opened);
    assert!(opened);
    rig.engine.handle().apprentice().stop();
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn prose_only_says_no_cast() {
    let (port, _) = model(vec![sse(&[text("Try a quote."), done()])]).await;
    let (mut rig, mut app) = rig(port, 120, 40).await;
    app.pump(&mut rig, Duration::from_millis(50)).await;
    recast_with_selection(&mut app, a_test());
    click_ask(&mut app);
    until(&mut app, &mut rig, |a| !a.state.cast_asking()).await;
    let t = toasts(&app);
    assert!(t.contains("Apprentice proposed no Cast"), "{t}");
    assert!(form(&app).is_none());
    rig.engine.handle().apprentice().stop();
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unreachable_model_says_why() {
    // A port nothing listens on, and held for the whole test: bound but not
    // listening, so connecting is refused and no other test can get it.
    let held = tokio::net::TcpSocket::new_v4().unwrap();
    held.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let port = held.local_addr().unwrap().port();
    let (mut rig, mut app) = rig(port, 120, 40).await;
    app.pump(&mut rig, Duration::from_millis(50)).await;
    recast_with_selection(&mut app, a_test());
    click_ask(&mut app);
    until(&mut app, &mut rig, |a| !a.state.cast_asking()).await;
    let t = toasts(&app);
    assert!(t.contains("Apprentice proposed no Cast · "), "{t}");
    rig.engine.handle().apprentice().stop();
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_ask_can_be_stopped_and_shows_while_it_waits() {
    let (port, _) = model(vec![Reply::Hang]).await;
    for (w, h) in [(80, 24), (120, 40)] {
        let (mut rig, mut app) = rig(port, w, h).await;
        app.pump(&mut rig, Duration::from_millis(50)).await;
        recast_with_selection(&mut app, a_test());
        click_ask(&mut app);
        assert!(app.state.cast_asking());
        // A second ask is refused with the key that stops the first.
        assert_eq!(
            app.state.cast_ask_blocked(),
            Some(crate::app::quick_cast_ask::ASK_BUSY)
        );
        app.settle();
        assert_masked(&app, "quick_cast_ask_waiting");
        app.act(Action::QuickCastAskCancel);
        assert!(!app.state.cast_asking());
        assert!(toasts(&app).contains("Stopped asking the Apprentice · no Cast"));
        app.pump(&mut rig, Duration::from_millis(100)).await;
        assert!(form(&app).is_none());
        rig.engine.handle().apprentice().stop();
        rig.shutdown(Duration::from_secs(3)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_card_for_an_operator_who_moved_on_waits_and_opens_on_the_asked_request() {
    // Held until the operator has moved on: the card arrives after that.
    let Reply::Sse(first) = sse(&[call("propose_cast", &proposal())]) else {
        unreachable!()
    };
    let gate = Arc::new(tokio::sync::Notify::new());
    let (port, _) = model(vec![
        Reply::Gated(first, gate.clone()),
        sse(&[text("Done."), done()]),
    ])
    .await;
    let (mut rig, mut app) = rig(port, 120, 40).await;
    app.pump(&mut rig, Duration::from_millis(50)).await;
    recast_with_selection(&mut app, a_test());
    click_ask(&mut app);
    // The operator goes to Proxy before the answer.
    app.act(Action::SelectTab(crate::tools::tab::TabId(1)));
    gate.notify_one();
    until(&mut app, &mut rig, |a| !a.state.cast_asking()).await;
    assert!(form(&app).is_none(), "nothing opens over another surface");
    let t = toasts(&app);
    assert!(t.contains("Apprentice proposed a Cast · "), "{t}");
    // The card waits in the window; Open as Quick Cast fires at the request
    // the ask was about (a.test), not at whatever is focused now.
    app.act(Action::Apprentice(Cmd::Toggle));
    let id = app
        .state
        .apprentice_snapshot
        .handoffs
        .iter()
        .find(|h| matches!(h.payload, Payload::Cast(_)))
        .map(|h| h.id)
        .unwrap();
    app.act(Action::Apprentice(Cmd::Press(id, CardButton::OpenCast)));
    let f = form(&app).expect("the form");
    assert_eq!(f.source.target, a_test());
    assert!(!matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    rig.engine.handle().apprentice().stop();
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---------------------------------------------------------------------------
// The card (a fixed snapshot, no engine)
// ---------------------------------------------------------------------------

fn cast_snapshot() -> ApprenticeSnapshot {
    let p = hexe_core::apprentice::cast_tool::propose_cast(proposal()).unwrap();
    let h = Handoff {
        id: 1,
        source: NoteSource::Apprentice,
        state: HandoffState::New,
        created_unix_ms: 0,
        updated_unix_ms: 0,
        asked: Some(Asked {
            prompt: Some("Quick Cast: …".into()),
            about: Some("request:23".into()),
            exchange: Some(1),
            step: None,
            thread: Some(ThreadRef {
                id: "task-1".into(),
                title: "Cast for param.value".into(),
            }),
        }),
        did: Vec::new(),
        payload: Payload::Cast(p.into()),
    };
    ApprenticeSnapshot {
        running: true,
        tier: Tier::ReadOnly,
        addr: Some("127.0.0.1:8072".parse().unwrap()),
        driver: DriverView {
            state: DriverState::Ready,
            endpoint_label: Some("127.0.0.1:11434".into()),
            model: Some("qwen".into()),
            ..DriverView::default()
        },
        handoffs: vec![Arc::new(h)].into(),
        needs_me: 1,
        ..ApprenticeSnapshot::default()
    }
}

#[test]
fn the_cast_card_and_the_prefilled_form() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = App::sized(w, h);
        recast_with_selection(&mut app, a_test());
        app.state.set_apprentice_snapshot(cast_snapshot());
        app.act(Action::Apprentice(Cmd::Toggle));
        let screen = app.screen();
        assert!(screen.contains("Cast"), "{screen}");
        assert!(screen.contains("[ Open as Quick Cast ]"), "{screen}");
        assert_screen!(app, "quick_cast_ask_card");
        app.act(Action::Apprentice(Cmd::Press(1, CardButton::OpenCast)));
        let f = form(&app).expect("the form");
        assert!(f.proposed);
        assert_eq!(f.source.target, a_test(), "the focused request");
        assert_screen!(app, "quick_cast_ask_form");
    }
    // No request to fire at: the button is off and says why.
    let mut app = App::sized(120, 40);
    app.state.set_apprentice_snapshot(cast_snapshot());
    app.act(Action::Apprentice(Cmd::Toggle));
    app.act(Action::Apprentice(Cmd::Press(1, CardButton::OpenCast)));
    assert!(form(&app).is_none());
    assert!(
        toasts(&app).contains("Open as Quick Cast needs a request"),
        "{}",
        toasts(&app)
    );
}
