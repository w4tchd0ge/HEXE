//! Pending rows (CQ-5, `docs/design/pending-rows.md`): a row inserted for
//! an exchange that has not ended, completed or failed in place; closed as
//! interrupted on the next open; observed once; one row per exchange
//! through the recorder.

use std::sync::{Arc, Mutex};

use super::*;

const REQ: &[u8] = b"GET /slow?needle=wanted HTTP/1.1\r\nHost: slow.example\r\n\r\n";
const RESP: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nX-Mark: answered\r\n\r\nbody";

fn slow(id: u64, response: Option<&[u8]>) -> ProxyExchange {
    exchange_raw(id, Scheme::Https, "slow.example", REQ, response)
}

fn gone(id: u64) -> ProxyErrorEvent {
    ProxyErrorEvent {
        id: Some(ExchangeId(id)),
        client_addr: Some(client()),
        target: Some(Target::new(Scheme::Https, "slow.example", 443)),
        request: Some(HttpMessage::request(REQ)),
        request_truncated: false,
        response: None,
        kind: ProxyErrorKind::UpstreamTimeout,
        message: "slow.example:443: timed out".into(),
        wire: Default::default(),
    }
}

fn text(s: &str) -> HistoryQuery {
    HistoryQuery {
        text: Some(s.into()),
        ..HistoryQuery::default()
    }
}

/// Every observer call, as `(row, response length)`.
#[derive(Default)]
struct Seen(Mutex<Vec<(i64, Option<usize>)>>);

impl InsertObserver for Seen {
    fn observe_insert(
        &self,
        id: HistoryId,
        _source: &ToolSource,
        _target: &Target,
        request: &[u8],
        response: Option<&[u8]>,
    ) {
        assert_eq!(request, REQ);
        self.0
            .lock()
            .unwrap()
            .push((id.0, response.map(<[u8]>::len)));
    }
}

