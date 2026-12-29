//! Engine wiring tests (W1): the real proxy, CA, recorder and fan-out on
//! loopback with temporary data directories, observed through the bounded
//! notice channel the UI reads.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use hexe_core::history::{HistoryQuery, HistoryStore, StoreOptions};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Protocol, Scheme, Target, Timings};
use hexe_core::proxy::{ExchangeId, ExchangeOutcome, ProxyExchange};
use hexe_core::EngineEvent;
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

use super::notice::{self, EngineNotice, ListenerState};
use super::{client_config_for, DataPaths, Engine, EngineOptions, UpstreamTls, SHUTDOWN_BOUND};
use crate::action::Action;
use crate::app::AppState;
use crate::keymap::Keymap;
use crate::testkit::engine::{START_BOUND, START_STALLED};
use crate::tools::{Handled, PaneSet, PaneSpec, Split, ToolCx, ToolId, ToolView};

use crate::testkit::engine::{quiet_here, Quiet, WAIT};

/// Longer than Held holds its keys back after a message arrived.
const SETTLED: Duration = Duration::from_millis(500);

fn any_port() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 0))
}

/// The low end of the OS ephemeral range (what `bind(:0)` draws from).
fn ephemeral_floor() -> u16 {
    std::fs::read_to_string("/proc/sys/net/ipv4/ip_local_port_range")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|n| n.parse().ok()))
        .unwrap_or(32768)
}

/// A bound loopback listener on a port **below** the ephemeral range, so no
/// other test's `bind(:0)` can ever be handed this port. That lets a test
/// free it and rebind the *same* address without racing the ephemeral pool
/// (QA-520). Falls back to an ephemeral port if no low port is free.
pub(super) fn reserved_listener() -> (std::net::TcpListener, SocketAddr) {
    let floor = ephemeral_floor();
    let base = 20_000u16;
    if floor > base {
        // Spread concurrent test binaries so two rarely start on one port.
        let span = floor - base;
        // And two tests of this one: each call starts further on, so a port a
        // test let go of to bind it again is not the next one handed out.
        static CALLS: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
        let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let offset = std::process::id() + u32::from(call) * 97;
        let start = base + u16::try_from(offset % u32::from(span)).unwrap_or(0);
        for port in (start..floor).chain(base..start) {
            let addr = SocketAddr::from(([127, 0, 0, 1], port));
            if let Ok(l) = std::net::TcpListener::bind(addr) {
                return (l, addr);
            }
        }
    }
    let l = std::net::TcpListener::bind(any_port()).expect("bind an ephemeral port");
    let addr = l.local_addr().expect("local addr of the bound listener");
    (l, addr)
}

fn options(dir: &Path, listen: SocketAddr, intercept: bool) -> EngineOptions {
    EngineOptions {
        paths: Some(DataPaths::under(dir)),
        listen,
        intercept_on_start: intercept,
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
        upstream: Default::default(),
        example: None,
    }
}

/// Playtest B1: the setting decides, in both directions; core's verifying
/// default is never what turns verification on or off for the proxy.
#[test]
fn upstream_tls_follows_the_setting() {
    let dir = tempfile::tempdir().unwrap();
    let mut o = options(dir.path(), any_port(), false);
    o.upstream_tls_verify = false;
    assert_eq!(
        client_config_for(&o, None, &Default::default()).tls,
        UpstreamTls::InsecureNoVerify
    );
    o.upstream_tls_verify = true;
    assert_eq!(
        client_config_for(&o, None, &Default::default()).tls,
        UpstreamTls::Verify {
            extra_roots: Vec::new()
        }
    );
}

struct Rig {
    engine: Engine,
    rx: mpsc::Receiver<EngineNotice>,
    dir: tempfile::TempDir,
    /// Every notice seen so far, in order.
    seen: Vec<EngineNotice>,
}

async fn rig_with(capacity: usize, intercept: bool, listen: Option<SocketAddr>) -> Rig {
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    };
    let (tx, rx) = notice::channel(capacity);
    let opts = options(dir.path(), listen.unwrap_or_else(any_port), intercept);
    let engine = match tokio::time::timeout(START_BOUND, Engine::start(opts, tx)).await {
        Ok(Ok(e)) => e,
        Ok(Err(e)) => panic!("{e}"),
        Err(_) => panic!("{START_STALLED}"),
    };
    Rig {
        engine,
        rx,
        dir,
        seen: Vec::new(),
    }
}

async fn rig(intercept: bool) -> Rig {
    rig_with(notice::UI_CHANNEL_CAPACITY, intercept, None).await
}

impl Rig {
    /// Reads notices until one satisfies `want`; panics after [`WAIT`].
    async fn wait_for(&mut self, what: &str, want: impl Fn(&EngineNotice) -> bool) -> EngineNotice {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            match tokio::time::timeout_at(deadline, self.rx.recv()).await {
                Ok(Some(n)) => {
                    self.seen.push(n.clone());
                    if want(&n) {
                        return n;
                    }
                }
                Ok(None) => panic!("notice channel closed waiting for {what}"),
                Err(_) => panic!("timed out waiting for {what}; saw {:#?}", self.seen),
            }
        }
    }

    async fn proxy_addr(&mut self) -> SocketAddr {
        match self
            .wait_for("listener running", |n| {
                matches!(n, EngineNotice::Listener(ListenerState::Running(_)))
            })
            .await
        {
            EngineNotice::Listener(ListenerState::Running(a)) => a,
            other => panic!("{other:?}"),
        }
    }

    fn db_path(&self) -> std::path::PathBuf {
        DataPaths::under(self.dir.path()).history_db
    }
}

/// An origin that answers every request with `200 ok` and closes.
async fn origin() -> SocketAddr {
    let listener = match TcpListener::bind(any_port()).await {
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
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 30\r\nConnection: close\r\n\r\n<title>w1 origin</title>hello!",
                    )
                    .await;
            });
        }
    });
    addr
}

