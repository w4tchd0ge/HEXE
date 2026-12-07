//! Adversarial SC2 engine cases written by QA in Phase 4, before reading the
//! passive check code: raw bytes the fixture strings cannot hold (invalid
//! UTF-8, gzip), hostile sizes (20k headers, 5k cookies, a 270 KB JWT,
//! corrupt gzip, obs-fold), a scope change while the runner is live, a
//! sweep cancelled part-way and rerun, and the `IssueBook` rotation
//! boundary. Failure messages start with their reason class.

use std::io::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hexe_core::findings::Severity;
use hexe_core::history::{HistoryId, HistoryStore, NewEntry, StoreOptions, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::insertion::Context;
use hexe_core::matcher::{HitRecord, MatcherId, PayloadView};
use hexe_core::net::{Scheme, Target};
use hexe_core::scanner::{
    CheckInfo, Issue, IssueBook, IssueKey, PassiveExchange, PassiveRunner, MAX_BOOK_ENTRIES,
};
use hexe_core::scope::{Scope, ScopeRule};
use tokio_util::sync::CancellationToken;

use crate::fixture::get;
use crate::passive::{fake, fake_pem, html, jwt, scope, store_ex, Ex, ALNUM, HARDENED, PAGE};

fn builtin() -> PassiveRunner {
    PassiveRunner::builtin()
        .expect("built-ins load")
        .with_scope(scope())
}

fn shop(scheme: Scheme) -> Target {
    let port = if scheme == Scheme::Https { 443 } else { 80 };
    Target::new(scheme, "shop.test", port)
}

/// Every built-in on one raw exchange; returns the check ids that fired.
fn inspect_raw(req: &[u8], resp: &[u8]) -> Vec<String> {
    let runner = builtin();
    let target = shop(Scheme::Https);
    let source = ToolSource::Proxy;
    runner
        .inspect(&PassiveExchange {
            id: HistoryId(1),
            source: &source,
            target: &target,
            request: req,
            response: Some(resp),
        })
        .into_iter()
        .map(|i| i.check_id)
        .collect()
}

fn raw_response(head: &[Vec<u8>], body: &[u8]) -> Vec<u8> {
    let mut out = b"HTTP/1.1 200 OK\r\n".to_vec();
    for h in head {
        out.extend_from_slice(h);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes());
    out.extend_from_slice(body);
    out
}

fn hardened() -> Vec<Vec<u8>> {
    HARDENED.iter().map(|h| h.as_bytes().to_vec()).collect()
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(bytes).expect("gzip");
    e.finish().expect("gzip")
}

// --- raw bytes ---------------------------------------------------------------

#[test]
fn invalid_utf8_headers_and_body_neither_panic_nor_hide_the_banner() {
    let mut head = hardened();
    head.push(b"Content-Type: text/html".to_vec());
    head.push(b"X-Bin: \xff\xfe\x80 \xc3\x28".to_vec());
    head.push(b"Set-Cookie: sessionid=\xff\xfe\xfd; Path=/".to_vec());
    head.push(b"Server: nginx/1.25.3".to_vec());
    let body = b"<html>\xff\xfe<p>\xc0\xaf ok</p></html>";
    let req = b"GET /\xff\xfe?q=\xc3\x28 HTTP/1.1\r\nHost: shop.test\r\nX-Raw: \x80\x81\r\n\r\n";
    let fired = inspect_raw(req, &raw_response(&head, body));
    assert!(
        fired.iter().any(|c| c == "version-banner"),
        "no issue: invalid UTF-8 elsewhere hid `Server: nginx/1.25.3` ({fired:?})"
    );
}

#[test]
fn a_gzip_encoded_body_is_read_decoded() {
    // Most real responses are compressed; the proxy stores the raw bytes.
    let pem = fake_pem(201);
    let body = gzip(pem.as_bytes());
    assert!(
        crate::req::find(&body, b"PRIVATE KEY").is_none(),
        "HARNESS ERROR: gzip left the PEM marker readable"
    );
    let head = vec![
        b"Content-Type: text/plain".to_vec(),
        b"Content-Encoding: gzip".to_vec(),
    ];
    let fired = inspect_raw(
        &get("/api/debug", &[]).into_bytes(),
        &raw_response(&head, &body),
    );
    assert!(
        fired.iter().any(|c| c == "secret-in-response"),
        "no issue: a PEM private key in a gzip-encoded body was not seen ({fired:?})"
    );
}

/// QA-2611 re-test (span mapping): checks read the de-chunked view, but a
/// hit's evidence span must name the **stored** raw bytes (the Issue
/// viewer highlights them). 40 one-byte chunks before the error text put
/// 200 bytes of chunk framing between view and raw offsets.
#[test]
fn a_hit_in_a_chunked_body_names_the_raw_bytes() {
    let text = "You have an error in your SQL syntax; check the manual";
    let mut raw = b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n".to_vec();
    for h in HARDENED {
        raw.extend_from_slice(h.as_bytes());
        raw.extend_from_slice(b"\r\n");
    }
    raw.extend_from_slice(b"Transfer-Encoding: chunked\r\n\r\n");
    for _ in 0..40 {
        raw.extend_from_slice(b"1\r\n \r\n");
    }
    raw.extend_from_slice(format!("{:x}\r\n{text}\r\n0\r\n\r\n", text.len()).as_bytes());
    let at = crate::req::find(&raw, text.as_bytes()).expect("HARNESS ERROR: text");
    let runner = builtin();
    let target = shop(Scheme::Https);
    let source = ToolSource::Proxy;
    let issues = runner.inspect(&PassiveExchange {
        id: HistoryId(1),
        source: &source,
        target: &target,
        request: &get("/report", &[]).into_bytes(),
        response: Some(&raw),
    });
    let issue = issues
        .iter()
        .find(|i| i.check_id == "error-text-in-traffic")
        .unwrap_or_else(|| panic!("HARNESS ERROR: no error-text issue"));
    let spans: Vec<_> = issue
        .hit
        .spans
        .iter()
        .filter(|s| s.which == hexe_core::findings::Side::Response)
        .collect();
    assert!(
        !spans.is_empty(),
        "evidence: the hit names no response span"
    );
    for s in spans {
        let (a, b) = (s.byte_range.start as usize, s.byte_range.end as usize);
        assert!(
            a >= at && b <= at + text.len(),
            "evidence: span {a}..{b} is not on the raw error text at {at}..{} ({:?})",
            at + text.len(),
            String::from_utf8_lossy(raw.get(a..b).unwrap_or_default())
        );
    }
}

#[test]
fn a_corrupt_gzip_body_does_not_panic() {
    let mut body = gzip(b"You have an error in your SQL syntax; check the manual");
    let n = body.len();
    body[n / 2..].iter_mut().for_each(|b| *b ^= 0x5a);
    let head = vec![
        b"Content-Type: text/html".to_vec(),
        b"Content-Encoding: gzip".to_vec(),
    ];
    let _ = inspect_raw(&get("/", &[]).into_bytes(), &raw_response(&head, &body));
    // A gzip bomb shape: 64 MiB of zeros compresses to ~64 KiB.
    let bomb = gzip(&vec![0u8; 64 << 20]);
    let started = Instant::now();
    let _ = inspect_raw(&get("/", &[]).into_bytes(), &raw_response(&head, &bomb));
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "a gzip bomb took {:?} to inspect",
        started.elapsed()
    );
}

