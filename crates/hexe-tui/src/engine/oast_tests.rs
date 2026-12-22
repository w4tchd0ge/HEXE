//! Oracle wiring tests (K4): the engine with a `MemoryBackend` and
//! with the mock interactsh server, observed through the UI channel.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use hexe_core::oast::store::{CLIENT_FILE, DB_FILE};
use hexe_core::oast::testing::MockInteractsh;
use hexe_core::oast::{
    ClientState, InteractionKind, InteractionSummary, MemoryBackend, OastError, OastQuery,
    PollerConfig, SecretKey,
};
use tokio::sync::mpsc;

use super::notice::{self, EngineNotice, OastHealth};
use super::{
    DataPaths, Engine, EngineHandle, EngineOptions, OastBackendChoice, OastOptions, SHUTDOWN_BOUND,
};

const WAIT: Duration = Duration::from_secs(20);

fn slow() -> PollerConfig {
    PollerConfig {
        interval: Duration::from_secs(3600),
        max_backoff: Duration::from_secs(3600),
    }
}

fn options(dir: &Path, backend: Option<OastBackendChoice>) -> EngineOptions {
    EngineOptions {
        paths: Some(DataPaths::under(dir)),
        listen: SocketAddr::from(([127, 0, 0, 1], 0)),
        intercept_on_start: false,
        upstream_tls_verify: true,
        oracle: backend.map(|backend| OastOptions {
            backend,
            poll: slow(),
            consent: None,
        }),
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
    }
}

struct Rig {
    engine: Engine,
    rx: mpsc::Receiver<EngineNotice>,
    seen: Vec<EngineNotice>,
}

