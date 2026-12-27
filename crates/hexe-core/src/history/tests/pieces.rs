//! The piece store (PS3, `docs/design/piece-store.md`): search equals a
//! brute-force scan of the stored bytes, reference counts stay exact, the
//! v8 → v9 migration is checked and reversible by its copy, and a damaged
//! file is an error, never a panic or other bytes.
//!
//! All traffic here is synthetic, generated from fixed seeds.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};

use super::*;
use crate::history::entry::{derive, find_ci};
use crate::history::migrate_pieces::backup_path;
use crate::pieces::PieceId;

/// A stored row as `get` returns it: `(id, request, response)`.
type Stored = (i64, Vec<u8>, Option<Vec<u8>>);

/// A xorshift64 generator: the same bytes on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    /// `len` bytes of mixed-case words.
    fn words(&mut self, len: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(len + 12);
        while out.len() < len {
            let mut bits = self.next();
            let word = 2 + (bits & 7) as usize;
            bits >>= 3;
            for _ in 0..word {
                let c = b'a' + (bits % 26) as u8;
                bits /= 26;
                out.push(if bits & 1 == 1 {
                    c.to_ascii_uppercase()
                } else {
                    c
                });
                bits >>= 1;
            }
            out.push(if bits & 7 == 0 { b'\n' } else { b' ' });
        }
        out.truncate(len);
        out
    }

    /// `len` arbitrary bytes (NUL and invalid UTF-8 included).
    fn binary(&mut self, len: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(len + 8);
        while out.len() < len {
            out.extend_from_slice(&self.next().to_le_bytes());
        }
        out.truncate(len);
        out
    }
}

const HOSTS: [&str; 3] = ["shop.example", "api.example", "cdn.example"];

/// A layout every HTML response shares (several body pieces long), so
/// bodies deduplicate and matches fall on shared pieces and on seams.
fn layout() -> Vec<u8> {
    let mut out =
        b"<!doctype html><html><head><title>Synthetic Shop</title></head><body>\n".to_vec();
    out.extend_from_slice(&Rng(0x51ab_1e5e).words(14_000));
    out.extend_from_slice(b"\n<main id=\"content\">");
    out
}

/// One synthetic exchange: host, request, response. Heads hold no NUL and
/// no cased non-ASCII letters (the trigram index folds those; the oracle
/// is the byte search), bodies hold anything.
fn synth(rng: &mut Rng, i: usize, layout: &[u8]) -> (&'static str, Vec<u8>, Option<Vec<u8>>) {
    let host = HOSTS[i % HOSTS.len()];
    let unique = rng.next();
    let post = i % 4 == 1;
    let body = if post {
        let mut b = format!("csrf={unique:016x}&comment=").into_bytes();
        let n = rng.below(6000);
        b.extend_from_slice(&rng.words(n));
        b
    } else {
        Vec::new()
    };
    let mut req = format!(
        "{} /item/{}/view?ref=R{:x} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Mozilla/5.0 (Synthetic; rv:1)\r\n\
         Accept: text/html,*/*;q=0.8\r\nCookie: sid={unique:016x}; theme=dark\r\nX-Trace: \u{65e5}\u{672c}\u{8a9e}-{}\r\n",
        if post { "POST" } else { "GET" },
        i % 17,
        unique & 0xfff,
        i % 5,
    )
    .into_bytes();
    if post {
        req.extend_from_slice(format!("Content-Length: {}\r\n", body.len()).as_bytes());
    }
    req.extend_from_slice(b"\r\n");
    req.extend_from_slice(&body);

    let kind = i % 7;
    if kind == 6 {
        return (host, req, None);
    }
    let (ctype, body): (&str, Vec<u8>) = match kind {
        0..=2 => {
            let mut b = layout.to_vec();
            b.extend_from_slice(format!("<p>order {unique:016x} Token-{:04}</p>", i).as_bytes());
            let n = rng.below(9000);
            b.extend_from_slice(&rng.words(n));
            b.extend_from_slice(
                b"</main><footer>Synthetic Footer (c) Example</footer></body></html>",
            );
            ("text/html; charset=utf-8", b)
        }
        3 => ("application/octet-stream", {
            let n = 1 + rng.below(40_000);
            rng.binary(n)
        }),
        4 => (
            "application/json",
            format!("{{\"id\":{i},\"ok\":true,\"n\":\"{unique:x}\"}}").into_bytes(),
        ),
        _ => ("text/plain", Vec::new()),
    };
    let mut resp = format!(
        "HTTP/1.1 200 OK\r\nServer: synth/1.0\r\nContent-Type: {ctype}\r\nSet-Cookie: t={unique:016x}; Path=/\r\n"
    )
    .into_bytes();
    // A header value that is not UTF-8.
    resp.extend_from_slice(b"X-Raw: \xff\xfe-");
    resp.extend_from_slice(
        format!("{}\r\nContent-Length: {}\r\n\r\n", i % 3, body.len()).as_bytes(),
    );
    resp.extend_from_slice(&body);
    (host, req, Some(resp))
}

fn exchange_of(i: usize, host: &str, req: &[u8], resp: Option<&[u8]>) -> ProxyExchange {
    exchange_raw(i as u64 + 1, Scheme::Https, host, req, resp)
}

/// What the store holds, read back through `get`: `(id, request, response)`.
pub(super) async fn stored(store: &HistoryStore) -> Vec<Stored> {
    let rows = store
        .query(HistoryQuery {
            limit: u32::MAX,
            ..HistoryQuery::default()
        })
        .await
        .unwrap();
    let mut out = Vec::new();
    for r in rows {
        let rec = store.get(r.id).await.unwrap().unwrap();
        out.push((
            r.id.0,
            rec.request.as_bytes().to_vec(),
            rec.response.map(|m| m.as_bytes().to_vec()),
        ));
    }
    out
}

/// The head of a message as the search sees it.
fn head_of(bytes: &[u8], request: bool) -> &[u8] {
    let msg = if request {
        HttpMessage::request(bytes.to_vec())
    } else {
        HttpMessage::response(bytes.to_vec())
    };
    &bytes[..msg.body_span().start]
}

/// Host and URL column of every row (the text filter matches them too).
pub(super) async fn columns(
    store: &HistoryStore,
) -> std::collections::HashMap<i64, (String, String)> {
    store
        .query(HistoryQuery {
            limit: u32::MAX,
            ..HistoryQuery::default()
        })
        .await
        .unwrap()
        .into_iter()
        .map(|r| (r.id.0, (r.host, r.url)))
        .collect()
}

/// The oracle: a byte scan of what `get` returns, plus the row's host
/// (any needle) and URL column (needles of three characters and more), as
/// the filter has always matched them.
pub(super) fn brute(
    rows: &[Stored],
    columns: &std::collections::HashMap<i64, (String, String)>,
    needle: &str,
    bodies: bool,
) -> Vec<i64> {
    let n = needle.as_bytes();
    let indexed = needle.chars().count() >= 3 && !needle.contains('\0');
    rows.iter()
        .filter(|(id, req, resp)| {
            let (host, url) = &columns[id];
            if find_ci(host.as_bytes(), n).is_some()
                || (indexed && find_ci(url.as_bytes(), n).is_some())
            {
                return true;
            }
            if bodies {
                find_ci(req, n).is_some() || resp.as_ref().is_some_and(|r| find_ci(r, n).is_some())
            } else {
                find_ci(head_of(req, true), n).is_some()
                    || resp
                        .as_ref()
                        .is_some_and(|r| find_ci(head_of(r, false), n).is_some())
            }
        })
        .map(|(id, _, _)| *id)
        .collect()
}

pub(super) fn text_query(needle: &str, bodies: bool) -> HistoryQuery {
    HistoryQuery {
        text: Some(needle.to_owned()),
        search_bodies: bodies,
        limit: u32::MAX,
        ..HistoryQuery::default()
    }
}

/// Needles for `rows`: slices of the stored bytes of many lengths (inside
/// pieces, across seams, across the head/body boundary, longer than a
/// piece), with their case flipped at random; slices that join the end of
/// a request to the start of its response (must not match through the
/// joint); one and two bytes; non-ASCII; absent.
fn needles(rng: &mut Rng, rows: &[Stored]) -> Vec<String> {
    let mut out: BTreeSet<String> = BTreeSet::new();
    for fixed in [
        "a",
        "Z",
        "=",
        "\n",
        "\0",
        "ok",
        "\r\n",
        ": ",
        "sid=",
        "HOST: shop",
        "synthetic footer",
        "Token-0003",
        "\u{65e5}\u{672c}",
        "\u{65e5}\u{672c}\u{8a9e}-2",
        "\u{8a9e}",
        "text/html",
        "not-in-any-message-at-all",
        "zq",
        "200 OK\r\nServer: synth/1.0\r\nContent-Type",
        "\r\n\r\n<!doctype",
        "dark\r\nX-Trace",
        "</html>",
        "Synthetic Shop</title></head><body>\n",
    ] {
        out.insert(fixed.to_owned());
    }
    let flip = |rng: &mut Rng, s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphabetic() && rng.next() & 1 == 1 {
                    if c.is_ascii_lowercase() {
                        c.to_ascii_uppercase()
                    } else {
                        c.to_ascii_lowercase()
                    }
                } else {
                    c
                }
            })
            .collect()
    };
    let lens = [
        1usize, 2, 3, 4, 7, 16, 40, 64, 65, 70, 200, 3000, 6000, 9000,
    ];
    for round in 0..160 {
        let (_, req, resp) = &rows[rng.below(rows.len())];
        let msg = match resp {
            Some(r) if round % 3 != 0 => r,
            _ => req,
        };
        if msg.is_empty() {
            continue;
        }
        let len = lens[round % lens.len()].min(msg.len());
        // Every fourth needle straddles the end of the head.
        let split = head_of(msg, std::ptr::eq(msg, req)).len();
        let start = if round % 4 == 3 && split > 2 && split + 2 < msg.len() {
            split
                .saturating_sub(1 + rng.below(len.max(2) - 1))
                .min(msg.len() - len)
        } else {
            rng.below(msg.len() - len + 1)
        };
        if let Ok(s) = std::str::from_utf8(&msg[start..start + len]) {
            out.insert(flip(rng, s));
        }
    }
    // The end of a request joined to the start of its response.
    for (_, req, resp) in rows.iter().take(6) {
        if let Some(resp) = resp {
            let tail = &req[req.len().saturating_sub(6)..];
            let head = &resp[..resp.len().min(9)];
            if let (Ok(a), Ok(b)) = (std::str::from_utf8(tail), std::str::from_utf8(head)) {
                out.insert(format!("{a}{b}"));
                out.insert(format!("{a}\n{b}"));
            }
        }
    }
    out.into_iter().filter(|n| !n.is_empty()).collect()
}

/// Every needle, head search and body search: the store's rows (page,
/// count, tally and facet pass alike) are the oracle's.
async fn assert_search_is_brute_force(store: &HistoryStore, seed: u64, label: &str) {
    let rows = stored(store).await;
    if rows.is_empty() {
        for bodies in [false, true] {
            assert!(
                ids(store, text_query("a", bodies)).await.is_empty(),
                "{label}"
            );
        }
        return;
    }
    let columns = columns(store).await;
    let list = needles(&mut Rng(seed), &rows);
    assert!(list.len() > 100, "{label}: {} needles", list.len());
    let mut matched_some = 0usize;
    for (at, needle) in list.iter().enumerate() {
        for bodies in [false, true] {
            let want = brute(&rows, &columns, needle, bodies);
            let got = ids(store, text_query(needle, bodies)).await;
            assert_eq!(got, want, "{label}: needle {needle:?} (bodies: {bodies})");
            matched_some += usize::from(!want.is_empty());
            if at % 9 == 0 {
                let tally = store
                    .tally_matching(text_query(needle, bodies), None)
                    .await
                    .unwrap();
                assert_eq!(
                    tally.matched,
                    want.len() as u64,
                    "{label}: tally {needle:?}"
                );
                let facets = store
                    .facets(text_query(needle, bodies), FACET_SCAN_CAP)
                    .await
                    .unwrap();
                assert_eq!(
                    facets.scanned,
                    want.len() as u64,
                    "{label}: facets {needle:?}"
                );
            }
        }
    }
    assert!(matched_some > 60, "{label}: the needles find something");
}