#[test]
fn obs_fold_and_comma_folded_set_cookie_do_not_panic() {
    let sid = fake(202, 32, "0123456789abcdef");
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nSet-Cookie: sessionid={sid}; Path=/;\r\n Secure;\r\n\tHttpOnly\r\nSet-Cookie: a=1, sessionid2={sid}; Path=/, b=2\r\nContent-Length: 0\r\n\r\n"
    );
    let _ = inspect_raw(&get("/", &[]).into_bytes(), resp.as_bytes());
}

#[test]
fn twenty_thousand_headers_are_bounded_and_the_first_banner_is_read() {
    let mut head = vec![b"Server: nginx/1.25.3".to_vec()];
    head.extend(hardened());
    head.push(b"Content-Type: text/html".to_vec());
    head.extend((0..20_000).map(|i| format!("X-Pad-{i}: {}", "v".repeat(16)).into_bytes()));
    let started = Instant::now();
    let fired = inspect_raw(
        &get("/", &[]).into_bytes(),
        &raw_response(&head, PAGE.as_bytes()),
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "20k headers took {:?}",
        started.elapsed()
    );
    assert!(
        fired.iter().any(|c| c == "version-banner"),
        "no issue: the banner on the first header line was not read ({fired:?})"
    );
}

#[test]
fn five_thousand_set_cookies_are_bounded() {
    let mut head = hardened();
    head.push(b"Content-Type: text/html".to_vec());
    head.extend(
        (0..5_000).map(|i| format!("Set-Cookie: s{i}={}; Path=/", fake(i, 32, ALNUM)).into_bytes()),
    );
    let started = Instant::now();
    let _ = inspect_raw(
        &get("/", &[]).into_bytes(),
        &raw_response(&head, PAGE.as_bytes()),
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "5k Set-Cookie lines took {:?}",
        started.elapsed()
    );
}

