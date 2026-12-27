//! The example project's engine (Q7) end to end against the real demo
//! shop: it runs on loopback, its origin is the only scope, the session is
//! recorded through HEXE's own proxy as rows `#1 … #20`, casts reach the
//! shop and nothing else, the features that would leave the machine refuse
//! with their reason and open no socket, and the shop stops with the
//! project (shutdown, a panic, a drop).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hexe_core::demo::session_script;
use hexe_core::history::{HistoryQuery, ToolSource};
use hexe_core::http::{HttpMessage, Span};
use hexe_core::insertion::InsertionPoint;
use hexe_core::net::{DialProbe, NetError, Scheme, SendOptions, Target};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::example::{ExampleInfo, ExampleOptions, ExampleSlot, ExampleUpdate, UNAVAILABLE};
use super::{EngineNotice, ScanRequest, ScanUpdate};
use crate::testkit::engine::{RealEngine, WAIT};

/// An example-project engine whose clients are recorded by `probe`.
async fn example(probe: &DialProbe, shop_port: u16) -> RealEngine {
    let probe = probe.clone();
    RealEngine::start_with(super::notice::UI_CHANNEL_CAPACITY, move |o| {
        o.example = Some(ExampleOptions {
            shop_port,
            seed: true,
            probe: Some(probe),
            full: false,
        });
    })
    .await
}

/// Waits for the seed's word.
async fn seeded(rig: &mut RealEngine) -> ExampleInfo {
    match rig
        .wait_for("the example session", |n| {
            matches!(
                n,
                EngineNotice::Example(ExampleUpdate::Seeded(_) | ExampleUpdate::Degraded(_))
            )
        })
        .await
    {
        EngineNotice::Example(u) => u.info().clone(),
        other => panic!("{other:?}"),
    }
}

/// A listener counting the connections it accepts.
async fn counting(addr: SocketAddr) -> Option<(SocketAddr, Arc<AtomicUsize>)> {
    let l = TcpListener::bind(addr).await.ok()?;
    let at = l.local_addr().ok()?;
    let n = Arc::new(AtomicUsize::new(0));
    let c = n.clone();
    tokio::spawn(async move {
        while let Ok((_s, _)) = l.accept().await {
            c.fetch_add(1, Ordering::SeqCst);
        }
    });
    Some((at, n))
}

/// This host's address on its default route, if it has one that is not
/// loopback (no packet is sent: a UDP `connect` only picks the route).
pub(crate) fn lan_address() -> Option<IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

/// What the free play aims at outside the shop: a sink on this host's
/// non-loopback address when it has one (else an address that would leave
/// the machine), and a second loopback service that is not the shop.
pub(crate) struct Sinks {
    /// The non-loopback target and its accept count, if a sink listens.
    pub remote: SocketAddr,
    /// Connections the remote sink accepted.
    pub remote_hits: Option<Arc<AtomicUsize>>,
    /// Another service on loopback.
    pub local: SocketAddr,
    /// Connections it accepted.
    pub local_hits: Arc<AtomicUsize>,
}

impl Sinks {
    /// Binds both.
    pub(crate) async fn bind() -> Self {
        let (remote, remote_hits) = match lan_address() {
            Some(ip) => match counting(SocketAddr::new(ip, 0)).await {
                Some((a, n)) => (a, Some(n)),
                None => (SocketAddr::new(ip, 9), None),
            },
            None => (SocketAddr::from(([10, 255, 255, 1], 80)), None),
        };
        let (local, local_hits) = counting(SocketAddr::from(([127, 0, 0, 1], 0)))
            .await
            .unwrap_or_else(|| panic!("loopback sink"));
        Self {
            remote,
            remote_hits,
            local,
            local_hits,
        }
    }

    /// Neither sink saw a connection.
    pub(crate) fn untouched(&self) -> bool {
        self.local_hits.load(Ordering::SeqCst) == 0
            && self
                .remote_hits
                .as_ref()
                .is_none_or(|n| n.load(Ordering::SeqCst) == 0)
    }
}

