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
    PayloadSummary, PollerConfig, SecretKey,
};
use tokio::sync::mpsc;

use super::notice::{self, EngineNotice, OastAsk, OastHealth};
use super::{
    DataPaths, Engine, EngineHandle, EngineOptions, OastAnswer, OastBackendChoice, OastOptions,
    SHUTDOWN_BOUND,
};
use crate::testkit::engine::WAIT;

fn slow() -> PollerConfig {
    PollerConfig {
        interval: Duration::from_secs(3600),
        max_backoff: Duration::from_secs(3600),
    }
}

/// The project under `dir`, on the machine whose data directory it is.
fn options(dir: &Path, backend: Option<OastBackendChoice>) -> EngineOptions {
    let paths = DataPaths::under(dir);
    // As the app does before it starts the engine: the project has an id.
    if let Some(projects) = paths.project_dir.parent() {
        std::fs::create_dir_all(projects).unwrap_or_else(|e| panic!("{e}"));
    }
    hexe_core::project::Project::open(
        &paths.project_dir,
        hexe_core::project::OpenMode::OpenOrCreate,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    EngineOptions {
        paths: Some(paths),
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
        data_dir: Some(dir.to_owned()),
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

    /// Waits for Oracle's next question.
    async fn question(&mut self) -> OastAsk {
        match self
            .wait_for("a question", |n| {
                matches!(n, EngineNotice::OastConsent { .. })
            })
            .await
        {
            EngineNotice::OastConsent { ask, .. } => ask,
            other => panic!("{other:?}"),
        }
    }

    /// The number of the last question seen.
    fn last_question(&self) -> u64 {
        self.seen
            .iter()
            .rev()
            .find_map(|n| match n {
                EngineNotice::OastConsent { id, .. } => Some(*id),
                _ => None,
            })
            .unwrap_or_else(|| panic!("nothing asked: {:?}", self.seen))
    }

    /// Answers the last question seen.
    fn answer(&self, answer: OastAnswer) {
        self.handle().oast_consent(self.last_question(), answer);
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

    /// Asks for the payload list until `want` holds: a payload and its note
    /// are stored in the background.
    async fn payloads(&mut self, want: impl Fn(&[PayloadSummary]) -> bool) {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let req = self.handle().oast_payloads(0, 0);
            match self
                .wait_for(
                    "payloads",
                    |n| matches!(n, EngineNotice::OastPayloads { request, .. } if *request == req),
                )
                .await
            {
                EngineNotice::OastPayloads { result: Ok(l), .. } if want(&l) => return,
                EngineNotice::OastPayloads { result: Ok(l), .. } => {
                    assert!(tokio::time::Instant::now() < deadline, "{l:?}");
                }
                other => panic!("{other:?}"),
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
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
    made_here(dir.path(), &saved);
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
        no_server_time: false,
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
/// registration stuck on the network); `stuck` says that one does.
#[derive(Debug, Clone, Default)]
struct HangingBackend {
    inner: MemoryBackend,
    hang: Arc<std::sync::atomic::AtomicBool>,
    stuck: Arc<std::sync::atomic::AtomicBool>,
}

type ClientFuture<'a> =
    hexe_core::oast::BoxFuture<'a, Result<Box<dyn hexe_core::oast::OastClient>, OastError>>;

impl hexe_core::oast::OastBackend for HangingBackend {
    fn create_client(&self) -> ClientFuture<'_> {
        if self.hang.load(std::sync::atomic::Ordering::SeqCst) {
            self.stuck.store(true, std::sync::atomic::Ordering::SeqCst);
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
    let mut cut_off = Vec::new();
    // The stuck poller always takes the whole bound, so the first one is
    // short. A busy machine may need longer for the rest and gets a second
    // try; a flush that waits for the poller is cut off at any bound.
    for bound in [Duration::from_millis(600), Duration::from_secs(20)] {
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
        let deadline = tokio::time::Instant::now() + WAIT;
        while !backend.stuck.load(std::sync::atomic::Ordering::SeqCst) {
            assert!(tokio::time::Instant::now() < deadline, "no reset");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // The backend hangs forever: the slack is for a loaded machine only.
        let report = tokio::time::timeout(bound + WAIT, rig.engine.shutdown(bound))
            .await
            .unwrap_or_else(|_| panic!("the shutdown hangs with the poller"));
        if report.cut_off == ["oracle poller"] {
            assert!(report.recorder.is_some(), "history flushed");
            return;
        }
        cut_off = report.cut_off;
    }
    panic!("more than the poller was cut off: {cut_off:?}");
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
        |n| matches!(n, EngineNotice::OastConsent { ask: OastAsk::Server { server }, .. } if server == "memory"),
    )
    .await;
    assert_eq!(rig.handle().oast_status(), OastHealth::Starting);
    assert!(matches!(
        rig.handle().oast_generate_payload(None),
        Err(OastError::Unreachable(_))
    ));
    rig.answer(OastAnswer::No);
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
    rig.answer(OastAnswer::Yes);
    rig.health(OastHealth::Ok).await;
    let p = rig
        .handle()
        .oast_generate_payload(None)
        .unwrap_or_else(|e| panic!("{e}"));
    // A second answer is ignored.
    rig.answer(OastAnswer::No);
    tokio::time::sleep(Duration::from_millis(200)).await;
    // E2: the note is stored (its payload is by then).
    rig.payloads(|l| l.len() == 1).await;
    rig.handle()
        .oast_set_note(p.id().clone(), Some("Ritual #2".into()));
    rig.payloads(|l| l[0].record.note.as_deref() == Some("Ritual #2") && l[0].hits == 0)
        .await;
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
    rig.answer(OastAnswer::Yes);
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
        rig.answer(if accept {
            OastAnswer::Yes
        } else {
            OastAnswer::No
        });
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
    // Time to spare: a busy machine must not stop a call here.
    let budget = hexe_core::plugin::rhai_bridge::Budget {
        max_time: Duration::from_secs(20),
        ..Default::default()
    };
    hexe_core::plugin::rhai_bridge::load_rhai_with(meta, &src, budget, None).unwrap()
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
    assert_eq!(
        rig.question().await,
        OastAsk::Provider {
            plugin: "example.line-oast".into(),
            hosts: vec!["127.0.0.1".into()],
            new_hosts: Vec::new(),
        }
    );
    rig.answer(OastAnswer::Yes);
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
    // More hosts asked for than granted: `set_host` grants them later.
    let mut requested = caps.clone();
    requested.extend(["b", "c", "d"].map(|h| Capability::Net(format!("{h}.example"))));
    handle.plugin_registry().set_access(
        "example.line-oast",
        PluginAccess::manifest(requested, caps, None, vec!["line".into()]),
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
        made_here(dir.path(), &saved);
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
        matches!(&asked, EngineNotice::OastConsent { ask: OastAsk::Provider { plugin, .. }, .. } if plugin == "example.line-oast"),
        "{asked:?}"
    );
    rig.answer(OastAnswer::No);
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
        matches!(&again, EngineNotice::OastConsent { ask: OastAsk::Provider { plugin, .. }, .. } if plugin == "example.line-oast"),
        "{again:?}"
    );
    assert!(handle.oast_generate_payload(None).is_err(), "no client");
    rig.stop().await;
}

/// Answers yes to the provider's first notice and waits for its first hit.
async fn agreed_line_provider(rig: &mut Rig, url: &str) {
    let handle = rig.handle();
    load_line_provider(&handle, url);
    rig.wait_for("consent", |n| matches!(n, EngineNotice::OastConsent { .. }))
        .await;
    rig.answer(OastAnswer::Yes);
    rig.interaction().await;
    rig.health(OastHealth::Ok).await;
}

/// Grants or revokes `net:<host>` as Extensions does, then says so.
fn set_host(handle: &EngineHandle, host: &str, on: bool) {
    let cap = hexe_core::plugin::Capability::Net(host.into());
    let registry = handle.plugin_registry();
    if on {
        registry.grant("example.line-oast", &[cap]);
    } else {
        registry.revoke("example.line-oast", &cap);
    }
    handle.inner.plugins.changed();
}

/// QA-3017: a host granted after the consent stops the provider until a
/// notice naming that host is answered. A no keeps Oracle off, revoking the
/// host again resumes it, and a yes counts across a restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_granted_after_the_consent_is_asked_about_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let url = line_server().await;
    let mut rig = start(dir.path(), line_choice()).await;
    agreed_line_provider(&mut rig, &url).await;
    let handle = rig.handle();
    let want = |hosts: &[&str]| {
        let new: Vec<String> = hosts.iter().map(|h| (*h).to_owned()).collect();
        move |n: &EngineNotice| matches!(n, EngineNotice::OastConsent { ask: OastAsk::Provider { new_hosts, .. }, .. } if *new_hosts == new)
    };

    set_host(&handle, "b.example", true);
    rig.wait_for("the new host's notice", want(&["b.example"]))
        .await;
    assert!(handle.oast_generate_payload(None).is_err(), "stopped");
    rig.answer(OastAnswer::No);
    rig.health(OastHealth::Off).await;
    // Without the refused host the earlier yes holds: no question.
    set_host(&handle, "b.example", false);
    rig.health(OastHealth::Ok).await;

    // A host granted while the notice is open was not agreed to with it.
    set_host(&handle, "b.example", true);
    rig.wait_for("asked again", want(&["b.example"])).await;
    set_host(&handle, "c.example", true);
    rig.answer(OastAnswer::Yes);
    rig.wait_for("the other host", want(&["c.example"])).await;
    rig.answer(OastAnswer::Yes);
    rig.health(OastHealth::Ok).await;
    // Fewer hosts, or one agreed to before, is no question.
    set_host(&handle, "c.example", false);
    set_host(&handle, "c.example", true);
    rig.stop().await;

    // The next start compares too: the saved client is no consent.
    let mut rig = start(dir.path(), line_choice()).await;
    rig.health(OastHealth::Stopped {
        reason: "◇ example.line-oast is not loaded".into(),
        new_client: false,
    })
    .await;
    let handle = rig.handle();
    load_line_provider(&handle, &url);
    rig.health(OastHealth::Ok).await;
    assert!(
        !rig.seen
            .iter()
            .any(|n| matches!(n, EngineNotice::OastConsent { .. })),
        "agreed to before"
    );
    set_host(&handle, "d.example", true);
    rig.wait_for("d.example", want(&["d.example"])).await;
    rig.stop().await;
}

/// QA-3012: granting a revoked host again resumes polling by itself (the
/// rig's next regular poll is an hour away).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn granting_the_host_again_resumes_polling() {
    let dir = tempfile::tempdir().unwrap();
    let url = line_server().await;
    let mut rig = start(dir.path(), line_choice()).await;
    agreed_line_provider(&mut rig, &url).await;
    let handle = rig.handle();
    set_host(&handle, "127.0.0.1", false);
    handle.oast_poll_now();
    rig.wait_for("the refusal", |n| {
        matches!(n, EngineNotice::OastStatus(OastHealth::Unreachable { error, .. })
            if error.contains("not granted"))
    })
    .await;
    // The revoke's own change is handled before the grant's.
    let deadline = tokio::time::Instant::now() + WAIT;
    while !handle.inner.oast.seen_hosts.lock().unwrap().is_empty() {
        assert!(tokio::time::Instant::now() < deadline, "no change");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    set_host(&handle, "127.0.0.1", true);
    rig.health(OastHealth::Ok).await;
    rig.stop().await;
}

/// A yes to a question that a newer one replaced does nothing: it named
/// other hosts than the engine now waits for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_to_a_replaced_question_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let url = line_server().await;
    let mut rig = start(dir.path(), line_choice()).await;
    agreed_line_provider(&mut rig, &url).await;
    let handle = rig.handle();
    let asks = |hosts: &[&str]| {
        let want: Vec<String> = hosts.iter().map(|h| (*h).to_owned()).collect();
        move |ask: OastAsk| matches!(ask, OastAsk::Provider { new_hosts, .. } if new_hosts == want)
    };
    set_host(&handle, "b.example", true);
    assert!(asks(&["b.example"])(rig.question().await));
    let first = rig.last_question();
    set_host(&handle, "c.example", true);
    handle.oast_reset_client();
    assert!(asks(&["b.example", "c.example"])(rig.question().await));
    assert_ne!(rig.last_question(), first);

    handle.oast_consent(first, OastAnswer::Yes);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(handle.oast_generate_payload(None).is_err(), "not started");
    assert_eq!(handle.oast_status(), OastHealth::Starting);
    rig.answer(OastAnswer::Yes);
    rig.health(OastHealth::Ok).await;
    rig.stop().await;
}

// ---- QA-3105: what a project folder brings with it ------------------------------

/// Records `client` as made on the machine with data directory `dir`, for
/// the project under it.
fn made_here(dir: &Path, client: &ClientState) {
    use hexe_core::project::{consent::ConsentStore, OpenMode, Project};
    let project = Project::open(&DataPaths::under(dir).project_dir, OpenMode::OpenOrCreate)
        .unwrap_or_else(|e| panic!("{e}"));
    let key =
        hexe_core::actions::ProjectKey::for_dir(project.dir()).unwrap_or_else(|e| panic!("{e}"));
    let print = client.fingerprint().unwrap_or_default();
    ConsentStore::in_data_dir(dir)
        .grant(&key, &[("oracle-client".to_owned(), print)])
        .unwrap_or_else(|e| panic!("{e}"));
}

const SERVER: &str = "https://oast.example";

/// Starts the project under `project` on the machine `machine`, with
/// [`SERVER`] configured.
async fn start_on(machine: &Path, project: &Path, backend: &MemoryBackend) -> Rig {
    let mut opts = options(project, memory(backend));
    opts.data_dir = Some(machine.to_owned());
    if let Some(c) = opts.oracle.as_mut() {
        c.consent = Some(SERVER.into());
    }
    let (tx, rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    Rig {
        engine: Engine::start(opts, tx)
            .await
            .unwrap_or_else(|e| panic!("{e}")),
        rx,
        seen: Vec::new(),
    }
}

/// A project with an Oracle client, made and agreed to on `machine`.
async fn project_made_on(machine: &Path, project: &Path, backend: &MemoryBackend) {
    let mut rig = start_on(machine, project, backend).await;
    rig.question().await;
    rig.answer(OastAnswer::Yes);
    rig.health(OastHealth::Ok).await;
    rig.stop().await;
}

/// The yes older builds kept inside the project.
fn add_consent_row(project: &Path) {
    let db = DataPaths::under(project).oast_dir.join(DB_FILE);
    rusqlite::Connection::open(db)
        .and_then(|c| {
            c.execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO settings VALUES ('consent.server:{SERVER}', '{SERVER}');"
            ))
        })
        .unwrap_or_else(|e| panic!("{e}"));
}

fn client_file(project: &Path) -> std::path::PathBuf {
    DataPaths::under(project).oast_dir.join(CLIENT_FILE)
}

/// Nothing in a received project answers for the user: not the consent
/// row, not the client, not both. Its client is neither used nor deleted;
/// a new identity sets it aside, and the server is asked about as ever.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_received_project_answers_nothing_for_the_user() {
    for (row, client) in [(true, false), (false, true), (true, true)] {
        let case = format!("row {row}, client {client}");
        let backend = MemoryBackend::default();
        let (theirs, mine) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let project = theirs.path();
        project_made_on(theirs.path(), project, &backend).await;
        if row {
            add_consent_row(project);
        }
        let file = client_file(project);
        let sent = std::fs::read(&file).unwrap();
        if !client {
            std::fs::remove_file(&file).unwrap();
        }

        let mut rig = start_on(mine.path(), project, &backend).await;
        if client {
            assert_eq!(rig.question().await, OastAsk::Identity, "{case}");
            assert!(rig.handle().oast_generate_payload(None).is_err(), "{case}");
            assert_eq!(rig.handle().oast_status(), OastHealth::Starting, "{case}");
            // A no changes nothing, and the next start asks again.
            rig.answer(OastAnswer::No);
            rig.health(OastHealth::Off).await;
            rig.stop().await;
            assert_eq!(std::fs::read(&file).unwrap(), sent, "{case}: kept");
            rig = start_on(mine.path(), project, &backend).await;
            assert_eq!(rig.question().await, OastAsk::Identity, "{case}");
            rig.answer(OastAnswer::Yes);
        }
        let asked = rig.question().await;
        assert!(
            matches!(&asked, OastAsk::Server { server } if server == SERVER),
            "{case}: {asked:?}"
        );
        assert!(!file.exists(), "{case}: nothing registered yet");
        rig.answer(OastAnswer::Yes);
        rig.health(OastHealth::Ok).await;
        assert!(rig.handle().oast_generate_payload(None).is_ok(), "{case}");
        rig.stop().await;
        assert_ne!(std::fs::read(&file).unwrap(), sent, "{case}: a new client");
        let backups: Vec<Vec<u8>> = std::fs::read_dir(DataPaths::under(project).oast_dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".bak"))
            .filter_map(|e| std::fs::read(e.path()).ok())
            .collect();
        let want = if client { vec![sent] } else { Vec::new() };
        assert_eq!(backups, want, "{case}: the old client is a backup");

        // Now it is this machine's own: no question.
        let mut rig = start_on(mine.path(), project, &backend).await;
        rig.health(OastHealth::Ok).await;
        rig.stop().await;
    }
}

/// `New identity` loses nothing for good: with HEXE closed, the backup put
/// back as `client.json` is offered again, and `Old identity…` then fetches
/// the hits on payloads placed before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_backup_of_a_new_identity_brings_the_old_one_back() {
    let backend = MemoryBackend::default();
    let (machine, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let project = root.path();
    let other = tempfile::tempdir().unwrap();
    project_made_on(other.path(), project, &backend).await;
    let mut rig = start_on(other.path(), project, &backend).await;
    rig.health(OastHealth::Ok).await;
    let placed = rig.handle().oast_generate_payload(None).unwrap();
    rig.stop().await;
    let old = std::fs::read(client_file(project)).unwrap();

    let mut rig = start_on(machine.path(), project, &backend).await;
    assert_eq!(rig.question().await, OastAsk::Identity);
    rig.answer(OastAnswer::Yes);
    let said = rig
        .wait_for(
            "where the backup is",
            |n| matches!(n, EngineNotice::Message(m) if m.starts_with("Old identity kept")),
        )
        .await;
    let EngineNotice::Message(said) = said else {
        unreachable!()
    };
    let backup = DataPaths::under(project)
        .oast_dir
        .join(said.rsplit('/').next().unwrap());
    assert_eq!(std::fs::read(&backup).unwrap(), old, "{said}");
    rig.question().await;
    rig.answer(OastAnswer::Yes);
    rig.health(OastHealth::Ok).await;
    rig.stop().await;

    std::fs::rename(&backup, client_file(project)).unwrap();
    backend.simulate(&placed, InteractionKind::Http);
    let mut rig = start_on(machine.path(), project, &backend).await;
    assert_eq!(rig.question().await, OastAsk::Identity);
    rig.answer(OastAnswer::KeepIdentity);
    assert_eq!(rig.interaction().await.payload_id, *placed.id());
    rig.stop().await;
}

/// ORACLE-1: a linked `oast/` keeps Oracle off with the reason, and what it
/// points at (here another project's store) is not touched.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_linked_oracle_folder_keeps_oracle_off() {
    let backend = MemoryBackend::default();
    let (machine, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (own, received) = (root.path().join("own"), root.path().join("received"));
    project_made_on(machine.path(), &own, &backend).await;
    let client = std::fs::read(client_file(&own)).unwrap();
    let link = DataPaths::under(&received).oast_dir;
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(DataPaths::under(&own).oast_dir, &link).unwrap();

    let mut rig = start_on(machine.path(), &received, &backend).await;
    rig.health(OastHealth::Stopped {
        reason: "oast/ is a link".into(),
        new_client: false,
    })
    .await;
    assert!(rig.handle().oast_generate_payload(None).is_err());
    // Asking for a new client does not go through the link either.
    rig.handle().oast_reset_client();
    rig.wait_for(
        "refusal",
        |n| matches!(n, EngineNotice::Error(e) if e.starts_with("Oracle cannot start")),
    )
    .await;
    rig.stop().await;
    assert_eq!(std::fs::read(client_file(&own)).unwrap(), client);
}

/// ORACLE-3: the project folder is swapped while a question is open. The
/// answer was about the project that was opened, so nothing is recorded for
/// the one that is at the path now.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_is_not_recorded_for_a_swapped_folder() {
    use hexe_core::project::{consent::ConsentStore, OpenMode, Project, ProjectDir};
    let backend = MemoryBackend::default();
    let (machine, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let at = root.path().join("acme");
    let dir = DataPaths::under(&at).project_dir;
    std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
    let received = root.path().join("received");
    for made in [&dir, &received] {
        drop(Project::open(made, OpenMode::OpenOrCreate).unwrap());
    }
    let mut rig = start_on(machine.path(), &at, &backend).await;
    assert!(matches!(rig.question().await, OastAsk::Server { .. }));

    std::fs::rename(&dir, root.path().join("old")).unwrap();
    std::fs::rename(&received, &dir).unwrap();
    let key = hexe_core::actions::ProjectKey::for_dir(&ProjectDir::new(&dir)).unwrap();
    rig.answer(OastAnswer::Yes);
    rig.health(OastHealth::Ok).await;
    rig.stop().await;
    assert!(ConsentStore::in_data_dir(machine.path())
        .load(&key)
        .is_empty());
}

/// After a no the same question can be asked again without a restart; once
/// Oracle runs, asking again does nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_answered_no_can_be_asked_again() {
    let backend = MemoryBackend::default();
    let (theirs, mine) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    project_made_on(theirs.path(), theirs.path(), &backend).await;
    let sent = std::fs::read(client_file(theirs.path())).unwrap();
    let mut rig = start_on(mine.path(), theirs.path(), &backend).await;
    for _ in 0..2 {
        assert_eq!(rig.question().await, OastAsk::Identity);
        rig.answer(OastAnswer::No);
        rig.health(OastHealth::Off).await;
        assert_eq!(std::fs::read(client_file(theirs.path())).unwrap(), sent);
        rig.handle().oast_ask_again();
    }
    assert_eq!(rig.question().await, OastAsk::Identity);
    rig.answer(OastAnswer::KeepIdentity);
    rig.question().await;
    rig.answer(OastAnswer::Yes);
    rig.health(OastHealth::Ok).await;
    rig.handle().oast_ask_again();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(rig.handle().oast_status(), OastHealth::Ok);
    rig.stop().await;
}

