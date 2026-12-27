//! Store, query and recorder tests.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::single_range_in_vec_init
)]

use std::collections::HashSet;
use std::net::SocketAddr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::{broadcast, mpsc};

use super::store::from_micros;
use super::*;
use crate::http::HttpMessage;
use crate::net::{Protocol, Scheme, Target, Timings};
use crate::proxy::{ExchangeId, ExchangeOutcome, ProxyErrorEvent, ProxyErrorKind, ProxyExchange};
use crate::EngineEvent;

fn client() -> SocketAddr {
    "127.0.0.1:50000".parse().unwrap()
}

fn t(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_700_000_000 + secs)
}

/// A proxy exchange with the given request bytes and optional response.
fn exchange_raw(
    id: u64,
    scheme: Scheme,
    host: &str,
    request: &[u8],
    response: Option<&[u8]>,
) -> ProxyExchange {
    ProxyExchange {
        id: ExchangeId(id),
        started: t(id),
        client_addr: client(),
        target: Target::new(scheme, host, scheme.default_port()),
        client_protocol: Protocol::Http1,
        upstream_protocol: Some(Protocol::Http1),
        client_tls: scheme == Scheme::Https,
        request: HttpMessage::request(request.to_vec()),
        response: response.map(|r| HttpMessage::response(r.to_vec())),
        outcome: ExchangeOutcome::Completed,
        timings: Timings {
            connect: Some(Duration::from_micros(1500)),
            tls: None,
            ttfb: Some(Duration::from_millis(7)),
            total: Duration::from_millis(10 + id),
        },
        tls: None,
        request_truncated: false,
        response_truncated: false,
        listener_port: None,
        request_original: None,
        rewritten_by: Vec::new(),
        wire: Default::default(),
    }
}

/// A typical exchange: `method host path` → `status` with a body of type `ct`.
fn exchange(
    id: u64,
    host: &str,
    method: &str,
    path: &str,
    status: u16,
    ct: &str,
    body: &[u8],
) -> ProxyExchange {
    let req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: t/{id}\r\n\r\n");
    let mut resp = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: {ct}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    resp.extend_from_slice(body);
    exchange_raw(id, Scheme::Https, host, req.as_bytes(), Some(&resp))
}

async fn mem() -> HistoryStore {
    HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap()
}

async fn insert(store: &HistoryStore, xs: Vec<ProxyExchange>) -> Vec<HistorySummary> {
    store
        .insert(xs.into_iter().map(NewEntry::from_exchange).collect())
        .await
        .unwrap()
}

/// Rolls a freshly-opened (v9, piece store) file back to v8: whole messages
/// in `blobs` keyed by their SHA-256, `messages` pointing at them by hash,
/// and the per-row head index (`entries_fts.heads`), as the v8 store wrote
/// them. Sets `user_version` to 8.
fn downgrade_to_v8(conn: &rusqlite::Connection) {
    use sha2::{Digest, Sha256};
    conn.execute_batch(
        "CREATE TABLE blobs (
             hash     BLOB    PRIMARY KEY,
             len      INTEGER NOT NULL,
             bytes    BLOB    NOT NULL,
             refcount INTEGER NOT NULL);
         CREATE TABLE messages_v8 (
             id        INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
             req_hash  BLOB    NOT NULL,
             resp_hash BLOB);
         CREATE VIRTUAL TABLE entries_fts_v8 USING fts5(url, host, heads, tokenize = 'trigram');",
    )
    .unwrap();
    type Stored = (i64, Vec<u8>, Option<Vec<u8>>, i64, Option<i64>);
    let rows: Vec<Stored> = conn
        .prepare(
            "SELECT m.id, m.req_recipe, m.resp_recipe, e.req_len, e.resp_len \
             FROM messages m JOIN entries e ON e.id = m.id ORDER BY m.id",
        )
        .unwrap()
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let put = |bytes: &[u8]| -> Vec<u8> {
        let hash = Sha256::digest(bytes).to_vec();
        conn.execute(
            "INSERT INTO blobs (hash, len, bytes, refcount) VALUES (?, ?, ?, 1) \
             ON CONFLICT(hash) DO UPDATE SET refcount = refcount + 1",
            rusqlite::params![hash, bytes.len() as i64, bytes],
        )
        .unwrap();
        hash
    };
    // The head text the v8 store indexed (`entry::head_text`).
    let head = |m: &HttpMessage| {
        let end = m.body_span().start.min(entry::HEAD_INDEX_BYTES);
        String::from_utf8_lossy(&m.as_bytes()[..end]).into_owned()
    };
    for (id, req, resp, req_len, resp_len) in rows {
        let request = piecestore::read_recipe(conn, &req, req_len as u64).unwrap();
        let response =
            resp.map(|r| piecestore::read_recipe(conn, &r, resp_len.unwrap_or(0) as u64).unwrap());
        let req_hash = put(&request);
        let resp_hash = response.as_deref().map(put);
        conn.execute(
            "INSERT INTO messages_v8 (id, req_hash, resp_hash) VALUES (?, ?, ?)",
            rusqlite::params![id, req_hash, resp_hash],
        )
        .unwrap();
        let mut heads = head(&HttpMessage::request(request));
        if let Some(response) = response {
            heads.push('\n');
            heads.push_str(&head(&HttpMessage::response(response)));
        }
        let (url, host): (String, String) = conn
            .query_row(
                "SELECT url, host FROM entries_fts WHERE rowid = ?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        conn.execute(
            "INSERT INTO entries_fts_v8 (rowid, url, host, heads) VALUES (?, ?, ?, ?)",
            rusqlite::params![id, url, host, heads],
        )
        .unwrap();
    }
    conn.execute_batch(
        "DROP TABLE messages;
         DROP TABLE pieces;
         DROP TABLE head_pieces;
         DROP TABLE head_fts;
         DROP TABLE entries_fts;
         ALTER TABLE messages_v8 RENAME TO messages;
         ALTER TABLE entries_fts_v8 RENAME TO entries_fts;
         CREATE INDEX messages_req_hash  ON messages(req_hash);
         CREATE INDEX messages_resp_hash ON messages(resp_hash);
         PRAGMA user_version = 8;",
    )
    .unwrap();
}

/// How often each piece is named by the stored recipes: `(head lines, body
/// pieces)`, by row id.
fn piece_uses(
    conn: &rusqlite::Connection,
) -> (
    std::collections::HashMap<i64, i64>,
    std::collections::HashMap<i64, i64>,
) {
    let mut head = std::collections::HashMap::new();
    let mut body = std::collections::HashMap::new();
    let mut stmt = conn
        .prepare("SELECT req_recipe, resp_recipe FROM messages")
        .unwrap();
    let rows = stmt
        .query_map([], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Option<Vec<u8>>>(1)?))
        })
        .unwrap();
    for row in rows {
        let (req, resp) = row.unwrap();
        for recipe in std::iter::once(req).chain(resp) {
            let (ids, heads) =
                crate::pieces::decode_recipe(&recipe, piecestore::MAX_RECIPE_PIECES).unwrap();
            for (at, id) in ids.into_iter().enumerate() {
                let uses = if at < heads { &mut head } else { &mut body };
                *uses.entry(id as i64).or_insert(0) += 1;
            }
        }
    }
    (head, body)
}

/// Asserts the piece store is internally consistent: every piece's stored
/// `refcount` equals the number of times the recipes name it, no piece is
/// kept without a reference (refcount ≤ 0), no recipe names a missing piece,
/// every head line has its index row and no other line has one, and each
/// piece's hash is the SHA-256 of its (unpacked) bytes.
fn assert_piece_integrity(conn: &rusqlite::Connection) {
    use sha2::{Digest, Sha256};
    let (mut head, mut body) = piece_uses(conn);
    for (table, uses) in [("head_pieces", &mut head), ("pieces", &mut body)] {
        let mut stmt = conn
            .prepare(&format!("SELECT id, refcount FROM {table}"))
            .unwrap();
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
            .unwrap();
        for row in rows {
            let (id, refcount) = row.unwrap();
            assert!(
                refcount >= 1,
                "no orphan piece is kept ({table} {id}: refcount {refcount})"
            );
            assert_eq!(
                Some(refcount),
                uses.remove(&id),
                "{table} {id}: refcount equals the real reference count"
            );
        }
        assert!(uses.is_empty(), "{table}: a recipe names a missing piece");
    }
    let lines: i64 = conn
        .query_row("SELECT count(*) FROM head_pieces", [], |r| r.get(0))
        .unwrap();
    let indexed: i64 = conn
        .query_row("SELECT count(*) FROM head_fts", [], |r| r.get(0))
        .unwrap();
    assert_eq!(lines, indexed, "one index row per head line");
    let mut stmt = conn.prepare("SELECT hash, bytes FROM head_pieces").unwrap();
    let rows = stmt
        .query_map([], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
        })
        .unwrap();
    for row in rows {
        let (hash, bytes) = row.unwrap();
        assert_eq!(hash, Sha256::digest(&bytes).to_vec(), "head line hash");
    }
    let mut stmt = conn
        .prepare("SELECT hash, codec, len, bytes FROM pieces")
        .unwrap();
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, u8>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Vec<u8>>(3)?,
            ))
        })
        .unwrap();
    for row in rows {
        let (hash, codec, len, bytes) = row.unwrap();
        let codec = piecestore::codec_of(i64::from(codec)).unwrap();
        let raw = crate::pieces::unpack_exact(&bytes, codec, len as usize).unwrap();
        assert_eq!(hash, Sha256::digest(&raw).to_vec(), "body piece hash");
    }
}

/// Rolls a freshly-opened file back to the pre-F1 schema: inline
/// `messages`, no `blobs`, no v2 columns. The caller then sets a lower
/// `user_version` so reopening replays the migrations under test (including
/// v7 and the piece store's v9) on a genuinely older file.
fn downgrade_before_v7(conn: &rusqlite::Connection) {
    downgrade_to_v8(conn);
    conn.execute_batch(
        "CREATE TABLE messages_old (
             id       INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
             request  BLOB NOT NULL,
             response BLOB);
         INSERT INTO messages_old
             SELECT m.id, rb.bytes, sb.bytes FROM messages m
             JOIN blobs rb ON rb.hash = m.req_hash
             LEFT JOIN blobs sb ON sb.hash = m.resp_hash;
         DROP TABLE messages;
         ALTER TABLE messages_old RENAME TO messages;
         DROP TABLE blobs;
         DROP INDEX entries_uuid;
         DROP INDEX entries_parent_id;
         DROP INDEX entries_origin;
         DROP INDEX entries_session;
         DROP INDEX entries_listener;
         ALTER TABLE entries DROP COLUMN uuid;
         ALTER TABLE entries DROP COLUMN parent_id;
         ALTER TABLE entries DROP COLUMN origin_ref;
         ALTER TABLE entries DROP COLUMN session_id;
         ALTER TABLE entries DROP COLUMN listener_port;",
    )
    .unwrap();
}

/// A varied fixture used by the filter / sort tests.
fn fixture() -> Vec<ProxyExchange> {
    vec![
        exchange(
            1,
            "a.example",
            "GET",
            "/",
            200,
            "text/html",
            b"<title>Home</title>",
        ),
        exchange(
            2,
            "b.example",
            "POST",
            "/login?next=/",
            302,
            "text/html",
            b"",
        ),
        exchange(
            3,
            "a.example",
            "GET",
            "/api/users",
            200,
            "application/json",
            b"{\"a\":1}",
        ),
        exchange(
            4,
            "C.example",
            "GET",
            "/logo.png",
            404,
            "image/png",
            b"\x89PNG\r\n\x1a\n",
        ),
        exchange(
            5,
            "a.example",
            "PUT",
            "/api/users/1?x=2",
            500,
            "application/json",
            b"{}",
        ),
        exchange(
            6,
            "b.example",
            "GET",
            "/style.css",
            200,
            "text/css",
            b"body{}",
        ),
        {
            let mut x = exchange_raw(
                7,
                Scheme::Http,
                "d.example",
                b"DELETE /admin HTTP/1.1\r\nHost: d.example\r\n\r\n",
                None,
            );
            x.outcome = ExchangeOutcome::RequestDropped;
            x.upstream_protocol = None;
            x
        },
    ]
}

async fn ids(store: &HistoryStore, q: HistoryQuery) -> Vec<i64> {
    let count = store.count(q.clone()).await.unwrap();
    let rows = store.query(q).await.unwrap();
    assert_eq!(
        count,
        rows.len() as u64,
        "count agrees with an unpaged query"
    );
    rows.iter().map(|r| r.id.0).collect()
}

#[tokio::test]
async fn round_trip_is_byte_exact_with_binary_and_invalid_utf8() {
    let store = mem().await;
    let request: &[u8] =
        b"POST /up\xffload?q=\xc3\x28 HTTP/1.1\r\nHost: bin.example\r\nX-Bad: \xfe\xff\r\nContent-Length: 6\r\n\r\n\x00\x01\xff\xfe\r\n";
    let mut response =
        b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\r\n".to_vec();
    response.extend((0..=255u8).cycle().take(4096));
    let mut x = exchange_raw(42, Scheme::Https, "bin.example", request, Some(&response));
    x.request_truncated = true;
    let added = insert(&store, vec![x]).await;
    assert_eq!(added.len(), 1);
    let id = added[0].id;

    let rec = store.get(id).await.unwrap().unwrap();
    assert_eq!(rec.request.as_bytes(), request);
    assert_eq!(rec.response.as_ref().unwrap().as_bytes(), &response[..]);
    assert_eq!(rec.summary, added[0], "insert summary equals the read-back");

    let s = &rec.summary;
    assert_eq!(s.source, ToolSource::Proxy);
    assert_eq!(s.exchange_id, Some(42));
    assert_eq!(s.started, t(42));
    assert_eq!(s.completed, Some(t(42) + Duration::from_millis(52)));
    assert_eq!(s.timings.connect, Some(Duration::from_micros(1500)));
    assert_eq!(s.timings.tls, None);
    assert_eq!(s.timings.ttfb, Some(Duration::from_millis(7)));
    assert_eq!(s.timings.total, Some(Duration::from_millis(52)));
    assert_eq!(s.client_addr, Some(client()));
    assert_eq!(s.scheme, Scheme::Https);
    assert_eq!((s.host.as_str(), s.port), ("bin.example", 443));
    assert_eq!(s.method, "POST");
    assert_eq!(s.url, "/up\u{fffd}load?q=\u{fffd}(");
    assert_eq!(s.http_version.as_deref(), Some("HTTP/1.1"));
    assert_eq!(s.status, Some(200));
    assert_eq!(s.request_len, request.len() as u64);
    assert_eq!(s.response_len, Some(response.len() as u64));
    assert_eq!(s.mime, Some(MimeKind::Binary));
    assert_eq!(s.media_type.as_deref(), Some("application/octet-stream"));
    assert!(s.tls && s.has_params && s.request_truncated && !s.response_truncated);
    assert!(!s.oversize);
    assert_eq!(s.outcome, HistoryOutcome::Completed);
    assert_eq!(store.get(HistoryId(9999)).await.unwrap(), None);
}

