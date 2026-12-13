//! Findings wiring tests (V1): request-id calls answered as notices, change
//! notices, evidence pinned from the engine's history, and the project file
//! surviving a restart.

use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use hexe_core::findings::{
    FindingDraft, FindingsEvent, FindingsQuery, Highlight, NewEvidence, Side, ValidationError,
    MAX_ATTACHMENT_BYTES,
};
use hexe_core::history::{NewEntry, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use tokio::sync::mpsc;

use super::findings::FindingsReply;
use super::notice::{self, EngineNotice, RequestId};
use super::{DataPaths, Engine, EngineOptions, SHUTDOWN_BOUND};

type R = Result<(), Box<dyn std::error::Error>>;

const WAIT: Duration = Duration::from_secs(10);

fn options(dir: &Path) -> EngineOptions {
    EngineOptions {
        paths: Some(DataPaths::under(dir)),
        listen: SocketAddr::from(([127, 0, 0, 1], 0)),
        intercept_on_start: false,
        upstream_tls_verify: true,
        oracle: None,
        jobs: Default::default(),
        keychain: Default::default(),
        plugins_dir: None,
        data_dir: None,
        checks_dir: None,
        casts_dir: None,
        recipes_dir: None,
        vars_file: None,
        hooks_file: None,
        intrusive_checks: false,
        apprentice: Default::default(),
        example: None,
    }
}

async fn start(dir: &Path) -> Result<(Engine, Notices), String> {
    let (tx, rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    let engine = Engine::start(options(dir), tx)
        .await
        .map_err(|e| e.to_string())?;
    Ok((
        engine,
        Notices {
            rx,
            changes: Vec::new(),
        },
    ))
}

/// The UI end of the notice channel, keeping the findings changes seen
/// while waiting for a reply (a change and its reply may come in either
/// order).
struct Notices {
    rx: mpsc::Receiver<EngineNotice>,
    changes: Vec<FindingsEvent>,
}

impl Notices {
    async fn next(&mut self, deadline: tokio::time::Instant) -> Result<EngineNotice, String> {
        match tokio::time::timeout_at(deadline, self.rx.recv()).await {
            Ok(Some(EngineNotice::FindingsChanged(e))) => {
                self.changes.push(e.clone());
                Ok(EngineNotice::FindingsChanged(e))
            }
            Ok(Some(n)) => Ok(n),
            Ok(None) => Err("channel closed".into()),
            Err(_) => Err("timed out".into()),
        }
    }

    /// Reads notices until the reply to `request` arrives.
    async fn reply(&mut self, request: RequestId) -> Result<Result<FindingsReply, String>, String> {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            if let EngineNotice::Findings { request: r, result } = self.next(deadline).await? {
                if r == request {
                    return Ok(result);
                }
            }
        }
    }

    /// The oldest findings change not yet taken, waiting if none came yet.
    async fn change(&mut self) -> Result<FindingsEvent, String> {
        let deadline = tokio::time::Instant::now() + WAIT;
        while self.changes.is_empty() {
            self.next(deadline).await?;
        }
        Ok(self.changes.remove(0))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn findings_round_trip_through_the_engine() -> R {
    let dir = tempfile::tempdir()?;
    let (engine, mut rx) = start(dir.path()).await?;
    let h = engine.handle();
    assert!(h.findings().available());

    // A history row to pin.
    let history = h.history().ok_or("no history")?.clone();
    let rows = history
        .insert(vec![NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, "app.example", 443),
            HttpMessage::request(&b"GET /search?q=<x> HTTP/1.1\r\nHost: app.example\r\n\r\n"[..]),
            Some(HttpMessage::response(&b"HTTP/1.1 200 OK\r\n\r\n<x>"[..])),
        )])
        .await?;
    let row = rows.first().ok_or("no row")?.id;

    let mut draft = FindingDraft::titled("Reflected XSS in search");
    draft.tags.insert("xss".into());
    let req =
        h.findings()
            .create_from_history(draft, row, vec![Highlight::new(Side::Response, 19..22)]);
    let Ok(FindingsReply::Saved(f)) = rx.reply(req).await? else {
        return Err("not saved".into());
    };
    assert_eq!((f.seq, f.evidence.len()), (1, 1));
    assert_eq!(
        rx.change().await?,
        FindingsEvent::Created { id: f.id, seq: 1 }
    );

    // Over-cap input comes back as a typed error's text, nothing stored.
    let req = h.findings().add_evidence(
        f.id,
        NewEvidence::attachment("big.bin", vec![0u8; MAX_ATTACHMENT_BYTES + 1]),
    );
    let err = rx.reply(req).await?.err().ok_or("accepted")?;
    let expected = ValidationError::TooLarge {
        what: "attachment",
        len: (MAX_ATTACHMENT_BYTES + 1) as u64,
        max: MAX_ATTACHMENT_BYTES as u64,
    };
    assert_eq!(err, expected.to_string());

    let req = h.findings().list(FindingsQuery {
        text: Some("xss".into()),
        ..FindingsQuery::default()
    });
    let Ok(FindingsReply::Page { rows, total }) = rx.reply(req).await? else {
        return Err("no page".into());
    };
    assert_eq!((rows.len(), total), (1, 1));
    assert_eq!(rows[0].evidence_count, 1);

    // History is cleared; the pinned evidence is not.
    history.clear().await?;
    engine.shutdown(SHUTDOWN_BOUND).await;
    // F5: findings live in the one engagement DB (the history file).
    let db = DataPaths::under(dir.path()).history_db;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&db)?.permissions().mode() & 0o777, 0o600);
    }

    let (engine, mut rx) = start(dir.path()).await?;
    let h = engine.handle();
    let req = h.findings().evidence(f.id);
    let Ok(FindingsReply::Evidence(items)) = rx.reply(req).await? else {
        return Err("no evidence".into());
    };
    let hexe_core::findings::EvidenceKind::Exchange(x) = &items.first().ok_or("empty")?.kind else {
        return Err("not an exchange".into());
    };
    let req = h.findings().blob(x.response.ok_or("no response")?);
    let Ok(FindingsReply::Blob(Some(bytes))) = rx.reply(req).await? else {
        return Err("no blob".into());
    };
    assert_eq!(&bytes[..], b"HTTP/1.1 200 OK\r\n\r\n<x>");
    engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}
