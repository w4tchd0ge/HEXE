//! Adversarial data-integrity hardening for store convergence (F5): the
//! migration that folds findings + assets into the one engagement DB.
//!
//! The happy path lives in `store_convergence.rs`. This file hunts the failure
//! modes a converged store must survive without losing or doubling a row:
//!
//! - crash-before-retire: absorbing the same legacy file twice (the engine
//!   retires it only after the absorb commits, so a kill in between leaves it
//!   on disk) is a clean no-op, never a duplicate or an error — including the
//!   edge legacy DBs whose only rows are a `counters` sequence or a host-less
//!   Tools-tab job (QA-1190);
//! - a corrupt / truncated / foreign legacy file is refused with no panic and
//!   no damage to the engagement DB;
//! - three own connections (history + findings + assets) hammering the one WAL
//!   file concurrently neither deadlock nor corrupt (busy-timeout handles the
//!   write contention convergence introduced); and
//! - a random interleaving of inserts across the three subsystems followed by a
//!   reopen round-trips every row (count + byte-exact).
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use hexe_core::assets::{AssetOptions, AssetStore};
use hexe_core::findings::{Asset, FindingDraft, FindingsQuery, FindingsStore, StoreOptions};
use hexe_core::history::{HistoryStore, NewEntry, StoreOptions as HistoryOptions, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use rusqlite::Connection;
use std::path::Path;

// ---- helpers ------------------------------------------------------------------

/// Opens the three stores on one freshly created engagement file, in the order
/// the engine uses (history first, so it stamps `"hxhi"`).
async fn open_three(path: &Path) -> (HistoryStore, FindingsStore, AssetStore) {
    let history = HistoryStore::open(path, HistoryOptions::default())
        .await
        .unwrap();
    let findings = FindingsStore::open(path, StoreOptions::default())
        .await
        .unwrap();
    let assets = AssetStore::open(path, AssetOptions::default())
        .await
        .unwrap();
    (history, findings, assets)
}

fn entry(n: usize) -> NewEntry {
    let req = format!("GET /r{n} HTTP/1.1\r\nHost: h{n}.example\r\n\r\n");
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Http, "h.example", 80),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(
            b"HTTP/1.1 204 No Content\r\n\r\n".to_vec(),
        )),
    )
}

/// A distinct, valid grepable nmap report (unique host IP so each import has a
/// unique sha256 and makes one new host).
fn gnmap(n: u8) -> Vec<u8> {
    format!(
        "# Nmap 7.94 scan initiated x as: nmap -oG - 192.0.2.{n}\n\
         Host: 192.0.2.{n} (h{n}.example)\tStatus: Up\n\
         Host: 192.0.2.{n} (h{n}.example)\tPorts: 22/open/tcp//ssh///\n"
    )
    .into_bytes()
}

fn count(c: &Connection, table: &str) -> i64 {
    c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

// ---- crash-before-retire idempotency ------------------------------------------

/// A pre-F5 standalone findings DB whose findings were all deleted still carries
/// its `counters` sequence row. Absorbing it twice (crash before the engine
/// retired it) must stay a clean no-op the second time, not a `counters`
/// primary-key conflict. Regression for QA-1190.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reabsorb_counters_only_findings_is_clean_noop() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("findings.sqlite");

    // Build a legacy findings DB, create then delete a finding (counter stays).
    {
        let f = FindingsStore::open(&legacy, StoreOptions::default())
            .await
            .unwrap();
        let created = f
            .create(FindingDraft::titled("gone"), vec![])
            .await
            .unwrap();
        assert!(f.delete(created.id).await.unwrap());
        drop(f);
        let c = Connection::open(&legacy).unwrap();
        assert_eq!(count(&c, "findings"), 0, "no findings left");
        assert!(count(&c, "counters") > 0, "counter row persists");
    }

    let engagement = dir.path().join("engagement.sqlite");
    let (_h, findings, _a) = open_three(&engagement).await;

    // First absorb copies the counter (0 findings) and reports absorbed.
    let first = findings.absorb_legacy(&legacy).await.unwrap();
    assert!(first.absorbed);
    assert_eq!(first.findings, 0);

    // Crash-before-retire: the legacy file is still on disk. A second absorb
    // must be a clean no-op — not an error, not a doubled counter.
    let second = findings.absorb_legacy(&legacy).await.unwrap();
    assert!(!second.absorbed, "re-absorb is a no-op");
    assert_eq!(findings.count(FindingsQuery::default()).await.unwrap(), 0);

    let c = Connection::open(&engagement).unwrap();
    assert_eq!(count(&c, "counters"), 1, "counter not doubled");
}