/// Inserts `n` synthetic exchanges (every eleventh as a pending row).
/// Returns the ids of the pending rows with the exchange that ends them.
async fn fill(
    store: &HistoryStore,
    rng: &mut Rng,
    from: usize,
    n: usize,
) -> Vec<(HistoryId, ProxyExchange)> {
    let layout = layout();
    let mut pending = Vec::new();
    let mut batch = Vec::new();
    let mut ends = Vec::new();
    for i in from..from + n {
        let (host, req, resp) = synth(rng, i, &layout);
        if i % 11 == 5 {
            batch.push(NewEntry::pending(exchange_of(i, host, &req, None)));
            ends.push(Some(exchange_of(i, host, &req, resp.as_deref())));
        } else {
            batch.push(NewEntry::from_exchange(exchange_of(
                i,
                host,
                &req,
                resp.as_deref(),
            )));
            ends.push(None);
        }
        // Uneven batches: single inserts and bigger ones.
        if batch.len() > i % 9 {
            let rows = store.insert(std::mem::take(&mut batch)).await.unwrap();
            for (row, end) in rows.iter().zip(ends.drain(..)) {
                if let Some(end) = end {
                    pending.push((row.id, end));
                }
            }
        }
    }
    let rows = store.insert(batch).await.unwrap();
    for (row, end) in rows.iter().zip(ends) {
        if let Some(end) = end {
            pending.push((row.id, end));
        }
    }
    pending
}

