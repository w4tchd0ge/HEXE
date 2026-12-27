//! Poller tests against [`MemoryBackend`] with real (short) timers.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use super::*;
use crate::oast::interactsh::{InteractshBackend, InteractshConfig};
use crate::oast::store::{OastQuery, CLIENT_FILE};
use crate::oast::{ClientState, InteractionKind, MemoryBackend, SecretKey};

const WAIT: Duration = Duration::from_secs(10);

fn fast() -> PollerConfig {
    PollerConfig {
        interval: Duration::from_millis(40),
        max_backoff: Duration::from_millis(320),
    }
}

fn slow() -> PollerConfig {
    PollerConfig {
        interval: Duration::from_secs(3600),
        max_backoff: Duration::from_secs(3600),
    }
}

struct Rig {
    poller: OastPoller,
    rx: mpsc::UnboundedReceiver<EngineEvent>,
    seen: Vec<EngineEvent>,
}

async fn start(backend: &MemoryBackend, store: OastStore, config: PollerConfig) -> Rig {
    let (tx, rx) = mpsc::unbounded_channel();
    let poller = OastPoller::start(Arc::new(backend.clone()), store, config, tx)
        .await
        .unwrap();
    Rig {
        poller,
        rx,
        seen: Vec::new(),
    }
}

impl Rig {
    fn handle(&self) -> PollerHandle {
        self.poller.handle()
    }

    async fn next(&mut self, what: &str, want: impl Fn(&EngineEvent) -> bool) -> EngineEvent {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            match tokio::time::timeout_at(deadline, self.rx.recv()).await {
                Ok(Some(e)) => {
                    self.seen.push(e.clone());
                    if want(&e) {
                        return e;
                    }
                }
                Ok(None) => panic!("event channel closed waiting for {what}"),
                Err(_) => panic!("timed out waiting for {what}; saw {:#?}", self.seen),
            }
        }
    }

    async fn interaction(&mut self) -> InteractionSummary {
        match self
            .next("interaction", |e| {
                matches!(e, EngineEvent::OastInteraction(_))
            })
            .await
        {
            EngineEvent::OastInteraction(s) => *s,
            _ => unreachable!(),
        }
    }

    async fn status(&mut self) -> BackendStatus {
        match self
            .next("status", |e| matches!(e, EngineEvent::OastStatus(_)))
            .await
        {
            EngineEvent::OastStatus(s) => s,
            _ => unreachable!(),
        }
    }

    async fn client_ready(&self) {
        wait_until("client registered", || self.handle().has_client()).await;
    }

    /// Everything received so far without waiting.
    fn drain(&mut self) -> Vec<EngineEvent> {
        let mut out = Vec::new();
        while let Ok(e) = self.rx.try_recv() {
            self.seen.push(e.clone());
            out.push(e);
        }
        out
    }

    async fn stop(self) {
        assert!(self.poller.shutdown(WAIT).await);
    }
}