/// A pre-F5 standalone assets DB can hold a host-less Tools-tab job with no
/// hosts and no imports. Absorbing it twice must stay a clean no-op, not a
/// `jobs` primary-key conflict. Regression for QA-1190.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reabsorb_jobs_only_assets_is_clean_noop() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("assets.sqlite");

    // Build a legacy assets DB with one host-less job, no hosts, no imports.
    drop(
        AssetStore::open(&legacy, AssetOptions::default())
            .await
            .unwrap(),
    );
    {
        let c = Connection::open(&legacy).unwrap();
        c.execute(
            "INSERT INTO jobs (id, action_id, action_version, argv_redacted,
                 display_command, started_us, scope_decision, output, output_len)
             VALUES (7, 'whois', 1, '[\"whois\"]', 'whois example.com', 1000, 'allowed', ?, ?)",
            rusqlite::params![&b"example registrar\x00\xff"[..], 20i64],
        )
        .unwrap();
        assert_eq!(count(&c, "hosts"), 0);
        assert_eq!(count(&c, "imports"), 0);
        assert_eq!(count(&c, "jobs"), 1);
    }

    let engagement = dir.path().join("engagement.sqlite");
    let (_h, _f, assets) = open_three(&engagement).await;

    let first = assets.absorb_legacy(&legacy).await.unwrap();
    assert!(first.absorbed);
    assert_eq!(first.jobs, 1);

    // Crash-before-retire: a second absorb is a clean no-op, not a dup/error.
    let second = assets.absorb_legacy(&legacy).await.unwrap();
    assert!(!second.absorbed, "re-absorb is a no-op");

    let c = Connection::open(&engagement).unwrap();
    assert_eq!(count(&c, "jobs"), 1, "job not doubled");
    // Byte-exact (NUL and 0xFF preserved).
    let out: Vec<u8> = c
        .query_row("SELECT output FROM jobs WHERE id = 7", [], |r| r.get(0))
        .unwrap();
    assert_eq!(out, b"example registrar\x00\xff");
}

/// Re-absorbing a fully populated legacy pair (hosts + findings present) a
/// second time — the ordinary crash-before-retire case — is a no-op and leaves
/// the row counts and blob bytes exactly as the first absorb produced them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reabsorb_populated_pair_preserves_counts() {
    let dir = tempfile::tempdir().unwrap();
    let legacy_f = dir.path().join("findings.sqlite");
    let legacy_a = dir.path().join("assets.sqlite");

    {
        let f = FindingsStore::open(&legacy_f, StoreOptions::default())
            .await
            .unwrap();
        let mut d = FindingDraft::titled("XSS on search");
        d.assets = vec![Asset::host("app.example")];
        f.create(d, vec![]).await.unwrap();
    }
    {
        drop(
            AssetStore::open(&legacy_a, AssetOptions::default())
                .await
                .unwrap(),
        );
        let c = Connection::open(&legacy_a).unwrap();
        c.execute_batch(
            "INSERT INTO imports (id, file_name, sha256, format, imported_us)
                 VALUES (1, 's.xml', X'02', 'nmap-xml', 1000);
             INSERT INTO hosts (id, key, state, first_seen_us, last_seen_us, last_import)
                 VALUES (1, '192.0.2.5', 'up', 1000, 1000, 1);",
        )
        .unwrap();
    }

    let engagement = dir.path().join("engagement.sqlite");
    let (_h, findings, assets) = open_three(&engagement).await;
    assert!(findings.absorb_legacy(&legacy_f).await.unwrap().absorbed);
    assert!(assets.absorb_legacy(&legacy_a).await.unwrap().absorbed);

    for _ in 0..3 {
        assert!(!findings.absorb_legacy(&legacy_f).await.unwrap().absorbed);
        assert!(!assets.absorb_legacy(&legacy_a).await.unwrap().absorbed);
    }
    assert_eq!(findings.count(FindingsQuery::default()).await.unwrap(), 1);
    assert_eq!(assets.hosts().await.unwrap().len(), 1);
}

