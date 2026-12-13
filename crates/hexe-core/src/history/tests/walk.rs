//! The scanner's passive history walk over the piece store (PS-merge):
//! `for_each_message_with_target` and the passive sweep on top of it must
//! see the bytes that were recorded, never a recipe, in a file created at
//! schema v9 and in a v8 file upgraded to it; pieces stored raw, packed
//! with zstd, a body of many pieces and a body the server sent gzipped.

use std::io::Write as _;
use std::ops::ControlFlow;
use std::path::Path;
use std::sync::{Arc, Mutex};

use super::pieces::v8_file;
use super::*;
use crate::scanner::passive::{PassiveRunner, MAX_PASSIVE_BODY, MAX_PASSIVE_HEAD};
use crate::scanner::{Check, NoFileResolver};
use crate::scope::{Scope, ScopeRule, SharedScope};

/// Deep in a large text response body (many pieces in).
const DEEP: &str = "walk-deep-response-marker-7f3a";
/// In a request body.
const SENT: &str = "walk-request-body-marker-91c2";
/// Inside the gzipped body only: not on the wire in clear, seen by the
/// passive checks after they decode the body.
const ZIPPED: &str = "walk-inside-gzip-marker-55d0";

/// One recorded exchange: scheme, host, request, response.
type WalkRow = (Scheme, &'static str, Vec<u8>, Option<Vec<u8>>);

/// Deterministic filler: text that zstd shrinks, different per `seed`.
fn words(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed | 1;
    let mut out = Vec::with_capacity(len + 16);
    while out.len() < len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let mut bits = x;
        for _ in 0..(2 + (bits & 7)) {
            bits >>= 5;
            out.push(b'a' + (bits % 26) as u8);
        }
        out.push(b' ');
    }
    out.truncate(len);
    out
}

/// Arbitrary bytes (NUL and invalid UTF-8 included) that do not shrink.
fn binary(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed | 1;
    let mut out = Vec::with_capacity(len + 8);
    while out.len() < len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.extend_from_slice(&x.to_le_bytes());
    }
    out.truncate(len);
    out
}

fn with_head(head: &str, body: &[u8]) -> Vec<u8> {
    let mut out = head.as_bytes().to_vec();
    out.extend_from_slice(body);
    out
}

/// The rows of the walk tests, as `(scheme, host, request, response)`:
/// 0. a plain small exchange;
/// 1. a large text response (many pieces, packed later) with [`DEEP`]
///    150 kB into its body, on HTTPS;
/// 2. a request with a body holding [`SENT`];
/// 3. a response whose body the server gzipped ([`ZIPPED`] inside);
/// 4. a 400 kB binary response (many pieces, kept raw);
/// 5. no response at all;
/// 6. an empty response.
fn rows() -> Vec<WalkRow> {
    let get = |host: &str| format!("GET /p HTTP/1.1\r\nHost: {host}\r\n\r\n").into_bytes();
    let mut text = words(11, 150_000);
    text.extend_from_slice(DEEP.as_bytes());
    text.extend_from_slice(&words(12, 60_000));
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&words(13, 20_000)).unwrap();
    gz.write_all(ZIPPED.as_bytes()).unwrap();
    let gz = gz.finish().unwrap();
    let sent = with_head(
        "POST /form HTTP/1.1\r\nHost: sent.test\r\nContent-Type: text/plain\r\n\r\n",
        format!("note={SENT}&pad={}", "x".repeat(9000)).as_bytes(),
    );
    vec![
        (
            Scheme::Http,
            "plain.test",
            get("plain.test"),
            Some(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nhello".to_vec()),
        ),
        (
            Scheme::Https,
            "deep.test",
            get("deep.test"),
            Some(with_head(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
                &text,
            )),
        ),
        (
            Scheme::Http,
            "sent.test",
            sent,
            Some(b"HTTP/1.1 204 No Content\r\n\r\n".to_vec()),
        ),
        (
            Scheme::Http,
            "gzip.test",
            get("gzip.test"),
            Some(with_head(
                "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Type: text/html\r\n\r\n",
                &gz,
            )),
        ),
        (
            Scheme::Http,
            "binary.test",
            get("binary.test"),
            Some(with_head(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\r\n",
                &binary(14, 400_000),
            )),
        ),
        (Scheme::Http, "silent.test", get("silent.test"), None),
        (
            Scheme::Http,
            "empty.test",
            get("empty.test"),
            Some(Vec::new()),
        ),
    ]
}

fn exchanges_of(rows: &[WalkRow]) -> Vec<ProxyExchange> {
    rows.iter()
        .enumerate()
        .map(|(i, (scheme, host, req, resp))| {
            exchange_raw(i as u64 + 1, *scheme, host, req, resp.as_deref())
        })
        .collect()
}

