//! Store tests: CRUD, versions, evidence and blobs, queries, duplicates,
//! file handling.

use std::time::SystemTime;

use bytes::Bytes;
use tokio::sync::broadcast::error::TryRecvError;

use super::*;
use crate::history::HistoryId;
use crate::net::{Scheme, Target};

async fn mem() -> FindingsStore {
    FindingsStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap()
}

fn draft(title: &str, host: &str) -> FindingDraft {
    let mut d = FindingDraft::titled(title);
    d.assets.push(Asset::host(host));
    d
}

fn exchange(req: &'static [u8], resp: Option<&'static [u8]>) -> NewEvidence {
    NewEvidence {
        kind: NewEvidenceKind::Exchange {
            request: Bytes::from_static(req),
            response: resp.map(Bytes::from_static),
            target: Target::new(Scheme::Http, "a.example", 80),
            source_history: Some(HistoryId(1)),
            request_truncated: false,
            response_truncated: false,
            highlights: vec![Highlight::new(Side::Request, 0..3)],
        },
        caption: None,
    }
}

async fn blob_count(store: &FindingsStore) -> (i64, i64) {
    store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT count(*), coalesce(sum(refcount), 0) FROM findings_blobs",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
        })
        .await
}

#[tokio::test]
async fn create_get_update_delete() {
    let store = mem().await;
    let mut events = store.subscribe();
    let mut d = draft("SQL injection in login", "Login.Example");
    d.cvss = Some(
        Cvss4::parse("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N").unwrap(),
    );
    d.severity = Severity::Low;
    let f = store.create(d, vec![]).await.unwrap();
    assert_eq!((f.seq, f.version, f.label()), (1, 1, "F-1".to_owned()));
    assert_eq!(f.draft.severity, Severity::Critical, "derived from CVSS");
    assert_eq!(f.draft.assets[0].host, "login.example");
    assert_eq!(
        events.try_recv().unwrap(),
        FindingsEvent::Created { id: f.id, seq: 1 }
    );
    assert_eq!(store.get(f.id).await.unwrap(), Some(f.clone()));
    assert_eq!(store.get_by_seq(1).await.unwrap(), Some(f.clone()));

    let mut edit = f.draft.clone();
    edit.title = "SQLi in /login".into();
    edit.cvss = None;
    edit.severity = Severity::Medium;
    let g = store.update(f.id, 1, edit.clone()).await.unwrap();
    assert_eq!((g.version, g.draft.severity), (2, Severity::Medium));
    assert!(g.updated_at >= f.updated_at);
    assert_eq!(g.created_at, f.created_at);
    assert_eq!(
        events.try_recv().unwrap(),
        FindingsEvent::Updated {
            id: f.id,
            version: 2
        }
    );
    // A stale edit is refused.
    assert!(matches!(
        store.update(f.id, 1, edit).await,
        Err(FindingsError::Conflict {
            expected: 1,
            found: 2
        })
    ));

    let second = store
        .create(draft("Other", "b.example"), vec![])
        .await
        .unwrap();
    assert_eq!(second.seq, 2);
    assert!(store.delete(f.id).await.unwrap());
    assert!(!store.delete(f.id).await.unwrap());
    assert_eq!(store.get(f.id).await.unwrap(), None);
    // Numbers are never reused.
    let third = store
        .create(draft("Third", "c.example"), vec![])
        .await
        .unwrap();
    assert_eq!(third.seq, 3);
    assert!(matches!(
        store.update(f.id, 2, f.draft.clone()).await,
        Err(FindingsError::NotFound(_))
    ));
}

#[tokio::test]
async fn invalid_input_writes_nothing() {
    let store = mem().await;
    assert!(matches!(
        store.create(FindingDraft::titled("  "), vec![]).await,
        Err(FindingsError::Invalid(ValidationError::Empty("title")))
    ));
    let big = vec![0u8; MAX_ATTACHMENT_BYTES + 1];
    let err = store
        .create(
            FindingDraft::titled("t"),
            vec![NewEvidence::attachment("big.bin", big)],
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        FindingsError::Invalid(ValidationError::TooLarge {
            what: "attachment",
            ..
        })
    ));
    let too_many = (0..=MAX_EVIDENCE_PER_FINDING)
        .map(|i| NewEvidence::note(i.to_string()))
        .collect();
    assert!(matches!(
        store.create(FindingDraft::titled("t"), too_many).await,
        Err(FindingsError::TooMuchEvidence)
    ));
    assert_eq!(store.count(FindingsQuery::default()).await.unwrap(), 0);
}

#[tokio::test]
async fn evidence_blobs_are_deduplicated_and_ref_counted() {
    let store = mem().await;
    let f = store
        .create(
            draft("XSS", "a.example"),
            vec![exchange(
                b"GET /a HTTP/1.1\r\n\r\n",
                Some(b"HTTP/1.1 200 OK\r\n\r\n"),
            )],
        )
        .await
        .unwrap();
    assert_eq!(blob_count(&store).await, (2, 2));
    let g = store
        .create(draft("XSS 2", "a.example"), vec![])
        .await
        .unwrap();
    // Same request again (another finding): one more reference, no copy.
    let e2 = store
        .add_evidence(g.id, exchange(b"GET /a HTTP/1.1\r\n\r\n", None))
        .await
        .unwrap();
    assert_eq!(blob_count(&store).await, (2, 3));
    let reloaded = store.get(g.id).await.unwrap().unwrap();
    assert_eq!(
        (reloaded.version, reloaded.evidence.clone()),
        (2, vec![e2.id])
    );

    let EvidenceKind::Exchange(x) = &e2.kind else {
        panic!("{e2:?}")
    };
    assert_eq!(
        store.blob(x.request).await.unwrap().as_deref(),
        Some(&b"GET /a HTTP/1.1\r\n\r\n"[..])
    );
    assert!(store.delete(f.id).await.unwrap());
    assert_eq!(
        blob_count(&store).await,
        (1, 1),
        "the response went, the request stays"
    );
    assert!(store.remove_evidence(e2.id).await.unwrap());
    assert!(!store.remove_evidence(e2.id).await.unwrap());
    assert_eq!(blob_count(&store).await, (0, 0));
    assert_eq!(store.blob(x.request).await.unwrap(), None);
    assert_eq!(store.get(g.id).await.unwrap().unwrap().version, 3);
}