#[tokio::test]
async fn metadata_title_and_sniffed_mime() {
    let store = mem().await;
    // No Content-Type: the MIME comes from sniffing.
    let html = exchange_raw(
        1,
        Scheme::Http,
        "h.example",
        b"GET / HTTP/1.1\r\n\r\n",
        Some(b"HTTP/1.1 200 OK\r\n\r\n<!doctype html><html><head><title> Welcome  back </title>"),
    );
    let png = exchange_raw(
        2,
        Scheme::Http,
        "h.example",
        b"GET /i HTTP/1.1\r\n\r\n",
        Some(b"HTTP/1.1 200 OK\r\n\r\n\x89PNG\r\n\x1a\n\0\0\0\rIHDR"),
    );
    // Encoded HTML: no title is guessed from compressed bytes.
    let gz = exchange_raw(
        3,
        Scheme::Http,
        "h.example",
        b"GET /z HTTP/1.1\r\n\r\n",
        Some(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Encoding: gzip\r\n\r\n<title>x</title>"),
    );
    let rows = insert(&store, vec![html, png, gz]).await;
    assert_eq!(rows[0].title.as_deref(), Some("Welcome back"));
    assert_eq!(rows[0].mime, Some(MimeKind::Html));
    assert_eq!(rows[0].media_type, None);
    assert_eq!(rows[1].mime, Some(MimeKind::Image));
    assert_eq!(rows[1].title, None);
    assert_eq!(rows[2].title, None);
    assert!(!rows[0].tls);
    assert_eq!(rows[0].origin(), "http://h.example");
}

#[tokio::test]
async fn oversize_flag_follows_inline_limit() {
    let store = HistoryStore::open_in_memory(StoreOptions {
        inline_body_limit: 100,
        ..StoreOptions::default()
    })
    .await
    .unwrap();
    let big = exchange(1, "h", "GET", "/", 200, "text/plain", &[b'x'; 200]);
    let small = exchange(2, "h", "GET", "/", 200, "text/plain", b"x");
    let rows = insert(&store, vec![big.clone(), small]).await;
    assert!(rows[0].oversize);
    assert!(!rows[1].oversize);
    let rec = store.get(rows[0].id).await.unwrap().unwrap();
    assert_eq!(
        rec.response.unwrap().as_bytes(),
        big.response.unwrap().as_bytes(),
        "oversize bodies are still stored inline"
    );
}

/// Playtest B8: a view's hide list. Classes read the stored kind, the media
/// type (SVG is an image, though its kind is XML) and the request path
/// (`.map`, query string ignored); scripts, HTML and JSON are not in the
/// default set, a row without a response is kept, and other filters compose.
#[tokio::test]
async fn the_hide_set_drops_its_classes_and_nothing_else() {
    let store = mem().await;
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
    let rows = vec![
        exchange(1, "h", "GET", "/", 200, "text/html", b"<html></html>"),
        exchange(2, "h", "GET", "/api", 200, "application/json", b"{}"),
        exchange(3, "h", "GET", "/app.js", 200, "text/javascript", b"x()"),
        exchange(4, "h", "GET", "/a.png", 200, "image/png", png),
        exchange(5, "h", "GET", "/logo.svg", 200, "image/svg+xml", svg),
        exchange(6, "h", "GET", "/s.css", 200, "text/css", b"a{}"),
        exchange(7, "h", "GET", "/f.woff2", 200, "font/woff2", b"wOF2"),
        exchange(8, "h", "GET", "/v.mp4", 200, "video/mp4", b"\0\0\0"),
        exchange(9, "h", "GET", "/a.ogg", 200, "audio/ogg", b"OggS"),
        exchange(
            10,
            "h",
            "GET",
            "/app.js.map?v=3",
            200,
            "application/json",
            b"{}",
        ),
        exchange(11, "h", "GET", "/s.css.MAP", 200, "text/plain", b"{}"),
        // `.map` in the query or in the middle of the path is not a map.
        exchange(12, "h", "GET", "/find?file=x.map", 200, "text/html", b"<p>"),
        exchange(
            13,
            "h",
            "GET",
            "/x.map/list",
            200,
            "application/json",
            b"[]",
        ),
    ];
    // No response: kept, whatever the path says.
    let pending = NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, "h", 443),
        HttpMessage::request(&b"GET /pending.png HTTP/1.1\r\n\r\n"[..]),
        None,
    );
    insert(&store, rows).await;
    store.insert(vec![pending]).await.unwrap();
    let hide = |h: HideSet| HistoryQuery {
        hide: h,
        ..HistoryQuery::default()
    };
    assert_eq!(ids(&store, hide(HideSet::NONE)).await.len(), 14);
    assert_eq!(
        ids(&store, hide(HideSet::DEFAULT)).await,
        vec![1, 2, 3, 12, 13, 14],
        "images incl. SVG, media, CSS, fonts and source maps go; scripts stay"
    );
    assert!(!HideSet::DEFAULT.contains(HideClass::Script));
    // The rule over a summary agrees with the SQL, row by row.
    let all = store.query(HistoryQuery::default()).await.unwrap();
    for set in [
        HideSet::DEFAULT,
        HideSet::of(HideClass::ALL),
        HideSet::of([HideClass::Image]),
    ] {
        let kept: Vec<i64> = all
            .iter()
            .filter(|r| !set.hides(r))
            .map(|r| r.id.0)
            .collect();
        assert_eq!(ids(&store, hide(set)).await, kept, "{set:?}");
    }
    assert_eq!(
        ids(&store, hide(HideSet::of([HideClass::Script]))).await,
        vec![1, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]
    );
    assert_eq!(
        ids(&store, hide(HideSet::of([HideClass::SourceMap]))).await,
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 13, 14]
    );
    // It composes: the JSON kind filter still finds only the visible JSON.
    let json = HistoryQuery {
        mime: vec![MimeKind::Json],
        hide: HideSet::DEFAULT,
        ..HistoryQuery::default()
    };
    assert_eq!(ids(&store, json).await, vec![2, 13]);
    // Names round-trip.
    for c in HideClass::ALL {
        assert_eq!(HideClass::parse(c.as_str()), Some(c));
    }
    assert_eq!(HideClass::parse("Image"), None);
    assert!(HideSet::of([]).is_empty());
}

/// Playtest B8 review: the path ends at whichever of `?` and `#` comes
/// first, in the SQL and in [`HideSet::hides`] alike (`a.map#x?y` is a
/// map; `a#x.map` and `a?b#c.map` are not).
#[tokio::test]
async fn the_source_map_path_ends_at_the_first_of_query_and_fragment() {
    let store = mem().await;
    let json = "application/json";
    let rows = vec![
        exchange(1, "h", "GET", "/a.map#x?y", 200, json, b"{}"),
        exchange(2, "h", "GET", "/a.map?x#y", 200, json, b"{}"),
        exchange(3, "h", "GET", "/a#x.map", 200, json, b"{}"),
        exchange(4, "h", "GET", "/a?b#c.map", 200, json, b"{}"),
        exchange(5, "h", "GET", "/a#b?c.map", 200, json, b"{}"),
        exchange(6, "h", "GET", "/b.map#frag", 200, json, b"{}"),
    ];
    insert(&store, rows).await;
    let set = HideSet::of([HideClass::SourceMap]);
    let q = HistoryQuery {
        hide: set,
        ..HistoryQuery::default()
    };
    let all = store.query(HistoryQuery::default()).await.unwrap();
    assert_eq!(all.len(), 6);
    let kept: Vec<i64> = all
        .iter()
        .filter(|r| !set.hides(r))
        .map(|r| r.id.0)
        .collect();
    assert_eq!(kept, vec![3, 4, 5]);
    assert_eq!(ids(&store, q).await, kept);
}

#[tokio::test]
async fn every_filter() {
    let store = mem().await;
    insert(&store, fixture()).await;
    let q = HistoryQuery::default;

    assert_eq!(ids(&store, q()).await, vec![1, 2, 3, 4, 5, 6, 7]);
    let host = |h: &str| HistoryQuery {
        host: Some(h.into()),
        ..q()
    };
    assert_eq!(ids(&store, host("a.example")).await, vec![1, 3, 5]);
    assert_eq!(
        ids(&store, host("c.EXAMPLE")).await,
        vec![4],
        "host is case-insensitive"
    );
    let method = |m: &str| HistoryQuery {
        method: Some(m.into()),
        ..q()
    };
    assert_eq!(ids(&store, method("GET")).await, vec![1, 3, 4, 6]);
    assert_eq!(ids(&store, method("get")).await, Vec::<i64>::new());
    let status = |r: Vec<std::ops::RangeInclusive<u16>>| HistoryQuery { status: r, ..q() };
    assert_eq!(ids(&store, status(vec![200..=299])).await, vec![1, 3, 6]);
    assert_eq!(
        ids(&store, status(vec![300..=399, 500..=599])).await,
        vec![2, 5]
    );
    let mime = |m: Vec<MimeKind>| HistoryQuery { mime: m, ..q() };
    assert_eq!(ids(&store, mime(vec![MimeKind::Json])).await, vec![3, 5]);
    assert_eq!(
        ids(&store, mime(vec![MimeKind::Image, MimeKind::Css])).await,
        vec![4, 6]
    );
    assert_eq!(ids(&store, mime(vec![MimeKind::Empty])).await, vec![2]);
    let params = HistoryQuery {
        has_params: true,
        ..q()
    };
    assert_eq!(ids(&store, params).await, vec![2, 5]);

    // Sources: add a recast row.
    let mut rep = NewEntry::new(
        ToolSource::Recast,
        Target::new(Scheme::Https, "a.example", 443),
        HttpMessage::request(&b"GET /r HTTP/1.1\r\n\r\n"[..]),
        None,
    );
    rep.started = t(100);
    let tool = NewEntry {
        source: ToolSource::Tool("ffuf".into()),
        ..rep.clone()
    };
    store.insert(vec![rep, tool]).await.unwrap();
    let src = |s: Vec<ToolSource>| HistoryQuery { sources: s, ..q() };
    assert_eq!(ids(&store, src(vec![ToolSource::Recast])).await, vec![8]);
    assert_eq!(
        ids(&store, src(vec![ToolSource::Tool("ffuf".into())])).await,
        vec![9]
    );
    assert_eq!(ids(&store, src(vec![ToolSource::Proxy])).await.len(), 7);
    assert_eq!(
        ids(&store, src(vec![ToolSource::Ritual])).await,
        Vec::<i64>::new()
    );

    // Excluding kinds keeps rows without a response (8 and 9 have none).
    let without = |m: Vec<MimeKind>| HistoryQuery {
        exclude_mime: m,
        ..q()
    };
    let kept = ids(&store, without(vec![MimeKind::Image, MimeKind::Css])).await;
    assert!(!kept.contains(&4) && !kept.contains(&6), "{kept:?}");
    assert!(kept.contains(&8) && kept.contains(&9), "{kept:?}");
    assert_eq!(kept.len(), 9 - 2);

    // Highlight.
    store
        .set_highlight(HistoryId(3), Some(Highlight::Red))
        .await
        .unwrap();
    store
        .set_highlight(HistoryId(5), Some(Highlight::Blue))
        .await
        .unwrap();
    let hl = HistoryQuery {
        highlights: vec![Highlight::Red],
        ..q()
    };
    assert_eq!(ids(&store, hl).await, vec![3]);

    // in_scope_only keeps every row until a scope is attached.
    let scoped = HistoryQuery {
        in_scope_only: true,
        ..q()
    };
    assert_eq!(ids(&store, scoped).await.len(), 9);

    // U8 (QA-2209): `also_hosts` widens `host` to any of them.
    let only = |h: &str| HistoryQuery {
        host: Some(h.into()),
        ..q()
    };
    let n_a = ids(&store, only("a.example")).await.len();
    let n_b = ids(&store, only("b.example")).await.len();
    assert!(n_a > 0 && n_b > 0);
    let either = HistoryQuery {
        host: Some("A.example".into()),
        also_hosts: vec!["b.example".into()],
        ..q()
    };
    assert_eq!(ids(&store, either).await.len(), n_a + n_b);

    // Combined filters AND together.
    let combined = HistoryQuery {
        host: Some("a.example".into()),
        method: Some("GET".into()),
        status: vec![200..=200],
        mime: vec![MimeKind::Json],
        ..q()
    };
    assert_eq!(ids(&store, combined).await, vec![3]);
}