async fn file_store(dir: &tempfile::TempDir) -> HistoryStore {
    HistoryStore::open(dir.path().join("h.db"), StoreOptions::default())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_pending_row_is_completed_in_place_and_observed_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = file_store(&dir).await;
    let seen = Arc::new(Seen::default());
    store.set_insert_observer(seen.clone());
    let mut events = store.subscribe();

    let rows = store
        .insert(vec![NewEntry::pending(slow(1, None))])
        .await
        .unwrap();
    let id = rows[0].id;
    let uuid = rows[0].uuid.clone();
    assert_eq!(rows[0].outcome, HistoryOutcome::Pending);
    assert_eq!((rows[0].status, rows[0].response_len), (None, None));
    assert!(matches!(events.try_recv(), Ok(HistoryEvent::Pending(s)) if s.id == id));
    assert!(
        seen.0.lock().unwrap().is_empty(),
        "not observed while pending"
    );
    // Found by its request before the answer; not by the answer's words.
    assert_eq!(store.query(text("needle=wanted")).await.unwrap().len(), 1);
    assert!(store.query(text("answered")).await.unwrap().is_empty());
    let rec = store.get(id).await.unwrap().unwrap();
    assert!(rec.response.is_none());
    assert_eq!(rec.summary.outcome, HistoryOutcome::Pending);
    // An annotation made while it waits survives its end.
    store
        .set_comment(id, Some("watch this".into()))
        .await
        .unwrap();
    let _ = events.try_recv();
    // The Canary rescan does not see it yet.
    assert_eq!(store.for_each_message(|_, _, _, _| {}).await.unwrap(), 0);

    let done = store
        .complete(id, NewEntry::from_exchange(slow(1, Some(RESP))))
        .await
        .unwrap()
        .expect("the row was pending");
    assert_eq!(done.id, id);
    assert_eq!(done.uuid, uuid);
    assert_eq!(done.outcome, HistoryOutcome::Completed);
    assert_eq!(done.status, Some(200));
    assert_eq!(done.response_len, Some(RESP.len() as u64));
    assert_eq!(done.comment.as_deref(), Some("watch this"));
    assert!(matches!(events.try_recv(), Ok(HistoryEvent::Completed(s)) if s.id == id));
    assert_eq!(
        *seen.0.lock().unwrap(),
        [(id.0, Some(RESP.len()))],
        "observed once, with its response"
    );
    assert_eq!(store.len().await.unwrap(), 1, "one row per exchange");
    assert_eq!(store.query(text("needle=wanted")).await.unwrap().len(), 1);
    assert_eq!(store.query(text("answered")).await.unwrap().len(), 1);
    let rec = store.get(id).await.unwrap().unwrap();
    assert_eq!(rec.request.as_bytes(), REQ);
    assert_eq!(rec.response.unwrap().as_bytes(), RESP);
    assert_eq!(store.for_each_message(|_, _, _, _| {}).await.unwrap(), 1);

    // A second end changes nothing (and is not observed).
    let again = store
        .complete(id, NewEntry::from_exchange(slow(1, None)))
        .await
        .unwrap();
    assert!(again.is_none());
    assert_eq!(seen.0.lock().unwrap().len(), 1);

    // Pieces (PS3 layout): the request's kept one reference each, the
    // response's gained one (the blank line is in both); deleting the row
    // frees them all.
    let raw = rusqlite::Connection::open(dir.path().join("h.db")).unwrap();
    let count = |sql: &str| raw.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(count("SELECT count(*) FROM head_pieces"), 6);
    assert_eq!(count("SELECT count(*) FROM pieces"), 1);
    assert_eq!(
        count("SELECT max(refcount) FROM head_pieces WHERE bytes != x'0d0a'"),
        1
    );
    assert_eq!(
        count("SELECT refcount FROM head_pieces WHERE bytes = x'0d0a'"),
        2
    );
    assert_eq!(count("SELECT count(*) FROM entries_fts"), 1);
    store.delete(vec![id]).await.unwrap();
    assert_eq!(count("SELECT count(*) FROM head_pieces"), 0);
    assert_eq!(count("SELECT count(*) FROM pieces"), 0);
}

#[tokio::test]
async fn a_pending_row_fails_in_place_and_an_edited_request_frees_the_old_blob() {
    let dir = tempfile::tempdir().unwrap();
    let store = file_store(&dir).await;
    let seen = Arc::new(Seen::default());
    store.set_insert_observer(seen.clone());
    let id = store
        .insert(vec![NewEntry::pending(slow(1, None))])
        .await
        .unwrap()[0]
        .id;
    let started = store.get(id).await.unwrap().unwrap().summary.started;
    let failed = NewEntry::from_proxy_error(gone(1), SystemTime::now()).unwrap();
    let done = store.complete(id, failed).await.unwrap().unwrap();
    assert_eq!(done.outcome, HistoryOutcome::Failed);
    assert_eq!(done.started, started, "the start time is the row's own");
    assert!(done.error.unwrap().starts_with("upstream-timeout: "));
    assert_eq!(*seen.0.lock().unwrap(), [(id.0, None)]);

    // A row whose end carries other request bytes: the old blob goes.
    let other = store
        .insert(vec![NewEntry::pending(exchange_raw(
            2,
            Scheme::Https,
            "slow.example",
            b"GET /before HTTP/1.1\r\n\r\n",
            None,
        ))])
        .await
        .unwrap()[0]
        .id;
    store.clear_insert_observer();
    store
        .complete(
            other,
            NewEntry::from_exchange(exchange_raw(
                2,
                Scheme::Https,
                "slow.example",
                b"GET /after HTTP/1.1\r\n\r\n",
                Some(RESP),
            )),
        )
        .await
        .unwrap()
        .unwrap();
    let raw = rusqlite::Connection::open(dir.path().join("h.db")).unwrap();
    let before: i64 = raw
        .query_row(
            "SELECT count(*) FROM head_pieces WHERE bytes LIKE 'GET /before%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(before, 0, "no orphan piece");
    assert_eq!(
        store.get(other).await.unwrap().unwrap().summary.url,
        "/after"
    );

    // A row deleted while pending stays deleted.
    let third = store
        .insert(vec![NewEntry::pending(slow(3, None))])
        .await
        .unwrap()[0]
        .id;
    store.delete(vec![third]).await.unwrap();
    let end = store
        .complete(third, NewEntry::from_exchange(slow(3, Some(RESP))))
        .await
        .unwrap();
    assert!(end.is_none());
    assert_eq!(store.len().await.unwrap(), 2);
}

#[tokio::test]
async fn a_row_left_pending_by_a_quit_is_interrupted_on_the_next_open() {
    let dir = tempfile::tempdir().unwrap();
    let id = {
        let store = file_store(&dir).await;
        let rows = store
            .insert(vec![
                NewEntry::pending(slow(1, None)),
                NewEntry::from_exchange(slow(2, Some(RESP))),
            ])
            .await
            .unwrap();
        rows[0].id
    };
    let store = file_store(&dir).await;
    let row = store.get(id).await.unwrap().unwrap().summary;
    assert_eq!(row.outcome, HistoryOutcome::Failed);
    assert_eq!(row.error.as_deref(), Some(INTERRUPTED));
    let all = store.query(HistoryQuery::default()).await.unwrap();
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|r| r.outcome != HistoryOutcome::Pending));
    // Its end, should it ever come, has nothing to complete.
    let end = store
        .complete(id, NewEntry::from_exchange(slow(1, Some(RESP))))
        .await
        .unwrap();
    assert!(end.is_none());
}

