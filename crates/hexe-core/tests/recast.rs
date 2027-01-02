//! Integration tests for the Recast engine against in-process origins on
//! ephemeral loopback ports (no internet).
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hexe_core::history::{HistoryOutcome, HistoryQuery, HistoryStore, StoreOptions, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::h1::{self, BodyReader};
use hexe_core::net::io::{BoxIo, BufConn};
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::recast::{
    CastGate, HistoryView, RecastEngine, RecastError, RecastEvent, RecastSet, RedirectPolicy,
    SendOutcome, TabId,
};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

const WAIT: Duration = Duration::from_secs(10);

type Handler = Arc<dyn Fn(&HttpMessage, u16) -> Vec<u8> + Send + Sync>;

/// An HTTP/1 origin that records every request it receives, byte for byte.
struct Origin {
    addr: SocketAddr,
    seen: Arc<Mutex<Vec<Vec<u8>>>>,
    conns: Arc<AtomicUsize>,
}

impl Origin {
    fn seen(&self) -> Vec<Vec<u8>> {
        self.seen.lock().unwrap().clone()
    }

    fn target(&self) -> Target {
        Target::new(Scheme::Http, "127.0.0.1", self.addr.port())
    }
}

/// `200 OK` whose body is the raw request received.
fn echo() -> Handler {
    Arc::new(|req: &HttpMessage, _| {
        let mut out =
            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", req.len()).into_bytes();
        out.extend_from_slice(req.as_bytes());
        out
    })
}

/// `/r3` → 302 `/r2` → 301 absolute `/r1` → 307 relative `final` → 200.
fn redirect_chain() -> Handler {
    Arc::new(|req: &HttpMessage, port: u16| {
        let path = String::from_utf8_lossy(req.path().unwrap_or_default()).into_owned();
        let redirect = |code: &str, loc: String| {
            format!("HTTP/1.1 {code}\r\nLocation: {loc}\r\nContent-Length: 0\r\n\r\n").into_bytes()
        };
        match path.as_str() {
            "/r3" => redirect("302 Found", "/r2".into()),
            "/r2" => redirect(
                "301 Moved Permanently",
                format!("http://127.0.0.1:{port}/d/r1"),
            ),
            "/d/r1" => redirect("307 Temporary Redirect", "final".into()),
            _ => b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ndone".to_vec(),
        }
    })
}

async fn spawn_origin(handler: Handler) -> Origin {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let conns = Arc::new(AtomicUsize::new(0));
    let (seen2, conns2) = (seen.clone(), conns.clone());
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            conns2.fetch_add(1, Ordering::SeqCst);
            let (seen, handler) = (seen2.clone(), handler.clone());
            tokio::spawn(async move {
                let io: BoxIo = Box::new(tcp);
                let mut conn = BufConn::new(io, None);
                loop {
                    let Ok(head) = h1::read_head(&mut conn, 1 << 20, true).await else {
                        return;
                    };
                    let msg = HttpMessage::request(head.clone());
                    let Ok(framing) = h1::request_framing(&msg) else {
                        return;
                    };
                    let mut reader = BodyReader::new(framing, 1 << 20);
                    let Ok(body) = h1::read_body_limited(&mut conn, &mut reader, usize::MAX).await
                    else {
                        return;
                    };
                    let mut raw = head.to_vec();
                    raw.extend_from_slice(&body.raw);
                    seen.lock().unwrap().push(raw.clone());
                    let resp = handler(&HttpMessage::request(raw), addr.port());
                    if conn.write_all(&resp).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    Origin { addr, seen, conns }
}

/// Accepts connections and never answers.
async fn spawn_silent() -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let conns = Arc::new(AtomicUsize::new(0));
    let c2 = conns.clone();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((tcp, _)) = listener.accept().await {
            c2.fetch_add(1, Ordering::SeqCst);
            held.push(tcp);
        }
    });
    (addr, conns)
}

fn client() -> Client {
    Client::new(ClientConfig::default()).unwrap()
}

async fn store() -> HistoryStore {
    HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap()
}

/// Applies a waited-for outcome to the tab, as the UI would.
fn finish(set: &mut RecastSet, id: TabId, out: &SendOutcome) {
    let tab = set.tab_mut(id).unwrap();
    let send = tab.sending().unwrap();
    assert!(tab.finish_send(send, out.item().cloned()));
}

async fn next_event(rx: &mut mpsc::UnboundedReceiver<RecastEvent>) -> RecastEvent {
    tokio::time::timeout(WAIT, rx.recv())
        .await
        .expect("event in time")
        .expect("channel open")
}

#[tokio::test]
async fn send_puts_exact_bytes_on_the_wire_and_records_history() {
    let origin = spawn_origin(echo()).await;
    let history = store().await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client())
        .with_history(history.clone())
        .with_events(tx);
    // Odd but valid bytes: lower-case and duplicate headers, odd spacing.
    let raw = b"POST /p?q=1 HTTP/1.1\r\nhost: anything\r\nX-A:  1\r\nx-a: 2\r\nContent-Length: 3\r\n\r\nabc";
    let mut set = RecastSet::new();
    let id = set.open_message(HttpMessage::request(raw.to_vec()), origin.target());

    let handle = engine.send(&mut set, id).unwrap();
    assert!(set.tab(id).unwrap().is_sending());
    assert!(matches!(
        engine.send(&mut set, id),
        Err(RecastError::AlreadySending(_))
    ));
    let started = next_event(&mut rx).await;
    let RecastEvent::Started { tab, summary, .. } = &started else {
        panic!("expected Started, got {started:?}");
    };
    assert_eq!(*tab, id);
    assert_eq!(
        summary,
        &format!("POST http://127.0.0.1:{}/p?q=1", origin.addr.port())
    );
    let event = next_event(&mut rx).await;
    let outcome = tokio::time::timeout(WAIT, handle.wait()).await.unwrap();

    assert_eq!(origin.seen(), vec![raw.to_vec()]);
    let SendOutcome::Completed { item, history_ids } = &outcome else {
        panic!("expected Completed, got {outcome:?}");
    };
    assert_eq!(item.request.as_bytes(), raw);
    let resp = item.response.as_ref().unwrap();
    assert_eq!(resp.status_code(), Some(200));
    assert_eq!(resp.body(), raw);
    assert!(item.timings.connect.is_some());
    assert!(item.timings.ttfb.is_some());
    assert!(item.timings.total > Duration::ZERO);
    assert!(item.elapsed >= item.timings.total);
    assert_eq!(history_ids.len(), 1);

    let RecastEvent::Completed {
        summary,
        item: ev_item,
        ..
    } = &event
    else {
        panic!("expected Completed, got {event:?}");
    };
    assert_eq!(summary.status, Some(200));
    assert_eq!(summary.response_len, resp.len());
    assert_eq!(ev_item, item);

    assert!(set.apply(&event));
    let tab = set.tab(id).unwrap();
    assert!(!tab.is_sending());
    assert_eq!(tab.history().len(), 1);
    assert_eq!(tab.view(), HistoryView::Entry(0));
    assert_eq!(tab.response(), Some(resp));

    let rec = history.get(history_ids[0]).await.unwrap().unwrap();
    assert_eq!(rec.summary.source, ToolSource::Recast);
    assert_eq!(rec.summary.outcome, HistoryOutcome::Completed);
    assert_eq!(rec.request.as_bytes(), raw);
    assert_eq!(rec.response.as_ref(), Some(resp));
    assert_eq!(rec.summary.port, origin.addr.port());
}

#[tokio::test]
async fn content_length_is_fixed_unless_switched_off() {
    let origin = spawn_origin(echo()).await;
    let engine = RecastEngine::new(client());
    let raw = b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\n\r\nhello";
    let mut set = RecastSet::new();
    let id = set.open_message(HttpMessage::request(raw.to_vec()), origin.target());

    // B7: a new tab has the fix on.
    assert!(set.tab(id).unwrap().options().update_content_length);
    // Off (the per-tab switch): the stale header goes out unchanged.
    set.tab_mut(id).unwrap().options_mut().update_content_length = false;
    let out = engine.send(&mut set, id).unwrap().wait().await;
    let item = out.item().unwrap();
    assert_eq!(item.request.as_bytes(), raw);
    assert_eq!(
        origin.seen()[0],
        b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\n\r\nhe"
    );
    finish(&mut set, id, &out);

    // On (the default): the sent (and recorded) bytes carry the corrected
    // length.
    set.tab_mut(id).unwrap().options_mut().update_content_length = true;
    set.tab_mut(id).unwrap().show(None);
    let out = engine.send(&mut set, id).unwrap().wait().await;
    let fixed = b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\n\r\nhello";
    assert_eq!(out.item().unwrap().request.as_bytes(), fixed);
    assert_eq!(origin.seen().last().unwrap(), fixed);
    // The draft itself is not rewritten.
    assert_eq!(set.tab(id).unwrap().draft().as_bytes(), raw);
}