#[tokio::test]
async fn every_sort_matches_a_reference_sort() {
    let store = mem().await;
    insert(&store, fixture()).await;
    let all = store.query(HistoryQuery::default()).await.unwrap();
    let columns = [
        SortColumn::Id,
        SortColumn::Started,
        SortColumn::Host,
        SortColumn::Method,
        SortColumn::Url,
        SortColumn::Status,
        SortColumn::RequestLen,
        SortColumn::ResponseLen,
        SortColumn::Mime,
        SortColumn::Title,
        SortColumn::Source,
        SortColumn::Duration,
    ];
    for column in columns {
        for dir in [SortDir::Asc, SortDir::Desc] {
            let got: Vec<i64> = store
                .query(HistoryQuery {
                    sort: (column, dir),
                    ..HistoryQuery::default()
                })
                .await
                .unwrap()
                .iter()
                .map(|r| r.id.0)
                .collect();
            let mut want = all.clone();
            want.sort_by(|a, b| {
                let ka = HistoryCursor::after(a, column);
                let kb = HistoryCursor::after(b, column);
                let ord = cmp_key(&ka.key, &kb.key).then(a.id.cmp(&b.id));
                match dir {
                    SortDir::Asc => ord,
                    SortDir::Desc => ord.reverse(),
                }
            });
            let want: Vec<i64> = want.iter().map(|r| r.id.0).collect();
            assert_eq!(got, want, "{column:?} {dir:?}");
        }
    }
    // Spot-check semantics, not just self-consistency.
    let by_status: Vec<Option<u16>> = store
        .query(HistoryQuery {
            sort: (SortColumn::Status, SortDir::Desc),
            ..HistoryQuery::default()
        })
        .await
        .unwrap()
        .iter()
        .map(|r| r.status)
        .collect();
    assert_eq!(
        by_status,
        vec![
            Some(500),
            Some(404),
            Some(302),
            Some(200),
            Some(200),
            Some(200),
            None
        ]
    );
}

fn cmp_key(a: &CursorKey, b: &CursorKey) -> std::cmp::Ordering {
    match (a, b) {
        (CursorKey::Int(x), CursorKey::Int(y)) => x.cmp(y),
        (CursorKey::Text(x), CursorKey::Text(y)) => x.as_bytes().cmp(y.as_bytes()),
        (CursorKey::Int(_), CursorKey::Text(_)) => std::cmp::Ordering::Less,
        (CursorKey::Text(_), CursorKey::Int(_)) => std::cmp::Ordering::Greater,
    }
}

#[tokio::test]
async fn offset_and_limit() {
    let store = mem().await;
    insert(&store, fixture()).await;
    let page = store
        .query(HistoryQuery {
            offset: 2,
            limit: 3,
            ..HistoryQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(
        page.iter().map(|r| r.id.0).collect::<Vec<_>>(),
        vec![3, 4, 5]
    );
    let none = store
        .query(HistoryQuery {
            limit: 0,
            ..HistoryQuery::default()
        })
        .await
        .unwrap();
    assert!(none.is_empty());
}

/// Pages through the history with a cursor while other rows keep arriving:
/// every original row is seen exactly once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn keyset_pagination_is_stable_under_concurrent_inserts() {
    let store = mem().await;
    let hosts = ["m.example", "a.example", "z.example", "k.example"];
    let initial: Vec<ProxyExchange> = (1..=120)
        .map(|i| {
            exchange(
                i,
                hosts[(i % 4) as usize],
                "GET",
                &format!("/p/{i}"),
                200 + (i % 3) as u16,
                "text/plain",
                b"x",
            )
        })
        .collect();
    let original: HashSet<i64> = insert(&store, initial)
        .await
        .iter()
        .map(|r| r.id.0)
        .collect();

    for sort in [
        (SortColumn::Id, SortDir::Desc),
        (SortColumn::Id, SortDir::Asc),
        (SortColumn::Host, SortDir::Asc),
        (SortColumn::Status, SortDir::Desc),
        (SortColumn::Url, SortDir::Asc),
    ] {
        let writer = store.clone();
        let feeder = tokio::spawn(async move {
            for i in 0..20u64 {
                let x = exchange(
                    1000 + i,
                    hosts[(i % 4) as usize],
                    "GET",
                    "/new",
                    201,
                    "text/plain",
                    b"y",
                );
                writer
                    .insert(vec![NewEntry::from_exchange(x)])
                    .await
                    .unwrap();
                tokio::task::yield_now().await;
            }
        });
        let mut seen = Vec::new();
        let mut after = None;
        loop {
            let page = store
                .query(HistoryQuery {
                    sort,
                    after: after.clone(),
                    limit: 17,
                    ..HistoryQuery::default()
                })
                .await
                .unwrap();
            let Some(last) = page.last() else { break };
            after = Some(HistoryCursor::after(last, sort.0));
            seen.extend(page.iter().map(|r| r.id.0));
            // Interleave with the feeder.
            tokio::task::yield_now().await;
        }
        feeder.await.unwrap();
        let unique: HashSet<i64> = seen.iter().copied().collect();
        assert_eq!(unique.len(), seen.len(), "{sort:?}: no row seen twice");
        assert!(
            original.is_subset(&unique),
            "{sort:?}: every original row seen"
        );
    }
}

/// `tally` pairs the row count with the highest id ever assigned, which
/// survives deletes and clears (QA W1: exact recount after a lagged feed).
#[tokio::test]
async fn tally_counts_rows_and_keeps_the_highest_id_across_deletes() {
    let store = mem().await;
    assert_eq!(store.tally().await.unwrap(), (0, None));
    let n = insert(&store, fixture()).await.len() as u64;
    let top = HistoryId(i64::try_from(n).unwrap());
    assert_eq!(store.tally().await.unwrap(), (n, Some(top)));
    store.delete(vec![top]).await.unwrap();
    assert_eq!(store.tally().await.unwrap(), (n - 1, Some(top)));
    store.clear().await.unwrap();
    assert_eq!(store.tally().await.unwrap(), (0, Some(top)));
}

/// `tally_matching` (B7 review findings 1 and 2): a filtered count with the
/// highest id seen and the position of a row, for every sort and both
/// directions, agrees with a full query.
#[tokio::test]
async fn tally_matching_counts_and_finds_a_row_in_every_sort() {
    let store = mem().await;
    let empty = store
        .tally_matching(HistoryQuery::default(), None)
        .await
        .unwrap();
    assert_eq!(empty, HistoryTally::default());
    let all = insert(&store, fixture()).await;
    let sorts = [
        SortColumn::Id,
        SortColumn::Host,
        SortColumn::Status,
        SortColumn::ResponseLen,
        SortColumn::Title,
        SortColumn::Started,
    ];
    let filters = [
        HistoryQuery::default(),
        HistoryQuery {
            status: vec![200..=299],
            ..HistoryQuery::default()
        },
        // The scan path (a needle shorter than a trigram) and FTS.
        HistoryQuery {
            text: Some("ap".into()),
            ..HistoryQuery::default()
        },
        HistoryQuery {
            text: Some("a.example".into()),
            status: vec![200..=599],
            ..HistoryQuery::default()
        },
    ];
    for f in &filters {
        for col in sorts {
            for dir in [SortDir::Asc, SortDir::Desc] {
                let q = HistoryQuery {
                    sort: (col, dir),
                    ..f.clone()
                };
                let order = ids(&store, q.clone()).await;
                for row in &all {
                    let t = store
                        .tally_matching(q.clone(), Some(HistoryCursor::after(row, col)))
                        .await
                        .unwrap();
                    assert_eq!(t.matched, order.len() as u64);
                    assert_eq!(t.total, all.len() as u64);
                    assert_eq!(t.last_id, Some(HistoryId(7)));
                    let want = order.iter().position(|i| *i == row.id.0);
                    assert_eq!(
                        t.position,
                        want.map(|p| p as u64),
                        "{col:?} {dir:?} #{}",
                        row.id
                    );
                    // A page carries the same tally (B7 re-review).
                    let (page, pt) = store
                        .query_seq(
                            HistoryQuery {
                                limit: 2,
                                ..q.clone()
                            },
                            Some(HistoryCursor::after(row, col)),
                        )
                        .await
                        .unwrap();
                    assert_eq!(pt, t, "{col:?} {dir:?} #{}: page tally", row.id);
                    let head: Vec<i64> = page.iter().map(|r| r.id.0).collect();
                    assert_eq!(head, order.iter().take(2).copied().collect::<Vec<_>>());
                }
            }
        }
    }
    // Pages carry the same tally, from their own snapshot.
    let (page, t) = store
        .query_seq(
            HistoryQuery {
                limit: 2,
                ..HistoryQuery::default()
            },
            Some(HistoryCursor::after(&all[3], SortColumn::Id)),
        )
        .await
        .unwrap();
    assert_eq!(page.len(), 2);
    assert_eq!(
        t,
        HistoryTally {
            matched: 7,
            total: 7,
            last_id: Some(HistoryId(7)),
            position: Some(3),
        }
    );
    // A deleted row has no position; the highest id stays.
    store.delete(vec![HistoryId(7)]).await.unwrap();
    let t = store
        .tally_matching(
            HistoryQuery::default(),
            Some(HistoryCursor::after(&all[6], SortColumn::Id)),
        )
        .await
        .unwrap();
    assert_eq!(
        (t.matched, t.position, t.last_id),
        (6, None, Some(HistoryId(7)))
    );
    // A cursor for another column is refused, as for pages.
    assert!(store
        .tally_matching(
            HistoryQuery::default(),
            Some(HistoryCursor::after(&all[0], SortColumn::Host)),
        )
        .await
        .is_err());
}

#[tokio::test]
async fn cursor_survives_deleting_its_row() {
    let store = mem().await;
    insert(&store, fixture()).await;
    let first = store
        .query(HistoryQuery {
            limit: 3,
            ..HistoryQuery::default()
        })
        .await
        .unwrap();
    let cursor = HistoryCursor::after(first.last().unwrap(), SortColumn::Id);
    store.delete(vec![HistoryId(3)]).await.unwrap();
    let rest: Vec<i64> = store
        .query(HistoryQuery {
            after: Some(cursor),
            ..HistoryQuery::default()
        })
        .await
        .unwrap()
        .iter()
        .map(|r| r.id.0)
        .collect();
    assert_eq!(rest, vec![4, 5, 6, 7]);
}

#[tokio::test]
async fn text_search() {
    let store = mem().await;
    let mut xs = fixture();
    xs.push(exchange_raw(
        8,
        Scheme::Https,
        "e.example",
        b"GET /administrator HTTP/1.1\r\nHost: e.example\r\nCookie: SessionID=Abc\"Def\r\n\r\n",
        Some(b"HTTP/1.1 200 OK\r\nX-Secret: \xff\xfe\r\n\r\nbody has needle-\xe2\x98\x83 and \x00BINARY\xff"),
    ));
    insert(&store, xs).await;
    let text = |s: &str, bodies: bool| HistoryQuery {
        text: Some(s.into()),
        search_bodies: bodies,
        ..HistoryQuery::default()
    };
    // URL substring (not word) match.
    assert_eq!(ids(&store, text("/admin", false)).await, vec![7, 8]);
    assert_eq!(ids(&store, text("dministr", false)).await, vec![8]);
    // Host.
    assert_eq!(ids(&store, text("c.exa", false)).await, vec![4]);
    // Header values, case-insensitive, with FTS syntax characters.
    assert_eq!(
        ids(&store, text("sessionid=abc\"def", false)).await,
        vec![8]
    );
    assert_eq!(
        ids(&store, text("application/JSON", false)).await,
        vec![3, 5]
    );
    assert_eq!(ids(&store, text("x OR y*", false)).await, Vec::<i64>::new());
    // Short needles fall back to a scan.
    assert_eq!(ids(&store, text("t/", false)).await.len(), 6);
    assert_eq!(ids(&store, text("PU", false)).await, vec![5]);
    // Bodies only behind the flag; binary and non-ASCII bodies searchable.
    assert_eq!(
        ids(&store, text("needle-☃", false)).await,
        Vec::<i64>::new()
    );
    assert_eq!(ids(&store, text("needle-☃", true)).await, vec![8]);
    assert_eq!(ids(&store, text("binary", true)).await, vec![8]);
    assert_eq!(ids(&store, text("Home", true)).await, vec![1]);
    // Empty text matches everything.
    assert_eq!(ids(&store, text("", false)).await.len(), 8);
    // Combined with a filter.
    let q = HistoryQuery {
        method: Some("GET".into()),
        ..text("/admin", false)
    };
    assert_eq!(ids(&store, q).await, vec![8]);
}

#[tokio::test]
async fn annotations_and_events() {
    let store = mem().await;
    let mut events = store.subscribe();
    let rows = insert(&store, fixture()).await;
    for r in &rows {
        assert_eq!(
            events.recv().await.unwrap(),
            HistoryEvent::Added(Box::new(r.clone()))
        );
    }
    let id = rows[1].id;

    assert!(store
        .set_comment(id, Some("check CSRF".into()))
        .await
        .unwrap());
    assert_eq!(events.recv().await.unwrap(), HistoryEvent::Updated(id));
    assert!(store
        .set_highlight(id, Some(Highlight::Yellow))
        .await
        .unwrap());
    assert_eq!(events.recv().await.unwrap(), HistoryEvent::Updated(id));
    let s = store.get(id).await.unwrap().unwrap().summary;
    assert_eq!(s.comment.as_deref(), Some("check CSRF"));
    assert_eq!(s.highlight, Some(Highlight::Yellow));

    assert!(store.set_comment(id, Some(String::new())).await.unwrap());
    assert!(store.set_highlight(id, None).await.unwrap());
    let s = store.get(id).await.unwrap().unwrap().summary;
    assert_eq!((s.comment, s.highlight), (None, None));
    assert!(!store
        .set_comment(HistoryId(999), Some("x".into()))
        .await
        .unwrap());
    assert!(!store
        .set_highlight(HistoryId(999), Some(Highlight::Red))
        .await
        .unwrap());
    while let Ok(ev) = events.try_recv() {
        assert_eq!(ev, HistoryEvent::Updated(id));
    }

    assert_eq!(
        store
            .delete(vec![HistoryId(1), HistoryId(4), HistoryId(999)])
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        events.recv().await.unwrap(),
        HistoryEvent::Deleted(vec![HistoryId(1), HistoryId(4)])
    );
    assert_eq!(store.get(HistoryId(1)).await.unwrap(), None);
    assert_eq!(store.len().await.unwrap(), 5);
    // Deleted rows are gone from the search index too.
    let q = HistoryQuery {
        text: Some("logo.png".into()),
        ..HistoryQuery::default()
    };
    assert_eq!(store.count(q).await.unwrap(), 0);

    assert_eq!(store.clear().await.unwrap(), 5);
    assert_eq!(events.recv().await.unwrap(), HistoryEvent::Cleared);
    assert!(store.is_empty().await.unwrap());
    // Ids are never reused.
    let again = insert(&store, fixture()).await;
    assert_eq!(again[0].id, HistoryId(8));
}

#[tokio::test]
async fn migrates_empty_file_and_reopens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    {
        let store = HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
        assert_eq!(store.path(), Some(path.as_path()));
        insert(&store, fixture()).await;
        store
            .set_comment(HistoryId(2), Some("keep".into()))
            .await
            .unwrap();
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let v: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, schema::SCHEMA_VERSION);
        let app: i32 = conn
            .pragma_query_value(None, "application_id", |r| r.get(0))
            .unwrap();
        assert_eq!(app, schema::APPLICATION_ID);
        // The hexe-native tag, not the retired pre-rename one.
        assert_eq!(&app.to_be_bytes(), b"hxhi");
        let mode: String = conn
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
    }
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    assert_eq!(store.len().await.unwrap(), 7);
    let rec = store.get(HistoryId(2)).await.unwrap().unwrap();
    assert_eq!(rec.summary.comment.as_deref(), Some("keep"));
    assert_eq!(rec.request.as_bytes(), fixture()[1].request.as_bytes());
    let text = HistoryQuery {
        text: Some("login".into()),
        ..HistoryQuery::default()
    };
    assert_eq!(store.count(text).await.unwrap(), 1);
}