/// Sends `GET http://origin/path` through the proxy and returns the raw
/// response (empty if the proxy closed the connection without one).
async fn get_via(proxy: SocketAddr, origin: SocketAddr, path: &str) -> String {
    let mut s = match TcpStream::connect(proxy).await {
        Ok(s) => s,
        Err(e) => panic!("{e}"),
    };
    let req = format!(
        "GET http://{origin}{path} HTTP/1.1\r\nHost: {origin}\r\nConnection: close\r\n\r\n"
    );
    if let Err(e) = s.write_all(req.as_bytes()).await {
        panic!("{e}");
    }
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out).await;
    String::from_utf8_lossy(&out).into_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_proxied_request_reaches_the_ui_and_the_database() {
    let mut rig = rig(false).await;
    let proxy = rig.proxy_addr().await;
    let cert = DataPaths::under(rig.dir.path()).cert_path();
    assert!(
        rig.seen
            .iter()
            .any(|n| matches!(n, EngineNotice::CaReady { cert_path } if *cert_path == cert)),
        "{:#?}",
        rig.seen
    );
    assert!(cert.exists(), "CA created under <data>/ca");
    let origin = origin().await;
    let resp = get_via(proxy, origin, "/w1?x=1").await;
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    let added = rig
        .wait_for("history added", |n| {
            matches!(n, EngineNotice::HistoryAdded { .. })
        })
        .await;
    let EngineNotice::HistoryAdded { summary, total } = added else {
        panic!("{added:?}");
    };
    assert_eq!(total, 1);
    assert_eq!(summary.url, "/w1?x=1");
    assert_eq!(summary.status, Some(200));
    assert_eq!(summary.title.as_deref(), Some("w1 origin"));
    // TRAFFICVIEW-4: a stored mark is told to the lists.
    rig.engine
        .handle()
        .set_history_highlight(summary.id, Some(hexe_core::history::Highlight::Red));
    rig.wait_for("the mark is told", |n| {
        matches!(n, EngineNotice::HistoryAnnotated)
    })
    .await;

    let db = rig.db_path();
    let report = rig.engine.shutdown(SHUTDOWN_BOUND).await;
    assert!(report.cut_off.is_empty(), "{report:?}");
    assert_eq!(report.recorder.map(|r| r.recorded), Some(1));
    let store = match HistoryStore::open(db, StoreOptions::default()).await {
        Ok(s) => s,
        Err(e) => panic!("{e}"),
    };
    let rows = match store.query(HistoryQuery::default()).await {
        Ok(r) => r,
        Err(e) => panic!("{e}"),
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].url, "/w1?x=1");
    assert_eq!(rows[0].port, origin.port());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn intercept_queues_and_toggling_it_off_releases_the_request() {
    let mut rig = rig(true).await;
    let proxy = rig.proxy_addr().await;
    let origin = origin().await;
    let client = tokio::spawn(get_via(proxy, origin, "/held"));
    let queued = rig
        .wait_for("intercept queued", |n| {
            matches!(n, EngineNotice::InterceptQueued { .. })
        })
        .await;
    let EngineNotice::InterceptQueued { summary, pending } = queued else {
        panic!("{queued:?}");
    };
    assert_eq!(pending, 1);
    assert!(summary.url.ends_with("/held"), "{}", summary.url);
    assert!(!client.is_finished(), "parked, not answered");

    let handle = rig.engine.handle();
    assert!(!handle.intercept().toggle());
    // Turning intercept off releases the item; the two notices may come in
    // either order.
    let from = rig.seen.len();
    rig.wait_for("released", |n| {
        matches!(n, EngineNotice::InterceptResolved { pending: 0, .. })
    })
    .await;
    if !rig.seen[from..]
        .iter()
        .any(|n| matches!(n, EngineNotice::InterceptToggled { enabled: false, .. }))
    {
        rig.wait_for("toggled off", |n| {
            matches!(n, EngineNotice::InterceptToggled { enabled: false, .. })
        })
        .await;
    }
    let resp = match tokio::time::timeout(WAIT, client).await {
        Ok(Ok(r)) => r,
        other => panic!("{other:?}"),
    };
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    rig.engine.shutdown(SHUTDOWN_BOUND).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_busy_port_leaves_the_proxy_stopped_and_restart_recovers() {
    // A reserved port below the ephemeral range: once we free it for the
    // restart, no sibling test's `bind(:0)` can steal it first (QA-520).
    let (blocker, busy) = reserved_listener();
    let mut rig = rig_with(64, false, Some(busy)).await;
    let stopped = rig
        .wait_for("stopped", |n| {
            matches!(n, EngineNotice::Listener(ListenerState::Stopped { .. }))
        })
        .await;
    assert!(
        matches!(&stopped, EngineNotice::Listener(ListenerState::Stopped { addr, reason })
            if *addr == busy && reason == "port in use"),
        "{stopped:?}"
    );
    assert!(
        rig.seen
            .iter()
            .any(|n| matches!(n, EngineNotice::Error(t) if t.contains("port in use"))),
        "an error toast: {:#?}",
        rig.seen
    );
    assert_eq!(rig.engine.proxy_addr().await, None);
    // The rest of the engine works: intercept and history are there.
    let handle = rig.engine.handle();
    assert!(handle.history().is_some());
    assert!(!handle.intercept().is_enabled());

    // Free the port; "Restart proxy" brings it up on the same address. On a
    // loaded, shared box the just-freed port can be grabbed by another
    // process in the gap before the restart binds it (QA-520). The reserved
    // port keeps this binary's own `bind(:0)` out of the way, and a bounded
    // retry rides out any residual transient re-occupation without ever
    // weakening what the test checks (recovery on the *same* address).
    drop(blocker);
    let mut recovered = None;
    for attempt in 0..RESTART_TRIES {
        handle.restart_proxy();
        let settled = rig
            .wait_for("restart settles", |n| {
                matches!(
                    n,
                    EngineNotice::Listener(
                        ListenerState::Running(_) | ListenerState::Stopped { .. }
                    )
                )
            })
            .await;
        match settled {
            EngineNotice::Listener(ListenerState::Running(a)) => {
                recovered = Some(a);
                break;
            }
            // Another process re-took the port in the gap; let go and retry.
            other => {
                assert!(
                    matches!(&other, EngineNotice::Listener(ListenerState::Stopped { addr, reason })
                        if *addr == busy && reason == "port in use"),
                    "unexpected restart result on attempt {attempt}: {other:?}"
                );
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
    let addr = recovered.expect("proxy restart should recover on the reserved port");
    assert_eq!(addr, busy);
    assert_eq!(rig.engine.proxy_addr().await, Some(busy));
    rig.engine.shutdown(SHUTDOWN_BOUND).await;
}

/// How many times the busy-port test reissues "Restart proxy" if the freed
/// port is momentarily re-taken before the restart can bind it (QA-520).
const RESTART_TRIES: usize = 30;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unusable_data_dir_degrades_instead_of_failing() {
    // A regular file where the data directory should be: no CA, history in
    // memory, the UI told twice.
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    };
    let file = dir.path().join("not-a-dir");
    if let Err(e) = std::fs::write(&file, b"x") {
        panic!("{e}");
    }
    let (tx, mut rx) = notice::channel(64);
    let engine = match Engine::start(options(&file, any_port(), false), tx).await {
        Ok(e) => e,
        Err(e) => panic!("{e}"),
    };
    let seen = drain(&mut rx, Duration::from_millis(500)).await;
    assert!(
        seen.iter()
            .any(|n| matches!(n, EngineNotice::Warning(t) if t.starts_with("History in memory"))),
        "{seen:#?}"
    );
    assert!(
        seen.iter().any(|n| matches!(
            n,
            EngineNotice::Listener(ListenerState::Stopped { reason, .. }) if reason == "CA unavailable"
        )),
        "{seen:#?}"
    );
    assert!(engine.handle().history().is_some(), "in-memory fallback");
    let report = engine.shutdown(SHUTDOWN_BOUND).await;
    assert!(report.cut_off.is_empty(), "{report:?}");
}

fn exchange(id: u64) -> ProxyExchange {
    ProxyExchange {
        id: ExchangeId(id),
        started: SystemTime::now(),
        client_addr: SocketAddr::from(([127, 0, 0, 1], 40000)),
        target: Target::new(Scheme::Http, "flood.test", 80),
        client_protocol: Protocol::Http1,
        upstream_protocol: Some(Protocol::Http1),
        client_tls: false,
        request: HttpMessage::request(
            format!("GET /{id} HTTP/1.1\r\nHost: flood.test\r\n\r\n").into_bytes(),
        ),
        response: Some(HttpMessage::response(
            b"HTTP/1.1 204 No Content\r\n\r\n".to_vec(),
        )),
        outcome: ExchangeOutcome::Completed,
        timings: Timings::default(),
        tls: None,
        request_truncated: false,
        response_truncated: false,
        listener_port: None,
        request_original: None,
        rewritten_by: Vec::new(),
        wire: Default::default(),
    }
}

/// B2a: 10k exchanges while the UI reads nothing. Emitting never waits,
/// every row is recorded, drops are counted, and once the UI drains, one
/// resync brings the status bar to the exact totals.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_flood_never_blocks_the_proxy_and_the_counters_add_up() {
    const N: u64 = 10_000;
    const CAPACITY: usize = 64;
    let mut rig = rig_with(CAPACITY, false, None).await;
    let proxy = rig.proxy_addr().await;
    let events = rig.engine.handle.inner.events.clone();
    let ui = rig.engine.handle.inner.ui.clone();

    // The proxy's side of the channel: N sends, none of which may wait.
    // (This thread's own work: no await below, and preemption is not waiting.)
    let started = crate::testkit::cpu::Work::start();
    for id in 1..=N {
        assert!(events
            .send(EngineEvent::ProxyExchange(Box::new(exchange(id))))
            .is_ok());
    }
    let emit = started.cpu();
    assert!(emit < Duration::from_secs(2), "emitting took {emit:?}");

    // With the UI channel full, the real proxy still serves traffic.
    let origin = origin().await;
    let resp = match tokio::time::timeout(WAIT, get_via(proxy, origin, "/during-flood")).await {
        Ok(r) => r,
        Err(_) => panic!("the proxy blocked while the UI channel was full"),
    };
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");

    // Every row reaches the database.
    let store = match rig.engine.handle.history() {
        Some(s) => s.clone(),
        None => panic!("no history"),
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        if store.len().await.ok() == Some(N + 1) {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "rows not recorded");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Let the fan-out finish with the history feed.
    tokio::time::sleep(quiet_here(Duration::from_millis(300))).await;
    let before = ui.stats();
    assert!(before.dropped > 0, "the channel overflowed: {before:?}");
    assert_eq!(
        before.offered,
        before.accepted + before.dropped,
        "{before:?}"
    );

    // Drain as the UI would, applying everything to an AppState.
    let mut state = match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    };
    // Notices read while waiting for the listener count as received too.
    let mut received = rig.seen.len() as u64;
    let mut last_resync = None;
    let quiet = Quiet::new(Duration::from_millis(500));
    while let Some(n) = quiet.next(&mut rig.rx).await {
        received += 1;
        if let EngineNotice::Resync(s) = &n {
            last_resync = Some(*s);
        }
        state.handle_notice(n);
    }
    let after = ui.stats();
    assert_eq!(received, after.delivered, "{after:?}");
    assert!(
        received <= after.accepted + 16,
        "bounded: {received} {after:?}"
    );
    let resync = match last_resync {
        Some(r) => r,
        None => panic!("no resync after drops"),
    };
    assert_eq!(resync.history, N + 1);
    assert_eq!(resync.dropped, after.dropped);
    assert_eq!(state.proxy.history, Some(N + 1), "status bar converged");
    assert_eq!(state.proxy.dropped, after.dropped);

    let report = rig.engine.shutdown(SHUTDOWN_BOUND).await;
    assert!(report.cut_off.is_empty(), "{report:?}");
    assert_eq!(report.notices.dropped, after.dropped);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_with_parked_items_finishes_within_the_bound() {
    let mut rig = rig(true).await;
    let proxy = rig.proxy_addr().await;
    let origin = origin().await;
    let clients: Vec<_> = (0..3)
        .map(|i| {
            let path = format!("/parked{i}");
            tokio::spawn(async move { get_via(proxy, origin, &path).await })
        })
        .collect();
    rig.wait_for("three parked", |n| {
        matches!(n, EngineNotice::InterceptQueued { pending: 3, .. })
    })
    .await;
    let started = std::time::Instant::now();
    let report = rig.engine.shutdown(SHUTDOWN_BOUND).await;
    let took = started.elapsed();
    assert!(took < SHUTDOWN_BOUND, "took {took:?}");
    assert_eq!(report.parked, 3);
    assert!(report.cut_off.is_empty(), "{report:?}");
    for c in clients {
        let resp = match tokio::time::timeout(WAIT, c).await {
            Ok(Ok(r)) => r,
            other => panic!("{other:?}"),
        };
        assert!(!resp.contains("200 OK"), "nothing was forwarded: {resp}");
    }
}

fn status_row(state: &AppState) -> String {
    let mut term = match Terminal::new(TestBackend::new(200, 30)) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    if let Err(e) = term.draw(|f| {
        crate::ui::render(state, f);
    }) {
        panic!("{e}");
    }
    let buf = term.backend().buffer();
    (0..buf.area.width)
        .map(|x| buf[(x, buf.area.height - 1)].symbol().to_owned())
        .collect()
}

/// The lens rail's Traffic row at 200 columns, up to its count (the
/// history count the classic status bar called `N logged`).
fn rail_traffic(state: &AppState) -> String {
    let mut term = match Terminal::new(TestBackend::new(200, 30)) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    if let Err(e) = term.draw(|f| {
        crate::ui::render(state, f);
    }) {
        panic!("{e}");
    }
    let buf = term.backend().buffer();
    (0..buf.area.height)
        .map(|y| (0..36).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .find(|row| {
            // Not the title over the entries.
            !row.contains('▾')
                && row
                    .trim_start()
                    .trim_start_matches('▸')
                    .trim_start()
                    .starts_with("Traffic ")
        })
        .unwrap_or_default()
        .trim_end()
        .to_owned()
}

/// Pumps notices into `state` until `done` holds.
async fn pump(rig: &mut Rig, state: &mut AppState, done: impl Fn(&AppState) -> bool) {
    let deadline = tokio::time::Instant::now() + WAIT;
    while !done(state) {
        match tokio::time::timeout_at(deadline, rig.rx.recv()).await {
            Ok(Some(n)) => state.handle_notice(n),
            other => panic!("state never converged: {other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ctrl_t_round_trips_through_the_engine_to_the_status_bar() {
    let mut rig = rig(false).await;
    let mut state = match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    };
    pump(&mut rig, &mut state, |s| {
        s.proxy.is_running() && s.proxy.history.is_some()
    })
    .await;
    state.attach_engine(rig.engine.handle());
    // The places, not Traffic's page, count the held requests.
    state.apply(Action::History(crate::action::HistoryAction::Places));
    let row = status_row(&state);
    assert!(row.contains("Intercept off"), "{row}");
    let rail = rail_traffic(&state);
    assert!(rail.ends_with(" 0"), "{rail:?}");

    state.apply(Action::ToggleIntercept);
    assert!(!state.proxy.intercept, "the indicator waits for the engine");
    pump(&mut rig, &mut state, |s| s.proxy.intercept).await;
    let row = status_row(&state);
    assert!(row.contains("Intercept on"), "{row}");

    // A parked request shows up as a pending badge and in the quit dialog.
    let proxy = match rig.engine.proxy_addr().await {
        Some(a) => a,
        None => panic!("not running"),
    };
    let origin = origin().await;
    let client = tokio::spawn(get_via(proxy, origin, "/badge"));
    pump(&mut rig, &mut state, |s| s.proxy.pending == 1).await;
    let row = status_row(&state);
    assert!(row.contains("Intercept on · 1 pending"), "{row}");
    assert_eq!(
        state.held(),
        [
            "1 intercepted message will be dropped".to_owned(),
            format!("The proxy on {proxy} will stop"),
        ]
    );

    // In the history view Ctrl+F only says where the message is.
    state.apply(Action::Forward);
    assert!(state
        .toast
        .as_ref()
        .is_some_and(|t| t.text.starts_with("Forward is in Proxy")));
    assert_eq!(state.proxy.pending, 1);

    // In the intercept view Forward (Ctrl+Space) forwards the oldest item.
    state.apply(Action::Intercept(
        crate::action::InterceptCmd::ShowIntercept,
    ));
    tokio::time::sleep(SETTLED).await;
    state.apply(Action::Forward);
    pump(&mut rig, &mut state, |s| s.proxy.pending == 0).await;
    let resp = match tokio::time::timeout(WAIT, client).await {
        Ok(Ok(r)) => r,
        other => panic!("{other:?}"),
    };
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    pump(&mut rig, &mut state, |s| s.proxy.history == Some(1)).await;
    assert!(state
        .toast
        .as_ref()
        .is_some_and(|t| t.text.starts_with("Forwarded GET")));
    // The toast takes the listener's room; without it the count shows.
    state.toast = None;
    // Held's kinds stand where the places were.
    state.apply(Action::Intercept(crate::action::InterceptCmd::HeldPlaces));
    let rail = rail_traffic(&state);
    assert!(rail.ends_with(" 1"), "{rail:?}");

    state.apply(Action::ToggleIntercept);
    pump(&mut rig, &mut state, |s| !s.proxy.intercept).await;
    assert!(status_row(&state).contains("Intercept off"));
    rig.engine.shutdown(SHUTDOWN_BOUND).await;
}

/// A stand-in tool that asks for history through `cx.engine()` and keeps
/// the reply that matches its request id.
#[derive(Debug)]
struct Probe {
    panes: PaneSet,
    asked: Option<u64>,
    got: Arc<Mutex<Option<usize>>>,
}

const PROBE_PANES: &[PaneSpec] = &[PaneSpec {
    title: "Probe",
    context: crate::keymap::Context::List,
    empty: &["probe"],
    hints: &[],
}];

impl ToolView for Probe {
    fn tree(&self) -> crate::dispatch::LensTree {
        // ST6.2: a test probe's tree stands for its pane chain.
        crate::dispatch::chain_tree("probe", "Probe", &self.focus_chain())
    }

    fn id(&self) -> ToolId {
        ToolId::Logger
    }

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        if *action != Action::Search {
            return Handled::No;
        }
        self.asked = cx
            .engine()
            .map(|e| e.query_history(HistoryQuery::default(), None));
        Handled::Yes
    }

    fn on_engine(&mut self, notice: &EngineNotice, _cx: &mut ToolCx) {
        if let EngineNotice::HistoryPage {
            request, result, ..
        } = notice
        {
            if Some(*request) == self.asked {
                if let Ok(mut g) = self.got.lock() {
                    *g = result.as_ref().ok().map(Vec::len);
                }
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tools_query_history_through_cx_engine_and_get_the_reply_as_a_notice() {
    let mut rig = rig(false).await;
    let proxy = rig.proxy_addr().await;
    let origin = origin().await;
    get_via(proxy, origin, "/one").await;
    get_via(proxy, origin, "/two").await;
    let mut state = match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    };
    state.attach_engine(rig.engine.handle());
    pump(&mut rig, &mut state, |s| s.proxy.history == Some(2)).await;

    let got = Arc::new(Mutex::new(None));
    state.tools[ToolId::Logger.index()] = Box::new(Probe {
        panes: PaneSet::new(PROBE_PANES, Split::Rows(&[100])),
        asked: None,
        got: got.clone(),
    });
    state.apply(Action::SelectTab(ToolId::Logger.tab()));
    state.apply(Action::Search);
    let done = |_: &AppState| got.lock().map(|g| g.is_some()).unwrap_or(false);
    pump(&mut rig, &mut state, done).await;
    assert_eq!(got.lock().map(|g| *g).ok().flatten(), Some(2));
    rig.engine.shutdown(SHUTDOWN_BOUND).await;
}

/// Collects notices until none arrives for `quiet`.
async fn drain(rx: &mut mpsc::Receiver<EngineNotice>, quiet: Duration) -> Vec<EngineNotice> {
    let quiet = Quiet::new(quiet);
    let mut seen = Vec::new();
    while let Some(n) = quiet.next(rx).await {
        seen.push(n);
    }
    seen
}

/// QA W1 regression: a fresh data directory, its CA directory and the
/// project directory are owner-only (they hold the CA key and traffic).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn data_directories_are_created_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let mut rig = rig(false).await;
    rig.proxy_addr().await;
    let root = rig.dir.path().join("fresh");
    // The rig's own tempdir exists already; start a second engine under a
    // path that does not.
    let (tx, mut rx) = notice::channel(64);
    let engine = match Engine::start(options(&root, any_port(), false), tx).await {
        Ok(e) => e,
        Err(e) => panic!("{e}"),
    };
    drain(&mut rx, Duration::from_millis(200)).await;
    let mode = |p: &Path| match std::fs::metadata(p) {
        Ok(m) => m.permissions().mode() & 0o777,
        Err(e) => panic!("{}: {e}", p.display()),
    };
    let paths = DataPaths::under(&root);
    assert_eq!(mode(&root), 0o700, "data root");
    assert_eq!(mode(&paths.ca_dir), 0o700, "CA dir");
    let project = match paths.history_db.parent() {
        Some(p) => p.to_path_buf(),
        None => panic!("no project dir"),
    };
    assert_eq!(mode(&project), 0o700, "project dir");
    engine.shutdown(SHUTDOWN_BOUND).await;
    rig.engine.shutdown(SHUTDOWN_BOUND).await;
}

/// B1 rule: a corrupt CA is an error the user sees, never silently
/// replaced; "Restart proxy" tries again and still leaves the files alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_corrupt_ca_stops_the_proxy_and_is_never_regenerated() {
    use hexe_core::cert::{CERT_FILE, KEY_FILE};
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    };
    let paths = DataPaths::under(dir.path());
    if let Err(e) = std::fs::create_dir_all(&paths.ca_dir) {
        panic!("{e}");
    }
    let key = b"-----BEGIN PRIVATE KEY-----\nnot a key\n-----END PRIVATE KEY-----\n";
    let cert = b"garbage";
    for (name, bytes) in [(KEY_FILE, &key[..]), (CERT_FILE, &cert[..])] {
        if let Err(e) = std::fs::write(paths.ca_dir.join(name), bytes) {
            panic!("{e}");
        }
    }
    let (tx, mut rx) = notice::channel(64);
    let engine = match Engine::start(options(dir.path(), any_port(), false), tx).await {
        Ok(e) => e,
        Err(e) => panic!("{e}"),
    };
    let ca_stopped = |seen: &[EngineNotice]| {
        seen.iter().any(|n| {
            matches!(n, EngineNotice::Listener(ListenerState::Stopped { reason, .. })
                if reason == "CA unavailable")
        })
    };
    let seen = drain(&mut rx, Duration::from_millis(300)).await;
    assert!(ca_stopped(&seen), "{seen:#?}");
    assert!(
        seen.iter()
            .any(|n| matches!(n, EngineNotice::Error(t) if t.starts_with("CA unavailable"))),
        "an error toast: {seen:#?}"
    );
    assert!(!seen
        .iter()
        .any(|n| matches!(n, EngineNotice::CaReady { .. })));
    engine.handle().restart_proxy();
    let seen = drain(&mut rx, Duration::from_millis(300)).await;
    assert!(ca_stopped(&seen), "restart fails the same way: {seen:#?}");
    for (name, bytes) in [(KEY_FILE, &key[..]), (CERT_FILE, &cert[..])] {
        let now = std::fs::read(paths.ca_dir.join(name)).ok();
        assert_eq!(now.as_deref(), Some(bytes), "{name} untouched");
    }
    engine.shutdown(SHUTDOWN_BOUND).await;
}

/// A database another process holds locked: history falls back to memory
/// with a "database locked" warning, and the proxy still starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_locked_database_falls_back_to_memory_with_a_warning() {
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    };
    let db = DataPaths::under(dir.path()).history_db;
    if let Some(parent) = db.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            panic!("{e}");
        }
    }
    let holder = match rusqlite::Connection::open(&db) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    };
    if let Err(e) = holder.execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE;") {
        panic!("{e}");
    }
    let (tx, rx) = notice::channel(64);
    let started = std::time::Instant::now();
    let engine = match Engine::start(options(dir.path(), any_port(), false), tx).await {
        Ok(e) => e,
        Err(e) => panic!("{e}"),
    };
    let mut rig = Rig {
        engine,
        rx,
        dir,
        seen: Vec::new(),
    };
    rig.proxy_addr().await;
    // Sent once the start's other notices are out (QA-PS3-2).
    rig.wait_for("the history warning", |n| {
        matches!(n, EngineNotice::Warning(t)
            if t == "History in memory only (database locked) · see log")
    })
    .await;
    let store = match rig.engine.handle().history() {
        Some(s) => s.clone(),
        None => panic!("no history at all"),
    };
    assert_eq!(store.path(), None, "in memory");
    assert!(started.elapsed() < Duration::from_secs(30));
    drop(holder);
    rig.engine.shutdown(SHUTDOWN_BOUND).await;
}

