//! Integration tests for Ritual's Oracle payloads (K6): attacks
//! against an in-process loopback origin, payloads minted by a real
//! [`OastPoller`] over the in-memory OAST backend (never a real server),
//! interactions correlated back to result rows.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hexe_core::http::{HttpMessage, Span};
use hexe_core::insertion::{Context, Encoding, InsertionPoint, InsertionPoints};
use hexe_core::net::h1::{self, BodyReader};
use hexe_core::net::io::{BoxIo, BufConn};
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::oast::{
    InteractionKind, MemoryBackend, OastError, OastPoller, OastStore, Payload, PayloadId,
    PayloadRecord, PollerConfig, PollerHandle, ServerLocation,
};
use hexe_core::ritual::{
    Attack, AttackConfig, AttackEnd, AttackError, AttackEvent, AttackResult, AttackStart,
    AttackType, OracleData, OraclePayloads, PayloadMinter, PayloadSet,
};
use hexe_core::tools::AlwaysAllow;
use hexe_core::EngineEvent;
use tokio::net::TcpListener;
use tokio::sync::mpsc;

const WAIT: Duration = Duration::from_secs(20);

/// A keep-alive origin answering 200 with the request echoed; keeps every
/// request it saw.
async fn spawn_origin() -> (SocketAddr, Arc<Mutex<Vec<Vec<u8>>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let seen = seen2.clone();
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
                    let mut out =
                        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", raw.len())
                            .into_bytes();
                    out.extend_from_slice(&raw);
                    if conn.write_all(&out).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (addr, seen)
}

/// `GET /?a=one&b=two` with points over `one` and `two` (the first `n`).
fn template(port: u16, n: usize) -> (HttpMessage, InsertionPoints) {
    let msg = HttpMessage::request(
        format!("GET /?a=one&b=two HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").into_bytes(),
    );
    let mut points = Vec::new();
    for (word, name) in [("one", "a"), ("two", "b")].into_iter().take(n) {
        let start = msg
            .as_bytes()
            .windows(word.len())
            .position(|w| w == word.as_bytes())
            .unwrap();
        points.push(
            InsertionPoint::new(
                &msg,
                Span::new(start, start + word.len()),
                Context::ParamValue,
                name,
                Encoding::None,
            )
            .unwrap(),
        );
    }
    let points = InsertionPoints::new(&msg, points).unwrap();
    (msg, points)
}

/// A poller over the in-memory backend, with a registered client.
struct Oast {
    backend: MemoryBackend,
    store: OastStore,
    poller: OastPoller,
    events: mpsc::UnboundedReceiver<EngineEvent>,
}