#[tokio::test]
async fn evidence_edit_order_and_caps() {
    let store = mem().await;
    let f = store.create(draft("t", "a.example"), vec![]).await.unwrap();
    let a = store
        .add_evidence(f.id, exchange(b"GET / HTTP/1.1\r\n\r\n", None))
        .await
        .unwrap();
    let b = store
        .add_evidence(f.id, NewEvidence::note("n"))
        .await
        .unwrap();
    let c = store
        .add_evidence(f.id, NewEvidence::attachment("x.pdf", &b"%PDF-1.4"[..]))
        .await
        .unwrap();
    match &c.kind {
        EvidenceKind::Attachment { media_type, .. } => assert_eq!(media_type, "application/pdf"),
        other => panic!("{other:?}"),
    }
    let ids = |v: &[Evidence]| v.iter().map(|e| e.id).collect::<Vec<_>>();
    assert_eq!(
        ids(&store.evidence(f.id).await.unwrap()),
        vec![a.id, b.id, c.id]
    );
    store
        .reorder_evidence(f.id, vec![c.id, a.id, b.id])
        .await
        .unwrap();
    assert_eq!(
        ids(&store.evidence(f.id).await.unwrap()),
        vec![c.id, a.id, b.id]
    );
    assert_eq!(
        store.get(f.id).await.unwrap().unwrap().evidence,
        vec![c.id, a.id, b.id]
    );
    assert!(matches!(
        store.reorder_evidence(f.id, vec![c.id, a.id]).await,
        Err(FindingsError::BadOrder)
    ));
    assert!(matches!(
        store.reorder_evidence(f.id, vec![c.id, a.id, a.id]).await,
        Err(FindingsError::BadOrder)
    ));

    // Highlights: validated against the pinned bytes.
    let edited = store
        .set_highlights(a.id, vec![Highlight::new(Side::Request, 4..5)])
        .await
        .unwrap();
    assert_eq!(store.get_evidence(a.id).await.unwrap(), Some(edited));
    assert!(matches!(
        store
            .set_highlights(a.id, vec![Highlight::new(Side::Request, 0..999)])
            .await,
        Err(FindingsError::Invalid(ValidationError::Highlight { .. }))
    ));
    assert!(matches!(
        store
            .set_highlights(a.id, vec![Highlight::new(Side::Response, 0..1)])
            .await,
        Err(FindingsError::Invalid(ValidationError::Highlight { .. }))
    ));
    assert!(store.set_highlights(b.id, vec![]).await.is_err());
    let captioned = store
        .set_evidence_caption(b.id, Some("why".into()))
        .await
        .unwrap();
    assert_eq!(captioned.caption.as_deref(), Some("why"));

    // Cap: 200 items.
    for i in 3..MAX_EVIDENCE_PER_FINDING {
        store
            .add_evidence(f.id, NewEvidence::note(i.to_string()))
            .await
            .unwrap();
    }
    assert!(matches!(
        store
            .add_evidence(f.id, NewEvidence::note("one too many"))
            .await,
        Err(FindingsError::TooMuchEvidence)
    ));
}

#[tokio::test]
async fn list_filters_and_sorts() {
    let store = mem().await;
    let mut ids = Vec::new();
    for (title, host, sev, status, tag) in [
        (
            "Stored XSS in profile",
            "app.example",
            Severity::High,
            Status::Confirmed,
            "xss",
        ),
        (
            "SQL injection",
            "db.example",
            Severity::Critical,
            Status::Draft,
            "sqli",
        ),
        (
            "Missing header",
            "app.example",
            Severity::Low,
            Status::FalsePositive,
            "headers",
        ),
        (
            "Open redirect",
            "www.other",
            Severity::Medium,
            Status::Fixed,
            "redirect",
        ),
    ] {
        let mut d = draft(title, host);
        d.severity = sev;
        d.status = status;
        d.tags.insert(tag.into());
        d.description = format!("Details about {title}.");
        ids.push(store.create(d, vec![]).await.unwrap().id);
    }
    let titles = |rows: Vec<FindingSummary>| rows.into_iter().map(|r| r.title).collect::<Vec<_>>();
    let q = FindingsQuery::default;

    let by_sev = store
        .list(FindingsQuery {
            sort: FindingSort::Severity,
            dir: SortDir::Desc,
            ..q()
        })
        .await
        .unwrap();
    assert_eq!(
        titles(by_sev),
        [
            "SQL injection",
            "Stored XSS in profile",
            "Open redirect",
            "Missing header"
        ]
    );
    let only = |q: FindingsQuery| {
        let store = store.clone();
        async move { titles(store.list(q).await.unwrap()) }
    };
    assert_eq!(
        only(FindingsQuery {
            severities: vec![Severity::High, Severity::Low],
            ..q()
        })
        .await,
        ["Stored XSS in profile", "Missing header"]
    );
    assert_eq!(
        only(FindingsQuery {
            statuses: vec![Status::Fixed],
            ..q()
        })
        .await,
        ["Open redirect"]
    );
    assert_eq!(
        only(FindingsQuery {
            host: Some("APP.".into()),
            ..q()
        })
        .await,
        ["Stored XSS in profile", "Missing header"]
    );
    assert_eq!(
        only(FindingsQuery {
            tag: Some("sqli".into()),
            ..q()
        })
        .await,
        ["SQL injection"]
    );
    // Text: trigram substring (case-insensitive) over title/description/tags.
    assert_eq!(
        only(FindingsQuery {
            text: Some("INJECT".into()),
            ..q()
        })
        .await,
        ["SQL injection"]
    );
    assert_eq!(
        only(FindingsQuery {
            text: Some("details about open".into()),
            ..q()
        })
        .await,
        ["Open redirect"]
    );
    assert_eq!(
        only(FindingsQuery {
            text: Some("Xs".into()),
            ..q()
        })
        .await,
        ["Stored XSS in profile"],
        "short needles scan"
    );
    assert_eq!(
        only(FindingsQuery {
            text: Some("\"quoted\" OR".into()),
            ..q()
        })
        .await,
        Vec::<String>::new(),
        "FTS syntax is literal"
    );
    assert_eq!(
        only(FindingsQuery {
            sort: FindingSort::Status,
            ..q()
        })
        .await,
        [
            "SQL injection",
            "Stored XSS in profile",
            "Missing header",
            "Open redirect"
        ]
    );
    assert_eq!(
        only(FindingsQuery {
            sort: FindingSort::Host,
            dir: SortDir::Desc,
            limit: 2,
            ..q()
        })
        .await,
        ["Open redirect", "SQL injection"]
    );
    assert_eq!(
        only(FindingsQuery {
            sort: FindingSort::Title,
            offset: 3,
            ..q()
        })
        .await,
        ["Stored XSS in profile"]
    );
    assert_eq!(
        store
            .count(FindingsQuery {
                host: Some("app".into()),
                ..q()
            })
            .await
            .unwrap(),
        2
    );
    let rows = store.list(q()).await.unwrap();
    assert_eq!(rows[0].tags, vec!["xss".to_owned()]);
    assert_eq!(rows[0].host.as_deref(), Some("app.example"));
    assert_eq!(
        store.tags().await.unwrap(),
        [("headers", 1), ("redirect", 1), ("sqli", 1), ("xss", 1)].map(|(t, n)| (t.to_owned(), n))
    );
    assert_eq!(
        store.hosts().await.unwrap()[0],
        ("app.example".to_owned(), 2)
    );

    // Text index follows edits and deletes.
    let mut edit = store.get(ids[1]).await.unwrap().unwrap();
    edit.draft.title = "Blind SQLi".into();
    edit.draft.description.clear();
    store.update(ids[1], 1, edit.draft).await.unwrap();
    assert!(only(FindingsQuery {
        text: Some("injection".into()),
        ..q()
    })
    .await
    .is_empty());
    store.delete(ids[1]).await.unwrap();
    assert!(only(FindingsQuery {
        text: Some("blind".into()),
        ..q()
    })
    .await
    .is_empty());
}