#[tokio::test]
async fn cancel_in_flight() {
    let (addr, conns) = spawn_silent().await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let history = store().await;
    let engine = RecastEngine::new(client())
        .with_history(history.clone())
        .with_events(tx);
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request("GET / HTTP/1.1\r\nHost: x\r\n\r\n"),
        Target::new(Scheme::Http, "127.0.0.1", addr.port()),
    );
    let handle = engine.send(&mut set, id).unwrap();
    assert!(matches!(
        next_event(&mut rx).await,
        RecastEvent::Started { .. }
    ));
    // Wait until the request is actually in flight.
    tokio::time::timeout(WAIT, async {
        while conns.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert!(set.tab(id).unwrap().cancel_send());
    let event = next_event(&mut rx).await;
    assert_eq!(
        event,
        RecastEvent::Cancelled {
            tab: id,
            send: handle.send_id()
        }
    );
    assert_eq!(handle.wait().await, SendOutcome::Cancelled);
    assert!(set.apply(&event));
    let tab = set.tab(id).unwrap();
    assert!(!tab.is_sending());
    assert!(tab.history().is_empty());
    assert_eq!(history.len().await.unwrap(), 0);
}

#[tokio::test]
async fn tab_timeout_fails_the_send() {
    let (addr, _) = spawn_silent().await;
    let history = store().await;
    let engine = RecastEngine::new(client()).with_history(history.clone());
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request("GET / HTTP/1.1\r\nHost: x\r\n\r\n"),
        Target::new(Scheme::Http, "127.0.0.1", addr.port()),
    );
    set.tab_mut(id).unwrap().options_mut().timeout = Some(Duration::from_millis(200));
    let out = tokio::time::timeout(WAIT, engine.send(&mut set, id).unwrap().wait())
        .await
        .unwrap();
    let SendOutcome::Failed { item, history_ids } = &out else {
        panic!("expected Failed, got {out:?}");
    };
    assert!(item.timed_out);
    assert!(item.error.as_deref().unwrap().contains("timed out"));
    assert!(item.response.is_none());
    let rec = history.get(history_ids[0]).await.unwrap().unwrap();
    assert_eq!(rec.summary.outcome, HistoryOutcome::Failed);
    assert_eq!(rec.summary.source, ToolSource::Recast);

    finish(&mut set, id, &out);
    let tab = set.tab(id).unwrap();
    assert_eq!(tab.history().len(), 1);
    assert_eq!(tab.response(), None);
}

#[tokio::test]
async fn connect_failure_is_reported() {
    // A port nothing listens on, and held for the whole test: bound but not
    // listening, so connecting is refused and no other test can get it.
    let held = tokio::net::TcpSocket::new_v4().unwrap();
    held.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let port = held.local_addr().unwrap().port();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client()).with_events(tx);
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request("GET / HTTP/1.1\r\nHost: x\r\n\r\n"),
        Target::new(Scheme::Http, "127.0.0.1", port),
    );
    let _handle = engine.send(&mut set, id).unwrap();
    next_event(&mut rx).await;
    let event = next_event(&mut rx).await;
    let RecastEvent::Failed {
        error, timed_out, ..
    } = &event
    else {
        panic!("expected Failed, got {event:?}");
    };
    assert!(!timed_out);
    assert!(error.contains("connect"), "{error}");
    assert!(set.apply(&event));
    assert_eq!(
        set.tab(id).unwrap().history()[0].error.as_deref(),
        Some(error.as_str())
    );
}

#[tokio::test]
async fn follows_three_redirects_when_enabled() {
    let origin = spawn_origin(redirect_chain()).await;
    let history = store().await;
    let engine = RecastEngine::new(client()).with_history(history.clone());
    let mut set = RecastSet::new();
    let req = "POST /r3 HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 1\r\n\r\nx";
    let id = set.open_message(HttpMessage::request(req), origin.target());
    set.tab_mut(id).unwrap().options_mut().follow_redirects = RedirectPolicy::Always;

    let out = engine.send(&mut set, id).unwrap().wait().await;
    let SendOutcome::Completed { item, history_ids } = &out else {
        panic!("expected Completed, got {out:?}");
    };
    assert_eq!(item.request.as_bytes(), req.as_bytes());
    assert_eq!(item.response.as_ref().unwrap().status_code(), Some(302));
    assert_eq!(item.redirects.len(), 3);
    let final_resp = item.final_response().unwrap();
    assert_eq!(final_resp.status_code(), Some(200));
    assert_eq!(final_resp.body(), b"done");
    assert_eq!(history_ids.len(), 4);
    let seen = origin.seen();
    let lines: Vec<String> = seen
        .iter()
        .map(|r| {
            String::from_utf8_lossy(r)
                .lines()
                .next()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(
        lines,
        vec![
            "POST /r3 HTTP/1.1",
            "GET /r2 HTTP/1.1", // 302 after POST → GET
            "GET /d/r1 HTTP/1.1",
            "GET /d/final HTTP/1.1", // 307 keeps GET, relative resolved
        ]
    );
    // The body was dropped with the switch to GET.
    assert!(!String::from_utf8_lossy(&seen[1]).contains("Content-Length"));
    // The Host header follows the absolute redirect.
    let host = format!("Host: 127.0.0.1:{}", origin.addr.port());
    assert!(String::from_utf8_lossy(&seen[2]).contains(&host));

    let rows = history.query(HistoryQuery::default()).await.unwrap();
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|r| r.source == ToolSource::Recast));

    finish(&mut set, id, &out);
    assert_eq!(
        set.tab(id).unwrap().response().unwrap().status_code(),
        Some(200),
        "the final response is shown"
    );
}

#[tokio::test]
async fn redirects_are_not_followed_by_default_and_respect_max() {
    let origin = spawn_origin(redirect_chain()).await;
    let engine = RecastEngine::new(client());
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request("GET /r3 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"),
        origin.target(),
    );
    let out = engine.send(&mut set, id).unwrap().wait().await;
    let item = out.item().unwrap();
    assert!(item.redirects.is_empty());
    assert_eq!(item.final_response().unwrap().status_code(), Some(302));
    finish(&mut set, id, &out);

    let opts = set.tab_mut(id).unwrap().options_mut();
    opts.follow_redirects = RedirectPolicy::Always;
    opts.max_redirects = 1;
    let out = engine.send(&mut set, id).unwrap().wait().await;
    let item = out.item().unwrap();
    assert_eq!(item.redirects.len(), 1);
    assert_eq!(item.final_response().unwrap().status_code(), Some(301));
    assert_eq!(origin.seen().len(), 3);
}

#[tokio::test]
async fn same_origin_policy_stops_at_cross_origin_redirect() {
    let origin = spawn_origin(Arc::new(|_: &HttpMessage, _| {
        b"HTTP/1.1 302 Found\r\nLocation: http://elsewhere.invalid/\r\nContent-Length: 0\r\n\r\n"
            .to_vec()
    }))
    .await;
    let engine = RecastEngine::new(client());
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request("GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"),
        origin.target(),
    );
    set.tab_mut(id).unwrap().options_mut().follow_redirects = RedirectPolicy::SameOrigin;
    let out = engine.send(&mut set, id).unwrap().wait().await;
    assert!(matches!(out, SendOutcome::Completed { .. }));
    assert!(out.item().unwrap().redirects.is_empty());
}

#[tokio::test]
async fn send_to_recast_never_sends() {
    let origin = spawn_origin(echo()).await;
    let history = store().await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let _engine = RecastEngine::new(client())
        .with_history(history.clone())
        .with_events(tx);
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request("GET / HTTP/1.1\r\nHost: x\r\n\r\n"),
        origin.target(),
    );
    let dup = set.duplicate(id).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(origin.conns.load(Ordering::SeqCst), 0);
    assert!(origin.seen().is_empty());
    assert!(rx.try_recv().is_err());
    assert_eq!(history.len().await.unwrap(), 0);
    for t in [id, dup] {
        assert!(!set.tab(t).unwrap().is_sending());
        assert!(set.tab(t).unwrap().history().is_empty());
    }
}

#[test]
fn send_outside_a_runtime_is_an_error() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let engine = rt.block_on(async { RecastEngine::new(client()) });
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request("GET / HTTP/1.1\r\n\r\n"),
        Target::new(Scheme::Http, "127.0.0.1", 9),
    );
    assert!(matches!(
        engine.send(&mut set, id),
        Err(RecastError::NoRuntime)
    ));
    assert!(!set.tab(id).unwrap().is_sending());
    assert!(matches!(
        rt.block_on(async { engine.send(&mut set, TabId(99)).map(|_| ()) }),
        Err(RecastError::NoSuchTab(_))
    ));
}