/// QA-PS3-1: a history from before the piece store whose upgrade stops on
/// a damaged value (SQLite's class: corrupt) is an upgrade failure: history
/// runs in memory with the upgrade's warning, and the file is neither set
/// aside nor changed (no fresh, empty history takes its place).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_history_upgrade_keeps_the_file_and_history_in_memory() {
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    };
    let db = DataPaths::under(dir.path()).history_db;
    let Some(folder) = db.parent().map(Path::to_path_buf) else {
        panic!("no folder")
    };
    if let Err(e) = std::fs::create_dir_all(&folder) {
        panic!("{e}");
    }
    // The tables the upgrade reads, hexe's id, schema v8, and one message
    // whose stored bytes are TEXT instead of BLOB.
    let made = rusqlite::Connection::open(&db).and_then(|c| {
        c.execute_batch(
            "CREATE TABLE entries (id INTEGER PRIMARY KEY, req_len INTEGER, resp_len INTEGER);
             CREATE TABLE blobs (hash BLOB PRIMARY KEY, len INTEGER, bytes BLOB, refcount INTEGER);
             CREATE TABLE messages (id INTEGER PRIMARY KEY, req_hash BLOB, resp_hash BLOB);
             INSERT INTO entries (id, req_len) VALUES (1, 4);
             INSERT INTO blobs VALUES (x'01', 4, 'TEXT', 1);
             INSERT INTO messages VALUES (1, x'01', NULL);
             PRAGMA application_id = 1752721513;
             PRAGMA user_version = 8;",
        )
    });
    if let Err(e) = made {
        panic!("{e}");
    }
    let (tx, rx) = notice::channel(64);
    let engine = match Engine::start(options(dir.path(), any_port(), false), tx).await {
        Ok(e) => e,
        Err(e) => panic!("{e}"),
    };
    let mut rig = Rig {
        engine,
        rx,
        dir,
        seen: Vec::new(),
    };
    let name = db
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let want = format!("History in memory only · upgrade failed · {name} unchanged · see log");
    rig.wait_for(
        "the upgrade's warning",
        |n| matches!(n, EngineNotice::Warning(t) if *t == want),
    )
    .await;
    // QA-PS3-2: it comes after the proxy started and after every other
    // warning of the start, so no later start-up warning replaces it on
    // screen (the status bar shows the newest toast only).
    let listening = rig
        .seen
        .iter()
        .position(|n| matches!(n, EngineNotice::Listener(ListenerState::Running(_))));
    assert!(listening.is_some(), "{:#?}", rig.seen);
    let last_warning = rig.seen.iter().rev().find_map(|n| match n {
        EngineNotice::Warning(t) => Some(t.clone()),
        _ => None,
    });
    assert_eq!(last_warning.as_deref(), Some(want.as_str()));
    // Whatever was queued by the time start returned: no warning after it.
    while let Ok(n) = rig.rx.try_recv() {
        assert!(
            !matches!(n, EngineNotice::Warning(_)),
            "a later start-up warning: {n:?}"
        );
    }
    assert!(
        !rig.seen
            .iter()
            .any(|n| matches!(n, EngineNotice::HistorySetAside { .. })),
        "never set aside: {:#?}",
        rig.seen
    );
    let store = match rig.engine.handle().history() {
        Some(s) => s.clone(),
        None => panic!("no history at all"),
    };
    assert_eq!(store.path(), None, "in memory");
    let siblings: Vec<String> = match std::fs::read_dir(&folder) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect(),
        Err(e) => panic!("{e}"),
    };
    assert!(
        !siblings.iter().any(|n| n.contains(".corrupt-")),
        "{siblings:?}"
    );
    rig.engine.shutdown(SHUTDOWN_BOUND).await;
    let version = rusqlite::Connection::open(&db)
        .and_then(|c| c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)));
    assert!(matches!(version, Ok(8)), "{version:?}");
    let messages = rusqlite::Connection::open(&db)
        .and_then(|c| c.query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0)));
    assert!(matches!(messages, Ok(1)), "the file still holds its row");
}