async fn wait_until(what: &str, cond: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn opts() -> PayloadOptions {
    PayloadOptions::default()
}

async fn disk_store(dir: &Path) -> OastStore {
    OastStore::open(dir.join("oast")).await.unwrap()
}

use super::super::store::InteractionSummary;

#[test]
fn backoff_doubles_to_the_cap_and_never_undercuts_the_interval() {
    let c = PollerConfig::default();
    let secs: Vec<u64> = (0..8).map(|n| c.delay(n).as_secs()).collect();
    assert_eq!(secs, [5, 10, 20, 40, 60, 60, 60, 60]);
    assert_eq!(c.delay(u32::MAX), Duration::from_secs(60));
    let long = PollerConfig {
        interval: Duration::from_secs(120),
        ..PollerConfig::default()
    };
    assert_eq!(long.delay(3), Duration::from_secs(120));
    assert_eq!(PollerConfig::from_secs(0).interval, MIN_POLL_INTERVAL);
    assert_eq!(PollerConfig::from_secs(7).interval, Duration::from_secs(7));
    let zero = PollerConfig {
        interval: Duration::ZERO,
        max_backoff: Duration::ZERO,
    };
    assert_eq!(zero.delay(0), FLOOR);
}

#[tokio::test]
async fn first_poll_is_immediate_then_on_the_interval() {
    let backend = MemoryBackend::default();
    let store = OastStore::open_in_memory().await.unwrap();
    let mut rig = start(&backend, store, fast()).await;
    // The first tick creates the client and reports Ok at once.
    assert_eq!(rig.status().await, BackendStatus::Ok);
    rig.client_ready().await;
    let p = rig.handle().generate_payload(None, opts(), None).unwrap();
    backend.simulate(&p, InteractionKind::Dns);
    let got = rig.interaction().await;
    assert_eq!(got.payload_id, *p.id());
    // It goes on polling, and never faster than the interval over the time
    // that really passed (a loaded machine stretches both).
    let interval = fast().interval;
    let started = std::time::Instant::now();
    let before = rig.handle().stats().polls;
    let mut ticks = 0;
    while ticks < 5 {
        assert!(started.elapsed() < WAIT, "{ticks} more polls in {WAIT:?}");
        tokio::time::sleep(interval).await;
        ticks = rig.handle().stats().polls.saturating_sub(before);
    }
    // One may have been due at the start, one at the end.
    let most = started.elapsed().as_millis() / interval.as_millis() + 2;
    assert!(u128::from(ticks) <= most, "{ticks} polls, at most {most}");
    // Status is reported on change only.
    assert!(!rig
        .drain()
        .iter()
        .any(|e| matches!(e, EngineEvent::OastStatus(_))));
    rig.stop().await;
}

#[tokio::test]
async fn poll_now_skips_the_wait() {
    let backend = MemoryBackend::default();
    let store = OastStore::open_in_memory().await.unwrap();
    let mut rig = start(&backend, store, slow()).await;
    rig.status().await;
    let h = rig.handle();
    let p = h.generate_payload(Some("now"), opts(), None).unwrap();
    backend.simulate(&p, InteractionKind::Http);
    for _ in 0..5 {
        h.poll_now(); // a burst coalesces
    }
    let got = rig.interaction().await;
    assert_eq!(got.custom_data.as_deref(), Some("now"));
    assert_eq!(got.kind, InteractionKind::Http);
    assert_eq!(got.detail, "GET / HTTP/1.1");
    assert!(got.received_at >= got.server_at - Duration::from_secs(1));
    assert_eq!(h.status(), Some(BackendStatus::Ok));
    assert_eq!(
        h.server().unwrap().address,
        crate::oast::memory::MEMORY_SERVER_DOMAIN
    );
    rig.stop().await;
}

#[tokio::test]
async fn dedups_across_polls_and_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let backend = MemoryBackend::default();
    let mut rig = start(&backend, disk_store(dir.path()).await, slow()).await;
    rig.status().await;
    let h = rig.handle();
    let p = h.generate_payload(None, opts(), None).unwrap();
    let id = backend.simulate(&p, InteractionKind::Dns);
    h.poll_now();
    let first = rig.interaction().await;
    assert_eq!(first.id, id);
    // The server hands the same interaction out again (a retried poll).
    let stored = h.store().query(OastQuery::all()).await.unwrap();
    backend.record(stored[0].interaction.clone());
    h.poll_now();
    wait_until("re-delivery polled", || backend.pending_len() == 0).await;
    let second = backend.simulate(&p, InteractionKind::Smtp);
    h.poll_now();
    assert_eq!(
        rig.interaction().await.id,
        second,
        "the duplicate was not reported"
    );
    rig.stop().await;

    // Restart on the same project: the old one comes again, still once.
    let mut rig = start(&backend, disk_store(dir.path()).await, slow()).await;
    backend.record(stored[0].interaction.clone());
    let third = backend.simulate(&p, InteractionKind::Http);
    assert_eq!(rig.interaction().await.id, third);
    let h = rig.handle();
    assert_eq!(h.store().count(OastQuery::all()).await.unwrap(), 3);
    assert_eq!(h.stats().stored, 1);
    rig.stop().await;
}