async fn search_matches_brute_force_through_a_session(store: HistoryStore, raw: Option<&Path>) {
    let check = |label: &'static str| {
        if let Some(path) = raw {
            assert_piece_integrity(&rusqlite::Connection::open(path).unwrap());
        }
        label
    };
    let mut rng = Rng(0x00c0_ffee_1234_5678);
    let pending = fill(&store, &mut rng, 0, 120).await;
    assert!(pending.len() >= 8);
    assert_search_is_brute_force(&store, 1, check("after inserts")).await;

    // Pending rows get their end: recipes replaced in place.
    for (id, end) in &pending {
        let done = store
            .complete(*id, NewEntry::from_exchange(end.clone()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(done.id, *id);
    }
    assert_search_is_brute_force(&store, 2, check("after complete")).await;

    // Deletes: every third row.
    let all = stored(&store).await;
    let gone: Vec<HistoryId> = all
        .iter()
        .filter(|(id, _, _)| id % 3 == 0)
        .map(|(id, _, _)| HistoryId(*id))
        .collect();
    assert_eq!(store.delete(gone.clone()).await.unwrap(), gone.len());
    assert_search_is_brute_force(&store, 3, check("after deletes")).await;

    // More rows after the deletes (shared pieces come back, some were
    // collected), then everything again.
    fill(&store, &mut rng, 200, 40).await;
    assert_search_is_brute_force(&store, 4, check("after more inserts")).await;

    store.clear().await.unwrap();
    assert_search_is_brute_force(&store, 5, check("after clear")).await;
    if let Some(path) = raw {
        let conn = rusqlite::Connection::open(path).unwrap();
        let left: i64 = conn
            .query_row(
                "SELECT (SELECT count(*) FROM head_pieces) + (SELECT count(*) FROM pieces) \
                 + (SELECT count(*) FROM head_fts) + (SELECT count(*) FROM messages)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0, "a clear leaves no piece behind");
    }
    fill(&store, &mut rng, 300, 30).await;
    assert_search_is_brute_force(&store, 6, check("after clear and inserts")).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn search_equals_a_brute_force_scan_in_a_file_store() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    search_matches_brute_force_through_a_session(store, Some(&path)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn search_equals_a_brute_force_scan_in_memory() {
    search_matches_brute_force_through_a_session(mem().await, None).await;
}

/// A kept hit set is extended, not trusted blindly: rows inserted after
/// it, a pending row whose end brings the needle, a completed row that
/// loses it and deleted rows are all reflected by the next query.
#[tokio::test]
async fn a_kept_hit_set_follows_inserts_completes_and_deletes() {
    for bodies in [false, true] {
        let store = mem().await;
        let q = || text_query("x-mark: wanted", bodies);
        let with = b"HTTP/1.1 200 OK\r\nX-Mark: wanted\r\n\r\nbody".as_slice();
        let without = b"HTTP/1.1 200 OK\r\nX-Mark: other\r\n\r\nbody".as_slice();
        let req = b"GET / HTTP/1.1\r\nHost: k.example\r\n\r\n".as_slice();
        let a = insert(
            &store,
            vec![exchange_raw(1, Scheme::Http, "k.example", req, Some(with))],
        )
        .await;
        assert_eq!(ids(&store, q()).await, vec![a[0].id.0]);
        assert_eq!(store.text_sets_kept(), 1);
        // A row after the set was kept.
        let b = insert(
            &store,
            vec![exchange_raw(2, Scheme::Http, "k.example", req, Some(with))],
        )
        .await;
        assert_eq!(ids(&store, q()).await, vec![a[0].id.0, b[0].id.0]);
        // A pending row: no match until its end brings the needle.
        let p = store
            .insert(vec![NewEntry::pending(exchange_raw(
                3,
                Scheme::Http,
                "k.example",
                req,
                None,
            ))])
            .await
            .unwrap();
        assert_eq!(ids(&store, q()).await, vec![a[0].id.0, b[0].id.0]);
        store
            .complete(
                p[0].id,
                NewEntry::from_exchange(exchange_raw(
                    3,
                    Scheme::Http,
                    "k.example",
                    req,
                    Some(with),
                )),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ids(&store, q()).await,
            vec![a[0].id.0, b[0].id.0, p[0].id.0]
        );
        // A pending row that matches through its request, then ends with a
        // request that does not.
        let marked = b"GET / HTTP/1.1\r\nHost: k.example\r\nX-Mark: wanted\r\n\r\n".as_slice();
        let p2 = store
            .insert(vec![NewEntry::pending(exchange_raw(
                4,
                Scheme::Http,
                "k.example",
                marked,
                None,
            ))])
            .await
            .unwrap();
        assert_eq!(ids(&store, q()).await.len(), 4);
        store
            .complete(
                p2[0].id,
                NewEntry::from_exchange(exchange_raw(
                    4,
                    Scheme::Http,
                    "k.example",
                    req,
                    Some(without),
                )),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ids(&store, q()).await,
            vec![a[0].id.0, b[0].id.0, p[0].id.0]
        );
        store.delete(vec![b[0].id]).await.unwrap();
        assert_eq!(ids(&store, q()).await, vec![a[0].id.0, p[0].id.0]);
        assert_eq!(store.text_sets_kept(), 1, "one set, extended");
        store.clear().await.unwrap();
        assert!(ids(&store, q()).await.is_empty());
    }
}

/// Heads the old index did not hold line by line: a line longer than a
/// head piece, more lines than the head cutter takes, more than 64 KiB.
/// The head search answers as the old 64 KiB head text did.
#[tokio::test]
async fn odd_heads_are_searched_as_the_old_head_text_was() {
    let store = mem().await;
    // 1: one 20 KiB header line; the needle straddles the 8 KiB piece cut.
    let mut long_line = b"GET /long HTTP/1.1\r\nHost: o.example\r\nX-Long: ".to_vec();
    let at = long_line.len();
    long_line.extend(std::iter::repeat_n(b'a', 20_000));
    let cut = crate::pieces::head::MAX_LINE - b"X-Long: ".len();
    long_line[at + cut - 4..at + cut + 4].copy_from_slice(b"STRADDLE");
    long_line.extend_from_slice(b"\r\n\r\n");
    // 2: 700 short header lines (the cutter stops at 512), needle in #650.
    let mut many = b"GET /many HTTP/1.1\r\nHost: o.example\r\n".to_vec();
    for i in 0..700 {
        many.extend_from_slice(format!("X-H{i}: v{i}\r\n").as_bytes());
    }
    many.extend_from_slice(b"\r\nBODYONLY-marker");
    // 3: a head over 64 KiB; one needle early, one past the old cap.
    let mut huge = b"GET /huge HTTP/1.1\r\nHost: o.example\r\nX-Early: early-marker\r\n".to_vec();
    for i in 0..40 {
        huge.extend_from_slice(format!("X-Pad{i}: ").as_bytes());
        huge.extend(std::iter::repeat_n(b'p', 2000));
        huge.extend_from_slice(b"\r\n");
    }
    assert!(huge.len() > 70_000);
    huge.extend_from_slice(b"X-Late: late-marker\r\n\r\n");
    let rows = insert(
        &store,
        vec![
            exchange_raw(1, Scheme::Http, "o.example", &long_line, None),
            exchange_raw(2, Scheme::Http, "o.example", &many, None),
            exchange_raw(3, Scheme::Http, "o.example", &huge, None),
        ],
    )
    .await;
    let (long_id, many_id, huge_id) = (rows[0].id.0, rows[1].id.0, rows[2].id.0);
    for r in &rows {
        let rec = store.get(r.id).await.unwrap().unwrap();
        assert_eq!(rec.request.len() as u64, r.request_len);
    }
    let head = |needle: &str| text_query(needle, false);
    assert_eq!(ids(&store, head("straddle")).await, vec![long_id]);
    assert_eq!(ids(&store, head("aSTRADDLEa")).await, vec![long_id]);
    assert_eq!(ids(&store, head("x-h650: V650")).await, vec![many_id]);
    assert_eq!(ids(&store, head("v650\r\nX-H651")).await, vec![many_id]);
    assert!(
        ids(&store, head("BODYONLY")).await.is_empty(),
        "a body is not a head"
    );
    assert_eq!(ids(&store, head("early-marker")).await, vec![huge_id]);
    assert!(
        ids(&store, head("late-marker")).await.is_empty(),
        "past the first 64 KiB of the head, as before"
    );
    // The body search reads whole messages.
    assert_eq!(
        ids(&store, text_query("late-marker", true)).await,
        vec![huge_id]
    );
    assert_eq!(
        ids(&store, text_query("BODYONLY", true)).await,
        vec![many_id]
    );
    assert_eq!(
        ids(&store, text_query("STRADDLE", true)).await,
        vec![long_id]
    );
    // Short needles scan; the same heads.
    assert_eq!(
        ids(&store, head("o.")).await,
        vec![long_id, many_id, huge_id]
    );
    assert!(ids(&store, head("ZQ")).await.is_empty());
}

/// Counts every row of a table.
fn count(conn: &rusqlite::Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

/// Two pieces whose hashes share the indexed 8-byte prefix are two pieces:
/// the look-up compares the whole hash.
#[tokio::test]
async fn pieces_sharing_an_eight_byte_hash_prefix_are_both_stored() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let line: &[u8] = b"X-Collide: head line\r\n";
    let body: &[u8] = b"collide body, one piece";
    let mut req = b"GET /c HTTP/1.1\r\n".to_vec();
    req.extend_from_slice(line);
    req.extend_from_slice(b"\r\n");
    req.extend_from_slice(body);
    // Impostors first (lower row ids): the same first 8 hash bytes, other
    // bytes behind them.
    let raw = rusqlite::Connection::open(&path).unwrap();
    let fake = |bytes: &[u8]| -> Vec<u8> {
        let mut hash = PieceId::of(bytes).as_bytes().to_vec();
        for b in &mut hash[8..] {
            *b ^= 0x5a;
        }
        hash
    };
    raw.execute(
        "INSERT INTO head_pieces (hash, refcount, bytes) VALUES (?, 1, ?)",
        rusqlite::params![fake(line), b"X-Impostor: 1\r\n".as_slice()],
    )
    .unwrap();
    raw.execute(
        "INSERT INTO pieces (hash, codec, len, refcount, bytes) VALUES (?, 0, 8, 1, ?)",
        rusqlite::params![fake(body), b"impostor".as_slice()],
    )
    .unwrap();
    let plan: Vec<String> = raw
        .prepare("EXPLAIN QUERY PLAN SELECT id, hash FROM pieces WHERE substr(hash, 1, 8) = ?")
        .unwrap()
        .query_map([&b"12345678"[..]], |r| r.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(plan.iter().any(|p| p.contains("pieces_hash")), "{plan:?}");

    let a = insert(&store, vec![exchange_raw(1, Scheme::Http, "c", &req, None)]).await;
    let rec = store.get(a[0].id).await.unwrap().unwrap();
    assert_eq!(
        rec.request.as_bytes(),
        req.as_slice(),
        "the real bytes, not the impostor's"
    );
    let same_prefix = |table: &str, bytes: &[u8]| -> i64 {
        raw.query_row(
            &format!("SELECT count(*) FROM {table} WHERE substr(hash, 1, 8) = ?"),
            [&PieceId::of(bytes).as_bytes()[..8]],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(same_prefix("head_pieces", line), 2);
    assert_eq!(same_prefix("pieces", body), 2);
    drop(store);
    // A new writer (nothing remembered) finds the real piece behind the
    // impostor and stores nothing twice.
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let b = insert(&store, vec![exchange_raw(2, Scheme::Http, "c", &req, None)]).await;
    assert_eq!(same_prefix("head_pieces", line), 2);
    assert_eq!(same_prefix("pieces", body), 2);
    let refs: i64 = raw
        .query_row(
            "SELECT refcount FROM pieces WHERE hash = ?",
            [PieceId::of(body).as_bytes().as_slice()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(refs, 2);
    assert_eq!(
        store
            .get(b[0].id)
            .await
            .unwrap()
            .unwrap()
            .request
            .as_bytes(),
        req.as_slice()
    );
    assert_eq!(ids(&store, text_query("collide body", true)).await.len(), 2);
    assert!(ids(&store, text_query("impostor", true)).await.is_empty());
}

/// A transaction that fails half-way rolls back: counts untouched, the
/// writer's piece memory not poisoned by rows that never were.
#[tokio::test]
async fn a_failed_insert_leaves_counts_and_the_writers_memory_consistent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let raw = rusqlite::Connection::open(&path).unwrap();
    let layout = layout();
    let mut rng = Rng(77);
    let (host, req, resp) = synth(&mut rng, 0, &layout);
    insert(&store, vec![exchange_of(0, host, &req, resp.as_deref())]).await;
    assert_piece_integrity(&raw);
    let before = (
        count(&raw, "head_pieces"),
        count(&raw, "pieces"),
        count(&raw, "entries"),
    );
    raw.execute_batch(
        "CREATE TRIGGER boom BEFORE INSERT ON entries WHEN NEW.host = 'boom.example'
         BEGIN SELECT RAISE(ABORT, 'boom'); END;",
    )
    .unwrap();
    // New pieces are written for the first row, then the second row fails.
    let (_, req2, resp2) = synth(&mut rng, 1, &layout);
    let batch = vec![
        NewEntry::from_exchange(exchange_of(1, "ok.example", &req2, resp2.as_deref())),
        NewEntry::from_exchange(exchange_of(2, "boom.example", &req, resp.as_deref())),
    ];
    assert!(store.insert(batch).await.is_err());
    assert_eq!(
        (
            count(&raw, "head_pieces"),
            count(&raw, "pieces"),
            count(&raw, "entries")
        ),
        before,
        "rolled back"
    );
    assert_piece_integrity(&raw);
    assert_eq!(
        store.pieces_remembered(),
        0,
        "the writer forgot what the failed transaction told it"
    );
    // The same rows again, without the failing one: stored and readable.
    let rows = insert(
        &store,
        vec![exchange_of(1, "ok.example", &req2, resp2.as_deref())],
    )
    .await;
    let rec = store.get(rows[0].id).await.unwrap().unwrap();
    assert_eq!(rec.request.as_bytes(), req2.as_slice());
    assert_eq!(rec.response.map(|r| r.as_bytes().to_vec()), resp2);
    assert_piece_integrity(&raw);
    // A delete that fails (the row's cascade is blocked) changes nothing.
    raw.execute_batch(
        "CREATE TRIGGER keep BEFORE DELETE ON entries
         BEGIN SELECT RAISE(ABORT, 'keep'); END;",
    )
    .unwrap();
    assert!(store.delete(vec![rows[0].id]).await.is_err());
    assert_piece_integrity(&raw);
    assert!(store.get(rows[0].id).await.unwrap().is_some());
    raw.execute_batch("DROP TRIGGER keep;").unwrap();
    assert_eq!(store.delete(vec![rows[0].id]).await.unwrap(), 1);
    assert_piece_integrity(&raw);
}

/// Duplicate pieces inside one message, the same piece in request and
/// response, and `complete` replacing a response: counts stay exact.
#[tokio::test]
async fn refcounts_count_every_use() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let raw = rusqlite::Connection::open(&path).unwrap();
    let refs = |line: &[u8]| -> Option<i64> {
        raw.query_row(
            "SELECT refcount FROM head_pieces WHERE bytes = ?",
            [line],
            |r| r.get(0),
        )
        .ok()
    };
    // The same header line three times in the request, once in the response.
    let req = b"GET /d HTTP/1.1\r\nX-Dup: 1\r\nX-Dup: 1\r\nX-Dup: 1\r\n\r\n".as_slice();
    let resp = b"HTTP/1.1 200 OK\r\nX-Dup: 1\r\n\r\nbody".as_slice();
    let a = insert(
        &store,
        vec![exchange_raw(1, Scheme::Http, "d", req, Some(resp))],
    )
    .await;
    assert_eq!(refs(b"X-Dup: 1\r\n"), Some(4));
    assert_eq!(refs(b"\r\n"), Some(2));
    assert_piece_integrity(&raw);
    // A second batch with the same messages, a third that deletes one.
    let b = insert(
        &store,
        vec![exchange_raw(2, Scheme::Http, "d", req, Some(resp))],
    )
    .await;
    assert_eq!(refs(b"X-Dup: 1\r\n"), Some(8));
    store.delete(vec![a[0].id]).await.unwrap();
    assert_eq!(refs(b"X-Dup: 1\r\n"), Some(4));
    assert_piece_integrity(&raw);
    // `complete` replaces a pending row's (absent) response and keeps the
    // request's pieces.
    let p = store
        .insert(vec![NewEntry::pending(exchange_raw(
            3,
            Scheme::Http,
            "d",
            req,
            None,
        ))])
        .await
        .unwrap();
    assert_eq!(refs(b"X-Dup: 1\r\n"), Some(7));
    let other = b"HTTP/1.1 404 Not Found\r\nX-Other: 1\r\n\r\ngone".as_slice();
    store
        .complete(
            p[0].id,
            NewEntry::from_exchange(exchange_raw(3, Scheme::Http, "d", req, Some(other))),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(refs(b"X-Dup: 1\r\n"), Some(7));
    assert_eq!(refs(b"X-Other: 1\r\n"), Some(1));
    assert_piece_integrity(&raw);
    store.delete(vec![b[0].id, p[0].id]).await.unwrap();
    assert_eq!(refs(b"X-Dup: 1\r\n"), None, "collected with its last use");
    assert_eq!(count(&raw, "head_pieces") + count(&raw, "pieces"), 0);
    assert_eq!(count(&raw, "head_fts"), 0);
}

/// Capped reads take only the pieces their cap needs: with the tail of a
/// large body gone from the file they still answer, a full read does not.
#[tokio::test]
async fn capped_reads_do_not_touch_the_pieces_past_their_cap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let mut rng = Rng(5);
    let mut req = b"POST /big HTTP/1.1\r\nHost: big.example\r\n\r\n".to_vec();
    req.extend_from_slice(&rng.words(300_000));
    let mut resp = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\n".to_vec();
    resp.extend_from_slice(&rng.words(100_000));
    let rows = insert(
        &store,
        vec![exchange_raw(
            1,
            Scheme::Http,
            "big.example",
            &req,
            Some(&resp),
        )],
    )
    .await;
    let id = rows[0].id;
    let raw = rusqlite::Connection::open(&path).unwrap();
    assert!(count(&raw, "pieces") > 40, "the bodies are many pieces");
    // Remove every body piece but the first six of each message (more
    // than any cap below reaches).
    let mut keep = Vec::new();
    for col in ["req_recipe", "resp_recipe"] {
        let recipe: Vec<u8> = raw
            .query_row(&format!("SELECT {col} FROM messages"), [], |r| r.get(0))
            .unwrap();
        let (ids, head) = crate::pieces::decode_recipe(&recipe, 1 << 20).unwrap();
        keep.extend(ids[head..head + 6].iter().map(u64::to_string));
    }
    let gone = raw
        .execute(
            &format!("DELETE FROM pieces WHERE id NOT IN ({})", keep.join(", ")),
            [],
        )
        .unwrap();
    assert!(gone > 30);
    let heads = store.request_heads(vec![id], 200).await.unwrap();
    assert_eq!(&heads[0].1[..], &req[..200]);
    let page = store
        .exchanges(ExchangePage::Before(None), 10, 512)
        .await
        .unwrap();
    assert_eq!(page[0].request, &req[..512]);
    let cap = crate::graph::observe::RESPONSE_HEAD_CAP.min(resp.len());
    assert_eq!(
        page[0].response_head,
        &resp[..cap.min(page[0].response_head.len())]
    );
    assert!(!page[0].response_head.is_empty());
    let err = store.get(id).await.unwrap_err();
    assert!(err.is_corrupt(), "{err}");
}

/// A damaged file: a garbage recipe, a truncated zstd frame, a missing
/// piece row, a wrong length. Each is an error for the reads that need the
/// damaged part; nothing panics, nothing returns other bytes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hostile_file_is_an_error_never_a_panic() {
    let damage: [(&str, &str); 9] = [
        (
            "garbage recipe",
            "UPDATE messages SET req_recipe = x'ffffffffffffffffffffff'",
        ),
        (
            "recipe names too much",
            "UPDATE messages SET resp_recipe = x'0003ffffffff0f'",
        ),
        (
            "head count past the ids",
            "UPDATE messages SET req_recipe = x'7f02'",
        ),
        (
            "truncated zstd frame",
            "UPDATE pieces SET bytes = substr(bytes, 1, length(bytes) / 2) WHERE codec = 1",
        ),
        ("missing piece rows", "DELETE FROM pieces"),
        ("missing head lines", "DELETE FROM head_pieces"),
        ("piece length too long", "UPDATE pieces SET len = len + 1"),
        ("piece length too short", "UPDATE pieces SET len = len - 1"),
        ("unknown codec", "UPDATE pieces SET codec = 9"),
    ];
    let layout = layout();
    for (label, sql) in damage {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("h.db");
        let store = HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
        let mut rng = Rng(9);
        let mut xs = Vec::new();
        for i in 0..14 {
            let (host, req, resp) = synth(&mut rng, i, &layout);
            xs.push(exchange_of(i, host, &req, resp.as_deref()));
        }
        let rows = insert(&store, xs).await;
        assert!(store.pack_pending().await.unwrap() > 0);
        let good = stored(&store).await;
        let raw = rusqlite::Connection::open(&path).unwrap();
        assert!(
            count(&raw, "pieces WHERE codec = 1") > 0,
            "some pieces are packed"
        );
        assert!(
            raw.execute(sql, []).unwrap() > 0,
            "{label}: the damage applies"
        );
        drop(raw);
        let mut errors = 0;
        for (r, (_, req, resp)) in rows.iter().zip(&good) {
            match store.get(r.id).await {
                Ok(Some(rec)) => {
                    assert_eq!(
                        rec.request.as_bytes(),
                        req.as_slice(),
                        "{label}: exact or error"
                    );
                    assert_eq!(
                        &rec.response.map(|m| m.as_bytes().to_vec()),
                        resp,
                        "{label}"
                    );
                }
                Ok(None) => panic!("{label}: the row is there"),
                Err(e) => {
                    assert!(e.is_corrupt(), "{label}: {e}");
                    errors += 1;
                }
            }
        }
        assert!(errors > 0, "{label}: some read needs the damaged part");
        // The other readers and both searches: an error or an answer.
        let swept = store.for_each_message(|_, _, _, _| {}).await;
        assert!(swept.is_err(), "{label}: the sweep reads every message");
        let _ = store
            .exchanges(ExchangePage::Before(None), 100, 1 << 20)
            .await;
        let _ = store
            .request_heads(rows.iter().map(|r| r.id).collect(), 1 << 20)
            .await;
        let _ = store
            .newest_response_for_url(Scheme::Https, HOSTS[0].into(), 443, "/item/0/view".into())
            .await;
        for needle in ["synthetic footer", "zz", "\r\n\r\n", "not-there-at-all"] {
            for bodies in [false, true] {
                let _ = store.query(text_query(needle, bodies)).await;
                let _ = store
                    .facets(text_query(needle, bodies), FACET_SCAN_CAP)
                    .await;
            }
        }
        // Rows can still be deleted and the store cleared and used.
        assert_eq!(store.delete(vec![rows[0].id]).await.unwrap(), 1, "{label}");
        store.clear().await.unwrap();
        let (host, req, resp) = synth(&mut rng, 50, &layout);
        let again = insert(&store, vec![exchange_of(50, host, &req, resp.as_deref())]).await;
        let rec = store.get(again[0].id).await.unwrap().unwrap();
        assert_eq!(
            rec.request.as_bytes(),
            req.as_slice(),
            "{label}: usable after a clear"
        );
    }
}

/// A row whose recorded length disagrees with its recipe is refused before
/// anything is allocated for it.
#[tokio::test]
async fn a_message_must_add_up_to_its_recorded_length() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let req = b"GET /len HTTP/1.1\r\nHost: l\r\n\r\n".as_slice();
    let rows = insert(
        &store,
        vec![exchange_raw(
            1,
            Scheme::Http,
            "l",
            req,
            Some(b"HTTP/1.1 200 OK\r\n\r\nx"),
        )],
    )
    .await;
    let raw = rusqlite::Connection::open(&path).unwrap();
    for sql in [
        "UPDATE entries SET req_len = req_len - 1",
        "UPDATE entries SET req_len = req_len + 1",
        "UPDATE entries SET req_len = 9223372036854775807",
        "UPDATE entries SET req_len = -5",
    ] {
        raw.execute(sql, []).unwrap();
        let err = store.get(rows[0].id).await.unwrap_err();
        assert!(err.is_corrupt(), "{sql}: {err}");
        raw.execute("UPDATE entries SET req_len = ?", [req.len() as i64])
            .unwrap();
        assert!(store.get(rows[0].id).await.unwrap().is_some());
    }
}

// ---- migration --------------------------------------------------------------

/// Builds a v8 file the way the v8 store wrote it: the SQL migrations up to
/// 8, then rows by raw SQL (entries, whole-message `blobs` by SHA-256 with
/// refcounts, `messages` hashes, the per-row head index).
pub(super) fn v8_file(path: &Path, entries: &[NewEntry]) {
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.pragma_update(None, "journal_mode", "WAL").unwrap();
    schema::register_sha256(&conn).unwrap();
    for sql in schema::MIGRATIONS {
        conn.execute_batch(sql).unwrap();
    }
    assert_eq!(schema::MIGRATIONS.len(), 8);
    conn.pragma_update(None, "user_version", 8).unwrap();
    conn.pragma_update(None, "application_id", schema::APPLICATION_ID)
        .unwrap();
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
    for (i, e) in entries.iter().enumerate() {
        let d = derive(e);
        conn.execute(
            "INSERT INTO entries (source, exchange_id, started_us, scheme, host, port, method, \
             url, http_version, status, req_len, resp_len, mime, media_type, title, has_params, \
             tls, outcome, error, req_truncated, resp_truncated, oversize, uuid, comment) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?, ?)",
            rusqlite::params![
                e.source.as_db(),
                e.exchange_id.map(|x| x as i64),
                store::to_micros(e.started),
                e.target.scheme.as_str(),
                e.target.host,
                i64::from(e.target.port),
                d.method,
                d.url,
                d.http_version,
                d.status.map(i64::from),
                e.request.len() as i64,
                e.response.as_ref().map(|r| r.len() as i64),
                d.mime.map(MimeKind::as_str),
                d.media_type,
                d.title,
                d.has_params,
                e.target.scheme == Scheme::Https,
                e.outcome.as_str(),
                e.error,
                e.request_truncated,
                e.response_truncated,
                format!("00000000-0000-4000-8000-{i:012x}"),
                (i % 5 == 0).then(|| format!("note {i}")),
            ],
        )
        .unwrap();
        let id = conn.last_insert_rowid();
        let req_hash = put(e.request.as_bytes());
        let resp_hash = e.response.as_ref().map(|r| put(r.as_bytes()));
        conn.execute(
            "INSERT INTO messages (id, req_hash, resp_hash) VALUES (?, ?, ?)",
            rusqlite::params![id, req_hash, resp_hash],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO entries_fts (rowid, url, host, heads) VALUES (?, ?, ?, ?)",
            rusqlite::params![id, d.url, e.target.host, d.heads],
        )
        .unwrap();
    }
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .unwrap();
}

/// The exchanges of the migration fixture: the synthetic session plus the
/// awkward ones (no response, an empty response, an empty request, the same
/// message twice, a message that is both a request and a response, a large
/// binary body, a body declared compressed).
fn fixture_entries() -> Vec<NewEntry> {
    let layout = layout();
    let mut rng = Rng(0x00fe_ed5e_ed00_0001);
    let mut out = Vec::new();
    for i in 0..60 {
        let (host, req, resp) = synth(&mut rng, i, &layout);
        out.push(NewEntry::from_exchange(exchange_of(
            i,
            host,
            &req,
            resp.as_deref(),
        )));
    }
    let plain = b"GET /twice HTTP/1.1\r\nHost: m.example\r\n\r\n".as_slice();
    let both = b"SHARED \xff\x00 bytes used as request and as response".as_slice();
    let mut gz =
        b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Type: text/html\r\n\r\n\x1f\x8b"
            .to_vec();
    gz.extend_from_slice(&rng.binary(30_000));
    let mut big = b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\r\n".to_vec();
    big.extend_from_slice(&rng.binary(400_000));
    let extra: [(&[u8], Option<&[u8]>); 8] = [
        (plain, None),
        (plain, Some(b"")),
        (b"", Some(b"HTTP/1.1 204 No Content\r\n\r\n")),
        (plain, Some(b"HTTP/1.1 200 OK\r\n\r\ntwice")),
        (plain, Some(b"HTTP/1.1 200 OK\r\n\r\ntwice")),
        (both, Some(both)),
        (plain, Some(&gz)),
        (plain, Some(&big)),
    ];
    for (i, (req, resp)) in extra.into_iter().enumerate() {
        out.push(NewEntry::from_exchange(exchange_raw(
            100 + i as u64,
            Scheme::Http,
            "m.example",
            req,
            resp,
        )));
    }
    out
}

/// Every column of every `entries` row, as text.
fn entries_dump(conn: &rusqlite::Connection) -> Vec<String> {
    let mut stmt = conn.prepare("SELECT * FROM entries ORDER BY id").unwrap();
    let n = stmt.column_count();
    stmt.query_map([], |r| {
        Ok((0..n)
            .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
            .collect::<Vec<_>>()
            .join("|"))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

/// Every blob of a v8 file: `(hash, bytes, refcount)`.
fn blobs_dump(conn: &rusqlite::Connection) -> Vec<(Vec<u8>, Vec<u8>, i64)> {
    conn.prepare("SELECT hash, bytes, refcount FROM blobs ORDER BY hash")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn user_version(conn: &rusqlite::Connection) -> i64 {
    conn.pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap()
}

type Events = Arc<Mutex<Vec<MigrationProgress>>>;

async fn open_recording(path: &Path) -> (HistoryResult<HistoryStore>, Vec<MigrationProgress>) {
    let events: Events = Arc::default();
    let sink = Arc::clone(&events);
    let store = HistoryStore::open_with_progress(path, StoreOptions::default(), move |p| {
        sink.lock().unwrap().push(p);
    })
    .await;
    let seen = events.lock().unwrap().clone();
    (store, seen)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_v8_file_migrates_with_every_byte_checked_and_a_copy_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let entries = fixture_entries();
    v8_file(&path, &entries);
    let (rows_before, blobs_before) = {
        let conn = rusqlite::Connection::open(&path).unwrap();
        assert_eq!(user_version(&conn), 8);
        (entries_dump(&conn), blobs_dump(&conn))
    };
    assert!(
        blobs_before.iter().any(|(_, _, refs)| *refs > 1),
        "shared blobs"
    );

    let (store, events) = open_recording(&path).await;
    let store = store.unwrap();

    // Every message: bytes and SHA-256.
    assert_eq!(store.len().await.unwrap(), entries.len() as u64);
    for (i, e) in entries.iter().enumerate() {
        let rec = store.get(HistoryId(i as i64 + 1)).await.unwrap().unwrap();
        assert_eq!(
            rec.request.as_bytes(),
            e.request.as_bytes(),
            "row {i} request"
        );
        assert_eq!(
            Sha256::digest(rec.request.as_bytes()),
            Sha256::digest(e.request.as_bytes())
        );
        assert_eq!(
            rec.response.as_ref().map(HttpMessage::as_bytes),
            e.response.as_ref().map(HttpMessage::as_bytes),
            "row {i} response (absent and empty stay apart)"
        );
    }
    // Every summary column.
    let conn = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(entries_dump(&conn), rows_before);
    assert_eq!(user_version(&conn), schema::SCHEMA_VERSION);
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_schema WHERE type IN ('table', 'index')")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for gone in [
        "blobs",
        "messages_v9",
        "entries_fts_v9",
        "messages_req_hash",
        "messages_resp_hash",
    ] {
        assert!(!tables.iter().any(|t| t == gone), "{gone} is gone");
    }
    let fts_cols: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info('entries_fts')")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(fts_cols, ["url", "host"]);
    assert_eq!(count(&conn, "entries_fts"), entries.len() as i64);
    conn.execute_batch("INSERT INTO entries_fts(entries_fts) VALUES('integrity-check');")
        .unwrap();
    // Refcounts.
    assert_piece_integrity(&conn);
    // Search.
    assert_search_is_brute_force(&store, 11, "migrated").await;
    for q in [
        text_query("/item/3/view", false),
        text_query("m.example", false),
    ] {
        assert!(
            !ids(&store, q).await.is_empty(),
            "url and host are still indexed"
        );
    }

    // The copy: there, owner-only, a valid v8 database with the same rows.
    let copy = backup_path(&path);
    assert_eq!(copy, dir.path().join("history.sqlite.pre-pieces"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&copy).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    {
        let old = rusqlite::Connection::open(&copy).unwrap();
        assert_eq!(user_version(&old), 8);
        let app: i32 = old
            .pragma_query_value(None, "application_id", |r| r.get(0))
            .unwrap();
        assert_eq!(app, schema::APPLICATION_ID);
        assert_eq!(entries_dump(&old), rows_before);
        assert_eq!(blobs_dump(&old), blobs_before);
        assert_eq!(count(&old, "messages"), entries.len() as i64);
        let ok: String = old
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ok, "ok");
    }
    assert!(!dir.path().join("history.sqlite.pre-pieces.tmp").exists());

    // Progress: copy, rows, check, compact, done; counts and sizes only.
    let total = entries.len() as u64;
    assert_eq!(
        events[0],
        MigrationProgress::BackupStarted { path: copy.clone() }
    );
    assert!(
        matches!(&events[1], MigrationProgress::BackupDone { path, bytes, kept: false } if *path == copy && *bytes > 0),
        "{:?}",
        events[1]
    );
    let last_of = |pick: fn(&MigrationProgress) -> Option<(u64, u64)>| {
        events.iter().filter_map(pick).next_back()
    };
    let rows = |p: &MigrationProgress| match p {
        MigrationProgress::Rows { done, total } => Some((*done, *total)),
        _ => None,
    };
    let verified = |p: &MigrationProgress| match p {
        MigrationProgress::Verifying { done, total } => Some((*done, *total)),
        _ => None,
    };
    assert_eq!(last_of(rows), Some((total, total)));
    assert_eq!(last_of(verified), Some((total, total)));
    let n = events.len();
    assert_eq!(events[n - 2], MigrationProgress::Compacting);
    match &events[n - 1] {
        MigrationProgress::Finished {
            before_bytes,
            after_bytes,
            backup,
        } => {
            assert!(*before_bytes > 0 && *after_bytes > 0);
            assert!(after_bytes < before_bytes, "{after_bytes} < {before_bytes}");
            assert_eq!(backup.as_deref(), Some(copy.as_path()));
        }
        other => panic!("{other:?}"),
    }
    let order: Vec<u8> = events
        .iter()
        .map(|p| match p {
            MigrationProgress::BackupStarted { .. } => 0,
            MigrationProgress::BackupDone { .. } => 1,
            MigrationProgress::Rows { .. } => 2,
            MigrationProgress::Packing { .. } => 3,
            MigrationProgress::Verifying { .. } => 4,
            MigrationProgress::Compacting => 5,
            MigrationProgress::Finished { .. } => 6,
        })
        .collect();
    assert!(order.windows(2).all(|w| w[0] <= w[1]), "{order:?}");
    assert!(order.contains(&3), "packing is reported");
    // The migration packed in line: nothing is left for the packer.
    assert_eq!(count(&conn, "pieces WHERE codec = 2"), 0);
    assert!(count(&conn, "pieces WHERE codec = 1") > 0);
    assert_eq!(store.pack_pending().await.unwrap(), 0);

    // The store works on: insert, complete, delete.
    let more = insert(
        &store,
        vec![exchange_raw(
            900,
            Scheme::Http,
            "m.example",
            b"GET /new HTTP/1.1\r\n\r\n",
            None,
        )],
    )
    .await;
    assert!(more[0].id.0 > entries.len() as i64);
    store
        .delete(vec![HistoryId(1), HistoryId(2)])
        .await
        .unwrap();
    assert_piece_integrity(&conn);
    drop(store);

    // Opening it again migrates nothing and leaves the copy alone.
    let copy_bytes = std::fs::read(&copy).unwrap();
    let (again, events) = open_recording(&path).await;
    again.unwrap();
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(std::fs::read(&copy).unwrap(), copy_bytes);
}

/// A message that does not read back as stored stops the migration: the
/// open fails, the file is byte for byte what it was, and the copy stays.
/// Once the file is whole again it migrates, with a fresh copy of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_check_aborts_the_migration_and_leaves_the_file_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let entries = fixture_entries();
    v8_file(&path, &entries);
    // One blob no longer matches the hash it is stored under.
    let (hash, good): (Vec<u8>, Vec<u8>) = {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let (hash, good): (Vec<u8>, Vec<u8>) = conn
            .query_row(
                "SELECT hash, bytes FROM blobs WHERE len > 5000 ORDER BY hash LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let mut bad = good.clone();
        bad[2500] ^= 0x01;
        conn.execute(
            "UPDATE blobs SET bytes = ? WHERE hash = ?",
            rusqlite::params![bad, hash],
        )
        .unwrap();
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        (hash, good)
    };
    let before = std::fs::read(&path).unwrap();

    let (store, events) = open_recording(&path).await;
    let err = store.unwrap_err();
    assert!(!err.is_corrupt(), "the file is not set aside: {err}");
    // Recognisable without reading the text, which names counts only.
    match &err {
        HistoryError::Migration(MigrationFailure::Verification { failed, total }) => {
            assert!(*failed >= 1 && *failed < *total, "{failed} of {total}");
            assert_eq!(*total, entries.len() as u64);
        }
        other => panic!("{other:?}"),
    }
    assert!(err.to_string().contains("verification failed for"), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), before, "byte-identical");
    assert!(
        !events.iter().any(|p| matches!(
            p,
            MigrationProgress::Compacting | MigrationProgress::Finished { .. }
        )),
        "{events:?}"
    );
    let copy = backup_path(&path);
    let first_copy = std::fs::read(&copy).unwrap();
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        assert_eq!(user_version(&conn), 8);
        assert_eq!(count(&conn, "blobs"), blobs_dump(&conn).len() as i64);
        // Whole again.
        conn.execute(
            "UPDATE blobs SET bytes = ? WHERE hash = ?",
            rusqlite::params![good, hash],
        )
        .unwrap();
    }
    let (store, events) = open_recording(&path).await;
    let store = store.unwrap();
    assert!(
        matches!(
            &events[1],
            MigrationProgress::BackupDone { kept: false, .. }
        ),
        "every attempt writes a fresh copy (QA-2930): {:?}",
        events[1]
    );
    assert_ne!(std::fs::read(&copy).unwrap(), first_copy, "replaced");
    {
        // The copy is of what was migrated: the whole blob, not the
        // flipped one the first attempt saw.
        let conn = rusqlite::Connection::open(&copy).unwrap();
        let in_copy: Vec<u8> = conn
            .query_row("SELECT bytes FROM blobs WHERE hash = ?", [&hash], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(in_copy, good);
    }
    assert_eq!(store.len().await.unwrap(), entries.len() as u64);
    for (i, e) in entries.iter().enumerate() {
        let rec = store.get(HistoryId(i as i64 + 1)).await.unwrap().unwrap();
        assert_eq!(rec.request.as_bytes(), e.request.as_bytes());
    }
}

/// A wrong hash on a small message, a missing length, a blob that vanished:
/// the first two abort, a row that had no bytes before has none after.
#[tokio::test]
async fn migration_edge_rows() {
    let dir = tempfile::tempdir().unwrap();
    let entries = fixture_entries();
    // A row whose recorded length is wrong: reads check it, so it aborts.
    let path = dir.path().join("len.sqlite");
    v8_file(&path, &entries[..5]);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE entries SET req_len = req_len + 1 WHERE id = 3", [])
        .unwrap();
    let err = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            HistoryError::Migration(MigrationFailure::Verification {
                failed: 1,
                total: 5
            })
        ),
        "{err}"
    );
    assert!(
        err.to_string()
            .ends_with("verification failed for 1 of 5 messages"),
        "{err}"
    );
    assert_eq!(user_version(&rusqlite::Connection::open(&path).unwrap()), 8);

    // A row whose request blob is gone had no readable bytes in v8 (no read
    // returned it); it stays listed and unreadable. A response blob that is
    // gone reads as no response, as before.
    let path = dir.path().join("dangling.sqlite");
    v8_file(&path, &entries[..5]);
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "DELETE FROM blobs WHERE hash = (SELECT req_hash FROM messages WHERE id = 2);
             DELETE FROM blobs WHERE hash = (SELECT resp_hash FROM messages WHERE id = 4);",
        )
        .unwrap();
    }
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    assert_eq!(store.len().await.unwrap(), 5);
    assert!(store.get(HistoryId(2)).await.unwrap().is_none());
    let four = store.get(HistoryId(4)).await.unwrap().unwrap();
    assert!(four.response.is_none());
    assert_eq!(four.request.as_bytes(), entries[3].request.as_bytes());
    assert!(store.get(HistoryId(1)).await.unwrap().is_some());
    assert_eq!(store.for_each_message(|_, _, _, _| {}).await.unwrap(), 4);
}

/// The copy rules: none for a file without rows, an empty file of the
/// copy's name is replaced, anything else in the way fails the open with
/// nothing migrated.
#[tokio::test]
async fn the_copy_is_made_only_when_needed_and_never_over_something() {
    let dir = tempfile::tempdir().unwrap();
    let entries = fixture_entries();

    // No rows: nothing worth copying.
    let empty = dir.path().join("empty.sqlite");
    v8_file(&empty, &[]);
    let (store, events) = open_recording(&empty).await;
    store.unwrap();
    assert!(events.is_empty(), "{events:?}");
    assert!(!backup_path(&empty).exists());
    assert_eq!(
        user_version(&rusqlite::Connection::open(&empty).unwrap()),
        schema::SCHEMA_VERSION
    );

    // A fresh file: created at the newest version, no copy, no events.
    let fresh = dir.path().join("fresh.sqlite");
    let (store, events) = open_recording(&fresh).await;
    store.unwrap();
    assert!(events.is_empty());
    assert!(!backup_path(&fresh).exists());

    // An empty file of the copy's name holds nothing: replaced.
    let a = dir.path().join("a.sqlite");
    v8_file(&a, &entries[..4]);
    std::fs::write(backup_path(&a), b"").unwrap();
    let (store, events) = open_recording(&a).await;
    store.unwrap();
    assert!(matches!(
        &events[1],
        MigrationProgress::BackupDone { kept: false, .. }
    ));
    assert!(std::fs::metadata(backup_path(&a)).unwrap().len() > 0);

    // A directory of the copy's name: no copy, no migration.
    let b = dir.path().join("b.sqlite");
    v8_file(&b, &entries[..4]);
    std::fs::create_dir(backup_path(&b)).unwrap();
    let before = std::fs::read(&b).unwrap();
    let (store, events) = open_recording(&b).await;
    let err = store.unwrap_err();
    match &err {
        HistoryError::Migration(MigrationFailure::Backup { path, reason, .. }) => {
            assert_eq!(*path, backup_path(&b));
            assert!(!reason.is_empty());
        }
        other => panic!("{other:?}"),
    }
    assert!(
        err.to_string().contains(&format!(
            "the backup could not be written to {}: ",
            backup_path(&b).display()
        )),
        "{err}"
    );
    assert!(!err.is_corrupt() && !err.is_locked());
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(std::fs::read(&b).unwrap(), before);
    assert_eq!(user_version(&rusqlite::Connection::open(&b).unwrap()), 8);

    // The folder cannot be written (no room for the copy stands in the
    // same place): the open fails and nothing is migrated.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let sub = dir.path().join("ro");
        std::fs::create_dir(&sub).unwrap();
        let c = sub.join("c.sqlite");
        v8_file(&c, &entries[..4]);
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o500)).unwrap();
        // Root ignores directory modes; the check only means something
        // when the folder really refuses a new file.
        let refused = std::fs::write(sub.join("probe"), b"").is_err();
        let opened = HistoryStore::open(&c, StoreOptions::default()).await;
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o700)).unwrap();
        if refused {
            let err = opened.unwrap_err();
            match &err {
                HistoryError::Migration(m) => {
                    assert_eq!(m.cause(), FailureCause::NotPermitted, "{err}");
                }
                other => panic!("{other:?}"),
            }
            assert!(!backup_path(&c).exists());
            assert_eq!(user_version(&rusqlite::Connection::open(&c).unwrap()), 8);
        }
    }
}