#[test]
fn a_270_kb_jwt_is_bounded() {
    let claims = format!(
        "{{\"iss\":\"shop\",\"iat\":1767225600,\"blob\":\"{}\"}}",
        fake(203, 200_000, ALNUM)
    );
    let tok = jwt("{\"alg\":\"none\"}", &claims);
    let body = format!("{{\"a\":\"{tok}\",\"b\":\"{tok}\"}}");
    let started = Instant::now();
    let _ = inspect_raw(
        &get(
            &format!("/cb?t={}", &tok[..4000]),
            &[&format!("Authorization: Bearer {tok}")],
        )
        .into_bytes(),
        &raw_response(
            &[b"Content-Type: application/json".to_vec()],
            body.as_bytes(),
        ),
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "a 270 KB JWT took {:?}",
        started.elapsed()
    );
}

// --- scope change --------------------------------------------------------------

fn banner_on(host: &str) -> Ex {
    Ex::https(
        crate::passive::get_on(host, "/", &[]),
        html(&["Server: Apache/2.4.57 (Unix)"], PAGE),
    )
    .at_host(host)
}

fn banner_hosts(runner: &PassiveRunner) -> Vec<String> {
    runner
        .issue_book()
        .entries()
        .iter()
        .filter(|e| e.key.check_id == "version-banner")
        .map(|e| e.key.host.clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scope_change_applies_to_the_next_row() {
    let shared = scope();
    let runner = PassiveRunner::builtin()
        .expect("built-ins")
        .with_scope(shared.clone());
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .expect("store");
    store.set_insert_observer(runner.observer());
    store_ex(&store, &banner_on("later.test"), None)
        .await
        .expect("insert");
    runner.drain().await;
    assert!(
        banner_hosts(&runner).is_empty(),
        "unexpected issue: later.test was out of scope"
    );
    // The user adds later.test and drops shop.test.
    shared.set(Scope::new().include(ScopeRule::host("later.test").expect("rule")));
    store_ex(&store, &banner_on("later.test"), None)
        .await
        .expect("insert");
    store_ex(&store, &banner_on("shop.test"), None)
        .await
        .expect("insert");
    runner.drain().await;
    let hosts = banner_hosts(&runner);
    assert!(
        hosts.iter().any(|h| h == "later.test"),
        "no issue: a row stored after later.test joined the scope ({hosts:?})"
    );
    assert!(
        !hosts.iter().any(|h| h == "shop.test"),
        "unexpected issue: shop.test left the scope before its row ({hosts:?})"
    );
    // A sweep reads the scope at sweep time: the earlier later.test row is
    // already known, shop.test stays out.
    let r = runner.sweep(&store).await.expect("sweep");
    assert_eq!(r.rows, 3);
    assert!(
        !banner_hosts(&runner).iter().any(|h| h == "shop.test"),
        "unexpected issue: the sweep read an out-of-scope row"
    );
}

// --- sweep cancel + rerun ------------------------------------------------------

async fn banner_store(n: usize) -> HistoryStore {
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .expect("store");
    let banners = [
        "Server: Apache/2.4.57 (Unix)",
        "X-Powered-By: PHP/8.2.10",
        "Via: 1.1 squid/5.7",
    ];
    let mut batch = Vec::new();
    for i in 0..n {
        // A new host every 100 rows: per-host dedup keys keep growing.
        let host = format!("h{}.shop.test", i / 100);
        let req = crate::passive::get_on(&host, &format!("/items/{i}"), &[]);
        let resp = html(&[banners[i % banners.len()]], PAGE);
        batch.push(NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, host, 443),
            HttpMessage::request(req.into_bytes()),
            Some(HttpMessage::response(resp.into_bytes())),
        ));
        if batch.len() == 500 {
            store
                .insert(std::mem::take(&mut batch))
                .await
                .expect("insert");
        }
    }
    if !batch.is_empty() {
        store.insert(batch).await.expect("insert");
    }
    store
}

