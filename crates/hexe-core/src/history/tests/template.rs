//! Template refinement in the store (PS4, `docs/design/piece-store.md`
//! §12): a response's new body pieces are cut at the difference from the
//! endpoint's previous response. Every byte read back is the byte stored,
//! reference counts stay exact, and the unchanged parts are stored once.
//!
//! All traffic here is synthetic, generated in the test.

use proptest::prelude::*;

use super::*;

/// `len` bytes of words from `seed`.
fn words(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed | 1;
    let list: [&[u8]; 8] = [
        b"alpha ", b"beta ", b"<p>", b"</p>\n", b"copper ", b"gamma ", b"linen ", b"delta ",
    ];
    let mut out = Vec::with_capacity(len + 8);
    while out.len() < len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.extend_from_slice(list[(x % 8) as usize]);
    }
    out.truncate(len);
    out
}

/// An exchange of endpoint `path` answered with `body`.
fn page_exchange(i: usize, path: &str, body: &[u8]) -> ProxyExchange {
    let req = format!("GET {path}?n={i} HTTP/1.1\r\nHost: shop.example\r\n\r\n");
    let mut resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nX-Request-Id: {i:08}\r\n\
         Content-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    resp.extend_from_slice(body);
    exchange_raw(
        i as u64 + 1,
        Scheme::Https,
        "shop.example",
        req.as_bytes(),
        Some(&resp),
    )
}

/// A 24 KiB page with a per-response token in the middle.
fn page(i: usize) -> Vec<u8> {
    let mut body = words(7, 24 * 1024);
    let token = format!(
        "<i>csrf {:016x} at {i}</i>",
        (i as u64).wrapping_mul(0x9e37_79b9)
    );
    body.splice(12_000..12_000, token.bytes());
    body
}

/// Bytes the file keeps for body pieces (as stored, packed or not).
fn body_bytes(conn: &rusqlite::Connection) -> i64 {
    conn.query_row(
        "SELECT coalesce(sum(length(bytes)), 0) FROM pieces",
        [],
        |r| r.get(0),
    )
    .unwrap()
}

/// Inserts `pages` as responses of one endpoint (or each of its own when
/// `own_endpoint`) into a new file store, packed; returns the store, its
/// path's directory and the body bytes it keeps.
async fn store_pages(own_endpoint: bool, n: usize) -> (HistoryStore, tempfile::TempDir, i64) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    store.set_background_packing(false);
    for i in 0..n {
        let path = if own_endpoint {
            format!("/page-{i}")
        } else {
            "/page".to_owned()
        };
        // Single inserts and a batch: both paths refine.
        let x = page_exchange(i, &path, &page(i));
        if i % 3 == 0 {
            store
                .insert(vec![
                    NewEntry::from_exchange(x),
                    NewEntry::from_exchange(page_exchange(i + 1000, "/other", b"tiny")),
                ])
                .await
                .unwrap();
        } else {
            store
                .insert(vec![NewEntry::from_exchange(x)])
                .await
                .unwrap();
        }
    }
    store.pack_pending().await.unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    assert_piece_integrity(&conn);
    let bytes = body_bytes(&conn);
    (store, dir, bytes)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn responses_of_one_endpoint_share_what_did_not_change() {
    let (store, dir, refined) = store_pages(false, 12).await;
    let (_plain_store, _plain_dir, plain) = store_pages(true, 12).await;
    // Twelve pages with one changing token: the plain cut stores the piece
    // around the token twelve times, refinement only the token.
    assert!(
        refined * 10 < plain * 8,
        "refined {refined} B against plain {plain} B"
    );
    // Every byte reads back.
    let rows = store
        .query(HistoryQuery {
            limit: u32::MAX,
            ..HistoryQuery::default()
        })
        .await
        .unwrap();
    let mut pages = 0;
    for r in &rows {
        let rec = store.get(r.id).await.unwrap().unwrap();
        let resp = rec.response.unwrap();
        let req = rec.request.as_bytes().to_vec();
        let Some(i) = std::str::from_utf8(&req)
            .unwrap()
            .split("?n=")
            .nth(1)
            .and_then(|s| s.split(' ').next())
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&i| i < 1000)
        else {
            continue;
        };
        let want = page_exchange(i, "/page", &page(i));
        assert_eq!(
            resp.as_bytes(),
            want.response.unwrap().as_bytes(),
            "row {i}"
        );
        pages += 1;
    }
    assert_eq!(pages, 12);
    // Search finds the token of one response only, and a needle across
    // the token's edges.
    let token = format!("csrf {:016x} at 5<", 5u64.wrapping_mul(0x9e37_79b9));
    let query = |needle: &str| HistoryQuery {
        text: Some(needle.to_owned()),
        search_bodies: true,
        limit: u32::MAX,
        ..HistoryQuery::default()
    };
    assert_eq!(store.query(query(&token)).await.unwrap().len(), 1);
    let around = String::from_utf8(page(5)[11_990..12_040].to_vec()).unwrap();
    assert_eq!(store.query(query(&around)).await.unwrap().len(), 1);

    // The template's pieces go away (deletes): the next response is
    // stored without them, still exactly, and the counts stay right.
    let all: Vec<HistoryId> = rows.iter().map(|r| r.id).collect();
    store.delete(all).await.unwrap();
    store
        .insert(vec![NewEntry::from_exchange(page_exchange(
            50,
            "/page",
            &page(50),
        ))])
        .await
        .unwrap();
    let conn = rusqlite::Connection::open(dir.path().join("h.db")).unwrap();
    assert_piece_integrity(&conn);
    let rows = store.query(HistoryQuery::default()).await.unwrap();
    let rec = store.get(rows[0].id).await.unwrap().unwrap();
    let want = page_exchange(50, "/page", &page(50));
    assert_eq!(
        rec.response.unwrap().as_bytes(),
        want.response.unwrap().as_bytes()
    );
}