/// "Empty scope means everything" is for intercept and recording only:
/// the scope tools are checked against still asks before an empty scope
/// lets a tool fire at any host.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_empty_scope_still_asks_before_tool_launches() {
    use hexe_core::tools::{Decision, TargetPolicy};
    let mut rig = rig(false).await;
    rig.proxy_addr().await;
    let handle = rig.engine.handle();
    assert!(handle.scope().get().is_empty());
    assert_eq!(
        handle.scope().check("victim.example"),
        Decision::NeedsConfirmation
    );
    rig.engine.shutdown(SHUTDOWN_BOUND).await;
}

/// QA G1 / target.md T1: excludes apply with no include rule, for tools
/// (`EngineHandle::scope`, the policy `ritual_start` uses: denied) and
/// for intercept and the site map (out of scope) alike.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn excludes_deny_tools_even_without_include_rules() {
    use super::EmptyMeansEverything;
    use hexe_core::intercept::ScopeCheck;
    use hexe_core::scope::{Scope, ScopeRule};
    use hexe_core::tools::{Decision, TargetPolicy};
    let mut rig = rig(false).await;
    rig.proxy_addr().await;
    let handle = rig.engine.handle();
    handle.set_scope(Scope::new().exclude(ScopeRule::host("prod.example").unwrap()));
    assert_eq!(handle.scope().check("prod.example"), Decision::Denied);
    assert_eq!(
        handle.scope().check("other.example"),
        Decision::NeedsConfirmation
    );
    // Intercept's reading: everything except the excluded host.
    let req = HttpMessage::request(&b"GET / HTTP/1.1\r\nHost: prod.example\r\n\r\n"[..]);
    let target = Target::new(Scheme::Https, "prod.example", 443);
    let intercept = EmptyMeansEverything(handle.scope().clone());
    assert!(!intercept.in_scope(&target, &req));
    let other = Target::new(Scheme::Https, "other.example", 443);
    assert!(intercept.in_scope(&other, &req));
    assert!(!handle.scope_view().is_unconstrained());
    rig.engine.shutdown(SHUTDOWN_BOUND).await;
}