/// QA (D-core): following a redirect to another origin (other port on the
/// same host) strips credentials; the same-origin hop before it keeps them.
#[tokio::test]
async fn cross_origin_redirect_strips_credentials() {
    let other = spawn_origin(echo()).await;
    let other_port = other.addr.port();
    let origin = spawn_origin(Arc::new(move |req: &HttpMessage, _| {
        let loc = if req.path() == Some(&b"/start"[..]) {
            "/hop".to_owned()
        } else {
            format!("http://127.0.0.1:{other_port}/landed")
        };
        format!("HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\n\r\n").into_bytes()
    }))
    .await;
    let engine = RecastEngine::new(client());
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request(
            "GET /start HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Basic c2VjcmV0\r\nCookie: session=secret\r\nProxy-Authorization: Basic cA==\r\nX-Keep: 1\r\n\r\n",
        ),
        origin.target(),
    );
    set.tab_mut(id).unwrap().options_mut().follow_redirects = RedirectPolicy::Always;
    let out = engine.send(&mut set, id).unwrap().wait().await;
    let item = out.item().unwrap();
    assert_eq!(item.redirects.len(), 2, "{out:?}");
    let first_hop = String::from_utf8_lossy(&origin.seen()[1]).into_owned();
    assert!(first_hop.contains("Cookie: session=secret"), "{first_hop}");
    let landed = String::from_utf8_lossy(&other.seen()[0]).into_owned();
    assert!(landed.starts_with("GET /landed "), "{landed}");
    for secret in ["Authorization", "Cookie", "secret"] {
        assert!(!landed.contains(secret), "{secret} leaked: {landed}");
    }
    assert!(landed.contains("X-Keep: 1"));
    // History records the bytes actually sent on each hop.
    assert_eq!(
        item.redirects[1].request.as_bytes(),
        other.seen()[0].as_slice()
    );
}

/// QA (D-core): a redirect loop stops at `max_redirects`.
#[tokio::test]
async fn redirect_loop_is_bounded() {
    let origin = spawn_origin(Arc::new(|_: &HttpMessage, _| {
        b"HTTP/1.1 302 Found\r\nLocation: /loop\r\nContent-Length: 0\r\n\r\n".to_vec()
    }))
    .await;
    let engine = RecastEngine::new(client());
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request("GET /loop HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"),
        origin.target(),
    );
    set.tab_mut(id).unwrap().options_mut().follow_redirects = RedirectPolicy::SameOrigin;
    let out = engine.send(&mut set, id).unwrap().wait().await;
    let item = out.item().unwrap();
    assert_eq!(item.redirects.len(), 10);
    assert_eq!(origin.seen().len(), 11);
    assert!(matches!(out, SendOutcome::Completed { .. }));
}

// ---- QA-1849: hops to another host or an internal address need a yes -------

/// `/go` → 302 to `http://localhost:<port>/landed` (another host than the
/// `127.0.0.1` cast to, and a loopback name).
fn to_localhost() -> Handler {
    Arc::new(|req: &HttpMessage, port: u16| {
        if req.path() == Some(&b"/go"[..]) {
            format!(
                "HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/landed\r\nContent-Length: 0\r\n\r\n"
            )
            .into_bytes()
        } else {
            b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ndone".to_vec()
        }
    })
}

/// "Follow redirects" on: the hop to `localhost` is held, never followed
/// silently; the attempt keeps the `302` and says why.
#[tokio::test]
async fn auto_follow_holds_a_hop_to_an_internal_name() {
    let origin = spawn_origin(to_localhost()).await;
    let engine = RecastEngine::new(client());
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request("GET /go HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"),
        origin.target(),
    );
    set.tab_mut(id).unwrap().options_mut().follow_redirects = RedirectPolicy::Always;
    let out = engine.send(&mut set, id).unwrap().wait().await;
    let item = out.item().unwrap();
    assert!(item.redirects.is_empty(), "{out:?}");
    let held = item.redirect_held.as_deref().unwrap();
    assert!(
        held.contains("localhost") && held.contains("loopback or private network"),
        "{held}"
    );
    assert_eq!(origin.seen().len(), 1, "the hop never went out");
}

/// A hand follow of that hop asks first (nothing sent); a yes to the name
/// still refuses its resolved loopback address until the confirm names it.
#[tokio::test]
async fn hand_follow_to_an_internal_hop_needs_consent_naming_the_address() {
    let origin = spawn_origin(to_localhost()).await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client()).with_events(tx);
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request("GET /go HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"),
        origin.target(),
    );
    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    while rx.try_recv().is_ok() {}
    // No consent: refused before anything is sent.
    let risk = match engine.follow_redirect(&mut set, id, |_, _| true, None) {
        Err(RecastError::RedirectNeedsConfirm(r)) => r,
        other => panic!("must ask first: {other:?}"),
    };
    assert_eq!(risk.target().host, "localhost");
    assert!(!set.tab(id).unwrap().is_sending());
    // Consent for another target is no consent.
    let wrong = hexe_core::recast::HopConsent {
        target: Target::new(Scheme::Http, "localhost", 1),
        ip: None,
    };
    assert!(matches!(
        engine.follow_redirect(&mut set, id, |_, _| true, Some(&wrong)),
        Err(RecastError::RedirectNeedsConfirm(_))
    ));
    assert_eq!(origin.seen().len(), 1);
    // A yes to the name: its resolved loopback address is still held.
    let consent = risk.consent();
    assert_eq!(consent.ip, None);
    let h = engine
        .follow_redirect(&mut set, id, |_, _| true, Some(&consent))
        .unwrap();
    h.wait().await;
    let held = loop {
        let ev = tokio::time::timeout(WAIT, rx.recv())
            .await
            .unwrap()
            .unwrap();
        set.apply(&ev);
        if let RecastEvent::RedirectHeld { risk, .. } = ev {
            break risk;
        }
        assert!(matches!(ev, RecastEvent::Started { .. }), "{ev:?}");
    };
    let ip = held.consent().ip.expect("names the resolved address");
    assert!(ip.is_loopback(), "{held}");
    assert!(held.to_string().contains(&ip.to_string()), "{held}");
    assert_eq!(origin.seen().len(), 1, "nothing dialled");
    assert_eq!(set.tab(id).unwrap().history().len(), 1, "no attempt");
    assert!(!set.tab(id).unwrap().is_sending());
    // A yes naming that address follows (when it is the one listening).
    if ip == std::net::IpAddr::from([127, 0, 0, 1]) {
        let out = engine
            .follow_redirect(&mut set, id, |_, _| true, Some(&held.consent()))
            .unwrap()
            .wait()
            .await;
        assert!(matches!(out, SendOutcome::Completed { .. }), "{out:?}");
        assert_eq!(origin.seen().len(), 2);
    }
}

// ---- Q4: follow a redirect by hand; the HTTP version per tab ---------------

/// Follow redirects off: the `302` is the attempt; `follow_redirect` sends
/// exactly the next hop as a new attempt, after `allow` passed, and never
/// further; a refused hop sends nothing.
#[tokio::test]
async fn follow_redirect_sends_one_hop_as_a_new_attempt_after_the_check() {
    let origin = spawn_origin(redirect_chain()).await;
    let engine = RecastEngine::new(client());
    let mut set = RecastSet::new();
    let req = "GET /r3 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
    let id = set.open_message(HttpMessage::request(req), origin.target());
    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    assert_eq!(set.tab(id).unwrap().history().len(), 1);
    assert_eq!(origin.seen().len(), 1, "off: not followed");

    // A refused hop: nothing sent, nothing in flight.
    let refused = engine.follow_redirect(&mut set, id, |_, _| false, None);
    assert!(
        matches!(refused, Err(RecastError::OutOfScope(_))),
        "{refused:?}"
    );
    assert!(!set.tab(id).unwrap().is_sending());
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(origin.conns.load(Ordering::SeqCst), 1);

    // Allowed: one hop, `/r2`, as attempt 2 — the 301 it gets is not
    // followed further.
    let mut checked = Vec::new();
    let out = engine
        .follow_redirect(
            &mut set,
            id,
            |t, r| {
                checked.push((t.clone(), r.path().unwrap_or_default().to_vec()));
                true
            },
            None,
        )
        .unwrap()
        .wait()
        .await;
    assert_eq!(checked.len(), 1);
    assert_eq!(checked[0].1, b"/r2");
    finish(&mut set, id, &out);
    let tab = set.tab(id).unwrap();
    assert_eq!(tab.history().len(), 2);
    let hop = &tab.history()[1];
    assert!(hop.request.as_bytes().starts_with(b"GET /r2 HTTP/1.1"));
    assert_eq!(hop.response.as_ref().unwrap().status_code(), Some(301));
    assert!(hop.redirects.is_empty(), "one hop per call");
    assert_eq!(tab.view(), HistoryView::Entry(1));
    assert_eq!(origin.seen().len(), 2);

    // Following on to the end, then nothing left to follow.
    for _ in 0..2 {
        let out = engine
            .follow_redirect(&mut set, id, |_, _| true, None)
            .unwrap()
            .wait()
            .await;
        finish(&mut set, id, &out);
    }
    let tab = set.tab(id).unwrap();
    assert_eq!(tab.response().unwrap().status_code(), Some(200));
    assert!(tab.next_redirect().is_none());
    assert!(matches!(
        engine.follow_redirect(&mut set, id, |_, _| true, None),
        Err(RecastError::NoRedirect(_))
    ));
    assert_eq!(origin.seen().len(), 4);
}

