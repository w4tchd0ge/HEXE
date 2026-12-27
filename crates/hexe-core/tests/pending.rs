//! Integration tests for pending exchanges (CQ-5,
//! `docs/design/pending-rows.md`): the real proxy and intercept queue against
//! a loopback origin that answers only when told to, recorded by the real
//! history recorder. A forwarded held request has its row before the server
//! answers; the row is completed in place, or failed (client gone, upstream
//! timeout); a fast exchange never has a pending phase.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use hexe_core::cert::CertAuthority;
use hexe_core::history::{
    HistoryEvent, HistoryOutcome, HistoryQuery, HistoryRecorder, HistoryStore, HistorySummary,
    RecorderConfig, StoreOptions,
};
use hexe_core::http::HttpMessage;
use hexe_core::intercept::{InterceptConfig, InterceptController, InterceptHandle, InterceptId};
use hexe_core::proxy::{PassThrough, ProxyConfig, ProxyHandle, ProxyServer};
use hexe_core::EngineEvent;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc, Notify};

const WAIT: Duration = Duration::from_secs(10);
/// The rig's `pending_after`: long enough that a fast exchange ends first.
const AFTER: Duration = Duration::from_millis(250);

/// An origin that reads one request per connection and answers `200` once
/// released (at once when `gate` is `None`).
async fn origin(gate: Option<Arc<Notify>>) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut tcp, _)) = listener.accept().await else {
                return;
            };
            let gate = gate.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match tcp.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                if let Some(g) = gate {
                    g.notified().await;
                }
                let _ = tcp
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndone",
                    )
                    .await;
            });
        }
    });
    addr
}

struct Rig {
    _ca_dir: tempfile::TempDir,
    proxy: ProxyHandle,
    intercept: InterceptHandle,
    store: HistoryStore,
    history: broadcast::Receiver<HistoryEvent>,
    queued: mpsc::UnboundedReceiver<InterceptId>,
    recorder: HistoryRecorder,
}

/// The proxy (intercept `on` or off, upstream `read_timeout`) with every
/// event recorded into an in-memory history.
async fn rig(intercept_on: bool, read_timeout: Duration) -> Rig {
    rig_after(intercept_on, read_timeout, AFTER).await
}

/// [`rig`] with the slow-exchange delay `after`.
async fn rig_after(intercept_on: bool, read_timeout: Duration, after: Duration) -> Rig {
    let ca_dir = tempfile::tempdir().unwrap();
    let ca = Arc::new(CertAuthority::load_or_create(ca_dir.path()).unwrap());
    let mut config = ProxyConfig {
        listen: "127.0.0.1:0".parse().unwrap(),
        shutdown_grace: Duration::from_secs(2),
        pending_after: Some(after),
        ..ProxyConfig::default()
    };
    config.client.read_timeout = read_timeout;
    let (tx, mut rx) = mpsc::unbounded_channel::<EngineEvent>();
    let controller = InterceptController::new(
        InterceptConfig {
            enabled: intercept_on,
            ..InterceptConfig::default()
        },
        Arc::new(PassThrough),
        tx.clone(),
    )
    .unwrap();
    let intercept = controller.handle();
    let proxy = ProxyServer::start(config, ca, Arc::new(controller), tx)
        .await
        .unwrap();
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    // As the app's fan-out does: every event to the recorder; queue ids
    // aside for the test.
    let (rec_tx, rec_rx) = mpsc::unbounded_channel();
    let (q_tx, queued) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            if let EngineEvent::InterceptQueued { id, .. } = &event {
                let _ = q_tx.send(*id);
            }
            if rec_tx.send(event).is_err() {
                return;
            }
        }
    });
    let (recorder, history) = HistoryRecorder::spawn_with(
        store.clone(),
        rec_rx,
        RecorderConfig {
            max_delay: Duration::from_millis(5),
            ..RecorderConfig::default()
        },
    );
    Rig {
        _ca_dir: ca_dir,
        proxy,
        intercept,
        store,
        history,
        queued,
        recorder,
    }
}