#[tokio::test]
async fn duplicate_hints() {
    let store = mem().await;
    let mut xss = draft("Stored XSS in /profile bio", "app.example");
    xss.references.push(Reference::Cwe(79));
    let xss = store.create(xss, vec![]).await.unwrap();
    let other_host = store
        .create(draft("Stored XSS in profile bio", "else.example"), vec![])
        .await
        .unwrap();
    let similar = store
        .create(
            draft("Stored XSS in /profile biography", "app.example"),
            vec![],
        )
        .await
        .unwrap();

    // Same host + same CWE, different title.
    let mut probe = draft("Reflected script in search", "APP.example");
    probe.references.push(Reference::Cwe(79));
    let hints = store.duplicates(DuplicateProbe::of(&probe)).await.unwrap();
    assert_eq!(hints.len(), 1);
    assert_eq!(hints[0].id, xss.id);
    assert_eq!(
        hints[0].reason,
        DuplicateReason::SameCwe {
            host: "app.example".into(),
            cwe: 79
        }
    );

    // Same host + similar title; another host never matches.
    let probe = draft("stored xss in profile bio", "app.example");
    let hints = store.duplicates(DuplicateProbe::of(&probe)).await.unwrap();
    let ids: Vec<_> = hints.iter().map(|h| h.id).collect();
    assert_eq!(ids, vec![xss.id, similar.id], "strongest first");
    assert!(!ids.contains(&other_host.id));

    // The finding itself is excluded.
    let mut own = DuplicateProbe::of(&xss.draft);
    own.exclude = Some(xss.id);
    let ids: Vec<_> = store
        .duplicates(own)
        .await
        .unwrap()
        .into_iter()
        .map(|h| h.id)
        .collect();
    assert_eq!(ids, vec![similar.id]);

    // No host: title similarity across all findings.
    let hints = store
        .duplicates(DuplicateProbe::of(&FindingDraft::titled(
            "Stored XSS in profile bio",
        )))
        .await
        .unwrap();
    assert_eq!(hints.len(), 3);
    assert!(store
        .duplicates(DuplicateProbe::of(&FindingDraft::titled(
            "Totally unrelated"
        )))
        .await
        .unwrap()
        .is_empty());

    // QA-131: equally strong hints come newest first (re-creating from
    // the same exchange makes many exact copies; the latest is the one to
    // compare with), so a capped list shows the newest.
    let mut copies = Vec::new();
    for _ in 0..4 {
        let f = store
            .create(draft("GET /p/x", "dup.example"), vec![])
            .await
            .unwrap();
        copies.push(f.seq);
    }
    let seqs: Vec<u32> = store
        .duplicates(DuplicateProbe::of(&draft("GET /p/x", "dup.example")))
        .await
        .unwrap()
        .into_iter()
        .map(|h| h.seq)
        .collect();
    copies.reverse();
    assert_eq!(seqs, copies);
}

#[tokio::test]
async fn file_is_private_wal_and_reopens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(DB_FILE);
    let store = FindingsStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    let f = store
        .create(
            draft("t", "a.example"),
            vec![exchange(b"GET / HTTP/1.1\r\n\r\n", None)],
        )
        .await
        .unwrap();
    drop(store);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let store = FindingsStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    assert_eq!(store.get(f.id).await.unwrap(), Some(f.clone()));
    let mode: String = store
        .with_conn(|conn| {
            conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))
                .unwrap()
        })
        .await;
    assert_eq!(mode.to_ascii_lowercase(), "wal");
    let ev = store.evidence(f.id).await.unwrap();
    assert_eq!(ev.len(), 1);
}

#[tokio::test]
async fn foreign_files_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("other.sqlite");
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch("CREATE TABLE t(x);").unwrap();
    }
    assert!(matches!(
        FindingsStore::open(&path, StoreOptions::default()).await,
        Err(FindingsError::Foreign { .. })
    ));
    let path = dir.path().join("hist.sqlite");
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        // A hexe history database (application_id "hxhi") is still foreign
        // to a findings store.
        c.execute_batch("PRAGMA application_id = 1753458281;")
            .unwrap();
    }
    assert!(matches!(
        FindingsStore::open(&path, StoreOptions::default()).await,
        Err(FindingsError::Foreign { .. })
    ));
    let path = dir.path().join("newer.sqlite");
    drop(
        FindingsStore::open(&path, StoreOptions::default())
            .await
            .unwrap(),
    );
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch("PRAGMA user_version = 99;").unwrap();
    }
    assert!(matches!(
        FindingsStore::open(&path, StoreOptions::default()).await,
        Err(FindingsError::Newer { .. })
    ));
}

#[tokio::test]
async fn events_are_sent_after_commit_only() {
    let store = mem().await;
    let mut events = store.subscribe();
    let _ = store.create(FindingDraft::titled(""), vec![]).await;
    assert_eq!(events.try_recv(), Err(TryRecvError::Empty));
}

// ---- V1 QA regressions -------------------------------------------------

/// Regression (V1 QA): events used to be sent after the connection lock
/// was released, so two writers could announce `Updated v3` before
/// `Updated v2` (or `Deleted` before `Created`). They are now sent under
/// the lock: subscribers see versions strictly in commit order.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_writes_are_announced_in_commit_order() {
    let store = mem().await;
    let f = store.create(draft("t", "a.example"), vec![]).await.unwrap();
    let mut events = store.subscribe();
    let writers: Vec<_> = (0..60)
        .map(|i| {
            let s = store.clone();
            tokio::spawn(async move {
                s.add_evidence(f.id, NewEvidence::note(format!("n{i}")))
                    .await
                    .unwrap();
            })
        })
        .collect();
    for w in writers {
        w.await.unwrap();
    }
    let mut versions = Vec::new();
    while let Ok(e) = events.try_recv() {
        match e {
            FindingsEvent::Updated { id, version } if id == f.id => versions.push(version),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(versions, (2..=61).collect::<Vec<u64>>());
}

/// Regression (V1 QA): a refused file is left exactly as it was. The store
/// used to switch a foreign database to WAL before checking whose it was,
/// and reported a non-SQLite file as a generic database error.
#[tokio::test]
async fn refused_files_are_left_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("other.sqlite");
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch(
            "PRAGMA journal_mode = DELETE; CREATE TABLE t(x); INSERT INTO t VALUES (1);",
        )
        .unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(
        FindingsStore::open(&path, StoreOptions::default()).await,
        Err(FindingsError::Foreign { .. })
    ));
    assert_eq!(std::fs::read(&path).unwrap(), before, "not even the header");
    assert!(!dir.path().join("other.sqlite-wal").exists());

    let junk = dir.path().join("junk.sqlite");
    let bytes: Vec<u8> = (0..8192u32).map(|i| (i * 7 % 251) as u8).collect();
    std::fs::write(&junk, &bytes).unwrap();
    assert!(matches!(
        FindingsStore::open(&junk, StoreOptions::default()).await,
        Err(FindingsError::Foreign { .. })
    ));
    assert_eq!(std::fs::read(&junk).unwrap(), bytes);
}

