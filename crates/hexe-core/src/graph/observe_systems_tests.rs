//! EG4: what the observer hands the ingest systems is what a later read of
//! the stored row gives them: the same time and the same response head.

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use super::*;
use crate::history::{
    ExchangePage, HistoryStore, InsertObservers, NewEntry, StoreOptions, StoredExchange,
};
use crate::http::HttpMessage;
use crate::net::Scheme;

/// An observer that has no use for the start time (every implementor from
/// before EG4): the store's new call reaches its old method.
#[derive(Default)]
struct Plain(std::sync::Mutex<Vec<i64>>);

impl InsertObserver for Plain {
    fn observe_insert(
        &self,
        id: HistoryId,
        _source: &ToolSource,
        _target: &Target,
        _request: &[u8],
        _response: Option<&[u8]>,
    ) {
        self.0.lock().unwrap().push(id.0);
    }
}

fn entry(path: &str, started_ms: u64, response: Option<Vec<u8>>) -> NewEntry {
    let mut entry = NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, "shop.example", 443),
        HttpMessage::request(
            format!("GET {path} HTTP/1.1\r\nHost: shop.example\r\n\r\n").into_bytes(),
        ),
        response.map(HttpMessage::response),
    );
    // A time with a sub-millisecond part: both paths must round it alike.
    entry.started = UNIX_EPOCH + Duration::from_micros(started_ms * 1000 + 789);
    entry
}

fn response(header: &str, body: usize) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 200 OK\r\n{header}\r\n\r\n").into_bytes();
    out.extend(std::iter::repeat_n(b'x', body));
    out
}

/// What an ingest system reads of a row: its time, request and response
/// head.
type View = (i64, Vec<u8>, Vec<u8>);

/// What the ingest systems get of a stored row, cut as the world task
/// cuts it.
fn stored_view(row: &StoredExchange) -> View {
    let request = row.request.get(..request_cut(&row.request)).unwrap();
    let head = row
        .response_head
        .get(..response_cut(&row.response_head))
        .unwrap();
    (row.started_ms, request.to_vec(), head.to_vec())
}

#[tokio::test]
async fn a_live_row_and_the_same_row_read_back_are_the_same_message() {
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let (observer, mut rx) = channel(DEFAULT_CAPACITY);
    let plain = Arc::new(Plain::default());
    store.set_insert_observer(Arc::new(
        InsertObservers::new()
            .with(plain.clone())
            .with(observer.clone()),
    ));
    let big_head = format!("X-Pad: {}", "p".repeat(RESPONSE_HEAD_CAP));
    store
        .insert(vec![
            entry(
                "/a",
                1_700_000_000_123,
                Some(response("Server: nginx/1.24.0", 10)),
            ),
            entry("/none", 1_700_000_001_000, None),
            // A head longer than the cap: its start, on both paths.
            entry("/long", 1_700_000_002_456, Some(response(&big_head, 10))),
            // Just under and just over the size past which a response is
            // not read for its head.
            entry(
                "/fits",
                1_700_000_003_000,
                Some(response("Server: fits", RESPONSE_SNIFF_MAX - 100)),
            ),
            entry(
                "/large",
                1_700_000_004_000,
                Some(response("Server: large", RESPONSE_SNIFF_MAX)),
            ),
        ])
        .await
        .unwrap();
    // The composite passed the call on to an observer without the method.
    assert_eq!(*plain.0.lock().unwrap(), [1, 2, 3, 4, 5]);

    let mut live: Vec<(i64, View)> = Vec::new();
    while let Some(msg) = rx.try_recv() {
        let view = msg.ingest("proxy");
        live.push((
            msg.id.0,
            (
                view.at_ms,
                view.request.to_vec(),
                view.response_head.to_vec(),
            ),
        ));
    }
    let stored: Vec<(i64, View)> = store
        .exchanges(ExchangePage::From(HistoryId(1)), 10, REQUEST_COPY_CAP)
        .await
        .unwrap()
        .iter()
        .map(|row| (row.id.0, stored_view(row)))
        .collect();
    assert_eq!(live.len(), 5);
    assert_eq!(live, stored);

    // The start time, in the store's own rounding (not the clock's "now").
    let times: Vec<i64> = live.iter().map(|(_, (at, _, _))| *at).collect();
    assert_eq!(
        times,
        [
            1_700_000_000_123,
            1_700_000_001_000,
            1_700_000_002_456,
            1_700_000_003_000,
            1_700_000_004_000
        ]
    );
    let head = |n: usize| live[n].1 .2.as_slice();
    assert!(head(0).ends_with(b"Server: nginx/1.24.0\r\n\r\n"));
    assert!(head(1).is_empty());
    assert_eq!(head(2).len(), RESPONSE_HEAD_CAP);
    assert!(head(3).ends_with(b"Server: fits\r\n\r\n"));
    assert!(head(4).is_empty(), "too large to be read back whole");
}