fn wide_runner() -> PassiveRunner {
    let s = Scope::new().include(ScopeRule::host("*.shop.test").expect("rule"));
    PassiveRunner::builtin()
        .expect("built-ins")
        .with_scope(hexe_core::scope::SharedScope::new(s))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sweep_cancelled_part_way_then_rerun_matches_a_full_sweep() {
    let store = banner_store(3_000).await;
    // The reference: one uninterrupted sweep.
    let full = wide_runner();
    let r = full.sweep(&store).await.expect("sweep");
    assert_eq!(r.rows, 3_000);
    assert!(!r.cancelled);
    let want = full.issue_book().len();
    assert!(want > 3, "HARNESS ERROR: the reference sweep booked {want}");

    // Cancelled from its own progress callback after the first report.
    let runner = wide_runner();
    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    let seen = Arc::new(AtomicU64::new(0));
    let s2 = seen.clone();
    let part = runner
        .sweep_with(&store, &cancel, move |done, _total| {
            s2.store(done, Ordering::SeqCst);
            if done > 0 {
                c2.cancel();
            }
        })
        .await
        .expect("sweep");
    assert!(part.cancelled, "sweep: the cancel was not reported");
    assert!(
        part.rows < 3_000,
        "sweep: a cancel after the first progress report still read {} rows",
        part.rows
    );
    let partial = runner.issue_book().len();
    assert!(
        partial < want,
        "sweep: the cancelled sweep booked everything"
    );
    assert_eq!(
        part.issues, partial,
        "sweep: the report's new-issue count is not what the book gained"
    );
    // Rerun: what the cancelled sweep found stays, the rest is added, and
    // nothing is booked twice.
    let rest = runner.sweep(&store).await.expect("sweep again");
    assert!(!rest.cancelled);
    assert_eq!(rest.rows, 3_000);
    assert_eq!(
        runner.issue_book().len(),
        want,
        "sweep: cancel + rerun differs from one full sweep"
    );
    assert_eq!(rest.issues, want - partial, "sweep: rerun's new count");
    // A sweep cancelled before it starts reads nothing and books nothing.
    let idle = wide_runner();
    let pre = CancellationToken::new();
    pre.cancel();
    let r = idle
        .sweep_with(&store, &pre, |_, _| {})
        .await
        .expect("sweep");
    assert!(
        r.cancelled && r.issues == 0,
        "sweep: a pre-cancelled sweep ran ({r:?})"
    );
    assert!(idle.issue_book().is_empty());
}

// --- IssueBook rotation boundary ---------------------------------------------

fn dummy_issue(check: &str, conf: f64, sev: Severity) -> Issue {
    Issue {
        check_id: check.into(),
        name: check.into(),
        severity: sev,
        tags: Vec::new(),
        confidence: conf,
        insertion: Context::PathSegment,
        payload: PayloadView::transformed(Vec::new(), Vec::new()),
        hit: HitRecord::empty(MatcherId::new("signature"), conf),
        origin_ref: "passive/x".into(),
        info: Arc::new(CheckInfo::default()),
        oast: Vec::new(),
    }
}

fn key(i: usize) -> IssueKey {
    IssueKey::passive(
        "version-banner",
        &Target::new(Scheme::Https, format!("h{i}.shop.test"), 443),
        None,
        None,
    )
}

#[test]
fn the_issue_book_rotates_at_exactly_max_entries() {
    let mut book = IssueBook::new();
    for i in 0..MAX_BOOK_ENTRIES {
        book.record_keyed(key(i), &dummy_issue("version-banner", 0.9, Severity::Info));
    }
    assert_eq!(book.len(), MAX_BOOK_ENTRIES);
    assert!(
        book.get(&key(0)).is_some(),
        "rotation: full book lost its oldest"
    );
    // A repeat at capacity is an occurrence, never an eviction.
    book.record_keyed(key(0), &dummy_issue("version-banner", 0.5, Severity::Low));
    assert_eq!(book.len(), MAX_BOOK_ENTRIES);
    let e0 = book.get(&key(0)).expect("key 0 still there");
    assert_eq!(e0.occurrences, 2, "rotation: the repeat was not counted");
    assert_eq!(
        e0.issue.severity,
        Severity::Low,
        "rotation: higher severity kept"
    );
    assert!(
        (e0.issue.confidence - 0.9).abs() < 1e-9,
        "rotation: higher confidence kept"
    );
    // One new flaw past the cap drops exactly the oldest.
    book.record_keyed(
        key(MAX_BOOK_ENTRIES),
        &dummy_issue("version-banner", 0.9, Severity::Info),
    );
    assert_eq!(
        book.len(),
        MAX_BOOK_ENTRIES,
        "rotation: the book grew past its cap"
    );
    assert!(
        book.get(&key(0)).is_none(),
        "rotation: the oldest entry was kept"
    );
    assert!(
        book.get(&key(1)).is_some(),
        "rotation: more than one entry was dropped"
    );
    assert!(
        book.get(&key(MAX_BOOK_ENTRIES)).is_some(),
        "rotation: the newest was dropped"
    );
    // A full book round-trips whole.
    let (back, skipped) = IssueBook::from_jsonl_bytes(book.to_jsonl().as_bytes());
    assert_eq!(skipped, 0);
    assert_eq!(
        back.len(),
        MAX_BOOK_ENTRIES,
        "rotation: a full book does not reload whole"
    );
    assert!(back.get(&key(MAX_BOOK_ENTRIES)).is_some());
}

// --- sweep idempotence on occurrences ------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sweep_after_live_traffic_does_not_count_rows_twice() {
    // 50 rows of one flaw seen live (one host: one key, 50 occurrences).
    let runner = builtin();
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .expect("store");
    store.set_insert_observer(runner.observer());
    let ex = banner_on("shop.test");
    for i in 0..50 {
        store_ex(&store, &ex.numbered(i + 1), None)
            .await
            .expect("insert");
    }
    runner.drain().await;
    let count = |r: &PassiveRunner| {
        r.issue_book()
            .entries()
            .iter()
            .filter(|e| e.key.check_id == "version-banner")
            .map(|e| e.occurrences)
            .collect::<Vec<_>>()
    };
    assert_eq!(count(&runner), vec![50], "HARNESS ERROR: live dedup");
    // The user edits a check: the sweep re-reads the same 50 rows.
    let r = runner.sweep(&store).await.expect("sweep");
    assert_eq!(r.issues, 0, "dedup: the sweep booked a new issue");
    assert_eq!(
        count(&runner),
        vec![50],
        "dedup: a re-sweep counted rows already booked as new occurrences (×N grows on every sweep)"
    );
    runner.sweep(&store).await.expect("sweep");
    assert_eq!(count(&runner), vec![50], "dedup: a second re-sweep grew ×N");
}

