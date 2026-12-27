//! Store convergence (F5): findings and assets are folded into the one
//! engagement DB (the traffic store). This test crafts genuine *pre-F5*
//! standalone `findings.sqlite` (`"hxfi"`, old `blobs` table) and
//! `assets.sqlite` (`"hxas"`) files, populates them through the real stores,
//! then proves:
//!
//! - opening the three stores on one shared file works (one engagement DB);
//! - a pre-F5 file is absorbed once, losslessly (every finding/host/service/job
//!   row preserved, evidence and job-output bytes byte-exact, relationships and
//!   ids intact), and re-absorbing is a no-op;
//! - the Findings/Target consumers read the migrated rows through their public
//!   APIs, FTS5 search still works, and the history blob dedupe + refcount GC
//!   still hold on the unified file;
//! - the M9 pivot indexes exist;
//! - archiving = copying the single file reopens with all three subsystems.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use hexe_core::assets::{AssetOptions, AssetStore};
use hexe_core::findings::{
    Asset, FindingDraft, FindingsQuery, FindingsStore, Highlight, Side, StoreOptions,
};
use hexe_core::history::{HistoryStore, NewEntry, StoreOptions as HistoryOptions, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use rusqlite::Connection;
use std::path::Path;

const LEGACY_REQUEST: &[u8] =
    b"POST /login HTTP/1.1\r\nHost: login.example\r\nContent-Length: 13\r\n\r\nuser=a' OR 1=1";
const JOB_OUTPUT: &[u8] = b"Nmap scan report for 192.0.2.7\n22/tcp open ssh\x00\xff";

/// Builds a genuine pre-F5 standalone `findings.sqlite`: a real finding with a
/// host, a tag and pinned evidence (so a deduped blob exists), then the schema
/// is rewound to the pre-F5 shape (`findings_blobs` → `blobs`, no `findings_host`
/// index, `user_version = 2`). Returns the finding's evidence request bytes.
async fn build_legacy_findings(dir: &Path) -> Vec<u8> {
    let findings_path = dir.join("findings.sqlite");
    let src_history = dir.join("src-history.sqlite");

    let history = HistoryStore::open(&src_history, HistoryOptions::default())
        .await
        .unwrap();
    let row = history
        .insert(vec![NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, "login.example", 443),
            HttpMessage::request(LEGACY_REQUEST.to_vec()),
            Some(HttpMessage::response(
                b"HTTP/1.1 500 Error\r\n\r\n".to_vec(),
            )),
        )])
        .await
        .unwrap()[0]
        .id;

    let findings = FindingsStore::open(&findings_path, StoreOptions::default())
        .await
        .unwrap();
    let mut draft = FindingDraft::titled("SQL Injection on login");
    draft.assets = vec![Asset::host("login.example")];
    draft.tags.insert("sqli".to_owned());
    let f = findings.create(draft, vec![]).await.unwrap();
    findings
        .add_evidence_from_history(
            f.id,
            &history,
            row,
            vec![Highlight::new(Side::Request, 0..4)],
            Some("injection point".into()),
        )
        .await
        .unwrap();
    drop(findings);
    drop(history);

    // Rewind to the genuine pre-F5 schema (the only table-name change F5 made
    // was `blobs` → `findings_blobs`; drop the F5 index; reset the cursor).
    let c = Connection::open(&findings_path).unwrap();
    c.execute_batch(
        "ALTER TABLE findings_blobs RENAME TO blobs;
         DROP TABLE findings_note_fts;
         ALTER TABLE findings DROP COLUMN note;
         DROP INDEX IF EXISTS findings_host;
         PRAGMA user_version = 2;",
    )
    .unwrap();
    drop(c);

    LEGACY_REQUEST.to_vec()
}