/// The request that carried a payload is recorded when Oracle was refused
/// first and turned on later: the store it opened then is another one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn links_are_recorded_after_a_no_and_a_yes() {
    use hexe_core::history::{NewEntry, ToolSource};
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let backend = MemoryBackend::default();
    let mut rig = start_asking(dir.path(), &backend).await;
    rig.question().await;
    rig.answer(OastAnswer::No);
    rig.health(OastHealth::Off).await;
    rig.handle().oast_ask_again();
    rig.question().await;
    rig.answer(OastAnswer::Yes);
    rig.health(OastHealth::Ok).await;
    let h = rig.handle();
    let p = h
        .oast_generate_payload(None)
        .unwrap_or_else(|e| panic!("{e}"));
    let raw = format!("GET /?u={p} HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    let row = NewEntry::new(
        ToolSource::Recast,
        hexe_core::net::Target::new(hexe_core::net::Scheme::Http, "shop.test", 80),
        hexe_core::http::HttpMessage::request(raw.into_bytes()),
        None,
    );
    let history = h
        .inner
        .history
        .as_ref()
        .unwrap_or_else(|| panic!("history"));
    history
        .insert(vec![row])
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.inner.planted.flush().await;
    let store = h.inner.oast.store().unwrap_or_else(|| panic!("store"));
    let links = store.plantings().await.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(links.get(p.id()).map(Vec::len), Some(1), "{links:?}");
    rig.stop().await;
}