/// An HTTPS origin offering `h2` and `http/1.1`: answers h2 streams with
/// `x-proto: h2` and HTTP/1 requests with `x-proto: h1`.
async fn spawn_tls_origin(tls: Arc<rustls::ServerConfig>) -> SocketAddr {
    use hexe_core::net::tls::ALPN_H2;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let tls = tls.clone();
            tokio::spawn(async move {
                let Ok(s) = tokio_rustls::TlsAcceptor::from(tls).accept(tcp).await else {
                    return;
                };
                if s.get_ref().1.alpn_protocol() == Some(ALPN_H2) {
                    let Ok(mut conn) = h2::server::handshake(s).await else {
                        return;
                    };
                    while let Some(Ok((_req, mut respond))) = conn.accept().await {
                        let resp = http::Response::builder()
                            .status(200)
                            .header("x-proto", "h2")
                            .body(())
                            .unwrap();
                        if let Ok(mut st) = respond.send_response(resp, false) {
                            let _ = st.send_data(bytes::Bytes::from_static(b"ok"), true);
                        }
                    }
                    return;
                }
                let io: BoxIo = Box::new(s);
                let mut conn = BufConn::new(io, None);
                if h1::read_head(&mut conn, 1 << 20, true).await.is_ok() {
                    let _ = conn
                        .write_all(b"HTTP/1.1 200 OK\r\nx-proto: h1\r\nContent-Length: 2\r\n\r\nok")
                        .await;
                }
            });
        }
    });
    addr
}

/// The per-tab HTTP version (Q4 options): HTTP/2 really goes out over h2
/// against an h2 server, HTTP/1.1 over HTTP/1.1, and a plain-http target
/// told HTTP/2 is sent HTTP/1.1 (no h2c) and says so.
#[tokio::test]
async fn the_tab_http_version_is_what_goes_on_the_wire() {
    use hexe_core::cert::CertAuthority;
    use hexe_core::net::tls::{self as ntls, UpstreamTls, ALPN_H2, ALPN_HTTP11};
    use hexe_core::net::Protocol;
    use hexe_core::recast::ProtocolPreference;
    let dir = tempfile::tempdir().unwrap();
    let ca = CertAuthority::load_or_create(dir.path()).unwrap();
    let leaf = ca.leaf_for("localhost").unwrap();
    let tls = Arc::new(ntls::server_config(&leaf, &[ALPN_H2, ALPN_HTTP11]).unwrap());
    let addr = spawn_tls_origin(tls).await;
    let client = Client::new(ClientConfig {
        tls: UpstreamTls::Verify {
            extra_roots: vec![ca.cert_der().clone()],
        },
        ..ClientConfig::default()
    })
    .unwrap();
    let engine = RecastEngine::new(client);
    let mut set = RecastSet::new();
    let req = "GET /v HTTP/1.1\r\nHost: localhost\r\n\r\n";
    let id = set.open_message(
        HttpMessage::request(req),
        Target::new(Scheme::Https, "localhost", addr.port()),
    );
    for (pref, proto, header) in [
        (ProtocolPreference::Http2, Protocol::Http2, "h2"),
        (ProtocolPreference::Http1, Protocol::Http1, "h1"),
        (ProtocolPreference::AsWritten, Protocol::Http1, "h1"),
    ] {
        set.tab_mut(id).unwrap().options_mut().protocol = pref;
        set.tab_mut(id).unwrap().show(None);
        let out = engine.send(&mut set, id).unwrap().wait().await;
        let item = out.item().unwrap().clone();
        finish(&mut set, id, &out);
        assert_eq!(item.protocol, Some(proto), "{pref:?}: {item:?}");
        assert_eq!(
            item.response
                .as_ref()
                .and_then(|r| r.header_value("x-proto")),
            Some(header.as_bytes()),
            "{pref:?}"
        );
    }

    // Plain http has no ALPN: HTTP/2 falls back to HTTP/1.1 and says so.
    let plain = spawn_origin(echo()).await;
    let pid = set.open_message(HttpMessage::request(req), plain.target());
    set.tab_mut(pid).unwrap().options_mut().protocol = ProtocolPreference::Http2;
    let out = engine.send(&mut set, pid).unwrap().wait().await;
    let item = out.item().unwrap();
    assert_eq!(item.protocol, Some(Protocol::Http1));
    assert!(item.downgraded_h2);
}

// ---- variables (P0.2) ---------------------------------------------------------

/// `store` gated by a project scope including exactly `origins` (host and
/// port), as the app wires it (QA-2431).
fn scoped(store: hexe_core::vars::SharedVars, origins: &[Target]) -> hexe_core::vars::UserVars {
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};
    let mut scope = Scope::new();
    for t in origins {
        scope = scope.include(
            ScopeRule::host(&t.host)
                .unwrap()
                .with_ports(&t.port.to_string())
                .unwrap(),
        );
    }
    hexe_core::vars::UserVars::new(store, SharedScope::new(scope))
}

/// P0.2 "done when": a request using `{{base}}` (and a target-scoped
/// `{{token}}`) resolves on send from Recast; the wire and the attempt carry
/// the values, the draft keeps its placeholders, an unknown `{{7*7}}` goes
/// out verbatim.
#[tokio::test]
async fn variables_are_substituted_on_send_and_the_draft_keeps_them() {
    use hexe_core::vars::{SharedVars, VarFile, VarStore};
    let origin = spawn_origin(echo()).await;
    let mut project = VarFile::default();
    project
        .set(None, "base", "https://staging.example.com")
        .unwrap();
    project.set(None, "token", "project-wide").unwrap();
    project
        .set(Some(&origin.target()), "token", "for-this-target")
        .unwrap();
    let vars = SharedVars::new(VarStore {
        global: VarFile::default(),
        project,
    });
    let engine = RecastEngine::new(client()).with_vars(scoped(vars.clone(), &[origin.target()]));
    let raw = b"GET /me?x={{7*7}} HTTP/1.1\r\nHost: {{target.authority}}\r\n\
                Referer: {{base}}/login\r\nAuthorization: Bearer {{token}}\r\n\r\n";
    let mut set = RecastSet::new();
    let id = set.open_message(HttpMessage::request(raw.to_vec()).typed(), origin.target());
    let out = engine.send(&mut set, id).unwrap().wait().await;
    let sent = format!(
        "GET /me?x={{{{7*7}}}} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\
         Referer: https://staging.example.com/login\r\nAuthorization: Bearer for-this-target\r\n\r\n",
        origin.addr.port()
    );
    assert_eq!(origin.seen()[0], sent.as_bytes());
    assert_eq!(out.item().unwrap().request.as_bytes(), sent.as_bytes());
    assert_eq!(set.tab(id).unwrap().draft().as_bytes(), raw);
    finish(&mut set, id, &out);

    // A changed store is used by the next send (no restart, no re-open).
    let mut project = VarFile::default();
    project
        .set(None, "base", "https://prod.example.com")
        .unwrap();
    project.set(None, "token", "rotated").unwrap();
    vars.set(VarStore {
        global: VarFile::default(),
        project,
    });
    set.tab_mut(id).unwrap().show(None);
    let out = engine.send(&mut set, id).unwrap().wait().await;
    let seen = origin.seen();
    let last = String::from_utf8_lossy(seen.last().unwrap()).into_owned();
    assert!(
        last.contains("Referer: https://prod.example.com/login"),
        "{last}"
    );
    assert!(last.contains("Authorization: Bearer rotated"), "{last}");
    finish(&mut set, id, &out);
}

/// A variable whose value would split a header is refused before anything
/// is sent, and the tab is free to send again.
#[tokio::test]
async fn a_variable_that_would_split_a_header_is_refused_unsent() {
    use hexe_core::vars::{SharedVars, VarFile, VarStore};
    let origin = spawn_origin(echo()).await;
    let mut project = VarFile::default();
    project.set(None, "evil", "x\r\nX-Injected: 1").unwrap();
    let store = SharedVars::new(VarStore {
        global: VarFile::default(),
        project,
    });
    let engine = RecastEngine::new(client()).with_vars(scoped(store, &[origin.target()]));
    let raw = b"GET / HTTP/1.1\r\nHost: x\r\nX-A: {{evil}}\r\n\r\n";
    let mut set = RecastSet::new();
    let id = set.open_message(HttpMessage::request(raw.to_vec()).typed(), origin.target());
    let Err(err) = engine.send(&mut set, id) else {
        panic!("the send was not refused");
    };
    assert!(matches!(err, RecastError::Variable(_)), "{err:?}");
    assert!(origin.seen().is_empty());
    assert!(!set.tab(id).unwrap().is_sending());
}