#[test]
fn a_row_without_a_start_time_is_stamped_when_taken() {
    let (observer, mut rx) = channel(4);
    let target = Target::new(Scheme::Http, "h.test", 80);
    let request = b"GET / HTTP/1.1\r\n\r\n";
    // The old entry point (no time) beside the new one.
    observer.observe_insert(HistoryId(1), &ToolSource::Proxy, &target, request, None);
    observer.observe_insert_at(HistoryId(2), &ToolSource::Proxy, &target, 42, request, None);
    let before = now_ms();
    let first = rx.try_recv().unwrap();
    let second = rx.try_recv().unwrap();
    assert!(first.at_ms >= before, "the consumer's clock");
    assert_eq!(second.at_ms, 42, "the row's own time");
}

/// How long the graph's read of every stored row takes when the responses
/// are mid-sized (each is read for its head only). Prints; asserts only
/// that every head came back.
///
/// `cargo test -p hexe-core --lib -- --ignored exchange_pages_timing --nocapture`
#[tokio::test]
#[ignore = "timing: writes 500 responses of 200 KiB; run with --nocapture"]
async fn exchange_pages_timing_over_mid_sized_responses() {
    const ROWS: usize = 500;
    const BODY: usize = 200 * 1024;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    {
        let store = HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
        for start in (0..ROWS).step_by(50) {
            let rows = (start..start + 50)
                .map(|n| {
                    // A different head per row, so no two share a blob.
                    let head = format!("Server: timing/{n}");
                    entry(
                        &format!("/r/{n}"),
                        1_700_000_000_000,
                        Some(response(&head, BODY)),
                    )
                })
                .collect();
            store.insert(rows).await.unwrap();
        }
    }
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    for pass in 0..2 {
        let started = std::time::Instant::now();
        let (mut before, mut heads) = (None, 0usize);
        loop {
            let rows = store
                .exchanges(ExchangePage::Before(before), 256, REQUEST_COPY_CAP)
                .await
                .unwrap();
            let Some(last) = rows.last() else { break };
            before = Some(last.id);
            heads += rows
                .iter()
                .filter(|r| {
                    r.response_head
                        .starts_with(b"HTTP/1.1 200 OK\r\nServer: timing/")
                })
                .count();
        }
        println!(
            "pass {pass}: {ROWS} rows with {} KiB responses read in {:.1?}",
            BODY / 1024,
            started.elapsed()
        );
        assert_eq!(heads, ROWS);
    }
}

/// Messages longer than their cap are read back through the blob handle
/// (one handle moved from row to row): the start comes back, exactly, also
/// when two rows share one stored message.
#[tokio::test]
async fn a_long_request_and_a_shared_long_response_are_read_back_as_their_start() {
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let (observer, mut rx) = channel(DEFAULT_CAPACITY);
    store.set_insert_observer(Arc::new(InsertObservers::new().with(observer.clone())));
    let mut upload = b"POST /up HTTP/1.1\r\nHost: shop.example\r\n\r\n".to_vec();
    upload.extend((0..REQUEST_COPY_CAP + 5_000).map(|i| b'a' + (i % 26) as u8));
    let page = response("Server: shared", 20_000);
    let mut long = entry("/x", 1_700_000_000_000, Some(page.clone()));
    long.request = HttpMessage::request(upload.clone());
    store
        .insert(vec![
            long,
            entry("/a", 1_700_000_001_000, Some(page.clone())),
            entry("/b", 1_700_000_002_000, Some(response("Server: small", 10))),
            entry("/c", 1_700_000_003_000, Some(page)),
        ])
        .await
        .unwrap();
    let mut live: Vec<View> = Vec::new();
    while let Some(msg) = rx.try_recv() {
        let view = msg.ingest("proxy");
        live.push((
            view.at_ms,
            view.request.to_vec(),
            view.response_head.to_vec(),
        ));
    }
    for page in [ExchangePage::From(HistoryId(1)), ExchangePage::Before(None)] {
        let newest_first = matches!(page, ExchangePage::Before(_));
        let mut rows = store.exchanges(page, 10, REQUEST_COPY_CAP).await.unwrap();
        if newest_first {
            rows.reverse();
        }
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].request, upload[..REQUEST_COPY_CAP]);
        for n in [0, 1, 3] {
            assert_eq!(rows[n].response_head.len(), RESPONSE_HEAD_CAP);
            assert!(rows[n]
                .response_head
                .starts_with(b"HTTP/1.1 200 OK\r\nServer: shared\r\n\r\nxxx"));
        }
        assert!(rows[2]
            .response_head
            .ends_with(b"Server: small\r\n\r\nxxxxxxxxxx"));
        let stored: Vec<View> = rows.iter().map(stored_view).collect();
        assert_eq!(stored, live);
    }
}