/// QA W1 regression: Ctrl+T pressed while the engine is still starting
/// survives the engine's first resync (which carries the configured
/// state) and is applied on attach.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_intercept_toggle_before_attach_survives_the_first_resync() {
    let (tx, mut rx) = notice::channel(64);
    let mut state = match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    };
    assert!(!state.proxy.intercept);
    state.apply(Action::ToggleIntercept);
    assert!(state.proxy.intercept);
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    };
    let engine = match Engine::start(options(dir.path(), any_port(), false), tx).await {
        Ok(e) => e,
        Err(e) => panic!("{e}"),
    };
    // The resync (intercept off, as configured) lands before the attach.
    for n in drain(&mut rx, Duration::from_millis(200)).await {
        state.handle_notice(n);
    }
    assert!(state.proxy.history.is_some(), "the resync was applied");
    assert!(state.proxy.intercept, "the user's toggle is still shown");
    state.attach_engine(engine.handle());
    assert!(
        engine.handle().intercept().is_enabled(),
        "applied on attach"
    );
    for n in drain(&mut rx, Duration::from_millis(200)).await {
        state.handle_notice(n);
    }
    assert!(state.proxy.intercept);
    assert!(status_row(&state).contains("Intercept on"));
    engine.shutdown(SHUTDOWN_BOUND).await;
}