/// A v1 history file (before B5's WebSocket tables) opens, keeps its rows,
/// and gains the v2 tables with working cascade deletes.
#[tokio::test]
async fn migrates_v1_file_to_v2_keeping_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v1.db");
    {
        let store = HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
        insert(&store, fixture()).await;
    }
    {
        // Turn it back into a v1 file: no WebSocket tables, no F1 schema,
        // version 1.
        let conn = rusqlite::Connection::open(&path).unwrap();
        downgrade_before_v7(&conn);
        conn.execute_batch(
            "DROP INDEX websocket_entry; DROP TABLE websocket; DROP TABLE ws_connections;",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
    }
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    assert_eq!(store.len().await.unwrap(), 7);
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let v: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, schema::SCHEMA_VERSION);
    }
    // The new tables work against old rows, and deleting the row cascades.
    let msg = crate::websocket::WsMessage {
        exchange: ExchangeId(1),
        seq: 0,
        direction: crate::websocket::WsDirection::ToServer,
        time: t(5),
        opcode: crate::websocket::Opcode::Text,
        wire_len: 2,
        raw: bytes::Bytes::from_static(b"\x81\x02hi"),
        payload: bytes::Bytes::from_static(b"hi"),
        compressed: false,
        decoded: false,
        truncated: false,
        edited: false,
        dropped: false,
        original: None,
        note: None,
        charge: crate::websocket::WsCharge::none(),
    };
    let stored = store
        .ws_insert(vec![NewWsMessage {
            entry: HistoryId(1),
            url: "ws://a/".into(),
            message: msg,
        }])
        .await
        .unwrap();
    assert_eq!(stored.len(), 1);
    store.delete(vec![HistoryId(1)]).await.unwrap();
    assert!(store.ws_get(stored[0].id).await.unwrap().is_none());
    assert!(store.ws_connection(HistoryId(1)).await.unwrap().is_none());
}

/// A v2 file with rows tagged `repeater` (before the Repeater → Recast
/// rename) opens with them retagged `recast`, so a Recast source filter
/// finds them.
#[tokio::test]
async fn migrates_old_repeater_rows_to_recast() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v2.db");
    {
        let store = HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
        insert(&store, fixture()).await;
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        downgrade_before_v7(&conn);
        conn.execute_batch("UPDATE entries SET source = 'repeater' WHERE id IN (2, 3);")
            .unwrap();
        conn.pragma_update(None, "user_version", 2).unwrap();
    }
    assert_eq!(ToolSource::from_db("repeater"), ToolSource::Recast);
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let recast = HistoryQuery {
        sources: vec![ToolSource::Recast],
        ..HistoryQuery::default()
    };
    assert_eq!(store.count(recast).await.unwrap(), 2);
    let rec = store.get(HistoryId(2)).await.unwrap().unwrap();
    assert_eq!(rec.summary.source, ToolSource::Recast);
    let conn = rusqlite::Connection::open(&path).unwrap();
    let old: i64 = conn
        .query_row(
            "SELECT count(*) FROM entries WHERE source = 'repeater'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(old, 0);
    assert_eq!(ToolSource::Recast.as_db(), "recast");
}

/// A v3 file with rows tagged `intruder` (before the Intruder → Ritual
/// rename) opens with them retagged `ritual`; a v2 file with both old tags
/// gets both migrations.
#[tokio::test]
async fn migrates_old_intruder_rows_to_ritual() {
    let dir = tempfile::tempdir().unwrap();
    for (version, sql) in [
        (
            3,
            "UPDATE entries SET source = 'intruder' WHERE id IN (2, 3);",
        ),
        (
            2,
            "UPDATE entries SET source = 'intruder' WHERE id IN (2, 3);
             UPDATE entries SET source = 'repeater' WHERE id = 4;",
        ),
    ] {
        let path = dir.path().join(format!("v{version}.db"));
        {
            let store = HistoryStore::open(&path, StoreOptions::default())
                .await
                .unwrap();
            insert(&store, fixture()).await;
        }
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            downgrade_before_v7(&conn);
            conn.execute_batch(sql).unwrap();
            conn.pragma_update(None, "user_version", version).unwrap();
        }
        let store = HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
        let ritual = HistoryQuery {
            sources: vec![ToolSource::Ritual],
            ..HistoryQuery::default()
        };
        assert_eq!(store.count(ritual).await.unwrap(), 2, "v{version}");
        let rec = store.get(HistoryId(3)).await.unwrap().unwrap();
        assert_eq!(rec.summary.source, ToolSource::Ritual);
        let conn = rusqlite::Connection::open(&path).unwrap();
        let old: i64 = conn
            .query_row(
                "SELECT count(*) FROM entries WHERE source IN ('intruder', 'repeater')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(old, 0, "v{version}");
    }
    assert_eq!(ToolSource::from_db("intruder"), ToolSource::Ritual);
    assert_eq!(ToolSource::Ritual.as_db(), "ritual");
}

#[tokio::test]
async fn refuses_newer_schema_and_foreign_databases() {
    let dir = tempfile::tempdir().unwrap();
    let newer = dir.path().join("newer.db");
    drop(
        HistoryStore::open(&newer, StoreOptions::default())
            .await
            .unwrap(),
    );
    rusqlite::Connection::open(&newer)
        .unwrap()
        .pragma_update(None, "user_version", 99)
        .unwrap();
    let err = HistoryStore::open(&newer, StoreOptions::default())
        .await
        .unwrap_err();
    assert!(
        matches!(err, HistoryError::SchemaTooNew { found: 99, supported } if supported == schema::SCHEMA_VERSION),
        "{err:?}"
    );

    let foreign = dir.path().join("foreign.db");
    rusqlite::Connection::open(&foreign)
        .unwrap()
        .execute_batch("CREATE TABLE notes (x TEXT); INSERT INTO notes VALUES ('mine');")
        .unwrap();
    let err = HistoryStore::open(&foreign, StoreOptions::default())
        .await
        .unwrap_err();
    assert!(matches!(err, HistoryError::ForeignDatabase(0)), "{err:?}");
    // Untouched.
    let n: i64 = rusqlite::Connection::open(&foreign)
        .unwrap()
        .query_row("SELECT count(*) FROM notes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1);

    let other_app = dir.path().join("other.db");
    rusqlite::Connection::open(&other_app)
        .unwrap()
        .pragma_update(None, "application_id", 1234)
        .unwrap();
    let err = HistoryStore::open(&other_app, StoreOptions::default())
        .await
        .unwrap_err();
    assert!(
        matches!(err, HistoryError::ForeignDatabase(1234)),
        "{err:?}"
    );
}

#[tokio::test]
async fn corrupt_and_unopenable_files_give_typed_errors() {
    let dir = tempfile::tempdir().unwrap();
    let garbage = dir.path().join("garbage.db");
    std::fs::write(&garbage, vec![0xA5u8; 8192]).unwrap();
    let err = HistoryStore::open(&garbage, StoreOptions::default())
        .await
        .unwrap_err();
    assert!(matches!(err, HistoryError::Corrupt(_)), "{err:?}");

    // A valid header with trashed pages.
    let damaged = dir.path().join("damaged.db");
    drop(
        HistoryStore::open(&damaged, StoreOptions::default())
            .await
            .unwrap(),
    );
    let mut bytes = std::fs::read(&damaged).unwrap();
    for b in bytes.iter_mut().skip(100) {
        *b = 0xEE;
    }
    std::fs::write(&damaged, bytes).unwrap();
    let err = HistoryStore::open(&damaged, StoreOptions::default())
        .await
        .unwrap_err();
    assert!(matches!(err, HistoryError::Corrupt(_)), "{err:?}");

    // A directory where the file should be.
    let err = HistoryStore::open(dir.path(), StoreOptions::default())
        .await
        .unwrap_err();
    assert!(matches!(err, HistoryError::NotAFile(_)), "{err:?}");
    let missing_parent = dir.path().join("no/such/dir/h.db");
    let err = HistoryStore::open(&missing_parent, StoreOptions::default())
        .await
        .unwrap_err();
    assert!(matches!(err, HistoryError::Open { .. }), "{err:?}");
}

fn quick() -> StoreOptions {
    StoreOptions {
        busy_timeout: Duration::from_millis(50),
        ..StoreOptions::default()
    }
}

#[tokio::test]
async fn locked_database_gives_typed_errors() {
    let dir = tempfile::tempdir().unwrap();

    // Locked before hexe ever opened it (rollback journal, exclusive lock).
    let path = dir.path().join("locked.db");
    let other = rusqlite::Connection::open(&path).unwrap();
    other
        .execute_batch("BEGIN EXCLUSIVE; CREATE TABLE IF NOT EXISTS t (x);")
        .unwrap();
    let err = HistoryStore::open(&path, quick()).await.unwrap_err();
    assert!(err.is_locked(), "{err:?}");
    drop(other);

    // Locked by another writer after opening.
    let path = dir.path().join("busy.db");
    let store = HistoryStore::open(&path, quick()).await.unwrap();
    let other = rusqlite::Connection::open(&path).unwrap();
    other.execute_batch("BEGIN EXCLUSIVE;").unwrap();
    let x = NewEntry::from_exchange(fixture().remove(0));
    let err = store.insert(vec![x.clone()]).await.unwrap_err();
    assert!(err.is_locked(), "{err:?}");
    other.execute_batch("ROLLBACK;").unwrap();
    store.insert(vec![x]).await.unwrap();
    assert_eq!(store.len().await.unwrap(), 1);
}

#[tokio::test]
async fn recorder_records_exchanges_and_failures_and_ignores_the_rest() {
    let store = mem().await;
    let (tx, rx) = mpsc::unbounded_channel();
    let (rec, mut events) = HistoryRecorder::spawn(store.clone(), rx);
    let xs = fixture();
    tx.send(EngineEvent::Notice("hello".into())).unwrap();
    for x in xs.clone() {
        tx.send(EngineEvent::ProxyExchange(Box::new(x))).unwrap();
    }
    tx.send(EngineEvent::ProxyError(Box::new(ProxyErrorEvent {
        id: Some(ExchangeId(77)),
        client_addr: Some(client()),
        target: Some(Target::new(Scheme::Https, "down.example", 443)),
        request: Some(HttpMessage::request(&b"GET /x HTTP/1.1\r\n\r\n"[..])),
        request_truncated: false,
        response: None,
        kind: ProxyErrorKind::UpstreamConnect,
        message: "connection refused".into(),
        wire: Default::default(),
    })))
    .unwrap();
    tx.send(EngineEvent::ProxyError(Box::new(ProxyErrorEvent {
        id: None,
        client_addr: Some(client()),
        target: None,
        request: None,
        request_truncated: false,
        response: None,
        kind: ProxyErrorKind::ClientTls,
        message: "unknown ca".into(),
        wire: Default::default(),
    })))
    .unwrap();
    drop(tx);
    let stats = rec.join().await.unwrap();
    assert_eq!(stats.received, 10);
    assert_eq!(stats.recorded, 8);
    assert_eq!(stats.failed, 0);

    let rows = store.query(HistoryQuery::default()).await.unwrap();
    assert_eq!(rows.len(), 8);
    for (row, x) in rows.iter().zip(&xs) {
        assert_eq!(row.exchange_id, Some(x.id.0));
        let full = store.get(row.id).await.unwrap().unwrap();
        assert_eq!(full.request.as_bytes(), x.request.as_bytes());
    }
    assert_eq!(rows[6].outcome, HistoryOutcome::RequestDropped);
    assert_eq!(rows[6].timings.total, None);
    let failed = &rows[7];
    assert_eq!(failed.outcome, HistoryOutcome::Failed);
    assert_eq!(failed.exchange_id, Some(77));
    assert_eq!(failed.host, "down.example");
    assert_eq!(failed.status, None);
    assert_eq!(
        failed.error.as_deref(),
        Some("upstream-connect: connection refused")
    );
    let mut added = 0;
    while let Ok(ev) = events.try_recv() {
        assert!(matches!(ev, HistoryEvent::Added(_)));
        added += 1;
    }
    assert_eq!(added, 8);
}

#[tokio::test]
async fn dropped_sender_flushes_without_waiting_for_the_batch_timer() {
    let store = mem().await;
    let (tx, rx) = mpsc::channel(64);
    // A batch timer of an hour against a 2-minute bound: waiting for the
    // timer fails for sure, and no load stretches a flush that far (the
    // old 30 s timer / 10 s bound left little room on a loaded box).
    let config = RecorderConfig {
        max_delay: Duration::from_secs(3600),
        ..RecorderConfig::default()
    };
    let (rec, _events) = HistoryRecorder::spawn_with(store.clone(), rx, config);
    for x in fixture() {
        tx.send(EngineEvent::ProxyExchange(Box::new(x)))
            .await
            .unwrap();
    }
    drop(tx);
    let stats = tokio::time::timeout(Duration::from_secs(120), rec.join())
        .await
        .expect("did not wait for max_delay")
        .unwrap();
    assert_eq!(stats.recorded, 7);
    assert_eq!(store.len().await.unwrap(), 7);
}

#[tokio::test]
async fn shutdown_records_everything_already_queued() {
    let store = mem().await;
    let (tx, rx) = mpsc::unbounded_channel();
    let config = RecorderConfig {
        max_delay: Duration::from_secs(30),
        max_batch: 3,
        ..RecorderConfig::default()
    };
    let (rec, _events) = HistoryRecorder::spawn_with(store.clone(), rx, config);
    for x in fixture() {
        tx.send(EngineEvent::ProxyExchange(Box::new(x))).unwrap();
    }
    let stats = rec.shutdown().await.unwrap();
    assert_eq!(stats.recorded, 7);
    assert!(stats.batches >= 3);
    assert_eq!(store.len().await.unwrap(), 7);
    drop(tx);
}

#[tokio::test]
async fn recorder_commits_a_partial_batch_after_max_delay() {
    let store = mem().await;
    let (tx, rx) = mpsc::unbounded_channel();
    let config = RecorderConfig {
        max_delay: Duration::from_millis(20),
        ..RecorderConfig::default()
    };
    let (rec, mut events) = HistoryRecorder::spawn_with(store.clone(), rx, config);
    tx.send(EngineEvent::ProxyExchange(Box::new(fixture().remove(0))))
        .unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .expect("row committed while the sender is still alive")
        .unwrap();
    assert!(matches!(ev, HistoryEvent::Added(_)));
    drop(tx);
    assert_eq!(rec.join().await.unwrap().recorded, 1);
}

#[tokio::test]
async fn recorder_reports_batches_lost_to_a_held_lock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, quick()).await.unwrap();
    let other = rusqlite::Connection::open(&path).unwrap();
    other.execute_batch("BEGIN EXCLUSIVE;").unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    let config = RecorderConfig {
        max_delay: Duration::from_millis(1),
        lock_retries: 1,
        retry_backoff: Duration::from_millis(1),
        ..RecorderConfig::default()
    };
    let (rec, mut events) = HistoryRecorder::spawn_with(store.clone(), rx, config);
    tx.send(EngineEvent::ProxyExchange(Box::new(fixture().remove(0))))
        .unwrap();
    drop(tx);
    let stats = rec.join().await.unwrap();
    assert_eq!((stats.recorded, stats.failed), (0, 1));
    match events.recv().await.unwrap() {
        HistoryEvent::IngestFailed { count, error } => {
            assert_eq!(count, 1);
            assert!(error.contains("locked"), "{error}");
        }
        other => panic!("unexpected {other:?}"),
    }
    other.execute_batch("ROLLBACK;").unwrap();
}