/// QA-PS3-1: a file due for the upgrade is told by its header alone, for
/// when SQLite cannot read it (a read-only folder); a current file, a
/// foreign one and a non-database are not.
#[tokio::test]
async fn the_header_tells_a_file_due_for_the_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old.sqlite");
    v8_file(&old, &fixture_entries()[..2]);
    assert!(schema::header_needs_pieces_upgrade(&old));
    drop(
        HistoryStore::open(&old, StoreOptions::default())
            .await
            .unwrap(),
    );
    assert!(!schema::header_needs_pieces_upgrade(&old), "upgraded");
    let foreign = dir.path().join("foreign.sqlite");
    let conn = rusqlite::Connection::open(&foreign).unwrap();
    conn.execute_batch("CREATE TABLE t (x); PRAGMA user_version = 8;")
        .unwrap();
    drop(conn);
    assert!(!schema::header_needs_pieces_upgrade(&foreign));
    let text = dir.path().join("notes.txt");
    std::fs::write(&text, b"not a database").unwrap();
    assert!(!schema::header_needs_pieces_upgrade(&text));
    assert!(!schema::header_needs_pieces_upgrade(
        &dir.path().join("none")
    ));
}

/// QA-2930: a copy an earlier attempt left (here: anything at all) is
/// replaced by a fresh, whole, owner-only copy of the file being migrated;
/// no temporary file is left.
#[tokio::test]
async fn a_stale_copy_is_replaced_by_a_fresh_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let entries = fixture_entries();
    v8_file(&path, &entries[..4]);
    let copy = backup_path(&path);
    std::fs::write(&copy, b"a stale copy from an earlier attempt").unwrap();
    let (store, events) = open_recording(&path).await;
    store.unwrap();
    assert!(
        matches!(&events[1], MigrationProgress::BackupDone { kept: false, path, .. } if *path == copy),
        "{events:?}"
    );
    let bytes = std::fs::read(&copy).unwrap();
    assert!(bytes.starts_with(b"SQLite format 3\0"), "a whole database");
    let conn = rusqlite::Connection::open(&copy).unwrap();
    assert_eq!(user_version(&conn), 8, "the file as it was before");
    assert_eq!(count(&conn, "messages"), 4);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&copy).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let mut tmp = copy.as_os_str().to_owned();
    tmp.push(".tmp");
    assert!(!std::path::Path::new(&tmp).exists());
}