async fn start(dir: &Path, backend: Option<OastBackendChoice>) -> Rig {
    let (tx, rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    let engine = match Engine::start(options(dir, backend), tx).await {
        Ok(e) => e,
        Err(e) => panic!("{e}"),
    };
    Rig {
        engine,
        rx,
        seen: Vec::new(),
    }
}

impl Rig {
    fn handle(&self) -> EngineHandle {
        self.engine.handle()
    }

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

    async fn health(&mut self, want: OastHealth) {
        let what = format!("{want:?}");
        self.wait_for(
            &what,
            |n| matches!(n, EngineNotice::OastStatus(h) if *h == want),
        )
        .await;
    }

    async fn interaction(&mut self) -> InteractionSummary {
        match self
            .wait_for("interaction", |n| {
                matches!(n, EngineNotice::OastInteraction(_))
            })
            .await
        {
            EngineNotice::OastInteraction(s) => *s,
            other => panic!("{other:?}"),
        }
    }

    async fn stop(self) {
        let report = self.engine.shutdown(SHUTDOWN_BOUND).await;
        assert!(report.cut_off.is_empty(), "{:?}", report.cut_off);
    }
}

fn memory(backend: &MemoryBackend) -> Option<OastBackendChoice> {
    Some(OastBackendChoice::Custom(Arc::new(backend.clone())))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_simulated_hit_reaches_the_ui_and_is_persisted() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let backend = MemoryBackend::default();
    let mut rig = start(dir.path(), memory(&backend)).await;
    rig.health(OastHealth::Ok).await;
    let h = rig.handle();
    assert_eq!(h.oast_status(), OastHealth::Ok);
    let p = h
        .oast_generate_payload(Some("w1"))
        .unwrap_or_else(|e| panic!("{e}"));
    backend.simulate(&p, InteractionKind::Dns);
    h.oast_poll_now();
    let hit = rig.interaction().await;
    assert_eq!(hit.payload_id, *p.id());
    assert_eq!(hit.custom_data.as_deref(), Some("w1"));

    // Stored: the query and the payload list answer from disk.
    let req = h.query_oast(OastQuery::all());
    match rig
        .wait_for(
            "page",
            |n| matches!(n, EngineNotice::OastPage { request, .. } if *request == req),
        )
        .await
    {
        EngineNotice::OastPage {
            result: Ok(rows), ..
        } => {
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].id, hit.id);
            let req = h.load_oast(rows[0].seq);
            match rig
                .wait_for(
                    "record",
                    |n| matches!(n, EngineNotice::OastRecord { request, .. } if *request == req),
                )
                .await
            {
                EngineNotice::OastRecord {
                    result: Ok(Some(r)),
                    ..
                } => assert!(r.interaction.dns.is_some()),
                other => panic!("{other:?}"),
            }
        }
        other => panic!("{other:?}"),
    }
    // The payload itself is recorded in the background
    // (PollerHandle::generate_payload), so this list can answer before the
    // record lands (QA-2608): re-ask until the payload and its stored hit
    // are both there, within the usual bound.
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let req = h.oast_payloads(0, 0);
        match rig
            .wait_for(
                "payloads",
                |n| matches!(n, EngineNotice::OastPayloads { request, .. } if *request == req),
            )
            .await
        {
            EngineNotice::OastPayloads {
                result: Ok(list), ..
            } => {
                if list.len() == 1 && list[0].record.payload == p && list[0].hits == 1 {
                    break;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "the payload was never listed: {list:?}"
                );
            }
            other => panic!("{other:?}"),
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let oast = DataPaths::under(dir.path()).oast_dir;
    assert!(oast.join(CLIENT_FILE).exists() && oast.join(DB_FILE).exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| {
            std::fs::metadata(p)
                .map(|m| m.permissions().mode() & 0o777)
                .unwrap_or(0)
        };
        assert_eq!(mode(&oast), 0o700);
        assert_eq!(mode(&oast.join(CLIENT_FILE)), 0o600);
        assert_eq!(mode(&oast.join(DB_FILE)), 0o600);
    }
    rig.stop().await;

    // Restart: the same client is restored and sees a hit made while off.
    backend.simulate(&p, InteractionKind::Http);
    let mut rig = start(dir.path(), memory(&backend)).await;
    let late = rig.interaction().await;
    assert_eq!(late.kind, InteractionKind::Http);
    let again = rig
        .handle()
        .oast_generate_payload(None)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        again.id().correlation(),
        p.id().correlation(),
        "same client"
    );
    let req = rig.handle().count_oast(OastQuery::all());
    match rig
        .wait_for(
            "count",
            |n| matches!(n, EngineNotice::OastCount { request, .. } if *request == req),
        )
        .await
    {
        EngineNotice::OastCount { result, .. } => assert_eq!(result, Ok(2)),
        other => panic!("{other:?}"),
    }
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oracle_off_by_default() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let rig = start(dir.path(), None).await;
    let h = rig.handle();
    assert_eq!(h.oast_status(), OastHealth::Off);
    assert!(matches!(
        h.oast_generate_payload(None),
        Err(OastError::Disabled)
    ));
    assert!(!DataPaths::under(dir.path()).oast_dir.exists());
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interactsh_backed_engine_round_trip_and_no_deregister_on_exit() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let mock = MockInteractsh::start(None).await;
    let choice = Some(OastBackendChoice::Interactsh(mock.config()));
    let mut rig = start(dir.path(), choice.clone()).await;
    rig.health(OastHealth::Ok).await;
    assert_eq!(mock.registrations(), 1);
    let h = rig.handle();
    let p = h
        .oast_generate_payload(Some("ish"))
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(p.to_string().ends_with(".oast.test"), "{p}");
    assert!(mock.dns_hit(&p, "TXT"));
    assert!(mock.http_hit(&p));
    h.oast_poll_now();
    let a = rig.interaction().await;
    let b = rig.interaction().await;
    assert_eq!(
        (a.kind, b.kind),
        (InteractionKind::Dns, InteractionKind::Http)
    );
    assert_eq!(a.detail, "TXT query");
    assert_eq!(b.detail, "GET /ssrf?x=1 HTTP/1.1");
    rig.stop().await;
    assert_eq!(mock.deregistrations(), 0, "exit keeps the registration");

    // Offline hits, then a restart restores (no new registration). The
    // mock's timestamps are fixed, so a repeated hit is byte-identical and
    // dedups (interactsh ids hash the content); a new query type is new.
    assert!(mock.http_hit(&p));
    assert!(mock.dns_hit(&p, "AAAA"));
    let mut rig = start(dir.path(), choice).await;
    let late = rig.interaction().await;
    assert_eq!(late.detail, "AAAA query");
    assert_eq!(mock.registrations(), 1);
    let req = rig.handle().count_oast(OastQuery::all());
    match rig
        .wait_for(
            "count",
            |n| matches!(n, EngineNotice::OastCount { request, .. } if *request == req),
        )
        .await
    {
        EngineNotice::OastCount { result, .. } => assert_eq!(result, Ok(3), "the repeat deduped"),
        other => panic!("{other:?}"),
    }

    // An explicit new client deregisters the old one.
    rig.handle().oast_reset_client();
    rig.wait_for(
        "reset message",
        |n| matches!(n, EngineNotice::Message(m) if m == "New Oracle client started"),
    )
    .await;
    assert_eq!((mock.registrations(), mock.deregistrations()), (2, 1));
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mismatched_saved_client_is_kept_until_a_new_one_is_asked_for() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let oast = DataPaths::under(dir.path()).oast_dir;
    // A client saved by another backend (no interactsh material).
    let saved = ClientState::new(SecretKey::from_bytes(&[5; 32]).unwrap_or_else(|e| panic!("{e}")));
    {
        let store = hexe_core::oast::OastStore::open(&oast)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        store
            .save_client(&saved)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
    }
    let mock = MockInteractsh::start(None).await;
    let mut rig = start(
        dir.path(),
        Some(OastBackendChoice::Interactsh(mock.config())),
    )
    .await;
    rig.health(OastHealth::Stopped {
        reason: "saved client mismatch".into(),
        new_client: true,
    })
    .await;
    rig.wait_for(
        "warning",
        |n| matches!(n, EngineNotice::Warning(w) if w.contains("Oracle client unusable")),
    )
    .await;
    assert!(oast.join(CLIENT_FILE).exists(), "kept");
    assert!(matches!(
        rig.handle().oast_generate_payload(None),
        Err(OastError::Unreachable(_))
    ));
    assert_eq!(mock.registrations(), 0);

    rig.handle().oast_reset_client();
    rig.health(OastHealth::Ok).await;
    assert_eq!(mock.registrations(), 1);
    let backups: Vec<_> = std::fs::read_dir(&oast)
        .unwrap_or_else(|e| panic!("{e}"))
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().ends_with(".bak"))
        .collect();
    assert_eq!(backups.len(), 1);
    let kept = std::fs::read_to_string(backups[0].path()).unwrap_or_default();
    assert!(
        kept.contains(&saved.key.to_base64()),
        "the old key survives"
    );
    assert!(rig.handle().oast_generate_payload(None).is_ok());
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bad_interactsh_config_stops_oracle_with_an_error() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let config = hexe_core::oast::interactsh::InteractshConfig::default(); // no server
    let mut rig = start(dir.path(), Some(OastBackendChoice::Interactsh(config))).await;
    rig.health(OastHealth::Stopped {
        reason: "configuration error".into(),
        new_client: false,
    })
    .await;
    rig.wait_for(
        "error",
        |n| matches!(n, EngineNotice::Error(e) if e.contains("[oracle]")),
    )
    .await;
    rig.stop().await;
}