/// 10k synthetic exchanges through the recorder into a WAL file: no loss,
/// batched commits, within a generous time budget (debug build, shared CI).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ingests_10k_exchanges_in_batches_without_loss() {
    const N: u64 = 10_000;
    let dir = tempfile::tempdir().unwrap();
    let store = HistoryStore::open(dir.path().join("bulk.db"), StoreOptions::default())
        .await
        .unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    let (rec, _events) = HistoryRecorder::spawn(store.clone(), rx);
    let body = vec![b'z'; 1024];
    let t0 = Instant::now();
    for i in 1..=N {
        let x = exchange(
            i,
            &format!("h{}.example", i % 50),
            if i % 3 == 0 { "POST" } else { "GET" },
            &format!("/item/{i}?q={}", i * 7),
            200,
            "application/json",
            &body,
        );
        tx.send(EngineEvent::ProxyExchange(Box::new(x))).unwrap();
    }
    drop(tx);
    let stats = rec.join().await.unwrap();
    let elapsed = t0.elapsed();
    eprintln!(
        "history ingest: {N} rows in {elapsed:?} ({:.0} rows/s, {} batches)",
        N as f64 / elapsed.as_secs_f64(),
        stats.batches
    );
    assert_eq!(stats.recorded, N);
    assert_eq!(stats.failed, 0);
    assert!(
        stats.batches <= N / 100,
        "batched: {} transactions",
        stats.batches
    );
    assert!(elapsed < Duration::from_secs(60), "took {elapsed:?}");
    assert_eq!(store.len().await.unwrap(), N);
    let exchange_ids: HashSet<u64> = store
        .query(HistoryQuery {
            limit: u32::MAX,
            ..HistoryQuery::default()
        })
        .await
        .unwrap()
        .iter()
        .filter_map(|r| r.exchange_id)
        .collect();
    assert_eq!(exchange_ids.len() as u64, N, "every exchange recorded once");
    let q = HistoryQuery {
        text: Some("/item/9999?".into()),
        ..HistoryQuery::default()
    };
    assert_eq!(store.count(q).await.unwrap(), 1);
}

#[test]
fn tags_round_trip() {
    for s in [
        ToolSource::Proxy,
        ToolSource::Recast,
        ToolSource::Ritual,
        ToolSource::Scanner,
        ToolSource::Apprentice,
        ToolSource::Extension,
        ToolSource::Tool("nmap".into()),
        ToolSource::Tool("tool:odd".into()),
    ] {
        assert_eq!(ToolSource::from_db(&s.as_db()), s);
    }
    assert_eq!(ToolSource::from_db("apprentice"), ToolSource::Apprentice);
    for h in Highlight::ALL {
        assert_eq!(Highlight::from_db(h.as_str()), Some(h));
    }
    for m in MimeKind::ALL {
        assert_eq!(MimeKind::from_db(m.as_str()), Some(m));
    }
    for o in [
        HistoryOutcome::Completed,
        HistoryOutcome::RequestDropped,
        HistoryOutcome::RespondedByHook,
        HistoryOutcome::ResponseDropped,
        HistoryOutcome::Upgraded,
        HistoryOutcome::Failed,
    ] {
        assert_eq!(HistoryOutcome::from_db(o.as_str()), o);
    }
    assert_eq!(HistoryOutcome::from_db("future"), HistoryOutcome::Unknown);
    assert_eq!(from_micros(0), UNIX_EPOCH);
}

#[test]
fn store_methods_fail_without_a_runtime() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let store = rt
        .block_on(HistoryStore::open_in_memory(StoreOptions::default()))
        .unwrap();
    use std::future::Future;
    // Poll a store future on a bare executor (no tokio context).
    let fut = store.len();
    let waker = std::task::Waker::noop();
    let mut cx = std::task::Context::from_waker(waker);
    let mut fut = std::pin::pin!(fut);
    match fut.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(Err(HistoryError::Worker(_))) => {}
        other => panic!("unexpected {other:?}"),
    }
    let _ = broadcast::channel::<()>(1);
}

#[tokio::test]
async fn origin_and_path_prefix_select_a_site_map_node() {
    let store = mem().await;
    let mut xs = fixture();
    xs.push(exchange(
        8,
        "a.example",
        "GET",
        "/api",
        200,
        "text/html",
        b"",
    ));
    xs.push(exchange(
        9,
        "a.example",
        "GET",
        "/apis/x",
        200,
        "text/html",
        b"",
    ));
    xs.push(exchange(
        10,
        "a.example",
        "GET",
        "/api?q=1",
        200,
        "text/html",
        b"",
    ));
    xs.push(exchange(
        11,
        "a.example",
        "GET",
        "/api/",
        200,
        "text/html",
        b"",
    ));
    xs.push(exchange(
        12,
        "a.example",
        "GET",
        "/ápi/é",
        200,
        "text/html",
        b"",
    ));
    insert(&store, xs).await;
    let q = |prefix: &str| HistoryQuery {
        host: Some("a.example".into()),
        scheme: Some(Scheme::Https),
        port: Some(443),
        path_prefix: Some(prefix.into()),
        ..HistoryQuery::default()
    };
    // `/api` itself, `/api/…`, `/api?…`, never the sibling `/apis/…`.
    assert_eq!(ids(&store, q("/api")).await, vec![3, 5, 8, 10, 11]);
    assert_eq!(ids(&store, q("/api/users")).await, vec![3, 5]);
    // Character (not byte) lengths: multi-byte segments still match.
    assert_eq!(ids(&store, q("/ápi")).await, vec![12]);
    // The origin parts must all agree.
    let other_port = HistoryQuery {
        port: Some(8443),
        ..q("/api")
    };
    assert!(ids(&store, other_port).await.is_empty());
    let other_scheme = HistoryQuery {
        scheme: Some(Scheme::Http),
        path_prefix: None,
        host: Some("d.example".into()),
        port: Some(80),
        ..HistoryQuery::default()
    };
    assert_eq!(ids(&store, other_scheme).await, vec![7]);
    // Wildcard characters in the prefix are literal.
    assert!(ids(&store, q("/%")).await.is_empty());
    assert!(ids(&store, q("/_pi")).await.is_empty());
}

#[tokio::test]
async fn in_scope_only_follows_the_attached_scope_live() {
    use crate::scope::{Scope, ScopeRule, SharedScope};
    let store = mem().await;
    insert(&store, fixture()).await;
    let scoped = HistoryQuery {
        in_scope_only: true,
        ..HistoryQuery::default()
    };
    let shared = SharedScope::new(Scope::new());
    // The app's rule: an empty scope keeps everything.
    store.set_scope(shared.clone(), true);
    assert_eq!(ids(&store, scoped.clone()).await.len(), 7);
    // Core's rule: an empty scope keeps nothing.
    store.set_scope(shared.clone(), false);
    assert!(ids(&store, scoped.clone()).await.is_empty());
    store.set_scope(shared.clone(), true);
    shared.set(Scope::new().include(ScopeRule::host("a.example").unwrap()));
    assert_eq!(ids(&store, scoped.clone()).await, vec![1, 3, 5]);
    // Edits apply to the next query; excludes win; query strings are
    // ignored by path rules.
    shared.update(|s| {
        s.exclude
            .push(ScopeRule::default().with_path("/api/users/1").unwrap());
    });
    assert_eq!(ids(&store, scoped.clone()).await, vec![1, 3]);
    // Combined with the other filters, and in tallies.
    let both = HistoryQuery {
        status: vec![200..=299],
        ..scoped.clone()
    };
    assert_eq!(ids(&store, both).await, vec![1, 3]);
    let tally = store.tally_matching(scoped, None).await.unwrap();
    assert_eq!((tally.matched, tally.total), (2, 7));
}

/// G3: a base narrows rows *and* the tally's total, and
/// [`HistoryBase::matches`] agrees with the store.
#[tokio::test]
async fn a_base_is_the_view_its_total_counts() {
    let store = mem().await;
    insert(&store, fixture()).await;
    let mut tool_rows = Vec::new();
    for (i, source) in [ToolSource::Recast, ToolSource::Ritual, ToolSource::Recast]
        .into_iter()
        .enumerate()
    {
        let req = format!("GET /tool/{i} HTTP/1.1\r\nHost: t.example\r\n\r\n");
        let resp = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec();
        tool_rows.push(NewEntry::new(
            source,
            Target::new(Scheme::Http, "t.example", 80),
            HttpMessage::request(req.into_bytes()),
            Some(HttpMessage::response(resp)),
        ));
    }
    let added = store.insert(tool_rows).await.unwrap();
    assert_eq!(added.iter().map(|s| s.id.0).collect::<Vec<_>>(), [8, 9, 10]);

    let proxy = HistoryBase {
        sources: vec![ToolSource::Proxy],
        ..HistoryBase::default()
    };
    let q = |base: &HistoryBase| HistoryQuery {
        base: base.clone(),
        ..HistoryQuery::default()
    };
    assert_eq!(ids(&store, q(&proxy)).await, (1..=7).collect::<Vec<_>>());
    let t = store.tally_matching(q(&proxy), None).await.unwrap();
    assert_eq!((t.matched, t.total, t.last_id), (7, 7, Some(HistoryId(10))));

    // Hidden spans (a Logger's clear and pause) plus a filter on top: the
    // total is the base, the match count the filtered base.
    let logger = HistoryBase {
        sources: Vec::new(),
        hidden_ids: vec![HistoryId(1)..=HistoryId(3), HistoryId(9)..=HistoryId(9)],
    };
    assert_eq!(ids(&store, q(&logger)).await, vec![4, 5, 6, 7, 8, 10]);
    let only_404 = HistoryQuery {
        status: vec![404..=404],
        ..q(&logger)
    };
    assert_eq!(ids(&store, only_404.clone()).await, vec![4, 8, 10]);
    // With a cursor too (parameter order: total, cursor, filter).
    let at = store.get(HistoryId(10)).await.unwrap().unwrap().summary;
    let t = store
        .tally_matching(
            only_404.clone(),
            Some(HistoryCursor::after(&at, SortColumn::Id)),
        )
        .await
        .unwrap();
    assert_eq!((t.matched, t.total, t.position), (3, 6, Some(2)));
    let (page, t) = store.query_seq(only_404, None).await.unwrap();
    assert_eq!((page.len(), t.matched, t.total), (3, 3, 6));

    // The client-side test agrees with the store row by row.
    let every = store.query(HistoryQuery::default()).await.unwrap();
    for base in [proxy, logger, HistoryBase::default()] {
        let want = ids(&store, q(&base)).await;
        let got: Vec<i64> = every
            .iter()
            .filter(|s| base.matches(s))
            .map(|s| s.id.0)
            .collect();
        assert_eq!(got, want, "{base:?}");
    }
}

mod crash_files;
mod e9_filter;
mod g1_qa;
mod g3_qa;
mod pending;
mod pieces;
mod qa;
mod template;
mod walk;

// ---- facets (U3) ------------------------------------------------------------