/// Every blob's refcount equals the evidence rows naming it, every named
/// blob exists, and every stored blob matches its hash. Returns the live
/// hashes.
fn check_blob_integrity(conn: &rusqlite::Connection) -> std::collections::BTreeSet<Vec<u8>> {
    let stored: std::collections::BTreeMap<Vec<u8>, (i64, i64, Vec<u8>)> = conn
        .prepare("SELECT hash, refcount, len, bytes FROM findings_blobs")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let recount: std::collections::BTreeMap<Vec<u8>, i64> = conn
        .prepare("SELECT hash, count(*) FROM evidence_blobs GROUP BY hash")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let counts: std::collections::BTreeMap<Vec<u8>, i64> = stored
        .iter()
        .map(|(h, (n, _, _))| (h.clone(), *n))
        .collect();
    assert_eq!(counts, recount, "refcounts disagree with a recount");
    for (hash, (_, len, bytes)) in &stored {
        let r = BlobRef::of(bytes);
        assert_eq!((r.sha256.as_slice(), r.len), (hash.as_slice(), *len as u64));
    }
    let dangling: i64 = conn
        .query_row(
            "SELECT count(*) FROM evidence_blobs b LEFT JOIN evidence e ON e.rid = b.evidence
             WHERE e.rid IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(dangling, 0);
    stored.into_keys().collect()
}

/// One step of [`blob_refcounts_survive_any_operation_sequence`].
#[derive(Debug, Clone)]
enum Op {
    Create(Vec<(usize, Option<usize>)>),
    Exchange(usize, usize, Option<usize>),
    Attach(usize, usize),
    Note(usize),
    Remove(usize),
    Delete(usize),
    Reorder(usize, usize),
    Highlight(usize),
    /// An exchange whose last blob insert fails inside the transaction.
    Poisoned(usize, usize),
    /// Merge evidence from one finding into another (V4; QA V4).
    Merge(usize, usize),
}

const PAYLOADS: [&[u8]; 4] = [
    b"GET / HTTP/1.1\r\n\r\n",
    b"HTTP/1.1 200 OK\r\n\r\nhello",
    b"POST /x HTTP/1.1\r\n\r\na=1",
    b"\x89PNG\r\n\x1a\nimage",
];
const POISON: &[u8] = b"HTTP/1.1 500 poison\r\n\r\n";

fn op_strategy() -> impl proptest::strategy::Strategy<Value = Op> {
    use proptest::prelude::*;
    let p = 0..PAYLOADS.len();
    prop_oneof![
        proptest::collection::vec((p.clone(), proptest::option::of(p.clone())), 0..3)
            .prop_map(Op::Create),
        (any::<usize>(), p.clone(), proptest::option::of(p.clone()))
            .prop_map(|(f, q, r)| Op::Exchange(f, q, r)),
        (any::<usize>(), p.clone()).prop_map(|(f, a)| Op::Attach(f, a)),
        any::<usize>().prop_map(Op::Note),
        any::<usize>().prop_map(Op::Remove),
        any::<usize>().prop_map(Op::Delete),
        (any::<usize>(), any::<usize>()).prop_map(|(f, k)| Op::Reorder(f, k)),
        any::<usize>().prop_map(Op::Highlight),
        (any::<usize>(), p).prop_map(|(f, q)| Op::Poisoned(f, q)),
        (any::<usize>(), any::<usize>()).prop_map(|(a, b)| Op::Merge(a, b)),
    ]
}

fn new_exchange(req: &[u8], resp: Option<&[u8]>) -> NewEvidence {
    NewEvidence {
        kind: NewEvidenceKind::Exchange {
            request: Bytes::copy_from_slice(req),
            response: resp.map(Bytes::copy_from_slice),
            target: Target::new(Scheme::Http, "a.example", 80),
            source_history: None,
            request_truncated: false,
            response_truncated: false,
            highlights: vec![],
        },
        caption: None,
    }
}

async fn run_ops(ops: Vec<Op>) {
    let store = mem().await;
    let poison = BlobRef::of(POISON).hex();
    store
        .with_conn(move |c| {
            c.execute_batch(&format!(
                "CREATE TEMP TRIGGER poison BEFORE INSERT ON evidence_blobs
                 WHEN NEW.hash = X'{poison}'
                 BEGIN SELECT RAISE(ABORT, 'poisoned'); END;"
            ))
            .unwrap()
        })
        .await;
    let mut findings: Vec<FindingId> = Vec::new();
    let pick = |v: &[FindingId], i: usize| (!v.is_empty()).then(|| v[i % v.len()]);
    for op in ops {
        match op {
            Op::Create(items) => {
                let ev = items
                    .into_iter()
                    .map(|(q, r)| new_exchange(PAYLOADS[q], r.map(|r| PAYLOADS[r])))
                    .collect();
                findings.push(store.create(draft("t", "a.example"), ev).await.unwrap().id);
            }
            Op::Exchange(f, q, r) => {
                if let Some(f) = pick(&findings, f) {
                    let e = new_exchange(PAYLOADS[q], r.map(|r| PAYLOADS[r]));
                    store.add_evidence(f, e).await.unwrap();
                }
            }
            Op::Attach(f, a) => {
                if let Some(f) = pick(&findings, f) {
                    let e = NewEvidence::attachment("a.bin", PAYLOADS[a]);
                    store.add_evidence(f, e).await.unwrap();
                }
            }
            Op::Note(f) => {
                if let Some(f) = pick(&findings, f) {
                    store.add_evidence(f, NewEvidence::note("n")).await.unwrap();
                }
            }
            Op::Remove(i) => {
                let all: Vec<EvidenceId> = {
                    let mut v = Vec::new();
                    for f in &findings {
                        v.extend(store.get(*f).await.unwrap().unwrap().evidence);
                    }
                    v
                };
                if !all.is_empty() {
                    assert!(store.remove_evidence(all[i % all.len()]).await.unwrap());
                }
            }
            Op::Delete(i) => {
                if !findings.is_empty() {
                    let f = findings.remove(i % findings.len());
                    assert!(store.delete(f).await.unwrap());
                }
            }
            Op::Reorder(f, k) => {
                if let Some(f) = pick(&findings, f) {
                    let mut order = store.get(f).await.unwrap().unwrap().evidence;
                    if !order.is_empty() {
                        let n = order.len();
                        order.rotate_left(k % n);
                    }
                    store.reorder_evidence(f, order).await.unwrap();
                }
            }
            Op::Highlight(f) => {
                if let Some(f) = pick(&findings, f) {
                    for ev in store.evidence(f).await.unwrap() {
                        if matches!(ev.kind, EvidenceKind::Exchange(_)) {
                            let h = vec![Highlight::new(Side::Request, 0..1)];
                            store.set_highlights(ev.id, h).await.unwrap();
                        }
                    }
                }
            }
            Op::Poisoned(f, q) => {
                if let Some(f) = pick(&findings, f) {
                    let before = store.get(f).await.unwrap().unwrap();
                    let e = new_exchange(PAYLOADS[q], Some(POISON));
                    assert!(matches!(
                        store.add_evidence(f, e).await,
                        Err(FindingsError::Database(_))
                    ));
                    assert_eq!(store.get(f).await.unwrap().unwrap(), before, "rolled back");
                }
            }
            Op::Merge(a, b) => {
                if let (Some(a), Some(b)) = (pick(&findings, a), pick(&findings, b)) {
                    let source = store.evidence(a).await.unwrap();
                    match store.merge_evidence(a, b).await {
                        Ok(_) => assert_ne!(a, b),
                        Err(FindingsError::SelfMerge) => assert_eq!(a, b),
                        Err(e) => panic!("merge: {e}"),
                    }
                    assert_eq!(store.evidence(a).await.unwrap(), source, "source kept");
                }
            }
        }
        let live = store.with_conn(check_blob_integrity).await;
        // The model: exactly the blobs the remaining evidence names.
        let mut expected = std::collections::BTreeSet::new();
        for f in &findings {
            for ev in store.evidence(*f).await.unwrap() {
                expected.extend(ev.kind.blobs().into_iter().map(|b| b.sha256.to_vec()));
            }
        }
        assert_eq!(live, expected);
    }
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(48))]

    /// Blob refcounts match a recount after any sequence of creates,
    /// additions (shared and repeated bytes), removals, deletions,
    /// reorders, highlight edits and transactions that fail half-way.
    #[test]
    fn blob_refcounts_survive_any_operation_sequence(
        ops in proptest::collection::vec(op_strategy(), 1..25)
    ) {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(run_ops(ops));
    }
}