fn summary(n: u64) -> InteractionSummary {
    InteractionSummary {
        seq: hexe_core::oast::OastSeq(i64::try_from(n).unwrap_or(i64::MAX)),
        id: hexe_core::oast::InteractionId::new(format!("i{n}")),
        kind: InteractionKind::Dns,
        payload_id: hexe_core::oast::PayloadId::parse(&"a".repeat(33))
            .unwrap_or_else(|e| panic!("{e}")),
        custom_data: None,
        client_ip: std::net::IpAddr::from([192, 0, 2, 1]),
        client_port: 53,
        server_at: std::time::SystemTime::UNIX_EPOCH,
        received_at: std::time::SystemTime::UNIX_EPOCH,
        server: None,
        detail: "A query".into(),
    }
}

/// QA-110: an outage reported before any client registered says so (the
/// Ritual form refuses Oracle payloads then); with a registered
/// client it is only a warning.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_outage_says_whether_a_client_is_registered() {
    use hexe_core::oast::BackendStatus;
    use hexe_core::EngineEvent;
    let (ui, mut rx) = notice::channel(4);
    let (tx, events) = mpsc::unbounded_channel();
    let health = Arc::new(std::sync::Mutex::new(OastHealth::Starting));
    let task = tokio::spawn(super::fanout::forward_oast(
        events,
        ui,
        health.clone(),
        Arc::default(),
    ));
    let _ = tx.send(EngineEvent::OastStatus(BackendStatus::Unreachable {
        since: std::time::SystemTime::UNIX_EPOCH,
        error: "connection refused".into(),
    }));
    match tokio::time::timeout(WAIT, rx.recv()).await {
        Ok(Some(EngineNotice::OastStatus(OastHealth::Unreachable { client, .. }))) => {
            assert!(!client, "no poller, no client");
        }
        other => panic!("{other:?}"),
    }
    drop(tx);
    let _ = task.await;
}

