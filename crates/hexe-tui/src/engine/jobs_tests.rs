//! Jobs wiring tests (S4): a job through the engine answered and streamed
//! as notices, a flood of output that never stalls the tool while the UI
//! does not read, and quitting with a job running (stored as cancelled,
//! listed after a restart).
#![cfg(unix)]

use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use hexe_core::jobs::{JobId, JobMeta, JobRequest, JobScope, JobState, JobsConfig};
use hexe_core::tools::CommandSpec;
use tokio::sync::mpsc;

use super::jobs::JobsReply;
use super::notice::{self, EngineNotice, RequestId};
use super::{DataPaths, Engine, EngineOptions, SHUTDOWN_BOUND};

type R = Result<(), Box<dyn std::error::Error>>;

const WAIT: Duration = Duration::from_secs(20);

fn options(dir: &Path) -> EngineOptions {
    EngineOptions {
        paths: Some(DataPaths::under(dir)),
        listen: SocketAddr::from(([127, 0, 0, 1], 0)),
        intercept_on_start: false,
        upstream_tls_verify: true,
        oracle: None,
        jobs: JobsConfig {
            temp_dir: Some(dir.join("jobs-tmp")),
            kill_grace: Duration::from_millis(300),
            ..JobsConfig::default()
        },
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

async fn start(dir: &Path) -> Result<(Engine, mpsc::Receiver<EngineNotice>), String> {
    std::fs::create_dir_all(dir.join("jobs-tmp")).map_err(|e| e.to_string())?;
    let (tx, rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    let engine = Engine::start(options(dir), tx)
        .await
        .map_err(|e| e.to_string())?;
    Ok((engine, rx))
}

fn sh(script: &str) -> JobRequest {
    JobRequest::new(
        CommandSpec::new("sh").arg("-c").arg(script),
        JobMeta::new("test", "sh", "local", Vec::new(), JobScope::allowed()),
    )
}

/// Reads notices until the reply to `request` arrives; `seen` keeps the rest.
async fn reply(
    rx: &mut mpsc::Receiver<EngineNotice>,
    request: RequestId,
    seen: &mut Vec<EngineNotice>,
) -> Result<Result<JobsReply, String>, String> {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(EngineNotice::Jobs { request: r, result })) if r == request => {
                return Ok(result)
            }
            Ok(Some(n)) => seen.push(n),
            Ok(None) => return Err("channel closed".into()),
            Err(_) => return Err("timed out".into()),
        }
    }
}

/// Reads notices until job `id` is reported finished.
async fn until_finished(
    rx: &mut mpsc::Receiver<EngineNotice>,
    id: JobId,
    seen: &mut Vec<EngineNotice>,
) -> Result<JobState, String> {
    if let Some(s) = finished_in(seen, id) {
        return Ok(s);
    }
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(n)) => {
                seen.push(n);
                if let Some(s) = finished_in(seen, id) {
                    return Ok(s);
                }
            }
            Ok(None) => return Err("channel closed".into()),
            Err(_) => return Err("timed out".into()),
        }
    }
}

fn finished_in(seen: &[EngineNotice], id: JobId) -> Option<JobState> {
    seen.iter().find_map(|n| match n {
        EngineNotice::JobChanged(s) if s.id == id && s.state.is_finished() => Some(s.state),
        _ => None,
    })
}