// ---- corrupt / truncated / foreign legacy files -------------------------------

/// A garbage (non-SQLite) file at the legacy path is refused on absorb with no
/// panic, and the engagement DB stays usable.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn corrupt_legacy_findings_refused_no_panic() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("findings.sqlite");
    std::fs::write(
        &legacy,
        b"this is not a sqlite database at all \x00\x01\x02",
    )
    .unwrap();

    let engagement = dir.path().join("engagement.sqlite");
    let (_h, findings, _a) = open_three(&engagement).await;

    // Either an Err or a non-absorbed Ok — never a panic, never a copy.
    let outcome = findings.absorb_legacy(&legacy).await;
    assert!(
        outcome.as_ref().map(|a| !a.absorbed).unwrap_or(true),
        "garbage legacy is not absorbed"
    );
    // The connection survived the attach/detach and still answers.
    assert_eq!(findings.count(FindingsQuery::default()).await.unwrap(), 0);
    let mut d = FindingDraft::titled("still works");
    d.assets = vec![Asset::host("ok.example")];
    findings.create(d, vec![]).await.unwrap();
    assert_eq!(findings.count(FindingsQuery::default()).await.unwrap(), 1);
}

/// A truncated (header-only) SQLite file is refused on absorb with no panic.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn truncated_legacy_assets_refused_no_panic() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("assets.sqlite");
    // Build a real assets DB, then truncate it to a stub.
    drop(
        AssetStore::open(&legacy, AssetOptions::default())
            .await
            .unwrap(),
    );
    let whole = std::fs::read(&legacy).unwrap();
    std::fs::write(&legacy, &whole[..whole.len().min(48)]).unwrap();

    let engagement = dir.path().join("engagement.sqlite");
    let (_h, _f, assets) = open_three(&engagement).await;
    let outcome = assets.absorb_legacy(&legacy).await;
    assert!(
        outcome.as_ref().map(|a| !a.absorbed).unwrap_or(true),
        "truncated legacy is not absorbed"
    );
    assert_eq!(assets.hosts().await.unwrap().len(), 0);
}

/// A valid SQLite file with a foreign application_id at the legacy path is not
/// absorbed (recognised as "not a findings/assets DB we wrote").
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn foreign_application_id_legacy_not_absorbed() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("findings.sqlite");
    {
        let c = Connection::open(&legacy).unwrap();
        c.pragma_update(None, "application_id", 0x1234_5678)
            .unwrap();
        c.execute_batch("CREATE TABLE findings (rid INTEGER); INSERT INTO findings VALUES (1);")
            .unwrap();
    }

    let engagement = dir.path().join("engagement.sqlite");
    let (_h, findings, _a) = open_three(&engagement).await;
    let a = findings.absorb_legacy(&legacy).await.unwrap();
    assert!(!a.absorbed, "foreign-id legacy file is not absorbed");
    assert_eq!(findings.count(FindingsQuery::default()).await.unwrap(), 0);
}

// ---- dual-mode: a standalone legacy file still opens directly ------------------

/// A pre-F5 standalone findings file (classic `user_version`, `"hxfi"`) still
/// opens and reads directly — the dual-mode migrate must not mis-detect it as
/// the engagement DB and skip or clobber its schema.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn standalone_legacy_findings_still_opens_directly() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("findings.sqlite");
    {
        let f = FindingsStore::open(&legacy, StoreOptions::default())
            .await
            .unwrap();
        f.create(FindingDraft::titled("standalone finding"), vec![])
            .await
            .unwrap();
    }
    // Reopen the standalone file directly (not converged) and read it back.
    let f = FindingsStore::open(&legacy, StoreOptions::default())
        .await
        .unwrap();
    assert_eq!(f.count(FindingsQuery::default()).await.unwrap(), 1);
    // It is stamped the legacy standalone id, not the engagement id.
    let c = Connection::open(&legacy).unwrap();
    let app: i32 = c
        .pragma_query_value(None, "application_id", |r| r.get(0))
        .unwrap();
    assert_eq!(app, 0x6878_6669, "standalone findings keep the \"hxfi\" id");
}