/// QA K4: a flood of hits while the UI does not read (a hostile server,
/// the UI suspended for an external editor) never makes the forwarder
/// wait: it keeps draining the poller's channel, announces what fits, and
/// covers the rest with one resync; the latest status still arrives.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_interaction_flood_is_coalesced_not_queued() {
    use hexe_core::oast::BackendStatus;
    use hexe_core::EngineEvent;
    const FLOOD: u64 = 20_000;
    let (ui, mut rx) = notice::channel(4);
    let (tx, events) = mpsc::unbounded_channel();
    let health = Arc::new(std::sync::Mutex::new(OastHealth::Starting));
    let task = tokio::spawn(super::fanout::forward_oast(
        events,
        ui,
        health.clone(),
        Arc::default(),
    ));
    for n in 0..FLOOD {
        let _ = tx.send(EngineEvent::OastInteraction(Box::new(summary(n))));
    }
    let _ = tx.send(EngineEvent::OastStatus(BackendStatus::Unreachable {
        since: std::time::SystemTime::UNIX_EPOCH,
        error: "first".into(),
    }));
    let _ = tx.send(EngineEvent::OastStatus(BackendStatus::Ok));
    // Without the UI reading, the forwarder drains everything: the health
    // it keeps reaches the last status.
    let deadline = tokio::time::Instant::now() + WAIT;
    let current = || {
        health
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    };
    while current() != OastHealth::Ok {
        assert!(tokio::time::Instant::now() < deadline, "forwarder stuck");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // The UI catches up: 4 hits, the latest status (coalesced), a resync.
    let mut hits = 0u64;
    let mut statuses = Vec::new();
    let mut missed = 0u64;
    while hits + missed < FLOOD || statuses.is_empty() {
        match tokio::time::timeout(WAIT, rx.recv()).await {
            Ok(Some(EngineNotice::OastInteraction(_))) => hits += 1,
            Ok(Some(EngineNotice::OastStatus(h))) => statuses.push(h),
            Ok(Some(EngineNotice::OastResync { missed: m })) => missed += m,
            other => panic!("{other:?} after {hits} hits, {missed} missed"),
        }
    }
    assert_eq!(hits, 4);
    assert_eq!(missed, FLOOD - 4);
    assert_eq!(statuses, [OastHealth::Ok], "coalesced to the latest");
    drop(tx);
    let stats = task.await.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(stats.interactions, FLOOD);
    assert_eq!(stats.missed, FLOOD - 4);
    assert_eq!(stats.resyncs, 1);
}

/// QA K5: heartbeats during a flood coalesce to one, after the resync,
/// carrying the latest times, "the user asked" from any of them and the
/// hits of all of them (a requested poll that found 3 must not toast
/// "no new interactions" because a later scheduled one found none).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn heartbeats_coalesce_behind_a_flood_keeping_requested_and_hits() {
    use hexe_core::oast::PollReport;
    use hexe_core::EngineEvent;
    use std::time::UNIX_EPOCH;
    let (ui, mut rx) = notice::channel(2);
    let (tx, events) = mpsc::unbounded_channel();
    let health = Arc::new(std::sync::Mutex::new(OastHealth::Starting));
    let task = tokio::spawn(super::fanout::forward_oast(
        events,
        ui,
        health.clone(),
        Arc::default(),
    ));
    let report = |secs: u64, new: usize, requested: bool| PollReport {
        at: UNIX_EPOCH + Duration::from_secs(secs),
        ok: true,
        last_ok: Some(UNIX_EPOCH + Duration::from_secs(secs)),
        next: UNIX_EPOCH + Duration::from_secs(secs + 5),
        new,
        requested,
        error: None,
    };
    for n in 0..10 {
        let _ = tx.send(EngineEvent::OastInteraction(Box::new(summary(n))));
    }
    let _ = tx.send(EngineEvent::OastPolled(report(1, 3, true)));
    let _ = tx.send(EngineEvent::OastPolled(report(2, 0, false)));
    let _ = tx.send(EngineEvent::OastPolled(report(3, 0, false)));
    // A last status marks that the forwarder drained it all (the UI has
    // not read yet, so everything after the first two hits is waiting).
    let _ = tx.send(EngineEvent::OastStatus(hexe_core::oast::BackendStatus::Ok));
    let deadline = tokio::time::Instant::now() + WAIT;
    while *health
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        != OastHealth::Ok
    {
        assert!(tokio::time::Instant::now() < deadline, "forwarder stuck");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let mut seen = Vec::new();
    loop {
        match tokio::time::timeout(WAIT, rx.recv()).await {
            Ok(Some(n)) => {
                let done = matches!(n, EngineNotice::OastPolled(_));
                seen.push(n);
                if done {
                    break;
                }
            }
            other => panic!("{other:?} after {seen:?}"),
        }
    }
    let polled: Vec<&PollReport> = seen
        .iter()
        .filter_map(|n| match n {
            EngineNotice::OastPolled(r) => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(polled.len(), 1, "{seen:?}");
    let r = polled[0];
    assert!(r.requested);
    assert_eq!(r.new, 3);
    assert_eq!(
        r.at,
        UNIX_EPOCH + Duration::from_secs(3),
        "the latest times"
    );
    let resync = seen
        .iter()
        .position(|n| matches!(n, EngineNotice::OastResync { .. }));
    assert!(
        resync.is_some_and(|i| i + 2 == seen.len()),
        "the heartbeat follows the resync: {seen:?}"
    );
    drop(tx);
    let _ = task.await;
}

/// A memory backend whose client creation hangs once `hang` is set (a
/// registration stuck on the network).
#[derive(Debug, Clone, Default)]
struct HangingBackend {
    inner: MemoryBackend,
    hang: Arc<std::sync::atomic::AtomicBool>,
}

type ClientFuture<'a> =
    hexe_core::oast::BoxFuture<'a, Result<Box<dyn hexe_core::oast::OastClient>, OastError>>;

impl hexe_core::oast::OastBackend for HangingBackend {
    fn create_client(&self) -> ClientFuture<'_> {
        if self.hang.load(std::sync::atomic::Ordering::SeqCst) {
            Box::pin(std::future::pending())
        } else {
            self.inner.create_client()
        }
    }

    fn restore_client(&self, state: ClientState) -> ClientFuture<'_> {
        self.inner.restore_client(state)
    }
}