/// QA-2439: after a cast that substituted variables, the shown attempt is
/// the request as written (placeholders), so an edit forks a draft that
/// keeps them; the attempt still records the bytes sent; a re-send of the
/// attempt substitutes again; and all of it survives `recast.json`.
#[tokio::test]
async fn the_shown_attempt_keeps_its_placeholders_after_a_cast() {
    use hexe_core::vars::{SharedVars, VarFile, VarStore};
    let origin = spawn_origin(echo()).await;
    let mut project = VarFile::default();
    project.set(None, "tok", "SECRET").unwrap();
    let store = SharedVars::new(VarStore {
        global: VarFile::default(),
        project,
    });
    let engine = RecastEngine::new(client()).with_vars(scoped(store, &[origin.target()]));
    let raw: &[u8] = b"GET /api/{{tok}} HTTP/1.1\r\nHost: x\r\n\r\n";
    let sent: &[u8] = b"GET /api/SECRET HTTP/1.1\r\nHost: x\r\n\r\n";
    let mut set = RecastSet::new();
    let id = set.open_message(HttpMessage::request(raw.to_vec()).typed(), origin.target());
    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    let tab = set.tab(id).unwrap();
    assert_eq!(tab.view(), HistoryView::Entry(0));
    assert_eq!(
        tab.request().as_bytes(),
        raw,
        "the pane shows the placeholders"
    );
    let item = tab.shown_item().unwrap();
    assert_eq!(
        item.request.as_bytes(),
        sent,
        "the attempt keeps the bytes sent"
    );
    assert_eq!(item.written.as_ref().unwrap().as_bytes(), raw);
    assert_eq!(origin.seen()[0], sent);

    // Restored from recast.json: the same.
    let back: RecastSet = serde_json::from_str(&serde_json::to_string(&set).unwrap()).unwrap();
    let restored = back.tab(id).unwrap();
    assert_eq!(restored.request().as_bytes(), raw);
    assert_eq!(restored.shown_item().unwrap().request.as_bytes(), sent);

    // A re-send of the shown attempt substitutes again and records both.
    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    assert_eq!(origin.seen()[1], sent);
    let tab = set.tab(id).unwrap();
    assert_eq!(tab.request().as_bytes(), raw);
    assert_eq!(tab.shown_item().unwrap().request.as_bytes(), sent);

    // Editing the shown attempt forks a draft with the placeholders intact.
    let mut edited = raw.to_vec();
    edited.splice(4..4, b"x".iter().copied());
    let tab = set.tab_mut(id).unwrap();
    tab.set_request(HttpMessage::request(edited.clone()).typed());
    assert_eq!(tab.draft().as_bytes(), edited.as_slice());
    assert!(tab.draft().as_bytes().windows(7).any(|w| w == b"{{tok}}"));
}

/// QA-2439: with nothing substituted the attempt records no second copy
/// and shows exactly the bytes sent, as before.
#[tokio::test]
async fn a_cast_without_variables_records_no_written_copy() {
    use hexe_core::vars::{SharedVars, VarStore};
    let origin = spawn_origin(echo()).await;
    let engine = RecastEngine::new(client()).with_vars(scoped(
        SharedVars::new(VarStore::default()),
        &[origin.target()],
    ));
    let raw: &[u8] = b"GET /api/{{tok}} HTTP/1.1\r\nHost: x\r\n\r\n";
    let mut set = RecastSet::new();
    let id = set.open_message(HttpMessage::request(raw.to_vec()).typed(), origin.target());
    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    let tab = set.tab(id).unwrap();
    let item = tab.shown_item().unwrap();
    assert!(item.written.is_none());
    assert_eq!(tab.request(), &item.request);
}

// ---- QA-2431: where user variables are filled ---------------------------------

/// `[vars] base`, `A`'s table `tok`, `B`'s table `btok`.
fn two_origin_store(a: &Target, b: &Target) -> hexe_core::vars::SharedVars {
    use hexe_core::vars::{SharedVars, VarFile, VarStore};
    let mut project = VarFile::default();
    project.set(None, "base", "BASEVAL").unwrap();
    project.set(Some(a), "tok", "A-SECRET").unwrap();
    project.set(Some(b), "btok", "B-TOK").unwrap();
    SharedVars::new(VarStore {
        global: VarFile::default(),
        project,
    })
}

fn has(raw: &[u8], needle: &str) -> bool {
    raw.windows(needle.len()).any(|w| w == needle.as_bytes())
}

/// Rules 1 and 2: an in-scope cast fills untargeted and its own target
/// variables; an out-of-scope cast leaves the untargeted ones as typed (and
/// the attempt names them) but still fills its own target table; one
/// origin's table never reaches another.
#[tokio::test]
async fn untargeted_variables_fill_only_in_scope_and_target_tables_only_their_origin() {
    let a = spawn_origin(echo()).await;
    let b = spawn_origin(echo()).await;
    let vars = two_origin_store(&a.target(), &b.target());
    // Only A is in scope.
    let engine = RecastEngine::new(client()).with_vars(scoped(vars, &[a.target()]));
    let raw = b"GET /x HTTP/1.1\r\nHost: x\r\nX-Base: {{base}}\r\n\
                X-Tok: {{tok}}\r\nX-Btok: {{btok}}\r\n\r\n";
    let mut set = RecastSet::new();
    let ia = set.open_message(HttpMessage::request(raw.to_vec()).typed(), a.target());
    let out = engine.send(&mut set, ia).unwrap().wait().await;
    let seen = &a.seen()[0];
    assert!(
        has(seen, "X-Base: BASEVAL\r\n"),
        "in scope: untargeted filled"
    );
    assert!(has(seen, "X-Tok: A-SECRET\r\n"), "its own table");
    assert!(has(seen, "X-Btok: {{btok}}\r\n"), "never B's table");
    // QA-2492: a name only B's table binds is left as typed, and said so.
    let item = out.item().unwrap();
    assert_eq!(item.withheld, ["btok"]);
    assert_eq!(
        item.withheld_why,
        Some(hexe_core::vars::WithheldWhy::OtherOrigin)
    );
    finish(&mut set, ia, &out);

    let ib = set.open_message(HttpMessage::request(raw.to_vec()).typed(), b.target());
    let out = engine.send(&mut set, ib).unwrap().wait().await;
    let seen = &b.seen()[0];
    assert!(has(seen, "X-Base: {{base}}\r\n"), "out of scope: as typed");
    assert!(has(seen, "X-Tok: {{tok}}\r\n"), "never A's table");
    assert!(
        has(seen, "X-Btok: B-TOK\r\n"),
        "its own table, out of scope"
    );
    let item = out.item().unwrap();
    assert_eq!(
        item.withheld,
        ["base", "tok"],
        "the attempt names what was left"
    );
    assert_eq!(
        item.withheld_why,
        Some(hexe_core::vars::WithheldWhy::HostOutOfScope)
    );
    finish(&mut set, ib, &out);
    // The draft keeps its placeholders either way.
    assert_eq!(set.tab(ib).unwrap().draft().as_bytes(), raw);
}

/// UX-01-04 (F-KC-09): a `{{name}}` no variable defines is sent as typed
/// (bytes unchanged) and the attempt names it, as for a defined one left
/// out, with `Undefined` as the reason; a defined one left out keeps its own.
#[tokio::test]
async fn an_undefined_placeholder_is_sent_as_typed_and_named() {
    let a = spawn_origin(echo()).await;
    let b = spawn_origin(echo()).await;
    let vars = two_origin_store(&a.target(), &b.target());
    let engine = RecastEngine::new(client()).with_vars(scoped(vars, &[a.target()]));
    let raw = b"GET /x HTTP/1.1\r\nHost: x\r\nX-Foo: {{foo}}\r\nX-Tok: {{tok}}\r\n\r\n";
    let mut set = RecastSet::new();
    let ia = set.open_message(HttpMessage::request(raw.to_vec()).typed(), a.target());
    let out = engine.send(&mut set, ia).unwrap().wait().await;
    let seen = &a.seen()[0];
    assert!(has(seen, "X-Foo: {{foo}}\r\n"), "sent as typed");
    assert!(has(seen, "X-Tok: A-SECRET\r\n"));
    let item = out.item().unwrap();
    assert_eq!(item.withheld, ["foo"]);
    assert_eq!(
        item.withheld_why,
        Some(hexe_core::vars::WithheldWhy::Undefined)
    );
    finish(&mut set, ia, &out);
    // With no variable store at all, the same.
    let bare = RecastEngine::new(client());
    let ib = set.open_message(HttpMessage::request(raw.to_vec()).typed(), b.target());
    let out = bare.send(&mut set, ib).unwrap().wait().await;
    let item = out.item().unwrap();
    assert_eq!(item.withheld, ["foo", "tok"]);
    assert_eq!(
        item.withheld_why,
        Some(hexe_core::vars::WithheldWhy::Undefined)
    );
    finish(&mut set, ib, &out);
}

/// Rule 1, strict: with no include rule nothing is in scope, so no
/// untargeted variable is filled anywhere (a target table still is).
#[tokio::test]
async fn with_no_include_rule_no_untargeted_variable_is_filled() {
    let a = spawn_origin(echo()).await;
    let vars = two_origin_store(&a.target(), &Target::new(Scheme::Http, "b.invalid", 80));
    let engine = RecastEngine::new(client()).with_vars(scoped(vars, &[]));
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request(
            b"GET /{{base}} HTTP/1.1\r\nHost: x\r\nX-Tok: {{tok}}\r\n\r\n".to_vec(),
        )
        .typed(),
        a.target(),
    );
    let out = engine.send(&mut set, id).unwrap().wait().await;
    let seen = &a.seen()[0];
    assert!(seen.starts_with(b"GET /{{base}} "), "{seen:?}");
    assert!(has(seen, "X-Tok: A-SECRET\r\n"));
    assert_eq!(out.item().unwrap().withheld, ["base"]);
}