/// Every row the walk hands out at `cap`.
async fn walk(store: &HistoryStore, cap: usize) -> Vec<StoredMessage> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let n = store
        .for_each_message_with_target(cap, move |m| {
            sink.lock().unwrap().push(m);
            ControlFlow::Continue(())
        })
        .await
        .unwrap();
    let seen = std::mem::take(&mut *seen.lock().unwrap());
    assert_eq!(n as usize, seen.len());
    seen
}

fn cut(bytes: &[u8], cap: usize) -> &[u8] {
    &bytes[..cap.min(bytes.len())]
}

/// The walk returns each row's recorded bytes (cut at the cap) and target,
/// oldest first, at caps that end inside the head, inside a body piece, at
/// the sweep's own cap and nowhere.
async fn assert_walk_is_exact(store: &HistoryStore, rows: &[WalkRow], label: &str) {
    for cap in [
        usize::MAX,
        MAX_PASSIVE_HEAD + MAX_PASSIVE_BODY,
        150_010,
        4097,
        23,
        1,
        0,
    ] {
        let seen = walk(store, cap).await;
        assert_eq!(seen.len(), rows.len(), "{label}: rows at cap {cap}");
        for (i, (m, (scheme, host, req, resp))) in seen.iter().zip(rows).enumerate() {
            assert_eq!(m.id, HistoryId(i as i64 + 1), "{label}: order");
            assert_eq!(m.source, ToolSource::Proxy);
            assert_eq!(
                m.target,
                Target::new(*scheme, *host, scheme.default_port()),
                "{label}: target of row {i}"
            );
            assert_eq!(
                m.request.as_slice(),
                cut(req, cap),
                "{label}: request of row {i} at cap {cap}"
            );
            assert_eq!(
                m.response.as_deref(),
                resp.as_deref().map(|r| cut(r, cap)),
                "{label}: response of row {i} at cap {cap} (absent and empty stay apart)"
            );
        }
    }
}

fn count(conn: &rusqlite::Connection, what: &str) -> i64 {
    conn.query_row(&format!("SELECT count(*) FROM {what}"), [], |r| r.get(0))
        .unwrap()
}

/// The file is a piece store: no whole-message table, bodies in several
/// pieces. With `packed`, some pieces are zstd and none is pending.
fn assert_is_a_piece_store(path: &Path, packed: bool) {
    let conn = rusqlite::Connection::open(path).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, schema::SCHEMA_VERSION);
    assert_eq!(
        count(&conn, "sqlite_schema WHERE name = 'blobs'"),
        0,
        "no whole-message table in a piece store"
    );
    assert!(count(&conn, "pieces") > 20, "bodies are cut into pieces");
    if packed {
        assert!(count(&conn, "pieces WHERE codec = 1") > 0, "zstd pieces");
        assert_eq!(count(&conn, "pieces WHERE codec = 2"), 0, "none pending");
    }
}

fn passive_check(id: &str, side: &str, marker: &str) -> Check {
    let src = format!(
        r#"
[check]
id = "{id}"
kind = "passive"
severity = "info"
dedup = "path"
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "signature"
  in = "{side}"
  patterns = ['{marker}']
"#
    );
    Check::from_toml(src.as_bytes(), &NoFileResolver).unwrap()
}

/// A passive sweep over `store` judges the recorded bytes: the marker deep
/// in the large response and the one in the request body are found on
/// their rows and nowhere else; the one inside the gzipped body is found
/// through the checks' own decoding, which needs the stream intact.
async fn assert_sweep_sees_real_bytes(store: &HistoryStore, label: &str) {
    let mut scope = Scope::new();
    for (_, host, _, _) in rows() {
        scope = scope.include(ScopeRule::host(host).unwrap());
    }
    let runner = PassiveRunner::new()
        .with_check(passive_check("walk-deep", "response", DEEP))
        .with_check(passive_check("walk-sent", "request", SENT))
        .with_check(passive_check("walk-zipped", "response", ZIPPED))
        // Matches any message that is put together at all.
        .with_check(passive_check("walk-any-response", "response", "(?s)\\A.?"))
        .with_scope(SharedScope::new(scope));
    let report = runner.sweep(store).await.unwrap();
    assert_eq!(report.rows, rows().len() as u64, "{label}: rows swept");
    let book = runner.issue_book();
    let hosts = |check: &str| -> Vec<String> {
        let mut hosts: Vec<String> = book
            .entries()
            .iter()
            .filter(|e| e.key.check_id == check)
            .map(|e| e.key.host.clone())
            .collect();
        hosts.sort();
        hosts
    };
    assert_eq!(hosts("walk-deep"), ["deep.test"], "{label}: deep marker");
    assert_eq!(hosts("walk-sent"), ["sent.test"], "{label}: request marker");
    // The passive checks read the decoded body: the marker is found only
    // if every byte of the gzip stream came back as it was recorded.
    assert_eq!(
        hosts("walk-zipped"),
        ["gzip.test"],
        "{label}: the gzipped body decodes"
    );
    // Every row with a response was read (the row without one is not a
    // response to match).
    assert_eq!(
        hosts("walk-any-response"),
        [
            "binary.test",
            "deep.test",
            "empty.test",
            "gzip.test",
            "plain.test",
            "sent.test"
        ],
        "{label}: every stored response reached the checks"
    );
}

