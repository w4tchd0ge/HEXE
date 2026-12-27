//! Findings wiring tests (V1): request-id calls answered as notices, change
//! notices, evidence pinned from the engine's history, and the project file
//! surviving a restart.

use std::net::SocketAddr;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use hexe_core::findings::{
    FindingDraft, FindingsEvent, FindingsQuery, Highlight, NewEvidence, Side, Status,
    ValidationError, MAX_ATTACHMENT_BYTES,
};
use hexe_core::history::{NewEntry, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::waiting::{LastSession, Waiting};
use tokio::sync::mpsc;

use super::findings::FindingsReply;
use super::findings_keep::LeftEdit;
use super::notice::{self, EngineNotice, RequestId};
use super::waiting::WaitingQuery;
use super::{DataPaths, Engine, EngineOptions, SHUTDOWN_BOUND};

type R = Result<(), Box<dyn std::error::Error>>;

use crate::testkit::engine::WAIT;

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
        upstream: Default::default(),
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

    /// Reads notices until the waiting-counts reply to `request` arrives.
    async fn waiting(&mut self, request: RequestId) -> Result<Waiting, String> {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            if let EngineNotice::Waiting { request: r, result } = self.next(deadline).await? {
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
    let Ok(FindingsReply::Page { rows, total, .. }) = rx.reply(req).await? else {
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

/// Closing HEXE waits for the notes handed over: one lands on what another
/// HEXE wrote meanwhile, one whose finding is gone goes to a file of the
/// project that only the user can read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn notes_left_on_quit_are_stored_or_written_to_a_file() -> R {
    let dir = tempfile::tempdir()?;
    let (engine, mut rx) = start(dir.path()).await?;
    let h = engine.handle();
    let mut made = Vec::new();
    for title in ["kept", "deleted"] {
        let req = h.findings().create(FindingDraft::titled(title), Vec::new());
        let Ok(FindingsReply::Saved(f)) = rx.reply(req).await? else {
            return Err("not created".into());
        };
        made.push(*f);
    }
    let left: Vec<LeftEdit> = made
        .iter()
        .map(|f| {
            let mut mine = f.draft.clone();
            mine.note = format!("mine on {}", f.draft.title);
            LeftEdit {
                id: f.id,
                seq: f.seq,
                base: f.draft.clone(),
                sent: None,
                mine,
            }
        })
        .collect();
    let mut theirs = made[0].draft.clone();
    theirs.note = "theirs".into();
    let req = h.findings().update(made[0].id, made[0].version, theirs);
    rx.reply(req).await??;
    let req = h.findings().delete(made[1].id);
    rx.reply(req).await??;

    h.findings().keep(left);
    let report = engine.shutdown(SHUTDOWN_BOUND).await;
    let unsaved = report.unsaved.ok_or("the deleted one was not reported")?;
    assert_eq!(unsaved.findings, [made[1].seq]);
    let file = unsaved.file.ok_or("no file")?;
    assert_eq!(
        file.parent(),
        Some(DataPaths::under(dir.path()).project_dir.as_path())
    );
    let text = std::fs::read_to_string(&file)?;
    assert!(text.contains("mine on deleted"), "{text}");
    assert!(!text.contains("mine on kept"), "{text}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file)?.permissions().mode() & 0o777,
            0o600
        );
    }

    let (engine, mut rx) = start(dir.path()).await?;
    let req = engine.handle().findings().get(made[0].id);
    let Ok(FindingsReply::Finding(Some(f))) = rx.reply(req).await? else {
        return Err("gone".into());
    };
    assert_eq!(f.draft.note, "theirs\n\nmine on kept");
    let report = engine.shutdown(SHUTDOWN_BOUND).await;
    assert_eq!(report.unsaved, None);
    Ok(())
}

/// A temporary project's folder is gone a moment after HEXE: the text is
/// printed, no file is named.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_folder_that_stays_the_text_is_printed() -> R {
    let dir = tempfile::tempdir()?;
    let (engine, mut rx) = start(dir.path()).await?;
    let h = engine.handle();
    let req = h
        .findings()
        .create(FindingDraft::titled("deleted"), Vec::new());
    let Ok(FindingsReply::Saved(f)) = rx.reply(req).await? else {
        return Err("not created".into());
    };
    let req = h.findings().delete(f.id);
    rx.reply(req).await??;
    let mut mine = f.draft.clone();
    mine.note = "typed words".into();
    h.findings().no_rescue_file();
    h.findings().keep(vec![LeftEdit {
        id: f.id,
        seq: f.seq,
        base: f.draft.clone(),
        sent: None,
        mine,
    }]);
    let report = engine.shutdown(SHUTDOWN_BOUND).await;
    let unsaved = report.unsaved.ok_or("not reported")?;
    assert_eq!(unsaved.file, None);
    assert!(unsaved.message().contains("typed words"));
    Ok(())
}

/// The engine names the newest undecided finding in [`Waiting`] end to end,
/// and clears the name once every finding is decided (regression for the
/// `unzip`/assign glue in `waiting.rs`; the waiting-line jump opens the one
/// it names, so a wrong id would open the wrong finding).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn waiting_names_the_newest_undecided_finding() -> R {
    let dir = tempfile::tempdir()?;
    let (engine, mut rx) = start(dir.path()).await?;
    let h = engine.handle();

    // Three undecided findings, oldest first.
    let mut made = Vec::new();
    for title in ["first", "second", "third"] {
        let req = h.findings().create(FindingDraft::titled(title), Vec::new());
        let Ok(FindingsReply::Saved(f)) = rx.reply(req).await? else {
            return Err(format!("{title} not created").into());
        };
        made.push(*f);
    }

    // A session that closed just after they were recorded, so all three are
    // undecided work waiting from before "now".
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
        + 60_000;
    let query = WaitingQuery {
        last: LastSession {
            now_ms,
            ..LastSession::default()
        },
        ..WaitingQuery::default()
    };

    let w: Waiting = rx.waiting(h.waiting(query)).await?;
    assert_eq!(w.findings.count, 3, "three undecided findings");
    assert_eq!(
        w.newest_finding,
        Some(made[2].id),
        "the newest, not the oldest or none"
    );

    // Decide every one: nothing waits, and nothing is named.
    for f in &made {
        let mut draft = f.draft.clone();
        draft.status = Status::Confirmed;
        rx.reply(h.findings().update(f.id, f.version, draft))
            .await??;
    }
    let w = rx.waiting(h.waiting(query)).await?;
    assert_eq!(w.findings.count, 0, "none left undecided");
    assert_eq!(w.newest_finding, None, "and so none is named");

    engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}