/// A blob whose stored bytes no longer match their hash is reported as
/// damage, never returned.
#[tokio::test]
async fn tampered_blob_is_refused_on_read() {
    let store = mem().await;
    let f = store
        .create(
            draft("t", "a.example"),
            vec![new_exchange(PAYLOADS[0], None)],
        )
        .await
        .unwrap();
    let ev = store.evidence(f.id).await.unwrap();
    let EvidenceKind::Exchange(x) = &ev[0].kind else {
        panic!()
    };
    store
        .with_conn(|c| {
            c.execute("UPDATE findings_blobs SET bytes = X'00'", [])
                .unwrap()
        })
        .await;
    assert!(matches!(
        store.blob(x.request).await,
        Err(FindingsError::Corrupt(_))
    ));
}

/// 10 000 findings on one host: list, filter, sort, count and duplicate
/// hints each stay well inside an interactive budget (the bound here is
/// loose for debug builds on a loaded machine; it catches quadratic
/// behaviour, not micro-regressions).
#[tokio::test]
async fn ten_thousand_findings_stay_fast() {
    use std::time::{Duration, Instant};
    const N: usize = 10_000;
    let store = mem().await;
    let words = [
        "stored",
        "reflected",
        "xss",
        "sql",
        "injection",
        "in",
        "profile",
        "login",
        "search",
        "admin",
        "upload",
        "path",
        "traversal",
        "csrf",
        "token",
        "missing",
    ];
    // Bulk-load through the real write path, one transaction per batch.
    let titles: Vec<String> = (0..N)
        .map(|i| {
            (0..6)
                .map(|k| words[(i * 7 + k * 13 + i / 16) % words.len()])
                .collect::<Vec<_>>()
                .join(" ")
                + format!(" {i}").as_str()
        })
        .collect();
    for (i, t) in titles.iter().enumerate() {
        let mut d = draft(t, "app.example");
        d.references
            .push(Reference::Cwe(u32::try_from(i % 50).unwrap() + 1));
        d.tags.insert(format!("t{}", i % 20));
        d.severity = Severity::ALL[i % Severity::ALL.len()];
        store.create(d, vec![]).await.unwrap();
    }
    let budget = Duration::from_secs(3);
    let time = |what: &str, start: Instant| {
        let took = start.elapsed();
        eprintln!("{what}: {took:?}");
        assert!(took < budget, "{what} took {took:?}");
    };
    for sort in [
        FindingSort::Seq,
        FindingSort::Severity,
        FindingSort::Status,
        FindingSort::Title,
        FindingSort::Host,
        FindingSort::Cvss,
        FindingSort::Updated,
    ] {
        let start = Instant::now();
        let rows = store
            .list(FindingsQuery {
                sort,
                dir: SortDir::Desc,
                ..FindingsQuery::default()
            })
            .await
            .unwrap();
        assert_eq!(rows.len(), N);
        time(&format!("list {sort:?}"), start);
    }
    let start = Instant::now();
    let n = store
        .count(FindingsQuery {
            severities: vec![Severity::High, Severity::Critical],
            tag: Some("t3".into()),
            text: Some("injection".into()),
            host: Some("app".into()),
            ..FindingsQuery::default()
        })
        .await
        .unwrap();
    assert!(n > 0);
    time("filtered count", start);
    let start = Instant::now();
    let _ = store
        .count(FindingsQuery {
            text: Some("xs".into()),
            ..FindingsQuery::default()
        })
        .await
        .unwrap();
    time("short text filter", start);

    // Duplicate hints: every finding shares the host; title scan over all.
    let mut probe = draft(&titles[1234], "app.example");
    probe.references.push(Reference::Cwe(7));
    let start = Instant::now();
    let hints = store.duplicates(DuplicateProbe::of(&probe)).await.unwrap();
    assert_eq!(hints.len(), super::store::MAX_DUPLICATE_HINTS);
    time("duplicates (host + cwe)", start);
    let start = Instant::now();
    let hints = store
        .duplicates(DuplicateProbe::of(&FindingDraft::titled(
            titles[42].clone(),
        )))
        .await
        .unwrap();
    assert_eq!(hints[0].seq, 43, "the exact title first");
    time("duplicates (title only)", start);
    // A worst-case probe: a 1 KiB title against every finding.
    let start = Instant::now();
    let long = "stored xss ".repeat(90);
    let _ = store
        .duplicates(DuplicateProbe::of(&FindingDraft::titled(long)))
        .await
        .unwrap();
    time("duplicates (1 KiB title)", start);
}