#[tokio::test]
async fn a_completed_pending_row_is_refined_too() {
    let store = mem().await;
    let first = page_exchange(1, "/p", &page(1));
    store
        .insert(vec![NewEntry::from_exchange(first)])
        .await
        .unwrap();
    let second = page_exchange(2, "/p", &page(2));
    let mut pending = second.clone();
    pending.response = None;
    let row = store
        .insert(vec![NewEntry::pending(pending)])
        .await
        .unwrap()
        .remove(0);
    store
        .complete(row.id, NewEntry::from_exchange(second.clone()))
        .await
        .unwrap()
        .unwrap();
    let rec = store.get(row.id).await.unwrap().unwrap();
    assert_eq!(
        rec.response.unwrap().as_bytes(),
        second.response.unwrap().as_bytes()
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]

    /// Arbitrary edits of a shared body, one response after another at one
    /// endpoint: every response reads back byte for byte and every piece's
    /// reference count is exact.
    #[test]
    fn refined_responses_read_back_byte_for_byte(
        seed in 1u64..1000,
        len in 0usize..20_000,
        edits in proptest::collection::vec(
            (0usize..20_000, proptest::collection::vec(any::<u8>(), 0..300), 0usize..300),
            1..10,
        ),
    ) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("h.db");
            let store = HistoryStore::open(&path, StoreOptions::default())
                .await
                .unwrap();
            let mut body = words(seed, len);
            let mut bodies = vec![body.clone()];
            for (at, insert, remove) in &edits {
                let at = (*at).min(body.len());
                let end = (at + remove).min(body.len());
                body.splice(at..end, insert.iter().copied());
                bodies.push(body.clone());
            }
            let mut want = Vec::new();
            for (i, b) in bodies.iter().enumerate() {
                let x = page_exchange(i, "/e", b);
                want.push(x.response.clone().unwrap().as_bytes().to_vec());
                let row = store.insert(vec![NewEntry::from_exchange(x)]).await.unwrap();
                let rec = store.get(row[0].id).await.unwrap().unwrap();
                assert_eq!(rec.response.unwrap().as_bytes(), want[i].as_slice());
            }
            store.pack_pending().await.unwrap();
            assert_piece_integrity(&rusqlite::Connection::open(&path).unwrap());
            let rows = store
                .query(HistoryQuery { limit: u32::MAX, ..HistoryQuery::default() })
                .await
                .unwrap();
            for r in rows {
                let rec = store.get(r.id).await.unwrap().unwrap();
                let got = rec.response.unwrap().as_bytes().to_vec();
                assert!(want.contains(&got));
            }
        });
    }
}

