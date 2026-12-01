//! Evidence pinning (V1): evidence created from a history row copies the
//! full bytes, survives `HistoryStore::clear()` and a reopen of both
//! databases, and stays byte-identical (compared by SHA-256).

use hexe_core::findings::{
    EvidenceKind, FindingDraft, FindingsError, FindingsStore, Highlight, Side, StoreOptions,
};
use hexe_core::history::{
    HistoryId, HistoryStore, NewEntry, StoreOptions as HistoryOptions, ToolSource,
};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use sha2::{Digest, Sha256};

fn sha(b: &[u8]) -> [u8; 32] {
    Sha256::digest(b).into()
}

#[tokio::test]
async fn evidence_survives_history_clear_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let history_path = dir.path().join("history.sqlite");
    let findings_path = dir.path().join(hexe_core::findings::DB_FILE);

    // A response larger than the 256 KiB view cut, with non-UTF-8 bytes.
    let request = b"POST /profile HTTP/1.1\r\nHost: app.example\r\nContent-Length: 18\r\n\r\nbio=<script>x</sc>".to_vec();
    let mut response =
        b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\r\n".to_vec();
    response.extend((0..400 * 1024u32).map(|i| (i % 251) as u8));
    let (req_hash, resp_hash) = (sha(&request), sha(&response));

    let history = HistoryStore::open(&history_path, HistoryOptions::default())
        .await
        .unwrap();
    let rows = history
        .insert(vec![NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, "app.example", 443),
            HttpMessage::request(request.clone()),
            Some(HttpMessage::response(response.clone())),
        )])
        .await
        .unwrap();
    let row = rows[0].id;

    let findings = FindingsStore::open(&findings_path, StoreOptions::default())
        .await
        .unwrap();
    let f = findings
        .create(FindingDraft::titled("Stored XSS"), vec![])
        .await
        .unwrap();
    let ev = findings
        .add_evidence_from_history(
            f.id,
            &history,
            row,
            vec![Highlight::new(Side::Request, 69..81)],
            Some("submitted payload".into()),
        )
        .await
        .unwrap();
    // A missing row is a typed error, not a dangling reference.
    assert!(matches!(
        findings
            .add_evidence_from_history(f.id, &history, HistoryId(9999), vec![], None)
            .await,
        Err(FindingsError::HistoryMissing(HistoryId(9999)))
    ));

    assert!(history.clear().await.unwrap() >= 1);
    assert!(history.get(row).await.unwrap().is_none());
    drop(history);
    drop(findings);

    // Reopen both: history stays empty, the evidence is intact.
    let history = HistoryStore::open(&history_path, HistoryOptions::default())
        .await
        .unwrap();
    assert!(history.get(row).await.unwrap().is_none());
    let findings = FindingsStore::open(&findings_path, StoreOptions::default())
        .await
        .unwrap();
    let reloaded = findings.get(f.id).await.unwrap().unwrap();
    assert_eq!(reloaded.evidence, vec![ev.id]);
    let items = findings.evidence(f.id).await.unwrap();
    assert_eq!(items, vec![ev.clone()]);
    let EvidenceKind::Exchange(x) = &items[0].kind else {
        panic!("{:?}", items[0]);
    };
    assert_eq!(x.source_history, Some(row), "provenance kept");
    assert_eq!(x.target, Target::new(Scheme::Https, "app.example", 443));
    assert_eq!(x.highlights, vec![Highlight::new(Side::Request, 69..81)]);
    let req = findings.blob(x.request).await.unwrap().unwrap();
    let resp = findings.blob(x.response.unwrap()).await.unwrap().unwrap();
    assert_eq!(sha(&req), req_hash);
    assert_eq!(sha(&resp), resp_hash);
    assert_eq!(x.request.sha256, req_hash);
    assert_eq!(
        resp.len(),
        response.len(),
        "the full body, not the view cut"
    );
}

/// Regression (V1 QA): a history row whose body was streamed past the
/// recorder's buffer is only a prefix. Pinning it must say so instead of
/// presenting the prefix as the whole message.
#[tokio::test]
async fn pinning_a_truncated_row_carries_the_flag() {
    let history = HistoryStore::open_in_memory(HistoryOptions::default())
        .await
        .unwrap();
    let mut entry = NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Http, "app.example", 80),
        HttpMessage::request(b"GET /big HTTP/1.1\r\nHost: app.example\r\n\r\n".to_vec()),
        Some(HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 999999\r\n\r\nfirst part".to_vec(),
        )),
    );
    entry.response_truncated = true;
    let full = NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Http, "app.example", 80),
        HttpMessage::request(b"GET /small HTTP/1.1\r\n\r\n".to_vec()),
        None,
    );
    let rows = history.insert(vec![entry, full]).await.unwrap();
    let findings = FindingsStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let f = findings
        .create(FindingDraft::titled("Big response"), vec![])
        .await
        .unwrap();
    let cut = findings
        .add_evidence_from_history(f.id, &history, rows[0].id, vec![], None)
        .await
        .unwrap();
    let whole = findings
        .add_evidence_from_history(f.id, &history, rows[1].id, vec![], None)
        .await
        .unwrap();
    let stored = findings.evidence(f.id).await.unwrap();
    assert_eq!(stored, vec![cut, whole], "flags survive the store");
    let flags: Vec<_> = stored
        .iter()
        .map(|e| match &e.kind {
            EvidenceKind::Exchange(x) => (x.request_truncated, x.response_truncated),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(flags, vec![(false, true), (false, false)]);
}