/// The recorder: announce then end is one row, whether the end comes in the
/// same batch, after the row was stored, or as an error.
#[tokio::test]
async fn the_recorder_keeps_one_row_per_exchange() {
    let store = mem().await;
    let seen = Arc::new(Seen::default());
    store.set_insert_observer(seen.clone());
    let (tx, rx) = mpsc::unbounded_channel();
    let config = RecorderConfig {
        max_delay: Duration::from_millis(5),
        ..RecorderConfig::default()
    };
    let (rec, mut events) = HistoryRecorder::spawn_with(store.clone(), rx, config);
    let pending = |id| EngineEvent::ProxyPending(Box::new(slow(id, None)));

    // 1: stored as pending, then completed.
    tx.send(pending(1)).unwrap();
    let first = loop {
        match tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .unwrap()
            .unwrap()
        {
            HistoryEvent::Pending(s) => break s,
            _ => continue,
        }
    };
    assert_eq!(first.outcome, HistoryOutcome::Pending);
    assert_eq!(store.len().await.unwrap(), 1, "visible before the answer");
    tx.send(EngineEvent::ProxyExchange(Box::new(slow(1, Some(RESP)))))
        .unwrap();
    loop {
        match tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .unwrap()
            .unwrap()
        {
            HistoryEvent::Completed(s) => {
                assert_eq!(s.id, first.id);
                assert_eq!(s.status, Some(200));
                break;
            }
            _ => continue,
        }
    }
    // 2: stored as pending, then failed. 3: announced and ended together.
    // 4: an end nobody announced.
    tx.send(pending(2)).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    tx.send(EngineEvent::ProxyError(Box::new(gone(2)))).unwrap();
    tx.send(pending(3)).unwrap();
    tx.send(EngineEvent::ProxyExchange(Box::new(slow(3, Some(RESP)))))
        .unwrap();
    tx.send(EngineEvent::ProxyExchange(Box::new(slow(4, Some(RESP)))))
        .unwrap();
    drop(tx);
    tokio::time::timeout(Duration::from_secs(30), rec.join())
        .await
        .unwrap()
        .unwrap();
    let rows = store.query(HistoryQuery::default()).await.unwrap();
    let mut by_exchange: Vec<(u64, HistoryOutcome)> = rows
        .iter()
        .map(|r| (r.exchange_id.unwrap(), r.outcome))
        .collect();
    by_exchange.sort_by_key(|r| r.0);
    assert_eq!(
        by_exchange,
        [
            (1, HistoryOutcome::Completed),
            (2, HistoryOutcome::Failed),
            (3, HistoryOutcome::Completed),
            (4, HistoryOutcome::Completed),
        ]
    );
    // Each row observed exactly once.
    let mut ids: Vec<i64> = seen.0.lock().unwrap().iter().map(|s| s.0).collect();
    ids.sort_unstable();
    let mut want: Vec<i64> = rows.iter().map(|r| r.id.0).collect();
    want.sort_unstable();
    assert_eq!(ids, want);
}