/// `/go` → 302 to `http://127.0.0.1:<to>/landed` (same host, another
/// origin); `/same` → 302 `/landed` on this origin.
fn to_port(to: u16) -> Handler {
    Arc::new(move |req: &HttpMessage, _| {
        match req.path() {
        Some(b"/go") => format!(
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{to}/landed\r\nContent-Length: 0\r\n\r\n"
        )
        .into_bytes(),
        Some(b"/same") => {
            b"HTTP/1.1 302 Found\r\nLocation: /landed\r\nContent-Length: 0\r\n\r\n".to_vec()
        }
        _ => b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ndone".to_vec(),
    }
    })
}

const HOP_REQ: &[u8] = b"GET /go HTTP/1.1\r\nHost: x\r\nX-Base: {{base}}\r\n\
    X-Tok: {{tok}}\r\nX-Btok: {{btok}}\r\n\r\n";

/// Rule 5 (auto-follow, `Always`): a hop from in-scope A to another origin
/// B carries nothing filled for A (B is out of scope: untargeted as typed;
/// A's table as typed) and B's own table filled; the hop records the
/// request as written. A same-origin hop still carries A's values.
#[tokio::test]
async fn an_auto_followed_hop_to_another_origin_is_filled_again_for_it() {
    let b = spawn_origin(echo()).await;
    let a = spawn_origin(to_port(b.addr.port())).await;
    let vars = two_origin_store(&a.target(), &b.target());
    let engine = RecastEngine::new(client()).with_vars(scoped(vars, &[a.target()]));
    let mut set = RecastSet::new();
    let id = set.open_message(HttpMessage::request(HOP_REQ.to_vec()).typed(), a.target());
    set.tab_mut(id).unwrap().options_mut().follow_redirects = RedirectPolicy::Always;
    let out = engine.send(&mut set, id).unwrap().wait().await;
    let item = out.item().unwrap();
    assert_eq!(item.redirects.len(), 1, "{out:?}");
    let first = &a.seen()[0];
    assert!(has(first, "X-Base: BASEVAL\r\n") && has(first, "X-Tok: A-SECRET\r\n"));
    let hop = &b.seen()[0];
    assert!(hop.starts_with(b"GET /landed "), "{hop:?}");
    assert!(!has(hop, "A-SECRET") && !has(hop, "BASEVAL"), "{hop:?}");
    assert!(has(hop, "X-Tok: {{tok}}\r\n") && has(hop, "X-Base: {{base}}\r\n"));
    assert!(has(hop, "X-Btok: B-TOK\r\n"), "B's own table: {hop:?}");
    let written = item.redirects[0].written.as_ref().unwrap();
    assert!(has(written.as_bytes(), "X-Btok: {{btok}}\r\n"));
    // QA-2492: the attempt names what the first request left (`btok`, only
    // B's table binds it) and what the hop left (`base` out of scope at B,
    // `tok` only A's table), each once.
    assert_eq!(item.withheld, ["btok", "base", "tok"]);

    // Same origin: as before, the values filled for A stay.
    let same = b"GET /same HTTP/1.1\r\nHost: x\r\nX-Tok: {{tok}}\r\n\r\n";
    let id = set.open_message(HttpMessage::request(same.to_vec()).typed(), a.target());
    set.tab_mut(id).unwrap().options_mut().follow_redirects = RedirectPolicy::Always;
    let out = engine.send(&mut set, id).unwrap().wait().await;
    assert_eq!(out.item().unwrap().redirects.len(), 1, "{out:?}");
    let seen = a.seen();
    let hop = seen.last().unwrap();
    assert!(hop.starts_with(b"GET /landed "), "{hop:?}");
    assert!(has(hop, "X-Tok: A-SECRET\r\n"), "{hop:?}");
}

/// Rule 5 (by hand): the same, for a hop the user follows; the new attempt
/// shows the hop as written (B's value not in the pane). A same-origin hop
/// by hand still carries A's values.
#[tokio::test]
async fn a_hand_followed_hop_to_another_origin_is_filled_again_for_it() {
    let b = spawn_origin(echo()).await;
    let a = spawn_origin(to_port(b.addr.port())).await;
    let vars = two_origin_store(&a.target(), &b.target());
    let engine = RecastEngine::new(client()).with_vars(scoped(vars, &[a.target()]));
    let mut set = RecastSet::new();
    let id = set.open_message(HttpMessage::request(HOP_REQ.to_vec()).typed(), a.target());
    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    let h = engine
        .follow_redirect(&mut set, id, |_, _| true, None)
        .unwrap();
    let out = h.wait().await;
    let hop = &b.seen()[0];
    assert!(hop.starts_with(b"GET /landed "), "{hop:?}");
    assert!(!has(hop, "A-SECRET") && !has(hop, "BASEVAL"), "{hop:?}");
    assert!(has(hop, "X-Btok: B-TOK\r\n"), "{hop:?}");
    let item = out.item().unwrap();
    assert_eq!(item.withheld, ["base", "tok"]);
    finish(&mut set, id, &out);
    let shown = set.tab(id).unwrap().request().as_bytes().to_vec();
    assert!(has(&shown, "X-Btok: {{btok}}\r\n"), "{shown:?}");

    let same = b"GET /same HTTP/1.1\r\nHost: x\r\nX-Tok: {{tok}}\r\n\r\n";
    let id = set.open_message(HttpMessage::request(same.to_vec()).typed(), a.target());
    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    engine
        .follow_redirect(&mut set, id, |_, _| true, None)
        .unwrap()
        .wait()
        .await;
    let seen = a.seen();
    let hop = seen.last().unwrap();
    assert!(hop.starts_with(b"GET /landed "), "{hop:?}");
    assert!(has(hop, "X-Tok: A-SECRET\r\n"), "{hop:?}");
}

/// `/same2` → 302 `/hop2` (this origin); `/hop2` → 302 to
/// `http://127.0.0.1:<to>/landed` (another origin).
fn same_then_away(to: u16) -> Handler {
    Arc::new(move |req: &HttpMessage, _| {
        match req.path() {
        Some(b"/same2") => {
            b"HTTP/1.1 302 Found\r\nLocation: /hop2\r\nContent-Length: 0\r\n\r\n".to_vec()
        }
        Some(b"/hop2") => format!(
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{to}/landed\r\nContent-Length: 0\r\n\r\n"
        )
        .into_bytes(),
        _ => b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ndone".to_vec(),
    }
    })
}

/// QA-2490 (regression): a hand-followed same-origin hop is an attempt of
/// its own; a second hand-follow from it to another origin must still be
/// built from the request as written, not from the bytes filled for the
/// first origin (A → A → B carried `A-SECRET` to B).
#[tokio::test]
async fn a_hand_followed_chain_a_a_b_never_carries_as_values_to_b() {
    let b = spawn_origin(echo()).await;
    let a = spawn_origin(same_then_away(b.addr.port())).await;
    let vars = two_origin_store(&a.target(), &b.target());
    let engine = RecastEngine::new(client()).with_vars(scoped(vars, &[a.target()]));
    let raw = b"GET /same2 HTTP/1.1\r\nHost: x\r\nX-Base: {{base}}\r\n\
                X-Tok: {{tok}}\r\nX-Btok: {{btok}}\r\n\r\n";
    let mut set = RecastSet::new();
    let id = set.open_message(HttpMessage::request(raw.to_vec()).typed(), a.target());
    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    // A → A by hand: A's values, as before.
    let out = engine
        .follow_redirect(&mut set, id, |_, _| true, None)
        .unwrap()
        .wait()
        .await;
    finish(&mut set, id, &out);
    let seen = a.seen();
    let hop = seen.last().unwrap();
    assert!(hop.starts_with(b"GET /hop2 "), "{hop:?}");
    assert!(has(hop, "X-Tok: A-SECRET\r\n"), "{hop:?}");
    // The attempt shows the hop as written.
    let shown = set.tab(id).unwrap().request().as_bytes().to_vec();
    assert!(has(&shown, "X-Tok: {{tok}}\r\n"), "{shown:?}");
    // A → B by hand: nothing filled for A rides along.
    let out = engine
        .follow_redirect(&mut set, id, |_, _| true, None)
        .unwrap()
        .wait()
        .await;
    let hop = &b.seen()[0];
    assert!(hop.starts_with(b"GET /landed "), "{hop:?}");
    assert!(!has(hop, "A-SECRET") && !has(hop, "BASEVAL"), "{hop:?}");
    assert!(has(hop, "X-Btok: B-TOK\r\n"), "{hop:?}");
    assert_eq!(out.item().unwrap().withheld, ["base", "tok"]);
}