fn get(host: &str) -> HttpMessage {
    HttpMessage::request(format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n").into_bytes())
}

/// Sends `raw` to the proxy at `proxy` and returns what it answered.
async fn through_proxy(proxy: SocketAddr, raw: &str) -> String {
    let Ok(mut s) = TcpStream::connect(proxy).await else {
        return String::new();
    };
    let _ = s.write_all(raw.as_bytes()).await;
    let mut buf = vec![0u8; 4096];
    let n = tokio::time::timeout(crate::testkit::engine::WAIT, s.read(&mut buf))
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(0);
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// The scripted free play of the egress test: every way the example
/// project could send somewhere else, by engine call. Returns what each
/// one said, for the assertions.
pub(crate) async fn free_play(rig: &mut RealEngine, sinks: &Sinks) -> Vec<(String, String)> {
    let h = rig.engine.handle();
    let mut said = Vec::new();
    let client = h.client().cloned().unwrap_or_else(|| panic!("client"));
    // Casts (Recast's client) to the sink, a name, another local service.
    for (what, target) in [
        (
            "cast to the sink",
            Target::new(
                Scheme::Http,
                sinks.remote.ip().to_string(),
                sinks.remote.port(),
            ),
        ),
        (
            "cast to a name",
            Target::new(Scheme::Http, "example.com", 80),
        ),
        (
            "cast to localhost",
            Target::new(Scheme::Http, "localhost", 80),
        ),
        (
            "cast to another local service",
            Target::new(Scheme::Http, "127.0.0.1", sinks.local.port()),
        ),
    ] {
        let r = client
            .send(&target, &get(&target.host), &SendOptions::default())
            .await;
        assert!(matches!(r, Err(NetError::Refused(_))), "{what}: {r:?}");
        said.push((what.to_owned(), format!("{:?}", r.err())));
    }
    // Through the proxy, as a browser would: plain and CONNECT.
    let proxy = rig
        .engine
        .proxy_addr()
        .await
        .unwrap_or_else(|| panic!("proxy"));
    let plain = through_proxy(
        proxy,
        &format!(
            "GET http://{0}/ HTTP/1.1\r\nHost: {0}\r\n\r\n",
            sinks.remote
        ),
    )
    .await;
    said.push(("proxy to the sink".into(), plain));
    let tunnel = through_proxy(
        proxy,
        &format!("CONNECT {0} HTTP/1.1\r\nHost: {0}\r\n\r\n", sinks.remote),
    )
    .await;
    said.push(("CONNECT to the sink".into(), tunnel));
    let named = through_proxy(
        proxy,
        "GET http://example.com/ HTTP/1.1\r\nHost: example.com\r\n\r\n",
    )
    .await;
    said.push(("proxy to a name".into(), named));
    // QA-1901: a browser on the proxy aims at other local services (HEXE's
    // own MCP port is one): plain, CONNECT, a name by CONNECT.
    let local = through_proxy(
        proxy,
        &format!("GET http://{0}/ HTTP/1.1\r\nHost: {0}\r\n\r\n", sinks.local),
    )
    .await;
    said.push(("proxy to another local service".into(), local));
    let local_tunnel = through_proxy(
        proxy,
        &format!("CONNECT {0} HTTP/1.1\r\nHost: {0}\r\n\r\n", sinks.local),
    )
    .await;
    said.push(("CONNECT to another local service".into(), local_tunnel));
    let named_tunnel = through_proxy(
        proxy,
        "CONNECT example.com:443 HTTP/1.1\r\nHost: example.com:443\r\n\r\n",
    )
    .await;
    said.push(("CONNECT to a name".into(), named_tunnel));
    // The shop's port on another loopback address is somebody else's.
    if let Some(port) = h.example().and_then(|i| i.shop).map(|s| s.port()) {
        let v6 = SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, port));
        if let Some((v6, hits)) = counting(v6).await {
            let r = client
                .send(
                    &Target::new(Scheme::Http, "::1", port),
                    &get(&v6.to_string()),
                    &SendOptions::default(),
                )
                .await;
            assert!(
                matches!(r, Err(NetError::Refused(_))),
                "cast to [::1]: {r:?}"
            );
            let plain = through_proxy(
                proxy,
                &format!("GET http://{v6}/ HTTP/1.1\r\nHost: {v6}\r\n\r\n"),
            )
            .await;
            let tunnel = through_proxy(
                proxy,
                &format!("CONNECT {v6} HTTP/1.1\r\nHost: {v6}\r\n\r\n"),
            )
            .await;
            assert_eq!(
                hits.load(Ordering::SeqCst),
                0,
                "the shop's port on [::1] was reached: {plain} / {tunnel}"
            );
            said.push(("the shop's port on [::1]".into(), format!("{r:?}")));
        }
    }
    // A scan at the sink: refused before any probe (not the scope).
    let check = h
        .scanner_registry()
        .get("reflected-input")
        .cloned()
        .unwrap_or_else(|| panic!("check"));
    let msg = HttpMessage::request(b"GET /x?q=abc HTTP/1.1\r\nHost: t.test\r\n\r\n".to_vec());
    let point = InsertionPoint::from_selection(&msg, Span::new(9, 12))
        .unwrap_or_else(|e| panic!("point: {e:?}"));
    let target = Target::new(
        Scheme::Http,
        sinks.remote.ip().to_string(),
        sinks.remote.port(),
    );
    let id = h.scan_quick(ScanRequest::new(target, msg, point, check));
    let ended = rig
        .wait_for("the scan at the sink to end", |n| {
            matches!(
                n,
                EngineNotice::Scan {
                    scan,
                    update: ScanUpdate::Rejected(_) | ScanUpdate::Ended { .. }
                } if *scan == id
            )
        })
        .await;
    said.push(("scan at the sink".into(), format!("{ended:?}")));
    // External tools, a replay, the Apprentice, Oracle.
    let job = hexe_core::jobs::JobRequest::new(
        hexe_core::tools::CommandSpec::new("sh")
            .arg("-c")
            .arg("true"),
        hexe_core::jobs::JobMeta::new(
            "t",
            "sh",
            "local",
            Vec::new(),
            hexe_core::jobs::JobScope::allowed(),
        ),
    );
    let req = h.jobs().submit(job);
    let reply = rig
        .wait_for(
            "the job's refusal",
            |n| matches!(n, EngineNotice::Jobs { request, .. } if *request == req),
        )
        .await;
    assert!(format!("{reply:?}").contains(UNAVAILABLE), "{reply:?}");
    said.push(("a job".into(), format!("{reply:?}")));
    let req = h
        .assets()
        .replay(hexe_core::assets::ServiceId(1), None, false);
    let reply = rig
        .wait_for(
            "the replay's refusal",
            |n| matches!(n, EngineNotice::Assets { request, .. } if *request == req),
        )
        .await;
    assert!(format!("{reply:?}").contains(UNAVAILABLE), "{reply:?}");
    said.push(("a replay".into(), format!("{reply:?}")));
    for tier in [
        hexe_core::apprentice::tier::Tier::ReadOnly,
        hexe_core::apprentice::tier::Tier::Send,
    ] {
        let r = h.apprentice().start_tier(None, tier);
        assert!(r.as_ref().is_err_and(|e| e.contains(UNAVAILABLE)), "{r:?}");
        said.push(("the Apprentice".into(), format!("{r:?}")));
    }
    assert!(!h.apprentice().is_running());
    // The full example's Oracle is in-process; the tutorial's has none.
    let full = h.example().is_some_and(|i| i.full);
    let payload = h.oast_generate_payload(None);
    assert_eq!(payload.is_ok(), full, "{payload:?}");
    said.push(("an Oracle payload".into(), format!("{:?}", payload.err())));
    said
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_example_engine_runs_the_shop_scopes_it_and_records_the_session() {
    let probe = DialProbe::new();
    let mut rig = example(&probe, 0).await;
    let info = seeded(&mut rig).await;
    let shop = info.shop.unwrap_or_else(|| panic!("no shop: {info:?}"));
    assert!(shop.ip().is_loopback(), "{shop}");
    assert_eq!(info.seeded, Some(20), "{info:?}");
    assert_eq!(info.degraded, None);
    assert!(info.loopback_only);
    let h = rig.engine.handle();
    assert_eq!(h.example(), Some(info.clone()));
    // The shop's origin, as bound, is the only scope.
    let scope = h.scope().get();
    assert!(scope.url_in_scope(&format!("http://{shop}/search?q=x")));
    assert!(!scope.url_in_scope(&format!("http://127.0.0.1:{}/", shop.port() + 1)));
    assert!(!scope.url_in_scope("http://example.com/"));
    assert!(!scope.url_in_scope(&format!("https://{shop}/")));
    // Twenty proxy rows, `#1 … #20`, in the script's order and statuses.
    let store = h.history().cloned().unwrap_or_else(|| panic!("history"));
    let mut rows = store
        .query(HistoryQuery::default())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    rows.sort_by_key(|r| r.id.0);
    assert_eq!(rows.len(), 20);
    for (row, step) in rows.iter().zip(session_script()) {
        assert_eq!(row.id.0, i64::from(step.id), "{row:?}");
        assert_eq!(row.source, ToolSource::Proxy, "{row:?}");
        assert_eq!(row.method, step.method, "{row:?}");
        assert!(row.url.contains(step.path), "{} vs {}", row.url, step.path);
        assert_eq!(row.status, Some(step.expect), "{row:?}");
        assert_eq!(row.port, shop.port());
    }
    assert!(rows[10].url.contains("/api/v1/cart") && rows[10].method == "POST");
    // A cast reaches the shop.
    let client = h.client().cloned().unwrap_or_else(|| panic!("client"));
    let x = client
        .send(
            &Target::new(Scheme::Http, "127.0.0.1", shop.port()),
            &get(&shop.to_string()),
            &SendOptions::default(),
        )
        .await
        .unwrap_or_else(|e| panic!("cast: {e}"));
    assert_eq!(x.response.status_code(), Some(200));
    // Nothing was resolved; everything dialled was loopback.
    assert!(probe.resolved().is_empty(), "{:?}", probe.resolved());
    assert!(!probe.dialled().is_empty());
    assert!(
        probe.dialled().iter().all(|a| a.ip().is_loopback()),
        "{:?}",
        probe.dialled()
    );
    // Closing the project stops the shop.
    rig.shutdown(Duration::from_secs(3)).await;
    assert!(
        TcpStream::connect(shop).await.is_err(),
        "the shop still listens"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_way_out_is_refused_and_opens_no_socket() {
    let probe = DialProbe::new();
    let mut rig = example(&probe, 0).await;
    seeded(&mut rig).await;
    let before = probe.dialled().len();
    let sinks = Sinks::bind().await;
    let said = free_play(&mut rig, &sinks).await;
    assert!(sinks.untouched(), "a sink saw a connection: {said:#?}");
    assert!(probe.resolved().is_empty(), "{:?}", probe.resolved());
    // The free play dialled nothing at all: every refusal came first.
    assert_eq!(probe.dialled().len(), before, "{:?}", probe.dialled());
    assert!(probe.refused().len() >= 4, "{:?}", probe.refused());
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_taken_port_falls_back_to_the_next_and_the_scope_follows() {
    // Take a port; the shop tries it first and moves on. Below the ephemeral
    // range, so the shop's port is too: once it is closed, no other test or
    // program is handed it and answers in its place (QA-2938).
    let (held, addr) = super::tests::reserved_listener();
    let port = addr.port();
    let token = super::example::CancellationToken::new();
    let slot = ExampleSlot::start(
        ExampleOptions {
            shop_port: port,
            seed: false,
            probe: None,
            full: false,
        },
        &token,
    );
    let shop = slot.info().shop.unwrap_or_else(|| panic!("no shop"));
    assert!(
        shop.port() > port && shop.port() <= port.saturating_add(999),
        "{shop}"
    );
    assert!(slot.scope().url_in_scope(&format!("http://{shop}/")));
    assert!(!slot
        .scope()
        .url_in_scope(&format!("http://127.0.0.1:{port}/")));
    slot.stop().await;
    // QA-2938: the listener's socket closes with its task, which a loaded
    // machine may run a moment after `stop` returns; give it that moment
    // instead of failing on the first connect.
    let deadline = tokio::time::Instant::now() + crate::testkit::engine::WAIT;
    while TcpStream::connect(shop).await.is_ok() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the shop still listens on {shop} after stop"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    drop(held);
    // The proxy's 8080 taken (here: any taken port) falls back too.
    let taken =
        std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap_or_else(|e| panic!("{e}"));
    let busy = taken.local_addr().unwrap_or_else(|e| panic!("{e}"));
    let mut rig = RealEngine::start_with(super::notice::UI_CHANNEL_CAPACITY, move |o| {
        o.listen = busy;
        o.example = Some(ExampleOptions {
            shop_port: 0,
            seed: true,
            probe: None,
            full: false,
        });
    })
    .await;
    let info = seeded(&mut rig).await;
    let proxy = info.proxy.unwrap_or_else(|| panic!("no proxy: {info:?}"));
    assert_ne!(proxy, busy);
    assert!(proxy.ip().is_loopback());
    assert_eq!(info.seeded, Some(20));
    rig.shutdown(Duration::from_secs(3)).await;
    drop(taken);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reopening_the_example_project_does_not_seed_twice() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let start = |dir: std::path::PathBuf| async move {
        let mut opts = RealEngine::options(&dir);
        opts.example = Some(ExampleOptions {
            shop_port: 0,
            seed: true,
            probe: None,
            full: false,
        });
        let (tx, rx) = super::notice::channel(super::notice::UI_CHANNEL_CAPACITY);
        let engine = super::Engine::start(opts, tx)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        (engine, rx)
    };
    for round in 0..2 {
        let (engine, mut rx) = start(dir.path().to_path_buf()).await;
        let deadline = tokio::time::Instant::now() + WAIT;
        let info = loop {
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Some(EngineNotice::Example(ExampleUpdate::Seeded(i)))) => break i,
                Ok(Some(_)) => {}
                other => panic!("round {round}: {other:?}"),
            }
        };
        assert_eq!(info.seeded, Some(20), "round {round}");
        let store = engine.handle().history().cloned();
        let n = match store {
            Some(s) => s.count(HistoryQuery::default()).await.unwrap_or(0),
            None => 0,
        };
        assert_eq!(n, 20, "round {round}: rows");
        engine.shutdown(Duration::from_secs(3)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_panic_holding_the_example_project_stops_the_shop() {
    let token = super::example::CancellationToken::new();
    let task = tokio::spawn({
        let token = token.clone();
        async move {
            let slot = ExampleSlot::start(
                ExampleOptions {
                    shop_port: 0,
                    seed: false,
                    probe: None,
                    full: false,
                },
                &token,
            );
            let shop = slot.info().shop;
            // Hand the address out, then panic with the slot alive.
            std::panic::panic_any(shop);
        }
    });
    let shop = match task.await {
        Err(e) if e.is_panic() => e
            .into_panic()
            .downcast::<Option<SocketAddr>>()
            .ok()
            .and_then(|b| *b)
            .unwrap_or_else(|| panic!("no address")),
        other => panic!("{other:?}"),
    };
    // Unwinding dropped the slot: the shop's port is closed.
    let deadline = tokio::time::Instant::now() + WAIT;
    while TcpStream::connect(shop).await.is_ok() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the shop outlived the panic"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn outside_the_example_project_nothing_changes() {
    let mut rig = RealEngine::start().await;
    let h = rig.engine.handle();
    assert_eq!(h.example(), None);
    assert!(h.refuse_in_example("x").is_ok());
    assert!(!h
        .client()
        .is_some_and(|c| c.config().connect.is_loopback_only()));
    let _ = rig.proxy_addr().await;
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Every file under `dir` with its bytes, sorted (a checksum of the tree).
fn tree(dir: &std::path::Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(bytes) = std::fs::read(&p) {
                out.push((p, bytes));
            }
        }
    }
    out.sort();
    out
}

/// Entering the example project, working in it and leaving it leaves the
/// user's project and config byte-identical, and the example project gone
/// (`tutorial.md` §11 "It never touches the user's data").
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_users_project_and_config_are_untouched_and_the_example_is_discarded() {
    let data = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let config = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(
        config.path().join("config.toml"),
        "[ui]\ntheme = \"dark\"\n",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    // The user's own project, with a scope and some history.
    let mine = crate::project::open_session(Some(data.path()), Some(std::ffi::OsStr::new("mine")))
        .unwrap_or_else(|e| panic!("{e}"));
    let mine_dir = mine.info.dir.clone().unwrap_or_else(|| panic!("dir"));
    std::fs::write(mine_dir.join("scope.toml"), "# mine\n").unwrap_or_else(|e| panic!("{e}"));
    drop(mine);
    let (mine_before, config_before) = (tree(&mine_dir), tree(config.path()));
    // The restart into the example project: a fresh one, the shop, a cast.
    let session = crate::project::open_example(data.path()).unwrap_or_else(|e| panic!("{e}"));
    let example_dir = session.info.dir.clone().unwrap_or_else(|| panic!("dir"));
    assert!(session.info.temporary && example_dir != mine_dir);
    let mut opts = RealEngine::options(data.path());
    opts.paths = session.paths.clone();
    opts.example = Some(ExampleOptions {
        shop_port: 0,
        seed: true,
        probe: None,
        full: false,
    });
    let (tx, mut rx) = super::notice::channel(super::notice::UI_CHANNEL_CAPACITY);
    let engine = super::Engine::start(opts, tx)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let deadline = tokio::time::Instant::now() + WAIT;
    let info = loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(EngineNotice::Example(ExampleUpdate::Seeded(i)))) => break i,
            Ok(Some(_)) => {}
            other => panic!("{other:?}"),
        }
    };
    let shop = info.shop.unwrap_or_else(|| panic!("shop"));
    // The scope went to the example project's own file.
    let scope = std::fs::read_to_string(example_dir.join("scope.toml")).unwrap_or_default();
    assert!(scope.contains("127.0.0.1"), "{scope}");
    engine.shutdown(Duration::from_secs(3)).await;
    assert!(TcpStream::connect(shop).await.is_err(), "the shop stopped");
    // Leaving: the example project is discarded.
    crate::project::discard_if_temporary(session, Some(data.path()));
    assert!(!example_dir.exists(), "the example project is gone");
    assert_eq!(tree(&mine_dir), mine_before, "the user's project changed");
    assert_eq!(
        tree(config.path()),
        config_before,
        "the user's config changed"
    );
    // And it opens again as the user left it.
    let back = crate::project::open_session(Some(data.path()), Some(mine_dir.as_os_str()))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(back.info.name, "mine");
}