/// With Oracle off the hits of earlier sessions are read from the project,
/// and nothing is asked of the server. A project without them gets no store.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stored_hits_are_read_while_oracle_is_off() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let backend = MemoryBackend::default();
    let custom = OastBackendChoice::Custom(Arc::new(backend.clone()));
    let mut rig = start(dir.path(), Some(custom)).await;
    rig.health(OastHealth::Ok).await;
    let p = rig
        .handle()
        .oast_generate_payload(None)
        .unwrap_or_else(|e| panic!("{e}"));
    backend.simulate(&p, InteractionKind::Http);
    rig.handle().oast_poll_now();
    rig.interaction().await;
    rig.stop().await;
    let client = std::fs::read(client_file(dir.path())).unwrap_or_else(|e| panic!("{e}"));
    // Waits on the server: Oracle off must not fetch it.
    backend.simulate(&p, InteractionKind::Dns);
    assert_eq!(backend.pending_len(), 1);

    let rig = start(dir.path(), None).await;
    let h = rig.handle();
    let deadline = tokio::time::Instant::now() + WAIT;
    while h.inner.oast.store().is_none() {
        assert!(tokio::time::Instant::now() < deadline, "no store");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    h.oast_poll_now();
    let snap = super::signals::snapshot(&h.inner, None)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(snap.hits.len(), 1, "{:?}", snap.hits);
    assert_eq!(snap.hits[0].returns.len(), 1);
    assert_eq!(h.oast_status(), OastHealth::Off);
    assert!(h.inner.oast.poller.lock().await.is_none());
    assert!(matches!(
        h.oast_generate_payload(None),
        Err(OastError::Disabled)
    ));
    rig.stop().await;
    assert_eq!(backend.pending_len(), 1, "nothing was fetched");
    let now = std::fs::read(client_file(dir.path())).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(now, client);
}