/// Builds a genuine pre-F5 standalone `assets.sqlite` with one import, host
/// (address + name), service, observation and a finished job carrying a raw
/// output blob, then rewinds the schema to v8 (no `services_port` index).
async fn build_legacy_assets(dir: &Path) {
    let assets_path = dir.join("assets.sqlite");
    drop(
        AssetStore::open(&assets_path, AssetOptions::default())
            .await
            .unwrap(),
    );
    let c = Connection::open(&assets_path).unwrap();
    c.execute_batch(
        "INSERT INTO imports (id, file_name, sha256, format, imported_us)
             VALUES (1, 'scan.xml', X'01', 'nmap-xml', 1000);
         INSERT INTO hosts (id, key, state, first_seen_us, last_seen_us, last_import)
             VALUES (1, '192.0.2.7', 'up', 1000, 1000, 1);
         INSERT INTO host_addresses (host, addr) VALUES (1, '192.0.2.7');
         INSERT INTO host_names (host, name, source, validated)
             VALUES (1, 'target.example', 'user', 1);
         INSERT INTO services (id, host, proto, port, state, name,
                 first_seen_us, last_seen_us, last_import)
             VALUES (1, 1, 'tcp', 22, 'open', 'ssh', 1000, 1000, 1);
         INSERT INTO observations (id, import, service, state, name)
             VALUES (1, 1, 1, 'open', 'ssh');",
    )
    .unwrap();
    c.execute(
        "INSERT INTO jobs (id, action_id, action_version, argv_redacted,
             display_command, started_us, scope_decision, output, output_len)
         VALUES (1, 'nmap', 1, '[\"nmap\"]', 'nmap 192.0.2.7', 1000, 'allowed', ?, ?)",
        rusqlite::params![JOB_OUTPUT, JOB_OUTPUT.len() as i64],
    )
    .unwrap();
    c.execute_batch("DROP INDEX IF EXISTS services_port; PRAGMA user_version = 8;")
        .unwrap();
    drop(c);
}