/// A project folder whose name is not UTF-8 (unix) gets its copy too.
#[cfg(unix)]
#[tokio::test]
async fn the_copy_is_made_in_a_folder_whose_name_is_not_utf8() {
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().unwrap();
    let odd = dir
        .path()
        .join(std::ffi::OsStr::from_bytes(b"proj-\xff\xfe"));
    std::fs::create_dir(&odd).unwrap();
    let path = odd.join("history.sqlite");
    v8_file(&path, &fixture_entries()[..3]);
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    assert_eq!(store.len().await.unwrap(), 3);
    let copy = backup_path(&path);
    assert!(std::fs::read(&copy)
        .unwrap()
        .starts_with(b"SQLite format 3\0"));
    assert_eq!(user_version(&rusqlite::Connection::open(&copy).unwrap()), 8);
}

/// A file one version past this build's is refused, untouched.
#[tokio::test]
async fn a_file_one_version_newer_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    drop(
        HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap(),
    );
    assert_eq!(schema::SCHEMA_VERSION, 9);
    rusqlite::Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", schema::SCHEMA_VERSION + 1)
        .unwrap();
    let err = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            HistoryError::SchemaTooNew {
                found: 10,
                supported: 9
            }
        ),
        "{err}"
    );
    assert!(!backup_path(&path).exists());
}

/// An in-memory store and `migrate` on a bare connection go through every
/// step without a copy; a failing step rolls all of them back.
#[test]
fn migration_steps_share_one_transaction() {
    let mut conn = rusqlite::Connection::open_in_memory().unwrap();
    schema::migrate(&mut conn).unwrap();
    assert_eq!(user_version(&conn), 9);
    for table in [
        "head_pieces",
        "pieces",
        "messages",
        "head_fts",
        "entries_fts",
    ] {
        assert_eq!(count(&conn, table), 0, "{table}");
    }
    // A file at v6 whose v9 step must fail (a table of the new name is in
    // the way): v7 and v8 roll back with it.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v6.db");
    let mut conn = rusqlite::Connection::open(&path).unwrap();
    schema::register_sha256(&conn).unwrap();
    for sql in &schema::MIGRATIONS[..6] {
        conn.execute_batch(sql).unwrap();
    }
    conn.pragma_update(None, "user_version", 6).unwrap();
    conn.pragma_update(None, "application_id", schema::APPLICATION_ID)
        .unwrap();
    conn.execute_batch("CREATE TABLE pieces (in_the_way INTEGER);")
        .unwrap();
    assert!(schema::migrate(&mut conn).is_err());
    assert_eq!(user_version(&conn), 6);
    let v7_columns: i64 = conn
        .query_row(
            "SELECT count(*) FROM pragma_table_info('entries') WHERE name = 'uuid'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        v7_columns, 0,
        "the SQL steps rolled back with the Rust step"
    );
    conn.execute_batch("DROP TABLE pieces;").unwrap();
    schema::migrate(&mut conn).unwrap();
    assert_eq!(user_version(&conn), 9);
}