impl Oast {
    async fn start() -> Self {
        let backend = MemoryBackend::new(Some(ServerLocation::new("oast.test")));
        let store = OastStore::open_in_memory().await.unwrap();
        let (tx, events) = mpsc::unbounded_channel();
        let config = PollerConfig {
            interval: Duration::from_secs(3600),
            max_backoff: Duration::from_secs(3600),
        };
        let poller = OastPoller::start(Arc::new(backend.clone()), store.clone(), config, tx)
            .await
            .unwrap();
        let h = poller.handle();
        tokio::time::timeout(WAIT, async {
            while !h.has_client() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("client registered");
        Self {
            backend,
            store,
            poller,
            events,
        }
    }

    fn handle(&self) -> PollerHandle {
        self.poller.handle()
    }

    /// Polls and collects `n` interaction notices as `payload → kinds`.
    async fn hits(&mut self, n: usize) -> Vec<(PayloadId, InteractionKind)> {
        self.handle().poll_now();
        let mut out = Vec::new();
        while out.len() < n {
            let ev = tokio::time::timeout(WAIT, self.events.recv())
                .await
                .expect("interaction notice")
                .expect("poller alive");
            if let EngineEvent::OastInteraction(s) = ev {
                out.push((s.payload_id.clone(), s.kind));
            }
        }
        out
    }
}

fn config(
    port: u16,
    kind: AttackType,
    points: usize,
    sets: Vec<PayloadSet>,
    minter: Option<Arc<dyn PayloadMinter>>,
) -> AttackConfig {
    let (msg, points) = template(port, points);
    let target = Target::new(Scheme::Http, "127.0.0.1", port);
    let sets = sets.into_iter().map(Into::into).collect();
    let mut c = AttackConfig::new(target, msg, points, kind, sets);
    c.options.retries = 0;
    c.oracle = minter;
    c.oracle_note = Some("Ritual #2".to_owned());
    c
}

async fn run(config: AttackConfig) -> Vec<AttackResult> {
    let client = Client::new(ClientConfig::default()).unwrap();
    let mut h = match Attack::start(config, client, None, Arc::new(AlwaysAllow))
        .await
        .unwrap()
    {
        AttackStart::Running(h) => h,
        AttackStart::NeedsConfirmation(_) => panic!("AlwaysAllow needs no confirmation"),
    };
    let mut results = Vec::new();
    loop {
        match tokio::time::timeout(WAIT, h.next_event())
            .await
            .expect("attack stalled")
            .expect("channel closed before Ended")
        {
            AttackEvent::Result(r) => results.push(*r),
            AttackEvent::Ended { end, .. } => {
                assert_eq!(end, AttackEnd::Finished);
                break;
            }
            _ => {}
        }
    }
    results.sort_by_key(|r| r.index);
    results
}

fn oracle(count: u64) -> PayloadSet {
    PayloadSet::Oracle(OraclePayloads::new(count))
}

/// The K6 acceptance test: 5 requests, interactions for 2 of their
/// payloads, and the rows they belong to are the ones that get counts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn five_requests_two_with_interactions_correlate_to_their_rows() {
    let (addr, seen) = spawn_origin().await;
    let mut oast = Oast::start().await;
    let minter: Arc<dyn PayloadMinter> = Arc::new(oast.handle());
    let mut set = OraclePayloads::new(5);
    set.custom_data = OracleData::RequestNumber;
    let cfg = config(
        addr.port(),
        AttackType::Sniper,
        1,
        vec![PayloadSet::Oracle(set)],
        Some(minter),
    );
    let results = run(cfg).await;
    assert_eq!(results.len(), 5);

    // One fresh payload per request, sent as the injected value, with the
    // request number as custom data.
    let sent = seen.lock().unwrap().clone();
    let mut ids = Vec::new();
    for r in &results {
        assert_eq!(r.oracle.len(), 1, "one payload per request");
        let shown = String::from_utf8(r.payloads[0].clone()).unwrap();
        let (id, custom) = Payload::parse_from_host(&shown, "oast.test").unwrap();
        assert_eq!(id, r.oracle[0]);
        assert_eq!(custom.as_deref(), Some((r.index + 1).to_string().as_str()));
        assert!(
            sent.iter()
                .any(|raw| String::from_utf8_lossy(raw).contains(&format!("a={shown}&b=two "))),
            "request carried {shown}"
        );
        ids.push(id);
    }
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(unique.len(), 5, "payloads are fresh");

    // Payloads are recorded (in a batch) with `Ritual #2 · request n`.
    let mut notes = Vec::new();
    tokio::time::timeout(WAIT, async {
        loop {
            notes = oast.store.payloads(0, 0).await.unwrap();
            if notes.len() == 5 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("payloads recorded");
    for r in &results {
        let rec = notes
            .iter()
            .find(|p| p.payload.id() == &r.oracle[0])
            .unwrap();
        assert_eq!(
            rec.note.as_deref(),
            Some(format!("Ritual #2 · request {}", r.index + 1).as_str())
        );
    }

    // The target calls back: request 2 twice (DNS, HTTP), request 5 once.
    let payload_of = |row: usize| -> Payload {
        let r = &results[row];
        let shown = String::from_utf8(r.payloads[0].clone()).unwrap();
        let (id, custom) = Payload::parse_from_host(&shown, "oast.test").unwrap();
        Payload::new(
            id,
            custom.as_deref(),
            Some(ServerLocation::new("oast.test")),
        )
        .unwrap()
    };
    oast.backend.simulate(&payload_of(1), InteractionKind::Dns);
    oast.backend.simulate(&payload_of(1), InteractionKind::Http);
    oast.backend.simulate(&payload_of(4), InteractionKind::Dns);
    let hits = oast.hits(3).await;
    let row_of: HashMap<&PayloadId, u64> =
        results.iter().map(|r| (&r.oracle[0], r.index)).collect();
    let mut per_row: HashMap<u64, Vec<InteractionKind>> = HashMap::new();
    for (id, kind) in &hits {
        per_row.entry(row_of[id]).or_default().push(*kind);
    }
    assert_eq!(per_row.len(), 2);
    assert_eq!(per_row[&1].len(), 2);
    assert_eq!(per_row[&4], [InteractionKind::Dns]);

    // The store answers the same correlation (recount after a restart or
    // a flood).
    let stored = oast.store.hits_for(ids.clone()).await.unwrap();
    assert_eq!(stored.len(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn battering_ram_reuses_one_payload_per_request_and_cluster_bomb_counts_it_as_a_set() {
    let (addr, seen) = spawn_origin().await;
    let oast = Oast::start().await;
    let minter: Arc<dyn PayloadMinter> = Arc::new(oast.handle());

    // Battering ram: the same fresh payload in both positions.
    let cfg = config(
        addr.port(),
        AttackType::BatteringRam,
        2,
        vec![oracle(3)],
        Some(minter.clone()),
    );
    let results = run(cfg).await;
    assert_eq!(results.len(), 3);
    for r in &results {
        assert_eq!(r.oracle.len(), 1);
        let p = String::from_utf8(r.payloads[0].clone()).unwrap();
        let raw = seen.lock().unwrap().clone();
        assert!(raw
            .iter()
            .any(|x| String::from_utf8_lossy(x).contains(&format!("a={p}&b={p} "))));
    }

    // Cluster bomb: 2 numbers × 3 Oracle items = 6 requests, each
    // with its own payload.
    let cfg = config(
        addr.port(),
        AttackType::ClusterBomb,
        2,
        vec![PayloadSet::list(["x", "y"]), oracle(3)],
        Some(minter.clone()),
    );
    let results = run(cfg).await;
    assert_eq!(results.len(), 6);
    let ids: std::collections::HashSet<_> = results.iter().flat_map(|r| r.oracle.clone()).collect();
    assert_eq!(ids.len(), 6, "a fresh payload per request");

    // Sniper over two positions: every request (and so every position)
    // gets a new payload.
    let cfg = config(
        addr.port(),
        AttackType::Sniper,
        2,
        vec![oracle(2)],
        Some(minter),
    );
    let results = run(cfg).await;
    assert_eq!(results.len(), 4);
    let ids: std::collections::HashSet<_> = results.iter().flat_map(|r| r.oracle.clone()).collect();
    assert_eq!(ids.len(), 4);
}

/// A minter whose client never registered (Oracle off or no consent).
#[derive(Debug)]
struct Unready;

impl PayloadMinter for Unready {
    fn ready(&self) -> Result<(), OastError> {
        Err(OastError::Disabled)
    }
    fn mint(&self, _: Option<&str>) -> Result<Payload, OastError> {
        Err(OastError::Disabled)
    }
    fn record(&self, _: Vec<PayloadRecord>) {}
}

#[tokio::test]
async fn oracle_sets_are_refused_without_a_ready_minter_and_send_nothing() {
    let (addr, seen) = spawn_origin().await;
    let client = Client::new(ClientConfig::default()).unwrap();
    for minter in [None, Some(Arc::new(Unready) as Arc<dyn PayloadMinter>)] {
        let cfg = config(addr.port(), AttackType::Sniper, 1, vec![oracle(5)], minter);
        let err = Attack::start(cfg, client.clone(), None, Arc::new(AlwaysAllow))
            .await
            .unwrap_err();
        assert!(matches!(err, AttackError::Oracle(_)), "{err:?}");
    }
    // Other payload types need no minter.
    let cfg = config(
        addr.port(),
        AttackType::Sniper,
        1,
        vec![PayloadSet::Null(1)],
        None,
    );
    assert!(Attack::prepare(cfg, client, None, Arc::new(AlwaysAllow))
        .await
        .is_ok());
    assert!(seen.lock().unwrap().is_empty());
}

/// A minter over its own id generator that remembers what it minted and
/// recorded (and can stop minting, like a client that went away).
#[derive(Debug)]
struct Recording {
    ids: hexe_core::oast::IdGenerator,
    minted: Mutex<Vec<PayloadId>>,
    recorded: Mutex<Vec<PayloadId>>,
    batches: std::sync::atomic::AtomicUsize,
    gone_after: Option<usize>,
}

impl Recording {
    fn new(gone_after: Option<usize>) -> Arc<Self> {
        let key = hexe_core::oast::SecretKey::generate().unwrap();
        Arc::new(Self {
            ids: hexe_core::oast::IdGenerator::new(key.correlation_id()).unwrap(),
            minted: Mutex::new(Vec::new()),
            recorded: Mutex::new(Vec::new()),
            batches: std::sync::atomic::AtomicUsize::new(0),
            gone_after,
        })
    }

    fn minted(&self) -> Vec<PayloadId> {
        self.minted.lock().unwrap().clone()
    }

    fn recorded(&self) -> Vec<PayloadId> {
        self.recorded.lock().unwrap().clone()
    }
}

impl PayloadMinter for Recording {
    fn ready(&self) -> Result<(), OastError> {
        Ok(())
    }
    fn mint(&self, custom: Option<&str>) -> Result<Payload, OastError> {
        let mut minted = self.minted.lock().unwrap();
        if self.gone_after.is_some_and(|n| minted.len() >= n) {
            return Err(OastError::Unreachable("client gone".into()));
        }
        let id = self.ids.next_id()?;
        minted.push(id.clone());
        Payload::new(id, custom, Some(ServerLocation::new("oast.test")))
    }
    fn record(&self, records: Vec<PayloadRecord>) {
        self.batches
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.recorded
            .lock()
            .unwrap()
            .extend(records.into_iter().map(|r| r.payload.id().clone()));
    }
}

async fn start(cfg: AttackConfig) -> hexe_core::ritual::AttackHandle {
    let client = Client::new(ClientConfig::default()).unwrap();
    match Attack::start(cfg, client, None, Arc::new(AlwaysAllow))
        .await
        .unwrap()
    {
        AttackStart::Running(h) => h,
        AttackStart::NeedsConfirmation(_) => panic!("AlwaysAllow needs no confirmation"),
    }
}

/// QA K6: a paused attack used to keep up to 255 sent payloads
/// unrecorded for as long as it stayed paused (their interactions had no
/// note, and a kill lost them). The producer now records them once it
/// waits longer than `RECORD_LINGER`; cancelling records the rest, so
/// nothing minted is ever left out.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_attack_records_its_minted_payloads_and_cancel_loses_none() {
    let (addr, _seen) = spawn_origin().await;
    let rec = Recording::new(None);
    let minter: Arc<dyn PayloadMinter> = rec.clone();
    let mut cfg = config(
        addr.port(),
        AttackType::Sniper,
        1,
        vec![oracle(10_000)],
        Some(minter),
    );
    cfg.options.concurrency = 2;
    let mut h = start(cfg).await;
    h.pause();
    // While paused, everything minted so far gets recorded (well before
    // a batch of 256 fills: the queue holds only a few requests).
    tokio::time::timeout(WAIT, async {
        loop {
            let minted = rec.minted();
            if !minted.is_empty() && rec.recorded() == minted {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("a paused attack records what it minted");
    assert!(rec.minted().len() < 256);
    // Resume, let it run a little, cancel mid-batch.
    h.resume();
    let mut results = 0;
    while results < 20 {
        match tokio::time::timeout(WAIT, h.next_event()).await.unwrap() {
            Some(AttackEvent::Result(_)) => results += 1,
            Some(_) => {}
            None => panic!("attack ended early"),
        }
    }
    h.cancel();
    while let Some(ev) = tokio::time::timeout(WAIT, h.next_event()).await.unwrap() {
        if matches!(ev, AttackEvent::Ended { .. }) {
            break;
        }
    }
    tokio::time::timeout(WAIT, async {
        loop {
            if rec.recorded().len() == rec.minted().len() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("cancel records the rest");
    let mut recorded = rec.recorded();
    let mut minted = rec.minted();
    recorded.sort();
    minted.sort();
    assert_eq!(recorded, minted, "every minted payload recorded once");
}

/// A fast attack still records in full batches, not one per request.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_fast_attack_records_in_batches() {
    let (addr, _seen) = spawn_origin().await;
    let rec = Recording::new(None);
    let minter: Arc<dyn PayloadMinter> = rec.clone();
    let mut cfg = config(
        addr.port(),
        AttackType::Sniper,
        1,
        vec![oracle(600)],
        Some(minter),
    );
    cfg.options.concurrency = 8;
    let results = run(cfg).await;
    assert_eq!(results.len(), 600);
    assert_eq!(rec.recorded().len(), 600);
    let batches = rec.batches.load(std::sync::atomic::Ordering::Relaxed);
    assert!(batches <= 10, "{batches} store writes for 600 payloads");
}

/// Two Oracle sets in one request (Pitchfork) mint one payload each;
/// both ids belong to the row. A client that goes away mid-attack turns
/// the remaining requests into errors without sending them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_oracle_sets_mint_two_ids_and_a_vanished_client_sends_nothing() {
    let (addr, seen) = spawn_origin().await;
    let rec = Recording::new(None);
    let minter: Arc<dyn PayloadMinter> = rec.clone();
    let cfg = config(
        addr.port(),
        AttackType::Pitchfork,
        2,
        vec![oracle(3), oracle(3)],
        Some(minter),
    );
    let results = run(cfg).await;
    assert_eq!(results.len(), 3);
    for r in &results {
        assert_eq!(r.oracle.len(), 2);
        assert_ne!(r.oracle[0], r.oracle[1]);
        let a = String::from_utf8(r.payloads[0].clone()).unwrap();
        let b = String::from_utf8(r.payloads[1].clone()).unwrap();
        assert!(a.starts_with(r.oracle[0].as_str()));
        assert!(b.starts_with(r.oracle[1].as_str()));
    }
    let ids: std::collections::HashSet<_> = results.iter().flat_map(|r| r.oracle.clone()).collect();
    assert_eq!(ids.len(), 6);

    // Mints 2, then the client is gone.
    let before = seen.lock().unwrap().len();
    let rec = Recording::new(Some(2));
    let minter: Arc<dyn PayloadMinter> = rec.clone();
    let cfg = config(
        addr.port(),
        AttackType::Sniper,
        1,
        vec![oracle(5)],
        Some(minter),
    );
    let results = run(cfg).await;
    assert_eq!(results.len(), 5);
    let sent = results.iter().filter(|r| r.error.is_none()).count();
    assert_eq!(sent, 2);
    for r in results.iter().filter(|r| r.error.is_some()) {
        assert!(r.oracle.is_empty());
        assert!(r.history_id.is_none());
    }
    assert_eq!(
        seen.lock().unwrap().len() - before,
        2,
        "unminted requests are not sent"
    );
}