/// `InterceptToggled` is offered like traffic notices; when it is dropped
/// on a full channel, the resync that follows still flips the indicator.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_intercept_toggle_is_repaired_by_the_resync() {
    const CAPACITY: usize = 4;
    let mut rig = rig_with(CAPACITY, false, None).await;
    let mut state = match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    };
    pump(&mut rig, &mut state, |s| {
        s.proxy.is_running() && s.proxy.history.is_some()
    })
    .await;
    // Let startup settle, then fill the channel so the toggle is dropped.
    for n in drain(&mut rig.rx, Duration::from_millis(200)).await {
        state.handle_notice(n);
    }
    let ui = rig.engine.handle.inner.ui.clone();
    while ui.offer(EngineNotice::Message("filler".into())) {}
    let dropped = ui.dropped();
    assert!(rig.engine.handle().intercept().toggle());
    let deadline = tokio::time::Instant::now() + WAIT;
    while ui.dropped() == dropped {
        assert!(
            tokio::time::Instant::now() < deadline,
            "toggle never offered"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let seen = drain(&mut rig.rx, Duration::from_millis(300)).await;
    assert!(
        !seen
            .iter()
            .any(|n| matches!(n, EngineNotice::InterceptToggled { .. })),
        "the toggle itself was dropped: {seen:#?}"
    );
    for n in seen {
        state.handle_notice(n);
    }
    assert!(state.proxy.intercept, "resync repaired the indicator");
    assert!(state.proxy.dropped > 0);
    rig.engine.shutdown(SHUTDOWN_BOUND).await;
}

/// QA-CQ4-T2: "Restart proxy" binds the address configured now, not the
/// one hexe started with: the way out of "port in use" (change the port in
/// Settings, restart the proxy) works without restarting hexe.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restart_proxy_binds_the_address_configured_now() {
    let mut rig = rig(false).await;
    let first = rig.proxy_addr().await;
    // A free port no other test's `bind(:0)` can be handed meanwhile.
    let (finder, free) = reserved_listener();
    drop(finder);
    assert_ne!(free, first);
    let handle = rig.engine.handle();
    handle.restart_proxy_on(Some(free));
    let running = rig
        .wait_for("restarted", |n| {
            matches!(n, EngineNotice::Listener(ListenerState::Running(_)))
        })
        .await;
    assert!(
        matches!(running, EngineNotice::Listener(ListenerState::Running(a)) if a == free),
        "on the new address: {running:?}"
    );
    // A plain restart keeps it (the setting did not change back).
    handle.restart_proxy();
    let running = rig
        .wait_for("restarted again", |n| {
            matches!(n, EngineNotice::Listener(ListenerState::Running(_)))
        })
        .await;
    assert!(
        matches!(running, EngineNotice::Listener(ListenerState::Running(a)) if a == free),
        "{running:?}"
    );
    let origin = origin().await;
    let resp = get_via(free, origin, "/on-the-new-port").await;
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    rig.engine.shutdown(SHUTDOWN_BOUND).await;
}

/// "Restart proxy" twice in a row while it runs: both restarts finish,
/// the proxy ends up running and serving, and shutdown is clean.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_double_restart_while_running_ends_with_one_working_listener() {
    let mut rig = rig(false).await;
    let first = rig.proxy_addr().await;
    let handle = rig.engine.handle();
    handle.restart_proxy();
    handle.restart_proxy();
    let mut running = 0;
    let mut last = first;
    while running < 2 {
        if let EngineNotice::Listener(ListenerState::Running(a)) = rig
            .wait_for("restarted", |n| {
                matches!(n, EngineNotice::Listener(ListenerState::Running(_)))
            })
            .await
        {
            last = a;
            running += 1;
        }
    }
    assert_eq!(rig.engine.proxy_addr().await, Some(last));
    let origin = origin().await;
    let resp = get_via(last, origin, "/after-restart").await;
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    let report = rig.engine.shutdown(SHUTDOWN_BOUND).await;
    assert!(report.cut_off.is_empty(), "{report:?}");
}

/// QA W1 regression: after the history feed lags, the recount must not
/// count again the rows whose `Added` events are still buffered. Before the
/// fix the fan-out counted 20 rows, then applied the 4 buffered events on
/// top and resynced the status bar to 24 for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lagged_history_feed_recounts_exactly() {
    use super::fanout::{Fanout, HistoryFeed};
    use hexe_core::history::NewEntry;

    const ROWS: u64 = 20;
    let store = match HistoryStore::open_in_memory(StoreOptions {
        event_capacity: 4,
        ..StoreOptions::default()
    })
    .await
    {
        Ok(s) => s,
        Err(e) => panic!("{e}"),
    };
    // Subscribed before the rows land, like the recorder's feed; read only
    // after 20 inserts into a 4-slot buffer, so it lags.
    let events = store.subscribe();
    for id in 1..=ROWS {
        if let Err(e) = store
            .insert(vec![NewEntry::from_exchange(exchange(id))])
            .await
        {
            panic!("{e}");
        }
    }
    let (ui, mut rx) = notice::channel(64);
    let (_input_tx, input) = mpsc::unbounded_channel();
    let (stop_tx, stop) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(
        Fanout {
            input,
            recorder: None,
            history: Some(HistoryFeed {
                store: store.clone(),
                events,
            }),
            ui,
            stop,
            intercept: false,
            plugins: None,
        }
        .run(),
    );

    // The first resync is the startup count; the second follows the
    // recount after the lag and must say exactly 20. Then one more row:
    // its event must carry the exact total.
    let mut seen = Vec::new();
    let mut resyncs = 0;
    let deadline = tokio::time::Instant::now() + WAIT;
    let last = i64::try_from(ROWS + 1).unwrap_or(i64::MAX);
    let added_total = loop {
        let n = match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(n)) => n,
            other => panic!("no notice: {other:?}; saw {seen:#?}"),
        };
        if let EngineNotice::Resync(s) = &n {
            resyncs += 1;
            assert_eq!(s.history, ROWS, "resync {resyncs}: {s:?}; saw {seen:#?}");
            if resyncs == 2 {
                let entry = NewEntry::from_exchange(exchange(ROWS + 1));
                if let Err(e) = store.insert(vec![entry]).await {
                    panic!("{e}");
                }
            }
        }
        if let EngineNotice::HistoryAdded { summary, total } = &n {
            if summary.id.0 == last {
                break *total;
            }
        }
        seen.push(n);
    };
    assert_eq!(added_total, ROWS + 1, "saw {seen:#?}");
    let _ = stop_tx.send(());
    let stats = match tokio::time::timeout(WAIT, task).await {
        Ok(Ok(s)) => s,
        other => panic!("{other:?}"),
    };
    assert_eq!(stats.resyncs, 1, "one resync after the lag: {stats:?}");
}

/// Renders `state` at 120x40 (twice, so layout feedback settles) and
/// returns the screen text.
fn screen(state: &mut AppState) -> String {
    let mut term = match Terminal::new(TestBackend::new(120, 40)) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    let mut hits = crate::hit::HitMap::new();
    for _ in 0..2 {
        if let Err(e) = term.draw(|f| hits = crate::ui::render(state, f)) {
            panic!("{e}");
        }
        state.drawn(&hits);
    }
    let buf = term.backend().buffer();
    let mut out = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

/// Pumps notices and timers into `state` until the rendered screen
/// satisfies `done`; returns that screen.
async fn pump_screen(rig: &mut Rig, state: &mut AppState, done: impl Fn(&str) -> bool) -> String {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let s = screen(state);
        if done(&s) {
            return s;
        }
        // Fire debounce timers as if their time had come.
        state.tick(std::time::Instant::now() + Duration::from_secs(1));
        match tokio::time::timeout(Duration::from_millis(50), rig.rx.recv()).await {
            Ok(Some(n)) => state.handle_notice(n),
            Ok(None) => panic!("notice channel closed"),
            Err(_) if tokio::time::Instant::now() > deadline => {
                panic!("screen never converged:\n{s}")
            }
            Err(_) => {}
        }
    }
}