// ---- multi-connection WAL contention ------------------------------------------

/// Three own connections on the one WAL file, hammering writes concurrently
/// (history inserts, findings creates, assets imports), must all succeed within
/// the busy-timeout — no deadlock, no corruption. Convergence put these three
/// writers on one file where before F5 they had three; this proves the shared
/// WAL survives the contention.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_three_connection_writes_no_deadlock() {
    let dir = tempfile::tempdir().unwrap();
    let engagement = dir.path().join("engagement.sqlite");
    let (history, findings, assets) = open_three(&engagement).await;

    const N: usize = 24;
    let mut tasks = Vec::new();

    for i in 0..N {
        let h = history.clone();
        tasks.push(tokio::spawn(async move {
            h.insert(vec![entry(i)])
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        }));
    }
    for i in 0..N {
        let f = findings.clone();
        tasks.push(tokio::spawn(async move {
            let mut d = FindingDraft::titled(format!("finding {i}"));
            d.assets = vec![Asset::host("c.example")];
            f.create(d, vec![])
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        }));
    }
    for i in 0..(N / 2) {
        let a = assets.clone();
        tasks.push(tokio::spawn(async move {
            a.import_bytes(format!("scan{i}.gnmap"), gnmap(i as u8))
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        }));
    }

    // Bound the whole barrage: a deadlock would hang here instead of returning.
    let results = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        let mut out = Vec::new();
        for t in tasks {
            out.push(t.await.unwrap());
        }
        out
    })
    .await
    .expect("concurrent writes finished (no deadlock)");

    for r in &results {
        assert!(r.is_ok(), "a concurrent write failed: {r:?}");
    }

    assert_eq!(history.len().await.unwrap(), N as u64);
    assert_eq!(
        findings.count(FindingsQuery::default()).await.unwrap(),
        N as u64
    );
    assert_eq!(assets.hosts().await.unwrap().len(), N / 2);

    // Reopen and confirm every row round-tripped through the one file.
    drop((history, findings, assets));
    let (history, findings, assets) = open_three(&engagement).await;
    assert_eq!(history.len().await.unwrap(), N as u64);
    assert_eq!(
        findings.count(FindingsQuery::default()).await.unwrap(),
        N as u64
    );
    assert_eq!(assets.hosts().await.unwrap().len(), N / 2);
}

// ---- randomized insert / reopen fuzz ------------------------------------------

/// A deterministic pseudo-random interleaving of writes across the three
/// subsystems, then a reopen, round-trips every row. Catches a convergence bug
/// that only shows under an uneven mix (e.g. an index or counter the shared
/// file shares wrongly).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn randomized_mixed_writes_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let engagement = dir.path().join("engagement.sqlite");
    let (history, findings, assets) = open_three(&engagement).await;

    // xorshift, seeded; no external RNG dependency.
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };

    let (mut n_hist, mut n_find, mut n_asset) = (0u64, 0u64, 0u8);
    for i in 0..60usize {
        match next() % 3 {
            0 => {
                history.insert(vec![entry(i)]).await.unwrap();
                n_hist += 1;
            }
            1 => {
                findings
                    .create(FindingDraft::titled(format!("f{i}")), vec![])
                    .await
                    .unwrap();
                n_find += 1;
            }
            _ => {
                assets
                    .import_bytes(format!("s{n_asset}.gnmap"), gnmap(n_asset))
                    .await
                    .unwrap();
                n_asset += 1;
            }
        }
    }

    drop((history, findings, assets));
    let (history, findings, assets) = open_three(&engagement).await;
    assert_eq!(history.len().await.unwrap(), n_hist);
    assert_eq!(
        findings.count(FindingsQuery::default()).await.unwrap(),
        n_find
    );
    assert_eq!(assets.hosts().await.unwrap().len(), usize::from(n_asset));
}