#[tokio::test]
async fn backs_off_during_an_outage_and_resets_on_success() {
    let backend = MemoryBackend::default();
    let store = OastStore::open_in_memory().await.unwrap();
    let mut rig = start(&backend, store, fast()).await;
    assert_eq!(rig.status().await, BackendStatus::Ok);
    let h = rig.handle();
    let p = h.generate_payload(None, opts(), None).unwrap();
    backend.set_outage(Some("connection refused".into()));
    match rig.status().await {
        BackendStatus::Unreachable { error, .. } => assert_eq!(error, "connection refused"),
        other => panic!("{other:?}"),
    }
    // 40 → 80 → 160 → 320 (cap) ms.
    wait_until("backoff at the cap", || h.stats().consecutive_failures >= 4).await;
    assert_eq!(h.stats().next_delay, Duration::from_millis(320));
    // Hits during the outage wait on the server.
    backend.simulate(&p, InteractionKind::Dns);
    assert!(
        !rig.drain().iter().any(|e| matches!(
            e,
            EngineEvent::OastStatus(_) | EngineEvent::OastInteraction(_)
        )),
        "one status per change, nothing while down"
    );
    backend.set_outage(None);
    h.poll_now();
    rig.interaction().await;
    assert_eq!(rig.status().await, BackendStatus::Ok);
    let stats = h.stats();
    assert_eq!(stats.consecutive_failures, 0);
    assert_eq!(stats.next_delay, Duration::from_millis(40));
    assert!(stats.failures >= 4);
    rig.stop().await;
}

/// QA K4: an outage whose reason changes is reported again (same start),
/// so the UI never shows a stale reason; an unchanged one is not.
#[tokio::test]
async fn a_changed_outage_reason_is_reported_with_the_same_start() {
    let backend = MemoryBackend::default();
    let store = OastStore::open_in_memory().await.unwrap();
    let mut rig = start(&backend, store, fast()).await;
    assert_eq!(rig.status().await, BackendStatus::Ok);
    let h = rig.handle();
    backend.set_outage(Some("connection refused".into()));
    let since = match rig.status().await {
        BackendStatus::Unreachable { since, error } => {
            assert_eq!(error, "connection refused");
            since
        }
        other => panic!("{other:?}"),
    };
    wait_until("a few failed polls", || h.stats().consecutive_failures >= 2).await;
    backend.set_outage(Some("401 unauthorized".into()));
    match rig.status().await {
        BackendStatus::Unreachable { since: s, error } => {
            assert_eq!(error, "401 unauthorized");
            assert_eq!(s, since, "an outage keeps its start");
        }
        other => panic!("{other:?}"),
    }
    let polls = h.stats().polls;
    wait_until("more failed polls", || h.stats().polls >= polls + 2).await;
    assert!(
        !rig.drain()
            .iter()
            .any(|e| matches!(e, EngineEvent::OastStatus(_))),
        "an unchanged outage is not repeated"
    );
    rig.stop().await;
}

/// QA-3008: shutdown waits for the payload records still being written, so
/// a payload made just before quitting keeps its note on disk.
#[tokio::test]
async fn shutdown_waits_for_payload_records_under_way() {
    let dir = tempfile::tempdir().unwrap();
    let backend = MemoryBackend::default();
    let mut rig = start(&backend, disk_store(dir.path()).await, slow()).await;
    rig.status().await;
    let h = rig.handle();
    // A batch big enough that its write is still under way when shutdown
    // is asked for, then one noted payload, with no await in between.
    let batch: Vec<PayloadRecord> = (0..2000)
        .map(|_| PayloadRecord {
            payload: h.mint_payload(None, opts()).unwrap(),
            created: SystemTime::now(),
            note: None,
        })
        .collect();
    let last = batch.last().unwrap().payload.clone();
    h.record_payloads(batch);
    let p = h
        .generate_payload(None, opts(), Some("just before quit".into()))
        .unwrap();
    rig.stop().await;
    // Read at once, through a fresh open: no wait for a detached write.
    let store = disk_store(dir.path()).await;
    let rec = store.payload(p.id().clone()).await.unwrap();
    assert_eq!(
        rec.and_then(|r| r.note).as_deref(),
        Some("just before quit"),
        "the noted payload is on disk once shutdown returns"
    );
    assert!(
        store.payload(last.id().clone()).await.unwrap().is_some(),
        "the batch is on disk once shutdown returns"
    );
}