impl Rig {
    /// The next pending row / completed row announced by the store.
    async fn next(&mut self, want_end: bool) -> HistorySummary {
        loop {
            let event = tokio::time::timeout(WAIT, self.history.recv())
                .await
                .expect("timed out waiting for the history")
                .unwrap();
            match event {
                HistoryEvent::Pending(s) if !want_end => return *s,
                HistoryEvent::Completed(s) if want_end => return *s,
                HistoryEvent::Added(s) => panic!("a second row: {s:?}"),
                _ => {}
            }
        }
    }

    async fn rows(&self) -> Vec<HistorySummary> {
        self.store.query(HistoryQuery::default()).await.unwrap()
    }

    async fn end(self) {
        self.proxy.shutdown().await;
        let _ = self.recorder.shutdown().await;
    }
}

async fn send(proxy: SocketAddr, origin: SocketAddr, path: &str) -> TcpStream {
    let mut tcp = TcpStream::connect(proxy).await.unwrap();
    let raw = format!("GET http://{origin}{path} HTTP/1.1\r\nHost: {origin}\r\n\r\n");
    tcp.write_all(raw.as_bytes()).await.unwrap();
    tcp
}

async fn answer(tcp: &mut TcpStream) -> String {
    let mut out = Vec::new();
    let _ = tokio::time::timeout(WAIT, tcp.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).into_owned()
}