/// V4: Merge evidence copies items (bytes shared, ref-counted) into the
/// target, skips ones it already holds and never touches the source.
#[tokio::test]
async fn merge_evidence_copies_into_the_target_only() {
    let store = mem().await;
    let a = store
        .create(
            draft("Stored XSS", "a.example"),
            vec![
                exchange(b"GET /a HTTP/1.1\r\n\r\n", Some(b"HTTP/1.1 200 OK\r\n\r\n")),
                NewEvidence::note("seen twice"),
            ],
        )
        .await
        .unwrap();
    let b = store
        .create(
            draft("Stored XSS again", "a.example"),
            vec![exchange(
                b"GET /a HTTP/1.1\r\n\r\n",
                Some(b"HTTP/1.1 200 OK\r\n\r\n"),
            )],
        )
        .await
        .unwrap();
    let mut events = store.subscribe();
    let out = store.merge_evidence(a.id, b.id).await.unwrap();
    assert_eq!(
        (out.copied, out.skipped),
        (1, 1),
        "the same exchange is skipped"
    );
    assert_eq!(out.version, b.version + 1);
    assert_eq!(
        events.try_recv().unwrap(),
        FindingsEvent::Updated {
            id: b.id,
            version: out.version
        }
    );
    let into = store.evidence(b.id).await.unwrap();
    assert_eq!(into.len(), 2);
    assert!(matches!(&into[1].kind, EvidenceKind::Note { text } if text == "seen twice"));
    assert_eq!(into[1].finding, b.id);
    let source = store.evidence(a.id).await.unwrap();
    assert_eq!(source.len(), 2, "source untouched");
    assert!(!source.iter().any(|e| e.id == into[1].id), "new ids");
    // Again: nothing new.
    let again = store.merge_evidence(a.id, b.id).await.unwrap();
    assert_eq!((again.copied, again.skipped), (0, 2));
    // Deleting the source keeps the target's (shared) bytes.
    assert!(store.delete(a.id).await.unwrap());
    let ex = store.evidence(b.id).await.unwrap();
    let EvidenceKind::Exchange(x) = &ex[0].kind else {
        panic!("exchange");
    };
    assert!(store.blob(x.request).await.unwrap().is_some());
    store.with_conn(check_blob_integrity).await;
    assert!(matches!(
        store.merge_evidence(b.id, b.id).await,
        Err(FindingsError::SelfMerge)
    ));
    assert!(matches!(
        store.merge_evidence(a.id, b.id).await,
        Err(FindingsError::NotFound(_))
    ));
}

#[tokio::test]
async fn merge_respects_the_evidence_cap() {
    let store = mem().await;
    let many: Vec<NewEvidence> = (0..MAX_EVIDENCE_PER_FINDING)
        .map(|i| NewEvidence::note(format!("n{i}")))
        .collect();
    let full = store
        .create(draft("Full", "a.example"), many)
        .await
        .unwrap();
    let one = store
        .create(draft("One", "a.example"), vec![NewEvidence::note("x")])
        .await
        .unwrap();
    assert!(matches!(
        store.merge_evidence(one.id, full.id).await,
        Err(FindingsError::TooMuchEvidence)
    ));
    assert_eq!(
        store.evidence(full.id).await.unwrap().len(),
        MAX_EVIDENCE_PER_FINDING
    );
}

/// V4: a dismissed pair never hints again, either way round, until one
/// of the two is deleted.
#[tokio::test]
async fn dismissed_pairs_do_not_hint_again() {
    let store = mem().await;
    let a = store
        .create(draft("GET /x", "d.example"), vec![])
        .await
        .unwrap();
    let b = store
        .create(draft("GET /x", "d.example"), vec![])
        .await
        .unwrap();
    let c = store
        .create(draft("GET /x", "d.example"), vec![])
        .await
        .unwrap();
    let probe = |f: &Finding| {
        let mut p = DuplicateProbe::of(&f.draft);
        p.exclude = Some(f.id);
        p
    };
    let ids = |h: Vec<DuplicateHint>| h.into_iter().map(|h| h.id).collect::<Vec<_>>();
    assert_eq!(
        ids(store.duplicates(probe(&c)).await.unwrap()),
        vec![b.id, a.id]
    );
    store.dismiss_duplicate(c.id, b.id).await.unwrap();
    store.dismiss_duplicate(b.id, c.id).await.unwrap(); // idempotent
    assert_eq!(ids(store.duplicates(probe(&c)).await.unwrap()), vec![a.id]);
    assert_eq!(ids(store.duplicates(probe(&b)).await.unwrap()), vec![a.id]);
    // A probe for a finding not yet created sees everything.
    let fresh = store
        .duplicates(DuplicateProbe::of(&c.draft))
        .await
        .unwrap();
    assert_eq!(fresh.len(), 3);
    assert!(matches!(
        store
            .dismiss_duplicate(c.id, FindingId::generate().unwrap())
            .await,
        Err(FindingsError::NotFound(_))
    ));
    store.delete(b.id).await.unwrap();
    let left: i64 = store
        .with_conn(|c| {
            c.query_row("SELECT count(*) FROM duplicate_dismissals", [], |r| {
                r.get(0)
            })
            .unwrap()
        })
        .await;
    assert_eq!(left, 0, "deleting a finding forgets its pairs");
}

/// U8 (`map.md` G6): one bounded query of where findings sit, worst first,
/// with the history row a `#N` origin names; false positives left out.
#[tokio::test]
async fn owners_are_worst_first_capped_and_read_their_request() {
    let store = mem().await;
    let mut a = draft("Negative quantity", "shop.acme.test");
    a.severity = Severity::High;
    a.origin = Some(Origin {
        kind: OriginKind::Recast,
        reference: "#23".into(),
    });
    store.create(a, vec![]).await.unwrap();
    let mut b = draft("Stack trace", "shop.acme.test");
    b.severity = Severity::Medium;
    b.origin = Some(Origin {
        kind: OriginKind::Oracle,
        reference: "#7".into(),
    });
    store.create(b, vec![]).await.unwrap();
    let mut c = draft("Dismissed", "shop.acme.test");
    c.severity = Severity::Critical;
    c.status = Status::FalsePositive;
    store.create(c, vec![]).await.unwrap();
    let (all, more) = store.owners(10).await.unwrap();
    assert!(!more);
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].severity, Severity::High);
    assert_eq!(all[0].history, Some(HistoryId(23)));
    assert_eq!(all[0].host.as_deref(), Some("shop.acme.test"));
    assert_eq!(all[1].history, None, "an Oracle origin names no request");
    let (one, more) = store.owners(1).await.unwrap();
    assert_eq!(one.len(), 1);
    assert!(more);
}

/// QA-2221: "Create finding" from a Proxy row writes `Proxy #18`; its
/// request is read from that and from the evidence's source rows; a Recast
/// tab (`Recast #1`) or a job (`Job #4`) names no row.
#[tokio::test]
async fn owners_read_a_proxy_origin_and_every_evidence_row() {
    let store = mem().await;
    let mut a = draft("IDOR", "shop.test");
    a.severity = Severity::Low;
    a.origin = Some(Origin {
        kind: OriginKind::History,
        reference: "Proxy #18".into(),
    });
    let mut second = exchange(b"GET /b HTTP/1.1\r\n\r\n", None);
    if let NewEvidenceKind::Exchange { source_history, .. } = &mut second.kind {
        *source_history = Some(HistoryId(6));
    }
    let mut dup = exchange(b"GET /c HTTP/1.1\r\n\r\n", None);
    if let NewEvidenceKind::Exchange { source_history, .. } = &mut dup.kind {
        *source_history = Some(HistoryId(6));
    }
    let note = NewEvidence {
        kind: NewEvidenceKind::Note { text: "n".into() },
        caption: None,
    };
    store
        .create(
            a,
            vec![
                exchange(b"GET /a HTTP/1.1\r\n\r\n", None),
                second,
                dup,
                note,
            ],
        )
        .await
        .unwrap();
    let mut b = draft("Tab", "shop.test");
    b.origin = Some(Origin {
        kind: OriginKind::Recast,
        reference: "Recast #1".into(),
    });
    store.create(b, vec![]).await.unwrap();
    let (all, _) = store.owners(10).await.unwrap();
    assert_eq!(all[0].history, Some(HistoryId(18)));
    assert_eq!(all[0].evidence, vec![HistoryId(1), HistoryId(6)]);
    assert_eq!((all[1].history, all[1].evidence.len()), (None, 0));
    for (kind, r, want) in [
        (OriginKind::History, "Logger #3", Some(3)),
        (OriginKind::History, "#4", Some(4)),
        (OriginKind::History, "Intercept · shop.test", None),
        (OriginKind::History, "Proxy #x1", None),
        (OriginKind::Recast, "Recast #1", None),
        (OriginKind::Job, "Job #4", None),
        (OriginKind::Oracle, "#7", None),
    ] {
        assert_eq!(origin_history_row(kind, r), want, "{r}");
    }
}