#[tokio::test]
async fn restore_sees_hits_that_arrived_while_offline() {
    let dir = tempfile::tempdir().unwrap();
    let backend = MemoryBackend::default();
    let mut rig = start(&backend, disk_store(dir.path()).await, slow()).await;
    rig.status().await;
    let h = rig.handle();
    let key = h.shared.client().unwrap().secret_key().clone();
    let p = h
        .generate_payload(Some("off"), opts(), Some("Recast #1".into()))
        .unwrap();
    rig.stop().await;
    assert!(!backend.is_deregistered(&key), "exit never deregisters");

    // hexe is closed; the target calls back.
    backend.simulate(&p, InteractionKind::Dns);
    backend.simulate(&p, InteractionKind::Http);

    let mut rig = start(&backend, disk_store(dir.path()).await, slow()).await;
    let a = rig.interaction().await;
    let b = rig.interaction().await;
    assert_eq!(
        (a.kind, b.kind),
        (InteractionKind::Dns, InteractionKind::Http)
    );
    assert_eq!(a.custom_data.as_deref(), Some("off"));
    let h = rig.handle();
    assert_eq!(h.shared.client().unwrap().secret_key(), &key, "same client");
    // The payload was recorded with its note.
    let rec = h.store().payload(p.id().clone()).await.unwrap().unwrap();
    assert_eq!(rec.note.as_deref(), Some("Recast #1"));
    assert_eq!(rec.payload, p);
    let by_payload = h
        .store()
        .query(OastQuery::all().by_payload(p.id().clone()))
        .await
        .unwrap();
    assert_eq!(by_payload.len(), 2);
    rig.stop().await;
}

#[tokio::test]
async fn reset_drains_deregisters_and_saves_a_new_client() {
    let dir = tempfile::tempdir().unwrap();
    let backend = MemoryBackend::default();
    let store = disk_store(dir.path()).await;
    let mut rig = start(&backend, store.clone(), slow()).await;
    rig.status().await;
    let h = rig.handle();
    let old_key = h.shared.client().unwrap().secret_key().clone();
    let p = h.generate_payload(None, opts(), None).unwrap();
    backend.simulate(&p, InteractionKind::Dns);
    let server = h.reset_client().await.unwrap();
    assert_eq!(
        server.unwrap().address,
        crate::oast::memory::MEMORY_SERVER_DOMAIN
    );
    // The old client's last hit was drained and stored before it went.
    assert_eq!(rig.interaction().await.payload_id, *p.id());
    assert!(backend.is_deregistered(&old_key));
    let new_key = h.shared.client().unwrap().secret_key().clone();
    assert_ne!(new_key, old_key);
    assert_eq!(store.load_client().await.unwrap().unwrap().key, new_key);
    let p2 = h.generate_payload(None, opts(), None).unwrap();
    assert_ne!(p2.id().correlation(), p.id().correlation());
    // Deregistered cleanly: no backup of the dead client.
    let backups = std::fs::read_dir(dir.path().join("oast"))
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .is_ok_and(|e| e.file_name().to_string_lossy().ends_with(".bak"))
        })
        .count();
    assert_eq!(backups, 0);

    // While the server is unreachable a reset fails and changes nothing.
    let failing = TestBackend::failing();
    let (tx, _rx) = mpsc::unbounded_channel();
    let other = OastPoller::start(
        Arc::new(failing),
        OastStore::open_in_memory().await.unwrap(),
        slow(),
        tx,
    )
    .await
    .unwrap();
    assert!(other.handle().reset_client().await.is_err());
    assert!(!other.handle().has_client());
    assert!(other.shutdown(WAIT).await);
    rig.stop().await;
}

#[tokio::test]
async fn reset_sets_the_old_state_aside_when_deregistering_fails() {
    let dir = tempfile::tempdir().unwrap();
    let backend = MemoryBackend::default();
    let mut rig = start(&backend, disk_store(dir.path()).await, slow()).await;
    rig.status().await;
    let h = rig.handle();
    let old = h.shared.client().unwrap().state();
    // Outage while deregistering: the backend creates fine (in-process) but
    // the old client cannot deregister.
    backend.set_outage(Some("down".into()));
    h.reset_client().await.unwrap();
    backend.set_outage(None);
    let backup = std::fs::read_dir(dir.path().join("oast"))
        .unwrap()
        .filter_map(Result::ok)
        .find(|e| e.file_name().to_string_lossy().ends_with(".bak"))
        .expect("backup")
        .path();
    let kept = std::fs::read_to_string(backup).unwrap();
    assert!(kept.contains(&old.key.to_base64()));
    rig.stop().await;
}