fn has_object(c: &Connection, kind: &str, name: &str) -> bool {
    c.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE type = ? AND name = ?",
        rusqlite::params![kind, name],
        |r| r.get::<_, i64>(0),
    )
    .unwrap()
        > 0
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn findings_and_assets_converge_into_one_engagement_db() {
    let dir = tempfile::tempdir().unwrap();
    let evidence_bytes = build_legacy_findings(dir.path()).await;
    build_legacy_assets(dir.path()).await;

    let engagement = dir.path().join("engagement.sqlite");
    let legacy_findings = dir.path().join("findings.sqlite");
    let legacy_assets = dir.path().join("assets.sqlite");

    // History opens the engagement DB first and stamps it `"hxhi"`. Two
    // entries share request bytes (blob dedupe), with distinct responses.
    let history = HistoryStore::open(&engagement, HistoryOptions::default())
        .await
        .unwrap();
    let ids = history
        .insert(vec![
            NewEntry::new(
                ToolSource::Proxy,
                Target::new(Scheme::Http, "a.example", 80),
                HttpMessage::request(b"GET /dup HTTP/1.1\r\nHost: a.example\r\n\r\n".to_vec()),
                Some(HttpMessage::response(
                    b"HTTP/1.1 200 OK\r\n\r\none".to_vec(),
                )),
            ),
            NewEntry::new(
                ToolSource::Proxy,
                Target::new(Scheme::Http, "a.example", 80),
                HttpMessage::request(b"GET /dup HTTP/1.1\r\nHost: a.example\r\n\r\n".to_vec()),
                Some(HttpMessage::response(
                    b"HTTP/1.1 200 OK\r\n\r\ntwo".to_vec(),
                )),
            ),
        ])
        .await
        .unwrap();
    assert_eq!(ids.len(), 2);

    // Findings open the same file (unified mode) and absorb the pre-F5 file.
    let findings = FindingsStore::open(&engagement, StoreOptions::default())
        .await
        .unwrap();
    assert_eq!(findings.path().unwrap(), engagement);
    let a = findings.absorb_legacy(&legacy_findings).await.unwrap();
    assert!(a.absorbed, "legacy findings absorbed");
    assert_eq!((a.findings, a.evidence), (1, 1));
    // Re-absorbing is a no-op (store already populated).
    assert!(
        !findings
            .absorb_legacy(&legacy_findings)
            .await
            .unwrap()
            .absorbed
    );

    // The Findings consumer reads the migrated finding; FTS5 search still works.
    assert_eq!(findings.count(FindingsQuery::default()).await.unwrap(), 1);
    let hits = findings
        .list(FindingsQuery {
            text: Some("Injection".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(hits.len(), 1, "FTS finds the migrated finding by title");
    assert_eq!(hits[0].title, "SQL Injection on login");
    let f = findings.get_by_seq(hits[0].seq).await.unwrap().unwrap();
    let items = findings.evidence(f.id).await.unwrap();
    assert_eq!(items.len(), 1, "evidence relationship intact");

    // Assets open the same file and absorb the pre-F5 assets file.
    let assets = AssetStore::open(&engagement, AssetOptions::default())
        .await
        .unwrap();
    assert_eq!(assets.path().unwrap(), engagement);
    let b = assets.absorb_legacy(&legacy_assets).await.unwrap();
    assert!(b.absorbed, "legacy assets absorbed");
    assert_eq!((b.hosts, b.services, b.jobs), (1, 1, 1));
    assert!(!assets.absorb_legacy(&legacy_assets).await.unwrap().absorbed);

    // The Target/Services consumer reads the migrated host and its service.
    let hosts = assets.hosts().await.unwrap();
    assert_eq!(hosts.len(), 1);
    assert!(hosts[0]
        .hostnames
        .iter()
        .any(|n| n.name == "target.example"));
    let svcs = assets.services(Some(hosts[0].id)).await.unwrap();
    assert_eq!(svcs.len(), 1);
    assert_eq!(svcs[0].port, 22);

    drop(history);
    drop(findings);
    drop(assets);

    // One file holds all three subsystems; byte-exact evidence + job output;
    // the M9 pivot indexes exist; history blob dedupe + refcount GC hold.
    let c = Connection::open(&engagement).unwrap();
    for t in [
        "entries",
        "messages",
        "pieces",
        "head_pieces",
        "findings",
        "findings_blobs",
        "hosts",
        "jobs",
    ] {
        assert!(has_object(&c, "table", t), "table {t} in the one file");
    }
    for idx in [
        "entries_host_port",
        "entries_host_method",
        "findings_host",
        "services_port",
    ] {
        assert!(has_object(&c, "index", idx), "M9 index {idx} exists");
    }

    // Evidence request bytes are byte-exact in the renamed blob table.
    let blob: Vec<u8> = c
        .query_row(
            "SELECT b.bytes FROM findings_blobs b
             WHERE b.hash = (SELECT hash FROM evidence_blobs LIMIT 1)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(blob, evidence_bytes, "evidence blob byte-exact");

    // Job output bytes are byte-exact.
    let out: Vec<u8> = c
        .query_row("SELECT output FROM jobs WHERE id = 1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(out, JOB_OUTPUT, "job output byte-exact");

    // The two identical requests share their history pieces (the request
    // line: one row, refcount 2) and have equal recipes.
    let (reqs, refc): (i64, i64) = c
        .query_row(
            "SELECT count(*), refcount FROM head_pieces WHERE bytes = ?",
            [&b"GET /dup HTTP/1.1\r\n"[..]],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((reqs, refc), (1, 2), "shared request deduped, refcount 2");
    let same: bool = c
        .query_row(
            "SELECT (SELECT req_recipe FROM messages WHERE id = ?1)
                  = (SELECT req_recipe FROM messages WHERE id = ?2)",
            [ids[0].id.0, ids[1].id.0],
            |r| r.get(0),
        )
        .unwrap();
    assert!(same, "identical requests are the same recipe");
    drop(c);

    // Refcount GC: deleting one of the pair drops the refcount; deleting both
    // removes the blob entirely.
    let history = HistoryStore::open(&engagement, HistoryOptions::default())
        .await
        .unwrap();
    history.delete(vec![ids[0].id]).await.unwrap();
    history.delete(vec![ids[1].id]).await.unwrap();
    drop(history);
    let c = Connection::open(&engagement).unwrap();
    let left: i64 = c
        .query_row(
            "SELECT count(*) FROM head_pieces WHERE bytes = ?",
            [&b"GET /dup HTTP/1.1\r\n"[..]],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0, "orphan request piece GC'd after both rows deleted");
    drop(c);

    // Archive = copy the single file (with its WAL sidecars) and reopen.
    let archive = dir.path().join("archive.sqlite");
    for suffix in ["", "-wal", "-shm"] {
        let from = {
            let mut s = engagement.clone().into_os_string();
            s.push(suffix);
            std::path::PathBuf::from(s)
        };
        if from.is_file() {
            let mut to = archive.clone().into_os_string();
            to.push(suffix);
            std::fs::copy(&from, std::path::PathBuf::from(to)).unwrap();
        }
    }
    let findings = FindingsStore::open(&archive, StoreOptions::default())
        .await
        .unwrap();
    assert_eq!(findings.count(FindingsQuery::default()).await.unwrap(), 1);
    let assets = AssetStore::open(&archive, AssetOptions::default())
        .await
        .unwrap();
    assert_eq!(assets.hosts().await.unwrap().len(), 1);
}