/// The snapshot reads from the history that a canary's request was refused.
#[tokio::test]
async fn a_canarys_refused_request_is_a_doubt_in_the_snapshot() {
    use hexe_core::history::{NewEntry, ToolSource};
    use hexe_core::http::HttpMessage;
    use hexe_core::net::{Scheme, Target};
    use hexe_core::signals::Cause;
    for refused in [false, true] {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let rig = start(dir.path(), None).await;
        let h = rig.handle();
        let c = h.canary_create("probe").unwrap_or_else(|e| panic!("{e}"));
        let history = h.inner.history.clone();
        let history = history.unwrap_or_else(|| panic!("history"));
        let row = |path: &str, page: Option<String>| {
            let raw = format!("GET {path} HTTP/1.1\r\nHost: shop.test\r\n\r\n");
            let request = HttpMessage::request(raw.into_bytes());
            let to = Target::new(Scheme::Http, "shop.test", 80);
            let page = page.map(|p| HttpMessage::response(p.into_bytes()));
            NewEntry::new(ToolSource::Recast, to, request, page)
        };
        let mut sent = row(&format!("/store?q={}", c.id), None);
        sent.wire.refused = refused;
        let page = format!("HTTP/1.1 200 OK\r\n\r\n{}", c.id);
        for entry in [sent, row("/profile", Some(page))] {
            let stored = history.insert(vec![entry]).await;
            stored.unwrap_or_else(|e| panic!("{e}"));
        }
        let snap = super::signals::snapshot(&h.inner, None).await;
        let snap = snap.unwrap_or_else(|e| panic!("{e}"));
        let want = if refused {
            Cause::Unsure
        } else {
            Cause::Request(0)
        };
        assert_eq!(snap.hits[0].cause_of(0), want, "refused: {refused}");
        assert_eq!(snap.hits[0].plants[0].refused, refused);
        rig.stop().await;
    }
}