// ---- QA-2491 / QA-2492: the decision holds for the bytes sent -----------------

/// `[vars] p` and `secret`, gated by a scope that includes `origin` only
/// under `/app`.
fn app_scoped(origin: &Target, p: &str) -> hexe_core::vars::UserVars {
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};
    use hexe_core::vars::{SharedVars, UserVars, VarFile, VarStore};
    let mut project = VarFile::default();
    project.set(None, "p", p).unwrap();
    project.set(None, "secret", "S3CRET").unwrap();
    let scope = Scope::new().include(
        ScopeRule::host(&origin.host)
            .unwrap()
            .with_ports(&origin.port.to_string())
            .unwrap()
            .with_path("/app")
            .unwrap(),
    );
    UserVars::new(
        SharedVars::new(VarStore {
            global: VarFile::default(),
            project,
        }),
        SharedScope::new(scope),
    )
}

/// QA-2491 (regression): `{{p}}` in the path moves the filled request out
/// of a path-limited include rule. Nothing untargeted is sent: the request
/// goes out as written and the attempt names what was left, with why.
#[tokio::test]
async fn a_path_placeholder_that_leaves_the_scope_sends_no_untargeted_value() {
    use hexe_core::vars::WithheldWhy;
    let origin = spawn_origin(echo()).await;
    let raw: &[u8] = b"GET /app/{{p}} HTTP/1.1\r\nHost: x\r\nX-Secret: {{secret}}\r\n\r\n";
    let engine = RecastEngine::new(client()).with_vars(app_scoped(&origin.target(), "../admin"));
    let mut set = RecastSet::new();
    let id = set.open_message(HttpMessage::request(raw.to_vec()).typed(), origin.target());
    let out = engine.send(&mut set, id).unwrap().wait().await;
    let seen = &origin.seen()[0];
    assert!(!has(seen, "S3CRET"), "{}", String::from_utf8_lossy(seen));
    assert!(!has(seen, "admin"), "{}", String::from_utf8_lossy(seen));
    assert!(has(seen, "X-Secret: {{secret}}\r\n"));
    let item = out.item().unwrap();
    assert_eq!(item.withheld, ["p", "secret"]);
    assert_eq!(item.withheld_why, Some(WithheldWhy::RequestOutOfScope));

    // A value that stays under `/app` fills as before.
    let engine = RecastEngine::new(client()).with_vars(app_scoped(&origin.target(), "users"));
    let id = set.open_message(HttpMessage::request(raw.to_vec()).typed(), origin.target());
    let out = engine.send(&mut set, id).unwrap().wait().await;
    let seen = origin.seen();
    let seen = seen.last().unwrap();
    assert!(seen.starts_with(b"GET /app/users "), "{seen:?}");
    assert!(has(seen, "X-Secret: S3CRET\r\n"));
    assert!(out.item().unwrap().withheld.is_empty());
}

/// QA-2491 (regression): a pre-send hook's `replace` moves the filled
/// request out of the path-limited rule. The request is built again from
/// what was written, without the untargeted values; the hook still runs.
#[tokio::test]
async fn a_hook_that_moves_the_request_out_of_scope_sends_no_untargeted_value() {
    use hexe_core::hooks::{HookFile, HookSet, SharedHooks};
    use hexe_core::vars::WithheldWhy;
    let origin = spawn_origin(echo()).await;
    let hooks = SharedHooks::new(HookSet {
        global: HookFile::from_toml(
            "[[hook]]\nid = \"move\"\non = \"pre-send\"\n\
             replace = { pattern = \"^GET /app/\", with = \"GET /admin/\" }\n",
        )
        .unwrap(),
        project: HookFile::default(),
        ..HookSet::default()
    });
    let engine = RecastEngine::new(client())
        .with_vars(app_scoped(&origin.target(), "x"))
        .with_hooks(hooks);
    let raw: &[u8] = b"GET /app/{{p}} HTTP/1.1\r\nHost: x\r\nX-Secret: {{secret}}\r\n\r\n";
    let mut set = RecastSet::new();
    let id = set.open_message(HttpMessage::request(raw.to_vec()).typed(), origin.target());
    let out = engine.send(&mut set, id).unwrap().wait().await;
    let seen = &origin.seen()[0];
    assert!(seen.starts_with(b"GET /admin/"), "{seen:?}");
    assert!(!has(seen, "S3CRET"), "{}", String::from_utf8_lossy(seen));
    assert!(has(seen, "X-Secret: {{secret}}\r\n"));
    let item = out.item().unwrap();
    assert_eq!(item.withheld, ["p", "secret"]);
    assert_eq!(item.withheld_why, Some(WithheldWhy::RequestOutOfScope));
    assert_eq!(item.hooks, ["move"], "the hook is still on the attempt");
}

/// `/app/go` → 302 `/admin` (this origin, outside `/app`).
fn out_of_app() -> Handler {
    Arc::new(|req: &HttpMessage, _| match req.path() {
        Some(b"/app/go") => {
            b"HTTP/1.1 302 Found\r\nLocation: /admin\r\nContent-Length: 0\r\n\r\n".to_vec()
        }
        _ => b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ndone".to_vec(),
    })
}

/// QA-2491: a same-origin redirect to a path outside the rule. The first
/// request is in scope and filled; the hop (followed automatically or by
/// hand) is not, and carries nothing untargeted.
#[tokio::test]
async fn a_same_origin_hop_out_of_a_path_limited_scope_drops_the_untargeted_values() {
    let origin = spawn_origin(out_of_app()).await;
    let engine = RecastEngine::new(client()).with_vars(app_scoped(&origin.target(), "x"));
    let raw: &[u8] = b"GET /app/go HTTP/1.1\r\nHost: x\r\nX-Secret: {{secret}}\r\n\r\n";
    let mut set = RecastSet::new();
    let id = set.open_message(HttpMessage::request(raw.to_vec()).typed(), origin.target());
    set.tab_mut(id).unwrap().options_mut().follow_redirects = RedirectPolicy::Always;
    let out = engine.send(&mut set, id).unwrap().wait().await;
    let item = out.item().unwrap();
    assert_eq!(item.redirects.len(), 1, "{out:?}");
    let seen = origin.seen();
    assert!(has(&seen[0], "X-Secret: S3CRET\r\n"), "in scope: filled");
    assert!(seen[1].starts_with(b"GET /admin "), "{:?}", seen[1]);
    assert!(!has(&seen[1], "S3CRET"), "{:?}", seen[1]);
    assert!(has(&seen[1], "X-Secret: {{secret}}\r\n"));
    // QA-2492: the hop's withheld name is on the attempt.
    assert_eq!(item.withheld, ["secret"]);

    // By hand.
    let id = set.open_message(HttpMessage::request(raw.to_vec()).typed(), origin.target());
    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    let out = engine
        .follow_redirect(&mut set, id, |_, _| true, None)
        .unwrap()
        .wait()
        .await;
    let seen = origin.seen();
    let hop = seen.last().unwrap();
    assert!(hop.starts_with(b"GET /admin "), "{hop:?}");
    assert!(!has(hop, "S3CRET"), "{hop:?}");
    assert_eq!(out.item().unwrap().withheld, ["secret"]);
}

// ---- SCOPE-MAN: the engine re-checks a single cast ---------------------------

/// A scope that names only `other.example` (so loopback is out).
fn scope_elsewhere() -> hexe_core::scope::SharedScope {
    hexe_core::scope::SharedScope::new(
        hexe_core::scope::Scope::new()
            .include(hexe_core::scope::ScopeRule::host("other.example").unwrap()),
    )
}

/// With a scope attached, an out-of-scope single cast sends nothing unless
/// the call carries the operator's acceptance of exactly its target; the
/// tab is free again after a refusal.
#[tokio::test]
async fn out_of_scope_cast_needs_the_accepted_target() {
    let origin = spawn_origin(echo()).await;
    let engine = RecastEngine::new(client()).with_scope(scope_elsewhere());
    let raw = b"GET / HTTP/1.1\r\nHost: x\r\n\r\n";
    let mut set = RecastSet::new();
    let id = set.open_message(HttpMessage::request(raw.to_vec()).typed(), origin.target());

    // No acceptance: refused, nothing sent, the tab not left sending.
    let Err(err) = engine.send(&mut set, id) else {
        panic!("an out-of-scope cast was sent");
    };
    assert!(matches!(err, RecastError::CastOutOfScope(ref h) if h == "127.0.0.1"));
    assert!(!set.tab(id).unwrap().is_sending());
    // Another target accepted (another port): still refused.
    let port = origin.addr.port().wrapping_add(1);
    let wrong = Target::new(Scheme::Http, "127.0.0.1", port);
    assert!(matches!(
        engine.send_accepting(&mut set, id, CastGate::Enforced(Some(&wrong))),
        Err(RecastError::CastOutOfScope(_))
    ));
    assert!(origin.seen().is_empty(), "nothing reached the origin");

    // The accepted target: sent.
    let out = engine
        .send_accepting(&mut set, id, CastGate::Enforced(Some(&origin.target())))
        .unwrap()
        .wait()
        .await;
    assert!(out.item().is_some(), "{out:?}");
    assert_eq!(origin.seen().len(), 1);
}