/// QA-CQ4-9: the end of a pending row that meets a locked database is
/// tried again (as a batch is), so the answer hexe received is not lost.
#[tokio::test]
async fn a_pending_rows_end_is_retried_when_the_database_is_locked() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("busy.db");
    let options = StoreOptions {
        busy_timeout: Duration::from_millis(20),
        ..StoreOptions::default()
    };
    let store = HistoryStore::open(&path, options).await.unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    let config = RecorderConfig {
        max_delay: Duration::from_millis(5),
        // The delay doubles: 40 ms to 82 s, so a lock held longer than
        // planned on a loaded machine is still outlasted.
        lock_retries: 12,
        retry_backoff: Duration::from_millis(40),
        ..RecorderConfig::default()
    };
    let (rec, mut events) = HistoryRecorder::spawn_with(store.clone(), rx, config);
    tx.send(EngineEvent::ProxyPending(Box::new(slow(1, None))))
        .unwrap();
    let pending = loop {
        match tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .unwrap()
            .unwrap()
        {
            HistoryEvent::Pending(s) => break s,
            _ => continue,
        }
    };
    // Another writer holds the file while the end arrives.
    let other = rusqlite::Connection::open(&path).unwrap();
    other.execute_batch("BEGIN IMMEDIATE;").unwrap();
    tx.send(EngineEvent::ProxyExchange(Box::new(slow(1, Some(RESP)))))
        .unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        store
            .get(pending.id)
            .await
            .unwrap()
            .unwrap()
            .summary
            .outcome,
        HistoryOutcome::Pending,
        "still locked out"
    );
    other.execute_batch("ROLLBACK;").unwrap();
    loop {
        match tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .unwrap()
            .unwrap()
        {
            HistoryEvent::Completed(s) => {
                assert_eq!(s.id, pending.id);
                assert_eq!(s.status, Some(200));
                break;
            }
            HistoryEvent::IngestFailed { error, .. } => panic!("the end was dropped: {error}"),
            _ => continue,
        }
    }
    drop(tx);
    let stats = tokio::time::timeout(Duration::from_secs(30), rec.join())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stats.failed, 0);
    let rec = store.get(pending.id).await.unwrap().unwrap();
    assert_eq!(rec.response.unwrap().as_bytes(), RESP);
}

/// QA-CQ4-10: closing the rows left pending must not read every row of a
/// large project on each open: the statement is driven by the
/// `entries_status` index (only rows without a status are visited).
#[tokio::test]
async fn closing_pending_rows_on_open_uses_the_status_index() {
    let dir = tempfile::tempdir().unwrap();
    drop(file_store(&dir).await);
    let raw = rusqlite::Connection::open(dir.path().join("h.db")).unwrap();
    let mut stmt = raw
        .prepare(&format!(
            "EXPLAIN QUERY PLAN {}",
            crate::history::store::CLOSE_PENDING
        ))
        .unwrap();
    let plan: Vec<String> = stmt
        .query_map(["x"], |r| r.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let plan = plan.join(" | ");
    assert!(plan.contains("USING INDEX entries_status"), "{plan}");
    assert!(!plan.contains("SCAN entries"), "{plan}");
}