/// QA-2612 re-test (the reload case): a project reopened with a written
/// book, then re-swept (passive off -> on, a check edit), must not count
/// the rows the book already counted. A reloaded entry has to remember
/// every counted row, not only the rows its kept evidence names.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sweep_after_reloading_the_book_does_not_count_rows_twice() {
    let runner = builtin();
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .expect("store");
    store.set_insert_observer(runner.observer());
    let ex = banner_on("shop.test");
    for i in 0..50 {
        store_ex(&store, &ex.numbered(i + 1), None)
            .await
            .expect("insert");
    }
    runner.drain().await;
    let written = runner.issue_book().to_jsonl();
    let (book, bad) = IssueBook::from_jsonl_bytes(written.as_bytes());
    assert_eq!(bad, 0, "HARNESS ERROR: the book does not reload");
    let reopened = builtin().with_book(Arc::new(std::sync::Mutex::new(book)));
    let count = |r: &PassiveRunner| {
        r.issue_book()
            .entries()
            .iter()
            .filter(|e| e.key.check_id == "version-banner")
            .map(|e| e.occurrences)
            .collect::<Vec<_>>()
    };
    assert_eq!(count(&reopened), vec![50], "HARNESS ERROR: reload");
    reopened.sweep(&store).await.expect("sweep");
    assert_eq!(
        count(&reopened),
        vec![50],
        "dedup: after a reload a re-sweep counted already-counted rows again"
    );
}