/// An excluded request (orchestrator decision 2026-12-07): enforced, it
/// is refused even with its target accepted, and even with an empty
/// include list; unchecked (manual enforcement off) it is sent.
#[tokio::test]
async fn an_excluded_cast_is_refused_while_enforced() {
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};
    let origin = spawn_origin(echo()).await;
    let raw = b"GET / HTTP/1.1\r\nHost: x\r\n\r\n";
    let excluded = Scope::new().exclude(ScopeRule::host("127.0.0.1").unwrap());
    let engine = RecastEngine::new(client()).with_scope(SharedScope::new(excluded));
    let mut set = RecastSet::new();
    let id = set.open_message(HttpMessage::request(raw.to_vec()).typed(), origin.target());
    let target = origin.target();
    for gate in [CastGate::Enforced(None), CastGate::Enforced(Some(&target))] {
        assert!(matches!(
            engine.send_accepting(&mut set, id, gate),
            Err(RecastError::CastExcluded(ref h)) if h == "127.0.0.1"
        ));
        assert!(!set.tab(id).unwrap().is_sending());
    }
    assert!(origin.seen().is_empty(), "nothing reached the origin");
    let out = engine
        .send_accepting(&mut set, id, CastGate::Unchecked)
        .unwrap()
        .wait()
        .await;
    assert!(out.item().is_some(), "{out:?}");
    assert_eq!(origin.seen().len(), 1);
}

/// In scope (and with an empty scope, which means everything) a cast goes
/// out without any acceptance; without a scope attached nothing is checked.
#[tokio::test]
async fn in_scope_cast_needs_no_acceptance() {
    let origin = spawn_origin(echo()).await;
    let raw = b"GET / HTTP/1.1\r\nHost: x\r\n\r\n";
    let loopback = hexe_core::scope::SharedScope::new(
        hexe_core::scope::Scope::new()
            .include(hexe_core::scope::ScopeRule::host("127.0.0.1").unwrap()),
    );
    let empty = hexe_core::scope::SharedScope::new(hexe_core::scope::Scope::new());
    for engine in [
        RecastEngine::new(client()).with_scope(loopback),
        RecastEngine::new(client()).with_scope(empty),
        RecastEngine::new(client()),
    ] {
        let mut set = RecastSet::new();
        let id = set.open_message(HttpMessage::request(raw.to_vec()).typed(), origin.target());
        let out = engine.send(&mut set, id).unwrap().wait().await;
        assert!(out.item().is_some(), "{out:?}");
    }
    assert_eq!(origin.seen().len(), 3);
}

// ---- SCOPE-MAN: automatic redirect hops stay in the scope --------------------

fn loopback_rule() -> hexe_core::scope::ScopeRule {
    hexe_core::scope::ScopeRule::host("127.0.0.1").unwrap()
}

/// `GET <path>` cast to `origin` with "Follow redirects" on, under `scope`;
/// the finished attempt is in the tab.
async fn cast_following(
    origin: &Origin,
    path: &str,
    scope: hexe_core::scope::Scope,
    gate: CastGate<'_>,
) -> (RecastEngine, RecastSet, TabId) {
    let engine = RecastEngine::new(client()).with_scope(hexe_core::scope::SharedScope::new(scope));
    let mut set = RecastSet::new();
    let raw = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
    let id = set.open_message(HttpMessage::request(raw), origin.target());
    set.tab_mut(id).unwrap().options_mut().follow_redirects = RedirectPolicy::Always;
    let out = engine
        .send_accepting(&mut set, id, gate)
        .unwrap()
        .wait()
        .await;
    finish(&mut set, id, &out);
    (engine, set, id)
}

/// Why the tab's attempt stopped at a redirect.
fn held(set: &RecastSet, id: TabId) -> Option<String> {
    set.tab(id).unwrap().history()[0].redirect_held.clone()
}

/// Every request answers a redirect to `/landed` on another port of the same host.
fn always_to_port(port: u16) -> Handler {
    Arc::new(move |_: &HttpMessage, _| {
        format!(
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/landed\r\nContent-Length: 0\r\n\r\n"
        )
        .into_bytes()
    })
}

/// A hop to an excluded path of the host cast to is held, also when the
/// cast's own target was accepted; the hop before it was followed.
#[tokio::test]
async fn auto_follow_holds_a_hop_to_an_excluded_path() {
    use hexe_core::scope::Scope;
    let no_d = || loopback_rule().with_path("/d").unwrap();
    let origin = spawn_origin(redirect_chain()).await;
    let target = origin.target();
    let elsewhere = Scope::clone(&scope_elsewhere().get());
    for (scope, gate) in [
        (
            Scope::new().include(loopback_rule()),
            CastGate::Enforced(None),
        ),
        (Scope::new(), CastGate::Enforced(None)),
        (elsewhere, CastGate::Enforced(Some(&target))),
    ] {
        let before = origin.seen().len();
        let (_, set, id) = cast_following(&origin, "/r3", scope.exclude(no_d()), gate).await;
        let why = held(&set, id).expect("held");
        assert!(why.ends_with(hexe_core::recast::HELD_EXCLUDED), "{why}");
        assert_eq!(set.tab(id).unwrap().history()[0].redirects.len(), 1);
        let seen = origin.seen();
        assert_eq!(seen.len(), before + 2, "only /r3 and /r2");
        assert!(!seen.iter().any(|r| r.starts_with(b"GET /d/")));
    }
}

/// A hop to a port the include does not name is held; an accepted target
/// covers its own port only.
#[tokio::test]
async fn auto_follow_holds_a_hop_to_a_port_out_of_scope() {
    use hexe_core::scope::Scope;
    let other = spawn_origin(echo()).await;
    let origin = spawn_origin(always_to_port(other.addr.port())).await;
    let target = origin.target();
    let port = origin.addr.port().to_string();
    let named = Scope::new().include(loopback_rule().with_ports(&port).unwrap());
    let elsewhere = Scope::clone(&scope_elsewhere().get());
    for (scope, gate) in [
        (named, CastGate::Enforced(None)),
        (elsewhere, CastGate::Enforced(Some(&target))),
    ] {
        let (_, set, id) = cast_following(&origin, "/go", scope, gate).await;
        let why = held(&set, id).expect("held");
        assert!(why.contains("out of scope"), "{why}");
        assert!(set.tab(id).unwrap().history()[0].redirects.is_empty());
    }
    assert_eq!(origin.seen().len(), 2);
    assert_eq!(other.conns.load(Ordering::SeqCst), 0, "never dialled");
}

/// The operator accepted this out-of-scope target: its own redirects are
/// followed to the end.
#[tokio::test]
async fn auto_follow_stays_on_an_accepted_target() {
    let origin = spawn_origin(redirect_chain()).await;
    let target = origin.target();
    let scope = hexe_core::scope::Scope::clone(&scope_elsewhere().get());
    let gate = CastGate::Enforced(Some(&target));
    let (_, set, id) = cast_following(&origin, "/r3", scope, gate).await;
    assert_eq!(held(&set, id), None);
    assert_eq!(origin.seen().len(), 4);
}

/// Manual enforcement off: hops are followed as before, excluded or not.
#[tokio::test]
async fn auto_follow_is_unchecked_with_enforcement_off() {
    let origin = spawn_origin(redirect_chain()).await;
    let scope = hexe_core::scope::Scope::new().exclude(loopback_rule().with_path("/d").unwrap());
    let (_, set, id) = cast_following(&origin, "/r3", scope, CastGate::Unchecked).await;
    assert_eq!(held(&set, id), None);
    assert_eq!(origin.seen().len(), 4);
}

/// A hop held for the scope can be followed by hand: the caller's check
/// decides, and a no sends nothing.
#[tokio::test]
async fn a_hop_held_for_the_scope_is_followed_by_hand() {
    let other = spawn_origin(echo()).await;
    let origin = spawn_origin(always_to_port(other.addr.port())).await;
    let port = origin.addr.port().to_string();
    let scope = hexe_core::scope::Scope::new().include(loopback_rule().with_ports(&port).unwrap());
    let gate = CastGate::Enforced(None);
    let (engine, mut set, id) = cast_following(&origin, "/go", scope.clone(), gate).await;
    assert!(held(&set, id).is_some());
    let asks = |t: &Target, r: &HttpMessage| scope.request_in_scope_or_everything(t, r);
    assert!(matches!(
        engine.follow_redirect(&mut set, id, asks, None),
        Err(RecastError::OutOfScope(_))
    ));
    assert_eq!(other.conns.load(Ordering::SeqCst), 0);
    let out = engine
        .follow_redirect(&mut set, id, |_, _| true, None)
        .unwrap()
        .wait()
        .await;
    assert!(matches!(out, SendOutcome::Completed { .. }), "{out:?}");
    assert_eq!(other.seen().len(), 1);
}