/// QA K4: a "new client" stuck registering at exit costs the poller its
/// share of the shutdown bound, never the history flush's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stuck_reset_does_not_starve_the_history_flush() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let backend = HangingBackend::default();
    let choice = Some(OastBackendChoice::Custom(Arc::new(backend.clone())));
    let mut rig = start(dir.path(), choice).await;
    rig.health(OastHealth::Ok).await;
    backend
        .hang
        .store(true, std::sync::atomic::Ordering::SeqCst);
    rig.handle().oast_reset_client();
    // Let the reset reach the poller.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let bound = Duration::from_millis(600);
    let started = std::time::Instant::now();
    let report = rig.engine.shutdown(bound).await;
    // The backend hangs forever: the slack is for a loaded machine only.
    assert!(started.elapsed() < bound + Duration::from_secs(5));
    assert_eq!(report.cut_off, ["oracle poller"]);
    assert!(report.recorder.is_some(), "history flushed");
}

async fn start_asking(dir: &Path, backend: &MemoryBackend) -> Rig {
    start_asking_for(dir, backend, "memory").await
}

async fn start_asking_for(dir: &Path, backend: &MemoryBackend, server: &str) -> Rig {
    let mut opts = options(dir, memory(backend));
    if let Some(c) = opts.oracle.as_mut() {
        c.consent = Some(server.into());
    }
    let (tx, rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    let engine = match Engine::start(opts, tx).await {
        Ok(e) => e,
        Err(e) => panic!("{e}"),
    };
    Rig {
        engine,
        rx,
        seen: Vec::new(),
    }
}

/// K7 / E4: with no saved client, nothing registers until the privacy
/// notice is answered; a yes is remembered, a no keeps it off.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn registration_waits_for_consent_and_remembers_it() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let backend = MemoryBackend::default();

    // No: off for the session, nothing saved, asked again next time.
    let mut rig = start_asking(dir.path(), &backend).await;
    rig.wait_for(
        "consent",
        |n| matches!(n, EngineNotice::OastConsent { server } if server == "memory"),
    )
    .await;
    assert_eq!(rig.handle().oast_status(), OastHealth::Starting);
    assert!(matches!(
        rig.handle().oast_generate_payload(None),
        Err(OastError::Unreachable(_))
    ));
    rig.handle().oast_consent(false);
    rig.health(OastHealth::Off).await;
    let oast = DataPaths::under(dir.path()).oast_dir;
    assert!(!oast.join(CLIENT_FILE).exists(), "nothing registered");
    rig.stop().await;

    // Yes: the client registers and the answer is stored.
    let mut rig = start_asking(dir.path(), &backend).await;
    rig.wait_for("consent again", |n| {
        matches!(n, EngineNotice::OastConsent { .. })
    })
    .await;
    rig.handle().oast_consent(true);
    rig.health(OastHealth::Ok).await;
    let p = rig
        .handle()
        .oast_generate_payload(None)
        .unwrap_or_else(|e| panic!("{e}"));
    // A second answer is ignored.
    rig.handle().oast_consent(false);
    // E2: the note is stored.
    tokio::time::sleep(Duration::from_millis(200)).await;
    rig.handle()
        .oast_set_note(p.id().clone(), Some("Ritual #2".into()));
    tokio::time::sleep(Duration::from_millis(200)).await;
    let req = rig.handle().oast_payloads(0, 0);
    match rig
        .wait_for(
            "payloads",
            |n| matches!(n, EngineNotice::OastPayloads { request, .. } if *request == req),
        )
        .await
    {
        EngineNotice::OastPayloads { result: Ok(l), .. } => {
            assert_eq!(l[0].record.note.as_deref(), Some("Ritual #2"));
            assert_eq!(l[0].hits, 0);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(rig.handle().oast_status(), OastHealth::Ok);
    rig.stop().await;

    // Next start: no question.
    let mut rig = start_asking(dir.path(), &backend).await;
    rig.health(OastHealth::Ok).await;
    assert!(
        !rig.seen
            .iter()
            .any(|n| matches!(n, EngineNotice::OastConsent { .. })),
        "{:?}",
        rig.seen
    );
    rig.stop().await;
}

/// QA K7: the consent is per server and keyed on the normalised URL: a
/// trailing slash or a case change is the same server (not asked again,
/// not a bypass either), another server is asked, and agreeing to it keeps
/// the first. No saved client in between, so only the record decides.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn consent_is_per_server_and_ignores_url_spelling() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let backend = MemoryBackend::default();
    let client = DataPaths::under(dir.path()).oast_dir.join(CLIENT_FILE);
    let asked = |rig: &Rig| {
        rig.seen
            .iter()
            .any(|n| matches!(n, EngineNotice::OastConsent { .. }))
    };
    let forget_client = || {
        if client.exists() {
            std::fs::remove_file(&client).unwrap_or_else(|e| panic!("{e}"));
        }
    };

    let mut rig = start_asking_for(dir.path(), &backend, "https://Oast.Example/").await;
    rig.wait_for("consent", |n| matches!(n, EngineNotice::OastConsent { .. }))
        .await;
    assert!(!client.exists(), "nothing registered before the answer");
    rig.handle().oast_consent(true);
    rig.health(OastHealth::Ok).await;
    rig.stop().await;

    for same in ["oast.example", "HTTPS://OAST.EXAMPLE:443//"] {
        forget_client();
        let mut rig = start_asking_for(dir.path(), &backend, same).await;
        rig.health(OastHealth::Ok).await;
        assert!(!asked(&rig), "{same}: asked again");
        rig.stop().await;
    }

    for other in [
        "http://oast.example",
        "https://oast.example:8443",
        "oast.other",
    ] {
        forget_client();
        let mut rig = start_asking_for(dir.path(), &backend, other).await;
        rig.wait_for("consent", |n| matches!(n, EngineNotice::OastConsent { .. }))
            .await;
        assert!(!client.exists(), "{other}: registered without consent");
        assert_eq!(rig.handle().oast_status(), OastHealth::Starting);
        let accept = other == "oast.other";
        rig.handle().oast_consent(accept);
        rig.health(if accept {
            OastHealth::Ok
        } else {
            OastHealth::Off
        })
        .await;
        rig.stop().await;
    }

    // Both agreed servers stay agreed.
    for again in ["https://oast.example", "https://oast.other/"] {
        forget_client();
        let mut rig = start_asking_for(dir.path(), &backend, again).await;
        rig.health(OastHealth::Ok).await;
        assert!(!asked(&rig), "{again}: asked again");
        rig.stop().await;
    }
}

// ---- PC7: a plugin's Oracle provider ----------------------------------------

/// A loopback line-protocol OAST server: `/register` answers 200, `/poll`
/// one HTTP hit on a payload of the polling client.
async fn line_server() -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 2048];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&buf).into_owned();
                let line = head.lines().next().unwrap_or_default();
                let body = match line.strip_prefix("GET /poll?id=") {
                    Some(rest) => {
                        let id = rest.split(' ').next().unwrap_or_default();
                        format!("{id}aaaaaaaaaaaaa.oast.test|http|203.0.113.7:5555|1700000000|GET /hit HTTP/1.1")
                    }
                    None => "ok".to_owned(),
                };
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(reply.as_bytes()).await;
            });
        }
    });
    url
}