// --- one hostile row cannot flood the book ----------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_response_with_5000_session_cookies_cannot_flood_the_book() {
    // A misbehaving (or hostile) server minting a fresh session-like name
    // per cookie: one row must not book thousands of keys (the book holds
    // 10,000 and evicts the oldest, so real issues would be pushed out).
    let mut head = hardened();
    head.push(b"Content-Type: text/html".to_vec());
    head.extend(
        (0..5_000).map(|i| {
            format!("Set-Cookie: session_{i}={}; Path=/", fake(i, 32, ALNUM)).into_bytes()
        }),
    );
    let runner = builtin();
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .expect("store");
    store.set_insert_observer(runner.observer());
    store
        .insert(vec![NewEntry::new(
            ToolSource::Proxy,
            shop(Scheme::Https),
            HttpMessage::request(get("/", &[]).into_bytes()),
            Some(HttpMessage::response(raw_response(&head, PAGE.as_bytes()))),
        )])
        .await
        .expect("insert");
    runner.drain().await;
    let n = runner
        .issue_book()
        .entries()
        .iter()
        .filter(|e| e.key.check_id == "cookie-flags")
        .count();
    assert!(
        n <= 64,
        "flood: one response booked {n} cookie-flags issues (no per-row cap)"
    );
}

/// QA-2614 re-test: the per-row cap is per check. One row that trips the
/// cookie cap still books the other checks' keys, and cookie-flags books
/// exactly the cap.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_per_row_key_cap_is_per_check() {
    let mut head = vec![b"Content-Type: text/html".to_vec()];
    head.extend((0..40).map(|i| {
        format!(
            "Set-Cookie: session_{i}={}; Path=/",
            fake(500 + i, 32, ALNUM)
        )
        .into_bytes()
    }));
    let runner = builtin();
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .expect("store");
    store.set_insert_observer(runner.observer());
    store
        .insert(vec![NewEntry::new(
            ToolSource::Proxy,
            shop(Scheme::Https),
            HttpMessage::request(get("/", &[]).into_bytes()),
            Some(HttpMessage::response(raw_response(&head, PAGE.as_bytes()))),
        )])
        .await
        .expect("insert");
    runner.drain().await;
    let book = runner.issue_book();
    let cookies = book
        .entries()
        .iter()
        .filter(|e| e.key.check_id == "cookie-flags")
        .count();
    assert_eq!(
        cookies,
        hexe_core::scanner::passive::MAX_KEYS_PER_ROW,
        "cap: cookie-flags booked {cookies} keys from one row"
    );
    assert!(
        book.entries()
            .iter()
            .any(|e| e.key.check_id == "hsts-missing"),
        "cap: the cookie flood kept another check's issue out of the book"
    );
}