/// Body pieces are packed by the codec's rules: text is compressed, a body
/// declared compressed is stored as it came.
#[tokio::test]
async fn body_pieces_are_packed_where_it_pays() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let text_body = layout();
    let mut text = b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n".to_vec();
    text.extend_from_slice(&text_body);
    let mut gz = b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\n".to_vec();
    gz.extend_from_slice(&text_body);
    let req = b"GET / HTTP/1.1\r\n\r\n".as_slice();
    insert(
        &store,
        vec![
            exchange_raw(1, Scheme::Http, "p", req, Some(&text)),
            exchange_raw(2, Scheme::Http, "p", req, Some(&gz)),
        ],
    )
    .await;
    let raw = rusqlite::Connection::open(&path).unwrap();
    // The insert packed nothing: every body piece waits, as it came.
    assert_eq!(count(&raw, "pieces WHERE codec != 2"), 0);
    let (len, held): (i64, i64) = raw
        .query_row("SELECT sum(len), sum(length(bytes)) FROM pieces", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(len, held);
    assert!(store.pack_pending().await.unwrap() >= 1);
    assert_eq!(count(&raw, "pieces WHERE codec = 2"), 0);
    // Equal bodies are equal pieces whatever the head says: the first
    // message's packing stands.
    let (packed, raw_len, stored_len): (i64, i64, i64) = raw
        .query_row(
            "SELECT sum(codec = 1), sum(len), sum(length(bytes)) FROM pieces",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert!(packed >= 1);
    assert_eq!(
        raw_len as usize,
        text_body.len(),
        "the second body added no piece"
    );
    assert!(
        stored_len * 10 < raw_len * 9,
        "at least 10 % saved: {stored_len} of {raw_len}"
    );
    assert_eq!(count(&raw, "head_pieces WHERE length(bytes) > 4000"), 0);
    // Declared compressed and not seen before: raw.
    store.clear().await.unwrap();
    insert(
        &store,
        vec![exchange_raw(3, Scheme::Http, "p", req, Some(&gz))],
    )
    .await;
    assert_eq!(
        count(&raw, "pieces WHERE codec != 0"),
        0,
        "ruled out at once"
    );
    assert_eq!(store.pack_pending().await.unwrap(), 0);
    assert_eq!(count(&raw, "pieces WHERE codec = 1"), 0);
    assert_eq!(
        store
            .get(HistoryId(3))
            .await
            .unwrap()
            .unwrap()
            .response
            .unwrap()
            .as_bytes(),
        gz.as_slice()
    );
}

// ---- deferred packing --------------------------------------------------------

/// Pending pieces read back byte for byte before and after they are
/// packed, search answers the same, packing twice packs nothing more, and
/// the reference counts never move.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn packing_changes_how_pieces_are_stored_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let mut rng = Rng(0x0005_eed0_fdef_e44e);
    fill(&store, &mut rng, 0, 70).await;
    let raw = rusqlite::Connection::open(&path).unwrap();
    let refs = |conn: &rusqlite::Connection| -> Vec<(i64, i64, i64, Vec<u8>)> {
        conn.prepare("SELECT id, refcount, len, hash FROM pieces ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let pending = count(&raw, "pieces WHERE codec = 2");
    assert!(pending > 50, "{pending} pieces wait");
    assert_eq!(
        count(&raw, "pieces WHERE codec = 1"),
        0,
        "an insert packs nothing"
    );
    // The to-do list is an index, not a scan.
    let plan: Vec<String> = raw
        .prepare("EXPLAIN QUERY PLAN SELECT id, len, bytes FROM pieces WHERE codec = 2 ORDER BY id LIMIT 5")
        .unwrap()
        .query_map([], |r| r.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(
        plan.iter().any(|p| p.contains("pieces_pending")),
        "{plan:?}"
    );

    let before = stored(&store).await;
    let columns = columns(&store).await;
    let needles = [
        "synthetic footer",
        "zq",
        "Token-0003",
        "\r\n\r\n<!doctype",
        "ok",
        "csrf=",
    ];
    let mut answers = Vec::new();
    for needle in needles {
        for bodies in [false, true] {
            let got = ids(&store, text_query(needle, bodies)).await;
            assert_eq!(
                got,
                brute(&before, &columns, needle, bodies),
                "{needle:?} pending"
            );
            answers.push(got);
        }
    }
    let counted = refs(&raw);
    assert_piece_integrity(&raw);

    let packed = store.pack_pending().await.unwrap();
    assert!(packed > 20, "{packed} pieces packed");
    assert_eq!(count(&raw, "pieces WHERE codec = 2"), 0);
    assert_eq!(count(&raw, "pieces WHERE codec = 1"), packed as i64);
    assert_eq!(
        store.pack_pending().await.unwrap(),
        0,
        "nothing left to pack"
    );
    assert_eq!(refs(&raw), counted, "ids, counts, lengths and hashes stay");
    assert_piece_integrity(&raw);
    assert_eq!(stored(&store).await, before, "byte for byte");
    let mut again = Vec::new();
    for needle in needles {
        for bodies in [false, true] {
            // Kept hit sets and a fresh needle alike.
            again.push(ids(&store, text_query(needle, bodies)).await);
        }
    }
    assert_eq!(again, answers);
    assert_eq!(
        ids(&store, text_query("</footer>", true)).await,
        brute(&before, &columns, "</footer>", true)
    );
    // New rows share packed pieces and add pending ones.
    fill(&store, &mut rng, 500, 20).await;
    assert!(count(&raw, "pieces WHERE codec = 2") > 0);
    assert_piece_integrity(&raw);
    assert_search_is_brute_force(&store, 21, "packed and pending").await;
}

/// Waits (bounded) until the background packer has left nothing pending.
async fn wait_until_packed(conn: &rusqlite::Connection) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while count(conn, "pieces WHERE codec = 2") > 0 {
        assert!(
            Instant::now() < deadline,
            "the background packer never finished"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The to-do list survives a quit: pieces a run left pending are found at
/// the next open and packed in the background, and so are the pieces of
/// later inserts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pieces_left_pending_are_packed_by_the_next_run() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let mut rng = Rng(0x0bac_4901);
    let before = {
        let store = HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
        fill(&store, &mut rng, 0, 40).await;
        stored(&store).await
        // Dropped with everything pending, as a quit or a crash leaves it.
    };
    let raw = rusqlite::Connection::open(&path).unwrap();
    assert!(count(&raw, "pieces WHERE codec = 2") > 20);
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    assert!(
        count(&raw, "pieces WHERE codec = 2") > 20,
        "off in this crate's tests"
    );
    store.set_background_packing(true);
    wait_until_packed(&raw).await;
    assert!(count(&raw, "pieces WHERE codec = 1") > 10);
    assert_eq!(stored(&store).await, before);
    assert_piece_integrity(&raw);
    // An insert starts it again.
    fill(&store, &mut rng, 100, 30).await;
    wait_until_packed(&raw).await;
    assert_piece_integrity(&raw);
    assert_search_is_brute_force(&store, 31, "packed in the background").await;
}

/// Dropping the last handle stops the background packer promptly (the drop
/// itself never waits for it): the connections close, the file is not
/// written afterwards and what stayed pending is still pending (and packed
/// by the next run).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_background_packer_stops_with_the_last_handle() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let mut rng = Rng(0x00d4_0991);
    store.set_background_packing(true);
    fill(&store, &mut rng, 0, 150).await;
    let other = store.clone();
    drop(store);
    drop(other);
    let snapshot = || -> Vec<(String, Vec<u8>)> {
        let mut files: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap())
            // A file the closing connections remove meanwhile is gone.
            .filter_map(|e| {
                let bytes = std::fs::read(e.path()).ok()?;
                Some((e.file_name().to_string_lossy().into_owned(), bytes))
            })
            .collect();
        files.sort();
        files
    };
    // The packer lets go within a piece or a step of it.
    let deadline = Instant::now() + Duration::from_secs(5);
    let after_drop = loop {
        let files = snapshot();
        if files.len() == 1 {
            break files;
        }
        assert!(
            Instant::now() < deadline,
            "the connections are never closed: {:?}",
            files.iter().map(|(n, _)| n).collect::<Vec<_>>()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(after_drop[0].0, "h.db", "no WAL is left");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(snapshot(), after_drop, "nothing writes after the drop");
    let raw = rusqlite::Connection::open(&path).unwrap();
    assert_piece_integrity(&raw);
}

/// The packer against inserts, completes, deletes and a clear, all at
/// once: nothing it does resurrects a collected piece, moves a count or
/// changes a byte.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn packing_alongside_writes_keeps_every_row_exact() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let packer = tokio::spawn({
        let (store, done) = (store.clone(), Arc::clone(&done));
        async move {
            let mut packed = 0u64;
            while !done.load(std::sync::atomic::Ordering::SeqCst) {
                packed += store.pack_pending().await.unwrap();
                tokio::task::yield_now().await;
            }
            packed
        }
    });
    let layout = layout();
    let mut rng = Rng(0x0000_c0c0_44e4);
    let mut expected: std::collections::BTreeMap<i64, (Vec<u8>, Option<Vec<u8>>)> =
        std::collections::BTreeMap::new();
    for round in 0..40usize {
        let mut batch = Vec::new();
        let mut bytes = Vec::new();
        for i in 0..6 {
            let (host, req, resp) = synth(&mut rng, round * 6 + i, &layout);
            batch.push(NewEntry::from_exchange(exchange_of(
                round * 6 + i,
                host,
                &req,
                resp.as_deref(),
            )));
            bytes.push((req, resp));
        }
        let rows = store.insert(batch).await.unwrap();
        for (row, b) in rows.iter().zip(bytes) {
            expected.insert(row.id.0, b);
        }
        // Delete some of the rows just written (their pieces may be in
        // the packer's hands) and some old ones.
        let gone: Vec<i64> = expected
            .keys()
            .copied()
            .filter(|id| (id + round as i64) % 4 == 0)
            .collect();
        for id in &gone {
            expected.remove(id);
        }
        store
            .delete(gone.into_iter().map(HistoryId).collect())
            .await
            .unwrap();
        if round == 25 {
            store.clear().await.unwrap();
            expected.clear();
        }
    }
    done.store(true, std::sync::atomic::Ordering::SeqCst);
    let packed = packer.await.unwrap() + store.pack_pending().await.unwrap();
    assert!(packed > 0);
    let raw = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(count(&raw, "pieces WHERE codec = 2"), 0);
    assert_piece_integrity(&raw);
    let now = stored(&store).await;
    assert_eq!(now.len(), expected.len());
    for (id, req, resp) in now {
        let (want_req, want_resp) = &expected[&id];
        assert_eq!(&req, want_req, "row {id}");
        assert_eq!(&resp, want_resp, "row {id}");
    }
}

/// A pending piece whose recorded length is wrong is an error for the
/// reads that need it and is settled, not packed and not retried, by the
/// packer; an in-memory store packs through its one connection.
#[tokio::test]
async fn a_damaged_pending_piece_is_an_error_and_is_not_packed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let mut resp = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\n".to_vec();
    resp.extend_from_slice(&b"words that pack well ".repeat(400));
    let req = b"GET /p HTTP/1.1\r\nHost: p\r\n\r\n".as_slice();
    let rows = insert(
        &store,
        vec![exchange_raw(1, Scheme::Http, "p", req, Some(&resp))],
    )
    .await;
    let raw = rusqlite::Connection::open(&path).unwrap();
    for sql in [
        "UPDATE pieces SET len = len + 1 WHERE codec = 2",
        "UPDATE pieces SET len = -1 WHERE codec = 2",
        "UPDATE pieces SET len = 9223372036854775807 WHERE codec = 2",
    ] {
        store.clear().await.unwrap();
        let rows = insert(
            &store,
            vec![exchange_raw(1, Scheme::Http, "p", req, Some(&resp))],
        )
        .await;
        assert!(raw.execute(sql, []).unwrap() > 0);
        let err = store.get(rows[0].id).await.unwrap_err();
        assert!(err.is_corrupt(), "{sql}: {err}");
        assert_eq!(store.pack_pending().await.unwrap(), 0, "{sql}");
        assert_eq!(
            count(&raw, "pieces WHERE codec = 2"),
            0,
            "settled, not retried"
        );
        assert_eq!(count(&raw, "pieces WHERE codec = 1"), 0);
        assert!(store.get(rows[0].id).await.unwrap_err().is_corrupt());
        let _ = store.query(text_query("pack well", true)).await;
    }
    drop(rows);

    let mem = mem().await;
    let rows = insert(
        &mem,
        vec![exchange_raw(1, Scheme::Http, "p", req, Some(&resp))],
    )
    .await;
    assert!(mem.pack_pending().await.unwrap() >= 1);
    assert_eq!(mem.pack_pending().await.unwrap(), 0);
    let rec = mem.get(rows[0].id).await.unwrap().unwrap();
    assert_eq!(rec.response.unwrap().as_bytes(), resp.as_slice());
    assert_eq!(
        ids(&mem, text_query("pack well", true)).await,
        vec![rows[0].id.0]
    );
}