/// QA-PS4-1: a body of repeated `A U_i B` triples, `A` and `B` being the
/// template's first and second-to-last pieces, made every one of its
/// ~400 regions read back and compare ~240 KiB of the template (about
/// 100 MB for a 4 MiB response; 221 ms against 21 ms at another endpoint,
/// release). Each template piece is now read once a message and the bytes
/// read and copied stay within twice the body plus a slack, at most 8 MiB.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn template_reads_are_bounded_by_the_body() {
    use crate::pieces::chunks;
    use crate::pieces::recipe::classify_body;
    let params = super::super::piecestore::store_params();
    let cut = |b: &[u8]| -> Vec<std::ops::Range<usize>> {
        chunks(b, params.cut.for_class(classify_body(b))).collect()
    };
    let t = words(11, 250 * 1024);
    let q = cut(&t);
    let a = t[q[0].clone()].to_vec();
    let b = t[q[q.len() - 2].clone()].to_vec();
    let mut body = Vec::new();
    let mut i = 0u64;
    while body.len() < 4 << 20 {
        let fresh = words(5000 + i, 40 * 1024);
        let u = fresh[cut(&fresh)[0].clone()].to_vec();
        body.extend_from_slice(&a);
        body.extend_from_slice(&u);
        body.extend_from_slice(&b);
        i += 1;
    }
    let mut took_ms = Vec::new();
    for same in [false, true] {
        let store = mem().await;
        store.set_background_packing(false);
        store
            .insert(vec![NewEntry::from_exchange(page_exchange(1, "/h", &t))])
            .await
            .unwrap();
        store.pack_pending().await.unwrap();
        let before = store.template_bytes_read();
        let path = if same { "/h" } else { "/other" };
        let x = page_exchange(2, path, &body);
        let want = x.response.clone().unwrap().as_bytes().to_vec();
        let t0 = Instant::now();
        let row = store
            .insert(vec![NewEntry::from_exchange(x)])
            .await
            .unwrap();
        let took = t0.elapsed();
        let read = store.template_bytes_read() - before;
        let rec = store.get(row[0].id).await.unwrap().unwrap();
        assert_eq!(rec.response.unwrap().as_bytes(), want.as_slice());
        eprintln!("same endpoint {same}: insert {took:?}, template bytes read {read}");
        took_ms.push(took.as_secs_f64() * 1000.0);
        if same {
            // Refined, within the budget: 2 x body + 128 KiB, at most 8 MiB.
            assert!(read > 0, "refinement ran");
            assert!(read <= 8 << 20, "read {read} B of the template");
            assert!(read as usize <= 2 * body.len() + (128 << 10));
        } else {
            assert_eq!(read, 0);
        }
    }
    eprintln!(
        "refined insert {:.0} ms against plain {:.0} ms",
        took_ms[1], took_ms[0]
    );
}

/// A compressed body (declared or by its magic) is cut plainly, whatever
/// the endpoint's template.
#[tokio::test]
async fn compressed_bodies_are_not_refined() {
    let store = mem().await;
    let gz = |i: usize| {
        let mut body = b"\x1f\x8b\x08\x00".to_vec();
        body.extend_from_slice(&page(i));
        body
    };
    for i in 0..3 {
        store
            .insert(vec![NewEntry::from_exchange(page_exchange(
                i,
                "/z",
                &gz(i),
            ))])
            .await
            .unwrap();
    }
    assert_eq!(store.template_bytes_read(), 0);
    // The same bodies without the magic are refined.
    for i in 0..3 {
        store
            .insert(vec![NewEntry::from_exchange(page_exchange(
                i,
                "/t",
                &page(i),
            ))])
            .await
            .unwrap();
    }
    assert!(store.template_bytes_read() > 0);
}