/// SIGNALSR2-2: a hit that comes in while a request with its payload runs is
/// not put down to the request before, and the clients tell of such requests.
#[tokio::test]
async fn a_hit_during_a_request_does_not_blame_the_one_before() {
    use hexe_core::history::{NewEntry, ToolSource};
    use hexe_core::net::{Scheme, SendObserver as _, SendWatch, Target};
    use hexe_core::signals::Cause;
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let backend = MemoryBackend::default();
    let custom = OastBackendChoice::Custom(Arc::new(backend.clone()));
    let mut rig = start(dir.path(), Some(custom)).await;
    rig.health(OastHealth::Ok).await;
    let h = rig.handle();
    assert_ne!(super::client_config(&h.inner).watch, SendWatch::default());
    let p = h
        .oast_generate_payload(None)
        .unwrap_or_else(|e| panic!("{e}"));
    let row = |path: &str| {
        let raw = format!("GET {path}?u={p} HTTP/1.1\r\nHost: shop.test\r\n\r\n");
        let to = Target::new(Scheme::Http, "shop.test", 80);
        let request = hexe_core::http::HttpMessage::request(raw.into_bytes());
        NewEntry::new(ToolSource::Recast, to, request, None)
    };
    let history = h.inner.history.clone();
    let history = history.unwrap_or_else(|| panic!("history"));
    let mut before = row("/before");
    before.started -= Duration::from_secs(60);
    let stored = history.insert(vec![before]).await;
    stored.unwrap_or_else(|e| panic!("{e}"));
    h.inner.planted.flush().await;

    let running = row("/running");
    let way = h.inner.planted.sending(running.request.as_bytes());
    assert!(way.is_some(), "it carries the payload");
    backend.simulate(&p, InteractionKind::Http);
    h.oast_poll_now();
    rig.interaction().await;
    let look = || async {
        let snap = super::signals::snapshot(&h.inner, None).await;
        let snap = snap.unwrap_or_else(|e| panic!("{e}"));
        let card = &snap.hits[0];
        let named = card.plant_of(0).map(|i| card.plants[i].path.clone());
        (card.cause_of(0), named)
    };
    assert_eq!(look().await, (Cause::Unsure, None));
    // Over: its row may name it now, never the one before.
    drop(way);
    assert_eq!(look().await.0, Cause::Unsure);
    let stored = history.insert(vec![running]).await;
    stored.unwrap_or_else(|e| panic!("{e}"));
    h.inner.planted.flush().await;
    let (cause, named) = look().await;
    assert!(
        cause == Cause::Unsure || named.is_some_and(|p| p.starts_with("/running")),
        "{cause:?}"
    );
    rig.stop().await;
}