/// What keeps a kept hit set right (see `textsearch`): a failed write
/// leaves it as it was, because nothing it covers changed.
#[tokio::test]
async fn a_kept_hit_set_survives_failed_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let raw = rusqlite::Connection::open(&path).unwrap();
    let req = b"GET / HTTP/1.1\r\nHost: k.example\r\n\r\n".as_slice();
    let with = b"HTTP/1.1 200 OK\r\nX-Mark: wanted\r\n\r\nbody".as_slice();
    for bodies in [false, true] {
        store.clear().await.unwrap();
        let q = || text_query("x-mark: wanted", bodies);
        let a = insert(
            &store,
            vec![exchange_raw(1, Scheme::Http, "k.example", req, Some(with))],
        )
        .await;
        let p = store
            .insert(vec![NewEntry::pending(exchange_raw(
                2,
                Scheme::Http,
                "k.example",
                req,
                None,
            ))])
            .await
            .unwrap();
        assert_eq!(ids(&store, q()).await, vec![a[0].id.0]);
        let kept = store.text_sets_kept();
        // An insert that fails: its rows never were.
        raw.execute_batch(
            "CREATE TRIGGER boom BEFORE INSERT ON entries WHEN NEW.host = 'boom.example'
             BEGIN SELECT RAISE(ABORT, 'boom'); END;
             CREATE TRIGGER stay BEFORE UPDATE OF outcome ON entries
             BEGIN SELECT RAISE(ABORT, 'stay'); END;",
        )
        .unwrap();
        assert!(store
            .insert(vec![
                NewEntry::from_exchange(exchange_raw(
                    3,
                    Scheme::Http,
                    "k.example",
                    req,
                    Some(with)
                )),
                NewEntry::from_exchange(exchange_raw(
                    4,
                    Scheme::Http,
                    "boom.example",
                    req,
                    Some(with)
                )),
            ])
            .await
            .is_err());
        assert_eq!(ids(&store, q()).await, vec![a[0].id.0]);
        // A `complete` that fails: the pending row keeps its old bytes.
        assert!(store
            .complete(
                p[0].id,
                NewEntry::from_exchange(exchange_raw(
                    2,
                    Scheme::Http,
                    "k.example",
                    req,
                    Some(with)
                )),
            )
            .await
            .is_err());
        assert_eq!(ids(&store, q()).await, vec![a[0].id.0]);
        assert_eq!(store.text_sets_kept(), kept, "extended, not thrown away");
        raw.execute_batch("DROP TRIGGER boom; DROP TRIGGER stay;")
            .unwrap();
        // The same `complete`, succeeding now, is seen.
        store
            .complete(
                p[0].id,
                NewEntry::from_exchange(exchange_raw(
                    2,
                    Scheme::Http,
                    "k.example",
                    req,
                    Some(with),
                )),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ids(&store, q()).await, vec![a[0].id.0, p[0].id.0]);
        // Packing does not touch what a set holds.
        store.pack_pending().await.unwrap();
        assert_eq!(ids(&store, q()).await, vec![a[0].id.0, p[0].id.0]);
        assert_piece_integrity(&raw);
    }
}

/// Every live row as it must read back: `id -> (request, response)`.
type Expected = std::collections::BTreeMap<i64, (Vec<u8>, Vec<u8>)>;

/// Inserts `rows` in one batch and records them in `expected`.
async fn put_rows(
    store: &HistoryStore,
    expected: &mut Expected,
    rows: Vec<(Vec<u8>, Vec<u8>)>,
) -> Vec<i64> {
    let xs = rows
        .iter()
        .enumerate()
        .map(|(n, (q, r))| exchange_raw(n as u64 + 1, Scheme::Http, "memo.example", q, Some(r)))
        .collect();
    let done = insert(store, xs).await;
    let mut ids = Vec::new();
    for (s, row) in done.iter().zip(rows) {
        expected.insert(s.id.0, row);
        ids.push(s.id.0);
    }
    ids
}

/// Reads every row back through the passes over many rows and compares
/// byte for byte.
async fn check_passes(store: &HistoryStore, expected: &Expected) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let n = store
        .for_each_message(move |id, _, req, resp| {
            sink.lock().unwrap().push((id.0, req, resp));
        })
        .await
        .unwrap();
    assert_eq!(n as usize, expected.len());
    let seen = std::mem::take(&mut *seen.lock().unwrap());
    assert_eq!(seen.len(), expected.len());
    for (id, req, resp) in seen {
        let (q, r) = &expected[&id];
        assert_eq!(&req, q, "for_each_message request of {id}");
        assert_eq!(resp.as_ref(), Some(r), "for_each_message response of {id}");
    }
    let page = store
        .exchanges(ExchangePage::Before(None), usize::MAX, usize::MAX)
        .await
        .unwrap();
    assert_eq!(page.len(), expected.len());
    for x in page {
        let (q, r) = &expected[&x.id.0];
        assert_eq!(&x.request, q, "exchanges request of {}", x.id.0);
        let cap = crate::graph::observe::RESPONSE_HEAD_CAP.min(r.len());
        assert_eq!(x.response_head.as_slice(), &r[..cap]);
    }
    // Capped reads cut through shared lines at many lengths.
    let ids: Vec<HistoryId> = expected.keys().map(|&i| HistoryId(i)).collect();
    for cap in [0, 5, 17, 40, 63, usize::MAX] {
        let heads = store.request_heads(ids.clone(), cap).await.unwrap();
        assert_eq!(heads.len(), expected.len());
        for (s, head) in heads {
            let q = &expected[&s.id.0].0;
            assert_eq!(&head[..], &q[..cap.min(q.len())], "cap {cap} of {}", s.id.0);
        }
    }
}

/// A pass over many rows (`for_each_message`, `exchanges`,
/// `request_heads`) looks each head line up once and keeps it: the bytes
/// it returns are the stored bytes, for rows that share header lines and
/// rows that do not, and stay so after a head line was collected, after a
/// new line was stored and after `clear` (piece ids are never reused).
#[tokio::test]
async fn passes_over_many_rows_return_exact_bytes_across_gc_and_clear() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let raw = rusqlite::Connection::open(&path).unwrap();
    let max_head = || -> i64 {
        raw.query_row("SELECT coalesce(max(id), 0) FROM head_pieces", [], |r| {
            r.get(0)
        })
        .unwrap()
    };
    let head_id = |line: &[u8]| -> Option<i64> {
        raw.query_row("SELECT id FROM head_pieces WHERE bytes = ?", [line], |r| {
            r.get(0)
        })
        .ok()
    };
    let message = |i: usize, extra: &str| -> (Vec<u8>, Vec<u8>) {
        let req = format!(
            "GET /m/{i} HTTP/1.1\r\nHost: memo.example\r\nAccept: */*\r\nX-Row: {i}\r\n{extra}\r\n"
        )
        .into_bytes();
        let body = format!("body of row {i} ").repeat(1 + i % 7);
        let resp = format!(
            "HTTP/1.1 200 OK\r\nServer: memo\r\nX-Row: {i}\r\n{extra}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes();
        (req, resp)
    };
    let mut expected = Expected::new();

    // Rows sharing most header lines, each with one line of its own.
    let shared: Vec<_> = (0..300).map(|i| message(i, "X-Shared: yes\r\n")).collect();
    put_rows(&store, &mut expected, shared).await;
    // Rows with an extra line no other row has.
    let solo: Vec<_> = (300..340)
        .map(|i| message(i, &format!("X-Solo-{i}: {i}\r\n")))
        .collect();
    put_rows(&store, &mut expected, solo).await;
    // Rows using a line only they use, collected below.
    let doomed: Vec<_> = (340..360).map(|i| message(i, "X-Gone: soon\r\n")).collect();
    let doomed = put_rows(&store, &mut expected, doomed).await;
    check_passes(&store, &expected).await;

    let gone_id = head_id(b"X-Gone: soon\r\n").unwrap();
    let top = max_head();
    store
        .delete(doomed.iter().map(|&i| HistoryId(i)).collect())
        .await
        .unwrap();
    for i in doomed {
        expected.remove(&i);
    }
    assert_eq!(head_id(b"X-Gone: soon\r\n"), None, "collected");
    // A new line gets a new id, never the collected one.
    let later: Vec<_> = (360..380).map(|i| message(i, "X-Fresh: new\r\n")).collect();
    put_rows(&store, &mut expected, later).await;
    let fresh = head_id(b"X-Fresh: new\r\n").unwrap();
    assert!(fresh > top && fresh != gone_id, "{fresh} vs {top}");
    check_passes(&store, &expected).await;

    // After `clear` the old ids are not handed out again either.
    let top = max_head();
    store.clear().await.unwrap();
    expected.clear();
    let again: Vec<_> = (0..50).map(|i| message(i, "X-Shared: yes\r\n")).collect();
    put_rows(&store, &mut expected, again).await;
    let min_new: i64 = raw
        .query_row("SELECT min(id) FROM head_pieces", [], |r| r.get(0))
        .unwrap();
    assert!(min_new > top, "{min_new} vs {top}");
    check_passes(&store, &expected).await;
    assert_piece_integrity(&raw);
}

/// QA-PS3-1: one v8 row whose blob holds TEXT instead of BLOB (a damaged
/// value; a v8 build fails only that row's read) must stop the upgrade as a
/// [`HistoryError::Migration`], not as [`HistoryError::Corrupt`]: the app
/// sets a corrupt file aside and starts an empty history, which the brief
/// rules out for a failed upgrade.
#[tokio::test]
async fn a_damaged_value_in_a_v8_file_fails_the_upgrade_not_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let entries = fixture_entries();
    v8_file(&path, &entries[..4]);
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE blobs SET bytes = CAST(bytes AS TEXT) \
             WHERE hash = (SELECT req_hash FROM messages WHERE id = 2)",
            [],
        )
        .unwrap();
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
    }
    let err = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap_err();
    assert!(
        !err.is_corrupt(),
        "a failed upgrade must not read as a damaged file: {err}"
    );
    assert!(matches!(err, HistoryError::Migration(_)), "{err}");
    assert_eq!(user_version(&rusqlite::Connection::open(&path).unwrap()), 8);
}

/// QA-PS3-1, the error itself: what stopped the upgrade is kept for the
/// log, its class is not "damaged file", and the file is byte for byte
/// what it was.
#[tokio::test]
async fn an_error_inside_the_upgrade_is_a_step_failure() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    v8_file(&path, &fixture_entries()[..4]);
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE blobs SET bytes = CAST(bytes AS TEXT) \
             WHERE hash = (SELECT resp_hash FROM messages WHERE id = 3)",
            [],
        )
        .unwrap();
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let err = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap_err();
    match &err {
        HistoryError::Migration(m @ MigrationFailure::Step { source }) => {
            assert!(source.is_corrupt(), "the cause is kept: {source}");
            assert_eq!(m.cause(), FailureCause::Other);
        }
        other => panic!("{other:?}"),
    }
    assert!(!err.is_corrupt() && !err.is_locked());
    assert_eq!(std::fs::read(&path).unwrap(), before, "byte-identical");
}

/// Decision "PS3 review decisions" (4): a new file and a migrated one are
/// laid out for incremental vacuuming, and draining the packer hands the
/// pages packing freed back to the disk, without a `VACUUM`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn packing_hands_the_freed_space_back_to_the_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let raw = rusqlite::Connection::open(&path).unwrap();
    let pragma = |conn: &rusqlite::Connection, name: &str| -> i64 {
        conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(pragma(&raw, "auto_vacuum"), 2, "incremental");
    let mut rng = Rng(0x7ac1_a1e5);
    fill(&store, &mut rng, 0, 200).await;
    let rows = stored(&store).await;
    // The main file once the log is folded in.
    let size = |conn: &rusqlite::Connection| -> u64 {
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        std::fs::metadata(&path).unwrap().len()
    };
    let before = size(&raw);
    assert!(store.pack_pending().await.unwrap() > 20);
    let after = size(&raw);
    assert_eq!(
        pragma(&raw, "freelist_count"),
        0,
        "every free page handed back"
    );
    // Without the hand-back the file keeps its size (the free pages stay
    // inside it); how much it shrinks depends on how well the pieces
    // compress (the bench measures real sessions).
    assert!(
        after < before,
        "the file shrinks: {before} -> {after} bytes"
    );
    assert_eq!(stored(&store).await, rows, "byte for byte");
    assert_piece_integrity(&raw);

    // A migrated file too.
    let old = dir.path().join("old.sqlite");
    v8_file(&old, &fixture_entries());
    drop(
        HistoryStore::open(&old, StoreOptions::default())
            .await
            .unwrap(),
    );
    let conn = rusqlite::Connection::open(&old).unwrap();
    assert_eq!(pragma(&conn, "auto_vacuum"), 2, "set before the compaction");
}