fn line_provider(url: &str) -> Arc<dyn hexe_core::plugin::Plugin> {
    let src = format!(
        r#"
fn oracle_providers() {{ [#{{ name: "line", title: "Line OAST" }}] }}
fn oracle_register(name, cfg, session) {{ #{{ method: "POST", url: "{url}/register", body: session.public_id }} }}
fn oracle_payload(name, cfg, session, id) {{ id + ".oast.test" }}
fn oracle_poll(name, cfg, session) {{ #{{ url: "{url}/poll?id=" + session.public_id }} }}
fn oracle_parse(name, cfg, session, response) {{
    let f = response.body.split("|");
    [#{{ id: f[0], protocol: f[1], remote: f[2], at: parse_int(f[3]), raw: f[4] }}]
}}
"#
    );
    let meta = hexe_core::plugin::PluginMeta {
        id: "example.line-oast".to_owned(),
        name: "Line OAST".to_owned(),
        version: "1".to_owned(),
        api_version: hexe_core::plugin::ApiVersion::new(1, 7),
        description: String::new(),
    };
    hexe_core::plugin::rhai_bridge::load_rhai_with(
        meta,
        &src,
        hexe_core::plugin::rhai_bridge::Budget::default(),
        None,
    )
    .unwrap()
}

/// §19: the provider not loaded leaves Oracle off with the reason (no
/// other backend); once it loads with its grants, the privacy notice names
/// the plugin and its host, and after yes it polls the provider.
#[tokio::test]
async fn a_plugin_provider_is_off_until_it_loads_then_asks_and_polls() {
    use hexe_core::plugin::{Capability, PluginAccess};
    let dir = tempfile::tempdir().unwrap();
    let mut rig = start(
        dir.path(),
        Some(OastBackendChoice::Plugin {
            plugin: "example.line-oast".into(),
            name: "line".into(),
        }),
    )
    .await;
    rig.health(OastHealth::Stopped {
        reason: "◇ example.line-oast is not loaded".into(),
        new_client: false,
    })
    .await;
    let url = line_server().await;
    let caps = vec![
        Capability::OracleProvider,
        Capability::Net("127.0.0.1".into()),
    ];
    let handle = rig.handle();
    handle.plugin_registry().set_access(
        "example.line-oast",
        PluginAccess::manifest(caps.clone(), caps, None, vec!["line".into()]),
    );
    handle.plugins().load_plugin(line_provider(&url));
    let consent = rig
        .wait_for("consent", |n| matches!(n, EngineNotice::OastConsent { .. }))
        .await;
    let EngineNotice::OastConsent { server } = consent else {
        unreachable!()
    };
    assert_eq!(server, "◇ example.line-oast (127.0.0.1)");
    handle.oast_consent(true);
    // The first poll runs as the client registers; the hit may arrive
    // before or after the health turns Ok.
    let hit = rig.interaction().await;
    assert_eq!(hit.kind, InteractionKind::Http);
    rig.stop().await;
}

/// Loads the line provider with its grants (`net:127.0.0.1`).
fn load_line_provider(handle: &EngineHandle, url: &str) {
    use hexe_core::plugin::{Capability, PluginAccess};
    let caps = vec![
        Capability::OracleProvider,
        Capability::Net("127.0.0.1".into()),
    ];
    handle.plugin_registry().set_access(
        "example.line-oast",
        PluginAccess::manifest(caps.clone(), caps, None, vec!["line".into()]),
    );
    handle.plugins().load_plugin(line_provider(url));
}

fn line_choice() -> Option<OastBackendChoice> {
    Some(OastBackendChoice::Plugin {
        plugin: "example.line-oast".into(),
        name: "line".into(),
    })
}

/// QA-3013: a saved, consented interactsh client does not stand for the
/// plugin provider's privacy notice: switching to the provider asks for
/// it, and after a no "Start a new Oracle client" asks again instead of
/// registering with the provider's hosts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_backends_saved_client_never_skips_a_providers_notice() {
    use hexe_core::oast::{BackendState, SecretBytes};
    let dir = tempfile::tempdir().unwrap();
    let oast = DataPaths::under(dir.path()).oast_dir;
    {
        let store = hexe_core::oast::OastStore::open(&oast).await.unwrap();
        let mut saved = ClientState::new(SecretKey::from_bytes(&[7; 32]).unwrap());
        saved.backend = BackendState::Interactsh {
            server_url: "https://oast.example".into(),
            secret_uuid: "00000000-0000-4000-8000-000000000000".into(),
            rsa_private_key_pkcs8: SecretBytes::new(vec![1; 16]),
        };
        store.save_client(&saved).await.unwrap();
        store.save_consent("https://oast.example").await.unwrap();
    }
    let mut rig = start(dir.path(), line_choice()).await;
    rig.health(OastHealth::Stopped {
        reason: "◇ example.line-oast is not loaded".into(),
        new_client: false,
    })
    .await;
    let url = line_server().await;
    let handle = rig.handle();
    load_line_provider(&handle, &url);
    let asked = rig
        .wait_for("the provider's notice", |n| {
            matches!(n, EngineNotice::OastConsent { .. })
                || matches!(n, EngineNotice::OastStatus(OastHealth::Stopped { .. }))
        })
        .await;
    assert!(
        matches!(&asked, EngineNotice::OastConsent { server } if server.starts_with("◇ example.line-oast")),
        "{asked:?}"
    );
    handle.oast_consent(false);
    rig.health(OastHealth::Off).await;

    handle.oast_reset_client();
    let again = rig
        .wait_for("asked again", |n| {
            matches!(
                n,
                EngineNotice::OastConsent { .. } | EngineNotice::Message(_)
            )
        })
        .await;
    assert!(
        matches!(&again, EngineNotice::OastConsent { server } if server.starts_with("◇ example.line-oast")),
        "{again:?}"
    );
    assert!(handle.oast_generate_payload(None).is_err(), "no client");
    rig.stop().await;
}

/// QA-3016: unloading the provider drops the backend built from it, so
/// nothing of the plugin outlives its unload (rule 8).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unloading_the_provider_drops_its_backend() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = start(dir.path(), line_choice()).await;
    rig.health(OastHealth::Stopped {
        reason: "◇ example.line-oast is not loaded".into(),
        new_client: false,
    })
    .await;
    let url = line_server().await;
    let handle = rig.handle();
    load_line_provider(&handle, &url);
    rig.wait_for("consent", |n| matches!(n, EngineNotice::OastConsent { .. }))
        .await;
    handle.oast_consent(true);
    rig.interaction().await;
    assert!(handle.inner.oast.backend.lock().unwrap().is_some());
    handle.plugins().unload("example.line-oast".into());
    rig.wait_for("stopped", |n| {
        matches!(n, EngineNotice::OastStatus(OastHealth::Stopped { .. }))
    })
    .await;
    assert!(
        handle.inner.oast.backend.lock().unwrap().is_none(),
        "the unloaded provider's backend outlived it"
    );
    rig.stop().await;
}

// ---- BX7 (G6): a canary paired with an Oracle payload ---------------------------

/// Pairs a new canary with a new payload; the rig's Oracle is up.
async fn paired_canary(rig: &mut Rig) -> (hexe_core::canary::CanaryId, hexe_core::oast::Payload) {
    rig.health(OastHealth::Ok).await;
    let h = rig.handle();
    let p = h
        .oast_generate_payload(None)
        .unwrap_or_else(|e| panic!("{e}"));
    let c = h.canary_create("probe").unwrap_or_else(|e| panic!("{e}"));
    assert!(h.canary_pair(&c.id, Some(p.id().clone())));
    (c.id, p)
}

async fn pairing_state(
    rig: &mut Rig,
    id: hexe_core::canary::CanaryId,
) -> hexe_core::canary::pairing::PairState {
    let req = rig.handle().canary_pairing(id);
    match rig
        .wait_for(
            "pairing",
            |n| matches!(n, EngineNotice::CanaryPairing { request, .. } if *request == req),
        )
        .await
    {
        EngineNotice::CanaryPairing { result: Ok(r), .. } => r.state(),
        other => panic!("{other:?}"),
    }
}

/// A blind callback nobody in HEXE loaded: ready to draft one finding; the
/// pairing is kept in `canary.toml`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paired_canarys_blind_callback_is_ready_for_a_finding() {
    use hexe_core::canary::pairing::PairState;
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let backend = MemoryBackend::default();
    let mut rig = start(dir.path(), memory(&backend)).await;
    let (id, p) = paired_canary(&mut rig).await;
    assert_eq!(
        pairing_state(&mut rig, id.clone()).await,
        PairState::NoCallback
    );
    backend.simulate(&p, InteractionKind::Http);
    rig.handle().oast_poll_now();
    rig.interaction().await;
    assert_eq!(
        pairing_state(&mut rig, id.clone()).await,
        PairState::Ready {
            callbacks: 1,
            elsewhere: 1
        }
    );
    // Written off the UI thread: wait for it, bounded.
    let file = DataPaths::under(dir.path()).canary_file();
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let toml = std::fs::read_to_string(&file).unwrap_or_default();
        if toml.contains(p.id().as_str()) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "not paired in canary.toml: {toml}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    rig.stop().await;
}

/// The tester's own load of the payload's host (any HEXE listener) just
/// before the callback: self-triggered, no finding.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_callback_after_hexes_own_load_is_self_triggered() {
    use hexe_core::canary::pairing::PairState;
    use hexe_core::history::{NewEntry, ToolSource};
    use hexe_core::http::HttpMessage;
    use hexe_core::net::{Scheme, Target};
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let backend = MemoryBackend::default();
    let mut rig = start(dir.path(), memory(&backend)).await;
    let (id, p) = paired_canary(&mut rig).await;
    let host = format!("{}.oast.example", p.id().as_str());
    let mut e = NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Http, host.clone(), 80),
        HttpMessage::request(format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n").into_bytes()),
        None,
    );
    e.started = std::time::SystemTime::now() - Duration::from_secs(10);
    let h = rig.handle();
    h.history()
        .unwrap_or_else(|| panic!("no history"))
        .insert(vec![e])
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    backend.simulate(&p, InteractionKind::Dns);
    h.oast_poll_now();
    rig.interaction().await;
    assert_eq!(
        pairing_state(&mut rig, id).await,
        PairState::SelfTriggered { callbacks: 1 }
    );
    rig.stop().await;
}