/// The store's facet pass sees the whole filtered set in the query's sort:
/// a constant host is one value, the methods are many, the marks follow the
/// sort and the size maximum covers rows the caller never paged in.
#[tokio::test]
async fn facets_cover_the_filtered_set_in_sort_order() {
    let store = mem().await;
    let mut xs = Vec::new();
    for i in 1..=30u64 {
        let status = match i {
            5 => 404,
            25 => 502,
            _ => 200,
        };
        let method = if i % 2 == 0 { "GET" } else { "POST" };
        let body = vec![b'x'; usize::try_from(i * 10).unwrap()];
        xs.push(exchange(
            i,
            "shop.test",
            method,
            "/p",
            status,
            "text/html",
            &body,
        ));
    }
    insert(&store, xs).await;
    let f = store
        .facets(HistoryQuery::default(), FACET_SCAN_CAP)
        .await
        .unwrap();
    assert!(f.complete);
    assert_eq!(f.scanned, 30);
    assert_eq!(
        f.origin.one(),
        Some(&(Scheme::Https, "shop.test".to_owned(), 443))
    );
    assert_eq!(f.method, Facet::Many);
    assert_eq!(f.last_id, Some(HistoryId(30)));
    assert_eq!(f.worst_in(4, 5), StatusMark::ClientError);
    assert_eq!(f.worst_in(24, 25), StatusMark::ServerError);
    assert_eq!(f.worst_in(5, 24), StatusMark::Fine);
    assert!(f.max_response_len >= 300);
    // A filter narrows them: GET only is one method.
    let get = HistoryQuery {
        method: Some("GET".into()),
        ..HistoryQuery::default()
    };
    let f = store.facets(get, FACET_SCAN_CAP).await.unwrap();
    assert_eq!(f.method.one().map(String::as_str), Some("GET"));
    assert_eq!(f.scanned, 15);
    // Sorted descending, the 502 (row 25) is near the top.
    let desc = HistoryQuery {
        sort: (SortColumn::Id, SortDir::Desc),
        ..HistoryQuery::default()
    };
    let f = store.facets(desc, FACET_SCAN_CAP).await.unwrap();
    assert_eq!(f.worst_in(5, 6), StatusMark::ServerError);
    // The cap: past it nothing reads as constant.
    let f = store.facets(HistoryQuery::default(), 10).await.unwrap();
    assert!(!f.complete);
    assert_eq!(f.scanned, 10);
    assert_eq!(f.origin, Facet::Many);
}

/// Each group is counted without its own terms, a hide switch says what it
/// leaves out, and the file store and the in-memory store agree.
#[tokio::test]
async fn facet_counts_say_what_a_choice_brings() {
    let dir = tempfile::tempdir().unwrap();
    let file = HistoryStore::open(dir.path().join("h.db"), StoreOptions::default())
        .await
        .unwrap();
    let memory = mem().await;
    for store in [&file, &memory] {
        let xs = [
            ("a.test", 200, "text/html"),
            ("a.test", 404, "text/html"),
            ("A.test", 200, "image/png"),
            ("b.test", 200, "text/html"),
            ("b.test", 500, "text/html"),
            ("c.test", 200, "image/png"),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (host, status, ct))| exchange(i as u64 + 1, host, "GET", "/p", status, ct, b"x"))
        .collect();
        insert(store, xs).await;
        store
            .set_highlight(HistoryId(1), Some(Highlight::Red))
            .await
            .unwrap();
        store
            .set_highlight(HistoryId(5), Some(Highlight::Blue))
            .await
            .unwrap();
        store
            .set_comment(HistoryId(4), Some("look".into()))
            .await
            .unwrap();
        let counts = |f: &str| {
            let parsed = filter_lang::parse(f).unwrap();
            let mut q = HistoryQuery::default();
            filter_lang::lower(&parsed).unwrap().apply(&mut q);
            q
        };
        let hosts = |c: &FacetCounts| -> Vec<(String, u64)> {
            c.hosts.iter().map(|h| (h.host.clone(), h.count)).collect()
        };
        let host = |h: &str, n: u64| (h.to_owned(), n);

        let c = store
            .facets(HistoryQuery::default(), FACET_SCAN_CAP)
            .await
            .unwrap()
            .counts;
        assert_eq!(
            hosts(&c),
            [host("a.test", 3), host("b.test", 2), host("c.test", 1)]
        );
        assert_eq!(c.status, [0, 4, 0, 1, 1]);
        assert_eq!((c.marked, c.noted), (2, 1));
        assert_eq!(c.hidden_static, None);

        // A host term leaves the hosts' own counts alone and narrows the
        // others.
        let f = store
            .facets(counts("host:a.test"), FACET_SCAN_CAP)
            .await
            .unwrap();
        assert_eq!(f.scanned, 3);
        assert_eq!(f.counts.host("b.test"), Some(2));
        assert_eq!(f.counts.status, [0, 2, 0, 1, 0]);
        assert_eq!((f.counts.marked, f.counts.noted), (1, 0));

        // The same for status, marks and notes.
        let c = store
            .facets(counts("status:4xx"), FACET_SCAN_CAP)
            .await
            .unwrap()
            .counts;
        assert_eq!(c.status, [0, 4, 0, 1, 1]);
        assert_eq!(hosts(&c), [host("a.test", 1)]);
        let c = store
            .facets(counts("mark:yes"), FACET_SCAN_CAP)
            .await
            .unwrap()
            .counts;
        // The two are ANDed: no marked row has a note.
        assert_eq!((c.marked, c.noted), (2, 0));
        assert_eq!(hosts(&c), [host("a.test", 1), host("b.test", 1)]);
        let c = store
            .facets(counts("note:yes"), FACET_SCAN_CAP)
            .await
            .unwrap()
            .counts;
        assert_eq!((c.marked, c.noted), (0, 1));

        // A hide switch counts what it leaves out, and only while on.
        let q = HistoryQuery {
            hide: HideSet::DEFAULT,
            ..HistoryQuery::default()
        };
        let c = store.facets(q, FACET_SCAN_CAP).await.unwrap().counts;
        assert_eq!(c.hidden_assets, Some(RowCount { n: 2, more: false }));
        assert_eq!(c.hidden_scope, None);

        // Past the cap the numbers are lower bounds.
        let c = store.facets(counts("host:a.test"), 2).await.unwrap().counts;
        assert!(c.hosts_more && c.status_more && c.marks_more);
    }
}

/// `mark:` and `note:` read the row's highlight and comment.
#[tokio::test]
async fn mark_and_note_terms_filter_rows() {
    let store = mem().await;
    let xs = (1..=5)
        .map(|i| exchange(i, "a.test", "GET", "/", 200, "text/plain", b"x"))
        .collect();
    insert(&store, xs).await;
    for (id, h) in [(1, Highlight::Red), (2, Highlight::Blue)] {
        store.set_highlight(HistoryId(id), Some(h)).await.unwrap();
    }
    for (id, c) in [(2, "see"), (3, "why")] {
        store
            .set_comment(HistoryId(id), Some(c.into()))
            .await
            .unwrap();
    }
    for (text, want) in [
        ("mark:yes", vec![1, 2]),
        ("mark:no", vec![3, 4, 5]),
        ("mark:red", vec![1]),
        ("mark:Red,blue", vec![1, 2]),
        ("-mark:red", vec![2, 3, 4, 5]),
        ("-mark:yes", vec![3, 4, 5]),
        ("note:yes", vec![2, 3]),
        ("-note:yes", vec![1, 4, 5]),
        ("mark:yes note:yes", vec![2]),
    ] {
        let mut q = HistoryQuery::default();
        filter_lang::lower(&filter_lang::parse(text).unwrap())
            .unwrap()
            .apply(&mut q);
        assert_eq!(ids(&store, q).await, want, "{text}");
    }
    for bad in ["mark:purple", "mark:yes,red", "note:maybe", "mark:>1"] {
        assert!(
            filter_lang::lower(&filter_lang::parse(bad).unwrap()).is_err(),
            "{bad}"
        );
    }
}

/// 100k rows: one facet pass reports every row and stays bounded (it runs
/// on the blocking pool; the bound here is a generous "did not hang").
#[tokio::test]
async fn facets_over_100k_rows_are_bounded() {
    let store = mem().await;
    let mut batch = Vec::new();
    for i in 1..=100_000u64 {
        let status = if i % 1000 == 0 { 500 } else { 200 };
        batch.push(NewEntry::from_exchange(exchange(
            i,
            "big.test",
            "GET",
            "/x",
            status,
            "text/plain",
            b"ok",
        )));
        if batch.len() == 10_000 {
            store.insert(std::mem::take(&mut batch)).await.unwrap();
        }
    }
    let started = Instant::now();
    let f = store
        .facets(HistoryQuery::default(), FACET_SCAN_CAP)
        .await
        .unwrap();
    assert!(f.complete);
    assert_eq!(f.scanned, 100_000);
    assert_eq!(f.marks().len(), facets::STATUS_BUCKETS);
    assert_eq!(f.worst_in(99_999, 100_000), StatusMark::ServerError);
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
}

/// QA-1660 (U3 review): a facet pass reads on its own connection, so while
/// one runs (here: its connection is held) the list's page and count reads
/// still answer. Measured before the fix: a 200k-row pass held the one
/// reader for 330-480 ms (debug) and every page read waited behind it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
// Holding the facet connection across the awaits is the point: the reads
// run on the blocking pool and must not need it.
#[allow(clippy::await_holding_lock)]
async fn a_facet_pass_does_not_queue_page_reads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    insert(&store, fixture()).await;
    let held = store.inner.bulk_read();
    let page = tokio::time::timeout(
        Duration::from_secs(10),
        store.query(HistoryQuery::default()),
    )
    .await
    .expect("a page read must not wait for the facet connection")
    .unwrap();
    assert!(!page.is_empty());
    let count = tokio::time::timeout(Duration::from_secs(10), store.len())
        .await
        .expect("a count must not wait for the facet connection")
        .unwrap();
    assert_eq!(count, page.len() as u64);
    drop(held);
    let f = store
        .facets(HistoryQuery::default(), FACET_SCAN_CAP)
        .await
        .unwrap();
    assert_eq!(f.scanned, count);
}

/// `n` rows over three hosts with a 4xx every 7th and a 5xx every 11th row,
/// inserted in batches.
async fn facet_rows(store: &HistoryStore, n: u64) {
    let hosts = ["b.test", "a.test", "c.test"];
    let mut batch = Vec::new();
    for i in 1..=n {
        let status = if i % 11 == 0 {
            503
        } else if i % 7 == 0 {
            404
        } else {
            200
        };
        let host = hosts[usize::try_from(i % 3).unwrap()];
        let body = vec![b'o'; usize::try_from(i % 50).unwrap()];
        batch.push(NewEntry::from_exchange(exchange(
            i,
            host,
            "GET",
            "/x",
            status,
            "text/plain",
            &body,
        )));
        if batch.len() == 5_000 {
            store.insert(std::mem::take(&mut batch)).await.unwrap();
        }
    }
    if !batch.is_empty() {
        store.insert(batch).await.unwrap();
    }
}

/// QA-1665: the in-memory pass reads in id batches and sorts the marks
/// itself; it agrees with a file store's single sorted pass for every sort.
#[tokio::test]
async fn in_memory_facets_match_a_file_store_in_every_sort() {
    let dir = tempfile::tempdir().unwrap();
    let file = HistoryStore::open(dir.path().join("h.db"), StoreOptions::default())
        .await
        .unwrap();
    let memory = mem().await;
    // More than one batch, so the batch edges are crossed.
    facet_rows(&file, 1_000).await;
    facet_rows(&memory, 1_000).await;
    for sort in [
        (SortColumn::Id, SortDir::Asc),
        (SortColumn::Id, SortDir::Desc),
        (SortColumn::Status, SortDir::Asc),
        (SortColumn::Status, SortDir::Desc),
        (SortColumn::Host, SortDir::Asc),
        (SortColumn::ResponseLen, SortDir::Desc),
    ] {
        let q = HistoryQuery {
            sort,
            ..HistoryQuery::default()
        };
        let a = file.facets(q.clone(), FACET_SCAN_CAP).await.unwrap();
        let b = memory.facets(q, FACET_SCAN_CAP).await.unwrap();
        assert_eq!(a, b, "{sort:?}");
    }
    // A filter applies inside every batch.
    let q = HistoryQuery {
        status: vec![500..=599],
        ..HistoryQuery::default()
    };
    let a = file.facets(q.clone(), FACET_SCAN_CAP).await.unwrap();
    let b = memory.facets(q, FACET_SCAN_CAP).await.unwrap();
    assert_eq!(a.scanned, 1_000 / 11);
    assert_eq!(a, b);
    // The cap cuts both.
    let b = memory.facets(HistoryQuery::default(), 300).await.unwrap();
    assert!(!b.complete);
    assert_eq!(b.scanned, 300);
}

/// QA-1666: a cancelled pass ends with `Cancelled` on both kinds of store,
/// before it reads anything when the flag is already set.
#[tokio::test]
async fn a_cancelled_facet_pass_stops() {
    let dir = tempfile::tempdir().unwrap();
    let file = HistoryStore::open(dir.path().join("h.db"), StoreOptions::default())
        .await
        .unwrap();
    let memory = mem().await;
    for store in [&file, &memory] {
        facet_rows(store, 100).await;
        let cancel = FacetCancel::new();
        cancel.cancel();
        let r = store
            .facets_cancellable(HistoryQuery::default(), FACET_SCAN_CAP, cancel)
            .await;
        assert!(matches!(r, Err(HistoryError::Cancelled)), "{r:?}");
        // A fresh flag reads as usual.
        let f = store
            .facets_cancellable(HistoryQuery::default(), FACET_SCAN_CAP, FacetCancel::new())
            .await
            .unwrap();
        assert_eq!(f.scanned, 100);
    }
}

/// QA-1666: a body-text filter that matches nothing yields no row for the
/// whole scan; cancelling mid-way still stops it (the progress handler),
/// long before the pass would have ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_body_scan_pass_stops_mid_way_when_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let store = HistoryStore::open(dir.path().join("h.db"), StoreOptions::default())
        .await
        .unwrap();
    facet_rows(&store, 30_000).await;
    let q = HistoryQuery {
        text: Some("needle-that-is-nowhere".into()),
        search_bodies: true,
        ..HistoryQuery::default()
    };
    // Two runs are compared, and the machine's load can change between them,
    // so an unlucky pair is measured again. A pass that ran on after the
    // cancel is late every time.
    let mut late = Vec::new();
    for round in 0..RATIO_ROUNDS {
        // Another needle each time (PS3): a pass's hit set is kept, so the
        // same filter again would be answered at once and never be mid-way.
        let needle = |which: &str| HistoryQuery {
            text: Some(format!("needle-that-is-{which}-{round}")),
            ..q.clone()
        };
        let started = Instant::now();
        let full = store
            .facets(needle("nowhere"), FACET_SCAN_CAP)
            .await
            .unwrap();
        let whole = started.elapsed();
        assert_eq!(full.scanned, 0);
        let cancel = FacetCancel::new();
        let pass = tokio::spawn({
            let (store, cancel) = (store.clone(), cancel.clone());
            let q = needle("not-there");
            async move {
                let started = Instant::now();
                let r = store.facets_cancellable(q, FACET_SCAN_CAP, cancel).await;
                (r, started.elapsed())
            }
        });
        tokio::time::sleep(whole / 10).await;
        cancel.cancel();
        let (r, took) = pass.await.unwrap();
        if matches!(r, Err(HistoryError::Cancelled)) && took < whole / 2 + Duration::from_millis(50)
        {
            return;
        }
        late.push(format!("{took:?} of {whole:?}: {:?}", r.map(|f| f.scanned)));
    }
    panic!("cancelled passes ran on: {late:?}");
}