/// (a) A store created at the current schema: raw pieces, then packed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_passive_walk_reads_real_bytes_from_a_new_piece_store() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    store.set_background_packing(false);
    let rows = rows();
    insert(&store, exchanges_of(&rows)).await;
    assert_is_a_piece_store(&path, false);
    assert_walk_is_exact(&store, &rows, "new, unpacked").await;
    assert_sweep_sees_real_bytes(&store, "new, unpacked").await;

    assert!(store.pack_pending().await.unwrap() > 0);
    assert_is_a_piece_store(&path, true);
    assert_walk_is_exact(&store, &rows, "new, packed").await;
    assert_sweep_sees_real_bytes(&store, "new, packed").await;

    // And after a reopen (nothing read from the writer's memory).
    drop(store);
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    assert_walk_is_exact(&store, &rows, "new, reopened").await;
    assert_sweep_sees_real_bytes(&store, "new, reopened").await;
}

/// (b) A file written at v8 (whole-message `blobs`) and upgraded on open.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_passive_walk_reads_real_bytes_from_an_upgraded_v8_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let rows = rows();
    let entries: Vec<NewEntry> = exchanges_of(&rows)
        .into_iter()
        .map(NewEntry::from_exchange)
        .collect();
    v8_file(&path, &entries);
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        assert_eq!(count(&conn, "sqlite_schema WHERE name = 'blobs'"), 1);
    }
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    store.set_background_packing(false);
    assert_walk_is_exact(&store, &rows, "upgraded").await;
    assert_sweep_sees_real_bytes(&store, "upgraded").await;
    store.pack_pending().await.unwrap();
    assert_is_a_piece_store(&path, true);
    assert_walk_is_exact(&store, &rows, "upgraded, packed").await;
    assert_sweep_sees_real_bytes(&store, "upgraded, packed").await;
}

/// The walk's paging is unchanged by the piece store: more rows than one
/// page come out once each and in order, a page ends early once it holds
/// its byte budget, pending rows are left out and `Break` stops the walk.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_passive_walk_pages_by_rows_and_bytes_and_stops_on_break() {
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    // 430 small rows (three pages of 200), then 30 rows of 1 MiB each
    // (pages of 8 MiB), every body different.
    let mut expected = Vec::new();
    for batch in 0..43u64 {
        let xs: Vec<ProxyExchange> = (0..10u64)
            .map(|k| {
                let i = batch * 10 + k;
                let req = format!("GET /{i} HTTP/1.1\r\nHost: page.test\r\n\r\n").into_bytes();
                let resp = format!("HTTP/1.1 200 OK\r\n\r\nrow {i}").into_bytes();
                expected.push((req.clone(), resp.clone()));
                exchange_raw(i + 1, Scheme::Http, "page.test", &req, Some(&resp))
            })
            .collect();
        insert(&store, xs).await;
    }
    for i in 430..460u64 {
        let req = format!("GET /{i} HTTP/1.1\r\nHost: page.test\r\n\r\n").into_bytes();
        let resp = with_head("HTTP/1.1 200 OK\r\n\r\n", &binary(1000 + i, 1 << 20));
        expected.push((req.clone(), resp.clone()));
        insert(
            &store,
            vec![exchange_raw(
                i + 1,
                Scheme::Http,
                "page.test",
                &req,
                Some(&resp),
            )],
        )
        .await;
    }
    let seen = walk(&store, usize::MAX).await;
    assert_eq!(seen.len(), expected.len());
    for (m, (req, resp)) in seen.iter().zip(&expected) {
        assert_eq!(&m.request, req);
        assert_eq!(m.response.as_ref(), Some(resp));
    }
    let ids: Vec<i64> = seen.iter().map(|m| m.id.0).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(ids, sorted, "each row once, oldest first");

    // The cap bounds every message of a large row.
    let capped = walk(&store, 5000).await;
    assert_eq!(capped.len(), expected.len());
    for (m, (req, resp)) in capped.iter().zip(&expected) {
        assert_eq!(m.request.as_slice(), cut(req, 5000));
        assert_eq!(m.response.as_deref(), Some(cut(resp, 5000)));
    }

    // Break: the row that broke is the last one handed out.
    let mut left = 250;
    let n = store
        .for_each_message_with_target(64, move |_| {
            left -= 1;
            if left == 0 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .await
        .unwrap();
    assert_eq!(n, 250);
}