/// The CQ-5 case: held, edited, forwarded to a server that does not answer.
/// The row is there at once (pending, with the request as sent) and becomes
/// the completed exchange, in place, when the server answers.
#[tokio::test]
async fn a_forwarded_held_request_has_its_row_before_the_server_answers() {
    let gate = Arc::new(Notify::new());
    let origin = origin(Some(gate.clone())).await;
    // A slow-exchange delay the test never reaches: a row that shows up is
    // there because the request was held, not because time passed.
    let late = Duration::from_secs(600);
    let mut r = rig_after(true, Duration::from_secs(30), late).await;
    let mut client = send(r.proxy.local_addr(), origin, "/held2").await;
    let id = tokio::time::timeout(WAIT, r.queued.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(r.rows().await.is_empty(), "held: nothing sent, no row");
    // Held well past `HELD_AT_LEAST`, then forwarded with an edit.
    tokio::time::sleep(Duration::from_millis(80)).await;
    let edited = format!("GET /edited HTTP/1.1\r\nHost: {origin}\r\n\r\n");
    r.intercept
        .forward(id, Some(HttpMessage::request(edited.clone().into_bytes())))
        .unwrap();
    // At once, not after the slow-exchange delay: that wait would time out.
    let pending = r.next(false).await;
    assert_eq!(pending.outcome, HistoryOutcome::Pending);
    assert_eq!(pending.url, "/edited", "the request as sent");
    assert_eq!((pending.status, pending.response_len), (None, None));
    let rec = r.store.get(pending.id).await.unwrap().unwrap();
    assert_eq!(rec.request.as_bytes(), edited.as_bytes());
    assert!(rec.response.is_none());
    assert_eq!(r.rows().await.len(), 1);

    gate.notify_one();
    let done = r.next(true).await;
    assert_eq!(done.id, pending.id, "the same row");
    assert_eq!(done.uuid, pending.uuid);
    assert_eq!(done.outcome, HistoryOutcome::Completed);
    assert_eq!(done.status, Some(200));
    assert!(answer(&mut client).await.ends_with("done"));
    let rows = r.rows().await;
    assert_eq!(rows.len(), 1, "one row per exchange: {rows:?}");
    let rec = r.store.get(done.id).await.unwrap().unwrap();
    assert!(rec.response.unwrap().as_bytes().ends_with(b"done"));
    r.end().await;
}

/// The client gives up while the server is silent: when the exchange ends
/// without an answer relayed, the pending row is failed, not left pending
/// and not doubled.
#[tokio::test]
async fn a_pending_row_is_failed_when_the_client_is_gone() {
    let gate = Arc::new(Notify::new());
    let origin = origin(Some(gate.clone())).await;
    let mut r = rig(false, Duration::from_secs(30)).await;
    let client = send(r.proxy.local_addr(), origin, "/slow").await;
    // Not held: the row comes once the exchange is `pending_after` old.
    let t0 = std::time::Instant::now();
    let pending = r.next(false).await;
    assert!(t0.elapsed() >= AFTER / 2, "{:?}", t0.elapsed());
    assert_eq!(pending.outcome, HistoryOutcome::Pending);
    drop(client);
    gate.notify_one();
    let done = r.next(true).await;
    assert_eq!(done.id, pending.id);
    // Relayed into a closed socket or not: an end either way, one row.
    assert!(
        matches!(
            done.outcome,
            HistoryOutcome::Failed | HistoryOutcome::Completed
        ),
        "{done:?}"
    );
    if done.outcome == HistoryOutcome::Failed {
        let why = done.error.unwrap_or_default();
        assert!(why.starts_with("client-gone: "), "{why}");
    }
    let rows = r.rows().await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_ne!(rows[0].outcome, HistoryOutcome::Pending);
    r.end().await;
}

/// The server never answers: the pending row becomes the timeout row.
#[tokio::test]
async fn a_pending_row_is_failed_when_the_upstream_times_out() {
    let origin = origin(Some(Arc::new(Notify::new()))).await;
    let mut r = rig(false, Duration::from_millis(900)).await;
    let mut client = send(r.proxy.local_addr(), origin, "/never").await;
    let pending = r.next(false).await;
    assert_eq!(pending.outcome, HistoryOutcome::Pending);
    let done = r.next(true).await;
    assert_eq!(done.id, pending.id);
    assert_eq!(done.outcome, HistoryOutcome::Failed);
    let why = done.error.clone().unwrap_or_default();
    assert!(why.starts_with("upstream-timeout: "), "{why}");
    assert_eq!(done.started, pending.started, "the start is the row's own");
    assert!(answer(&mut client).await.starts_with("HTTP/1.1 504"));
    assert_eq!(r.rows().await.len(), 1);
    r.end().await;
}

/// QA-CQ4-11: hexe stopping is not the client leaving. A shutdown reports
/// no end for a pending exchange: its row stays pending in this session and
/// is closed as `interrupted` when the file is opened next (store tests).
#[tokio::test]
async fn a_shutdown_does_not_call_a_pending_row_client_gone() {
    let origin = origin(Some(Arc::new(Notify::new()))).await;
    let mut r = rig(false, Duration::from_secs(30)).await;
    let _client = send(r.proxy.local_addr(), origin, "/in-flight").await;
    let pending = r.next(false).await;
    r.proxy.shutdown().await;
    let _ = r.recorder.shutdown().await;
    while let Ok(e) = r.history.try_recv() {
        assert!(!matches!(e, HistoryEvent::Completed(_)), "{e:?}");
    }
    let row = r.store.get(pending.id).await.unwrap().unwrap().summary;
    assert_eq!(row.outcome, HistoryOutcome::Pending);
    assert_eq!(row.error, None);
}

/// A fast, unheld exchange is one plain insert: never announced as pending.
#[tokio::test]
async fn a_fast_exchange_has_no_pending_phase() {
    // On a loaded machine an exchange can outlast the slow-exchange delay;
    // then it was not a fast one, and the next one is looked at instead.
    for _ in 0..20 {
        if fast_exchange().await {
            return;
        }
    }
    panic!("no exchange was faster than {AFTER:?}");
}

/// One round of the test above; false if the exchange was not fast.
async fn fast_exchange() -> bool {
    let origin = origin(None).await;
    let mut r = rig(false, Duration::from_secs(30)).await;
    let started = std::time::Instant::now();
    let mut client = send(r.proxy.local_addr(), origin, "/fast").await;
    assert!(answer(&mut client).await.ends_with("done"));
    if started.elapsed() >= AFTER {
        r.end().await;
        return false;
    }
    let added = loop {
        match tokio::time::timeout(WAIT, r.history.recv())
            .await
            .unwrap()
            .unwrap()
        {
            HistoryEvent::Added(s) => break s,
            HistoryEvent::Pending(s) => panic!("announced as pending: {s:?}"),
            _ => {}
        }
    };
    assert_eq!(added.outcome, HistoryOutcome::Completed);
    // Past the delay: its timer was cancelled, nothing follows.
    tokio::time::sleep(AFTER * 2).await;
    while let Ok(e) = r.history.try_recv() {
        assert!(
            !matches!(e, HistoryEvent::Pending(_) | HistoryEvent::Completed(_)),
            "{e:?}"
        );
    }
    assert_eq!(r.rows().await.len(), 1);
    r.end().await;
    true
}