/// B7: proxied requests appear in the Proxy history table live, and
/// selecting one by keyboard shows its request and response.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn proxied_requests_show_up_in_the_history_table() {
    let mut rig = rig(false).await;
    let proxy = rig.proxy_addr().await;
    let origin = origin().await;
    let mut state = match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    };
    state.attach_engine(rig.engine.handle());
    // The list and the exchange beside it (§19's page has its own tests).
    state.apply(Action::History(crate::action::HistoryAction::Places));
    get_via(proxy, origin, "/b7-one").await;
    pump_screen(&mut rig, &mut state, |s| s.contains("/b7-one")).await;
    // Live: rows recorded while the table is up appear without any input.
    get_via(proxy, origin, "/b7-two?x=1").await;
    get_via(proxy, origin, "/b7-three").await;
    let s = pump_screen(&mut rig, &mut state, |s| {
        s.contains("/b7-two?x=1") && s.contains("/b7-three")
    })
    .await;
    // L4 (QA-2745, intended): the one-column list has no Title column and
    // no `HTTP history · N` title; the context line's count says it.
    let line = s
        .lines()
        .find(|l| l.contains("Traffic ▾"))
        .unwrap_or_default();
    let list = line.split('│').nth(1).unwrap_or_default();
    let count = list.trim_end().rsplit(' ').next().unwrap_or_default();
    assert_eq!(count, "3", "{s}");

    // Newest first (playtest B3): the last request is the top row (in the
    // list, left of the exchange column's `│`).
    let list: String = s
        .lines()
        .map(|l| l.split('│').nth(1).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n");
    let at = |path: &str| list.find(path).unwrap_or(usize::MAX);
    assert!(at("/b7-three") < at("/b7-two?x=1"), "{s}");
    assert!(at("/b7-two?x=1") < at("/b7-one"), "{s}");
    // Home selects the first row, the newest; its request and response load.
    state.apply(Action::ScrollTop);
    let s = pump_screen(&mut rig, &mut state, |s| {
        s.contains("/b7-three HTTP/1.1") && s.contains("HTTP/1.1 200 OK")
    })
    .await;
    // The response's bottom bar carries size and time (F5; the status is
    // the list's column, folded while constant).
    assert!(s.contains("─ Response ─"), "{s}");
    assert!(s.contains("113 B · "), "{s}");
    rig.engine.shutdown(SHUTDOWN_BOUND).await;
}

/// An origin that records each request head it receives, then answers
/// `200 ok` and closes.
async fn recording_origin() -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
    let listener = match TcpListener::bind(any_port()).await {
        Ok(l) => l,
        Err(e) => panic!("{e}"),
    };
    let addr = match listener.local_addr() {
        Ok(a) => a,
        Err(e) => panic!("{e}"),
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let log = log.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                if let Ok(mut l) = log.lock() {
                    l.push(String::from_utf8_lossy(&buf).into_owned());
                }
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (addr, seen)
}

/// B3: with intercept on, a proxied request parks in the Proxy intercept
/// view; editing a header there by keyboard and pressing Ctrl+F sends the
/// edited bytes to the origin. A second one is dropped with Ctrl+D.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_intercepted_request_edited_in_the_view_reaches_the_origin_edited() {
    use crate::action::InterceptCmd;
    use crate::keymap::chord::Key;
    use crate::keymap::{KeyChord, Mods};

    let mut rig = rig(true).await;
    let proxy = rig.proxy_addr().await;
    let (origin, seen) = recording_origin().await;
    let mut state = match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    };
    state.attach_engine(rig.engine.handle());
    state.apply(Action::Intercept(InterceptCmd::ShowIntercept));

    let client = tokio::spawn(get_via(proxy, origin, "/b3-edit"));
    let s = pump_screen(&mut rig, &mut state, |s| {
        s.contains("GET /b3-edit HTTP/1.1")
    })
    .await;
    assert!(s.contains("▶ Forward"), "{s}");
    assert!(!client.is_finished(), "parked");

    // Ln 2 is `Host: …`; type a header in front of it.
    let key = |k: Key| Action::Key(KeyChord::new(Mods::NONE, k));
    state.apply(key(Key::Down));
    state.apply(key(Key::Home));
    for c in "X-Hexe: edited".chars() {
        state.apply(key(Key::Char(c)));
    }
    state.apply(key(Key::Enter));
    let s = screen(&mut state);
    assert!(s.contains("· edited"), "{s}");
    tokio::time::sleep(SETTLED).await;
    state.apply(Action::Forward);

    let resp = match tokio::time::timeout(WAIT, client).await {
        Ok(Ok(r)) => r,
        other => panic!("{other:?}"),
    };
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    let got = seen.lock().map(|l| l.clone()).unwrap_or_default();
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(
        got[0].contains("\r\nX-Hexe: edited\r\nHost: "),
        "the origin saw the edit: {:?}",
        got[0]
    );

    // A second request is dropped: the client gets no response.
    let client = tokio::spawn(get_via(proxy, origin, "/b3-drop"));
    pump_screen(&mut rig, &mut state, |s| {
        s.contains("GET /b3-drop HTTP/1.1")
    })
    .await;
    tokio::time::sleep(SETTLED).await;
    state.apply(Action::Drop);
    let resp = match tokio::time::timeout(WAIT, client).await {
        Ok(Ok(r)) => r,
        other => panic!("{other:?}"),
    };
    assert!(!resp.contains("200 OK"), "dropped: {resp}");
    let got = seen.lock().map(|l| l.len()).unwrap_or_default();
    assert_eq!(got, 1, "nothing reached the origin");
    let s = pump_screen(&mut rig, &mut state, |s| s.contains("Intercept is on")).await;
    assert!(s.contains("nothing waits"), "{s}");
    rig.engine.shutdown(SHUTDOWN_BOUND).await;
}