/// CRASHFILES-2: a damaged or received database whose finding was created
/// far in the future still exports, or says why not.
#[tokio::test]
async fn a_row_dated_far_in_the_future_does_not_panic_the_export() {
    let store = mem().await;
    store
        .create(draft("Far", "a.example"), vec![])
        .await
        .unwrap();
    store
        .with_conn(|conn| {
            conn.execute("UPDATE findings SET created_us = ?", [i64::MAX])
                .unwrap()
        })
        .await;
    let bundle = store.bundle(Selection::All, Vec::new(), true).await;
    if let Ok(bundle) = bundle {
        let _ = crate::findings::json::to_json(&bundle);
        let _ = crate::findings::export::markdown(&bundle, None);
    }
}

// ---- v4: the note, places --------------------------------------------------

/// Turns the findings file at `path` back into what v3 wrote: no note, no
/// note index, version 3.
fn rewind_to_v3(path: &std::path::Path) {
    let c = rusqlite::Connection::open(path).unwrap();
    c.execute_batch(
        "DROP TABLE findings_note_fts;
         ALTER TABLE findings DROP COLUMN note;",
    )
    .unwrap();
    let app: i32 = c
        .pragma_query_value(None, "application_id", |r| r.get(0))
        .unwrap();
    if app == 0x6878_6869 {
        c.execute(
            "UPDATE subsystem_schema SET version = 3 WHERE name = 'findings'",
            [],
        )
        .unwrap();
    } else {
        c.pragma_update(None, "user_version", 3).unwrap();
    }
}

/// The findings schema version of the file at `path`.
fn version_of(path: &std::path::Path) -> i64 {
    let c = rusqlite::Connection::open(path).unwrap();
    let app: i32 = c
        .pragma_query_value(None, "application_id", |r| r.get(0))
        .unwrap();
    if app == 0x6878_6869 {
        c.query_row(
            "SELECT version FROM subsystem_schema WHERE name = 'findings'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    } else {
        c.pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap()
    }
}

/// A v3 file with two findings, evidence and a dismissed pair. `shared`:
/// in the project's one database, as every project since F5; else in a file
/// of its own. Returns what it holds.
async fn v3_file(path: &std::path::Path, shared: bool) -> (Vec<Finding>, Vec<Evidence>) {
    if shared {
        drop(
            crate::history::HistoryStore::open(path, crate::history::StoreOptions::default())
                .await
                .unwrap(),
        );
    }
    let store = FindingsStore::open(path, StoreOptions::default())
        .await
        .unwrap();
    let mut d = draft("SQL injection in login", "a.example");
    d.description = "The `user` field".into();
    d.tags.insert("sqli".into());
    let a = store
        .create(
            d,
            vec![
                exchange(b"GET /a HTTP/1.1\r\n\r\n", Some(b"HTTP/1.1 500 E\r\n\r\nx")),
                NewEvidence::note("seen twice"),
            ],
        )
        .await
        .unwrap();
    let b = store
        .create(draft("SQL injection in logout", "a.example"), vec![])
        .await
        .unwrap();
    store.dismiss_duplicate(a.id, b.id).await.unwrap();
    let evidence = store.evidence(a.id).await.unwrap();
    drop(store);
    rewind_to_v3(path);
    (vec![a, b], evidence)
}

/// Everything an earlier hexe stored survives the step to v4, in both file
/// layouts, and every note starts empty.
#[tokio::test]
async fn a_v3_file_keeps_everything_and_gets_empty_notes() {
    for shared in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.sqlite");
        let (findings, evidence) = v3_file(&path, shared).await;
        assert_eq!(version_of(&path), 3);
        let store = FindingsStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
        for f in &findings {
            let got = store.get(f.id).await.unwrap().unwrap();
            assert_eq!(&got, f);
            assert_eq!(got.draft.note, "");
        }
        assert_eq!(store.evidence(findings[0].id).await.unwrap(), evidence);
        let probe = DuplicateProbe {
            title: findings[0].draft.title.clone(),
            hosts: vec!["a.example".into()],
            exclude: Some(findings[0].id),
            ..DuplicateProbe::of(&findings[0].draft)
        };
        assert_eq!(
            store.duplicates(probe).await.unwrap(),
            vec![],
            "the dismissed pair stays dismissed"
        );
        // Old text is still found, and a note can be written and found.
        let find = |text: &str| FindingsQuery {
            text: Some(text.into()),
            ..FindingsQuery::default()
        };
        assert_eq!(store.count(find("user` field")).await.unwrap(), 1);
        let mut d = findings[1].draft.clone();
        d.note = "Ask Ops".into();
        store.update(findings[1].id, 1, d).await.unwrap();
        assert_eq!(store.count(find("ask ops")).await.unwrap(), 1);
        drop(store);
        assert_eq!(version_of(&path), 4);
    }
}

/// A step that fails half way leaves the v3 file as it was: the old hexe
/// can still open it, and so can the next try.
#[tokio::test]
async fn an_interrupted_step_to_v4_leaves_v3_intact() {
    for shared in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.sqlite");
        let (findings, _) = v3_file(&path, shared).await;
        // The step's second statement fails after its first one ran.
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch("CREATE TABLE findings_note_fts (x);")
                .unwrap();
        }
        assert!(FindingsStore::open(&path, StoreOptions::default())
            .await
            .is_err());
        assert_eq!(version_of(&path), 3);
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            let note: i64 = c
                .query_row(
                    "SELECT count(*) FROM pragma_table_info('findings') WHERE name = 'note'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(note, 0, "the column went with the step");
            c.execute_batch("DROP TABLE findings_note_fts;").unwrap();
        }
        let store = FindingsStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
        assert_eq!(
            store.get(findings[0].id).await.unwrap().as_ref(),
            Some(&findings[0])
        );
    }
}