/// The user's own project moved to another folder: asked once, and the old
/// identity can stay. Another client put in its place asks again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_moved_project_can_keep_its_identity() {
    let backend = MemoryBackend::default();
    let (machine, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (from, to) = (root.path().join("a"), root.path().join("b"));
    project_made_on(machine.path(), &from, &backend).await;
    let own = std::fs::read(client_file(&from)).unwrap();
    // Where it is, nothing is asked.
    let mut rig = start_on(machine.path(), &from, &backend).await;
    rig.health(OastHealth::Ok).await;
    rig.stop().await;

    std::fs::rename(&from, &to).unwrap();
    let mut rig = start_on(machine.path(), &to, &backend).await;
    assert_eq!(rig.question().await, OastAsk::Identity);
    rig.answer(OastAnswer::KeepIdentity);
    assert!(matches!(rig.question().await, OastAsk::Server { .. }));
    rig.answer(OastAnswer::Yes);
    rig.health(OastHealth::Ok).await;
    rig.stop().await;
    assert_eq!(std::fs::read(client_file(&to)).unwrap(), own, "kept");
    let mut rig = start_on(machine.path(), &to, &backend).await;
    rig.health(OastHealth::Ok).await;
    rig.stop().await;

    let other = tempfile::tempdir().unwrap();
    project_made_on(other.path(), other.path(), &backend).await;
    std::fs::copy(client_file(other.path()), client_file(&to)).unwrap();
    let mut rig = start_on(machine.path(), &to, &backend).await;
    assert_eq!(rig.question().await, OastAsk::Identity, "swapped");
    rig.stop().await;
}

/// `net:127.0.0.1` covers every port of this machine, so HEXE's own
/// listeners are refused one by one: the Apprentice's MCP server too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_apprentices_server_is_an_own_listener_for_providers() {
    let dir = tempfile::tempdir().unwrap();
    let rig = start(dir.path(), None).await;
    let handle = rig.handle();
    let mcp = handle
        .apprentice()
        .start(Some(SocketAddr::from(([127, 0, 0, 1], 0))))
        .unwrap();
    let own = super::own_listeners_of(&handle.inner)();
    assert!(own.contains(&mcp), "{mcp} not in {own:?}");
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
    rig.answer(OastAnswer::Yes);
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