/// Pieces referenced more than once, and the bytes body pieces keep.
fn sharing(conn: &rusqlite::Connection) -> (i64, i64) {
    let shared = conn
        .query_row("SELECT count(*) FROM pieces WHERE refcount > 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    (shared, body_bytes(conn))
}

/// A v8 file whose responses repeat endpoints is refined while it is
/// migrated (rows are walked in id order, as they were inserted): more
/// shared pieces and fewer body bytes than the same bodies at endpoints of
/// their own, and every message reads back with its SHA-256.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_migrated_v8_file_is_refined() {
    use sha2::{Digest, Sha256};
    let mut out = Vec::new();
    for own in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.sqlite");
        let entries: Vec<NewEntry> = (0..12)
            .map(|i| {
                let p = if own {
                    format!("/page-{i}")
                } else {
                    "/page".to_owned()
                };
                NewEntry::from_exchange(page_exchange(i, &p, &page(i)))
            })
            .collect();
        super::pieces::v8_file(&path, &entries);
        let store = HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
        for (i, e) in entries.iter().enumerate() {
            let rec = store.get(HistoryId(i as i64 + 1)).await.unwrap().unwrap();
            let (got, want) = (rec.response.unwrap(), e.response.clone().unwrap());
            assert_eq!(
                Sha256::digest(got.as_bytes()),
                Sha256::digest(want.as_bytes()),
                "row {i}"
            );
            assert_eq!(rec.request.as_bytes(), e.request.as_bytes());
        }
        store.pack_pending().await.unwrap();
        let conn = rusqlite::Connection::open(&path).unwrap();
        assert_piece_integrity(&conn);
        out.push(sharing(&conn));
    }
    let ((shared, bytes), (shared_plain, bytes_plain)) = (out[0], out[1]);
    assert!(
        shared > shared_plain,
        "shared pieces {shared} against {shared_plain}"
    );
    assert!(
        bytes * 10 < bytes_plain * 8,
        "body bytes {bytes} against {bytes_plain}"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]

    /// Body search over refined layouts finds what a full scan of the
    /// bytes finds (`find_ci`): responses of one endpoint edited from one
    /// base, needles across the edits' edges (where the splits fall),
    /// case flipped, or absent.
    #[test]
    fn search_over_refined_layouts_equals_a_scan(
        seed in 1u64..1000,
        len in 1usize..16_000,
        edits in proptest::collection::vec(
            (0usize..16_000, proptest::collection::vec(32u8..127, 0..40), 0usize..60),
            1..6,
        ),
        picks in proptest::collection::vec(
            (0usize..16, 0usize..64, 1usize..48, any::<bool>()),
            8..24,
        ),
    ) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let store = mem().await;
            let base = words(seed, len);
            let mut bodies = vec![base.clone()];
            let mut edges = Vec::new();
            for (at, insert, remove) in &edits {
                let mut body = base.clone();
                let at = (*at).min(body.len());
                let end = (at + remove).min(body.len());
                body.splice(at..end, insert.iter().copied());
                edges.push((bodies.len(), at, at + insert.len()));
                bodies.push(body);
            }
            for (i, b) in bodies.iter().enumerate() {
                store
                    .insert(vec![NewEntry::from_exchange(page_exchange(i, "/s", b))])
                    .await
                    .unwrap();
            }
            let rows = super::pieces::stored(&store).await;
            let columns = super::pieces::columns(&store).await;
            let mut needles = vec!["absent-needle-zz".to_owned()];
            for (k, back, n, flip) in &picks {
                let (row, a, b) = edges[k % edges.len()];
                let body = &bodies[row];
                // Start before an edge of the edit and run across it.
                let edge = if k % 2 == 0 { a } else { b };
                let start = edge.saturating_sub(back % (n + 1)).min(body.len());
                let end = (start + n).min(body.len());
                let mut needle = body[start..end].to_vec();
                if *flip {
                    needle.make_ascii_uppercase();
                }
                if let Ok(s) = String::from_utf8(needle) {
                    if !s.trim().is_empty() {
                        needles.push(s);
                    }
                }
            }
            for needle in needles {
                let want = super::pieces::brute(&rows, &columns, &needle, true);
                let got = ids(&store, super::pieces::text_query(&needle, true)).await;
                assert_eq!(got, want, "needle {needle:?}");
            }
        });
    }
}