#[tokio::test]
async fn state_mismatch_keeps_the_file_and_start_fresh_backs_it_up() {
    let dir = tempfile::tempdir().unwrap();
    let store = disk_store(dir.path()).await;
    // A state made by the memory backend (no interactsh material).
    let saved = ClientState::new(SecretKey::from_bytes(&[3; 32]).unwrap());
    store.save_client(&saved).await.unwrap();
    let interactsh = InteractshBackend::new(InteractshConfig {
        server_url: Some("http://127.0.0.1:9".into()),
        ..InteractshConfig::default()
    })
    .unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    let err = OastPoller::start(Arc::new(interactsh), store.clone(), slow(), tx.clone())
        .await
        .unwrap_err();
    assert!(
        matches!(err, PollerStartError::Restore(OastError::StateMismatch(_))),
        "{err:?}"
    );
    let client_file = dir.path().join("oast").join(CLIENT_FILE);
    assert!(client_file.exists(), "nothing is discarded silently");
    assert_eq!(store.load_client().await.unwrap(), Some(saved.clone()));

    // "Start a new Oracle client": the old state is set aside.
    let backend = MemoryBackend::default();
    let poller = OastPoller::start_fresh(Arc::new(backend), store.clone(), slow(), tx)
        .await
        .unwrap();
    let h = poller.handle();
    wait_until("new client", || h.has_client()).await;
    let backups: Vec<_> = std::fs::read_dir(dir.path().join("oast"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().ends_with(".bak"))
        .collect();
    assert_eq!(backups.len(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = backups[0].metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let text = std::fs::read_to_string(backups[0].path()).unwrap();
    assert!(text.contains(&saved.key.to_base64()));
    let now = store.load_client().await.unwrap().unwrap();
    assert_ne!(now.key, saved.key);
    assert!(poller.shutdown(WAIT).await);
}

/// Review of QA-3105: the client file was read once to check whose client it
/// is and again to start it, so another client could slip in between.
#[tokio::test]
async fn a_checked_client_is_the_one_that_runs() {
    let dir = tempfile::tempdir().unwrap();
    let store = disk_store(dir.path()).await;
    let checked = ClientState::new(SecretKey::from_bytes(&[1; 32]).unwrap());
    store.save_client(&checked).await.unwrap();
    let loaded = store.load_client().await.unwrap();
    // The file changes after the check.
    let swapped = ClientState::new(SecretKey::from_bytes(&[2; 32]).unwrap());
    store.save_client(&swapped).await.unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    let backend = Arc::new(MemoryBackend::default());
    let poller = OastPoller::start_with(backend, store, slow(), tx, loaded)
        .await
        .unwrap();
    let runs = poller.handle.shared.client().unwrap().state();
    assert_eq!(runs.key, checked.key);
    assert_ne!(runs.key, swapped.key);
    assert!(poller.shutdown(WAIT).await);
}

#[tokio::test]
async fn corrupt_state_is_a_store_error() {
    let dir = tempfile::tempdir().unwrap();
    let store = disk_store(dir.path()).await;
    std::fs::write(dir.path().join("oast").join(CLIENT_FILE), "{").unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    let err = OastPoller::start(Arc::new(MemoryBackend::default()), store, slow(), tx)
        .await
        .unwrap_err();
    assert!(
        matches!(err, PollerStartError::Store(OastStoreError::Corrupt { .. })),
        "{err:?}"
    );
}

#[tokio::test]
async fn creation_retries_with_backoff_until_the_server_answers() {
    let backend = TestBackend::failing();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let store = OastStore::open_in_memory().await.unwrap();
    let poller = OastPoller::start(Arc::new(backend.clone()), store.clone(), fast(), tx)
        .await
        .unwrap();
    let h = poller.handle();
    assert!(matches!(
        rx.recv().await,
        Some(EngineEvent::OastStatus(BackendStatus::Unreachable { .. }))
    ));
    assert!(matches!(
        h.generate_payload(None, opts(), None),
        Err(OastError::Unreachable(_))
    ));
    wait_until("a few retries", || h.stats().consecutive_failures >= 2).await;
    backend.heal();
    h.poll_now();
    loop {
        match tokio::time::timeout(WAIT, rx.recv()).await {
            Ok(Some(EngineEvent::OastStatus(BackendStatus::Ok))) => break,
            Ok(Some(_)) => {}
            other => panic!("{other:?}"),
        }
    }
    assert!(h.has_client());
    assert!(
        store.load_client().await.unwrap().is_some(),
        "saved on creation"
    );
    assert!(poller.shutdown(WAIT).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interactsh_backed_poller_reports_mock_hits() {
    let mock = crate::oast::testing::MockInteractsh::start(None).await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let store = OastStore::open_in_memory().await.unwrap();
    let poller = OastPoller::start(Arc::new(mock.backend()), store, slow(), tx)
        .await
        .unwrap();
    let h = poller.handle();
    assert!(matches!(
        tokio::time::timeout(WAIT, rx.recv()).await,
        Ok(Some(EngineEvent::OastStatus(BackendStatus::Ok)))
    ));
    let p = h.generate_payload(Some("ish"), opts(), None).unwrap();
    assert!(mock.dns_hit(&p, "TXT"));
    assert!(mock.http_hit(&p));
    h.poll_now();
    let mut kinds = Vec::new();
    while kinds.len() < 2 {
        match tokio::time::timeout(WAIT, rx.recv()).await {
            Ok(Some(EngineEvent::OastInteraction(s))) => kinds.push(s.kind),
            Ok(Some(EngineEvent::OastPolled(_))) => {}
            other => panic!("{other:?} after {kinds:?}; stats {:?}", h.stats()),
        }
    }
    assert_eq!(kinds, [InteractionKind::Dns, InteractionKind::Http]);
    assert!(poller.shutdown(WAIT).await);
    assert_eq!(mock.deregistrations(), 0, "exit never deregisters");
}

/// A backend whose creation fails until healed (registration against an
/// unreachable server).
#[derive(Debug, Clone)]
struct TestBackend {
    inner: MemoryBackend,
    healthy: Arc<std::sync::atomic::AtomicBool>,
}

impl TestBackend {
    fn failing() -> Self {
        Self {
            inner: MemoryBackend::default(),
            healthy: Arc::default(),
        }
    }

    fn heal(&self) {
        self.healthy
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

impl OastBackend for TestBackend {
    fn create_client(&self) -> crate::oast::BoxFuture<'_, Result<Box<dyn OastClient>, OastError>> {
        if self.healthy.load(std::sync::atomic::Ordering::SeqCst) {
            self.inner.create_client()
        } else {
            Box::pin(async { Err(OastError::Unreachable("connection refused".into())) })
        }
    }

    fn restore_client(
        &self,
        state: ClientState,
    ) -> crate::oast::BoxFuture<'_, Result<Box<dyn OastClient>, OastError>> {
        self.inner.restore_client(state)
    }
}

impl Rig {
    async fn report(&mut self, what: &str, want: impl Fn(&PollReport) -> bool) -> PollReport {
        match self
            .next(what, |e| matches!(e, EngineEvent::OastPolled(r) if want(r)))
            .await
        {
            EngineEvent::OastPolled(r) => r,
            _ => unreachable!(),
        }
    }
}

/// E1/E5: every poll ends with a heartbeat carrying the last good poll,
/// the next attempt, its new hits and whether the user asked for it.
#[tokio::test]
async fn every_poll_reports_a_heartbeat_after_its_hits() {
    let backend = MemoryBackend::default();
    let store = OastStore::open_in_memory().await.unwrap();
    let mut rig = start(&backend, store, slow()).await;
    let first = rig.report("first poll", |_| true).await;
    assert!(first.ok && !first.requested && first.error.is_none());
    assert_eq!(first.new, 0);
    assert_eq!(first.last_ok, Some(first.at));
    assert!(
        first.next >= first.at + Duration::from_secs(3500),
        "slow interval"
    );

    let h = rig.handle();
    let p = h.generate_payload(None, opts(), None).unwrap();
    backend.simulate(&p, InteractionKind::Dns);
    backend.simulate(&p, InteractionKind::Http);
    h.poll_now();
    let r = rig.report("requested poll", |r| r.requested).await;
    assert_eq!(r.new, 2);
    let hits = rig
        .seen
        .iter()
        .filter(|e| matches!(e, EngineEvent::OastInteraction(_)))
        .count();
    assert_eq!(hits, 2, "the hits came before the heartbeat");

    // A failing poll keeps the last good time and says why.
    backend.set_outage(Some("connection refused".into()));
    h.poll_now();
    let bad = rig.report("failed poll", |r| r.requested && !r.ok).await;
    assert_eq!(bad.last_ok, Some(r.at));
    assert_eq!(bad.new, 0);
    assert!(bad.error.unwrap_or_default().contains("connection refused"));
    rig.stop().await;
}