/// Item 9 of the PS3 review: dropping the last handle never waits for the
/// packer, even while the packer waits for the writer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropping_the_last_handle_never_waits_for_the_packer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    fill(&store, &mut Rng(0x0d70_9000), 0, 120).await;
    let inner = Arc::clone(&store.inner);
    let (held, holding) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let _writer = inner
            .writer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        held.send(()).unwrap();
        // Held until the drop has returned.
        let _ = released.recv();
    });
    holding.recv().unwrap();
    store.set_background_packing(true);
    // The packer has read a batch and waits for the writer by now.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (dropped, done) = std::sync::mpsc::channel();
    let dropper = std::thread::spawn(move || {
        drop(store);
        let _ = dropped.send(());
    });
    // The writer stays held meanwhile, so a drop that waited for the packer
    // would never return: the bound only ends that hang.
    let returned = done.recv_timeout(Duration::from_secs(20)).is_ok();
    drop(release);
    dropper.join().unwrap();
    holder.join().unwrap();
    assert!(returned, "the drop waited for the packer");
}

/// Item 8 of the PS3 review: a body piece that does not unpack to exactly
/// its recorded length fails a body search, as it fails a read, raw or
/// packed; it never makes a hit on a row `get` refuses.
#[tokio::test]
async fn a_body_piece_of_the_wrong_length_fails_a_search_as_it_fails_a_read() {
    for packed in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("h.db");
        let store = HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
        let mut resp = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\n".to_vec();
        resp.extend_from_slice(&b"the needle-in-body sits in every line here. ".repeat(40));
        let req = b"GET / HTTP/1.1\r\nHost: p\r\n\r\n".as_slice();
        let row = insert(
            &store,
            vec![exchange_raw(1, Scheme::Http, "p", req, Some(&resp))],
        )
        .await;
        if packed {
            assert!(store.pack_pending().await.unwrap() >= 1);
        }
        let raw = rusqlite::Connection::open(&path).unwrap();
        raw.execute("UPDATE pieces SET len = len - 1", []).unwrap();
        // A store opened now: no kept set, nothing remembered.
        drop(store);
        let store = HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
        let read = store.get(row[0].id).await;
        assert!(read.is_err_and(|e| e.is_corrupt()), "packed: {packed}");
        match store.query(text_query("needle-in-body", true)).await {
            Err(e) => assert!(e.is_corrupt(), "packed: {packed}: {e}"),
            Ok(rows) => panic!("packed: {packed}: a hit on a damaged row: {}", rows.len()),
        }
    }
}

/// Item 10 of the PS3 review: a search decodes a recipe within the cap its
/// row's recorded length gives, as a read does; a recipe naming more
/// pieces than its message has bytes fails both.
#[tokio::test]
async fn a_recipe_longer_than_its_recorded_length_fails_a_search_as_it_fails_a_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let req = b"GET / HTTP/1.1\r\nHost: cap.example\r\nX-A: 1\r\nX-B: 2\r\n\r\n".as_slice();
    let row = insert(
        &store,
        vec![exchange_raw(1, Scheme::Http, "cap.example", req, None)],
    )
    .await;
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE entries SET req_len = 2 WHERE id = ?", [row[0].id.0])
        .unwrap();
    drop(store);
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    assert!(store.get(row[0].id).await.is_err_and(|e| e.is_corrupt()));
    for bodies in [false, true] {
        let found = store.query(text_query("x-b: 2", bodies)).await;
        assert!(found.is_err_and(|e| e.is_corrupt()), "bodies: {bodies}");
    }
}

/// The head map is what answers head-only search, and it stays right
/// through every kind of write (the brute-force session covers inserts,
/// completes, deletes and a clear on it; here completes after it was
/// built); a project whose head-line ids do not fit it is searched without
/// it, with the same answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn head_search_with_and_without_the_head_map_answers_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let mut rng = Rng(0x4ead_3a90);
    let pending = fill(&store, &mut rng, 0, 80).await;
    assert!(!pending.is_empty());
    assert_search_is_brute_force(&store, 51, "with the map").await;
    let rows = store.head_map_rows();
    assert!(rows.is_some_and(|n| n >= 80), "the map answers: {rows:?}");
    for (id, end) in &pending {
        store
            .complete(*id, NewEntry::from_exchange(end.clone()))
            .await
            .unwrap()
            .unwrap();
    }
    assert_search_is_brute_force(&store, 52, "completed under the map").await;
    // Deleted rows: their pieces go, and the map never asks for them.
    let gone: Vec<HistoryId> = stored(&store)
        .await
        .iter()
        .map(|(id, _, _)| HistoryId(*id))
        .step_by(3)
        .collect();
    assert_eq!(store.delete(gone.clone()).await.unwrap(), gone.len());
    assert_search_is_brute_force(&store, 54, "deleted under the map").await;
    assert!(store.head_map_rows().is_some(), "kept through a delete");
    // A clear, then new rows: the map is built afresh.
    store.clear().await.unwrap();
    assert_search_is_brute_force(&store, 55, "cleared").await;
    fill(&store, &mut rng, 200, 30).await;
    assert_search_is_brute_force(&store, 56, "refilled after a clear").await;
    assert!(store.head_map_rows().is_some_and(|n| n >= 30));
    // Head-line ids past 32 bits: the map steps aside.
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute(
            "UPDATE sqlite_sequence SET seq = 4294967300 WHERE name = 'head_pieces'",
            [],
        )
        .unwrap();
    fill(&store, &mut rng, 100, 40).await;
    assert_search_is_brute_force(&store, 53, "without the map").await;
    assert_eq!(store.head_map_rows(), None, "past its caps");
}

/// `n` rows with 64 KiB responses of bytes that neither repeat nor
/// compress (about `n` × 64 KiB of pieces), packed.
async fn big_rows(store: &HistoryStore, rng: &mut Rng, n: usize) -> Vec<HistoryId> {
    let mut ids = Vec::new();
    for i in 0..n {
        let req = format!("GET /big/{i} HTTP/1.1\r\nHost: cdn.example\r\n\r\n").into_bytes();
        let body = rng.binary(64 * 1024);
        let mut resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        resp.extend_from_slice(&body);
        let rows = store
            .insert(vec![NewEntry::from_exchange(exchange_of(
                i,
                "cdn.example",
                &req,
                Some(&resp),
            ))])
            .await
            .unwrap();
        ids.extend(rows.iter().map(|r| r.id));
    }
    store.pack_pending().await.unwrap();
    ids
}

/// The main file's size once its log is folded in: a `TRUNCATE`
/// checkpoint, retried while another connection (the packer's own
/// checkpoint, a reader) keeps it from folding in the whole log. A busy
/// checkpoint leaves the file at whatever size an earlier one cut it to
/// (QA-3000).
fn main_file_bytes(conn: &rusqlite::Connection, path: &Path) -> u64 {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let busy: i64 = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
            .unwrap();
        if busy == 0 {
            return std::fs::metadata(path).unwrap().len();
        }
        assert!(
            Instant::now() < deadline,
            "the log was never folded into the main file"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A pragma's value.
fn pragma_of(conn: &rusqlite::Connection, name: &str) -> i64 {
    conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
        .unwrap()
}

/// Waits (at most a minute) until the background packer's job has ended
/// and the file has no free page: the job's last step is its checkpoint,
/// so the file has shrunk as far as the job takes it (QA-3000).
async fn wait_until_handed_back(store: &HistoryStore, conn: &rusqlite::Connection) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while store.packer_busy() || pragma_of(conn, "freelist_count") > 0 {
        assert!(
            Instant::now() < deadline,
            "the packer never finished handing the free pages back"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[test]
fn free_space_at_open_is_handed_back_past_a_quarter_and_8_mib() {
    use crate::history::store::reclaim_due;
    // 4 KiB pages: 8 MiB is 2048 pages.
    assert!(reclaim_due(4000, 2049, 4096));
    assert!(!reclaim_due(4000, 2048, 4096), "not past 8 MiB");
    assert!(!reclaim_due(10_000, 2500, 4096), "a quarter is not past it");
    assert!(reclaim_due(10_000, 2501, 4096));
    assert!(!reclaim_due(100, 90, 4096), "a small file keeps its pages");
    assert!(!reclaim_due(0, 0, 4096));
    assert!(
        !reclaim_due(i64::MAX, i64::MAX / 8, i64::MAX),
        "no overflow"
    );
}

/// QA-PS3-5: deleting rows gives their space back to the disk in the
/// background, without a new insert to wake the packer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_rows_hands_their_space_back_without_new_traffic() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let raw = rusqlite::Connection::open(&path).unwrap();
    let ids = big_rows(&store, &mut Rng(0x5eed_de1e), 120).await;
    store.set_background_packing(true);
    wait_until_handed_back(&store, &raw).await;
    let before = main_file_bytes(&raw, &path);
    let (gone, kept) = ids.split_at(100);
    assert_eq!(store.delete(gone.to_vec()).await.unwrap(), 100);
    wait_until_handed_back(&store, &raw).await;
    let after = main_file_bytes(&raw, &path);
    assert!(
        after < before / 2,
        "the file shrinks: {before} -> {after} bytes"
    );
    assert_eq!(stored(&store).await.len(), kept.len());
    // A clear too.
    assert_eq!(store.clear().await.unwrap(), kept.len());
    wait_until_handed_back(&store, &raw).await;
    assert!(main_file_bytes(&raw, &path) < after);
    assert_piece_integrity(&raw);
}

/// QA-PS3-4: a file that opens with many free pages hands them back in
/// the background (it is laid out for incremental vacuuming).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_opened_with_many_free_pages_hands_them_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    {
        let store = HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
        let ids = big_rows(&store, &mut Rng(0xf4ee_0001), 200).await;
        // Background packing is off in this crate's tests: the pages
        // stay free.
        store.delete(ids[..190].to_vec()).await.unwrap();
    }
    let raw = rusqlite::Connection::open(&path).unwrap();
    let before = main_file_bytes(&raw, &path);
    let free = pragma_of(&raw, "freelist_count");
    assert!(
        free * 4 > pragma_of(&raw, "page_count"),
        "{free} free pages"
    );
    let store = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    assert!(store.reclaim_wanted(), "due");
    store.set_background_packing(true);
    wait_until_handed_back(&store, &raw).await;
    let after = main_file_bytes(&raw, &path);
    assert!(
        after < before / 2,
        "the file shrinks: {before} -> {after} bytes"
    );
    assert_eq!(stored(&store).await.len(), 10);
    assert_piece_integrity(&raw);
}

/// QA-PS3-4, the reported case: an upgrade stopped during its compaction
/// leaves a v9 file that is not laid out for incremental vacuuming, with
/// the old layout's pages free. The next open finishes the compaction.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unfinished_compaction_is_finished_at_the_next_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    drop(
        HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap(),
    );
    {
        let raw = rusqlite::Connection::open(&path).unwrap();
        raw.execute_batch("PRAGMA auto_vacuum = NONE; VACUUM;")
            .unwrap();
        assert_eq!(pragma_of(&raw, "auto_vacuum"), 0);
    }
    {
        let store = HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
        let ids = big_rows(&store, &mut Rng(0xf4ee_0002), 200).await;
        store.delete(ids[..190].to_vec()).await.unwrap();
    }
    let raw = rusqlite::Connection::open(&path).unwrap();
    let before = main_file_bytes(&raw, &path);
    assert!(pragma_of(&raw, "freelist_count") > 2048);
    let (store, seen) = open_recording(&path).await;
    let store = store.unwrap();
    assert!(
        matches!(seen.as_slice(), [MigrationProgress::Compacting]),
        "{seen:?}"
    );
    // A fresh connection: `auto_vacuum` answers from what a connection
    // read when it opened.
    let fresh = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(pragma_of(&fresh, "auto_vacuum"), 2, "laid out for it now");
    assert_eq!(pragma_of(&raw, "freelist_count"), 0);
    let after = main_file_bytes(&raw, &path);
    assert!(
        after < before / 2,
        "the file shrinks: {before} -> {after} bytes"
    );
    assert!(!store.reclaim_wanted());
    assert_eq!(stored(&store).await.len(), 10);
    assert_piece_integrity(&raw);
}