fn lines_of(seen: &[EngineNotice], id: JobId) -> Vec<String> {
    seen.iter()
        .filter_map(|n| match n {
            EngineNotice::JobOutput { id: j, lines } if *j == id => Some(lines),
            _ => None,
        })
        .flatten()
        .map(|l| l.text.clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_streams_through_the_engine_and_is_listed() -> R {
    let dir = tempfile::tempdir()?;
    let (engine, mut rx) = start(dir.path()).await?;
    let h = engine.handle();
    let mut seen = Vec::new();
    let req = h.jobs().submit(sh("printf 'one\\ntwo\\n'"));
    let Ok(JobsReply::Submitted(id)) = reply(&mut rx, req, &mut seen).await? else {
        return Err("not submitted".into());
    };
    assert_eq!(
        until_finished(&mut rx, id, &mut seen).await?,
        JobState::Done
    );
    let lines = lines_of(&seen, id);
    assert_eq!(
        lines.get(..2),
        Some(&["one".to_owned(), "two".to_owned()][..])
    );
    let req = h.jobs().list();
    let Ok(JobsReply::List(rows)) = reply(&mut rx, req, &mut seen).await? else {
        return Err("no list".into());
    };
    assert_eq!(
        rows.first().map(|r| (r.id, r.state)),
        Some((id, JobState::Done))
    );
    let req = h.jobs().output(id);
    let Ok(JobsReply::Output { page, .. }) = reply(&mut rx, req, &mut seen).await? else {
        return Err("no output".into());
    };
    assert_eq!(page.lines.first().map(|l| l.text.as_str()), Some("one"));
    // An unvetted run is refused with a toast-ready text.
    let mut bad = sh("true");
    bad.meta.scope = JobScope {
        decision: hexe_core::tools::Decision::Denied,
        overridden: None,
    };
    let req = h.jobs().submit(bad);
    let err = reply(&mut rx, req, &mut seen)
        .await?
        .err()
        .ok_or("accepted")?;
    assert_eq!(err, "target excluded from scope");
    engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_flood_never_stalls_the_tool_while_the_ui_is_away() -> R {
    let dir = tempfile::tempdir()?;
    let (engine, mut rx) = start(dir.path()).await?;
    let h = engine.handle();
    // Not reading the UI channel at all: it fills at 1024 notices.
    let _ = h.jobs().submit(sh(
        "i=0; while [ $i -lt 60000 ]; do echo line $i; i=$((i+1)); done",
    ));
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let rows = h.inner.jobs.list(1).await?;
        if rows.first().is_some_and(|r| r.state.is_finished()) {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "the job stalled");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let rows = h.inner.jobs.list(1).await?;
    assert_eq!(rows.first().map(|r| r.state), Some(JobState::Done));
    let id = rows.first().map(|r| r.id).ok_or("no job")?;
    // The UI catches up: every line arrives, or what the forwarder had
    // to drop is replaced by one resync; the end always arrives.
    let mut seen = Vec::new();
    assert_eq!(
        until_finished(&mut rx, id, &mut seen).await?,
        JobState::Done
    );
    let got = lines_of(&seen, id).len();
    let resync = seen.iter().any(|n| matches!(n, EngineNotice::JobsResync));
    assert!(got == 60_001 || resync, "{got} lines and no resync");
    // Everything is stored.
    let rec = h.inner.jobs.record(id).await?;
    assert_eq!(
        rec.transcript.len(),
        60_001,
        "60000 lines and the exit note"
    );
    engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn quitting_stops_running_jobs_and_stores_them() -> R {
    let dir = tempfile::tempdir()?;
    let (engine, mut rx) = start(dir.path()).await?;
    let h = engine.handle();
    let mut seen = Vec::new();
    let req = h.jobs().submit(sh("echo started; sleep 30"));
    let Ok(JobsReply::Submitted(id)) = reply(&mut rx, req, &mut seen).await? else {
        return Err("not submitted".into());
    };
    let deadline = tokio::time::Instant::now() + WAIT;
    while lines_of(&seen, id).is_empty() {
        let n = tokio::time::timeout_at(deadline, rx.recv())
            .await?
            .ok_or("closed")?;
        seen.push(n);
    }
    let report = engine.shutdown(SHUTDOWN_BOUND).await;
    assert!(!report.cut_off.contains(&"jobs"), "{report:?}");

    let (engine, mut rx) = start(dir.path()).await?;
    let req = engine.handle().jobs().list();
    let Ok(JobsReply::List(rows)) = reply(&mut rx, req, &mut Vec::new()).await? else {
        return Err("no list".into());
    };
    let row = rows.iter().find(|r| r.id == id).ok_or("job not stored")?;
    assert_eq!(row.state, JobState::Cancelled);
    // The private job directory is gone.
    assert_eq!(std::fs::read_dir(dir.path().join("jobs-tmp"))?.count(), 0);
    engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}