/// How often a test that compares two durations may measure again.
const RATIO_ROUNDS: usize = 5;

/// QA-1665: with the in-memory store (one connection for reads and writes)
/// an insert made during a long facet pass waits for one batch, not for the
/// whole pass.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn inserts_do_not_wait_for_an_in_memory_facet_pass() {
    let store = mem().await;
    facet_rows(&store, 60_000).await;
    // One insert the machine paused is enough to spoil a round (QA-3062), so
    // a round may be measured again. Inserts that wait for the whole pass
    // spoil every one.
    let mut spoiled = Vec::new();
    for round in 0..RATIO_ROUNDS {
        match inserts_during_a_pass(&store, round).await {
            Ok(()) => return,
            Err(why) => spoiled.push(why),
        }
    }
    panic!("inserts waited for the pass: {spoiled:?}");
}

/// One round of the test above: inserts while a body scan runs, or why they
/// were not independent of it.
async fn inserts_during_a_pass(store: &HistoryStore, round: usize) -> Result<(), String> {
    // A body scan: every batch reads blobs, so the pass is long.
    let q = HistoryQuery {
        // Its own needle: a pass's hit set is kept for the same filter.
        text: Some(format!("needle-that-is-nowhere-{round}")),
        search_bodies: true,
        ..HistoryQuery::default()
    };
    let pass = tokio::spawn({
        let store = store.clone();
        async move {
            let started = Instant::now();
            store.facets(q, FACET_SCAN_CAP).await.unwrap();
            started.elapsed()
        }
    });
    let mut worst = Duration::ZERO;
    let mut during = 0u32;
    // Inserts that returned while the pass was still running: a pass that
    // held the one connection throughout would leave this at zero, however
    // slow or loaded the machine is (QA-1686: the old 60 ms wall-clock bound
    // failed under a parallel workspace run).
    let mut finished_mid_pass = 0u32;
    let mut i = 1_000_000u64 * (round as u64 + 1);
    while !pass.is_finished() {
        i += 1;
        let x = NewEntry::from_exchange(exchange(
            i,
            "live.test",
            "GET",
            "/",
            200,
            "text/plain",
            b"x",
        ));
        let started = Instant::now();
        store.insert(vec![x]).await.unwrap();
        worst = worst.max(started.elapsed());
        during += 1;
        if !pass.is_finished() {
            finished_mid_pass += 1;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let whole = pass.await.unwrap();
    if during < 3 {
        return Err(format!("the pass ({whole:?}) ended before inserts ran"));
    }
    if finished_mid_pass < 3 {
        return Err(format!(
            "only {finished_mid_pass} of {during} inserts returned during a {whole:?} pass"
        ));
    }
    // One batch of 256 rows, not the pass: relative to the pass, so load
    // slows both sides alike.
    if worst >= whole / 4 {
        return Err(format!("worst insert {worst:?} during a {whole:?} pass"));
    }
    Ok(())
}

/// L7 QA (a): the case-insensitive host filter is served by an index
/// (v5 `entries_host_nocase`), not a scan.
#[test]
fn the_nocase_host_filter_uses_an_index() {
    let mut conn = rusqlite::Connection::open_in_memory().unwrap();
    schema::migrate(&mut conn).unwrap();
    let plan: Vec<String> = conn
        .prepare("EXPLAIN QUERY PLAN SELECT e.id FROM entries e WHERE e.host = ? COLLATE NOCASE")
        .unwrap()
        .query_map(["App.Example"], |r| r.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(
        plan.iter().any(|p| p.contains("entries_host_nocase")),
        "{plan:?}"
    );
}

/// R6: `newest_response_for_url` returns the newest completed 2xx response
/// for the exact scheme/host/port/path, case-insensitive on host, and
/// `None` for a miss or a non-2xx-only URL.
#[tokio::test]
async fn newest_response_for_url_matches_exact_url() {
    let store = mem().await;
    insert(
        &store,
        vec![
            // Two 2xx hits for the same URL; id 5 is newer (started = t(5)).
            exchange(1, "img.example", "GET", "/p.png", 200, "image/png", b"old"),
            exchange(5, "img.example", "GET", "/p.png", 200, "image/png", b"new"),
            // A 404 for the same URL must never be returned.
            exchange(
                6,
                "img.example",
                "GET",
                "/missing.png",
                404,
                "text/html",
                b"x",
            ),
            // Right path on another host must not match.
            exchange(
                7,
                "other.example",
                "GET",
                "/p.png",
                200,
                "image/png",
                b"nope",
            ),
            // Different query string is a different URL.
            exchange(
                8,
                "img.example",
                "GET",
                "/p.png?v=2",
                200,
                "image/png",
                b"q",
            ),
        ],
    )
    .await;

    let body = |m: &HttpMessage| String::from_utf8_lossy(m.body()).into_owned();

    // Newest 2xx wins; host match is case-insensitive.
    let hit = store
        .newest_response_for_url(Scheme::Https, "IMG.Example".into(), 443, "/p.png".into())
        .await
        .unwrap()
        .expect("exact url hit");
    assert_eq!(body(&hit), "new");

    // The query string is part of the exact URL.
    let q = store
        .newest_response_for_url(
            Scheme::Https,
            "img.example".into(),
            443,
            "/p.png?v=2".into(),
        )
        .await
        .unwrap()
        .expect("query url hit");
    assert_eq!(body(&q), "q");

    // A 404-only URL is a miss (no stored 2xx).
    assert!(store
        .newest_response_for_url(
            Scheme::Https,
            "img.example".into(),
            443,
            "/missing.png".into()
        )
        .await
        .unwrap()
        .is_none());

    // Wrong port, scheme, host or path all miss.
    assert!(store
        .newest_response_for_url(Scheme::Https, "img.example".into(), 8443, "/p.png".into())
        .await
        .unwrap()
        .is_none());
    assert!(store
        .newest_response_for_url(Scheme::Http, "img.example".into(), 443, "/p.png".into())
        .await
        .unwrap()
        .is_none());
    assert!(store
        .newest_response_for_url(Scheme::Https, "nope.example".into(), 443, "/p.png".into())
        .await
        .unwrap()
        .is_none());
    assert!(store
        .newest_response_for_url(Scheme::Https, "img.example".into(), 443, "/absent".into())
        .await
        .unwrap()
        .is_none());
}

/// R6: the exact-URL lookup is served by the v6 `entries_url` index.
#[test]
fn the_exact_url_lookup_uses_an_index() {
    let mut conn = rusqlite::Connection::open_in_memory().unwrap();
    schema::migrate(&mut conn).unwrap();
    let plan: Vec<String> = conn
        .prepare("EXPLAIN QUERY PLAN SELECT e.id FROM entries e WHERE e.url = ?")
        .unwrap()
        .query_map(["/p.png"], |r| r.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(plan.iter().any(|p| p.contains("entries_url")), "{plan:?}");
}

/// F1: the v2 lineage/audit columns round-trip, a uuid is minted on insert,
/// and the `apprentice` source with its listener port stores and queries.
#[tokio::test]
async fn v2_columns_round_trip_with_uuid_and_apprentice() {
    let store = mem().await;
    let mut e = NewEntry::new(
        ToolSource::Apprentice,
        Target::new(Scheme::Https, "lab.example", 443),
        HttpMessage::request(&b"GET /agent HTTP/1.1\r\nHost: lab.example\r\n\r\n"[..]),
        Some(HttpMessage::response(&b"HTTP/1.1 200 OK\r\n\r\nok"[..])),
    );
    e.parent_id = Some(HistoryId(1));
    e.origin_ref = Some("scan:7/check:xss/step:2".into());
    e.session_id = Some("jar-42".into());
    // The agent listener (8081), distinct from the destination port (443).
    e.listener_port = Some(8081);
    let other = NewEntry::new(
        ToolSource::Apprentice,
        Target::new(Scheme::Https, "lab.example", 443),
        HttpMessage::request(&b"GET /b HTTP/1.1\r\nHost: lab.example\r\n\r\n"[..]),
        None,
    );
    let summaries = store.insert(vec![e, other]).await.unwrap();
    assert_eq!(summaries.len(), 2);
    let s0 = &summaries[0];
    let uuid = s0.uuid.clone().expect("uuid minted on insert");
    assert_eq!(uuid.len(), 36, "hyphenated v4 uuid");
    assert_eq!(s0.parent_id, Some(HistoryId(1)));
    assert_eq!(s0.listener_port, Some(8081));
    assert_ne!(s0.uuid, summaries[1].uuid, "each row gets a distinct uuid");

    // Read-back equals the insert summary, v2 columns included.
    let rec = store.get(s0.id).await.unwrap().unwrap();
    assert_eq!(rec.summary, *s0, "read-back equals insert summary");
    assert_eq!(rec.summary.uuid.as_deref(), Some(uuid.as_str()));
    assert_eq!(
        rec.summary.origin_ref.as_deref(),
        Some("scan:7/check:xss/step:2")
    );
    assert_eq!(rec.summary.session_id.as_deref(), Some("jar-42"));
    assert_eq!(rec.summary.source, ToolSource::Apprentice);
    assert_eq!(
        rec.response.unwrap().as_bytes(),
        b"HTTP/1.1 200 OK\r\n\r\nok"
    );

    // The apprentice rows are queryable by source and by listener port.
    let q = HistoryQuery {
        sources: vec![ToolSource::Apprentice],
        ..HistoryQuery::default()
    };
    assert_eq!(store.count(q).await.unwrap(), 2);
    let on_8081 = store
        .query(HistoryQuery {
            sources: vec![ToolSource::Apprentice],
            ..HistoryQuery::default()
        })
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.listener_port == Some(8081))
        .count();
    assert_eq!(on_8081, 1);
}

/// F1: a request/response body is stored once by hash; two byte-identical
/// bodies dedupe to a single `blobs` row, refcounted, and freed only when
/// the last referencing row is deleted.
#[tokio::test]
async fn identical_bodies_share_one_content_addressed_blob() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dedup.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let req: &[u8] = b"GET /same HTTP/1.1\r\nHost: dup.example\r\n\r\n";
    let resp: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nsame body";
    let mk = |id| exchange_raw(id, Scheme::Https, "dup.example", req, Some(resp));
    let rows = insert(&store, vec![mk(1), mk(2)]).await;
    assert_eq!(rows.len(), 2);

    let raw = rusqlite::Connection::open(&path).unwrap();
    let count = |sql: &str| raw.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(count("SELECT count(*) FROM entries"), 2);
    assert_eq!(
        count("SELECT count(*) FROM messages"),
        2,
        "one recipe pair/row"
    );
    // Layout (PS3): a message is pieces now, one per head line plus the
    // body's; the blank line is the same piece in request and response.
    assert_eq!(
        (
            count("SELECT count(*) FROM head_pieces"),
            count("SELECT count(*) FROM pieces")
        ),
        (5, 1),
        "the pieces of one request and one response, deduped across both rows"
    );
    assert_eq!(
        (
            count("SELECT min(refcount) FROM head_pieces"),
            count("SELECT max(refcount) FROM head_pieces"),
            count("SELECT refcount FROM pieces")
        ),
        (2, 4, 2),
        "each shared piece refcounted once per use"
    );

    // Both rows still read their full bytes through the hash join.
    for r in &rows {
        let rec = store.get(r.id).await.unwrap().unwrap();
        assert_eq!(rec.request.as_bytes(), req);
        assert_eq!(rec.response.unwrap().as_bytes(), resp);
    }

    // Deleting one keeps the shared blobs (refcount 2 → 1); deleting the
    // second garbage-collects the orphans.
    store.delete(vec![rows[0].id]).await.unwrap();
    assert_eq!(count("SELECT count(*) FROM head_pieces"), 5);
    assert_eq!(count("SELECT count(*) FROM pieces"), 1);
    assert_eq!(count("SELECT min(refcount) FROM head_pieces"), 1);
    assert_eq!(count("SELECT refcount FROM pieces"), 1);
    assert!(store.get(rows[1].id).await.unwrap().is_some());
    store.delete(vec![rows[1].id]).await.unwrap();
    assert_eq!(
        count("SELECT (SELECT count(*) FROM head_pieces) + (SELECT count(*) FROM pieces)"),
        0,
        "orphan pieces freed"
    );
}

/// F1: a pre-v2 file (inline `messages`, no `blobs`, no v2 columns) migrates
/// cleanly — rows and bytes preserved, identical bodies deduped on the way,
/// every row gets a backfilled uuid, and FTS5 trigram search still works.
#[tokio::test]
async fn migrates_pre_v2_file_dedupes_blobs_and_backfills_uuid() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v6.db");
    let dup_req: &[u8] = b"GET /dup HTTP/1.1\r\nHost: dup.example\r\n\r\n";
    let dup_resp: &[u8] = b"HTTP/1.1 200 OK\r\n\r\nZZmarkerZZ";
    {
        let store = HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
        let dup = |id| exchange_raw(id, Scheme::Https, "dup.example", dup_req, Some(dup_resp));
        let mut xs = fixture();
        xs.push(dup(8));
        xs.push(dup(9));
        insert(&store, xs).await;
    }
    // Roll the file back to a v6 shape and let the v7 migration run on open.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        downgrade_before_v7(&conn);
        conn.pragma_update(None, "user_version", 6).unwrap();
    }
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    assert_eq!(store.len().await.unwrap(), 9, "every row preserved");
    let rec = store.get(HistoryId(8)).await.unwrap().unwrap();
    assert_eq!(rec.request.as_bytes(), dup_req);
    assert_eq!(rec.response.unwrap().as_bytes(), dup_resp);

    // Every migrated row got a distinct uuid backfilled.
    let rows = store
        .query(HistoryQuery {
            limit: u32::MAX,
            ..HistoryQuery::default()
        })
        .await
        .unwrap();
    let uuids: HashSet<String> = rows.iter().filter_map(|r| r.uuid.clone()).collect();
    assert_eq!(uuids.len(), rows.len(), "distinct uuid per migrated row");

    // The two identical request bodies deduped to one blob on migration.
    let raw = rusqlite::Connection::open(&path).unwrap();
    let dup_refs: i64 = raw
        .query_row(
            "SELECT refcount FROM head_pieces WHERE bytes = ?",
            [&b"GET /dup HTTP/1.1\r\n"[..]],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(dup_refs, 2, "identical requests share their pieces");

    // FTS5 trigram search (heads) and body search both still work.
    let heads = HistoryQuery {
        text: Some("/login".into()),
        ..HistoryQuery::default()
    };
    assert_eq!(store.count(heads).await.unwrap(), 1);
    let body = HistoryQuery {
        text: Some("ZZmarkerZZ".into()),
        search_bodies: true,
        ..HistoryQuery::default()
    };
    assert_eq!(store.count(body).await.unwrap(), 2, "body scan via blobs");
}

/// F1 (QA-1040): the v7 migration preserves the NULL-vs-empty response
/// distinction, dedupes a body shared between a row's own request and response
/// (and across rows) with the right refcount, and keeps non-UTF-8 bytes exact.
#[tokio::test]
async fn migration_preserves_null_vs_empty_and_intra_row_dedupe() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("edge.db");
    let x: &[u8] = b"SHARED-BODY-X contents \xff\x00\xfe that repeat";
    let non_utf8_req: &[u8] = b"GET /\xffbad HTTP/1.1\r\nHost: e\r\nX: \xfe\xff\r\n\r\n\x00\x01";
    let non_utf8_resp: &[u8] = b"HTTP/1.1 200 OK\r\n\r\n\xff\xfe\x00marker\xff";
    {
        let store = HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
        let rows = vec![
            // 1: a NULL response.
            exchange_raw(
                1,
                Scheme::Http,
                "e",
                b"GET /null HTTP/1.1\r\nHost: e\r\n\r\n",
                None,
            ),
            // 2: an empty (non-NULL) response body — must stay distinct from NULL.
            exchange_raw(
                2,
                Scheme::Http,
                "e",
                b"GET /empty HTTP/1.1\r\nHost: e\r\n\r\n",
                Some(b""),
            ),
            // 3: request bytes == response bytes (intra-row dedupe).
            exchange_raw(3, Scheme::Http, "e", x, Some(x)),
            // 4: the same X as a request again, NULL response (cross-row dedupe).
            exchange_raw(4, Scheme::Http, "e", x, None),
            // 5: non-UTF-8 request and response.
            exchange_raw(5, Scheme::Http, "e", non_utf8_req, Some(non_utf8_resp)),
        ];
        insert(&store, rows).await;
    }
    // Roll back to a v6 shape and let v7 run on reopen.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        downgrade_before_v7(&conn);
        conn.pragma_update(None, "user_version", 6).unwrap();
    }
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    assert_eq!(store.len().await.unwrap(), 5);

    let r1 = store.get(HistoryId(1)).await.unwrap().unwrap();
    assert!(r1.response.is_none(), "NULL response stays NULL");
    let r2 = store.get(HistoryId(2)).await.unwrap().unwrap();
    assert_eq!(
        r2.response.map(|r| r.as_bytes().to_vec()),
        Some(Vec::new()),
        "empty response stays an empty body, not NULL"
    );
    let r3 = store.get(HistoryId(3)).await.unwrap().unwrap();
    assert_eq!(r3.request.as_bytes(), x);
    assert_eq!(r3.response.unwrap().as_bytes(), x);
    let r5 = store.get(HistoryId(5)).await.unwrap().unwrap();
    assert_eq!(
        r5.request.as_bytes(),
        non_utf8_req,
        "non-UTF-8 request exact"
    );
    assert_eq!(r5.response.unwrap().as_bytes(), non_utf8_resp);

    // X is referenced three times (row 3 req, row 3 resp, row 4 req).
    let raw = rusqlite::Connection::open(&path).unwrap();
    use sha2::{Digest, Sha256};
    let x_hash: [u8; 32] = Sha256::digest(x).into();
    let x_refs: i64 = raw
        .query_row(
            "SELECT refcount FROM head_pieces WHERE hash = ?",
            [&x_hash],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(x_refs, 3, "migration refcount counts every reference");
    assert_piece_integrity(&raw);

    // Deleting the two X-referencing rows decrements then GCs the shared blob.
    store.delete(vec![HistoryId(3)]).await.unwrap();
    assert_eq!(
        raw.query_row(
            "SELECT refcount FROM head_pieces WHERE hash = ?",
            [&x_hash],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1,
        "one reference remains after deleting the intra-row sharer"
    );
    assert_piece_integrity(&raw);
    store.delete(vec![HistoryId(4)]).await.unwrap();
    let x_present: i64 = raw
        .query_row(
            "SELECT count(*) FROM head_pieces WHERE hash = ?",
            [&x_hash],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(x_present, 0, "shared blob GC'd with its last reference");
    assert_piece_integrity(&raw);
}

/// F1 (QA-1041): on the live insert path a body shared within a row and across
/// rows is deduped, refcounted, and GC'd only with its last reference.
#[tokio::test]
async fn live_cross_kind_dedupe_refcounts_and_gcs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let body_x: &[u8] = b"HTTP body X \xff shared";
    let body_y: &[u8] = b"HTTP body Y \x00 shared";
    // Row A: request bytes = X, response bytes = Y.
    let a = exchange_raw(1, Scheme::Https, "d", body_x, Some(body_y));
    // Row B: request bytes = Y, response bytes = X — each body now shared
    // across request and response kinds.
    let b = exchange_raw(2, Scheme::Https, "d", body_y, Some(body_x));
    let rows = insert(&store, vec![a, b]).await;

    let raw = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(
        raw.query_row("SELECT count(*) FROM head_pieces", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        2,
        "X and Y, each stored once"
    );
    assert_eq!(
        raw.query_row("SELECT min(refcount) FROM head_pieces", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        2,
        "each body referenced twice (one req + one resp)"
    );
    // Both rows still read their exact bytes.
    let ra = store.get(rows[0].id).await.unwrap().unwrap();
    assert_eq!(ra.request.as_bytes(), body_x);
    assert_eq!(ra.response.unwrap().as_bytes(), body_y);
    assert_piece_integrity(&raw);

    store.delete(vec![rows[0].id]).await.unwrap();
    assert_eq!(
        raw.query_row("SELECT count(*) FROM head_pieces", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        2,
        "both bodies still referenced by row B"
    );
    assert_piece_integrity(&raw);
    store.delete(vec![rows[1].id]).await.unwrap();
    assert_eq!(
        raw.query_row("SELECT count(*) FROM head_pieces", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0,
        "both blobs GC'd once the last row is gone"
    );
}

/// F1 (QA-1042): refcount integrity holds under many pseudo-random inserts and
/// deletes drawn from a small body pool (so duplicates and cross-kind sharing
/// are common). After every mutation the blob table has no orphans, no dangling
/// reference, and every refcount equals the real reference count; surviving
/// rows read back their exact bytes.
#[tokio::test]
async fn refcount_integrity_under_random_insert_delete() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fuzz.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let raw = rusqlite::Connection::open(&path).unwrap();

    // A small pool so identical bodies recur (req and resp drawn from it).
    let pool: Vec<Vec<u8>> = vec![
        b"alpha".to_vec(),
        b"beta \xff\x00".to_vec(),
        Vec::new(),
        b"gamma gamma gamma".to_vec(),
        vec![0xde, 0xad, 0xbe, 0xef],
    ];

    // Deterministic xorshift so a failure reproduces.
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut rng = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };

    // Track what we expect each live row's bytes to be.
    use std::collections::HashMap;
    let mut expected: HashMap<i64, (Vec<u8>, Option<Vec<u8>>)> = HashMap::new();
    let mut next_ext_id: u64 = 1;

    for round in 0..60 {
        // Insert a small batch.
        let batch = (rng() % 4) as usize + 1;
        let mut xs = Vec::new();
        let mut want: Vec<(Vec<u8>, Option<Vec<u8>>)> = Vec::new();
        for _ in 0..batch {
            let req = pool[(rng() as usize) % pool.len()].clone();
            let resp = if rng() % 3 == 0 {
                None
            } else {
                Some(pool[(rng() as usize) % pool.len()].clone())
            };
            xs.push(exchange_raw(
                next_ext_id,
                Scheme::Http,
                "f",
                &req,
                resp.as_deref(),
            ));
            next_ext_id += 1;
            want.push((req, resp));
        }
        let summaries = insert(&store, xs).await;
        for (s, w) in summaries.iter().zip(want) {
            expected.insert(s.id.0, w);
        }
        assert_piece_integrity(&raw);

        // Delete a random live subset.
        if !expected.is_empty() && round % 2 == 0 {
            let live: Vec<i64> = expected.keys().copied().collect();
            let mut to_delete = Vec::new();
            for id in live {
                if rng() % 2 == 0 {
                    to_delete.push(id);
                }
            }
            for id in &to_delete {
                expected.remove(id);
            }
            store
                .delete(to_delete.into_iter().map(HistoryId).collect())
                .await
                .unwrap();
            assert_piece_integrity(&raw);
        }
    }

    // Every surviving row still reads back its exact bytes.
    for (&id, (req, resp)) in &expected {
        let rec = store.get(HistoryId(id)).await.unwrap().unwrap();
        assert_eq!(rec.request.as_bytes(), req.as_slice(), "row {id} request");
        assert_eq!(
            rec.response.map(|r| r.as_bytes().to_vec()),
            *resp,
            "row {id} response (NULL vs empty preserved)"
        );
    }
    assert_piece_integrity(&raw);
}

/// Playtest B7 (QA-2327): a damaged database is set aside, never deleted,
/// with its WAL and SHM, and a fresh store opens at the old path.
#[tokio::test]
async fn a_corrupt_database_is_set_aside_with_its_wal_and_a_fresh_one_opens() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("history.sqlite");
    std::fs::write(&db, vec![0xA5u8; 8192]).unwrap();
    let err = HistoryStore::open(&db, StoreOptions::default())
        .await
        .unwrap_err();
    assert!(err.is_corrupt());
    // A stale WAL next to it (SQLite may drop its own on the failed open).
    std::fs::write(dir.path().join("history.sqlite-wal"), b"old wal").unwrap();
    let moved = set_aside_corrupt(&db).unwrap();
    assert!(!db.exists());
    assert_eq!(
        std::fs::read(&moved).unwrap(),
        vec![0xA5u8; 8192],
        "kept byte for byte"
    );
    let name = moved.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("history.sqlite.corrupt-"), "{name}");
    assert!(!dir.path().join("history.sqlite-wal").exists());
    assert!(std::path::PathBuf::from(format!("{}-wal", moved.display())).exists());
    let fresh = HistoryStore::open(&db, StoreOptions::default())
        .await
        .unwrap();
    drop(fresh);
    // A second one the same second gets its own name.
    std::fs::write(&db, b"junk").unwrap();
    let again = set_aside_corrupt(&db).unwrap();
    assert_ne!(again, moved);
    assert!(moved.exists() && again.exists());
}

/// What the messages do not show is kept with the row, whether it is
/// inserted at its end or completed in place, and survives a reopen.
#[tokio::test]
async fn wire_facts_are_kept_with_the_row() {
    use crate::proxy::WireFacts;
    let facts = WireFacts {
        resent: true,
        downgraded: true,
        cert_error: Some("expired certificate".into()),
        request_trailers: vec!["x-sum: 1".into()],
        response_trailers: vec!["grpc-status: 0".into(), "grpc-message: ".into()],
        via: Some("socks5://127.0.0.1:1080".into()),
        refused: true,
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let mut told = exchange(1, "a.example", "GET", "/", 200, "text/plain", b"x");
    told.wire = facts.clone();
    let plain = exchange(2, "a.example", "GET", "/", 200, "text/plain", b"x");
    let mut rows: Vec<NewEntry> = [told.clone(), plain]
        .into_iter()
        .map(NewEntry::from_exchange)
        .collect();
    rows.push(NewEntry::pending(exchange(
        3,
        "a.example",
        "GET",
        "/",
        200,
        "text/plain",
        b"x",
    )));
    let stored = store.insert(rows).await.unwrap();
    let done = store
        .complete(stored[2].id, NewEntry::from_exchange(told))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(done.wire, facts, "completed in place");
    drop(store);
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    for (row, want) in stored.iter().zip([true, false, true]) {
        let rec = store.get(row.id).await.unwrap().unwrap();
        assert_eq!(rec.summary.wire.resent, want, "row {}", row.id.0);
        assert_eq!(rec.summary.wire.refused, want, "row {}", row.id.0);
    }
    let ids: Vec<HistoryId> = stored.iter().map(|s| s.id).collect();
    let refused = store.refused_rows(ids.clone()).await.unwrap();
    assert_eq!(refused, [ids[0], ids[2]].into());
}

/// Rows of earlier versions have no such line, those of later ones may have
/// lines this version does not know.
#[test]
fn wire_facts_read_old_and_newer_text() {
    use crate::proxy::WireFacts;
    let old = WireFacts::from_text("resent\nvia: http://p.test:3128");
    assert!(old.resent && !old.refused);
    assert_eq!(old.via.as_deref(), Some("http://p.test:3128"));
    let newer = WireFacts::from_text("later: 1\nrefused: 407\nrefused: 499\nvia: http://p.test");
    assert!(newer.refused);
    assert_eq!(newer.via.as_deref(), Some("http://p.test"));
    assert!(!WireFacts::from_text("refused: 499").refused);
    // What a server wrote does not count as the line.
    assert!(!WireFacts::from_text("response-trailer: refused: 407").refused);
}