/// Findings from a newer hexe are refused with words that say what to do,
/// and the file is not touched.
#[tokio::test]
async fn a_newer_findings_format_is_refused_by_name() {
    for shared in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.sqlite");
        v3_file(&path, shared).await;
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            if shared {
                c.execute(
                    "UPDATE subsystem_schema SET version = 5 WHERE name = 'findings'",
                    [],
                )
                .unwrap();
            } else {
                c.pragma_update(None, "user_version", 5).unwrap();
            }
        }
        let err = FindingsStore::open(&path, StoreOptions::default())
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                FindingsError::Newer {
                    found: 5,
                    known: 4,
                    ..
                }
            ),
            "{err}"
        );
        assert!(err.to_string().contains("newer hexe"), "{err}");
        assert_eq!(version_of(&path), 5);
    }
}

/// The note is searched like the other texts, long and short, and its index
/// follows edits and deletes.
#[tokio::test]
async fn a_note_is_found_and_forgotten() {
    let store = mem().await;
    let mut d = draft("Open redirect", "a.example");
    d.note = "Zeigt nach \"außen\"".into();
    let f = store.create(d.clone(), vec![]).await.unwrap();
    store
        .create(draft("Other", "b.example"), vec![])
        .await
        .unwrap();
    let hits = |text: &str| {
        let store = store.clone();
        let q = FindingsQuery {
            text: Some(text.into()),
            ..FindingsQuery::default()
        };
        async move { store.count(q).await.unwrap() }
    };
    assert_eq!(hits("AUSSEN").await, 0);
    assert_eq!(hits("AUßEN").await, 1, "case folds past ASCII");
    assert_eq!(hits("\"auß").await, 1, "a quote is text, not syntax");
    assert_eq!(hits("ze").await, 1);
    d.note = String::new();
    store.update(f.id, 1, d).await.unwrap();
    assert_eq!(hits("nach").await, 0);
    assert!(store.delete(f.id).await.unwrap());
    let rows: i64 = store
        .with_conn(|c| {
            c.query_row("SELECT count(*) FROM findings_note_fts", [], |r| r.get(0))
                .unwrap()
        })
        .await;
    assert_eq!(rows, 0);
}

/// A hexe before v4 that still has the project open deletes a finding
/// without its note's index row, and the row id is used again.
#[tokio::test]
async fn a_stale_note_index_row_is_not_the_next_findings() {
    for note in ["", "second"] {
        let store = mem().await;
        let mut d = draft("One", "a.example");
        d.note = "first words".into();
        store.create(d, vec![]).await.unwrap();
        store
            .with_conn(|c| {
                c.execute_batch(
                    "DELETE FROM finding_hosts; DELETE FROM finding_tags;
                     DELETE FROM finding_cwes; DELETE FROM findings_fts;
                     DELETE FROM findings;",
                )
                .unwrap();
            })
            .await;
        let mut d = draft("Two", "a.example");
        d.note = note.into();
        store.create(d, vec![]).await.unwrap();
        let q = |text: &str| FindingsQuery {
            text: Some(text.into()),
            ..FindingsQuery::default()
        };
        assert_eq!(store.count(q("first words")).await.unwrap(), 0);
        if !note.is_empty() {
            assert_eq!(store.count(q(note)).await.unwrap(), 1);
        }
    }
}

#[tokio::test]
async fn a_note_over_the_cap_is_refused() {
    let store = mem().await;
    let mut d = draft("t", "a.example");
    d.note = "x".repeat(MAX_TEXT_BYTES + 1);
    assert!(matches!(
        store.create(d, vec![]).await,
        Err(FindingsError::Invalid(_))
    ));
}

/// Places are the exchanges only, in order, each cut at its mark.
#[tokio::test]
async fn places_are_the_exchanges_cut_at_their_marks() {
    let store = mem().await;
    let mut second = exchange(
        b"POST /b?x=1 HTTP/1.1\r\n\r\n",
        Some(b"HTTP/1.1 302 F\r\n\r\nhit"),
    );
    if let NewEvidenceKind::Exchange { highlights, .. } = &mut second.kind {
        *highlights = vec![Highlight::new(Side::Response, 18..21)];
    }
    let f = store
        .create(
            draft("t", "a.example"),
            vec![
                exchange(b"GET /a HTTP/1.1\r\n\r\n", None),
                NewEvidence::note("n"),
                second,
            ],
        )
        .await
        .unwrap();
    let places = store.places(f.id).await.unwrap();
    assert_eq!(places.len(), 2);
    assert_eq!(
        (
            places[0].method.as_str(),
            places[0].path.as_str(),
            places[0].status
        ),
        ("GET", "/a", None)
    );
    assert_eq!(places[0].response, CutSide::NotRecorded);
    assert_eq!(places[0].proof(), Side::Request);
    assert_eq!(
        (places[1].path.as_str(), places[1].status),
        ("/b?x=1", Some(302))
    );
    assert_eq!(places[1].proof(), Side::Response);
    let CutSide::Cut(c) = &places[1].response else {
        panic!("{:?}", places[1].response);
    };
    assert_eq!(&c.bytes[c.marks[0].clone()], b"hit");
    let listed = store.list(FindingsQuery::default()).await.unwrap();
    assert_eq!((listed[0].evidence_count, listed[0].exchange_count), (3, 2));
}

/// A grouped list has the severities on top, the chosen order inside; what
/// a query hides is still in its tally.
#[tokio::test]
async fn grouped_lists_and_their_tally() {
    let store = mem().await;
    for (title, severity, status) in [
        ("b", Severity::Low, Status::Draft),
        ("a", Severity::High, Status::FalsePositive),
        ("c", Severity::High, Status::Draft),
        ("d", Severity::High, Status::Confirmed),
    ] {
        let mut d = draft(title, "a.example");
        d.severity = severity;
        d.status = status;
        store.create(d, vec![]).await.unwrap();
    }
    let q = FindingsQuery {
        grouped: true,
        sort: FindingSort::Title,
        dir: SortDir::Desc,
        hidden: vec![Status::FalsePositive],
        ..FindingsQuery::default()
    };
    let titles: Vec<String> = store
        .list(q.clone())
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.title)
        .collect();
    assert_eq!(titles, ["d", "c", "b"]);
    assert_eq!(store.count(q.clone()).await.unwrap(), 3);
    let tally = store.tally(q).await.unwrap();
    assert_eq!(tally.iter().map(|t| t.count).sum::<u64>(), 4);
    assert_eq!(tally.last().map(|t| t.severity), Some(Severity::Low));
    assert!(tally
        .iter()
        .any(|t| t.status == Status::FalsePositive && t.count == 1));
}

#[tokio::test]
async fn drafts_before_counts_only_undecided_findings_recorded_earlier() {
    let store = mem().await;
    let before = SystemTime::now() - std::time::Duration::from_secs(60);
    store
        .create(draft("One", "a.example"), vec![])
        .await
        .unwrap();
    let mut decided = draft("Two", "a.example");
    decided.status = Status::Confirmed;
    store.create(decided, vec![]).await.unwrap();
    let three = store
        .create(draft("Three", "b.example"), vec![])
        .await
        .unwrap();
    assert_eq!(store.drafts_before(before).await.unwrap(), (0, None));
    let later = SystemTime::now() + std::time::Duration::from_secs(60);
    assert_eq!(
        store.drafts_before(later).await.unwrap(),
        (2, Some((three.id, "Three".to_owned())))
    );
}