/// Recast results carry at most `UI_RESPONSE_CAP` bytes per response to
/// the UI (every hop, flagged truncated, in a fresh buffer); small ones and
/// requests pass untouched.
#[tokio::test]
async fn recast_results_are_capped_for_the_ui() {
    use hexe_core::recast::{
        HistoryItem, Hop, RecastEvent, SendId, SendSummary, SendTimings, TabId,
    };

    use super::fanout::{cap_for_ui, forward_recast, UI_RESPONSE_CAP};

    let t = Target::new(Scheme::Http, "a.test", 80);
    let big = |n: usize| {
        let mut raw = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
        raw.resize(n, b'x');
        HttpMessage::response(raw)
    };
    let request = HttpMessage::request(vec![b'r'; UI_RESPONSE_CAP + 10]);
    let mut item = HistoryItem::new(SystemTime::UNIX_EPOCH, t.clone(), request.clone());
    item.response = Some(big(UI_RESPONSE_CAP + 1));
    item.redirects.push(Hop {
        target: t.clone(),
        request: request.clone(),
        response: big(UI_RESPONSE_CAP),
        timings: SendTimings::default(),
        protocol: None,
        response_truncated: false,
        response_not_kept: None,
        unhooked: None,
        written: None,
    });
    item.redirects.push(Hop {
        target: t,
        request,
        response: big(3 * UI_RESPONSE_CAP),
        timings: SendTimings::default(),
        protocol: None,
        response_truncated: false,
        response_not_kept: None,
        unhooked: None,
        written: None,
    });
    let mut ev = RecastEvent::Completed {
        tab: TabId(1),
        send: SendId(1),
        summary: SendSummary {
            status: Some(200),
            response_len: 0,
            elapsed: Duration::ZERO,
            redirects: 2,
        },
        item: Box::new(item),
        history_ids: Vec::new(),
    };
    cap_for_ui(&mut ev);
    let RecastEvent::Completed { item, .. } = &ev else {
        panic!("{ev:?}");
    };
    let first = item.response.as_ref().map(HttpMessage::len);
    assert_eq!(first, Some(UI_RESPONSE_CAP));
    assert!(item.response_truncated);
    assert_eq!(
        item.request.len(),
        UI_RESPONSE_CAP + 10,
        "requests untouched"
    );
    assert_eq!(item.redirects[0].response.len(), UI_RESPONSE_CAP);
    assert!(!item.redirects[0].response_truncated, "at the cap is whole");
    assert_eq!(item.redirects[1].response.len(), UI_RESPONSE_CAP);
    assert!(item.redirects[1].response_truncated);
    assert!(item.redirects[1]
        .response
        .as_bytes()
        .starts_with(b"HTTP/1.1 200 OK\r\n"));

    // Through the forwarding task onto the bounded UI channel.
    let (etx, erx) = mpsc::unbounded_channel();
    let (ui, mut rx) = notice::channel(4);
    let task = tokio::spawn(forward_recast(erx, ui));
    let mut item = HistoryItem::new(
        SystemTime::UNIX_EPOCH,
        Target::new(Scheme::Http, "a.test", 80),
        HttpMessage::request(b"GET / HTTP/1.1\r\n\r\n".to_vec()),
    );
    item.response = Some(big(UI_RESPONSE_CAP * 2));
    let sent = RecastEvent::Failed {
        tab: TabId(1),
        send: SendId(2),
        error: "x".into(),
        timed_out: false,
        item: Box::new(item),
        history_ids: Vec::new(),
    };
    assert!(etx.send(sent).is_ok());
    drop(etx);
    match tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
        Ok(Some(EngineNotice::Recast(ev))) => match *ev {
            RecastEvent::Failed { item, .. } => {
                assert_eq!(item.response.map(|r| r.len()), Some(UI_RESPONSE_CAP));
                assert!(item.response_truncated);
            }
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
    let _ = task.await;
}

/// Playtest C1: a taken port is reported with the next free one on the same
/// address, before the listener's `Stopped`, and the proxy starts there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_busy_port_is_reported_with_the_next_free_port() {
    let (blocker, busy) = reserved_listener();
    let mut rig = rig_with(64, false, Some(busy)).await;
    let told = rig
        .wait_for("port in use", |n| {
            matches!(n, EngineNotice::ProxyPortInUse { .. })
        })
        .await;
    let EngineNotice::ProxyPortInUse { addr, free } = told else {
        panic!("{told:?}");
    };
    assert_eq!(addr, busy);
    let Some(free) = free else {
        panic!("no free port after {busy}");
    };
    assert!(
        free > busy.port() && free - busy.port() <= 50,
        "{free} after {}",
        busy.port()
    );
    assert!(
        !rig.seen
            .iter()
            .any(|n| matches!(n, EngineNotice::Listener(ListenerState::Stopped { .. }))),
        "the port notice comes before Stopped: {:#?}",
        rig.seen
    );
    rig.wait_for("stopped", |n| {
        matches!(n, EngineNotice::Listener(ListenerState::Stopped { .. }))
    })
    .await;
    // The offered port is one the proxy can start on.
    let chosen = SocketAddr::new(busy.ip(), free);
    rig.engine.handle().restart_proxy_on(Some(chosen));
    let next = rig
        .wait_for("running or taken", |n| {
            matches!(
                n,
                EngineNotice::Listener(ListenerState::Running(_))
                    | EngineNotice::ProxyPortInUse { .. }
            )
        })
        .await;
    // On a shared box another process may take the port in between: then
    // the engine says so again with a further port, which is as good.
    assert!(
        matches!(&next, EngineNotice::Listener(ListenerState::Running(a)) if *a == chosen)
            || matches!(&next, EngineNotice::ProxyPortInUse { addr, free: Some(p) }
                if *addr == chosen && *p > chosen.port()),
        "{next:?}"
    );
    drop(blocker);
    rig.engine.shutdown(SHUTDOWN_BOUND).await;
}

/// F7: the Recast history search runs in the engine, off the caller's
/// thread: the hits come back as notices under the request's id, the last
/// one `done`; a text nothing holds answers with an empty `done`.
#[tokio::test(flavor = "multi_thread")]
async fn recast_search_streams_its_hits_as_notices() {
    use hexe_core::recast::search::{Corpus, Place};
    let mut rig = rig(false).await;
    let handle = rig.engine.handle();
    let mut set = hexe_core::recast::RecastSet::new();
    let target = Target::new(Scheme::Http, "shop.test", 80);
    for path in ["/api/cart", "/api/login?next=needle", "/api/orders"] {
        let raw = format!("GET {path} HTTP/1.1\r\nHost: shop.test\r\n\r\n");
        set.open_message(HttpMessage::request(raw.into_bytes()), target.clone());
    }
    let asked = handle.search_recast(Corpus::of(&set), "NEEDLE".to_owned());
    let mut found = Vec::new();
    loop {
        let n = rig
            .wait_for(
                "recast search",
                |n| matches!(n, EngineNotice::RecastSearch { request, .. } if *request == asked),
            )
            .await;
        let EngineNotice::RecastSearch { hits, done, .. } = n else {
            panic!("not a search notice");
        };
        found.extend(hits);
        if done {
            break;
        }
    }
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].tab.0, 2);
    assert_eq!(found[0].hits[0].place, Place::Path);
    // Nothing holds it: one empty `done`.
    let asked = handle.search_recast(Corpus::of(&set), "absent".to_owned());
    let n = rig
        .wait_for(
            "empty recast search",
            |n| matches!(n, EngineNotice::RecastSearch { request, .. } if *request == asked),
        )
        .await;
    assert!(
        matches!(n, EngineNotice::RecastSearch { ref hits, done: true, .. } if hits.is_empty()),
        "{n:?}"
    );
}

/// A rig over `dir`, whose files are made before the engine starts.
async fn started_over(dir: tempfile::TempDir) -> Rig {
    let (tx, rx) = notice::channel(64);
    let started = Engine::start(options(dir.path(), any_port(), false), tx).await;
    match started {
        Ok(engine) => Rig {
            engine,
            rx,
            dir,
            seen: Vec::new(),
        },
        Err(e) => panic!("{e}"),
    }
}

/// CRASHFILES-4: a link in the history's place is named to the user, and
/// nothing is written through it.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_linked_history_is_refused_and_said() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let db = DataPaths::under(dir.path()).history_db;
    let outside = dir.path().join("outside.sqlite");
    let folder = db.parent().unwrap_or_else(|| panic!("no folder"));
    std::fs::create_dir_all(folder).unwrap_or_else(|e| panic!("{e}"));
    std::os::unix::fs::symlink(&outside, &db).unwrap_or_else(|e| panic!("{e}"));
    let mut rig = started_over(dir).await;
    rig.wait_for(
        "the refusal",
        |n| matches!(n, EngineNotice::Warning(t) if t.contains("is a link or not a regular file")),
    )
    .await;
    rig.engine.shutdown(SHUTDOWN_BOUND).await;
    assert!(!outside.exists(), "written through the link");
}

/// CRASHFILES-7: a `canary.toml` that does not load is set aside, so the
/// next save does not write over it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unreadable_canary_file_is_set_aside() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let file = DataPaths::under(dir.path()).canary_file();
    let folder = file.parent().unwrap_or_else(|| panic!("no folder"));
    std::fs::create_dir_all(folder).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(&file, "[[canary]\n").unwrap_or_else(|e| panic!("{e}"));
    let mut rig = started_over(dir).await;
    rig.wait_for(
        "the warning",
        |n| matches!(n, EngineNotice::Warning(t) if t.contains("set aside as canary.toml.bad")),
    )
    .await;
    rig.engine.shutdown(SHUTDOWN_BOUND).await;
    let kept = std::fs::read_to_string(file.with_file_name("canary.toml.bad"));
    assert_eq!(kept.ok().as_deref(), Some("[[canary]\n"));
}