// --- mutation sanity (QA Phase 4) ----------------------------------------------

async fn store_as(runner: &PassiveRunner, rows: Vec<(ToolSource, &str, String)>) -> HistoryStore {
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .expect("store");
    store.set_insert_observer(runner.observer());
    for (source, path, resp) in rows {
        store
            .insert(vec![NewEntry::new(
                source,
                shop(Scheme::Https),
                HttpMessage::request(get(path, &[]).into_bytes()),
                Some(HttpMessage::response(resp.into_bytes())),
            )])
            .await
            .expect("insert");
    }
    runner.drain().await;
    store
}

fn entries_of(runner: &PassiveRunner, check: &str) -> Vec<(String, usize)> {
    runner
        .issue_book()
        .entries()
        .iter()
        .filter(|e| e.key.check_id == check)
        .map(|e| (e.key.path_template.clone(), e.occurrences))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scanner_and_ritual_probe_rows_are_not_judged() {
    // A scan's or Ritual's probe answers are the active checks' business:
    // judging them passively would report the payload echo as findings.
    let page = html(&["Server: Apache/2.4.57 (Unix)"], PAGE);
    for source in [ToolSource::Scanner, ToolSource::Ritual] {
        let runner = builtin();
        let store = store_as(&runner, vec![(source.clone(), "/", page.clone())]).await;
        assert!(
            runner.issue_book().is_empty(),
            "unexpected issue: a {source:?} probe row was judged ({} entries)",
            runner.issue_book().len()
        );
        // The retroactive sweep skips them too.
        runner.sweep(&store).await.expect("sweep");
        assert!(
            runner.issue_book().is_empty(),
            "unexpected issue: the sweep judged a {source:?} probe row"
        );
    }
    // The same row from the proxy is judged (the test can fail).
    let runner = builtin();
    store_as(&runner, vec![(ToolSource::Proxy, "/", page)]).await;
    assert!(!entries_of(&runner, "version-banner").is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn per_host_checks_ignore_the_path_and_per_path_checks_keep_it() {
    let runner = builtin();
    let no_hsts = html(&HARDENED[1..], PAGE);
    let sql = resp_500("<pre>You have an error in your SQL syntax; check the manual</pre>");
    store_as(
        &runner,
        vec![
            (ToolSource::Proxy, "/about", no_hsts.clone()),
            (ToolSource::Proxy, "/contact", no_hsts),
            (ToolSource::Proxy, "/report", sql.clone()),
            (ToolSource::Proxy, "/export", sql),
        ],
    )
    .await;
    let hsts = entries_of(&runner, "hsts-missing");
    assert_eq!(
        hsts.len(),
        1,
        "dedup: hsts-missing is per host, two paths gave {hsts:?}"
    );
    assert_eq!(hsts[0].1, 2, "dedup: the second path is an occurrence");
    let err = entries_of(&runner, "error-text-in-traffic");
    assert_eq!(
        err.len(),
        2,
        "dedup: error-text-in-traffic is per path, two paths gave {err:?}"
    );
}

fn resp_500(body: &str) -> String {
    let mut h = vec!["Content-Type: text/html"];
    h.extend_from_slice(HARDENED);
    crate::passive::resp(500, &h, body)
}
